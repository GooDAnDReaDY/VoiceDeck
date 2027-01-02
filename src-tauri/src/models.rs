//! Model catalog and downloader: curated manifest (embedded), resumable
//! downloads with live progress events, SHA-256 verification on
//! completion, and install/delete management in the app data dir.
//!
//! Catalog file data (hashes/sizes/revisions) is derived from the
//! MIT-licensed Handy catalog; per-language quality numbers are our
//! curated WER estimates.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{Emitter, Manager};

use crate::hash::sha256_file;

#[derive(Deserialize)]
pub struct Catalog {
    pub models: Vec<CatalogModel>,
}

#[derive(Deserialize, Clone, Serialize)]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    pub description: String,
    pub family: String,
    pub license: String,
    pub parameters: String,
    pub languages: Vec<String>,
    pub capabilities: Capabilities,
    /// Approximate WER percent per language (lower is better; null = n/a).
    pub quality_wer_pct: serde_json::Value,
    /// User-facing quality score 1-10 per language.
    #[serde(default)]
    pub quality_score: serde_json::Value,
    pub recommended_for: Vec<String>,
    pub file: CatalogFile,
    /// Additional files the engine needs (for example TinyASR's Silero VAD
    /// and tinylid models). Downloaded and verified in the same job as the
    /// primary model file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_files: Vec<CatalogFile>,
}

#[derive(Deserialize, Clone, Serialize)]
pub struct Capabilities {
    pub translate: bool,
    #[serde(rename = "languageDetection")]
    pub language_detection: bool,
    /// Native transcribe.cpp Stream API support (#133).
    #[serde(default)]
    pub streaming: bool,
    /// The model's output already contains punctuation (#323).
    #[serde(default)]
    pub punctuation: bool,
    /// The model's output already contains capitalization (#323).
    #[serde(default)]
    pub capitalization: bool,
}

#[derive(Deserialize, Clone, Serialize)]
pub struct CatalogFile {
    pub repository: String,
    pub revision: String,
    pub filename: String,
    /// Local file name when the upstream filename collides (for example two
    /// ggml-model-q5_0.bin Whisper fine-tunes); absent means `filename`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored_as: Option<String>,
    pub size: u64,
    pub sha256: String,
}

impl CatalogFile {
    pub fn local_name(&self) -> &str {
        self.stored_as.as_deref().unwrap_or(&self.filename)
    }
}

/// A catalog file may only name one plain file inside the models directory.
fn valid_stored_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name != "."
        && name != ".."
        && !name.starts_with('.')
        && !name.contains('/')
        && !name.contains('\\')
        && !name.chars().any(|ch| ch.is_control())
}

/// A user-supplied GGUF model. Persisted in settings.json and merged into the
/// model list next to the curated catalog.
#[derive(Deserialize, Clone, Serialize)]
pub struct CustomModel {
    pub id: String,
    pub name: String,
    /// Normalized direct download URL (Hugging Face blob links become resolve links).
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub languages: Vec<String>,
    /// Known/learned size in bytes (0 until probed).
    #[serde(default)]
    pub size: u64,
    /// Optional expected SHA-256; when empty the hash is computed and stored after download.
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub added_at: u64,
}

impl CustomModel {
    fn to_status(
        &self,
        dir: &std::path::Path,
        active: Option<&str>,
        downloading: bool,
        downloaded_bytes: u64,
    ) -> ModelStatus {
        let path = dir.join(&self.filename);
        ModelStatus {
            id: self.id.clone(),
            name: self.name.clone(),
            description: String::new(),
            family: "custom".into(),
            license: "custom".into(),
            parameters: "custom".into(),
            languages: self.languages.clone(),
            capabilities: Capabilities {
                translate: false,
                language_detection: false,
                streaming: false,
                punctuation: false,
                capitalization: false,
            },
            quality_wer_pct: serde_json::json!({}),
            quality_score: serde_json::json!({}),
            recommended_for: vec![],
            filename: self.filename.clone(),
            size: self.size,
            installed: path.exists(),
            active: is_active_model(active, &path),
            downloading,
            downloaded_bytes,
            custom: true,
            url: Some(self.url.clone()),
        }
    }
}

/// Punctuation/capitalization capabilities of an active model file.
/// Custom and local models carry no catalog metadata: `None` means unknown
/// (the cleanup-skip rule must treat unknown as "does not punctuate").
pub(crate) fn text_capabilities_for_path(
    app: &tauri::AppHandle,
    path: &str,
) -> Option<(bool, bool)> {
    let dir = models_dir(app).ok()?;
    let custom: Vec<String> = crate::settings::load(app)
        .custom_models
        .unwrap_or_default()
        .into_iter()
        .map(|model| model.filename)
        .collect();
    catalog_capabilities_for_path(&dir, &custom, std::path::Path::new(path))
}

fn catalog_capabilities_for_path(
    dir: &std::path::Path,
    custom_filenames: &[String],
    path: &std::path::Path,
) -> Option<(bool, bool)> {
    let name = path.file_name()?.to_string_lossy().to_string();
    let model = catalog()
        .models
        .iter()
        .find(|model| model.file.local_name() == name)?;
    // Only the exact catalog path in the managed models directory carries
    // catalog metadata: a local/cache copy with the same basename is unknown.
    let expected = dir.join(model.file.local_name());
    if !same_path(&canonical_path(path), &canonical_path(&expected)) {
        return None;
    }
    if custom_filenames
        .iter()
        .any(|filename| filename == model.file.local_name())
    {
        return None;
    }
    Some((
        model.capabilities.punctuation,
        model.capabilities.capitalization,
    ))
}

/// Languages declared for a catalog model file; custom/local models have no
/// catalog language metadata and return an empty list.
pub(crate) fn catalog_languages_for_path(path: &str) -> Vec<String> {
    let Some(name) = std::path::Path::new(path).file_name() else {
        return Vec::new();
    };
    let name = name.to_string_lossy();
    catalog()
        .models
        .iter()
        .find(|model| model.file.local_name() == name)
        .map(|model| model.languages.clone())
        .unwrap_or_default()
}

pub fn catalog() -> &'static Catalog {
    use std::sync::OnceLock;
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        crate::model_registry::verify_embedded()
            .expect("embedded model catalog registry signature must verify");
        let catalog: Catalog = serde_json::from_str(include_str!("catalog.json"))
            .expect("embedded catalog.json must parse");
        for model in &catalog.models {
            for file in std::iter::once(&model.file).chain(model.extra_files.iter()) {
                let name = file.local_name();
                assert!(
                    valid_stored_name(name),
                    "invalid stored file name in catalog entry {}: {name:?}",
                    model.id
                );
            }
        }
        catalog
    })
}

pub(crate) fn default_models_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))
        .map(|dir| dir.join("models"))
}

/// The custom models folder from settings (#462), if any. This reads settings:
/// code that holds the settings lock must take the folder from its own
/// snapshot through [`models_dir_with`] instead (#656).
fn custom_models_dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    custom_models_dir_from(crate::settings::load(app).models_dir.as_deref())
}

fn custom_models_dir_from(value: Option<&str>) -> Option<PathBuf> {
    value
        .filter(|value| !value.trim().is_empty())
        .map(|value| PathBuf::from(value.trim()))
}

fn prepare_models_dir(dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("create models dir: {e}"))?;
    let _ = crate::paths::ensure_private_dir(dir);
    Ok(())
}

/// Effective models folder: the custom folder from settings when it is
/// usable, otherwise the default app data folder (a missing drive or a
/// permission change must not break startup or dictation).
pub fn models_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    models_dir_with(app, custom_models_dir(app))
}

/// [`models_dir`] with the custom folder supplied by the caller, so a caller
/// that already loaded settings does not read them a second time.
pub(crate) fn models_dir_with(
    app: &tauri::AppHandle,
    custom: Option<PathBuf>,
) -> Result<PathBuf, String> {
    if let Some(custom) = custom {
        match prepare_models_dir(&custom) {
            Ok(()) => return Ok(custom),
            Err(e) => log::warn!(
                "custom models folder {} is unavailable ({e}); using the default folder",
                custom.display()
            ),
        }
    }
    let dir = default_models_dir(app)?;
    prepare_models_dir(&dir)?;
    Ok(dir)
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ModelsDirInfo {
    pub current: String,
    pub default_dir: String,
    pub custom: bool,
    pub size_bytes: u64,
    pub free_bytes: Option<u64>,
    pub files: usize,
}

fn dir_stats(dir: &std::path::Path) -> (u64, usize) {
    let mut bytes = 0u64;
    let mut files = 0usize;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten().filter(|entry| {
            entry
                .file_type()
                .map(|kind| kind.is_file())
                .unwrap_or(false)
        }) {
            if let Ok(meta) = entry.metadata() {
                bytes = bytes.saturating_add(meta.len());
                files += 1;
            }
        }
    }
    (bytes, files)
}

fn models_dir_info_for(app: &tauri::AppHandle, current: &std::path::Path) -> ModelsDirInfo {
    let default_dir = default_models_dir(app)
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (size_bytes, files) = dir_stats(current);
    ModelsDirInfo {
        current: current.to_string_lossy().into_owned(),
        default_dir,
        custom: custom_models_dir(app)
            .map(|custom| custom == current)
            .unwrap_or(false),
        size_bytes,
        free_bytes: crate::paths::disk_free_bytes(current),
        files,
    }
}

#[tauri::command]
pub fn get_models_dir(app: tauri::AppHandle) -> Result<ModelsDirInfo, String> {
    let dir = models_dir(&app)?;
    Ok(models_dir_info_for(&app, &dir))
}

fn same_dir(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Parse the requested folder: empty resets to the default folder; anything
/// else must be an absolute path.
fn parse_models_dir_target(raw: Option<&str>) -> Result<Option<PathBuf>, String> {
    let value = raw.map(str::trim).unwrap_or("");
    if value.is_empty() {
        return Ok(None);
    }
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err(format!("models folder must be an absolute path: {value}"));
    }
    Ok(Some(path))
}

/// Rewrite an active-model path that lives inside the old folder.
fn rebase_path(active: &str, from: &std::path::Path, to: &std::path::Path) -> Option<String> {
    let path = std::path::Path::new(active);
    let rel = path.strip_prefix(from).ok()?;
    Some(to.join(rel).to_string_lossy().into_owned())
}

fn move_one(src: &std::path::Path, dest: &std::path::Path) -> std::io::Result<()> {
    match std::fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::copy(src, dest)?;
            std::fs::remove_file(src)
        }
    }
}

/// Move every top-level file from `from` to `to`. Refuses to overwrite an
/// existing file; renames when possible, otherwise copies then removes.
/// On failure the files already moved are put back.
fn move_model_files_tracked(
    from: &std::path::Path,
    to: &std::path::Path,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    if same_dir(from, to) {
        return Ok(Vec::new());
    }
    if to.starts_with(from) || from.starts_with(to) {
        return Err("choose a folder outside the current models folder".into());
    }
    prepare_models_dir(to)?;
    let entries: Vec<(PathBuf, PathBuf)> = std::fs::read_dir(from)
        .map_err(|e| format!("read {}: {e}", from.display()))?
        .flatten()
        .filter(|entry| {
            entry
                .file_type()
                .map(|kind| kind.is_file())
                .unwrap_or(false)
        })
        .map(|entry| {
            let name = entry.file_name();
            (entry.path(), to.join(&name))
        })
        .collect();
    for (_, dest) in &entries {
        if dest.exists() {
            return Err(format!(
                "a file with the same name already exists in the target folder: {}",
                dest.display()
            ));
        }
    }
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (src, dest) in &entries {
        match move_one(src, dest) {
            Ok(()) => moved.push((src.clone(), dest.clone())),
            Err(e) => {
                for (s, d) in moved.iter().rev() {
                    if let Err(rollback) = move_one(d, s) {
                        log::error!("models folder: rollback {} failed: {rollback}", s.display());
                    }
                }
                return Err(format!("move {}: {e}", src.display()));
            }
        }
    }
    Ok(moved)
}

#[cfg(test)]
fn move_model_files(from: &std::path::Path, to: &std::path::Path) -> Result<usize, String> {
    move_model_files_tracked(from, to).map(|moved| moved.len())
}

/// Move files and persist the new folder. If persistence fails after the
/// physical move, every moved file is returned to the old folder (#590).
fn move_and_commit(
    from: &std::path::Path,
    to: &std::path::Path,
    persist: impl FnOnce() -> Result<(), String>,
) -> Result<usize, String> {
    let moved = move_model_files_tracked(from, to)?;
    if let Err(error) = persist() {
        for (src, dest) in moved.iter().rev() {
            if let Err(rollback) = move_one(dest, src) {
                log::error!(
                    "models folder: rollback {} after settings failure: {rollback}",
                    src.display()
                );
            }
        }
        return Err(error);
    }
    Ok(moved.len())
}

fn reload_restored_active_model(
    app: &tauri::AppHandle,
    em: &crate::engine_manager::EngineManager,
    mgr: &ModelsManager,
    active: Option<&str>,
) {
    let Some(active) = active.filter(|path| std::path::Path::new(path).is_file()) else {
        return;
    };
    if let Ok(mut current) = mgr.active_model.lock() {
        *current = Some(active.to_string());
    }
    if let Err(error) = crate::engine_manager::ensure_model_exclusive(app, em, active.to_string()) {
        log::warn!("models folder: could not reload the restored active model: {error}");
    }
}

#[tauri::command]
pub async fn set_models_dir(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: Option<String>,
) -> Result<ModelsDirInfo, String> {
    crate::require_studio(&window)?;
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || set_models_dir_impl(app2, path))
        .await
        .map_err(|e| format!("join: {e}"))?
}

