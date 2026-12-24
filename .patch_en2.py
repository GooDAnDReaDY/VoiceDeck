from pathlib import Path

p = Path("/mnt/external/Project/DONE/voicedeck/.worktrees/release-029/src-tauri/src/cleanup_engine.rs")
s = p.read_text(encoding="utf-8")


def sub(old, new):
    global s
    assert s.count(old) == 1, (old[:70], s.count(old))
    s = s.replace(old, new)


# One runtime per model directory: Russian and English are loaded separately.
sub(
    """static RUNTIME: OnceLock<Mutex<Option<CleanupRuntime>>> = OnceLock::new();""",
    """static RUNTIMES: OnceLock<Mutex<std::collections::HashMap<PathBuf, CleanupRuntime>>> =
    OnceLock::new();""",
)

sub(
    """static DOWNLOAD_ATTEMPTED: AtomicBool = AtomicBool::new(false);""",
    """static DOWNLOAD_ATTEMPTED: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();""",
)

# Installer: which version and manifest, with a per-version single attempt.
sub(
    """fn ensure_model_dir() -> Option<PathBuf> {
    if let Some(dir) = model_dir() {
        // The model is already cached (or bundled): reclaim older caches.
        // install_version is not called in this path, so the sweep happens
        // here.
        if let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) {
            prune_versions(parent, &name.to_string_lossy());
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
}""",
    """fn ensure_model_dir() -> Option<PathBuf> {
    ensure_model_dir_for(CLEANUP_MODEL_VERSION, MANIFEST_JSON)
}

/// Installed directory for one model family, downloading the bundled version
/// once if it is missing.
fn ensure_model_dir_for(version: &str, manifest_json: &str) -> Option<PathBuf> {
    let prefix = version.split('-').next().map(|part| format!("{part}-")).unwrap_or_default();
    if let Some(dir) = model_dir_with_prefix(&format!("{prefix}v")) {
        if let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) {
            prune_versions(parent, &name.to_string_lossy());
        }
        return Some(dir);
    }
    if !auto_install_allowed() {
        return None;
    }
    {
        let attempted = DOWNLOAD_ATTEMPTED.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
        let Ok(mut attempted) = attempted.lock() else {
            return None;
        };
        if !attempted.insert(version.to_string()) {
            return None;
        }
    }
    let manifest: Value = match serde_json::from_str(manifest_json) {
        Ok(manifest) => manifest,
        Err(error) => {
            log::warn!("cleanup manifest for {version} is broken: {error}");
            return None;
        }
    };
    match install_version(version, &manifest) {
        Ok(dir) => {
            log::info!("cleanup model {version} installed to {}", dir.display());
            Some(dir)
        }
        Err(error) => {
            log::warn!("cleanup model {version} auto-install skipped: {error}");
            None
        }
    }
}""",
)

# A runtime library may live in a sibling version directory: both models share
# one ONNX Runtime instead of downloading it twice.
sub(
    """fn has_model_files(dir: &Path) -> bool {
    dir.join("cleanup_int8.onnx").is_file()
        && dir.join("tokenizer.json").is_file()
        && runtime_lib_name()
            .map(|name| dir.join(name).is_file())
            .unwrap_or(false)
}""",
    """fn has_model_files(dir: &Path) -> bool {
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
}""",
)

sub(
    """        let size = spec
            .get("size")
            .and_then(Value::as_u64)
            .ok_or_else(|| "manifest entry missing size".to_string())?;
        let sha = spec
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| "manifest entry missing sha256".to_string())?;
        let path = dir.join(local_name);""",
    """        let size = spec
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
        };""",
)

# The installer may reuse a byte-identical runtime from another version.
sub(
    """            let local_path = staging.join(local_name);
            let mut errors = Vec::new();
            let mut installed = false;
            for base in &bases {""",
    """            let local_path = staging.join(local_name);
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
                            fs::copy(&existing, &local_path).map_err(|error| {
                                format!("copy {}: {error}", existing.display())
                            })?;
                            installed = true;
                        }
                    }
                }
            }
            for base in &bases {
                if installed {
                    break;
                }""",
)

# Language pick: Cyrillic keeps the Russian model, else English text gets the
# English one, everything else stays on the rules.
sub(
    """pub(crate) fn cleanup_text(text: &str) -> Option<String> {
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
}""",
    """pub(crate) fn cleanup_text(text: &str) -> Option<String> {
    if text.trim().is_empty() {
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
}""",
)

p.write_text(s, encoding="utf-8")
print("patched")
