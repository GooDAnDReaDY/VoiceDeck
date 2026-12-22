//! Built-in cleanup model runtime (v19) integration.
//!
//! The model is staged from the private R2/CDN manifest on first use,
//! verified by SHA-256, cached locally for offline work, and loaded lazily.
//! Any failure falls back to the legacy rule-based cleanup so dictation never
//! blocks on a missing/broken model.

use cleanup_core::onnx::CleanupRuntime;
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use ureq::ResponseExt;

/// The built-in cleanup model version this binary expects. Upgrading it
/// means a new manifest, new R2 assets, and the previous version being
/// listed in [`STALE_MODEL_VERSIONS`] so old caches are reclaimed.
const CLEANUP_MODEL_VERSION: &str = "ru-v29";
/// Cached model versions the auto-download may replace with
/// [`CLEANUP_MODEL_VERSION`]; their directories are removed once the
/// current version is in place.
const STALE_MODEL_VERSIONS: &[&str] = &["ru-v19", "ru-v18", "ru-v17"];

const MANIFEST_JSON: &str = include_str!("../resources/cleanup/ru-v29/manifest.json");

static RUNTIME: OnceLock<Mutex<Option<CleanupRuntime>>> = OnceLock::new();
static RESOURCE_DIR: OnceLock<PathBuf> = OnceLock::new();
static DOWNLOAD_ATTEMPTED: AtomicBool = AtomicBool::new(false);

/// Remember Tauri's resource directory so a bundled model is found on every
/// platform regardless of the executable layout.
pub(crate) fn set_resource_dir(dir: PathBuf) {
    let _ = RESOURCE_DIR.set(dir);
}

fn runtime_lib_name() -> Result<&'static str, String> {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Ok("onnxruntime.dll")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Ok("libonnxruntime.so")
    } else {
        Err("cleanup model runtime is not available for this platform".to_string())
    }
}

fn has_model_files(dir: &Path) -> bool {
    dir.join("cleanup_int8.onnx").is_file()
        && dir.join("tokenizer.json").is_file()
        && runtime_lib_name()
            .map(|name| dir.join(name).is_file())
            .unwrap_or(false)
}

/// Directory containing `cleanup_int8.onnx`, `tokenizer.json` and the ONNX
/// Runtime dynamic library. The bundled resource directory wins; the runtime
/// cache, an explicit test override, and executable-relative locations are
/// accepted too.
pub(crate) fn model_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(any(test, debug_assertions))]
    if let Some(path) = std::env::var_os("VOICEDECK_CLEANUP_MODEL_DIR") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            candidates.push(path);
        }
    }
    if let Some(resource_dir) = RESOURCE_DIR.get() {
        candidates.push(resource_dir.join("cleanup").join(CLEANUP_MODEL_VERSION));
    }
    if let Some(dir) = crate::paths::runtime_dir() {
        candidates.push(dir.join("cleanup").join(CLEANUP_MODEL_VERSION));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(
                parent
                    .join("resources")
                    .join("cleanup")
                    .join(CLEANUP_MODEL_VERSION),
            );
            candidates.push(parent.join("cleanup").join(CLEANUP_MODEL_VERSION));
        }
    }
    candidates.into_iter().find(|dir| has_model_files(dir))
}

fn normalize_base(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

fn download_file(url: &str, dest: &Path, max_size: u64) -> Result<(), String> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(Duration::from_secs(120)))
            .build(),
    );
    let response = agent
        .get(url)
        .call()
        .map_err(|error| format!("request {url}: {error}"))?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("request {url}: HTTP {status}"));
    }
    if !response.get_uri().to_string().starts_with("https://") {
        return Err(format!("request {url}: non-HTTPS redirect"));
    }
    let mut reader = response
        .into_body()
        .into_reader()
        .take(max_size.saturating_add(1));
    let mut file =
        fs::File::create(dest).map_err(|error| format!("create {}: {error}", dest.display()))?;
    let downloaded = std::io::copy(&mut reader, &mut file)
        .map_err(|error| format!("download {}: {error}", dest.display()))?;
    if downloaded > max_size {
        return Err(format!("{url}: response exceeds the declared size"));
    }
    file.sync_all()
        .map_err(|error| format!("flush {}: {error}", dest.display()))?;
    Ok(())
}