fn set_models_dir_impl(
    app: tauri::AppHandle,
    path: Option<String>,
) -> Result<ModelsDirInfo, String> {
    let mgr = app.state::<ModelsManager>();
    let _dir_op = MODELS_DIR_LOCK
        .lock()
        .map_err(|_| "model directory lock poisoned")?;
    let downloads = mgr
        .cancels
        .lock()
        .map(|cancels| !cancels.is_empty())
        .unwrap_or(false);
    if downloads {
        return Err("a model download is running; wait for it to finish".into());
    }
    let busy = mgr
        .busy
        .lock()
        .map(|busy| !busy.is_empty())
        .unwrap_or(false);
    if busy {
        return Err("a model operation is running; wait for it to finish".into());
    }
    let current = models_dir(&app)?;
    let default_dir = default_models_dir(&app)?;
    let target = parse_models_dir_target(path.as_deref())?.unwrap_or_else(|| default_dir.clone());
    let is_default = same_dir(&target, &default_dir);
    let changing = !same_dir(&current, &target);
    if changing {
        let em = app.state::<crate::engine_manager::EngineManager>();
        let was_active = mgr
            .active_model
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .or_else(|| crate::settings::load(&app).active_model.clone());
        crate::engine_manager::unload_model(&em);
        let new_active = was_active
            .as_deref()
            .and_then(|active| rebase_path(active, &current, &target));
        let moved = match move_and_commit(&current, &target, || {
            crate::settings::update(&app, |s| {
                s.models_dir = if is_default {
                    None
                } else {
                    Some(target.to_string_lossy().into_owned())
                };
                if let Some(active) = new_active.as_ref() {
                    if s.active_model.as_deref() == was_active.as_deref() {
                        s.active_model = Some(active.clone());
                    }
                }
            })
        }) {
            Ok(moved) => moved,
            Err(error) => {
                reload_restored_active_model(&app, &em, &mgr, was_active.as_deref());
                return Err(error);
            }
        };
        log::info!(
            "models folder: moved {moved} files from {} to {}",
            current.display(),
            target.display()
        );
        if let Some(active) = new_active {
            if let Ok(mut a) = mgr.active_model.lock() {
                *a = Some(active.clone());
            }
            if std::path::Path::new(&active).is_file() {
                if let Err(e) = crate::engine_manager::ensure_model_exclusive(&app, &em, active) {
                    log::warn!("models folder: could not reload the active model: {e}");
                }
            }
        }
    } else {
        crate::settings::update(&app, |s| {
            s.models_dir = if is_default {
                None
            } else {
                Some(target.to_string_lossy().into_owned())
            };
        })?;
    }
    let _ = app.emit("models-refresh", ());
    let _ = app.emit("settings-changed", ());
    let now = models_dir(&app)?;
    Ok(models_dir_info_for(&app, &now))
}

#[derive(Serialize, Clone)]
pub struct ModelStatus {
    pub id: String,
    pub name: String,
    pub description: String,
    pub family: String,
    pub license: String,
    pub parameters: String,
    pub languages: Vec<String>,
    pub capabilities: Capabilities,
    pub quality_wer_pct: serde_json::Value,
    #[serde(default)]
    pub quality_score: serde_json::Value,
    pub recommended_for: Vec<String>,
    pub filename: String,
    pub size: u64,
    pub installed: bool,
    pub active: bool,
    pub downloading: bool,
    pub downloaded_bytes: u64,
    /// True for user-supplied models (not part of the curated catalog).
    #[serde(default)]
    pub custom: bool,
    /// Direct download URL for custom models.
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Default)]
pub struct ModelsManager {
    pub active_model: Mutex<Option<String>>,
    pub cancels: Arc<Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>>,
    pub progress: Arc<Mutex<std::collections::HashMap<String, u64>>>,
    /// Ids whose delete operation owns the terminal state. New downloads see
    /// this set and refuse to start while the file is being removed.
    pub busy: Arc<Mutex<std::collections::HashSet<String>>>,
}

struct BusyMarker {
    set: Arc<Mutex<std::collections::HashSet<String>>>,
    id: String,
}

impl Drop for BusyMarker {
    fn drop(&mut self) {
        if let Ok(mut set) = self.set.lock() {
            set.remove(&self.id);
        }
    }
}

fn release_download_state(sm: &ModelsManager, id: &str) {
    // Remove progress first and cancels last: once cancels is gone a new
    // download may register, and this thread must not touch the maps again.
    if let Ok(mut p) = sm.progress.lock() {
        p.remove(id);
    }
    if let Ok(mut c) = sm.cancels.lock() {
        c.remove(id);
    }
}

fn begin_busy(mgr: &ModelsManager, id: &str) -> Result<BusyMarker, String> {
    let mut set = mgr.busy.lock().map_err(|_| "model state poisoned")?;
    if !set.insert(id.to_string()) {
        return Err("model is already being deleted".into());
    }
    Ok(BusyMarker {
        set: Arc::clone(&mgr.busy),
        id: id.to_string(),
    })
}

/// Ask an in-flight download to stop and wait until its worker thread has
/// released the model id. Deleting a file while the download thread still owns
/// it leaves a race where the completed file is re-registered or overwritten.
fn stop_download_and_wait(mgr: &ModelsManager, id: &str) -> Result<(), String> {
    let flag = mgr
        .cancels
        .lock()
        .map_err(|_| "model cancel state poisoned")?
        .get(id)
        .cloned();
    let Some(flag) = flag else {
        return Ok(());
    };
    flag.store(true, Ordering::SeqCst);
    for _ in 0..50 {
        let busy = mgr
            .progress
            .lock()
            .map(|p| p.contains_key(id))
            .unwrap_or(false)
            || mgr
                .cancels
                .lock()
                .map(|c| c.contains_key(id))
                .unwrap_or(false);
        if !busy {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("download is still stopping; try again in a moment".into())
}

fn is_local_model_file(path: &std::path::Path) -> bool {
    let Some(name) = path.file_name().and_then(|e| e.to_str()) else {
        return false;
    };
    // TinyASR's downloaded support files and their unpacked sibling cache
    // (`tinyasr-tinylid.bin` etc.) are not user-selectable local models.
    // Only catalog-stored names are excluded so a custom `tinyasr-*.gguf`
    // model still appears in the local list.
    let lower = name.to_ascii_lowercase();
    let tinyasr_asset = catalog().models.iter().any(|model| {
        model.family == "tinyasr"
            && std::iter::once(&model.file)
                .chain(model.extra_files.iter())
                .any(|file| {
                    let stored = file.local_name().to_ascii_lowercase();
                    stored == lower || stored.strip_suffix(".gz") == Some(lower.as_str())
                })
    });
    if tinyasr_asset {
        return false;
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    if ext != "gguf" && ext != "bin" {
        return false;
    }
    if path.to_string_lossy().ends_with(".partial") {
        return false;
    }
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() >= 4 * 1024 * 1024)
        .unwrap_or(false)
}

fn walk_model_files(root: &std::path::Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 6 || out.len() >= 100 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= 100 {
            break;
        }
        let path = entry.path();
        if path.is_dir() {
            walk_model_files(&path, out, depth + 1);
        } else if is_local_model_file(&path) {
            out.push(path);
        }
    }
}

fn hf_cache_dir() -> Option<PathBuf> {
    if let Ok(hf) = std::env::var("HF_HUB_CACHE") {
        let p = PathBuf::from(hf);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(hf) = std::env::var("HF_HOME") {
        let p = PathBuf::from(hf).join("hub");
        if p.is_dir() {
            return Some(p);
        }
    }
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?
    } else {
        std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?
    };
    let p = PathBuf::from(home)
        .join(".cache")
        .join("huggingface")
        .join("hub");
    p.is_dir().then_some(p)
}

fn canonical_path(path: &std::path::Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

/// Absolute path without resolving the final symlink. This is the path the
/// user picked, and therefore the path deletion must remove.
fn entry_path(path: &std::path::Path) -> std::path::PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The same entry reached through an aliased parent directory. The final
/// component is kept intact, so a symlink stays distinguishable from its
/// target while `aliasdir/../real` and `real` compare equal.
fn entry_identity(path: &std::path::Path) -> std::path::PathBuf {
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    canonical_path(parent).join(path.file_name().unwrap_or_default())
}

fn entry_is_symlink(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// Local ids keep the selected entry (including a symlink) so `delete_model`
/// never has to guess which link the user chose. The shared lock key is
/// computed from the canonical target instead.
fn local_model_id(path: &std::path::Path) -> String {
    format!("local:{}", entry_path(path).to_string_lossy())
}

fn local_path_from_id(id: &str) -> Option<std::path::PathBuf> {
    id.strip_prefix("local:").map(std::path::PathBuf::from)
}

fn local_model_path(id: &str) -> Result<std::path::PathBuf, String> {
    let path = local_path_from_id(id).ok_or_else(|| format!("unknown model id: {id}"))?;
    if path.is_file() || entry_is_symlink(&path) {
        Ok(path)
    } else {
        Err("local model file not found".into())
    }
}

fn model_extension_ok(path: &std::path::Path) -> bool {
    let allowed = |candidate: &std::path::Path| {
        let ext_ok = candidate
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("gguf") || ext.eq_ignore_ascii_case("bin"))
            .unwrap_or(false);
        let tinyasr_ok = candidate
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.to_ascii_lowercase().ends_with(".tzf.gz"))
            .unwrap_or(false);
        ext_ok || tinyasr_ok
    };
    allowed(path) || allowed(&canonical_path(path))
}

/// A local model path must lie in the folders of the current settings. This
/// reads settings, so it must not be called while the settings lock is held;
/// the bundle import uses [`is_allowed_local_model_for`] with its own
/// snapshot instead (#656).
pub(crate) fn is_allowed_local_model(app: &tauri::AppHandle, path: &std::path::Path) -> bool {
    is_allowed_local_model_for(&crate::settings::load(app), default_models_dir(app), path)
}

/// [`is_allowed_local_model_in`] with the roots that follow a settings
/// snapshot: the models folder the user configured (#462) when it exists,
/// otherwise the default app data folder, plus the Hugging Face cache.
/// Deciding whether a path is trusted never reads settings and never creates
/// a directory, so the settings import may call it under its own lock (#656).
pub(crate) fn is_allowed_local_model_for(
    current: &crate::settings::Settings,
    default_dir: Result<PathBuf, String>,
    path: &std::path::Path,
) -> bool {
    let mut roots = Vec::new();
    if let Some(dir) = effective_models_dir(default_dir, current.models_dir.as_deref()) {
        roots.push(canonical_path(&dir));
    }
    if let Some(dir) = hf_cache_dir() {
        roots.push(canonical_path(&dir));
    }
    is_allowed_local_model_in(path, &roots)
}

/// The folder local models live in: the configured one, else the default one.
fn effective_models_dir(
    default_dir: Result<PathBuf, String>,
    custom: Option<&str>,
) -> Option<PathBuf> {
    custom_models_dir_from(custom)
        .filter(|dir| dir.is_dir())
        .or_else(|| default_dir.ok())
}

/// [`is_allowed_local_model`] against roots supplied by the caller.
pub(crate) fn is_allowed_local_model_in(path: &std::path::Path, roots: &[PathBuf]) -> bool {
    if !model_extension_ok(path) {
        return false;
    }
    if path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".tzf.gz"))
    {
        let known = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                catalog()
                    .models
                    .iter()
                    .any(|model| model.family == "tinyasr" && model.file.local_name() == name)
            });
        if !known {
            return false;
        }
    }
    if roots.is_empty() {
        return false;
    }
    let target = canonical_path(path);
    roots.iter().any(|root| target.starts_with(root))
}

fn known_model_id_for_target(
    dir: &std::path::Path,
    target: &std::path::Path,
    custom: &[CustomModel],
) -> Option<String> {
    if let Some(m) = catalog()
        .models
        .iter()
        .find(|m| same_path(&canonical_path(&dir.join(m.file.local_name())), target))
    {
        return Some(m.id.clone());
    }
    custom
        .iter()
        .find(|m| same_path(&canonical_path(&dir.join(&m.filename)), target))
        .map(|m| m.id.clone())
}

fn local_lock_key(target: &std::path::Path) -> String {
    format!("local:{}", target.to_string_lossy())
}

/// Remove exactly the selected entry. `remove_file` on a symlink unlinks the
/// link, never the shared target; `symlink_metadata` also handles broken links.
fn remove_file_entry(path: &std::path::Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => std::fs::remove_file(path).map_err(|e| format!("delete: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("delete: {e}")),
    }
}

/// One underlying file has one lock key: a catalog/custom id when the target
/// belongs to a known model, otherwise `local:<canonical target>`. The entry
/// path is deliberately not part of the key, so activation through an alias
/// and deletion through a symlink serialize together.
fn model_lock_key(app: &tauri::AppHandle, path: &std::path::Path) -> String {
    let target = canonical_path(path);
    if let Ok(dir) = models_dir(app) {
        let custom = crate::settings::load(app).custom_models.unwrap_or_default();
        if let Some(id) = known_model_id_for_target(&dir, &target, &custom) {
            return id;
        }
    }
    local_lock_key(&target)
}

/// True when the primary model file and all auxiliary files are present.
fn model_files_installed(dir: &std::path::Path, model: &CatalogModel) -> bool {
    dir.join(model.file.local_name()).is_file()
        && model
            .extra_files
            .iter()
            .all(|extra| dir.join(extra.local_name()).is_file())
}

fn is_active_model(active: Option<&str>, entry: &std::path::Path) -> bool {
    let Some(active) = active else {
        return false;
    };
    same_path(
        &canonical_path(std::path::Path::new(active)),
        &canonical_path(entry),
    )
}

/// Whether removing `entry` must clear the active model. Removing a symlink
/// leaves its target and sibling links usable; removing a regular file
/// invalidates every equivalent path to it.
fn deletion_clears_active(active: &str, entry: &std::path::Path) -> bool {
    let active_path = std::path::Path::new(active);
    if same_path(&entry_path(active_path), &entry_path(entry))
        || same_path(&entry_identity(active_path), &entry_identity(entry))
    {
        return true;
    }
    if entry_is_symlink(entry) {
        return false;
    }
    same_path(&canonical_path(active_path), &canonical_path(entry))
}

fn local_models(app: &tauri::AppHandle) -> Vec<PathBuf> {
    let Ok(dir) = models_dir(app) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    walk_model_files(&dir, &mut found, 0);
    if let Some(hf) = hf_cache_dir() {
        walk_model_files(&hf, &mut found, 0);
    }
    let mut known: std::collections::HashSet<String> = catalog()
        .models
        .iter()
        .map(|m| dir.join(m.file.local_name()).to_string_lossy().to_string())
        .collect();
    for custom in crate::settings::load(app).custom_models.unwrap_or_default() {
        known.insert(dir.join(&custom.filename).to_string_lossy().to_string());
    }
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .filter(|p| {
            let key = p.to_string_lossy().to_string();
            !known.contains(&key) && seen.insert(key)
        })
        .collect()
}

/// Hardware-aware catalog recommendations for the user's language.
type RankedEntry<'a> = ((i32, i64, i32, i64), f64, &'a CatalogModel);

