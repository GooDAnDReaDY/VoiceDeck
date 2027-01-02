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
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use ureq::ResponseExt;

/// The cleanup model version this binary ships with. A newer model can
/// arrive through the published update index without a new binary, as long
/// as it carries the same label schema.
const CLEANUP_MODEL_VERSION: &str = "ru-v38";
/// The label sets compiled into this binary. A model trained for another
/// schema cannot be loaded: its heads would be interpreted as the wrong
/// classes, so an update is refused instead of producing garbage.
const LABEL_SCHEMA: u64 = 3;
const MANIFEST_JSON: &str = include_str!("../resources/cleanup/ru-v38/manifest.json");
/// English polish model: no Cyrillic in the text means this one runs.
const EN_MODEL_VERSION: &str = "en-v3";
const EN_MANIFEST_JSON: &str = include_str!("../resources/cleanup/en-v3/manifest.json");
/// How often the background update check runs.
const UPDATE_CHECK_SECS: u64 = 24 * 60 * 60;
/// A published update index is tiny; anything larger is not ours.
const MAX_UPDATE_INDEX_BYTES: u64 = 512 * 1024;
/// A detached minisign signature is a few hundred bytes.
const MAX_UPDATE_SIG_BYTES: u64 = 8 * 1024;
/// Serializes installs: the background check and the Studio button can run
/// at the same time and would otherwise share one staging directory.
static INSTALL_LOCK: Mutex<()> = Mutex::new(());

static RUNTIMES: OnceLock<Mutex<std::collections::HashMap<PathBuf, CleanupRuntime>>> =
    OnceLock::new();
static RESOURCE_DIR: OnceLock<PathBuf> = OnceLock::new();
static DOWNLOAD_ATTEMPTED: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();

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
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Ok("libonnxruntime.dylib")
    } else {
        Err("cleanup model runtime is not available for this platform".to_string())
    }
}

/// Numeric part of a model version name: `ru-v37` -> 37.
pub(crate) fn version_number(name: &str) -> Option<u32> {
    let digits: String = name
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// Version-dir prefix that groups one language's models: `ru-v37` -> `ru-v`,
/// `en-v3` -> `en-v`. Russian and English numbers are independent series.
fn model_prefix(model: &str) -> &str {
    model.trim_end_matches(|ch: char| ch.is_ascii_digit())
}

/// The name a person reads: `ru-v37` -> `VoiceDeck_RUv37`, `en-v3` ->
/// `VoiceDeck_ENv3`, `multi-v1` -> `VoiceDeck_Multiv1`. The language code is
/// upper-cased only when it is a two-letter code, so a family name such as
/// `multi` keeps its normal case.
pub(crate) fn display_name(version: &str) -> String {
    let Some((language, rest)) = version.rsplit_once('-') else {
        return format!("VoiceDeck_{version}");
    };
    let language = if language.len() == 2 && language.chars().all(|ch| ch.is_ascii_alphabetic()) {
        language.to_uppercase()
    } else {
        let mut chars = language.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        }
    };
    format!("VoiceDeck_{language}{rest}")
}

/// One polish model that is installed on this machine.
#[derive(serde::Serialize, Clone)]
pub struct CleanupModelInfo {
    /// Version directory name, e.g. `ru-v37`.
    pub model: String,
    /// Name shown to a person, e.g. `VoiceDeck_RUv37`.
    pub display: String,
    /// Language family the model serves: `ru`, `en` or `multi`.
    pub language: String,
    /// True when this is the version compiled into the binary.
    pub bundled: bool,
    /// Total size of the model files on disk.
    pub bytes: u64,
}

/// Language families the app looks for, in menu order.
const MODEL_FAMILIES: &[&str] = &["ru", "en", "multi"];

fn directory_bytes(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|entry| entry.metadata().ok())
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
        .sum()
}

/// Everything the UI needs to describe one installed model.
fn model_info(dir: &Path, name: &str, family: &str) -> CleanupModelInfo {
    let bundled = match family {
        "ru" => name == CLEANUP_MODEL_VERSION,
        "en" => name == EN_MODEL_VERSION,
        _ => false,
    };
    CleanupModelInfo {
        model: name.to_string(),
        display: display_name(name),
        language: family.to_string(),
        bundled,
        bytes: directory_bytes(dir),
    }
}

/// Installed models inside one root, one per language family.
fn models_in_root(root: &Path) -> Vec<CleanupModelInfo> {
    MODEL_FAMILIES
        .iter()
        .filter_map(|family| {
            let (_, dir, name) = newest_in_root(root, &format!("{family}-v"))?;
            Some(model_info(&dir, &name, family))
        })
        .collect()
}

/// Models that would load right now: the newest installed version per language
/// family across every root. The choice between them follows the text
/// language, so the list is informational rather than a switch.
pub(crate) fn installed_models() -> Vec<CleanupModelInfo> {
    let mut models: Vec<CleanupModelInfo> = Vec::new();
    for root in model_roots() {
        for info in models_in_root(&root) {
            let version = version_number(&info.model).unwrap_or(0);
            match models
                .iter_mut()
                .find(|existing| existing.language == info.language)
            {
                Some(existing) => {
                    if version_number(&existing.model).unwrap_or(0) < version {
                        *existing = info;
                    }
                }
                None => models.push(info),
            }
        }
    }
    models.sort_by_key(|info| {
        MODEL_FAMILIES
            .iter()
            .position(|family| *family == info.language)
            .unwrap_or(usize::MAX)
    });
    models
}