/// Delete cached model directories of versions replaced by the current
/// build, so an upgrade does not leave ~30 MB of dead weights per version.
/// Only exact known version names and their staging leftovers are removed.
fn remove_stale_model_versions(cleanup_root: &Path, keep: &str) {
    let Ok(entries) = fs::read_dir(cleanup_root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let stale = STALE_MODEL_VERSIONS.contains(&name)
            || STALE_MODEL_VERSIONS
                .iter()
                .any(|version| name.starts_with(&format!("{version}-staging")));
        if stale && name != keep && entry.path().is_dir() {
            match fs::remove_dir_all(entry.path()) {
                Ok(()) => log::info!("removed stale cleanup cache {}", name),
                Err(error) => log::warn!("keep stale cleanup cache {}: {error}", name),
            }
        }
    }
}

fn install_model() -> Result<PathBuf, String> {
    let runtime_dir = crate::paths::runtime_dir()
        .ok_or_else(|| "application runtime directory is unavailable".to_string())?;
    let target = runtime_dir.join("cleanup").join(CLEANUP_MODEL_VERSION);
    if has_model_files(&target) {
        return Ok(target);
    }
    let runtime_name = runtime_lib_name()?;
    let manifest: Value = serde_json::from_str(MANIFEST_JSON)
        .map_err(|error| format!("parse bundled cleanup manifest: {error}"))?;
    let mut bases: Vec<String> = Vec::new();
    for key in ["base_url", "fallback_base_url"] {
        if let Some(url) = manifest.get(key).and_then(Value::as_str) {
            if url.starts_with("https://") {
                let base = normalize_base(url);
                if !base.is_empty() && !bases.contains(&base) {
                    bases.push(base);
                }
            }
        }
    }
    if bases.is_empty() {
        return Err("cleanup manifest has no HTTPS download base".to_string());
    }
    let files = manifest
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| "cleanup manifest missing files".to_string())?;
    let parent = target
        .parent()
        .ok_or_else(|| "cleanup runtime directory has no parent".to_string())?;
    fs::create_dir_all(parent).map_err(|error| format!("create {}: {error}", parent.display()))?;
    let staging = parent.join(format!(
        "{CLEANUP_MODEL_VERSION}-staging-{}",
        std::process::id()
    ));
    if staging.exists() {
        fs::remove_dir_all(&staging)
            .map_err(|error| format!("reset {}: {error}", staging.display()))?;
    }
    fs::create_dir_all(&staging)
        .map_err(|error| format!("create {}: {error}", staging.display()))?;
    let result = (|| -> Result<(), String> {
        for spec in files {
            let kind = spec.get("kind").and_then(Value::as_str).unwrap_or("");
            let local_name = spec
                .get("local_name")
                .and_then(Value::as_str)
                .ok_or_else(|| "manifest entry missing local_name".to_string())?;
            if kind == "runtime" && local_name != runtime_name {
                continue;
            }
            if kind != "model" && kind != "tokenizer" && kind != "runtime" {
                continue;
            }
            let remote_name = spec
                .get("remote_name")
                .and_then(Value::as_str)
                .ok_or_else(|| "manifest entry missing remote_name".to_string())?;
            let size = spec
                .get("size")
                .and_then(Value::as_u64)
                .ok_or_else(|| "manifest entry missing size".to_string())?;
            let sha = spec
                .get("sha256")
                .and_then(Value::as_str)
                .ok_or_else(|| "manifest entry missing sha256".to_string())?;
            let local_path = staging.join(local_name);
            let mut errors = Vec::new();
            let mut installed = false;
            for base in &bases {
                let url = format!("{base}/{remote_name}");
                let attempt = (|| -> Result<(), String> {
                    download_file(&url, &local_path, size)?;
                    let actual_size = fs::metadata(&local_path)
                        .map_err(|error| format!("stat {}: {error}", local_path.display()))?
                        .len();
                    if actual_size != size {
                        return Err(format!(
                            "{remote_name}: size {actual_size} != expected {size}"
                        ));
                    }
                    let actual_sha = crate::hash::sha256_file(&local_path)
                        .map_err(|error| format!("hash {}: {error}", local_path.display()))?;
                    if actual_sha != sha {
                        return Err(format!("{remote_name}: sha256 mismatch"));
                    }
                    Ok(())
                })();
                match attempt {
                    Ok(()) => {
                        installed = true;
                        break;
                    }
                    Err(error) => {
                        let _ = fs::remove_file(&local_path);
                        errors.push(error);
                    }
                }
            }
            if !installed {
                return Err(format!(
                    "download {remote_name} failed: {}",
                    errors.join("; ")
                ));
            }
        }
        if !has_model_files(&staging) {
            return Err("downloaded cleanup runtime is incomplete".to_string());
        }
        if target.exists() {
            fs::remove_dir_all(&target)
                .map_err(|error| format!("replace {}: {error}", target.display()))?;
        }
        fs::rename(&staging, &target)
            .map_err(|error| format!("activate {}: {error}", target.display()))?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    Ok(target)
}

fn auto_install_allowed() -> bool {
    if cfg!(test) {
        std::env::var_os("VOICEDECK_CLEANUP_TEST_DOWNLOAD").is_some()
    } else {
        true
    }
}

fn ensure_model_dir() -> Option<PathBuf> {
    if let Some(dir) = model_dir() {
        // The model is already cached (or bundled): reclaim the caches of
        // versions this build replaced. install_model is not called in this
        // path, so the sweep has to happen here.
        if let Some(parent) = dir.parent() {
            remove_stale_model_versions(parent, CLEANUP_MODEL_VERSION);
        }
        return Some(dir);
    }
    if !auto_install_allowed() {
        return None;
    }
    if DOWNLOAD_ATTEMPTED.swap(true, Ordering::SeqCst) {
        return None;
    }
    match install_model() {
        Ok(dir) => {
            log::info!("cleanup model installed to {}", dir.display());
            Some(dir)
        }
        Err(error) => {
            log::warn!("cleanup model auto-install skipped: {error}");
            None
        }
    }
}

/// Verify the files we are about to load against the manifest embedded in the
/// binary. A tampered or damaged cache falls back to the rule-based cleanup
/// instead of loading an arbitrary ONNX file or dynamic library.
fn verify_model_files(dir: &Path) -> Result<PathBuf, String> {
    let manifest: Value =
        serde_json::from_str(MANIFEST_JSON).map_err(|e| format!("parse cleanup manifest: {e}"))?;
    let runtime_name = runtime_lib_name()?;
    let files = manifest
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| "cleanup manifest missing files".to_string())?;
    let mut runtime_path = None;
    for spec in files {
        let kind = spec.get("kind").and_then(Value::as_str).unwrap_or("");
        let local_name = spec
            .get("local_name")
            .and_then(Value::as_str)
            .ok_or_else(|| "manifest entry missing local_name".to_string())?;
        if kind == "runtime" && local_name != runtime_name {
            continue;
        }
        if !matches!(kind, "model" | "tokenizer" | "runtime") {
            continue;
        }
        if local_name.is_empty()
            || local_name.contains('/')
            || local_name.contains('\\')
            || local_name == "."
            || local_name == ".."
        {
            return Err(format!("invalid cleanup file name: {local_name}"));
        }
        let size = spec
            .get("size")
            .and_then(Value::as_u64)
            .ok_or_else(|| "manifest entry missing size".to_string())?;
        let sha = spec
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| "manifest entry missing sha256".to_string())?;
        let path = dir.join(local_name);
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("cleanup file {} unavailable: {e}", path.display()))?;
        if !meta.file_type().is_file() {
            return Err(format!(
                "cleanup file {} is not a regular file",
                path.display()
            ));
        }
        if meta.len() != size {
            return Err(format!(
                "cleanup file {} has size {}, expected {size}",
                path.display(),
                meta.len()
            ));
        }
        let actual = crate::hash::sha256_file(&path)?;
        if !actual.eq_ignore_ascii_case(sha) {
            return Err(format!(
                "cleanup file {} failed SHA-256 verification",
                path.display()
            ));
        }
        if kind == "runtime" {
            runtime_path = Some(path);
        }
    }
    runtime_path.ok_or_else(|| format!("cleanup manifest has no {runtime_name} runtime"))
}