#[derive(serde::Serialize)]
pub struct RecommendedModel {
    pub id: String,
    pub name: String,
    pub family: String,
    pub size_bytes: u64,
    pub reason: String,
    pub installed: bool,
}

#[tauri::command]
pub async fn recommend_models(app: tauri::AppHandle) -> Result<Vec<RecommendedModel>, String> {
    let mi = tauri::async_runtime::spawn_blocking(crate::app_commands::machine_info_inner)
        .await
        .map_err(|e| format!("machine info: {e}"))?;
    let s = crate::settings::load(&app);
    let lang = s
        .model_language
        .clone()
        .or_else(|| s.dictation_language.clone())
        .unwrap_or_else(|| "en".into());
    let dir = models_dir(&app)?;
    let vram = mi
        .gpus
        .iter()
        .map(|g| g.vram_total_bytes)
        .max()
        .unwrap_or(0);
    let disk = mi.disk_free_bytes.unwrap_or(u64::MAX);
    let ram = mi.total_ram_bytes.unwrap_or(u64::MAX);
    let mut ranked: Vec<RankedEntry> = catalog()
        .models
        .iter()
        .filter(|m| m.file.size > 0)
        .filter_map(|m| {
            let key = rank(m, Some(&lang), false)?;
            let size_gb = m.file.size as f64 / 1_073_741_824.0;
            let vram_gb = vram as f64 / 1_073_741_824.0;
            let vram_fit = if vram_gb > 0.0 {
                if size_gb <= vram_gb {
                    1.0
                } else {
                    0.0
                }
            } else {
                1.0
            };
            Some((key, vram_fit, m))
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut out = Vec::new();
    for (_, _, m) in ranked {
        if out.len() >= 6 {
            break;
        }
        let installed = model_files_installed(&dir, m);
        let model_size = catalog_model_size(m);
        let size_gb = model_size as f64 / 1_073_741_824.0;
        // Hard blocker: the download itself cannot be stored.
        if !installed && model_size > disk {
            continue;
        }
        let ram_gb = ram as f64 / 1_073_741_824.0;
        let mut notes: Vec<String> = Vec::new();
        if vram > 0 {
            let v_gb = vram as f64 / 1_073_741_824.0;
            if size_gb <= v_gb {
                notes.push("fits in VRAM".to_string());
            } else {
                notes.push("partial CPU offload".to_string());
            }
        }
        if size_gb > ram_gb / 4.0 {
            notes.push("needs more RAM".to_string());
        }
        if !installed && notes.iter().any(|n| n == "needs more RAM") {
            continue;
        }
        let mut reason = model_reason(m, Some(&lang));
        if !notes.is_empty() {
            reason.push_str(" · ");
            reason.push_str(&notes.join(", "));
        }
        out.push(RecommendedModel {
            id: m.id.clone(),
            name: m.name.clone(),
            family: m.family.clone(),
            size_bytes: model_size,
            reason,
            installed,
        });
    }
    Ok(out)
}

#[tauri::command]
pub fn list_models(
    app: tauri::AppHandle,
    mgr: tauri::State<'_, ModelsManager>,
) -> Result<Vec<ModelStatus>, String> {
    let dir = models_dir(&app)?;
    let active = mgr.active_model.lock().ok().and_then(|g| g.clone());
    let downloading = mgr
        .cancels
        .lock()
        .map_err(|_| "cancels poisoned")?
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let mut out = Vec::new();
    for m in &catalog().models {
        let path = dir.join(m.file.local_name());
        let installed = model_files_installed(&dir, m);
        let progress = mgr.progress.lock().ok().and_then(|g| g.get(&m.id).copied());
        out.push(ModelStatus {
            id: m.id.clone(),
            name: m.name.clone(),
            description: m.description.clone(),
            family: m.family.clone(),
            license: m.license.clone(),
            parameters: m.parameters.clone(),
            languages: m.languages.clone(),
            capabilities: m.capabilities.clone(),
            quality_wer_pct: m.quality_wer_pct.clone(),
            quality_score: m.quality_score.clone(),
            recommended_for: m.recommended_for.clone(),
            filename: m.file.local_name().to_string(),
            size: catalog_model_size(m),
            installed,
            active: is_active_model(active.as_deref(), &path),
            downloading: downloading.contains(&m.id),
            downloaded_bytes: progress.unwrap_or(0),
            custom: false,
            url: None,
        });
    }
    for m in crate::settings::load(&app)
        .custom_models
        .unwrap_or_default()
    {
        let progress = mgr.progress.lock().ok().and_then(|g| g.get(&m.id).copied());
        out.push(m.to_status(
            &dir,
            active.as_deref(),
            downloading.contains(&m.id),
            progress.unwrap_or(0),
        ));
    }
    for path in local_models(&app) {
        let path_str = path.to_string_lossy().to_string();
        let filename = path
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_else(|| path_str.clone());
        let name = path
            .file_stem()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_else(|| filename.clone());
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        out.push(ModelStatus {
            id: local_model_id(&path),
            name,
            description: "Local model file (auto-discovered from models folder or Hugging Face cache)".into(),
            family: "custom".into(),
            license: "custom".into(),
            parameters: "local".into(),
            languages: Vec::new(),
            capabilities: Capabilities {
                translate: false,
                language_detection: false,
                streaming: false,
                punctuation: false,
                capitalization: false,
            },
            quality_wer_pct: serde_json::json!({}),
            quality_score: serde_json::json!({}),
            recommended_for: Vec::new(),
            filename,
            size,
            installed: true,
            active: is_active_model(active.as_deref(), &path),
            downloading: false,
            downloaded_bytes: 0,
            custom: true,
            url: None,
        });
    }
    Ok(out)
}

fn find_custom(app: &tauri::AppHandle, id: &str) -> Option<CustomModel> {
    crate::settings::load(app)
        .custom_models
        .unwrap_or_default()
        .into_iter()
        .find(|m| m.id == id)
}

fn model_path(app: &tauri::AppHandle, id: &str) -> Result<(PathBuf, String, bool), String> {
    if id.starts_with("local:") {
        let path = local_model_path(id)?;
        if !is_allowed_local_model(app, &path) {
            return Err(
                "local model must be a .gguf, .bin or catalog .tzf.gz file inside the VoiceDeck or Hugging Face cache"
                    .into(),
            );
        }
        return Ok((path, "custom".into(), true));
    }
    if let Some(m) = catalog().models.iter().find(|m| m.id == id) {
        return Ok((
            models_dir(app)?.join(m.file.local_name()),
            m.family.clone(),
            false,
        ));
    }
    let c = find_custom(app, id).ok_or_else(|| format!("unknown model id: {id}"))?;
    Ok((models_dir(app)?.join(&c.filename), "custom".into(), true))
}

#[derive(Clone)]
struct DownloadFile {
    /// Local file name in the models directory.
    filename: String,
    url: String,
    /// Exact size from the catalog or a HEAD probe; None for unknown custom files.
    size: Option<u64>,
    /// Expected hash; None for custom files without a user-supplied checksum.
    sha256: Option<String>,
}

struct DownloadJob {
    id: String,
    /// Primary model file first, then any shared auxiliary files.
    files: Vec<DownloadFile>,
    family: String,
    custom: bool,
}

impl DownloadJob {
    fn primary(&self) -> &DownloadFile {
        &self.files[0]
    }

    fn total_known_size(&self) -> Option<u64> {
        let mut total = 0u64;
        for file in &self.files {
            total = total.checked_add(file.size?)?;
        }
        Some(total)
    }
}

fn catalog_model_size(model: &CatalogModel) -> u64 {
    model
        .extra_files
        .iter()
        .fold(model.file.size, |sum, file| sum.saturating_add(file.size))
}

/// Per-stored-filename locks prevent two concurrent downloads from writing
/// the same `.partial`/final shared auxiliary file. Entries are leaked once
/// (bounded by distinct filenames) so guards can be `'static`.
/// Serializes changing the models directory with starting a download or
/// activating a model, so a download cannot register after the directory check
/// and still write into the old folder.
static MODELS_DIR_LOCK: Mutex<()> = Mutex::new(());

static DOWNLOAD_FILE_LOCKS: OnceLock<Mutex<HashMap<String, &'static Mutex<()>>>> = OnceLock::new();

fn download_file_lock(name: &str) -> &'static Mutex<()> {
    let map = DOWNLOAD_FILE_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(lock) = guard.get(name) {
        return lock;
    }
    let lock: &'static Mutex<()> = Box::leak(Box::new(Mutex::new(())));
    guard.insert(name.to_string(), lock);
    lock
}

fn acquire_download_file_lock(
    name: &str,
    cancel: &AtomicBool,
) -> Result<std::sync::MutexGuard<'static, ()>, String> {
    let lock = download_file_lock(name);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        match lock.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn catalog_download_job(model: &CatalogModel) -> DownloadJob {
    let file_of = |file: &CatalogFile| DownloadFile {
        filename: file.local_name().to_string(),
        url: format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            file.repository, file.revision, file.filename
        ),
        size: Some(file.size),
        sha256: Some(file.sha256.clone()),
    };
    let mut files = vec![file_of(&model.file)];
    files.extend(model.extra_files.iter().map(file_of));
    DownloadJob {
        id: model.id.clone(),
        files,
        family: model.family.clone(),
        custom: false,
    }
}

#[tauri::command]
pub fn download_model(
    app: tauri::AppHandle,
    window: tauri::Window,
    mgr: tauri::State<'_, ModelsManager>,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let job = if let Some(m) = catalog().models.iter().find(|m| m.id == id) {
        catalog_download_job(m)
    } else if let Some(c) = find_custom(&app, &id) {
        DownloadJob {
            id: c.id.clone(),
            files: vec![DownloadFile {
                filename: c.filename,
                url: c.url,
                size: (c.size > 0).then_some(c.size),
                sha256: c.sha256.filter(|s| !s.is_empty()),
            }],
            family: "custom".into(),
            custom: true,
        }
    } else {
        return Err(format!("unknown model id: {id}"));
    };
    let (dir, cancel, active_before) = {
        let _dir_op = MODELS_DIR_LOCK
            .lock()
            .map_err(|_| "model directory lock poisoned")?;
        let dir = models_dir(&app)?;
        let busy = mgr.busy.lock().map_err(|_| "model state poisoned")?;
        if busy.contains(&job.id) {
            return Err("model is busy (download, activation or deletion)".into());
        }
        let mut cancels = mgr.cancels.lock().map_err(|_| "cancels poisoned")?;
        if cancels.contains_key(&job.id) {
            return Err("already downloading".into());
        }
        cancels.insert(job.id.clone(), Arc::new(AtomicBool::new(false)));
        let cancel = cancels
            .get(&job.id)
            .cloned()
            .ok_or_else(|| "download registration race".to_string())?;
        let active_before = mgr.active_model.lock().ok().and_then(|g| g.clone());
        (dir, cancel, active_before)
    };
    let app2 = app.clone();
    std::thread::spawn(move || {
        let res = run_download(&app2, &job, dir, Arc::clone(&cancel));
        let sm = app2.state::<ModelsManager>();
        // Keep the id in cancels/progress until activation is decided: a
        // concurrent delete waits on these maps and must not run while the
        // downloaded model is still being auto-activated.
        (|| {
            match res {
                Ok((final_path, _hash)) => {
                    let path_str = entry_path(&final_path).to_string_lossy().to_string();
                    if job.custom {
                        let actual = std::fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
                        let mut changed = false;
                        let saved = crate::settings::update(&app2, |st| {
                            if let Some(list) = st.custom_models.as_mut() {
                                if let Some(cm) = list.iter_mut().find(|m| m.id == job.id) {
                                    cm.size = actual;
                                    changed = true;
                                }
                            }
                        });
                        if let Err(e) = saved {
                            log::warn!("model download: could not save custom model metadata: {e}");
                        }
                        let _ = changed;
                    }
                    let em = app2.state::<crate::engine_manager::EngineManager>();
                    if job.family == "voxlingua" {
                        // Service model (language ID): never the active ASR model.
                        release_download_state(&sm, &job.id);
                        let _ = app2.emit("models-refresh", ());
                        let _ = app2.emit(
                            "model-download-done",
                            serde_json::json!({"id": job.id, "path": path_str}),
                        );
                        return;
                    }
                    if job.custom && job.primary().sha256.as_deref().unwrap_or("").is_empty() {
                        // Unverified custom native model: keep it in the
                        // library but require an explicit user activation.
                        release_download_state(&sm, &job.id);
                        let _ = app2.emit("models-refresh", ());
                        let _ = app2.emit(
                            "model-download-done",
                            serde_json::json!({"id": job.id, "path": path_str, "requires_confirmation": true}),
                        );
                        return;
                    }
                    // The switch waits for a live session (#669): a load
                    // into a worker mid-dictation would cut the dictation.
                    match crate::engine_manager::ensure_model_exclusive(
                        &app2,
                        &em,
                        path_str.clone(),
                    ) {
                        Ok(()) => {
                            let active_now = sm.active_model.lock().ok().and_then(|g| g.clone());
                            let custom_alive = !job.custom
                                || crate::settings::load(&app2)
                                    .custom_models
                                    .as_ref()
                                    .map(|list| list.iter().any(|m| m.id == job.id))
                                    .unwrap_or(false);
                            if active_now != active_before || !custom_alive {
                                log::info!(
                                "skip auto-activation of {} (selection changed or custom removed)",
                                job.id
                            );
                                if let Some(previous) = active_now {
                                    if std::path::Path::new(&previous).exists() {
                                        let _ = crate::engine_manager::ensure_model_exclusive(
                                            &app2, &em, previous,
                                        );
                                    }
                                }
                                release_download_state(&sm, &job.id);
                                let _ = app2.emit("models-refresh", ());
                                let _ = app2.emit(
                                    "model-download-done",
                                    serde_json::json!({"id": job.id, "path": path_str}),
                                );
                                return;
                            }
                            if let Ok(mut a) = sm.active_model.lock() {
                                *a = Some(path_str.clone());
                            }
                            if let Err(e) = crate::settings::update(&app2, |s| {
                                s.active_model = Some(path_str.clone())
                            }) {
                                log::warn!("model download: could not persist active model: {e}");
                            }
                            release_download_state(&sm, &job.id);
                            let _ = app2.emit("models-refresh", ());
                            let _ = app2.emit(
                                "model-download-done",
                                serde_json::json!({"id": job.id, "path": path_str}),
                            );
                        }
                        Err(e) if e == crate::engine_manager::WORKER_BUSY => {
                            // A dictation owns the worker: the model stays
                            // downloaded, not active, until the user picks
                            // it in Studio (#669).
                            log::info!("model download: auto-activation deferred, a dictation is in progress");
                            release_download_state(&sm, &job.id);
                            let _ = app2.emit("models-refresh", ());
                            crate::notices::publish(
                                &app2,
                                "model.activation_deferred",
                                "info",
                                &crate::overlay::localized_message(
                                    &app2,
                                    "Модель скачана. Активируйте её в Студии, когда диктовка закончится.",
                                    "The model is downloaded. Activate it in Studio once the dictation is over.",
                                ),
                                serde_json::json!({"id": job.id, "path": path_str}),
                                15_000,
                            );
                            let _ = app2.emit(
                                "model-download-done",
                                serde_json::json!({"id": job.id, "path": path_str}),
                            );
                        }
                        Err(e) => {
                            log::error!("model load after download failed: {e}");
                            release_download_state(&sm, &job.id);
                            let _ = app2.emit("models-refresh", ());
                            let msg = format!("load after download: {e}");
                            crate::notices::publish(
                                &app2,
                                "model.load_failed",
                                "error",
                                &msg,
                                serde_json::json!({"id": job.id, "error": e}),
                                15_000,
                            );
                            let _ = app2.emit(
                                "model-download-error",
                                serde_json::json!({"id": job.id, "msg": msg}),
                            );
                        }
                    }
                }
                Err(e) if e == "cancelled" => {
                    log::info!("model download cancelled: {}", job.id);
                    release_download_state(&sm, &job.id);
                    let _ = app2.emit("models-refresh", ());
                }
                Err(e) => {
                    log::error!("model download failed: {e}");
                    release_download_state(&sm, &job.id);
                    let _ = app2.emit("models-refresh", ());
                    crate::notices::publish(
                        &app2,
                        "model.download_failed",
                        "error",
                        &e,
                        serde_json::json!({"id": job.id, "error": e}),
                        15_000,
                    );
                    let _ = app2.emit(
                        "model-download-error",
                        serde_json::json!({"id": job.id, "msg": e}),
                    );
                }
            }
        })();
    });
    Ok(())
}