/// Manifest compiled into this binary for a bundled model version, or `None`
/// for an over-the-air version.
fn embedded_manifest_for(dir: &Path) -> Option<Value> {
    let name = dir.file_name().and_then(|name| name.to_str())?;
    let raw = if name == CLEANUP_MODEL_VERSION {
        MANIFEST_JSON
    } else if name == EN_MODEL_VERSION {
        EN_MANIFEST_JSON
    } else {
        return None;
    };
    serde_json::from_str(raw).ok()
}

/// The manifest trusted for one model directory. Bundled versions always use
/// the manifest compiled into the binary: an edited `manifest.json` inside the
/// writable model directory can never change the expected hashes. An
/// over-the-air version carries its own manifest and the detached minisign
/// signature from the update index written at install time.
fn trusted_manifest_for(dir: &Path) -> Result<Value, String> {
    if let Some(manifest) = embedded_manifest_for(dir) {
        return Ok(manifest);
    }
    let manifest_path = dir.join("manifest.json");
    let bytes = fs::read(&manifest_path)
        .map_err(|error| format!("read {}: {error}", manifest_path.display()))?;
    let signature_path = dir.join("manifest.sig");
    let signature = fs::read_to_string(&signature_path)
        .map_err(|error| format!("read {}: {error}", signature_path.display()))?;
    crate::model_registry::verify_signed_bytes(
        &bytes,
        signature.trim(),
        &[include_str!("catalog.pub")],
    )?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("parse {}: {error}", manifest_path.display()))?;
    if value.get("files").and_then(Value::as_array).is_none() {
        return Err(format!(
            "{}: manifest missing files",
            manifest_path.display()
        ));
    }
    Ok(value)
}

/// A model file name must stay inside its version directory: an update index
/// is remote input and must never be able to write elsewhere.
fn safe_local_name(name: &str) -> bool {
    if name.is_empty() || name.contains(':') || name.chars().any(char::is_control) {
        return false;
    }
    // Exactly one normal path component: rejects separators, "." and "..",
    // and on Windows a drive-relative name like "C:evil.dll" that would
    // replace the base directory instead of extending it.
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(std::path::Component::Normal(_)), None)
    )
}

fn label_schema_of(manifest: &Value) -> u64 {
    manifest
        .get("label_schema")
        .and_then(Value::as_u64)
        .unwrap_or(LABEL_SCHEMA)
}

fn has_model_files(dir: &Path) -> bool {
    dir.join("cleanup_int8.onnx").is_file()
        && dir.join("tokenizer.json").is_file()
        && runtime_lib_name()
            .map(|name| runtime_in(dir, name).is_some())
            .unwrap_or(false)
}

/// The ONNX Runtime library of a model directory, or of a sibling version that
/// already downloaded it.
fn runtime_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let own = dir.join(name);
    if own.is_file() {
        return Some(own);
    }
    let parent = dir.parent()?;
    for entry in std::fs::read_dir(parent).ok()?.flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let candidate = entry.path().join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Directories that may hold installed model versions, most trusted first.
fn model_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(resource_dir) = RESOURCE_DIR.get() {
        roots.push(resource_dir.join("cleanup"));
    }
    // The runtime directory of the user profile holds the model installed on
    // this machine. A test build must not pick it up: otherwise the result of
    // `cargo test` depends on what the developer has installed (#737). Tests
    // that need a real model opt in through VOICEDECK_CLEANUP_MODEL_DIR (see
    // model_dir_with_prefix).
    #[cfg(not(test))]
    if let Some(dir) = crate::paths::runtime_dir() {
        roots.push(dir.join("cleanup"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            roots.push(parent.join("resources").join("cleanup"));
            roots.push(parent.join("cleanup"));
        }
    }
    roots
}

/// Directory of the newest usable model: `cleanup_int8.onnx`, `tokenizer.json`
/// and the ONNX Runtime library, described by a manifest whose label schema
/// this binary understands. A model installed by an over-the-air update wins
/// over the bundled one as soon as it carries a higher version number.
/// Path to the ONNX Runtime library of the installed cleanup model, shared
/// with the optional punctuation stage (#748).
pub(crate) fn runtime_library_path() -> Option<PathBuf> {
    let dir = model_dir()?;
    let name = runtime_lib_name().ok()?;
    runtime_in(&dir, name)
}

pub(crate) fn model_dir() -> Option<PathBuf> {
    model_dir_with_prefix("ru-v")
}

/// Newest installed version of one family ("ru-v" or "en-v").
fn model_dir_with_prefix(prefix: &str) -> Option<PathBuf> {
    #[cfg(any(test, debug_assertions))]
    if let Some(path) = std::env::var_os("VOICEDECK_CLEANUP_MODEL_DIR") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() && has_model_files(&path) {
            return Some(path);
        }
    }
    let mut best: Option<(u32, PathBuf, String)> = None;
    for root in model_roots() {
        if let Some((version, dir, name)) = newest_in_root(&root, prefix) {
            if best.as_ref().is_none_or(|(known, _, _)| version > *known) {
                best = Some((version, dir, name));
            }
        }
    }
    best.map(|(_, dir, _)| dir)
}