fn load(dir: &Path) -> Result<CleanupRuntime, String> {
    let runtime_lib = verify_model_files(dir)?;
    CleanupRuntime::load(
        &dir.join("cleanup_int8.onnx"),
        &dir.join("tokenizer.json"),
        Some(&runtime_lib),
        2,
    )
}

/// The v19 cleanup model is trained on Russian and can add stray dashes,
/// question marks or quotes to pure English dictation. Keep it for Russian
/// and mixed Russian/English text; English continues through the safe
/// rule-based cleanup until a dedicated English model lands.
fn has_russian_text(text: &str) -> bool {
    let mut cyrillic = 0usize;
    let mut alphabetic = 0usize;
    for ch in text.chars().filter(|ch| ch.is_alphabetic()) {
        alphabetic += 1;
        if ('\u{0400}'..='\u{04FF}').contains(&ch) {
            cyrillic += 1;
        }
    }
    cyrillic > 0 && cyrillic * 5 >= alphabetic
}

/// Clean text with the built-in model. Returns `None` when the model cannot be
/// installed/loaded or inference fails; callers then keep the rule-based
/// fallback.
pub(crate) fn cleanup_text(text: &str) -> Option<String> {
    if text.trim().is_empty() || !has_russian_text(text) {
        return None;
    }
    let dir = ensure_model_dir()?;
    let cell = RUNTIME.get_or_init(|| Mutex::new(None));
    let mut guard = cell.lock().ok()?;
    if guard.is_none() {
        match load(&dir) {
            Ok(runtime) => *guard = Some(runtime),
            Err(error) => {
                log::warn!("cleanup model not loaded from {}: {error}", dir.display());
                return None;
            }
        }
    }
    let runtime = guard.as_mut()?;
    match runtime.cleanup(text) {
        Ok(cleaned) => Some(cleaned),
        Err(error) => {
            log::warn!("cleanup model inference failed: {error}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn stale_model_cache_is_removed_but_current_kept() {
        let root = std::env::temp_dir().join(format!("vd-cleanup-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let keep = root.join("ru-v20");
        let stale = root.join("ru-v19");
        let staging = root.join("ru-v19-staging-42");
        let foreign = root.join("custom-models");
        for dir in [&keep, &stale, &staging, &foreign] {
            std::fs::create_dir_all(dir).expect("create dir");
        }
        std::fs::write(keep.join("cleanup_int8.onnx"), b"current").expect("write");
        std::fs::write(stale.join("cleanup_int8.onnx"), b"stale").expect("write");
        std::fs::write(staging.join("part"), b"staging").expect("write");
        std::fs::write(foreign.join("notes.txt"), b"keep").expect("write");
        super::remove_stale_model_versions(&root, "ru-v20");
        assert!(keep.join("cleanup_int8.onnx").is_file());
        assert!(!stale.exists());
        assert!(!staging.exists());
        assert!(foreign.join("notes.txt").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cleanup_model_runs_only_for_russian_or_mixed_text() {
        assert!(!super::has_russian_text("hello world this is English"));
        assert!(!super::has_russian_text("12345"));
        assert!(super::has_russian_text("привет мир"));
        assert!(super::has_russian_text(
            "Открой VoiceDeck Studio и проверь config.yaml"
        ));
    }

    #[test]
    #[ignore = "downloads the cleanup runtime from the public R2 endpoint"]
    fn downloads_runtime_and_cleans_text() {
        let root = std::env::temp_dir().join(format!("vd-cleanup-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::env::set_var("XDG_DATA_HOME", &root);
        std::env::set_var("VOICEDECK_CLEANUP_TEST_DOWNLOAD", "1");
        std::env::remove_var("VOICEDECK_CLEANUP_MODEL_DIR");
        let fixture = include_str!("../crates/cleanup-core/tests/fixtures/onnx_cases.json");
        let cases: serde_json::Value = serde_json::from_str(fixture).expect("fixture");
        let case = &cases[0];
        let raw = case["raw"].as_str().expect("raw");
        let expected = case["clean"].as_str().expect("clean");
        let cleaned = super::cleanup_text(raw).expect("downloaded cleanup model");
        assert_eq!(cleaned, expected);
        assert!(root
            .join("VoiceDeck/runtime/cleanup/ru-v20/cleanup_int8.onnx")
            .is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