fn header_total(resp: &ureq::http::Response<ureq::Body>, status: u16) -> Option<u64> {
    if status == 206 {
        // Content-Range: bytes 100-999/1000
        if let Some(range) = resp
            .headers()
            .get("Content-Range")
            .and_then(|v| v.to_str().ok())
        {
            if let Some(total) = range.rsplit('/').next() {
                if let Ok(n) = total.trim().parse::<u64>() {
                    return Some(n);
                }
            }
        }
    }
    resp.headers()
        .get("Content-Length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
}

fn run_download(
    app: &tauri::AppHandle,
    job: &DownloadJob,
    dir: PathBuf,
    cancel: Arc<AtomicBool>,
) -> Result<(PathBuf, String), String> {
    use std::io::{Read as _, Seek as _, Write as _};

    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .build(),
    );
    let download_settings = crate::settings::load(app);
    let mut throttle = crate::download_throttle::Throttle::from_settings(&download_settings);
    let total = job.total_known_size();
    let mut completed = 0u64;
    let mut primary_path = dir.join(&job.files[0].filename);
    let mut primary_hash = String::new();

    for (index, item) in job.files.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        // Shared support files (for example VAD/tinylid used by several
        // future TinyASR packs) serialize on their stored filename.
        let _file_lock = acquire_download_file_lock(&item.filename, &cancel)?;
        let final_path = dir.join(&item.filename);
        // A shared auxiliary file (TinyASR's VAD/tinylid) may already be
        // installed by another model, and a retry after a partial failure
        // already has the primary file. Re-verify and reuse it.
        if !job.custom && final_path.is_file() {
            let same_size = item
                .size
                .map(|size| {
                    std::fs::metadata(&final_path)
                        .map(|m| m.len() == size)
                        .unwrap_or(false)
                })
                .unwrap_or(false);
            if same_size {
                if let Some(expected) = item.sha256.as_deref().filter(|s| !s.is_empty()) {
                    let hash = sha256_file(&final_path)?;
                    if hash == expected {
                        completed = completed.saturating_add(item.size.unwrap_or(0));
                        if index == 0 {
                            primary_hash = hash;
                        }
                        if let Ok(mut p) = app.state::<ModelsManager>().progress.lock() {
                            p.insert(job.id.clone(), completed);
                        }
                        let _ = app.emit(
                            "model-download-progress",
                            serde_json::json!({
                                "id": job.id,
                                "downloaded": completed,
                                "total": total.unwrap_or(0)
                            }),
                        );
                        log::info!(
                            "reusing verified file {} ({} bytes)",
                            item.filename,
                            item.size.unwrap_or(0)
                        );
                        continue;
                    }
                }
            }
        }
        let partial = dir.join(format!("{}.partial", item.filename));
        let mut start = if partial.exists() {
            std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };
        if item.size.map(|s| start >= s).unwrap_or(false) {
            std::fs::remove_file(&partial).map_err(|e| format!("reset stale partial: {e}"))?;
            start = 0;
        }
        let target_url = crate::settings::hf_url(&download_settings, &item.url);
        // A resume only appends when the server confirms the offset and the
        // pinned total; a 416 or a shifted Content-Range restarts the file
        // from zero once (#733).
        let mut restarted = false;
        let (resp, file_total) = loop {
            let (resp, _final_url) = crate::egress::request_with_safe_redirects(
                &agent,
                &target_url,
                crate::egress::Mode::ModelDownload,
                false,
                Some(start),
            )?;
            let status = resp.status().as_u16();
            if status == 416 {
                if start > 0 && !restarted {
                    log::warn!(
                        "download {}: 416 for offset {start}; restarting from zero",
                        item.filename
                    );
                    let _ = std::fs::remove_file(&partial);
                    start = 0;
                    restarted = true;
                    continue;
                }
                return Err(format!("HTTP {status}"));
            }
            if status != 200 && status != 206 {
                return Err(format!("HTTP {status}"));
            }
            if start > 0 && status == 200 {
                start = 0; // server ignored Range: start over
            } else if status == 206 && start > 0 {
                let header = resp
                    .headers()
                    .get("content-range")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("");
                let valid = match item.size {
                    Some(size) => {
                        crate::runtime_packages::content_range_matches(header, start, size)
                    }
                    None => crate::runtime_packages::content_range_starts_at(header, start),
                };
                if !valid {
                    if !restarted {
                        log::warn!(
                            "download {}: unexpected Content-Range '{header}' for offset {start}; restarting",
                            item.filename
                        );
                        let _ = std::fs::remove_file(&partial);
                        start = 0;
                        restarted = true;
                        continue;
                    }
                    return Err(format!("download: unexpected Content-Range '{header}'"));
                }
            }
            let file_total = item.size.or_else(|| header_total(&resp, status));
            break (resp, file_total);
        };
        let mut reader = resp.into_body().into_reader();
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(start == 0)
            .open(&partial)
            .map_err(|e| format!("open partial: {e}"))?;
        if start > 0 {
            file.seek(std::io::SeekFrom::Start(start))
                .map_err(|e| format!("seek: {e}"))?;
        }
        let mut buf = [0u8; 64 * 1024];
        let mut written = start;
        let mut next_emit = completed.saturating_add(written).saturating_add(2_000_000);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into()); // partial kept for resume
            }
            let n = reader.read(&mut buf).map_err(|e| format!("read: {e}"))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])
                .map_err(|e| format!("write: {e}"))?;
            written += n as u64;
            // A server that ignores Content-Length must not be able to fill
            // the disk: curated downloads stop at the catalog size, custom
            // ones at a generous ceiling.
            let cap = item
                .size
                .map(|s| s.saturating_add(1024 * 1024))
                .unwrap_or(128 * 1024 * 1024 * 1024);
            if written > cap {
                std::fs::remove_file(&partial).ok();
                return Err("download exceeds the expected size".into());
            }
            if let Some(limit) = throttle.as_mut() {
                limit.throttle(n as u64);
            }
            let overall = completed.saturating_add(written);
            if overall >= next_emit {
                next_emit = overall.saturating_add(2_000_000);
                if let Ok(mut p) = app.state::<ModelsManager>().progress.lock() {
                    p.insert(job.id.clone(), overall);
                }
                let _ = app.emit(
                    "model-download-progress",
                    serde_json::json!({
                        "id": job.id,
                        "downloaded": overall,
                        "total": total.or(file_total).unwrap_or(0)
                    }),
                );
            }
        }
        drop(file);
        let actual = std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);
        log::info!(
            "download complete: {} ({} bytes), verifying sha256",
            item.filename,
            actual
        );
        if let Some(expected) = item.size {
            // Custom endpoints may report a different length (redirects, proxies);
            // only the curated catalog enforces an exact size.
            if actual != expected && !job.custom {
                return Err(format!(
                    "size mismatch: got {actual}, expected {expected} (download incomplete)"
                ));
            }
        }
        let hash = sha256_file(&partial)?;
        if let Some(expected) = item.sha256.as_deref().filter(|s| !s.is_empty()) {
            if hash != expected {
                std::fs::remove_file(&partial).ok();
                return Err(format!("sha256 mismatch: got {hash}"));
            }
        }
        // Windows rename does not replace an existing file; remove a stale
        // copy whose size matched but whose hash did not.
        if final_path.exists() {
            std::fs::remove_file(&final_path)
                .map_err(|e| format!("replace {:?}: {e}", final_path))?;
        }
        std::fs::rename(&partial, &final_path).map_err(|e| format!("finalize: {e}"))?;
        completed = completed.saturating_add(actual);
        if index == 0 {
            primary_path = final_path;
            primary_hash = hash;
        }
        if let Ok(mut p) = app.state::<ModelsManager>().progress.lock() {
            p.insert(job.id.clone(), completed);
        }
    }

    let final_total = total.unwrap_or(completed);
    if let Ok(mut p) = app.state::<ModelsManager>().progress.lock() {
        p.insert(job.id.clone(), final_total);
    }
    // 100% downloaded; hashing takes a moment - tell the UI.
    let _ = app.emit(
        "model-download-progress",
        serde_json::json!({
            "id": job.id,
            "downloaded": final_total,
            "total": final_total,
            "verifying": true
        }),
    );
    Ok((primary_path, primary_hash))
}

#[tauri::command]
pub fn cancel_download(mgr: tauri::State<'_, ModelsManager>, id: String) -> Result<(), String> {
    let cancels = mgr.cancels.lock().map_err(|_| "cancels poisoned")?;
    match cancels.get(&id) {
        Some(flag) => {
            flag.store(true, Ordering::Relaxed);
            Ok(())
        }
        None => Err("no active download for this id".into()),
    }
}

/// Whether a stored custom-model record is still what the add command
/// would have accepted: an https direct link and the plain file name that
/// link yields. Used when settings arrive from a file.
pub(crate) fn custom_model_ok(model: &CustomModel) -> bool {
    let Ok(url) = normalize_custom_url(&model.url) else {
        return false;
    };
    if custom_filename(&url).ok().as_deref() != Some(model.filename.as_str()) {
        return false;
    }
    model
        .sha256
        .as_deref()
        .is_none_or(|h| h.is_empty() || normalize_sha256(Some(h.to_string())).is_ok())
}

fn normalize_custom_url(raw: &str) -> Result<String, String> {
    let url = raw.trim();
    let parsed = url::Url::parse(url).map_err(|e| format!("invalid URL: {e}"))?;
    if parsed.scheme() != "https" || parsed.host().is_none() {
        return Err("URL must use https://".into());
    }
    crate::egress::check_endpoint(url, crate::egress::Mode::ModelDownload)?;
    // Hugging Face file pages are not direct downloads; resolve links are.
    Ok(url.replace("/blob/", "/resolve/"))
}

fn percent_decode_filename(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn custom_filename(url: &str) -> Result<String, String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let last = path
        .rsplit('/')
        .find(|part| !part.is_empty())
        .ok_or_else(|| "URL has no file name".to_string())?;
    let decoded = percent_decode_filename(last);
    let mut clean = String::new();
    for ch in decoded.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            continue;
        }
        clean.push(ch);
    }
    let mut clean = clean.trim().trim_matches('.').to_string();
    if clean.is_empty() {
        return Err("URL has no usable file name".into());
    }
    if !clean.to_ascii_lowercase().ends_with(".gguf") {
        return Err("Only .gguf models are supported".into());
    }
    if clean.chars().count() > 120 {
        let stem: String = clean[..clean.len() - 5].chars().take(100).collect();
        clean = format!("{stem}.gguf");
    }
    let stem = clean[..clean.len() - 5].to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if reserved {
        return Ok(format!("model-{clean}"));
    }
    Ok(clean)
}

fn custom_id(url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    let digest = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    format!("custom-{}", &digest[..12])
}

fn normalize_sha256(raw: Option<String>) -> Result<Option<String>, String> {
    let value = raw.unwrap_or_default().trim().to_ascii_lowercase();
    if value.is_empty() {
        return Ok(None);
    }
    if value.len() != 64 || !value.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("SHA-256 must be 64 hexadecimal characters".into());
    }
    Ok(Some(value))
}