/// Newest usable model of one family inside a single root. Split out from
/// [`model_dir_with_prefix`] so the listing and the loader share exactly one
/// definition of "usable": the files exist, the version parses, the manifest
/// matches this binary and a staging directory is never picked.
fn newest_in_root(root: &Path, prefix: &str) -> Option<(u32, PathBuf, String)> {
    let entries = fs::read_dir(root).ok()?;
    let mut best: Option<(u32, PathBuf, String)> = None;
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !name.starts_with(prefix) {
            continue;
        }
        if name.contains("-staging-") {
            // Half-downloaded version, never load it.
            continue;
        }
        let Some(version) = version_number(&name) else {
            continue;
        };
        let dir = entry.path();
        if !dir.is_dir() || !has_model_files(&dir) {
            continue;
        }
        let schema = match trusted_manifest_for(&dir) {
            Ok(manifest) => label_schema_of(&manifest),
            Err(error) => {
                log::warn!("cleanup model {name} has no trusted manifest: {error}; skipping");
                continue;
            }
        };
        if schema != LABEL_SCHEMA {
            log::warn!("cleanup model {name} needs label schema {schema}, this build has {LABEL_SCHEMA}; skipping");
            continue;
        }
        if best.as_ref().is_none_or(|(known, _, _)| version > *known) {
            best = Some((version, dir, name));
        }
    }
    best
}

/// Version name of the model that would load right now.
pub(crate) fn installed_version() -> Option<String> {
    model_dir().and_then(|dir| {
        dir.file_name()
            .and_then(|name| name.to_str())
            .map(str::to_string)
    })
}

fn normalize_base(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

fn download_file(url: &str, dest: &Path, max_size: u64) -> Result<(), String> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .https_only(true)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(Duration::from_secs(120)))
            .build(),
    );
    let (response, _) = crate::egress::request_with_safe_redirects(
        &agent,
        url,
        crate::egress::Mode::ModelDownload,
        false,
        None,
    )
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

/// Download and activate one model version described by `manifest`. For an
/// over-the-air version `manifest_proof` carries `(signature, raw_body)` as
/// fetched and verified; the exact signed bytes and signature are stored next
/// to the files so later loads can verify them again without network.
fn install_version(
    version: &str,
    manifest: &Value,
    manifest_proof: Option<(&str, &str)>,
) -> Result<PathBuf, String> {
    let _guard = INSTALL_LOCK
        .lock()
        .map_err(|_| "cleanup install lock is poisoned".to_string())?;
    if version_number(version).is_none() || !safe_local_name(version) {
        return Err(format!("invalid cleanup model version: {version}"));
    }
    if label_schema_of(manifest) != LABEL_SCHEMA {
        return Err(format!(
            "{version} needs label schema {}, this build has {LABEL_SCHEMA}",
            label_schema_of(manifest)
        ));
    }
    let runtime_dir = crate::paths::runtime_dir()
        .ok_or_else(|| "application runtime directory is unavailable".to_string())?;
    let target = runtime_dir.join("cleanup").join(version);
    if has_model_files(&target) {
        if verify_model_files(&target).is_ok() {
            return Ok(target);
        }
        log::warn!("cleanup model {version} exists but failed verification; reinstalling");
        fs::remove_dir_all(&target)
            .map_err(|error| format!("remove corrupt {}: {error}", target.display()))?;
    }
    let runtime_name = runtime_lib_name()?;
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
    let staging = parent.join(format!("{version}-staging-{}", std::process::id()));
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
            if !safe_local_name(local_name) {
                return Err(format!("invalid cleanup file name: {local_name}"));
            }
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
            // Reuse an identical file from another installed version: the two
            // models share one ONNX Runtime.
            if kind == "runtime" {
                if let Some(existing) = parent
                    .read_dir()
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path().join(local_name))
                    .find(|candidate| {
                        candidate.is_file()
                            && std::fs::metadata(candidate)
                                .map(|meta| meta.len() == size)
                                .unwrap_or(false)
                    })
                {
                    if let Ok(actual) = crate::hash::sha256_file(&existing) {
                        if actual.eq_ignore_ascii_case(sha) {
                            fs::copy(&existing, &local_path)
                                .map_err(|error| format!("copy {}: {error}", existing.display()))?;
                            installed = true;
                        }
                    }
                }
            }
            for base in &bases {
                if installed {
                    break;
                }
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
        // Bundled manifests travel with the files for display; over-the-air
        // installs store the exact signed bytes and signature so later loads
        // can verify them again without the network.
        let (manifest_bytes, signature) = match manifest_proof {
            Some((signature, raw_body)) => (raw_body.as_bytes().to_vec(), Some(signature.trim())),
            None => (
                serde_json::to_vec_pretty(manifest)
                    .map_err(|error| format!("serialize cleanup manifest: {error}"))?,
                None,
            ),
        };
        fs::write(staging.join("manifest.json"), &manifest_bytes).map_err(|error| {
            format!("write {}: {error}", staging.join("manifest.json").display())
        })?;
        if let Some(signature) = signature {
            fs::write(staging.join("manifest.sig"), signature)
                .map_err(|error| format!("write manifest.sig: {error}"))?;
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
    prune_versions_locked(parent, version);
    Ok(target)
}

/// Delete cached versions older than the active one, plus staging leftovers
/// from an interrupted download.
/// A staging directory is considered abandoned only after this long without
/// any new files: a concurrent install may be downloading into it right now.
const STAGING_STALE_AFTER: Duration = Duration::from_secs(60 * 60);

fn staging_is_stale(path: &Path) -> bool {
    let now = std::time::SystemTime::now();
    let mut newest: Option<std::time::SystemTime> = None;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            if let Ok(modified) = entry.metadata().and_then(|meta| meta.modified()) {
                if newest.is_none_or(|current| modified > current) {
                    newest = Some(modified);
                }
            }
        }
    }
    // An empty staging directory has no file mtimes; fall back to its own.
    if newest.is_none() {
        newest = fs::metadata(path).and_then(|meta| meta.modified()).ok();
    }
    let Some(newest) = newest else {
        return false;
    };
    now.duration_since(newest)
        .is_ok_and(|age| age >= STAGING_STALE_AFTER)
}

/// Caller must hold `INSTALL_LOCK`.
fn prune_versions_locked(cleanup_root: &Path, active: &str) {
    let Some(active_number) = version_number(active) else {
        return;
    };
    let Ok(entries) = fs::read_dir(cleanup_root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let stale = if name.contains("-staging-") {
            // Only an abandoned download is garbage; a fresh staging directory
            // may belong to an install running concurrently.
            staging_is_stale(&path)
        } else if model_prefix(&name) == model_prefix(active) {
            // Only versions of the same language are pruned: «ru-v38» must
            // never delete a cached «en-v3» from another independent series.
            version_number(&name).is_some_and(|number| number < active_number)
        } else {
            false
        };
        if stale && name != active {
            match fs::remove_dir_all(&path) {
                Ok(()) => log::info!("removed old cleanup model {name}"),
                Err(error) => log::warn!("keep old cleanup model {name}: {error}"),
            }
        }
    }
}

fn prune_versions(cleanup_root: &Path, active: &str) {
    let Ok(_guard) = INSTALL_LOCK.lock() else {
        return;
    };
    prune_versions_locked(cleanup_root, active);
}

fn auto_install_allowed() -> bool {
    if cfg!(test) {
        std::env::var_os("VOICEDECK_CLEANUP_TEST_DOWNLOAD").is_some()
    } else {
        true
    }
}

/// Whether an installed model directory already covers the requested version.
fn installed_covers(dir: &Path, requested: u32) -> bool {
    dir.file_name()
        .and_then(|name| name.to_str())
        .and_then(version_number)
        .is_some_and(|installed| installed >= requested)
}

/// Installed directory for one model family, downloading the bundled version
/// when it is missing or newer than the installed one (a bundled upgrade must
/// replace an older cached model, while a higher over-the-air version still
/// wins over the bundled one).
fn ensure_model_dir_for(version: &str, manifest_json: &str) -> Option<PathBuf> {
    // An explicit override in tests and debug builds is final: never replace
    // it with a download, whatever version it happens to be named after.
    #[cfg(any(test, debug_assertions))]
    if let Some(path) = std::env::var_os("VOICEDECK_CLEANUP_MODEL_DIR") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() && has_model_files(&path) {
            return Some(path);
        }
    }
    let prefix = version
        .split('-')
        .next()
        .map(|part| format!("{part}-"))
        .unwrap_or_default();
    let family_prefix = format!("{prefix}v");
    let requested = version_number(version).unwrap_or(0);
    let installed = model_dir_with_prefix(&family_prefix);
    if let Some(dir) = &installed {
        if installed_covers(dir, requested) {
            if let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) {
                prune_versions(parent, &name.to_string_lossy());
            }
            return Some(dir.clone());
        }
    }
    if !auto_install_allowed() {
        return installed;
    }
    {
        let attempted =
            DOWNLOAD_ATTEMPTED.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
        let Ok(mut attempted) = attempted.lock() else {
            return installed;
        };
        if !attempted.insert(version.to_string()) {
            return installed;
        }
    }
    let manifest: Value = match serde_json::from_str(manifest_json) {
        Ok(manifest) => manifest,
        Err(error) => {
            log::warn!("cleanup manifest for {version} is broken: {error}");
            return installed;
        }
    };
    match install_version(version, &manifest, None) {
        Ok(dir) => {
            log::info!("cleanup model {version} installed to {}", dir.display());
            Some(dir)
        }
        Err(error) => {
            // Offline or a broken download: keep dictating with the model that
            // is already on disk instead of dropping to the rule-based path.
            log::warn!("cleanup model {version} auto-install skipped: {error}");
            installed
        }
    }
}