fn probe_size(url: &str) -> Option<u64> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_per_read(Some(Duration::from_secs(10)))
            .build(),
    );
    crate::egress::request_with_safe_redirects(
        &agent,
        url,
        crate::egress::Mode::ModelDownload,
        true,
        None,
    )
    .ok()
    .and_then(|(resp, _)| {
        resp.headers()
            .get("Content-Length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
    })
    .filter(|n| *n > 0)
}

/// Register a user-supplied GGUF model (direct URL or Hugging Face file link).
#[tauri::command]
pub async fn add_custom_model(
    app: tauri::AppHandle,
    window: tauri::Window,
    name: String,
    url: String,
    languages: Vec<String>,
    sha256: Option<String>,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Model name is required".into());
    }
    if name.chars().count() > 80 {
        return Err("Model name is too long (max 80 characters)".into());
    }
    let url = normalize_custom_url(&url)?;
    let filename = custom_filename(&url)?;
    let sha256 = normalize_sha256(sha256)?;
    let id = custom_id(&url);

    let mut langs = Vec::new();
    for lang in languages {
        let lang = lang.trim().to_ascii_lowercase();
        if !lang.is_empty() && lang.len() <= 16 && !langs.contains(&lang) {
            langs.push(lang);
        }
    }
    if langs.is_empty() {
        langs.push("multi".into());
    }

    let mut st = crate::settings::load(&app);
    let list = st.custom_models.take().unwrap_or_default();
    if list
        .iter()
        .any(|m| m.id == id || m.url.eq_ignore_ascii_case(&url))
    {
        return Err("This model URL is already in your library".into());
    }
    let mut final_filename = filename.clone();
    let taken = catalog()
        .models
        .iter()
        .any(|m| m.file.local_name().eq_ignore_ascii_case(&final_filename))
        || list
            .iter()
            .any(|m| m.filename.eq_ignore_ascii_case(&final_filename));
    if taken {
        let stem = filename[..filename.len() - 5].to_string();
        final_filename = format!("{stem}-{}.gguf", &id["custom-".len()..]);
    }
    let size = tauri::async_runtime::spawn_blocking({
        let probe_url = url.clone();
        move || probe_size(&probe_url)
    })
    .await
    .ok()
    .flatten()
    .unwrap_or(0);
    let added_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let added = CustomModel {
        id,
        name,
        url,
        filename: final_filename,
        languages: langs,
        size,
        sha256,
        added_at,
    };
    // Mutate the fresh settings inside the update closure: assigning the
    // snapshot captured before the network probe would revert a concurrent
    // download metadata write (audit 0.1.113).
    crate::settings::update(&app, |st| {
        let list = st.custom_models.get_or_insert_with(Vec::new);
        if !list
            .iter()
            .any(|m| m.id == added.id || m.url.eq_ignore_ascii_case(&added.url))
        {
            list.push(added.clone());
        }
    })?;
    let _ = app.emit("models-refresh", ());
    Ok(())
}

/// Forget a custom model and delete its downloaded file.
#[tauri::command]
pub async fn remove_custom_model(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || remove_custom_model_impl(app, id))
        .await
        .map_err(|e| format!("join: {e}"))?
}

fn remove_custom_model_impl(app: tauri::AppHandle, id: String) -> Result<(), String> {
    use tauri::Manager;
    let mgr = app.state::<ModelsManager>();
    let _marker = begin_busy(&mgr, &id)?;
    stop_download_and_wait(&mgr, &id)?;
    let st = crate::settings::load(&app);
    let mut list = st.custom_models.clone().unwrap_or_default();
    let idx = list
        .iter()
        .position(|m| m.id == id)
        .ok_or_else(|| format!("unknown custom model id: {id}"))?;
    let model = list.remove(idx);
    let dir = models_dir(&app)?;
    let path = dir.join(&model.filename);
    let active = st
        .active_model
        .as_deref()
        .map(|a| deletion_clears_active(a, &path))
        .unwrap_or(false)
        || mgr
            .active_model
            .lock()
            .map(|a| {
                a.as_deref()
                    .map(|a| deletion_clears_active(a, &path))
                    .unwrap_or(false)
            })
            .unwrap_or(false);
    if active {
        crate::engine_manager::unload_model(&app.state::<crate::engine_manager::EngineManager>());
        if let Ok(mut a) = mgr.active_model.lock() {
            *a = None;
        }
    }
    crate::settings::update(&app, |s| {
        if let Some(list) = s.custom_models.as_mut() {
            list.retain(|m| m.id != id);
        }
        if s.active_model
            .as_deref()
            .map(|a| deletion_clears_active(a, &path))
            .unwrap_or(false)
        {
            s.active_model = None;
        }
    })?;
    remove_file_entry(&path)?;
    let partial = dir.join(format!("{}.partial", model.filename));
    if partial.exists() {
        let _ = std::fs::remove_file(partial);
    }
    let _ = app.emit("models-refresh", ());
    Ok(())
}

#[tauri::command]
pub async fn delete_model(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || delete_model_impl(app, id))
        .await
        .map_err(|e| format!("join: {e}"))?
}

fn delete_model_impl(app: tauri::AppHandle, id: String) -> Result<(), String> {
    use tauri::Manager;
    let mgr = app.state::<ModelsManager>();
    let (path, _family, _custom) = model_path(&app, &id)?;
    // The UI id may point at a symlink while activation used the catalog id
    // of the target. Lock on the underlying model, delete the selected entry.
    let lock_key = model_lock_key(&app, &path);
    let _marker = begin_busy(&mgr, &lock_key)?;
    stop_download_and_wait(&mgr, &lock_key)?;
    let active = crate::settings::load(&app)
        .active_model
        .as_deref()
        .map(|a| deletion_clears_active(a, &path))
        .unwrap_or(false)
        || mgr
            .active_model
            .lock()
            .map(|a| {
                a.as_deref()
                    .map(|a| deletion_clears_active(a, &path))
                    .unwrap_or(false)
            })
            .unwrap_or(false);
    if active {
        crate::engine_manager::unload_model(&app.state::<crate::engine_manager::EngineManager>());
        if let Ok(mut a) = mgr.active_model.lock() {
            *a = None;
        }
        crate::settings::update(&app, |s| {
            if s.active_model
                .as_deref()
                .map(|a| deletion_clears_active(a, &path))
                .unwrap_or(false)
            {
                s.active_model = None;
            }
        })?;
    }
    remove_file_entry(&path)?;
    let partial = path.with_file_name(format!(
        "{}.partial",
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    ));
    if partial.exists() {
        let _ = std::fs::remove_file(partial);
    }
    let dir = path.parent().unwrap_or(std::path::Path::new("."));
    // Remove unpacked caches derived from compressed model/support files.
    if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
        remove_derived_cache(dir, file_name);
    }
    let deleted_model = catalog().models.iter().find(|m| m.id == id).or_else(|| {
        let target = canonical_path(&path);
        catalog()
            .models
            .iter()
            .find(|m| same_path(&canonical_path(&dir.join(m.file.local_name())), &target))
    });
    if let Some(model) = deleted_model {
        remove_unused_extra_files(dir, model);
    }
    let _ = app.emit("models-refresh", ());
    Ok(())
}

/// Delete the decompressed sibling of a `.gz` file (`foo.tzf.gz` -> `foo.tzf`).
fn remove_derived_cache(dir: &std::path::Path, stored_name: &str) {
    if let Some(derived) = stored_name
        .strip_suffix(".gz")
        .or_else(|| stored_name.strip_suffix(".GZ"))
    {
        let path = dir.join(derived);
        if path.is_file() {
            let _ = std::fs::remove_file(path);
        }
    }
    if stored_name.starts_with("tinyasr-") || stored_name.ends_with(".tzf.gz") {
        crate::tinyasr_engine::remove_cache_for_name(stored_name);
    }
}

/// Remove shared auxiliary files (TinyASR's VAD/tinylid) only when no other
/// installed catalog model still needs them.
fn remove_unused_extra_files(dir: &std::path::Path, deleted: &CatalogModel) {
    remove_unused_extra_files_in(dir, deleted, &catalog().models);
}

fn remove_unused_extra_files_in(
    dir: &std::path::Path,
    deleted: &CatalogModel,
    models: &[CatalogModel],
) {
    for extra in &deleted.extra_files {
        let name = extra.local_name();
        let used_by_other = models.iter().any(|other| {
            let uses_same =
                other.id != deleted.id && other.extra_files.iter().any(|e| e.local_name() == name);
            let other_present = dir.join(other.file.local_name()).is_file()
                || dir
                    .join(format!("{}.partial", other.file.local_name()))
                    .is_file();
            uses_same && other_present
        });
        if used_by_other {
            continue;
        }
        // Never delete a shared file while its download lock is held.
        let lock = download_file_lock(name);
        let Ok(_guard) = lock.try_lock() else {
            continue;
        };
        let path = dir.join(name);
        let _ = remove_file_entry(&path);
        let partial = dir.join(format!("{name}.partial"));
        if partial.exists() {
            let _ = std::fs::remove_file(partial);
        }
        remove_derived_cache(dir, name);
    }
}

/// Activate an installed model by absolute path. Shared by the UI command and
/// the launcher bridge (`voicedeck --set-model <path>`).
pub(crate) fn activate_model_path(
    app: &tauri::AppHandle,
    mgr: &ModelsManager,
    em: &crate::engine_manager::EngineManager,
    path: &std::path::Path,
) -> Result<(), String> {
    let _dir_op = MODELS_DIR_LOCK
        .lock()
        .map_err(|_| "model directory lock poisoned")?;
    if !path.is_file() {
        return Err("model is not installed".into());
    }
    if !is_allowed_local_model(app, path) {
        return Err(
            "model path must be a model file inside the VoiceDeck or Hugging Face directory".into(),
        );
    }
    // The lock key follows the canonical target, so activation through a
    // symlink/alias and deletion of that entry serialize on one model.
    let lock_key = model_lock_key(app, path);
    let _busy = begin_busy(mgr, &lock_key)?;
    if mgr
        .cancels
        .lock()
        .map(|c| c.contains_key(&lock_key))
        .unwrap_or(false)
    {
        return Err("model is still downloading".into());
    }
    // Store a normalized absolute entry path (not the canonical target):
    // deleting a symlink clears it only when that exact link was active.
    let path_str = entry_path(path).to_string_lossy().to_string();
    // A model switch takes the worker exclusively: refused while a
    // dictation, a stream or a file job uses it (#669).
    crate::engine_manager::ensure_model_exclusive(app, em, path_str.clone())?;
    crate::engine_manager::ensure_unload_timer(app, em);
    if let Ok(mut a) = mgr.active_model.lock() {
        *a = Some(path_str.clone());
    }
    crate::settings::update(app, |s| s.active_model = Some(path_str))?;
    let _ = app.emit("models-refresh", ());
    Ok(())
}

/// Score of an installed model for automatic mode setup (#624). With a
/// language configured the model must cover it (exact or multilingual), then
/// a listed language beats a multilingual one, a recommendation and the
/// rating for that language follow; a model without a rating for the
/// language uses its best rating, never the sum over all languages (which let
/// a three-language model outscore a multilingual one for French). Without a
/// language the summed rating ranks the models.
fn speech_model_score(model: &CatalogModel, lang: Option<&str>) -> i64 {
    let Some(lang) = lang else {
        return model
            .quality_score
            .as_object()
            .map(|scores| scores.values().filter_map(|v| v.as_i64()).sum::<i64>())
            .unwrap_or(0);
    };
    let mut score = 0i64;
    if supports_language(model, lang) {
        score += 500;
    }
    if model
        .languages
        .iter()
        .any(|item| item.eq_ignore_ascii_case(lang))
    {
        score += 300;
    }
    if model
        .recommended_for
        .iter()
        .any(|item| item.eq_ignore_ascii_case(lang))
    {
        score += 200;
    }
    match model.quality_score.get(lang).and_then(|v| v.as_i64()) {
        Some(quality) => score += quality * 10,
        None => score += best_score(model) * 10,
    }
    score
}