/// Verify the files we are about to load against the manifest embedded in the
/// binary. A tampered or damaged cache falls back to the rule-based cleanup
/// instead of loading an arbitrary ONNX file or dynamic library.
fn verify_model_files(dir: &Path) -> Result<PathBuf, String> {
    let manifest = trusted_manifest_for(dir)?;
    let runtime_name = runtime_lib_name()?;
    let files = manifest
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| "cleanup manifest missing files".to_string())?;
    let mut runtime_path = None;
    let mut runtime_check: Option<(PathBuf, u64, String)> = None;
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
        if !safe_local_name(local_name) {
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
        let path = if kind == "runtime" {
            runtime_in(dir, local_name).unwrap_or_else(|| dir.join(local_name))
        } else {
            dir.join(local_name)
        };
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
            runtime_check = Some((path.clone(), size, sha.to_string()));
            runtime_path = Some(path);
        }
    }
    // Re-hash the native runtime after the larger model files were checked so
    // the unchecked window before dlopen is as small as possible. The residual
    // path-based race stays documented in the audit issue: the ONNX loader
    // takes a path, not an already-open descriptor.
    if let Some((path, size, sha)) = &runtime_check {
        let meta = fs::symlink_metadata(path)
            .map_err(|e| format!("cleanup runtime {} unavailable: {e}", path.display()))?;
        if !meta.file_type().is_file() || meta.len() != *size {
            return Err(format!(
                "cleanup runtime {} changed before loading",
                path.display()
            ));
        }
        let actual = crate::hash::sha256_file(path)?;
        if !actual.eq_ignore_ascii_case(sha) {
            return Err(format!(
                "cleanup runtime {} failed the final SHA-256 check",
                path.display()
            ));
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

/// True when this CPU can run the neural Polish runtime. AVX2 is not
/// required; only x86 CPUs below SSE4.2 fall back to the rule-based Polish.
pub(crate) fn neural_polish_supported() -> bool {
    crate::cpu_guard::neural_support().supported()
}

/// Clean text with the built-in model. Returns `None` when the model cannot be
/// installed/loaded or inference fails; callers then keep the rule-based
/// fallback.
pub(crate) fn cleanup_text(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    // Safety net for pre-2008 x86 CPUs: do not load the ONNX runtime without
    // SSE4.2, use the rule-based Polish instead (no AVX2 requirement anywhere).
    if !neural_polish_supported() {
        static WARNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        WARNED.get_or_init(|| {
            log::warn!(
                "cleanup model skipped: CPU lacks SSE4.2; using the rule-based Polish fallback"
            );
        });
        return None;
    }
    let (version, manifest) = if has_russian_text(text) {
        (CLEANUP_MODEL_VERSION, MANIFEST_JSON)
    } else if has_english_text(text) {
        (EN_MODEL_VERSION, EN_MANIFEST_JSON)
    } else {
        return None;
    };
    let dir = ensure_model_dir_for(version, manifest)?;
    let runtimes = RUNTIMES.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    let mut guard = runtimes.lock().ok()?;
    if !guard.contains_key(&dir) {
        match load(&dir) {
            Ok(runtime) => {
                guard.insert(dir.clone(), runtime);
            }
            Err(error) => {
                log::warn!("cleanup model not loaded from {}: {error}", dir.display());
                // Only a cache that fails verification is removed and repaired
                // on the next dictation; a runtime load failure (e.g. missing
                // CPU feature) must not trigger a download loop.
                if verify_model_files(&dir).is_err() {
                    let _ = fs::remove_dir_all(&dir);
                    if let Some(attempted) = DOWNLOAD_ATTEMPTED.get() {
                        if let Ok(mut set) = attempted.lock() {
                            set.remove(version);
                        }
                    }
                }
                return None;
            }
        }
    }
    let runtime = guard.get_mut(&dir)?;
    match runtime.cleanup(text) {
        Ok(cleaned) => Some(cleaned),
        Err(error) => {
            log::warn!("cleanup model inference failed: {error}");
            None
        }
    }
}

/// English text without enough Cyrillic for the Russian model.
fn has_english_text(text: &str) -> bool {
    text.chars().any(|ch| ch.is_ascii_alphabetic())
}

/// What the Studio shows about the cleanup model.
#[derive(serde::Serialize, Clone)]
pub struct CleanupModelStatus {
    /// Version that would load right now.
    pub installed: Option<String>,
    /// Version this binary was built with.
    pub bundled: String,
    /// Installed models per language family, newest per family.
    pub models: Vec<CleanupModelInfo>,
    /// Unix seconds of the last successful index check.
    pub last_check: Option<i64>,
    pub error: Option<String>,
    /// Whether this CPU can load the neural Polish runtime; false means the
    /// rule-based Polish runs instead (x86 CPUs below SSE4.2).
    pub neural_supported: bool,
}

fn update_index_url() -> Option<String> {
    let manifest: Value = serde_json::from_str(MANIFEST_JSON).ok()?;
    manifest
        .get("update_url")
        .and_then(Value::as_str)
        .filter(|url| url.starts_with("https://"))
        .map(str::to_string)
}

fn last_check_path() -> Option<PathBuf> {
    crate::paths::runtime_dir().map(|dir| dir.join("cleanup").join("last-update-check"))
}

fn last_check() -> Option<i64> {
    let path = last_check_path()?;
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn write_last_check(stamp: i64) {
    let Some(path) = last_check_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, stamp.to_string());
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `min_app` guard: a newer model may need a newer binary to interpret it.
fn app_is_new_enough(min_app: &str) -> bool {
    fn parse(version: &str) -> Vec<u32> {
        version
            .trim()
            .split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    }
    parse(env!("CARGO_PKG_VERSION")) >= parse(min_app)
}

fn fetch_text(url: &str, limit: u64) -> Result<String, String> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .https_only(true)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .build(),
    );
    let (response, _) = crate::egress::request_with_safe_redirects(
        &agent,
        url,
        crate::egress::Mode::ModelDownload,
        false,
        None,
    )
    .map_err(|error| format!("request {url}: {error}"))?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("request {url}: HTTP {status}"));
    }
    if !response.get_uri().to_string().starts_with("https://") {
        return Err(format!("request {url}: non-HTTPS redirect"));
    }
    let mut body = String::new();
    response
        .into_body()
        .into_reader()
        .take(limit.saturating_add(1))
        .read_to_string(&mut body)
        .map_err(|error| format!("read {url}: {error}"))?;
    if body.len() as u64 > limit {
        return Err(format!("{url}: response is larger than expected"));
    }
    Ok(body)
}

/// Fetch the index and verify its detached minisign signature with the key
/// embedded in this build. The index selects and hashes a native runtime
/// library, so an unsigned index must never be trusted, whatever HTTPS says
/// about its origin: whoever can replace the release asset would otherwise
/// get code execution.
fn fetch_signed_index(url: &str) -> Result<(Value, String, String), String> {
    let signature = fetch_text(&format!("{url}.sig"), MAX_UPDATE_SIG_BYTES)?;
    let body = fetch_text(url, MAX_UPDATE_INDEX_BYTES)?;
    crate::model_registry::verify_signed_bytes(
        body.as_bytes(),
        &signature,
        &[include_str!("catalog.pub")],
    )?;
    let value = serde_json::from_str(&body).map_err(|error| format!("parse {url}: {error}"))?;
    Ok((value, body, signature))
}

/// Download a newer model when the published index offers one. Returns the
/// installed version, or `None` when the current one is already the newest.
pub(crate) fn check_update(force: bool) -> Result<Option<String>, String> {
    let url = update_index_url().ok_or_else(|| "no update channel configured".to_string())?;
    if !force {
        if let Some(stamp) = last_check() {
            if now_secs().saturating_sub(stamp) < UPDATE_CHECK_SECS as i64 {
                return Ok(None);
            }
        }
    }
    let (index, raw_index, signature) = fetch_signed_index(&url)?;
    let model = index
        .get("model")
        .and_then(Value::as_str)
        .ok_or_else(|| "update index has no model version".to_string())?;
    if index.get("files").and_then(Value::as_array).is_none() {
        return Err("update index has no files".to_string());
    }
    let schema = label_schema_of(&index);
    if schema != LABEL_SCHEMA {
        return Err(format!(
            "{model} needs label schema {schema}, this build has {LABEL_SCHEMA}"
        ));
    }
    if let Some(min_app) = index.get("min_app").and_then(Value::as_str) {
        if !app_is_new_enough(min_app) {
            log::info!("cleanup model {model} needs app {min_app} or newer; skipping");
            return Ok(None);
        }
    }
    let new_number =
        version_number(model).ok_or_else(|| format!("invalid model version: {model}"))?;
    // Compare against the installed model of the *same* language: Russian
    // numbers and English numbers are independent series, so an English
    // index would never beat an installed ru-v37 otherwise.
    let current = model_dir_with_prefix(model_prefix(model))
        .and_then(|dir| {
            dir.file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
        })
        .and_then(|name| version_number(&name))
        .unwrap_or(0);
    if new_number <= current {
        // A valid index saying "nothing newer" is a completed check.
        write_last_check(now_secs());
        return Ok(None);
    }
    install_version(model, &index, Some((&signature, &raw_index)))?;
    write_last_check(now_secs());
    log::info!("cleanup model updated to {model}");
    Ok(Some(model.to_string()))
}

/// Whether the per-session background check may run: never before a model
/// exists, and never while the user turned automatic update checks off, so
/// that switch covers every kind of background request (#699).
fn background_update_allowed(model_installed: bool, update_checks_enabled: bool) -> bool {
    model_installed && update_checks_enabled
}