/// Pick the best installed speech model for automatic mode setup.
/// `prefer_streaming` only prefers a streaming-capable model when at least one
/// is installed; otherwise any installed model is used (streaming dictation
/// has a phrase fallback).
fn pick_installed_speech_model(
    app: &tauri::AppHandle,
    prefer_streaming: bool,
    language: Option<&str>,
) -> Option<PathBuf> {
    let dir = models_dir(app).ok()?;
    let settings = crate::settings::load(app);
    let lang = language
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty() && value != "auto");
    let mut candidates: Vec<(PathBuf, i64, bool, bool)> = Vec::new();
    for model in &catalog().models {
        if model.family == "voxlingua" || !model_files_installed(&dir, model) {
            continue;
        }
        let path = dir.join(model.file.local_name());
        if !path.is_file() {
            continue;
        }
        // A multilingual model covers every language; it used to be marked
        // incompatible and lost to a narrower model (#624).
        let language_compatible = lang
            .as_deref()
            .is_none_or(|lang| supports_language(model, lang));
        let score = speech_model_score(model, lang.as_deref());
        candidates.push((
            path,
            score,
            model.capabilities.streaming,
            language_compatible,
        ));
    }
    for model in settings.custom_models.clone().unwrap_or_default() {
        let path = dir.join(&model.filename);
        if path.is_file() {
            candidates.push((path, 10, false, true));
        }
    }
    for path in local_models(app) {
        if path.is_file() {
            candidates.push((path, 5, false, true));
        }
    }
    let streaming_installed = candidates
        .iter()
        .any(|(_, _, streaming, compatible)| *streaming && *compatible);
    let require_streaming = prefer_streaming && streaming_installed;
    candidates.sort_by(|a, b| {
        let stream_rank = |entry: &(PathBuf, i64, bool, bool)| {
            if require_streaming && entry.2 && entry.3 {
                1
            } else {
                0
            }
        };
        stream_rank(b)
            .cmp(&stream_rank(a))
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    candidates.into_iter().next().map(|(path, _, _, _)| path)
}

fn persist_model_selection(
    app: &tauri::AppHandle,
    mgr: &ModelsManager,
    path: &std::path::Path,
) -> Result<String, String> {
    let path_str = path.to_string_lossy().to_string();
    if let Ok(mut active) = mgr.active_model.lock() {
        *active = Some(path_str.clone());
    }
    crate::settings::update(app, |settings| {
        settings.active_model = Some(path_str.clone())
    })?;
    let _ = app.emit("models-refresh", ());
    Ok(path_str)
}

/// Ensure a working active speech model exists for a mode. If the persisted
/// model is missing, auto-select the best installed one. For streaming modes a
/// streaming-capable installed model is preferred (and switches away from a
/// non-streaming active model when one is available). Loading stays lazy.
pub(crate) fn ensure_model_selected(
    app: &tauri::AppHandle,
    prefer_streaming: bool,
    language: Option<&str>,
) -> Result<String, String> {
    let mgr = app.state::<ModelsManager>();
    if let Some(path) = crate::settings::load(app).active_model {
        if std::path::Path::new(&path).is_file() {
            if prefer_streaming && !crate::engine_manager::model_supports_streaming(&path) {
                if let Some(streaming) = pick_installed_speech_model(app, true, language) {
                    if crate::engine_manager::model_supports_streaming(&streaming.to_string_lossy())
                    {
                        return persist_model_selection(app, &mgr, &streaming);
                    }
                }
            }
            return Ok(path);
        }
    }
    let Some(path) = pick_installed_speech_model(app, prefer_streaming, language) else {
        return Err(crate::overlay::localized_message(
            app,
            "Нет установленной модели распознавания — скачайте модель в Studio → Модели",
            "No installed speech model — download one in Studio → Models",
        ));
    };
    persist_model_selection(app, &mgr, &path)
}

/// Resolve a model file path by its catalog or custom ID.
pub fn model_path_by_id(app: &tauri::AppHandle, id: &str) -> Result<String, String> {
    model_path(app, id).map(|(path, _, _)| path.to_string_lossy().to_string())
}

/// A model chosen for one OpenAI-compatible HTTP request. The active model
/// persisted in settings/UI is not changed.
#[derive(Debug, Clone)]
pub(crate) struct ApiModel {
    pub path: String,
    pub label: String,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum ApiModelError {
    NoActive,
    NotInstalled {
        requested: String,
        detail: String,
    },
    Unsupported {
        requested: String,
        reason: String,
    },
    Unknown {
        requested: String,
        available: Vec<String>,
    },
}

fn api_name_matches(requested_lower: &str, id: &str, name: &str, filename: &str) -> bool {
    let stem = std::path::Path::new(filename)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    [id, name, filename, stem]
        .iter()
        .any(|value| value.eq_ignore_ascii_case(requested_lower))
}

fn api_file_label(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

fn api_is_whisper_path(path: &str) -> bool {
    let filename = api_file_label(path);
    if let Some(model) = catalog()
        .models
        .iter()
        .find(|model| model.file.local_name().eq_ignore_ascii_case(&filename))
    {
        return model.family == "whisper";
    }
    filename.to_ascii_lowercase().contains("whisper")
}

/// Resolve the OpenAI `model` field against installed local models.
///
/// Accepted values: empty/active/default/voicedeck (active model), the
/// `whisper-1` alias (installed Whisper model), or an installed catalog,
/// custom or local model id/name/filename. Unknown or uninstalled models are
/// reported explicitly instead of silently running another model.
pub(crate) fn resolve_api_model(
    app: &tauri::AppHandle,
    requested: Option<&str>,
    language: Option<&str>,
) -> Result<ApiModel, ApiModelError> {
    let settings = crate::settings::load(app);
    let active_path = settings
        .active_model
        .clone()
        .filter(|path| std::path::Path::new(path).is_file());
    let requested = requested.map(str::trim).unwrap_or("");
    let lower = requested.to_ascii_lowercase();
    if lower.is_empty()
        || matches!(
            lower.as_str(),
            "active" | "default" | "voicedeck" | "voicedeck-local"
        )
    {
        let path = active_path.ok_or(ApiModelError::NoActive)?;
        return Ok(ApiModel {
            label: api_file_label(&path),
            path,
            active: true,
        });
    }
    let dir = models_dir(app).ok();
    if matches!(lower.as_str(), "whisper-1" | "whisper") {
        if let Some(active) = active_path.as_deref() {
            if api_is_whisper_path(active) {
                return Ok(ApiModel {
                    path: active.to_string(),
                    label: api_file_label(active),
                    active: true,
                });
            }
        }
        if let Some(dir) = dir.as_deref() {
            let lang = language.map(str::to_ascii_lowercase);
            let choice = catalog()
                .models
                .iter()
                .filter(|model| model.family == "whisper")
                .filter(|model| model_files_installed(dir, model))
                .filter_map(|model| rank(model, lang.as_deref(), false).map(|r| (model, r)))
                .max_by(|(_, a), (_, b)| a.cmp(b));
            if let Some((model, _)) = choice {
                let path = dir.join(model.file.local_name());
                let active = is_active_model(active_path.as_deref(), &path);
                return Ok(ApiModel {
                    label: model.name.clone(),
                    path: path.to_string_lossy().to_string(),
                    active,
                });
            }
        }
        return Err(ApiModelError::NotInstalled {
            requested: "whisper-1".into(),
            detail: "no Whisper model is installed".into(),
        });
    }
    let mut missing: Option<(String, String)> = None;
    if let Some(dir) = dir.as_deref() {
        for model in &catalog().models {
            if !api_name_matches(&lower, &model.id, &model.name, model.file.local_name()) {
                continue;
            }
            if model.family == "voxlingua" {
                return Err(ApiModelError::Unsupported {
                    requested: model.id.clone(),
                    reason: "is a language detector and cannot transcribe audio".into(),
                });
            }
            let path = dir.join(model.file.local_name());
            if model_files_installed(dir, model) {
                let active = is_active_model(active_path.as_deref(), &path);
                return Ok(ApiModel {
                    label: model.name.clone(),
                    path: path.to_string_lossy().to_string(),
                    active,
                });
            }
            missing.get_or_insert((model.id.clone(), "model is not installed".into()));
        }
        if let Some(customs) = settings.custom_models.as_deref() {
            for custom in customs {
                if !api_name_matches(&lower, &custom.id, &custom.name, &custom.filename) {
                    continue;
                }
                let path = dir.join(&custom.filename);
                if path.is_file() {
                    let active = is_active_model(active_path.as_deref(), &path);
                    return Ok(ApiModel {
                        label: custom.name.clone(),
                        path: path.to_string_lossy().to_string(),
                        active,
                    });
                }
                missing.get_or_insert((custom.id.clone(), "model is not installed".into()));
            }
        }
    }
    for path in local_models(app) {
        let filename = path
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_default();
        let stem = path
            .file_stem()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| filename.clone());
        let id = local_model_id(&path);
        if api_name_matches(&lower, &id, &stem, &filename) {
            let active = is_active_model(active_path.as_deref(), &path);
            return Ok(ApiModel {
                label: stem,
                path: path.to_string_lossy().to_string(),
                active,
            });
        }
    }
    if let Some((model, detail)) = missing {
        return Err(ApiModelError::NotInstalled {
            requested: model,
            detail,
        });
    }
    let mut available = Vec::new();
    if let Some(dir) = dir.as_deref() {
        for model in &catalog().models {
            if model.family != "voxlingua" && model_files_installed(dir, model) {
                available.push(model.id.clone());
            }
        }
        if let Some(customs) = settings.custom_models.as_deref() {
            for custom in customs {
                if dir.join(&custom.filename).is_file() {
                    available.push(custom.id.clone());
                }
            }
        }
    }
    for path in local_models(app) {
        if let Some(stem) = path.file_stem() {
            available.push(stem.to_string_lossy().to_string());
        }
    }
    available.sort();
    available.dedup();
    available.truncate(20);
    Err(ApiModelError::Unknown {
        requested: requested.to_string(),
        available,
    })
}

/// Installed model identifiers usable through the OpenAI-compatible API,
/// including the direct `whisper-1` alias when a Whisper model is available.
pub(crate) fn api_model_ids(app: &tauri::AppHandle) -> Vec<String> {
    let settings = crate::settings::load(app);
    let dir = models_dir(app).ok();
    let mut ids = Vec::new();
    let mut whisper = settings
        .active_model
        .as_deref()
        .filter(|path| std::path::Path::new(path).is_file())
        .map(api_is_whisper_path)
        .unwrap_or(false);
    if let Some(dir) = dir.as_deref() {
        for model in &catalog().models {
            if model.family == "voxlingua" || !model_files_installed(dir, model) {
                continue;
            }
            if model.family == "whisper" {
                whisper = true;
            }
            ids.push(model.id.clone());
        }
        if let Some(customs) = settings.custom_models.as_deref() {
            for custom in customs {
                if dir.join(&custom.filename).is_file() {
                    ids.push(custom.id.clone());
                }
            }
        }
    }
    for path in local_models(app) {
        if let Some(stem) = path.file_stem() {
            ids.push(stem.to_string_lossy().to_string());
        }
    }
    if whisper {
        ids.push("whisper-1".into());
    }
    ids.sort();
    ids.dedup();
    ids
}

#[tauri::command]
pub async fn use_model(
    app: tauri::AppHandle,
    window: tauri::Window,
    mgr: tauri::State<'_, ModelsManager>,
    em: tauri::State<'_, crate::engine_manager::EngineManager>,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let (path, family, _custom) = model_path(&app, &id)?;
    if family == "voxlingua" {
        return Err("service model: selected automatically, not as the ASR model".into());
    }
    if crate::settings::load(&app)
        .streaming_dictation
        .unwrap_or(false)
        && !crate::engine_manager::model_supports_streaming(&path.to_string_lossy())
    {
        return Err(
            "live input is on: choose a model with the Live badge (streaming support)".into(),
        );
    }
    activate_model_path(&app, &mgr, &em, &path).map_err(|e| {
        if e == crate::engine_manager::WORKER_BUSY {
            crate::overlay::localized_message(
                &app,
                "Идёт диктовка — смените модель после её окончания",
                "A dictation is in progress; try again after it finishes",
            )
        } else {
            e
        }
    })
}

/// A catalog model chosen for a language and capability requirement (#140).
pub(crate) struct ModelChoice {
    pub path: PathBuf,
    pub name: String,
    pub reason: String,
}

fn lang_score(model: &CatalogModel, lang: &str) -> Option<i64> {
    model.quality_score.get(lang).and_then(|v| v.as_i64())
}

fn best_score(model: &CatalogModel) -> i64 {
    model
        .quality_score
        .as_object()
        .map(|scores| {
            scores
                .values()
                .filter_map(|v| v.as_i64())
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0)
}

fn supports_language(model: &CatalogModel, lang: &str) -> bool {
    model
        .languages
        .iter()
        .any(|l| l == "multilingual" || l.eq_ignore_ascii_case(lang))
}

fn is_multilingual(model: &CatalogModel) -> bool {
    model.languages.iter().any(|l| l == "multilingual")
}

fn model_reason(model: &CatalogModel, lang: Option<&str>) -> String {
    match lang {
        Some(lang) => match lang_score(model, lang) {
            Some(score) => format!("{score}/10 for {lang}"),
            None => format!("best rated {}/10", best_score(model)),
        },
        None => format!("best rated {}/10", best_score(model)),
    }
}

/// Rank candidates by language-specific score, overall score, explicit
/// recommendation, then size (smaller wins for the same quality).
fn rank(
    model: &CatalogModel,
    lang: Option<&str>,
    require_multilingual: bool,
) -> Option<(i32, i64, i32, i64)> {
    if require_multilingual && !is_multilingual(model) {
        return None;
    }
    if let Some(lang) = lang {
        if !supports_language(model, lang) {
            return None;
        }
    }
    let specific = lang.and_then(|l| lang_score(model, l));
    let score = specific.unwrap_or_else(|| best_score(model));
    let recommended = lang
        .map(|l| {
            model
                .recommended_for
                .iter()
                .any(|x| x.eq_ignore_ascii_case(l))
        })
        .unwrap_or(false);
    Some((
        specific.is_some() as i32,
        score,
        recommended as i32,
        -(model.file.size as i64),
    ))
}

/// Pick the best installed catalog model for a language, optionally requiring
/// translation and/or true multilingual support (#140).
pub(crate) fn pick_catalog_model<'a, F>(
    models: &'a [CatalogModel],
    lang: Option<&str>,
    require_translate: bool,
    require_multilingual: bool,
    installed: F,
) -> Option<&'a CatalogModel>
where
    F: Fn(&CatalogModel) -> bool,
{
    models
        .iter()
        .filter(|m| installed(m))
        .filter(|m| !require_translate || m.capabilities.translate)
        .filter_map(|m| rank(m, lang, require_multilingual).map(|r| (m, r)))
        .max_by(|(_, a), (_, b)| a.cmp(b))
        .map(|(m, _)| m)
}

/// Resolve and log the best installed model for the requested purpose.
pub(crate) fn select_installed_model(
    app: &tauri::AppHandle,
    lang: Option<&str>,
    require_translate: bool,
    require_multilingual: bool,
) -> Option<ModelChoice> {
    let dir = models_dir(app).ok()?;
    let model = pick_catalog_model(
        &catalog().models,
        lang,
        require_translate,
        require_multilingual,
        |m| model_files_installed(&dir, m),
    )?;
    let reason = model_reason(model, lang);
    let path = dir.join(model.file.local_name());
    log::info!(
        "model selection: {} for lang={:?} (translate={}, multilingual={}): {}",
        model.name,
        lang,
        require_translate,
        require_multilingual,
        reason
    );
    Some(ModelChoice {
        path,
        name: model.name.clone(),
        reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_model_names_match_ids_display_names_and_files() {
        assert!(api_name_matches(
            "whisper-large-v3",
            "whisper-large-v3",
            "Whisper Large v3",
            "whisper-large-v3-Q5_K_M.gguf"
        ));
        assert!(api_name_matches(
            "whisper large v3",
            "whisper-large-v3",
            "Whisper Large v3",
            "whisper-large-v3-Q5_K_M.gguf"
        ));
        assert!(api_name_matches(
            "whisper-large-v3-q5_k_m",
            "whisper-large-v3",
            "Whisper Large v3",
            "whisper-large-v3-Q5_K_M.gguf"
        ));
        assert!(!api_name_matches(
            "whisper-small",
            "whisper-large-v3",
            "Whisper Large v3",
            "whisper-large-v3-Q5_K_M.gguf"
        ));
    }

    #[test]
    fn catalog_local_filenames_are_unique() {
        use std::collections::HashSet;
        let mut seen = HashSet::new();
        for model in &catalog().models {
            let name = model.file.local_name().to_ascii_lowercase();
            assert!(
                seen.insert(name.clone()),
                "duplicate local model filename {name} ({})",
                model.id
            );
        }
        let kb = catalog()
            .models
            .iter()
            .find(|m| m.id == "kb-whisper-medium")
            .expect("kb-whisper-medium in catalog");
        assert_eq!(kb.file.local_name(), "kb-whisper-medium-q5_0.bin");
    }

    #[test]
    fn a_multilingual_model_covers_french_better_than_a_three_language_one() {
        // #624: whisper-large-v3 (multilingual, 10/8 for en/ru) must be
        // language-compatible for French and outscore tinyasr-en-ru-uk
        // (7/7/7) instead of losing to the sum over all languages.
        let whisper = catalog()
            .models
            .iter()
            .find(|m| m.id == "whisper-large-v3")
            .expect("whisper-large-v3 in catalog");
        let tiny = catalog()
            .models
            .iter()
            .find(|m| m.id == "tinyasr-en-ru-uk")
            .expect("tinyasr-en-ru-uk in catalog");
        assert!(
            super::supports_language(whisper, "fr"),
            "a multilingual model covers every language"
        );
        assert!(!super::supports_language(tiny, "fr"));
        assert!(
            super::speech_model_score(whisper, Some("fr"))
                > super::speech_model_score(tiny, Some("fr")),
            "a multilingual model must win for French"
        );
        // A model that lists the language still beats a multilingual one
        // for that language.
        let exact = catalog()
            .models
            .iter()
            .find(|m| m.languages.iter().any(|l| l == "fr") && m.quality_score.get("fr").is_some())
            .expect("a French model in catalog");
        assert!(
            super::speech_model_score(exact, Some("fr"))
                > super::speech_model_score(whisper, Some("fr"))
        );
        // Without a language the summed rating still ranks the models.
        assert!(super::speech_model_score(tiny, None) > 0);
    }

    #[test]
    fn tinyasr_catalog_entry_has_extra_files_and_is_allowed() {
        let model = catalog()
            .models
            .iter()
            .find(|m| m.id == "tinyasr-en-ru-uk")
            .expect("tinyasr-en-ru-uk in catalog");
        assert_eq!(model.family, "tinyasr");
        assert_eq!(model.file.local_name(), "tinyasr-en-ru-uk.tzf.gz");
        assert_eq!(model.extra_files.len(), 3);
        assert!(model.capabilities.streaming);
        assert!(model.capabilities.punctuation);
        assert!(model.capabilities.capitalization);
        assert!(model.capabilities.language_detection);
        assert!(!model.capabilities.translate);
        for extra in &model.extra_files {
            assert_eq!(extra.repository, "TelegramMessenger/TinyASR");
            assert_eq!(extra.sha256.len(), 64);
            let name = extra.local_name();
            assert!(
                !name.contains('/') && !name.contains('\\') && !name.contains(".."),
                "unsafe extra local name: {name}"
            );
        }
        let job = catalog_download_job(model);
        assert_eq!(job.files.len(), 4);
        assert_eq!(job.files[0].filename, "tinyasr-en-ru-uk.tzf.gz");
        assert_eq!(job.files[1].filename, "tinyasr-silero_vad.onnx.gz");
        assert_eq!(job.files[2].filename, "tinyasr-tinylid.bin.gz");
        assert_eq!(job.files[3].filename, "tinyasr-tinypar.tpar.gz");
        assert_eq!(
            job.total_known_size(),
            Some(model.file.size + 1_936_861 + 3_877_996 + 714_826)
        );
        assert!(job.files[0]
            .url
            .starts_with("https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96"));
        assert!(model_extension_ok(std::path::Path::new(
            "tinyasr-en-ru-uk.tzf.gz"
        )));
        assert!(!model_extension_ok(std::path::Path::new(
            "tinyasr-en-ru-uk.gz"
        )));
        assert!(!model_extension_ok(std::path::Path::new(
            "tinyasr-en-ru-uk.tzf"
        )));
        assert!(!model_extension_ok(std::path::Path::new(
            "tinyasr-silero_vad.onnx.gz"
        )));
    }

    #[test]
    fn tinyasr_delete_removes_extras_and_derived_cache() {
        let root = std::env::temp_dir().join(format!("vd-tinyasr-delete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let model = catalog()
            .models
            .iter()
            .find(|m| m.id == "tinyasr-en-ru-uk")
            .expect("tinyasr entry");
        for name in [
            "tinyasr-silero_vad.onnx.gz",
            "tinyasr-silero_vad.onnx",
            "tinyasr-silero_vad.onnx.gz.partial",
        ] {
            std::fs::write(root.join(name), b"x").unwrap();
        }
        remove_derived_cache(&root, "tinyasr-en-ru-uk.tzf.gz");
        std::fs::write(root.join("tinyasr-en-ru-uk.tzf"), b"cache").unwrap();
        remove_derived_cache(&root, "tinyasr-en-ru-uk.tzf.gz");
        assert!(!root.join("tinyasr-en-ru-uk.tzf").exists());
        remove_unused_extra_files(&root, model);
        assert!(!root.join("tinyasr-silero_vad.onnx.gz").exists());
        assert!(!root.join("tinyasr-silero_vad.onnx").exists());
        assert!(!root.join("tinyasr-silero_vad.onnx.gz.partial").exists());

        // Another installed TinyASR pack shares the support files: they stay.
        for name in ["tinyasr-silero_vad.onnx.gz", "tinyasr-silero_vad.onnx"] {
            std::fs::write(root.join(name), b"x").unwrap();
        }
        let mut other = model.clone();
        other.id = "tinyasr-other".into();
        other.file.stored_as = Some("tinyasr-other.tzf.gz".into());
        std::fs::write(root.join("tinyasr-other.tzf.gz"), b"other").unwrap();
        remove_unused_extra_files_in(&root, model, &[model.clone(), other]);
        assert!(root.join("tinyasr-silero_vad.onnx.gz").exists());
        assert!(root.join("tinyasr-silero_vad.onnx").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn local_model_discovery_only_excludes_catalog_tinyasr_assets() {
        let root = std::env::temp_dir().join(format!("vd-local-model-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for name in ["tinyasr-tinylid.bin", "tinyasr-custom.gguf"] {
            let file = std::fs::File::create(root.join(name)).unwrap();
            file.set_len(4 * 1024 * 1024).unwrap();
        }
        assert!(!is_local_model_file(&root.join("tinyasr-tinylid.bin")));
        assert!(is_local_model_file(&root.join("tinyasr-custom.gguf")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shared_download_file_locks_serialize_by_stored_name() {
        let name = format!("vd-shared-lock-{}.bin", std::process::id());
        let lock = download_file_lock(&name);
        let guard = lock.try_lock().expect("first lock");
        assert!(download_file_lock(&name).try_lock().is_err());
        drop(guard);
        assert!(download_file_lock(&name).try_lock().is_ok());
    }

    #[test]
    fn stored_names_are_single_plain_files() {
        assert!(valid_stored_name("tinyasr-en-ru-uk.tzf.gz"));
        assert!(!valid_stored_name(""));
        assert!(!valid_stored_name("."));
        assert!(!valid_stored_name(".."));
        assert!(!valid_stored_name(".hidden"));
        assert!(!valid_stored_name("../evil.gguf"));
        assert!(!valid_stored_name("sub/evil.gguf"));
        assert!(!valid_stored_name(r"sub\evil.gguf"));
        assert!(!valid_stored_name("bad\nname"));
        for model in &catalog().models {
            for file in std::iter::once(&model.file).chain(model.extra_files.iter()) {
                assert!(
                    valid_stored_name(file.local_name()),
                    "{} has unsafe stored name {:?}",
                    model.id,
                    file.local_name()
                );
            }
        }
    }

    #[test]
    fn catalog_model_size_includes_extra_files() {
        let model = catalog()
            .models
            .iter()
            .find(|m| m.id == "tinyasr-en-ru-uk")
            .expect("tinyasr entry");
        assert_eq!(
            catalog_model_size(model),
            33_400_935 + 1_936_861 + 3_877_996 + 714_826
        );
        assert_eq!(
            catalog_model_size(&catalog().models[0]),
            catalog().models[0].file.size
        );
    }

    #[test]
    fn model_files_installed_requires_auxiliary_files() {
        let root = std::env::temp_dir().join(format!("vd-model-installed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let model = catalog()
            .models
            .iter()
            .find(|m| m.id == "tinyasr-en-ru-uk")
            .expect("tinyasr entry");
        std::fs::write(root.join(model.file.local_name()), b"primary").unwrap();
        assert!(!model_files_installed(&root, model));
        for extra in &model.extra_files {
            std::fs::write(root.join(extra.local_name()), b"extra").unwrap();
        }
        assert!(model_files_installed(&root, model));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn custom_model_urls_require_https() {
        assert!(normalize_custom_url("http://example.com/model.gguf").is_err());
        assert!(normalize_custom_url("https://example.com/model.gguf").is_ok());
    }

    #[test]
    fn hugging_face_blob_links_become_resolve_links() {
        assert_eq!(
            normalize_custom_url("https://huggingface.co/org/repo/blob/main/model.gguf").unwrap(),
            "https://huggingface.co/org/repo/resolve/main/model.gguf"
        );
    }

    #[test]
    fn custom_filename_extracts_and_decodes_last_segment() {
        assert_eq!(
            custom_filename("https://example.com/files/my%20model.gguf?download=1").unwrap(),
            "my model.gguf"
        );
    }

    #[test]
    fn custom_filename_rejects_non_gguf() {
        assert!(custom_filename("https://example.com/model.bin").is_err());
    }

    #[test]
    fn custom_id_is_stable_and_unique_per_url() {
        let a = custom_id("https://example.com/a.gguf");
        let b = custom_id("https://example.com/a.gguf");
        let c = custom_id("https://example.com/b.gguf");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with("custom-"));
    }

    #[test]
    fn sha256_validation() {
        assert_eq!(normalize_sha256(None).unwrap(), None);
        assert!(normalize_sha256(Some("abc".into())).is_err());
        let good = "a".repeat(64);
        assert_eq!(normalize_sha256(Some(good.clone())).unwrap(), Some(good));
    }

    fn installed_all(_m: &CatalogModel) -> bool {
        true
    }

    #[test]
    fn capability_aware_pick_prefers_language_score() {
        let picked = pick_catalog_model(&catalog().models, Some("ru"), false, false, installed_all)
            .expect("a RU model");
        assert_eq!(picked.id, "gigaam-v4-e2e-rnnt");
        assert_eq!(lang_score(picked, "ru"), Some(9));
    }

    #[test]
    fn translation_choice_requires_translate_capability() {
        let picked = pick_catalog_model(&catalog().models, Some("ru"), true, false, installed_all)
            .expect("a translate-capable RU model");
        assert!(picked.capabilities.translate);
        assert!(is_multilingual(picked));
    }

    #[test]
    fn routing_choice_requires_multilingual_support() {
        let picked = pick_catalog_model(&catalog().models, Some("en"), false, true, installed_all)
            .expect("a multilingual model");
        assert!(is_multilingual(picked));
        assert_ne!(picked.family, "gigaam");
    }

    #[test]
    fn unsupported_language_has_no_choice() {
        // GigaAM v4 supports RU/EN only; Japanese must not be selected.
        let gigaam_only = &catalog().models[..1];
        assert!(pick_catalog_model(gigaam_only, Some("ja"), false, false, installed_all).is_none());
    }
}

#[cfg(test)]
mod new_catalog_models_tests {
    use super::catalog;

    #[test]
    fn specialist_models_carry_their_license_and_limits() {
        // #749: GigaAM v4 Legal is a niche Russian legal model: MIT, RU only,
        // never auto-recommended for general dictation.
        let by_id = |id: &str| catalog().models.iter().find(|m| m.id == id).unwrap();
        let legal = by_id("gigaam-v4-legal");
        assert_eq!(legal.family, "gigaam");
        assert_eq!(legal.license, "MIT");
        assert_eq!(legal.languages, vec!["ru".to_string()]);
        assert!(legal.capabilities.punctuation && legal.capabilities.capitalization);
        assert!(!legal.capabilities.streaming && !legal.capabilities.language_detection);
        assert!(legal.recommended_for.is_empty());
        assert_eq!(legal.file.size, 255_076_384);
        assert_eq!(
            legal.file.revision,
            "8ad424af79ed615c18ead3015ec3a3c05698b913"
        );

        // #750: Ribbon-1 Clean is an EN-first Parakeet fine-tune; its model
        // files are AGPL-3.0 (documented in THIRD_PARTY.md).
        let ribbon = by_id("ribbon-1-clean");
        assert_eq!(ribbon.family, "parakeet");
        assert_eq!(ribbon.license, "AGPL-3.0");
        assert_eq!(ribbon.languages, vec!["multilingual".to_string()]);
        assert_eq!(ribbon.recommended_for, vec!["en".to_string()]);
        assert!(ribbon.capabilities.language_detection);
        assert!(!ribbon.capabilities.streaming && !ribbon.capabilities.translate);
        assert_eq!(ribbon.file.filename, "ribbon-1-clean-Q5_K_M.gguf");
        assert_eq!(ribbon.file.size, 548_954_688);
        assert_eq!(
            ribbon.file.revision,
            "ca86a5056c1e69b3e599282a08f0ba5cdecc638b"
        );

        // #748: Fluid Speech Pro is a FluidVoice fine-tune of Parakeet TDT
        // 0.6B v3 (CC-BY-4.0). FLEURS-100 CPU Windows: EN 4.24%, RU 4.71%.
        let fluid = by_id("fluid-speech-pro");
        assert_eq!(fluid.family, "parakeet");
        assert_eq!(fluid.license, "cc-by-4.0");
        assert_eq!(fluid.languages, vec!["multilingual".to_string()]);
        assert_eq!(fluid.recommended_for, vec!["en".to_string()]);
        assert!(fluid.capabilities.punctuation && fluid.capabilities.capitalization);
        assert!(fluid.capabilities.language_detection);
        assert!(!fluid.capabilities.streaming && !fluid.capabilities.translate);
        assert_eq!(fluid.file.filename, "fluid-speech-pro-Q8_0.gguf");
        assert_eq!(fluid.file.size, 739_508_704);
        assert_eq!(
            fluid.file.revision,
            "fe8969ed6265df26f01a56f932076e4969bb1689"
        );

        // #748: Qwen3-ASR-Enhanced is a hynt fine-tune of Qwen3-ASR 0.6B
        // (Apache-2.0). FLEURS-100 CPU Windows: EN 3.91%, RU 9.01%.
        let enhanced = by_id("qwen3-asr-enhanced-0.6b");
        assert_eq!(enhanced.family, "qwen3_asr");
        assert_eq!(enhanced.license, "Apache-2.0");
        assert_eq!(enhanced.languages, vec!["multilingual".to_string()]);
        assert!(enhanced.capabilities.language_detection);
        assert!(!enhanced.capabilities.streaming && !enhanced.capabilities.translate);
        assert_eq!(enhanced.file.filename, "Qwen3-ASR-Enhanced-0.6B-Q8_0.gguf");
        assert_eq!(enhanced.file.size, 850_423_584);
        assert_eq!(
            enhanced.file.revision,
            "759f8de7dfd86f82badc71b257be976834101663"
        );

        let ids: std::collections::HashSet<&str> = catalog()
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect();
        assert_eq!(ids.len(), catalog().models.len());
    }
}

#[cfg(test)]
mod streaming_tests {
    use super::catalog;

    #[test]
    fn streaming_capability_is_family_specific() {
        let by_id = |id: &str| catalog().models.iter().find(|m| m.id == id).unwrap();
        assert!(!by_id("parakeet-tdt-0.6b-v3").capabilities.streaming);
        assert!(!by_id("parakeet-ultra").capabilities.streaming);
        assert!(
            by_id("nemotron-3.5-asr-streaming-0.6b")
                .capabilities
                .streaming
        );
        assert!(by_id("moonshine-streaming-tiny").capabilities.streaming);
        assert!(
            by_id("voxtral-mini-4b-realtime-2602")
                .capabilities
                .streaming
        );
        assert!(!by_id("gigaam-v4-e2e-rnnt").capabilities.streaming);
        assert!(
            !by_id("nemotron-labs-unified-asr-0.6b")
                .capabilities
                .streaming
        );
        assert!(!by_id("whisper-large-v3").capabilities.streaming);
    }
}

#[cfg(all(test, unix))]
mod model_path_tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("vd-models-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn shared_symlink_target_keeps_file_and_lock_key() {
        let root = temp_root("symlink");
        let blob = root.join("blobs").join("abc");
        std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
        std::fs::write(&blob, b"shared model bytes").unwrap();

        let snap1 = root.join("snapshots").join("rev1").join("model.gguf");
        let snap2 = root.join("snapshots").join("rev2").join("model.gguf");
        std::fs::create_dir_all(snap1.parent().unwrap()).unwrap();
        std::fs::create_dir_all(snap2.parent().unwrap()).unwrap();
        symlink("../../blobs/abc", &snap1).unwrap();
        symlink("../../blobs/abc", &snap2).unwrap();

        let id1 = local_model_id(&snap1);
        let id2 = local_model_id(&snap2);
        assert_ne!(id1, id2, "each snapshot link is its own deletable entry");
        assert!(id1.contains("snapshots"));
        assert_eq!(local_path_from_id(&id1).unwrap(), entry_path(&snap1));
        assert_eq!(local_model_path(&id1).unwrap(), entry_path(&snap1));
        assert_eq!(canonical_path(&snap1), canonical_path(&blob));
        assert_eq!(
            local_lock_key(&canonical_path(&snap1)),
            local_lock_key(&canonical_path(&snap2))
        );

        // Removing snap1 leaves the blob and the sibling snapshot usable.
        assert!(!deletion_clears_active(&blob.to_string_lossy(), &snap1));
        assert!(!deletion_clears_active(&snap2.to_string_lossy(), &snap1));
        assert!(deletion_clears_active(&snap1.to_string_lossy(), &snap1));
        remove_file_entry(&snap1).unwrap();
        assert!(blob.exists());
        assert!(snap2.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn catalog_and_custom_aliases_share_the_known_lock_key() {
        let root = temp_root("catalog");
        let dir = root.join("models");
        std::fs::create_dir_all(&dir).unwrap();

        let cat = &catalog().models[0];
        let cat_file = dir.join(cat.file.local_name());
        std::fs::write(&cat_file, b"catalog").unwrap();
        let alias = dir.join("catalog-alias.gguf");
        symlink(cat.file.local_name(), &alias).unwrap();
        assert_eq!(
            known_model_id_for_target(&dir, &canonical_path(&alias), &[]),
            Some(cat.id.clone())
        );
        assert!(local_model_id(&alias).contains("catalog-alias.gguf"));
        assert_eq!(
            local_path_from_id(&local_model_id(&alias)).unwrap(),
            entry_path(&alias)
        );

        let custom = CustomModel {
            id: "custom-test".into(),
            name: "custom".into(),
            url: "https://example.invalid/model.gguf".into(),
            filename: "custom.gguf".into(),
            languages: Vec::new(),
            size: 0,
            sha256: None,
            added_at: 0,
        };
        let custom_file = dir.join(&custom.filename);
        std::fs::write(&custom_file, b"custom").unwrap();
        let custom_alias = dir.join("custom-alias.gguf");
        symlink(&custom.filename, &custom_alias).unwrap();
        assert_eq!(
            known_model_id_for_target(&dir, &canonical_path(&custom_alias), &[custom]),
            Some("custom-test".into())
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn regular_file_id_roundtrips_and_clears_equivalent_active_path() {
        let root = temp_root("regular");
        let dir = root.join("models");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("local.gguf");
        std::fs::write(&file, b"local").unwrap();

        let id = local_model_id(&file);
        assert!(id.ends_with("local.gguf"));
        assert_eq!(local_path_from_id(&id).unwrap(), entry_path(&file));
        assert_eq!(local_model_path(&id).unwrap(), entry_path(&file));
        let equivalent = dir.join(".").join("local.gguf");
        assert_eq!(local_model_id(&equivalent), id);
        assert!(deletion_clears_active(&equivalent.to_string_lossy(), &file));
        assert!(deletion_clears_active(&file.to_string_lossy(), &file));

        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn cleanup_capabilities_only_match_the_exact_catalog_path() {
        let root = temp_root("capabilities");
        let dir = root.join("models");
        std::fs::create_dir_all(&dir).unwrap();
        let model = catalog()
            .models
            .iter()
            .find(|model| model.capabilities.punctuation && model.capabilities.capitalization)
            .expect("punctuating catalog model");
        let exact = dir.join(model.file.local_name());
        std::fs::write(&exact, b"catalog").unwrap();
        assert_eq!(
            catalog_capabilities_for_path(&dir, &[], &exact),
            Some((true, true))
        );

        let cache = root
            .join("cache")
            .join("snapshot")
            .join(model.file.local_name());
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, b"local").unwrap();
        assert_eq!(catalog_capabilities_for_path(&dir, &[], &cache), None);
        assert_eq!(
            catalog_capabilities_for_path(
                &dir,
                std::slice::from_ref(&model.file.local_name().to_string()),
                &exact
            ),
            None
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod models_dir_tests {
    use super::{
        is_allowed_local_model_for, is_allowed_local_model_in, move_and_commit, move_model_files,
        parse_models_dir_target, rebase_path,
    };
    use std::path::Path;

    #[test]
    fn the_configured_models_folder_is_the_trusted_root() {
        // #656 follow-up: the import fix ignored the folder the user
        // configured (#462), so no model from it could be activated any more.
        let dir = std::env::temp_dir().join(format!("vd-model-effective-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let default = dir.join("default");
        let custom = dir.join("custom");
        std::fs::create_dir_all(&default).expect("create default dir");
        std::fs::create_dir_all(&custom).expect("create custom dir");
        std::fs::write(custom.join("custom.gguf"), b"model").expect("create model file");
        std::fs::write(default.join("default.gguf"), b"model").expect("create model file");
        let default_dir = || Ok::<std::path::PathBuf, String>(default.clone());

        let with_custom = crate::settings::Settings {
            models_dir: Some(custom.to_string_lossy().into_owned()),
            ..Default::default()
        };
        assert!(is_allowed_local_model_for(
            &with_custom,
            default_dir(),
            &custom.join("custom.gguf")
        ));
        assert!(!is_allowed_local_model_for(
            &with_custom,
            default_dir(),
            &default.join("default.gguf")
        ));

        let plain = crate::settings::Settings::default();
        assert!(is_allowed_local_model_for(
            &plain,
            default_dir(),
            &default.join("default.gguf")
        ));
        assert!(!is_allowed_local_model_for(
            &plain,
            default_dir(),
            &custom.join("custom.gguf")
        ));

        // A configured folder that does not exist falls back to the default
        // one, and nothing is created while deciding.
        let missing_dir = dir.join("missing");
        let missing = crate::settings::Settings {
            models_dir: Some(missing_dir.to_string_lossy().into_owned()),
            ..Default::default()
        };
        assert!(is_allowed_local_model_for(
            &missing,
            default_dir(),
            &default.join("default.gguf")
        ));
        assert!(!missing_dir.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_model_must_be_inside_the_supplied_roots() {
        // #656: the settings import validates against roots it passes in,
        // instead of reading settings while the settings lock is held.
        let dir = std::env::temp_dir().join(format!("vd-model-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let custom = dir.join("custom");
        std::fs::create_dir_all(&custom).expect("create temp models dir");
        std::fs::write(custom.join("a.gguf"), b"model").expect("create model file");
        std::fs::write(custom.join("notes.txt"), b"text").expect("create text file");
        let roots = vec![std::fs::canonicalize(&custom).expect("canonical root")];
        assert!(is_allowed_local_model_in(&custom.join("a.gguf"), &roots));
        assert!(!is_allowed_local_model_in(
            &dir.join("elsewhere/a.gguf"),
            &roots
        ));
        assert!(!is_allowed_local_model_in(
            &custom.join("notes.txt"),
            &roots
        ));
        assert!(!is_allowed_local_model_in(
            &custom.join("a.gguf"),
            &Vec::new()
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn target_folder_must_be_absolute_or_empty() {
        assert_eq!(parse_models_dir_target(None).unwrap(), None);
        assert_eq!(parse_models_dir_target(Some("   ")).unwrap(), None);
        assert!(parse_models_dir_target(Some("relative/path")).is_err());
        let abs = std::env::temp_dir();
        assert_eq!(
            parse_models_dir_target(Some(&abs.to_string_lossy())).unwrap(),
            Some(abs)
        );
    }

    #[test]
    fn active_path_is_rebased_only_inside_the_old_folder() {
        let from = std::env::temp_dir().join("vd-old-models");
        let to = Path::new(r"D:\VoiceDeck\models");
        let active = from.join("gigaam.gguf").to_string_lossy().into_owned();
        let rebased = rebase_path(&active, &from, to).expect("rebased");
        assert_eq!(
            rebased,
            to.join("gigaam.gguf").to_string_lossy().into_owned()
        );
        assert_eq!(rebase_path("E:/other/model.gguf", &from, to), None);
    }

    #[test]
    fn moving_models_keeps_files_and_refuses_overwrites() {
        let root = std::env::temp_dir().join(format!("vd-models-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let from = root.join("from");
        let to = root.join("to");
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("a.gguf"), b"alpha").unwrap();
        std::fs::write(from.join("b.bin"), b"beta").unwrap();
        let moved = move_model_files(&from, &to).expect("move");
        assert_eq!(moved, 2);
        assert!(!from.join("a.gguf").exists());
        assert_eq!(std::fs::read(to.join("a.gguf")).unwrap(), b"alpha");
        assert_eq!(std::fs::read(to.join("b.bin")).unwrap(), b"beta");

        // A conflicting name aborts before touching anything.
        let from2 = root.join("from2");
        let to2 = root.join("to2");
        std::fs::create_dir_all(&from2).unwrap();
        std::fs::create_dir_all(&to2).unwrap();
        std::fs::write(from2.join("same.gguf"), b"new").unwrap();
        std::fs::write(to2.join("same.gguf"), b"old").unwrap();
        assert!(move_model_files(&from2, &to2).is_err());
        assert_eq!(std::fs::read(from2.join("same.gguf")).unwrap(), b"new");
        assert_eq!(std::fs::read(to2.join("same.gguf")).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn settings_failure_rolls_moved_models_back() {
        let root = std::env::temp_dir().join(format!("vd-models-rollback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let from = root.join("from");
        let to = root.join("to");
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(from.join("a.gguf"), b"alpha").unwrap();
        std::fs::write(from.join("b.bin"), b"beta").unwrap();
        std::fs::write(to.join("keep.txt"), b"keep").unwrap();
        let result = move_and_commit(&from, &to, || Err("save settings: denied".into()));
        assert!(result.is_err());
        assert_eq!(std::fs::read(from.join("a.gguf")).unwrap(), b"alpha");
        assert_eq!(std::fs::read(from.join("b.bin")).unwrap(), b"beta");
        assert!(!to.join("a.gguf").exists());
        assert!(!to.join("b.bin").exists());
        assert_eq!(std::fs::read(to.join("keep.txt")).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(&root);
    }
}