/// One background check per session, never before a model exists and never
/// in a way that could block dictation.
pub(crate) fn background_update_check(app: &tauri::AppHandle) {
    let enabled = crate::settings::load(app)
        .update_checks_enabled
        .unwrap_or(true);
    if !background_update_allowed(model_dir().is_some(), enabled) {
        return;
    }
    match check_update(false) {
        Ok(Some(version)) => log::info!("cleanup model {version} installed in the background"),
        Ok(None) => {}
        Err(error) => log::info!("cleanup update check skipped: {error}"),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn cleanup_model_status() -> CleanupModelStatus {
    CleanupModelStatus {
        installed: installed_version(),
        bundled: CLEANUP_MODEL_VERSION.to_string(),
        models: installed_models(),
        last_check: last_check(),
        error: None,
        neural_supported: neural_polish_supported(),
    }
}

/// Manual check from the Studio: installs a newer model and returns its
/// version, or `None` when the current one is already the newest.
#[tauri::command(rename_all = "snake_case")]
pub async fn check_cleanup_update(window: tauri::Window) -> Result<Option<String>, String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(|| check_update(true))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_tests_never_pick_up_a_model_from_the_user_profile() {
        // #737: an ordinary cargo test runs on the rule-based cleanup whatever
        // model is installed on the machine. A real model is an explicit
        // opt-in through VOICEDECK_CLEANUP_MODEL_DIR.
        if std::env::var_os("VOICEDECK_CLEANUP_MODEL_DIR").is_none() {
            assert!(
                super::model_dir().is_none(),
                "tests must not read a cleanup model from the user profile: {:?}",
                super::model_dir()
            );
        }
    }

    #[test]
    fn background_cleanup_check_follows_the_update_switch() {
        // #699: turning off automatic update checks must silence this
        // request too, and nothing is checked before a model exists.
        assert!(super::background_update_allowed(true, true));
        assert!(!super::background_update_allowed(true, false));
        assert!(!super::background_update_allowed(false, true));
    }

    #[test]
    fn stale_model_cache_is_removed_but_current_kept() {
        let root = std::env::temp_dir().join(format!("vd-cleanup-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let keep = root.join("ru-v20");
        let stale = root.join("ru-v19");
        let staging = root.join("ru-v19-staging-42");
        let fresh_staging = root.join("ru-v21-staging-7");
        let newer = root.join("ru-v21");
        let english = root.join("en-v3");
        let foreign = root.join("custom-models");
        for dir in [
            &keep,
            &stale,
            &staging,
            &fresh_staging,
            &newer,
            &english,
            &foreign,
        ] {
            std::fs::create_dir_all(dir).expect("create dir");
        }
        std::fs::write(keep.join("cleanup_int8.onnx"), b"current").expect("write");
        std::fs::write(stale.join("cleanup_int8.onnx"), b"stale").expect("write");
        let old_part = staging.join("part");
        std::fs::write(&old_part, b"staging").expect("write");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
        std::fs::File::options()
            .write(true)
            .open(&old_part)
            .expect("open part")
            .set_modified(old)
            .expect("set mtime");
        std::fs::write(fresh_staging.join("part"), b"active").expect("write");
        std::fs::write(newer.join("cleanup_int8.onnx"), b"newer").expect("write");
        std::fs::write(english.join("cleanup_int8.onnx"), b"english").expect("write");
        std::fs::write(foreign.join("notes.txt"), b"keep").expect("write");
        super::prune_versions(&root, "ru-v20");
        assert!(keep.join("cleanup_int8.onnx").is_file());
        assert!(!stale.exists());
        assert!(!staging.exists());
        // A fresh staging directory may belong to an install running right now.
        assert!(fresh_staging.join("part").is_file());
        // A newer cache is never touched: the loader may already prefer it.
        assert!(newer.join("cleanup_int8.onnx").is_file());
        // Another language has its own version series and must survive.
        assert!(english.join("cleanup_int8.onnx").is_file());
        assert!(foreign.join("notes.txt").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bundled_manifest_ignores_a_tampered_directory_copy() {
        let root = std::env::temp_dir().join(format!("vd-cleanup-manifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bundled = root.join("ru-v38");
        let ota = root.join("ru-v99");
        std::fs::create_dir_all(&bundled).expect("create bundled");
        std::fs::create_dir_all(&ota).expect("create ota");
        let fake = r#"{"files":[{"kind":"model","local_name":"evil.onnx","size":1,"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}]}"#;
        std::fs::write(bundled.join("manifest.json"), fake).expect("write bundled");
        std::fs::write(ota.join("manifest.json"), fake).expect("write ota");

        let manifest = super::trusted_manifest_for(&bundled).expect("bundled manifest");
        assert_eq!(manifest["files"][0]["local_name"], "cleanup_int8.onnx");
        assert!(!manifest.to_string().contains("evil.onnx"));
        // An over-the-air version without a detached signature is rejected.
        assert!(super::trusted_manifest_for(&ota).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn model_file_names_cannot_escape_their_directory() {
        assert!(super::safe_local_name("cleanup_int8.onnx"));
        assert!(super::safe_local_name("tokenizer.json"));
        assert!(!super::safe_local_name("../evil.onnx"));
        assert!(!super::safe_local_name("sub/evil.onnx"));
        assert!(!super::safe_local_name(".."));
        assert!(!super::safe_local_name(""));
    }

    #[test]
    fn version_numbers_come_from_the_name_suffix() {
        assert_eq!(super::version_number("ru-v37"), Some(37));
        assert_eq!(super::version_number("ru-v9"), Some(9));
        assert_eq!(super::version_number("custom-models"), None);
        assert_eq!(super::version_number("ru-v"), None);
        assert_eq!(super::model_prefix("ru-v37"), "ru-v");
        assert_eq!(super::model_prefix("en-v3"), "en-v");
        assert_eq!(super::model_prefix("en-v"), "en-v");
    }

    #[test]
    fn display_names_read_like_product_names() {
        assert_eq!(super::display_name("ru-v37"), "VoiceDeck_RUv37");
        assert_eq!(super::display_name("en-v3"), "VoiceDeck_ENv3");
        assert_eq!(super::display_name("multi-v1"), "VoiceDeck_Multiv1");
        assert_eq!(super::display_name("ru-v"), "VoiceDeck_RUv");
        assert_eq!(super::display_name("odd"), "VoiceDeck_odd");
    }

    #[test]
    fn installed_models_list_one_entry_per_language() {
        let root = std::env::temp_dir().join(format!("vd-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let runtime = super::runtime_lib_name().expect("runtime name for this platform");
        for (dir, files) in [
            (
                "ru-v38",
                vec![("cleanup_int8.onnx", 100u64), ("tokenizer.json", 50)],
            ),
            (
                "ru-v37",
                vec![("cleanup_int8.onnx", 10u64), ("tokenizer.json", 10)],
            ),
            (
                "en-v3",
                vec![("cleanup_int8.onnx", 30u64), ("tokenizer.json", 20)],
            ),
            ("ru-v39-staging-7", vec![("cleanup_int8.onnx", 999u64)]),
            ("other", vec![("cleanup_int8.onnx", 1u64)]),
        ] {
            let path = root.join(dir);
            std::fs::create_dir_all(&path).expect("dir");
            std::fs::write(path.join(runtime), b"runtime").expect("runtime");
            for (name, size) in files {
                std::fs::write(path.join(name), vec![0u8; size as usize]).expect("file");
            }
        }
        let models = super::models_in_root(&root);
        assert_eq!(models.len(), 2, "one entry per language family");
        let ru = &models[0];
        assert_eq!(ru.model, "ru-v38", "the newest usable version wins");
        assert_eq!(ru.display, "VoiceDeck_RUv38");
        assert_eq!(ru.language, "ru");
        assert!(ru.bundled, "ru-v38 is the compiled-in version");
        assert!(ru.bytes >= 100 + 50, "size covers the model files");
        let en = &models[1];
        assert_eq!(en.display, "VoiceDeck_ENv3");
        assert_eq!(en.language, "en");
        assert!(en.bundled, "en-v3 is the compiled-in version");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bundled_model_replaces_an_older_installed_one() {
        use std::path::Path;
        assert!(super::installed_covers(Path::new("/models/ru-v38"), 38));
        assert!(super::installed_covers(Path::new("/models/ru-v39"), 38));
        assert!(!super::installed_covers(Path::new("/models/ru-v37"), 38));
        assert!(!super::installed_covers(Path::new("/models/custom"), 38));
    }

    /// Opt-in probe: run the English model over sample sentences.
    /// `VD_EN_MODEL_DIR` must hold `cleanup_int8.onnx`, `tokenizer.json` and
    /// the ONNX Runtime library.
    #[test]
    #[ignore = "needs the English model directory in VD_EN_MODEL_DIR"]
    fn english_model_probe() {
        let Ok(dir) = std::env::var("VD_EN_MODEL_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        let lib = std::fs::read_dir(&dir)
            .expect("model dir")
            .flatten()
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("libonnxruntime"))
            })
            .expect("ONNX Runtime library");
        let mut runtime = cleanup_core::onnx::CleanupRuntime::load(
            &dir.join("cleanup_int8.onnx"),
            &dir.join("tokenizer.json"),
            Some(&lib),
            2,
        )
        .expect("english runtime");
        // The repair shape is the hardest one to read from output alone: dump the
        // labels too, so a regression points at the model or at the decoder.
        let repair_probe = "i sent the report to anna no olga yesterday";
        if let Ok(labels) = runtime.predict_labels(repair_probe) {
            for (unit, label) in cleanup_core::decoder::extract_units(repair_probe)
                .iter()
                .zip(labels.iter())
            {
                println!(
                    "LABEL {:12} delete={:14} case={:10}",
                    unit.text, label.delete, label.case
                );
            }
        }
        for text in [
            "the film titled number one was released in 2019",
            "uh i think um we should meet on monday",
            "we need milk bread and cheese",
            "what time does the train leave",
            "where is the nearest station",
            "is the office open on sunday",
            "can you send me the file",
            "how does this thing work",
            "i sent the report to anna no olga yesterday",
            "i sent the report to anna yesterday",
            "we met olga at the office",
            "the contract with globex is ready",
            "hello my name is john and i work at acme",
            "we discussed the budget and the schedule",
            "uh so i think um we should probably meet on monday or maybe tuesday",
            "the report is called number one and it was sent to olga yesterday",
            "what time does the meeting start and where is it",
            "can you ask anna no olga whether the contract is ready",
        ] {
            match runtime.cleanup(text) {
                Ok(cleaned) => println!(
                    "IN : {text}
OUT: {cleaned}
"
                ),
                Err(error) => println!(
                    "IN : {text}
ERR: {error}
"
                ),
            }
        }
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
            .join("VoiceDeck/runtime/cleanup")
            .join(super::CLEANUP_MODEL_VERSION)
            .join("cleanup_int8.onnx")
            .is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
