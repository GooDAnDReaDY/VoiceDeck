// Tauri command signatures mirror the IPC field list; splitting them into
// request structs would hide the wire contract. Config builders assign fields
// one by one for review, and PCM decoders spell out their sample width.
#![allow(
    clippy::too_many_arguments,
    clippy::field_reassign_with_default,
    clippy::chunks_exact_to_as_chunks
)]

mod ai_intent;
mod app_commands;
mod app_modes;
mod asr_stats;
mod assistant;
mod atomic_file;
mod audio_cue;
mod audio_manager;
mod audio_mute;
mod autostart;
mod budgets;
mod calc;
mod chunking;
mod cleanup_engine;
mod cleanup_policy;
mod command_mode;
mod compute;
mod corrections;
mod cpu_guard;
mod crash;
mod cuda_compat;
mod delivery_queue;
mod dictionary;
mod doctor;
mod download_throttle;
mod egress;
mod end_word;
mod engine_manager;
mod file_queue;
mod file_transcribe;
mod file_txt;
mod gpu_quarantine;
mod hash;
mod history;
mod history_chat;
mod history_search;
mod hooks;
mod hotkey_manager;
#[cfg(target_os = "linux")]
mod hotkey_portal;
mod import_hub;
mod insert_protocol;
mod insert_verify;
#[cfg(windows)]
mod keyboard_hook;
#[cfg(target_os = "linux")]
mod linux_audio;
mod live_captions;
mod live_editor;
mod llm;
mod local_llm;
mod loopback_api;
#[cfg(target_os = "macos")]
mod macos;
mod mcp;
mod media_pause;
mod meeting;
mod meeting_confirm;
mod mic_take;
mod mode_setup;
mod model_registry;
mod models;
#[cfg(windows)]
mod mouse_hook;
mod notices;
mod numwords;
mod openai_api;
mod output_pipeline;
mod overlay;
mod paste;
mod paste_fallback;
mod paths;
mod picker;
mod postprocess;
mod preview;
mod profanity;
mod project_context;
mod punct_rules;
mod punctuation;
mod reconcile;
mod recovery;
mod redact;
mod result_panel;
mod runtime_packages;
mod secrets;
mod sentence_shape;
mod session_outcome;
mod settings;
mod setup;
mod side_hotkey;
mod snippets;
mod status;
mod status_file;
mod streaming;
mod sync;
mod term_sets;
mod text_case;
mod timestamps;
mod tinyasr_engine;
mod translation;
mod translation_mt;
mod tray;
mod update_worker;
mod vocab;
mod wasapi_loopback;
mod wayland;
mod word_learning;
mod word_wizard;
mod wordbook;
#[cfg(target_os = "linux")]
mod x11_clipboard;

#[cfg(target_os = "linux")]
use std::path::Path;
use tauri::{Emitter, Manager};

#[tauri::command]
fn app_info() -> serde_json::Value {
    serde_json::json!({
        "name": env!("CARGO_PKG_NAME"),
        "version": env!("CARGO_PKG_VERSION"),
    })
}

#[cfg(target_os = "macos")]
fn macos_system_audio_available() -> bool {
    crate::macos::system_audio_available()
}

#[cfg(not(target_os = "macos"))]
fn macos_system_audio_available() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn macos_media_remote_available() -> bool {
    crate::macos::media_remote_available()
}

#[cfg(not(target_os = "macos"))]
fn macos_media_remote_available() -> bool {
    false
}

/// What this build's platform can actually do. The Studio hides settings
/// that would have no effect here instead of storing values nobody reads
/// (mouse-button and hold-Space hotkeys need Windows low-level hooks today).
#[tauri::command]
fn platform_caps() -> serde_json::Value {
    let windows = cfg!(windows);
    let linux = cfg!(target_os = "linux");
    let macos = cfg!(target_os = "macos");
    let macos_arm = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    let macos_audio = macos && macos_system_audio_available();
    let macos_media = macos && macos_media_remote_available();
    let platform = if windows {
        "windows"
    } else if macos {
        "macos"
    } else if linux {
        "linux"
    } else {
        "unknown"
    };
    serde_json::json!({
        "platform": platform,
        "mouse_button": windows,
        "hold_space_mute": windows,
        "side_modifiers": windows,
        "meetings": windows || linux || macos_audio,
        "system_audio": windows || linux || macos_audio,
        "media_pause": windows || linux || macos_media,
        "local_cleanup": windows || linux || macos_arm,
        "local_translation": windows || linux || macos_arm,
        "local_assistant": windows || linux || macos_arm,
    })
}

/// Open the macOS Privacy & Security pane for a permission the setup check
/// reports as missing (accessibility or microphone).
#[tauri::command]
fn open_permission_settings(window: tauri::Window, kind: String) -> Result<(), String> {
    require_desktop(&window)?;
    #[cfg(target_os = "macos")]
    {
        match kind.as_str() {
            "accessibility" => {
                crate::macos::open_accessibility_settings();
                Ok(())
            }
            "microphone" => {
                crate::macos::open_microphone_settings();
                Ok(())
            }
            _ => Err("unknown permission kind".into()),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
        Err("permission settings are only available on macOS".into())
    }
}

/// Commands that can delete files, execute a hook, or change the native
/// engine are only valid from the full Studio window, never the flyout.
pub(crate) fn require_studio(window: &tauri::Window) -> Result<(), String> {
    if window.label() == "studio" {
        Ok(())
    } else {
        Err("this action is only available in the Studio window".into())
    }
}

/// Trusted surfaces: the tray flyout ("main") and Studio. Commands that
/// touch local files are allowed from both but nowhere else (audit M16).
pub fn require_desktop(window: &tauri::Window) -> Result<(), String> {
    match window.label() {
        "main" | "studio" => Ok(()),
        _ => Err("this command requires the flyout or Studio window".into()),
    }
}

/// Linux distributes the transcribe.cpp shared libraries and CPU backend
/// variants as read-only app resources, while the ggml loader takes a single
/// directory for both bundled CPU variants and downloaded GPU modules. Copy
/// the small CPU modules into the user-writable backend directory at startup.
#[cfg(target_os = "linux")]
fn bundled_cpu_module_names() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static NAMES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    NAMES.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

#[cfg(target_os = "linux")]
fn provision_bundled_backends(source: &Path, dst: &Path) {
    let Ok(entries) = std::fs::read_dir(source) else {
        return;
    };
    if let Err(error) = std::fs::create_dir_all(dst) {
        log::warn!("linux backends: cannot create {}: {error}", dst.display());
        return;
    }
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("libggml-cpu-") || !name.ends_with(".so") {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let target = dst.join(name);
        let current_ok = std::fs::symlink_metadata(&target)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false)
            && std::fs::read(&target).map(|b| b == bytes).unwrap_or(false);
        if !current_ok {
            if let Err(error) = crate::atomic_file::write_atomic(&target, &bytes) {
                log::warn!("linux backends: cannot copy {name}: {error}");
                continue;
            }
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755));
        }
        if let Ok(mut names) = bundled_cpu_module_names().lock() {
            names.insert(name.to_string());
        }
        if !current_ok {
            log::debug!("linux backends: provisioned {name}");
        }
    }
}

/// Provision before the very first backend initialization (which happens
/// while the logger starts, before the Tauri app handle exists). In `.deb`
/// and AppImage layouts the binary lives in `bin/` and resources in
/// `../lib/VoiceDeck/linux-libs`.
#[cfg(target_os = "linux")]
fn provision_linux_backend_modules_from_exe() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(bin) = exe.parent() else {
        return;
    };
    let Some(dst) = runtime_packages::backend_module_dir() else {
        return;
    };
    let mut candidates = vec![bin.join("linux-libs")];
    if let Some(prefix) = bin.parent() {
        candidates.push(prefix.join("lib").join("VoiceDeck").join("linux-libs"));
    }
    if let Some(source) = candidates.into_iter().find(|path| path.is_dir()) {
        provision_bundled_backends(&source, &dst);
    }
}

#[cfg(target_os = "linux")]
fn provision_linux_backend_modules(app: &tauri::AppHandle) {
    use tauri::Manager;
    let Ok(resource_dir) = app.path().resource_dir() else {
        return;
    };
    let source = resource_dir.join("linux-libs");
    let Some(dst) = runtime_packages::backend_module_dir() else {
        return;
    };
    if source.is_dir() {
        provision_bundled_backends(&source, &dst);
    }
}

fn backend_module_present(name: &str) -> bool {
    if !cfg!(feature = "dynamic-backends") {
        return true;
    }
    let Some(path) = runtime_packages::backend_module_dir().map(|dir| dir.join(name)) else {
        return false;
    };
    path.is_file() && runtime_packages::backend_module_verified(name, &path)
}

#[cfg(windows)]
const CUDA_MODULE: &str = "ggml-cuda.dll";
#[cfg(target_os = "linux")]
const CUDA_MODULE: &str = "libggml-cuda.so";
#[cfg(not(any(windows, target_os = "linux")))]
const CUDA_MODULE: &str = "";

#[cfg(windows)]
const VULKAN_MODULE: &str = "ggml-vulkan.dll";
#[cfg(target_os = "linux")]
const VULKAN_MODULE: &str = "libggml-vulkan.so";
#[cfg(not(any(windows, target_os = "linux")))]
const VULKAN_MODULE: &str = "";

fn cuda_module_present() -> bool {
    !CUDA_MODULE.is_empty() && backend_module_present(CUDA_MODULE)
}

fn vulkan_module_present() -> bool {
    !VULKAN_MODULE.is_empty() && backend_module_present(VULKAN_MODULE)
}

/// Linux system library search directories (`LD_LIBRARY_PATH` first, then the
/// multiarch and legacy paths used by Debian/Ubuntu and Fedora).
#[cfg(target_os = "linux")]
fn linux_library_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("LD_LIBRARY_PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    for dir in [
        "/usr/local/lib",
        "/usr/local/cuda/lib64",
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib64",
        "/usr/lib",
        "/lib/x86_64-linux-gnu",
        "/lib64",
        "/lib",
    ] {
        dirs.push(std::path::PathBuf::from(dir));
    }
    dirs
}

/// CUDA is delay-loaded: the app must start on machines without the CUDA
/// Toolkit. Check the three runtime DLLs before registering the backend.
pub(crate) fn cuda_system_present() -> bool {
    #[cfg(windows)]
    {
        let dlls = ["cudart64_13.dll", "cublas64_13.dll", "cublasLt64_13.dll"];
        let managed = runtime_packages::cuda_dir();
        let mut dirs = Vec::new();
        if let Ok(base) = std::env::var("CUDA_PATH") {
            let base = std::path::PathBuf::from(base);
            dirs.push(base.join("bin"));
            dirs.push(base.join("bin").join("x64"));
        }
        if let Some(path) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                dirs.push(dir.to_path_buf());
            }
        }
        dirs.retain(|dir| managed.as_deref() != Some(dir.as_path()));
        return dlls
            .iter()
            .all(|dll| dirs.iter().any(|dir| dir.join(dll).is_file()));
    }
    #[cfg(target_os = "linux")]
    {
        let libs = ["libcudart.so.13", "libcublas.so.13", "libcublasLt.so.13"];
        return linux_library_dirs()
            .iter()
            .any(|dir| libs.iter().all(|lib| dir.join(lib).is_file()));
    }
    #[allow(unreachable_code)]
    false
}

fn cuda_runtime_present() -> bool {
    cuda_module_present() && (cuda_system_present() || runtime_packages::cuda_installed())
}

pub(crate) fn vulkan_system_present() -> bool {
    #[cfg(windows)]
    {
        let managed = runtime_packages::vulkan_dir();
        let mut dirs = Vec::new();
        if let Ok(windir) = std::env::var("SystemRoot") {
            dirs.push(std::path::PathBuf::from(windir).join("System32"));
        }
        if let Some(path) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                dirs.push(dir.to_path_buf());
            }
        }
        dirs.retain(|dir| managed.as_deref() != Some(dir.as_path()));
        return dirs.iter().any(|dir| dir.join("vulkan-1.dll").is_file());
    }
    #[cfg(target_os = "linux")]
    {
        // Linux always uses the system Vulkan loader; drivers install it.
        return linux_library_dirs()
            .iter()
            .any(|dir| dir.join("libvulkan.so.1").is_file());
    }
    #[allow(unreachable_code)]
    false
}

fn vulkan_runtime_present() -> bool {
    vulkan_module_present() && (vulkan_system_present() || runtime_packages::vulkan_installed())
}

#[cfg(windows)]
static MANAGED_RUNTIME_PATHS: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Rebuild PATH with the currently verified runtime dirs first. Directories
/// added by an earlier pass are removed even when their package no longer
/// verifies, so a corrupt managed DLL cannot stay reachable through PATH.
#[cfg_attr(not(windows), allow(dead_code))]
fn rebuild_path(
    current: impl IntoIterator<Item = std::path::PathBuf>,
    managed: &[std::path::PathBuf],
    desired: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    let mut out = desired.to_vec();
    for path in current {
        if managed.contains(&path) || desired.contains(&path) {
            continue;
        }
        out.push(path);
    }
    out
}

fn prepare_runtime_paths() {
    #[cfg(windows)]
    {
        let mut desired: Vec<std::path::PathBuf> = Vec::new();
        // Only expose managed DLL directories after their hashes match the
        // component manifest; existence alone is not enough for the loader.
        if runtime_packages::cuda_installed() {
            if let Some(dir) = runtime_packages::cuda_dir().filter(|d| d.is_dir()) {
                desired.push(dir);
            }
        }
        if runtime_packages::vulkan_installed() {
            if let Some(dir) = runtime_packages::vulkan_dir().filter(|d| d.is_dir()) {
                desired.push(dir);
            }
        }
        if let Ok(base) = std::env::var("CUDA_PATH") {
            let base = std::path::PathBuf::from(base);
            for dir in [base.join("bin").join("x64"), base.join("bin")] {
                if dir.is_dir() {
                    desired.push(dir);
                }
            }
        }

        let mut known = MANAGED_RUNTIME_PATHS
            .lock()
            .map(|mut guard| std::mem::take(&mut *guard))
            .unwrap_or_default();
        // A fresh worker inherits PATH from the GUI. Strip the known managed
        // locations even if this process never added them itself, so an inherited
        // stale DLL directory cannot survive a failed hash check.
        known.extend(runtime_packages::cuda_dir());
        known.extend(runtime_packages::vulkan_dir());
        let current = std::env::var_os("PATH")
            .map(|old| std::env::split_paths(&old).collect::<Vec<_>>())
            .unwrap_or_default();
        let merged = rebuild_path(current, &known, &desired);
        if let Ok(joined) = std::env::join_paths(&merged) {
            std::env::set_var("PATH", joined);
        }
        if let Ok(mut guard) = MANAGED_RUNTIME_PATHS.lock() {
            *guard = desired;
        }
    }
}

const LOADER_BACKEND_NAMES: &[&str] = &[
    "blas", "zendnn", "zdnn", "cann", "cuda", "hip", "metal", "rpc", "sycl", "vulkan", "virtgpu",
    "opencl", "hexagon", "musa", "openvino", "cpu",
];

#[cfg(windows)]
// Keep in sync with the CPU module list in installer/voicedeck.nsi: a module
// the installer ships but this list omits is quarantined on the next launch.
// The dynamic build with GGML_CPU_ALL_VARIANTS=OFF emits the generic
// ggml-cpu.dll, so it must be listed next to the per-architecture variants.
const BUNDLED_CPU_MODULES: &[&str] = &[
    "ggml-cpu.dll",
    "ggml-cpu-alderlake.dll",
    "ggml-cpu-cannonlake.dll",
    "ggml-cpu-cascadelake.dll",
    "ggml-cpu-haswell.dll",
    "ggml-cpu-icelake.dll",
    "ggml-cpu-sandybridge.dll",
    "ggml-cpu-skylakex.dll",
    "ggml-cpu-sse42.dll",
    "ggml-cpu-x64.dll",
];

fn backend_loader_candidate(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let (prefix, ext) = if cfg!(windows) {
        ("ggml-", ".dll")
    } else {
        ("libggml-", ".so")
    };
    if !lower.starts_with(prefix) || !lower.ends_with(ext) {
        return false;
    }
    LOADER_BACKEND_NAMES.iter().any(|base| {
        let exact = format!("{prefix}{base}{ext}");
        let dashed = format!("{prefix}{base}-");
        lower == exact || lower.starts_with(&dashed)
    })
}

fn bundled_cpu_module(name: &str) -> bool {
    #[cfg(windows)]
    {
        BUNDLED_CPU_MODULES.contains(&name.to_ascii_lowercase().as_str())
    }
    #[cfg(target_os = "linux")]
    {
        bundled_cpu_module_names()
            .lock()
            .map(|names| names.contains(name))
            .unwrap_or(false)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = name;
        false
    }
}

/// The ggml dynamic loader enumerates every `[lib]ggml-<name>-*` module in
/// the directory and loads each one before our manifest check runs. Quarantine
/// anything that is not a bundled CPU module or a SHA-256-verified component
/// before the loader ever sees the directory (audit 0.2.8).
fn sanitize_backend_modules(dir: &std::path::Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("read backend dir {}: {e}", dir.display()))?;
    let mut quarantine: Option<std::path::PathBuf> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !backend_loader_candidate(name) {
            continue;
        }
        let regular = std::fs::symlink_metadata(&path)
            .map(|meta| meta.file_type().is_file())
            .unwrap_or(false);
        let allowed = regular
            && (bundled_cpu_module(name) || runtime_packages::backend_module_verified(name, &path));
        if allowed {
            continue;
        }
        let qdir = quarantine.get_or_insert_with(|| dir.join(".quarantined-backends"));
        let qpath = qdir.clone();
        let _ = std::fs::create_dir_all(&qpath);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dest = qpath.join(format!("{name}.{}.{nanos}", std::process::id()));
        if let Err(rename_err) = std::fs::rename(&path, &dest) {
            if let Err(remove_err) = std::fs::remove_file(&path) {
                return Err(format!(
                    "refusing untrusted backend module {name}: quarantine failed ({rename_err}); remove failed ({remove_err})"
                ));
            }
        }
        log::warn!("backend integrity: quarantined untrusted module {name}");
    }
    Ok(())
}

/// Backend loading (Vulkan/CUDA driver init) recurses deeply inside the GPU
/// drivers and overflowed the default stack twice (0.1.106 in the worker,
/// 0.1.115 in the GUI when a second init ran on the main thread). Initialize
/// exactly once, on a dedicated 64 MB-stack thread, no matter which thread
/// calls; later calls are no-ops against the already-loaded registry.
static BACKENDS_INIT: std::sync::Once = std::sync::Once::new();

pub(crate) fn init_backends_safe() {
    BACKENDS_INIT.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("backend-init".into())
            .stack_size(64 * 1024 * 1024)
            .spawn(|| {
                prepare_runtime_paths();
                #[cfg(target_os = "linux")]
                provision_linux_backend_modules_from_exe();
                // Out-of-tree backend injection via the environment is not part
                // of the signed component model; the registry filter below also
                // excludes the OTHER/external bit.
                std::env::remove_var("GGML_BACKEND_PATH");
                use transcribe_cpp::BackendMask;
                let mut allowed =
                    BackendMask::from_bits(BackendMask::ALL.bits() & !BackendMask::OTHER.bits());
                if cfg!(feature = "cuda")
                    && (!cuda_runtime_present()
                        || (cuda_module_present()
                            && crate::cuda_compat::backend_block_reason().is_some()))
                {
                    allowed = BackendMask::from_bits(allowed.bits() & !BackendMask::CUDA.bits());
                }
                if cfg!(feature = "vulkan") && !vulkan_runtime_present() {
                    allowed = BackendMask::from_bits(allowed.bits() & !BackendMask::VULKAN.bits());
                }
                let module_dir = if cfg!(feature = "dynamic-backends") {
                    runtime_packages::backend_module_dir()
                } else {
                    None
                };
                if let Some(dir) = module_dir.as_deref() {
                    if let Err(error) = sanitize_backend_modules(dir) {
                        log::error!("backend integrity: {error}; refusing to load backends");
                        return;
                    }
                }
                let _ = transcribe_cpp::init_backends_with(module_dir.as_deref(), allowed);
            })
            .map(|handle| handle.join());
    });
}

/// Enumerate the registered compute devices on a dedicated 64 MB-stack
/// thread. Device enumeration (Vulkan/DXGI driver discovery) recurses
/// deeply inside the GPU drivers — the same failure mode as backend init
/// (0.1.106 worker, 0.1.116 GUI). Enumerations are also serialized:
/// several Studio panels request machine info concurrently on mount, and
/// concurrent registry walks raced (0.2.2 Components hang/crash).
static DEVICES_ENUM_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn enumerate_devices() -> Vec<transcribe_cpp::Device> {
    init_backends_safe();
    let _guard = DEVICES_ENUM_LOCK.lock();
    std::thread::Builder::new()
        .name("device-enum".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(transcribe_cpp::devices)
        .ok()
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default()
}

/// Upper bound for one worker transcription request: 30 minutes at 16 kHz.
const MAX_PCM_SAMPLES: usize = 16_000 * 60 * 30;

/// Reject missing, empty or oversized PCM lengths before allocating.
fn checked_pcm_len(v: &serde_json::Value) -> Option<usize> {
    let len = v.get("pcm_len")?.as_u64()? as usize;
    (len > 0 && len <= MAX_PCM_SAMPLES).then_some(len)
}

/// Inference worker entry: the app spawns ITSELF with --worker so the
/// engine lives in a separate process without shipping a second binary.
fn load_worker_model(req: &serde_json::Value, path: &str) -> Result<transcribe_cpp::Model, String> {
    use transcribe_cpp::{Backend, Model, ModelOptions};
    let requested = match req
        .get("backend")
        .and_then(|x| x.as_str())
        .unwrap_or("auto")
    {
        "cpu" => Backend::Cpu,
        "vulkan" => Backend::Vulkan,
        "cuda" => Backend::Cuda,
        "metal" => Backend::Metal,
        "rocm" => Backend::Rocm,
        _ => Backend::Auto,
    };
    // Exact device selection: resolve the stable key inside this process and
    // let the device kind pin the backend. A missing device (unplugged GPU,
    // changed driver order) falls back to the requested backend's policy.
    let key = req.get("device").and_then(|x| x.as_str());
    let (backend, device) = crate::compute::select_device(requested, key);
    if let Some(found) = &device {
        log::info!(
            "worker: pinned device {} [{}] ({})",
            found.name,
            found.kind,
            key.unwrap_or_default()
        );
    }
    if matches!(backend, Backend::Cuda) {
        if let Some(reason) = crate::cuda_compat::backend_block_reason() {
            return Err(format!("CUDA backend unavailable: {reason}"));
        }
        if !cuda_runtime_present() {
            return Err(
                "CUDA runtime not found (install the NVIDIA CUDA Toolkit or use Vulkan)".into(),
            );
        }
    }
    if matches!(backend, Backend::Vulkan) && !vulkan_runtime_present() {
        return Err("Vulkan loader not found (install the GPU driver or Vulkan runtime)".into());
    }
    Model::load_with(
        path,
        &ModelOptions {
            backend,
            device,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())
}

fn read_stream_pcm(reader: &mut impl std::io::BufRead, len: usize) -> Result<Vec<f32>, String> {
    let mut bytes = vec![0u8; len.saturating_mul(4)];
    reader.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect())
}

/// Consume a PCM payload attached to an unknown command so the next JSON
/// frame starts on a line boundary instead of inside binary f32 data.
fn discard_stream_pcm(reader: &mut impl std::io::BufRead, v: &serde_json::Value) -> bool {
    let Some(len) = checked_pcm_len(v) else {
        return false;
    };
    let mut remaining = len.saturating_mul(4);
    let mut buf = [0u8; 8 * 1024];
    while remaining > 0 {
        let take = remaining.min(buf.len());
        match reader.read(&mut buf[..take]) {
            Ok(0) | Err(_) => return false,
            Ok(n) => remaining -= n,
        }
    }
    true
}

fn run_stream_worker(
    model: &transcribe_cpp::Model,
    reader: &mut impl std::io::BufRead,
    reply: &impl Fn(serde_json::Value),
    start: &serde_json::Value,
) -> Result<(), String> {
    let start_id = start.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
    let raw_vocabulary: Vec<String> = start
        .get("vocabulary")
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let supports_vocabulary = model.supports(transcribe_cpp::Feature::Vocabulary);
    if !raw_vocabulary.is_empty() && !supports_vocabulary {
        log::info!(
            "worker: model has no vocabulary feature; ignoring {} term(s) for streaming",
            raw_vocabulary.len()
        );
    }
    let mut run_opts = transcribe_cpp::RunOptions::default();
    run_opts.vocabulary =
        crate::dictionary::vocabulary_for_model(supports_vocabulary, raw_vocabulary);
    run_opts.language = start
        .get("language")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut session = model.session().map_err(|e| e.to_string())?;
    let mut stream = session
        .stream(&run_opts, &transcribe_cpp::StreamOptions::default())
        .map_err(|e| e.to_string())?;
    reply(serde_json::json!({"ev":"ready","id":start_id}));
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            stream.reset();
            return Ok(());
        }
        let v: serde_json::Value = match serde_json::from_str(line.trim()) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
        match v.get("cmd").and_then(|x| x.as_str()) {
            Some("stream_feed") => {
                let Some(len) = checked_pcm_len(&v) else {
                    reply(serde_json::json!({
                        "ev":"error","id":id,
                        "msg": format!("invalid pcm_len; limit is {MAX_PCM_SAMPLES} samples")
                    }));
                    stream.reset();
                    return Ok(());
                };
                let pcm = match read_stream_pcm(reader, len) {
                    Ok(p) => p,
                    Err(e) => {
                        reply(serde_json::json!({"ev":"error","id":id,"msg":format!("pcm: {e}")}));
                        stream.reset();
                        return Ok(());
                    }
                };
                let stream_started = std::time::Instant::now();
                match stream.feed(&pcm) {
                    Ok(_) => {
                        let text = stream.text();
                        reply(serde_json::json!({
                            "ev":"stream",
                            "id":id,
                            "committed":text.committed,
                            "tentative":text.tentative,
                            "final":false,
                            "infer_ms": stream_started.elapsed().as_millis() as u64,
                            "audio_ms": (pcm.len() as u64) * 1000 / 16000
                        }));
                    }
                    Err(e) => {
                        reply(
                            serde_json::json!({"ev":"error","id":id,"msg":format!("stream feed: {e}")}),
                        );
                        stream.reset();
                        return Ok(());
                    }
                }
            }
            Some("stream_end") => {
                if let Err(e) = stream.finalize() {
                    reply(
                        serde_json::json!({"ev":"error","id":id,"msg":format!("stream finalize: {e}")}),
                    );
                    stream.reset();
                    return Ok(());
                }
                let text = stream.text();
                reply(
                    serde_json::json!({"ev":"stream","id":id,"committed":text.committed,"tentative":text.tentative,"final":true}),
                );
                return Ok(());
            }
            Some("stream_cancel") => {
                stream.reset();
                reply(serde_json::json!({"ev":"cancelled","id":id}));
                return Ok(());
            }
            _ => {
                // A foreign command must not destroy the live stream: reply
                // with an error and keep the session state (audit 0.1.113).
                let _ = discard_stream_pcm(reader, &v);
                reply(serde_json::json!({"ev":"error","id":id,"msg":"unknown stream command"}));
                return Ok(());
            }
        }
    }
}

/// Streaming protocol for TinyASR: `stream_begin`, `stream_feed`, `stream_end`
/// and `stream_cancel` use the same JSON envelopes as the transcribe.cpp
/// stream worker. If the language is automatic (or the requested code is not
/// supported by the pack), keep a rolling 30-second buffer and wait for two
/// consecutive equal tinylid detections before opening the session.
fn run_tinyasr_stream_worker(
    engine: &crate::tinyasr_engine::Engine,
    reader: &mut impl std::io::BufRead,
    reply: &impl Fn(serde_json::Value),
    start: &serde_json::Value,
) -> Result<(), String> {
    let start_id = start.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
    let vocabulary: Vec<String> = start
        .get("vocabulary")
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let requested_language = start
        .get("language")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        .map(str::to_string);
    let mut pending_pcm: Vec<f32> = Vec::new();
    let mut language_gate = crate::tinyasr_engine::LanguageGate::new();
    let mut fed_samples = 0usize;
    let mut last_detect_at = 0usize;
    let mut accumulator = crate::tinyasr_engine::StreamAccumulator::new();
    let mut session: Option<tinyasr::Session<'_>> = None;
    reply(serde_json::json!({"ev":"ready","id":start_id}));
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return Ok(());
        }
        let v: serde_json::Value = match serde_json::from_str(line.trim()) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
        match v.get("cmd").and_then(|x| x.as_str()) {
            Some("stream_feed") => {
                let Some(len) = checked_pcm_len(&v) else {
                    reply(serde_json::json!({
                        "ev":"error","id":id,
                        "msg": format!("invalid pcm_len; limit is {MAX_PCM_SAMPLES} samples")
                    }));
                    return Ok(());
                };
                let pcm = match read_stream_pcm(reader, len) {
                    Ok(p) => p,
                    Err(e) => {
                        reply(serde_json::json!({"ev":"error","id":id,"msg":format!("pcm: {e}")}));
                        return Ok(());
                    }
                };
                let started = std::time::Instant::now();
                if session.is_none() {
                    pending_pcm.extend_from_slice(&pcm);
                    fed_samples = fed_samples.saturating_add(pcm.len());
                    // Keep a rolling 30-second window: leading silence must
                    // not pin the model to a wrong language when speech later
                    // arrives, and memory stays bounded.
                    let max_pending = 30 * 16_000;
                    if pending_pcm.len() > max_pending {
                        let excess = pending_pcm.len() - max_pending;
                        pending_pcm.drain(..excess);
                    }
                    // Explicit supported language starts immediately. Auto
                    // mode (and an unsupported explicit setting) waits for
                    // two seconds and then two consecutive equal tinylid
                    // answers, so a single noisy 0.5 s prediction cannot lock
                    // Russian speech to Ukrainian for the whole recording.
                    let requested_match = requested_language
                        .as_deref()
                        .and_then(|lang| engine.match_model_language(lang));
                    let language = if let Some(matched) = requested_match {
                        Some(matched)
                    } else if engine.has_language_detector() {
                        if pending_pcm.len() >= crate::tinyasr_engine::STREAM_LANGUAGE_MIN_SAMPLES
                            && (last_detect_at == 0
                                || fed_samples
                                    >= last_detect_at
                                        + crate::tinyasr_engine::STREAM_LANGUAGE_STEP_SAMPLES)
                        {
                            last_detect_at = fed_samples;
                            language_gate.observe(engine.detect_language_scored(&pending_pcm))
                        } else {
                            None
                        }
                    } else if pending_pcm.len() >= 16_000 {
                        // No detector: keep the one-second fallback.
                        Some(engine.resolve_language(requested_language.as_deref(), &pending_pcm))
                    } else {
                        None
                    };
                    let Some(language) = language else {
                        reply(serde_json::json!({
                            "ev":"stream",
                            "id":id,
                            "committed":"",
                            "tentative":"",
                            "final":false,
                            "infer_ms":0,
                            "audio_ms": (pcm.len() as u64) * 1000 / 16000
                        }));
                        continue;
                    };
                    match engine.stream_session(&language, &vocabulary) {
                        Ok(s) => session = Some(s),
                        Err(e) => {
                            reply(serde_json::json!({"ev":"error","id":id,"msg":e}));
                            return Ok(());
                        }
                    }
                }
                let processed = if let Some(s) = session.as_mut() {
                    if !pending_pcm.is_empty() {
                        let buffered = std::mem::take(&mut pending_pcm);
                        s.push(&buffered)
                    } else {
                        s.push(&pcm)
                    }
                } else {
                    Vec::new()
                };
                let (committed, tentative) = accumulator.apply(processed);
                reply(serde_json::json!({
                    "ev":"stream",
                    "id":id,
                    "committed":committed,
                    "tentative":tentative,
                    "final":false,
                    "infer_ms": started.elapsed().as_millis() as u64,
                    "audio_ms": (pcm.len() as u64) * 1000 / 16000
                }));
            }
            Some("stream_end") => {
                if session.is_none() {
                    let requested_match = requested_language
                        .as_deref()
                        .and_then(|lang| engine.match_model_language(lang));
                    let language = if let Some(matched) = requested_match {
                        matched
                    } else if let Some((detected, _)) = engine.detect_language_scored(&pending_pcm)
                    {
                        engine.resolve_language(Some(&detected), &pending_pcm)
                    } else {
                        engine.resolve_language(requested_language.as_deref(), &pending_pcm)
                    };
                    match engine.stream_session(&language, &vocabulary) {
                        Ok(s) => session = Some(s),
                        Err(e) => {
                            reply(serde_json::json!({"ev":"error","id":id,"msg":e}));
                            return Ok(());
                        }
                    }
                }
                if let Some(s) = session.as_mut() {
                    if !pending_pcm.is_empty() {
                        let buffered = std::mem::take(&mut pending_pcm);
                        let _ = accumulator.apply(s.push(&buffered));
                    }
                    let events = s.finish();
                    let (committed, tentative) = accumulator.apply(events);
                    reply(serde_json::json!({
                        "ev":"stream",
                        "id":id,
                        "committed":committed,
                        "tentative":tentative,
                        "final":true
                    }));
                }
                return Ok(());
            }
            Some("stream_cancel") => {
                reply(serde_json::json!({"ev":"cancelled","id":id}));
                return Ok(());
            }
            _ => {
                let _ = discard_stream_pcm(reader, &v);
                reply(serde_json::json!({"ev":"error","id":id,"msg":"unknown stream command"}));
                return Ok(());
            }
        }
    }
}

pub fn run_worker() {
    use std::io::{BufRead, Read, Write};

    init_backends_safe();
    // Worker log:: output goes to stderr, which the GUI redirects into
    // engine-worker.log; without a logger it was silently discarded (L9).
    let logger = VoiceLogger {
        file: std::sync::Mutex::new(None),
        path: crate::paths::logs_dir().join("engine-worker.log"),
        bytes: std::sync::atomic::AtomicU64::new(0),
    };
    let _ = log::set_boxed_logger(Box::new(logger));
    log::set_max_level(log::LevelFilter::Info);
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    let mut session: Option<transcribe_cpp::Session> = None;
    let mut model: Option<transcribe_cpp::Model> = None;
    let mut tinyasr: Option<crate::tinyasr_engine::Engine> = None;
    let mut translator: Option<transcribe_cpp::Session> = None;
    let mut langid: Option<transcribe_cpp::LangIdSession> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let v: serde_json::Value = match serde_json::from_str(line.trim()) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
        let reply = |v: serde_json::Value| {
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            let _ = writeln!(out, "{v}");
            let _ = out.flush();
        };
        match v.get("cmd").and_then(|x| x.as_str()) {
            Some("load") => {
                let path = v.get("path").and_then(|x| x.as_str()).unwrap_or_default();
                if crate::tinyasr_engine::is_tinyasr_path(path) {
                    match crate::tinyasr_engine::Engine::load(std::path::Path::new(path)) {
                        Ok(engine) => {
                            // Replace the old model only after the new one has
                            // loaded; a broken TinyASR pack must not leave the
                            // worker without the previously working model.
                            session = None;
                            model = None;
                            tinyasr = Some(engine);
                            reply(serde_json::json!({
                                "ev":"ready","id":id,"backend":"cpu","device":"CPU","device_key":""
                            }));
                        }
                        Err(e) => reply(
                            serde_json::json!({"ev":"error","id":id,"msg":format!("load: {e}")}),
                        ),
                    }
                    continue;
                }
                match load_worker_model(&v, path) {
                    Ok(m) => {
                        let backend = m.backend();
                        let loaded_device = m.device();
                        let device = loaded_device
                            .as_ref()
                            .map(|d| format!("{} [{}]", d.name, d.kind))
                            .unwrap_or_default();
                        let device_key = loaded_device
                            .as_ref()
                            .map(crate::compute::device_key)
                            .unwrap_or_default();
                        match m.session() {
                            Ok(s) => {
                                session = Some(s);
                                model = Some(m);
                                tinyasr = None;
                                reply(
                                    serde_json::json!({"ev":"ready","id":id,"backend":backend,"device":device,"device_key":device_key}),
                                );
                            }
                            Err(e) => reply(
                                serde_json::json!({"ev":"error","id":id,"msg":format!("session: {e}")}),
                            ),
                        }
                    }
                    Err(e) => {
                        reply(serde_json::json!({"ev":"error","id":id,"msg":format!("load: {e}")}))
                    }
                }
            }
            Some("stream_begin") => {
                if let Some(engine) = tinyasr.as_mut() {
                    if let Err(e) = engine.set_para_enabled(false) {
                        reply(
                            serde_json::json!({"ev":"error","id":id,"msg":format!("stream: {e}")}),
                        );
                    } else if let Err(e) =
                        run_tinyasr_stream_worker(engine, &mut reader, &reply, &v)
                    {
                        reply(
                            serde_json::json!({"ev":"error","id":id,"msg":format!("stream: {e}")}),
                        );
                    }
                } else {
                    match model.as_ref() {
                        Some(m) => {
                            if let Err(e) = run_stream_worker(m, &mut reader, &reply, &v) {
                                reply(serde_json::json!({
                                    "ev":"error","id":id,"msg":format!("stream: {e}")
                                }));
                            }
                        }
                        None => {
                            reply(serde_json::json!({"ev":"error","id":id,"msg":"no model loaded"}))
                        }
                    }
                }
            }
            Some("model_features") => {
                if tinyasr.is_some() {
                    reply(serde_json::json!({
                        "ev":"result",
                        "id":id,
                        "text":"0|0"
                    }));
                } else {
                    match model.as_ref() {
                        Some(m) => {
                            let prompt = m.supports(transcribe_cpp::Feature::ContextPrompt);
                            let temperature =
                                m.supports(transcribe_cpp::Feature::TemperatureFallback);
                            reply(serde_json::json!({
                                "ev":"result",
                                "id":id,
                                "text":format!("{}|{}", prompt as u8, temperature as u8)
                            }));
                        }
                        None => reply(serde_json::json!({
                            "ev":"error","id":id,"msg":"no model loaded"
                        })),
                    }
                }
            }
            Some("transcribe") => {
                let translate = v
                    .get("translate")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false);
                let Some(len) = checked_pcm_len(&v) else {
                    reply(serde_json::json!({
                        "ev":"error","id":id,
                        "msg": format!("invalid pcm_len; limit is {MAX_PCM_SAMPLES} samples")
                    }));
                    break;
                };
                let mut bytes = vec![0u8; len.saturating_mul(4)];
                if reader.read_exact(&mut bytes).is_err() {
                    break;
                }
                let pcm: Vec<f32> = bytes
                    .chunks_exact(4)
                    .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect();
                let raw_vocabulary: Vec<String> = v
                    .get("vocabulary")
                    .and_then(|x| x.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(engine) = tinyasr.as_mut() {
                    let language = v
                        .get("language")
                        .and_then(|x| x.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let prompt = v
                        .get("prompt")
                        .and_then(|x| x.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let strict_prompt = v
                        .get("strict_prompt")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false);
                    if prompt.is_some() && strict_prompt {
                        reply(serde_json::json!({
                            "ev":"error","id":id,
                            "msg":"prompt is not supported by this model"
                        }));
                        continue;
                    }
                    if translate {
                        reply(serde_json::json!({
                            "ev":"error","id":id,
                            "msg":"translation is not supported by this model"
                        }));
                        continue;
                    }
                    if let Some(temp) = v.get("temperature").and_then(|x| x.as_f64()) {
                        if !temp.is_finite() || !(0.0..=1.0).contains(&temp) {
                            reply(serde_json::json!({
                                "ev":"error","id":id,
                                "msg":"temperature must be between 0 and 1"
                            }));
                            continue;
                        }
                        if temp > 0.0 {
                            reply(serde_json::json!({
                                "ev":"error","id":id,
                                "msg":"temperature is not supported by this model"
                            }));
                            continue;
                        }
                    }
                    let started = std::time::Instant::now();
                    match engine.transcribe(&pcm, language.as_deref(), &raw_vocabulary) {
                        Ok((text, words)) => reply(serde_json::json!({
                            "ev":"result",
                            "id":id,
                            "text":text,
                            "words":words,
                            "infer_ms": started.elapsed().as_millis() as u64,
                            "audio_ms": (pcm.len() as u64) * 1000 / 16000
                        })),
                        Err(e) => {
                            reply(serde_json::json!({"ev":"error","id":id,"msg":e.to_string()}))
                        }
                    }
                    continue;
                }
                let supports_vocabulary = model
                    .as_ref()
                    .map(|m| m.supports(transcribe_cpp::Feature::Vocabulary))
                    .unwrap_or(false);
                if !raw_vocabulary.is_empty() && !supports_vocabulary {
                    log::info!(
                        "worker: model has no vocabulary feature; ignoring {} term(s)",
                        raw_vocabulary.len()
                    );
                }
                let mut opts = transcribe_cpp::RunOptions::default();
                opts.vocabulary =
                    crate::dictionary::vocabulary_for_model(supports_vocabulary, raw_vocabulary);
                opts.language = v
                    .get("language")
                    .and_then(|x| x.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let prompt = v
                    .get("prompt")
                    .and_then(|x| x.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let strict_prompt = v
                    .get("strict_prompt")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false);
                let supports_prompt = model
                    .as_ref()
                    .map(|m| m.supports(transcribe_cpp::Feature::ContextPrompt))
                    .unwrap_or(false);
                if prompt.is_some() && strict_prompt && !supports_prompt {
                    reply(serde_json::json!({
                        "ev":"error","id":id,
                        "msg":"prompt is not supported by this model"
                    }));
                    continue;
                }
                opts.prompt = prompt;
                let temperature = v.get("temperature").and_then(|x| x.as_f64());
                if let Some(temp) = temperature {
                    if !temp.is_finite() || !(0.0..=1.0).contains(&temp) {
                        reply(serde_json::json!({
                            "ev":"error","id":id,
                            "msg":"temperature must be between 0 and 1"
                        }));
                        continue;
                    }
                    if temp > 0.0 {
                        let supports_temperature = model
                            .as_ref()
                            .map(|m| m.supports(transcribe_cpp::Feature::TemperatureFallback))
                            .unwrap_or(false);
                        if !supports_temperature {
                            reply(serde_json::json!({
                                "ev":"error","id":id,
                                "msg":"temperature is not supported by this model"
                            }));
                            continue;
                        }
                        opts.family = Some(transcribe_cpp::RunExtension::Whisper(
                            transcribe_cpp::WhisperRunOptions {
                                temperature: Some(temp as f32),
                                ..Default::default()
                            },
                        ));
                    }
                }
                if translate {
                    opts.task = transcribe_cpp::Task::Translate;
                    opts.target_language = Some("en".into());
                }
                match session.as_mut() {
                    Some(s) => {
                        let started = std::time::Instant::now();
                        let result = s.run(&pcm, &opts);
                        let infer_ms = started.elapsed().as_millis() as u64;
                        match result {
                            Ok(t) => {
                                let words = crate::timestamps::words_from_transcript(&t);
                                reply(serde_json::json!({
                                    "ev":"result",
                                    "id":id,
                                    "text":t.text,
                                    "words": words,
                                    "infer_ms":infer_ms,
                                    "audio_ms": (pcm.len() as u64) * 1000 / 16000
                                }))
                            }
                            Err(e) => reply(
                                serde_json::json!({"ev":"error","id":id,"msg":format!("{e}")}),
                            ),
                        }
                    }
                    None => {
                        reply(serde_json::json!({"ev":"error","id":id,"msg":"no model loaded"}))
                    }
                }
            }
            Some("load_translator") => {
                let path = v
                    .get("path")
                    .and_then(|x| x.as_str())
                    .unwrap_or_default()
                    .to_string();
                match transcribe_cpp::Model::load(&path) {
                    Ok(m) => match m.session() {
                        Ok(s) => {
                            translator = Some(s);
                            reply(serde_json::json!({"ev":"ready","id":id}));
                        }
                        Err(e) => reply(
                            serde_json::json!({"ev":"error","id":id,"msg":format!("translator session: {e}")}),
                        ),
                    },
                    Err(e) => reply(
                        serde_json::json!({"ev":"error","id":id,"msg":format!("translator load: {e}")}),
                    ),
                }
            }
            Some("load_langid") => {
                let path = v.get("path").and_then(|x| x.as_str()).unwrap_or_default();
                match load_worker_model(&v, path) {
                    Ok(m) => match m.langid_session() {
                        Ok(s) => {
                            langid = Some(s);
                            reply(serde_json::json!({"ev":"ready","id":id}));
                        }
                        Err(e) => reply(
                            serde_json::json!({"ev":"error","id":id,"msg":format!("langid session: {e}")}),
                        ),
                    },
                    Err(e) => reply(
                        serde_json::json!({"ev":"error","id":id,"msg":format!("langid load: {e}")}),
                    ),
                }
            }
            Some("detect_language") => {
                let Some(len) = checked_pcm_len(&v) else {
                    reply(serde_json::json!({
                        "ev":"error","id":id,
                        "msg": format!("invalid pcm_len; limit is {MAX_PCM_SAMPLES} samples")
                    }));
                    break;
                };
                let mut bytes = vec![0u8; len.saturating_mul(4)];
                if reader.read_exact(&mut bytes).is_err() {
                    break;
                }
                let pcm: Vec<f32> = bytes
                    .chunks_exact(4)
                    .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect();
                let allowed: Option<Vec<String>> = v
                    .get("allowed")
                    .and_then(|x| x.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .filter(|a: &Vec<String>| !a.is_empty());
                let opts = transcribe_cpp::LangIdOptions { allowed };
                match langid.as_mut() {
                    Some(s) => match s.run(&pcm, &opts) {
                        Ok(r) => {
                            let lang = r.code().unwrap_or("").to_string();
                            let p = r.candidates.first().map(|c| c.p).unwrap_or(0.0);
                            reply(serde_json::json!({
                                "ev":"result","id":id,
                                "text": format!("{lang}|{p}|{}", r.allowed_mass)
                            }))
                        }
                        Err(e) => {
                            reply(serde_json::json!({"ev":"error","id":id,"msg":e.to_string()}))
                        }
                    },
                    None => reply(
                        serde_json::json!({"ev":"error","id":id,"msg":"no langid model loaded"}),
                    ),
                }
            }
            Some("transcribe_audio") => {
                let Some(len) = checked_pcm_len(&v) else {
                    reply(serde_json::json!({
                        "ev":"error","id":id,
                        "msg": format!("invalid pcm_len; limit is {MAX_PCM_SAMPLES} samples")
                    }));
                    break;
                };
                let mut bytes = vec![0u8; len.saturating_mul(4)];
                if reader.read_exact(&mut bytes).is_err() {
                    break;
                }
                let pcm: Vec<f32> = bytes
                    .chunks_exact(4)
                    .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect();
                let mut opts = transcribe_cpp::RunOptions::default();
                opts.task = transcribe_cpp::Task::Transcribe;
                let started = std::time::Instant::now();
                match translator.as_mut() {
                    Some(s) => match s.run(&pcm, &opts) {
                        Ok(t) => reply(serde_json::json!({
                            "ev":"result",
                            "id":id,
                            "text":t.text,
                            "language":t.language,
                            "infer_ms": started.elapsed().as_millis() as u64,
                            "audio_ms": (pcm.len() as u64) * 1000 / 16000
                        })),
                        Err(e) => {
                            reply(serde_json::json!({"ev":"error","id":id,"msg":e.to_string()}))
                        }
                    },
                    None => reply(
                        serde_json::json!({"ev":"error","id":id,"msg":"no multilingual model loaded"}),
                    ),
                }
            }
            Some("translate_audio") => {
                let Some(len) = checked_pcm_len(&v) else {
                    reply(serde_json::json!({
                        "ev":"error","id":id,
                        "msg": format!("invalid pcm_len; limit is {MAX_PCM_SAMPLES} samples")
                    }));
                    break;
                };
                let mut bytes = vec![0u8; len.saturating_mul(4)];
                if reader.read_exact(&mut bytes).is_err() {
                    break;
                }
                let pcm: Vec<f32> = bytes
                    .chunks_exact(4)
                    .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect();
                let mut opts = transcribe_cpp::RunOptions::default();
                opts.task = transcribe_cpp::Task::Translate;
                opts.target_language = Some("en".into());
                if let Some(lang) = v
                    .get("language")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                {
                    opts.language = Some(lang.to_string());
                }
                match translator.as_mut() {
                    Some(s) => match s.run(&pcm, &opts) {
                        Ok(t) => reply(serde_json::json!({"ev":"result","id":id,"text":t.text})),
                        Err(e) => {
                            reply(serde_json::json!({"ev":"error","id":id,"msg":e.to_string()}))
                        }
                    },
                    None => reply(
                        serde_json::json!({"ev":"error","id":id,"msg":"no translator loaded"}),
                    ),
                }
            }
            Some("unload") => {
                // Drop the session before the model so the transcribe.cpp
                // model mapping is actually released on Windows.
                session = None;
                model = None;
                tinyasr = None;
                translator = None;
                langid = None;
                reply(serde_json::json!({"ev":"unloaded","id":id}));
            }
            Some("quit") => {
                reply(serde_json::json!({"ev":"bye","id":id}));
                break;
            }
            _ => {
                let _ = discard_stream_pcm(&mut reader, &v);
                reply(serde_json::json!({"ev":"error","id":id,"msg":"unknown command"}))
            }
        }
    }
}

/// Tiny logger: writes to stderr AND to voice.log in the app data dir,
/// so diagnostics never depend on how the exe was launched.
struct VoiceLogger {
    file: std::sync::Mutex<Option<std::fs::File>>,
    path: std::path::PathBuf,
    bytes: std::sync::atomic::AtomicU64,
}

const LOG_ROTATE_BYTES: u64 = 5 * 1024 * 1024;

/// Format one log record and scrub credentials before it reaches stderr or
/// the log file (#403).
fn format_log_line(ts: u128, record: &log::Record<'_>) -> String {
    let raw = format!(
        "[{ts} {} {}] {}",
        record.level(),
        record.target(),
        record.args()
    );
    crate::redact::redact_text(&raw)
}

/// Rotate an append-only log at open time so a long session cannot grow it
/// without bound (audit 0.1.112).
pub(crate) fn rotate_if_large(path: &std::path::Path) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    if meta.len() < LOG_ROTATE_BYTES {
        return;
    }
    let old = path.with_extension("log.1");
    let _ = std::fs::remove_file(&old);
    let _ = std::fs::rename(path, &old);
}

impl VoiceLogger {
    fn rotate(&self) {
        let Ok(mut guard) = self.file.lock() else {
            return;
        };
        *guard = None;
        let old = self.path.with_extension("log.1");
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(&self.path, &old);
        *guard = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok();
        crate::paths::restrict_file(&self.path);
        self.bytes.store(0, std::sync::atomic::Ordering::Relaxed);
    }
}

impl log::Log for VoiceLogger {
    fn enabled(&self, meta: &log::Metadata) -> bool {
        meta.level() <= log::Level::Info
    }
    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let line = format_log_line(ts, record);
        eprintln!("{line}");
        if let Ok(mut guard) = self.file.lock() {
            if let Some(f) = guard.as_mut() {
                use std::io::Write as _;
                let _ = writeln!(f, "{line}");
                let _ = f.flush();
            }
        }
        let total = self
            .bytes
            .fetch_add(line.len() as u64 + 1, std::sync::atomic::Ordering::Relaxed)
            + line.len() as u64
            + 1;
        if total >= LOG_ROTATE_BYTES {
            self.rotate();
        }
    }
    fn flush(&self) {}
}

#[cfg(windows)]
pub(crate) fn apply_titlebar_theme(app: &tauri::AppHandle, dark: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
    if let Some(win) = app.get_webview_window("studio") {
        if let Ok(hwnd) = win.hwnd() {
            let value: i32 = if dark { 1 } else { 0 };
            unsafe {
                let _ = DwmSetWindowAttribute(
                    HWND(hwnd.0),
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    &value as *const i32 as *const _,
                    std::mem::size_of::<i32>() as u32,
                );
            }
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn apply_titlebar_theme(_app: &tauri::AppHandle, _dark: bool) {}

pub(crate) fn logs_dir() -> std::path::PathBuf {
    crate::paths::logs_dir()
}

fn arg_value(argv: &[String], flag: &str) -> Option<String> {
    if let Some(pos) = argv.iter().position(|arg| arg == flag) {
        return argv
            .get(pos + 1)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
    }
    let prefix = format!("{flag}=");
    argv.iter()
        .find_map(|arg| arg.strip_prefix(&prefix))
        .map(str::trim)
        .map(str::to_string)
        .filter(|value| !value.is_empty())
}

/// Flags that consume the next argument, so file association arguments are
/// not confused with their values.
const VALUE_FLAGS: &[&str] = &["--set-language", "--add-word", "--set-model"];

fn push_supported_file(files: &mut Vec<String>, raw: &str) {
    let path = std::path::Path::new(raw.trim());
    let supported = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(crate::file_transcribe::is_supported_extension);
    if path.is_file() && supported {
        let value = path.to_string_lossy().to_string();
        if !files.contains(&value) {
            files.push(value);
        }
    }
}

fn resolve_cli_path(raw: &str, cwd: &std::path::Path) -> String {
    let value = raw.trim();
    if value.is_empty() || std::path::Path::new(value).is_absolute() {
        return raw.to_string();
    }
    cwd.join(value).to_string_lossy().into_owned()
}

/// Resolve file/model arguments from a secondary launch against the caller's
/// working directory (#586). Value flags such as `--add-word` are untouched;
/// positional entries are rewritten only when the relative path exists under
/// `cwd`, so commands like `doctor` keep their meaning.
fn resolve_cli_paths(argv: &[String], cwd: &std::path::Path) -> Vec<String> {
    let mut resolved = Vec::with_capacity(argv.len());
    let mut skip_next = false;
    for (index, raw) in argv.iter().enumerate() {
        if index == 0 {
            resolved.push(raw.clone());
            continue;
        }
        if skip_next {
            // The previous branch already pushed the (possibly rewritten)
            // value for this flag.
            skip_next = false;
            continue;
        }
        let arg = raw.trim();
        if let Some(value) = arg.strip_prefix("--set-model=") {
            resolved.push(format!("--set-model={}", resolve_cli_path(value, cwd)));
            continue;
        }
        if arg == "--set-model" {
            resolved.push(raw.clone());
            if let Some(value) = argv.get(index + 1) {
                resolved.push(resolve_cli_path(value, cwd));
                skip_next = true;
            }
            continue;
        }
        if let Some(value) = arg
            .strip_prefix("--open-file=")
            .or_else(|| arg.strip_prefix("--file-open="))
        {
            let flag = if arg.starts_with("--open-file=") {
                "--open-file"
            } else {
                "--file-open"
            };
            resolved.push(format!("{flag}={}", resolve_cli_path(value, cwd)));
            continue;
        }
        if arg == "--open-file" || arg == "--file-open" {
            resolved.push(raw.clone());
            if let Some(value) = argv.get(index + 1) {
                resolved.push(resolve_cli_path(value, cwd));
                skip_next = true;
            }
            continue;
        }
        if VALUE_FLAGS.contains(&arg) {
            resolved.push(raw.clone());
            if let Some(value) = argv.get(index + 1) {
                resolved.push(value.clone());
                skip_next = true;
            }
            continue;
        }
        if !arg.starts_with('-')
            && std::path::Path::new(arg).is_relative()
            && cwd.join(arg).is_file()
        {
            resolved.push(resolve_cli_path(arg, cwd));
        } else {
            resolved.push(raw.clone());
        }
    }
    resolved
}

/// Files passed on the command line (file association double-click, files
/// dropped onto the exe/shortcut). Order is preserved; unknown flags are
/// ignored (#400).
fn collect_open_files(argv: &[String]) -> Vec<String> {
    let mut files = Vec::new();
    let mut skip_next = false;
    for (index, raw) in argv.iter().enumerate() {
        if skip_next {
            skip_next = false;
            continue;
        }
        if index == 0 {
            continue;
        }
        let arg = raw.trim();
        if arg.is_empty() {
            continue;
        }
        if arg == "--open-file" || arg == "--file-open" {
            if let Some(value) = argv.get(index + 1) {
                push_supported_file(&mut files, value);
            }
            skip_next = true;
            continue;
        }
        if let Some(value) = arg
            .strip_prefix("--open-file=")
            .or_else(|| arg.strip_prefix("--file-open="))
        {
            push_supported_file(&mut files, value);
            continue;
        }
        if arg.starts_with('-') {
            if VALUE_FLAGS.contains(&arg) {
                skip_next = true;
            }
            continue;
        }
        push_supported_file(&mut files, arg);
    }
    files
}

/// Queue every supported file from `argv` in order and open Studio on the
/// Overview (file jobs live there). Returns true when at least one job was
/// queued.
fn open_files_from_argv(app: &tauri::AppHandle, argv: &[String]) -> bool {
    let files = collect_open_files(argv);
    if files.is_empty() {
        return false;
    }
    let mut queued = 0usize;
    for file in files {
        match crate::file_queue::enqueue(app, std::path::PathBuf::from(&file)) {
            Ok(_) => queued += 1,
            Err(error) => log::warn!("open-file: {file}: {error}"),
        }
    }
    if queued > 0 {
        crate::tray::show_studio(app, Some("overview".into()));
    }
    queued > 0
}

fn is_doctor_command(argv: &[String]) -> bool {
    argv.get(1).is_some_and(|arg| arg == "doctor")
        || argv.iter().skip(1).any(|arg| arg == "--doctor")
}

fn print_cli_help() {
    println!(
        "VoiceDeck {}\n\nUsage: voicedeck [OPTIONS]\n\nOptions:\n  --toggle, --toggle-transcription  Start or stop dictation\n  --doctor [--json]                 Print diagnostics (JSON with --json)\n  --record-start                    Start dictation (Wayland key press)\n  --record-stop                     Stop dictation and insert text (Wayland key release)\n  --cancel                          Cancel the active dictation\n  --toggle-post-process             Toggle LLM post-processing\n  --studio                          Open VoiceDeck Studio\n  --start-hidden                    Start with the flyout hidden\n  --no-tray                         Run without a tray icon\n  --debug                           Enable debug logging for this run\n  --set-language <code>             Set the dictation language\n  --add-word <word>                 Add a custom vocabulary word\n  --set-model <path>                Activate a local GGUF model\n  -h, --help                        Show this help\n  -V, --version                     Show the version",
        env!("CARGO_PKG_VERSION")
    );
}

/// Cancel an active session and release paused media before a process exit.
pub(crate) fn shutdown_cleanup(app: &tauri::AppHandle) {
    crate::live_captions::shutdown(app);
    if let Some(mgr) = app.try_state::<engine_manager::EngineManager>() {
        crate::engine_manager::expect_worker_exit(&mgr);
    }
    // Preserve an in-flight dictation spool for next-start recovery; an
    // explicit cancel path below still discards it.
    crate::recovery::seal_current();
    if !crate::hotkey_manager::abort_session(app) {
        let am = app.state::<audio_manager::AudioManager>();
        let _ = audio_manager::cancel_capture(app, &am);
    }
    // A transcription in flight is about to paste the dictation; give it a
    // bounded window so a quit does not silently discard the finished clip.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while crate::engine_manager::transcription_in_flight() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // A meeting still recording gets its WAV files finalized; the next start
    // recovers them into History instead of deleting them (#437).
    meeting::preserve_on_shutdown(app);
    app.state::<media_pause::MediaPause>().shutdown();
    crate::audio_mute::restore(app);
    crate::hooks::kill_all();
    crate::local_llm::stop_blocking(app);
    crate::translation_mt::shutdown();
    crate::loopback_api::stop();
}

#[cfg(target_os = "linux")]
fn filter_appimage_gtk_modules(value: &str) -> Option<String> {
    let original: Vec<&str> = value.split(':').filter(|part| !part.is_empty()).collect();
    let kept: Vec<&str> = original
        .iter()
        .copied()
        .filter(|module| *module != "xapp-gtk3-module")
        .collect();
    if kept == original {
        return Some(value.to_string());
    }
    if kept.is_empty() {
        None
    } else {
        Some(kept.join(":"))
    }
}

/// Linux Mint/Cinnamon exports `GTK_MODULES=xapp-gtk3-module` (and the same
/// list through `GTK3_MODULES`) for system GTK apps. The AppImage bundles its
/// own GTK and cannot load the host xapp module, which only produces harmless
/// but confusing startup warnings.
#[cfg(target_os = "linux")]
fn sanitize_appimage_gtk_environment() {
    if std::env::var_os("APPIMAGE").is_none() && std::env::var_os("APPDIR").is_none() {
        return;
    }
    // GTK 3 reads the module list from both `GTK_MODULES` and (since GTK
    // 3.16) `GTK3_MODULES`; Mint exports the xapp module through either of
    // them, so both variables need the same treatment.
    for variable in ["GTK_MODULES", "GTK3_MODULES"] {
        let Some(value) = std::env::var_os(variable) else {
            continue;
        };
        let value = value.to_string_lossy();
        match filter_appimage_gtk_modules(&value) {
            Some(filtered) => std::env::set_var(variable, filtered),
            None => std::env::remove_var(variable),
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn sanitize_appimage_gtk_environment() {}

pub fn run() {
    let argv: Vec<String> = std::env::args().collect();
    if argv.iter().any(|a| a == "--help" || a == "-h") {
        print_cli_help();
        return;
    }
    if argv.iter().any(|a| a == "--version" || a == "-V") {
        println!("VoiceDeck {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if argv.iter().any(|a| a == "--mcp-stdio") {
        if let Err(error) = mcp::run_stdio_bridge() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    if argv.iter().any(|a| a == "--reset-gpu-quarantine") {
        crate::gpu_quarantine::clear();
        println!("GPU backend quarantine cleared");
        return;
    }
    if is_doctor_command(&argv) {
        crate::doctor::run(argv.iter().skip(1).any(|a| a == "--json"));
        return;
    }
    let cli_debug = argv.iter().any(|a| a == "--debug");
    let cli_start_hidden = argv.iter().any(|a| a == "--start-hidden");
    let cli_no_tray = argv.iter().any(|a| a == "--no-tray");
    let cli_toggle_postprocess = argv.iter().any(|a| a == "--toggle-post-process");
    sanitize_appimage_gtk_environment();

    // Logs live under the platform data directory; the path resolves the same
    // way as runtime packages and downloaded models.
    let log_dir = crate::paths::logs_dir();
    let _ = crate::paths::ensure_private_dir(&log_dir);
    let _ = std::fs::write(log_dir.join("boot.marker"), "run reached");
    let log_path = log_dir.join("voice.log");
    let existing = std::fs::metadata(&log_path).map(|m| m.len()).unwrap_or(0);
    if existing >= LOG_ROTATE_BYTES {
        let old = log_path.with_extension("log.1");
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(&log_path, &old);
    }
    let bytes = std::fs::metadata(&log_path).map(|m| m.len()).unwrap_or(0);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok();
    crate::paths::restrict_file(&log_path);
    let _ = std::fs::write(
        log_dir.join("logger.marker"),
        format!("file_open={}", file.is_some()),
    );
    let logger = VoiceLogger {
        file: std::sync::Mutex::new(file),
        path: log_path,
        bytes: std::sync::atomic::AtomicU64::new(bytes),
    };
    let _ = log::set_boxed_logger(Box::new(logger));
    log::set_max_level(log::LevelFilter::Info);
    log::info!("logger initialized (temp dir)");
    #[cfg(target_os = "linux")]
    provision_linux_backend_modules_from_exe();
    init_backends_safe();
    use transcribe_cpp::Backend;
    let devices: Vec<String> = enumerate_devices()
        .into_iter()
        .map(|d| format!("{} [{:?}]", d.name, d.kind))
        .collect();
    log::info!(
        "compute backends: cpu={} vulkan={} cuda={} metal={}; devices={:?}",
        transcribe_cpp::backend_available(Backend::Cpu),
        transcribe_cpp::backend_available(Backend::Vulkan),
        transcribe_cpp::backend_available(Backend::Cuda),
        transcribe_cpp::backend_available(Backend::Metal),
        devices
    );

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            let argv = resolve_cli_paths(&argv, std::path::Path::new(&cwd));
            if argv
                .iter()
                .any(|arg| arg == "--toggle" || arg == "--toggle-transcription")
            {
                let app = app.clone();
                std::thread::spawn(move || hotkey_manager::toggle_from_cli(&app));
                return;
            }
            if argv.iter().any(|arg| arg == "--record-start") {
                let app = app.clone();
                std::thread::spawn(move || hotkey_manager::start_from_cli(&app));
                return;
            }
            if argv.iter().any(|arg| arg == "--record-stop") {
                let app = app.clone();
                std::thread::spawn(move || hotkey_manager::stop_from_cli(&app));
                return;
            }
            if argv.iter().any(|arg| arg == "--toggle-post-process") {
                let app = app.clone();
                std::thread::spawn(move || app_commands::toggle_postprocess_cli(&app));
                return;
            }
            if argv.iter().any(|arg| arg == "--debug") {
                app_commands::apply_log_level("debug");
                return;
            }
            if argv.iter().any(|arg| arg == "--cancel") {
                let app = app.clone();
                std::thread::spawn(move || hotkey_manager::cancel_from_cli(&app));
                return;
            }
            if argv.iter().any(|arg| arg == "--studio") {
                tray::show_studio(app, Some("system".into()));
                return;
            }
            if let Some(code) = arg_value(&argv, "--set-language") {
                let app = app.clone();
                std::thread::spawn(move || {
                    if let Err(e) = app_commands::set_dictation_language_cli(&app, &code) {
                        log::warn!("launcher: set language failed: {e}");
                    }
                });
                return;
            }
            if let Some(word) = arg_value(&argv, "--add-word") {
                let app = app.clone();
                std::thread::spawn(move || {
                    if let Err(e) = app_commands::add_custom_word_cli(&app, &word) {
                        log::warn!("launcher: add word failed: {e}");
                    }
                });
                return;
            }
            if let Some(path) = arg_value(&argv, "--set-model") {
                let app = app.clone();
                std::thread::spawn(move || {
                    let mgr = app.state::<models::ModelsManager>();
                    let em = app.state::<engine_manager::EngineManager>();
                    if let Err(e) =
                        models::activate_model_path(&app, &mgr, &em, std::path::Path::new(&path))
                    {
                        log::warn!("launcher: set model failed: {e}");
                    }
                });
                return;
            }
            // Second launch with files (association / drop on shortcut, #400).
            if open_files_from_argv(app, &argv) {
                return;
            }
            // Second launch: focus the running window instead of failing.
            tray::focus_main(app);
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(audio_manager::AudioManager::default())
        .manage(engine_manager::EngineManager::default())
        .manage(hotkey_manager::HotkeyManager::default())
        .manage(models::ModelsManager::default())
        .manage(runtime_packages::RuntimePackagesManager::default())
        .manage(translation::TranslationState::default())
        .manage(preview::PreviewState::default())
        .manage(live_editor::LiveEditorState::default())
        .manage(live_captions::LiveCaptionsManager::default())
        .manage(picker::PickerState::default())
        .manage(result_panel::AssistantResultState::default())
        .manage(delivery_queue::DeliveryQueueState::default())
        .manage(local_llm::LocalLlmManager::default())
        .manage(streaming::StreamingManager::default())
        .manage(media_pause::MediaPause::new())
        .manage(meeting::MeetingManager::default())
        .invoke_handler(tauri::generate_handler![
            app_info,
            platform_caps,
            app_commands::punto_switcher_detected,
            open_permission_settings,
            audio_manager::list_mics,
            audio_manager::list_output_devices,
            audio_manager::capture_start,
            audio_manager::capture_stop,
            audio_manager::capture_cancel,
            audio_manager::capture_state,
            audio_manager::toggle_capture_pause,
            engine_manager::set_model,
            engine_manager::transcribe_last,
            engine_manager::engine_state,
            hotkey_manager::get_hotkey_config,
            hotkey_manager::get_hotkey_status,
            hotkey_manager::set_hotkey_config,
            hotkey_manager::get_hotkey_defaults,
            hotkey_manager::set_hotkey_capture,
            models::list_models,
            models::recommend_models,
            models::download_model,
            models::cancel_download,
            models::delete_model,
            models::use_model,
            models::get_models_dir,
            models::set_models_dir,
            models::add_custom_model,
            models::remove_custom_model,
            runtime_packages::list_runtime_packages,
            runtime_packages::install_runtime_package,
            runtime_packages::cancel_runtime_package,
            runtime_packages::remove_runtime_package,
            preview::get_preview_display,
            preview::preview_choose,
            live_editor::live_editor_edit,
            live_editor::live_editor_finish,
            translation::translation_hide,
            translation::get_translation_display,
            live_captions::get_live_captions_prefs,
            live_captions::set_live_captions_prefs,
            live_captions::get_live_captions_state,
            live_captions::live_captions_set_height,
            live_captions::live_captions_start,
            live_captions::live_captions_stop,
            picker::picker_entries,
            picker::picker_choose,
            picker::picker_hide,
            result_panel::get_assistant_result,
            result_panel::result_panel_copy,
            result_panel::result_panel_hide,
            result_panel::get_assistant_delivery,
            result_panel::set_assistant_delivery,
            result_panel::result_panel_open,
            import_hub::import_hub_preview,
            import_hub::import_hub_apply,
            translation_mt::mt_translate,
            overlay::overlay_hide,
            app_commands::get_audio_prefs,
            app_commands::set_audio_prefs,
            app_commands::export_settings_bundle,
            app_commands::import_settings_bundle,
            app_commands::get_app_behavior,
            app_commands::set_app_behavior,
            app_commands::reveal_path,
            app_commands::reset_gpu_quarantine,
            app_commands::autostart_status,
            app_commands::autostart_set,
            app_commands::get_output_prefs,
            app_commands::set_output_prefs,
            app_commands::get_model_language,
            app_commands::set_model_language,
            history::list_history,
            history::list_meeting_history,
            history::delete_history,
            history::get_history_prefs,
            history::set_history_prefs,
            history::set_history_favorite,
            history::get_history_audio,
            history::get_history_audio_clip,
            history::open_history_audio,
            history::retranscribe_history,
            history::retranscribe_history_variant,
            history::set_history_variant,
            history::cancel_retranscribe,
            history::search_history,
            history::set_history_tags,
            history::update_history_text,
            history::export_history,
            history::get_history_stats,
            file_queue::enqueue_file_transcription,
            file_queue::get_file_jobs,
            file_queue::cancel_file_job,
            file_transcribe::transcribe_file,
            file_transcribe::transcribe_file_bytes,
            file_transcribe::wizard_transcribe_take,
            word_wizard::wizard_record_start,
            word_wizard::wizard_record_stop,
            word_wizard::wizard_record_cancel,
            word_wizard::wizard_suggest_rules,
            word_wizard::wizard_apply_rules,
            word_wizard::get_word_meta,
            word_learning::get_learning_status,
            word_learning::set_learning_consent,
            word_learning::clear_learned_fixes,
            cleanup_engine::cleanup_model_status,
            cleanup_engine::check_cleanup_update,
            tray::open_studio,
            app_commands::get_theme,
            app_commands::set_theme,
            app_commands::get_ui_mode,
            app_commands::set_ui_mode,
            app_commands::get_ui_language,
            app_commands::set_ui_language,
            app_commands::get_app_modes,
            app_commands::set_app_modes,
            app_commands::get_update_silent,
            app_commands::set_update_silent,
            update_worker::get_pending_update,
            update_worker::get_available_update,
            update_worker::install_available_update,
            update_worker::check_updates_now,
            update_worker::get_update_channel,
            update_worker::set_update_channel,
            update_worker::list_update_releases,
            update_worker::install_release_version,
            vocab::suggest_vocabulary,
            vocab::ignore_vocabulary_word,
            punct_rules::get_punctuation_rules,
            punct_rules::open_punctuation_folder,
            loopback_api::get_loopback_api_state,
            loopback_api::set_loopback_api,
            loopback_api::set_loopback_api_history,
            meeting::meeting_status,
            meeting::meeting_start,
            meeting::meeting_stop,
            meeting::meeting_cancel,
            meeting::meeting_confirm_cancel,
            mcp::mcp_approval_decision,
            meeting::export_meeting,
            meeting::summarize_meeting,
            loopback_api::rotate_loopback_token,
            loopback_api::set_mcp,
            history_chat::history_chat_ask,
            ai_intent::get_ai_status,
            app_commands::set_ai_prefs,
            history::get_recovery_buffer,
            app_commands::set_cloud_consent,
            app_commands::set_cleanup_skip,
            app_commands::get_end_words,
            app_commands::set_end_words,
            notices::get_notices,
            notices::dismiss_notice,
            notices::clear_notices,
            setup::get_setup_status,
            setup::dismiss_setup,
            app_commands::get_hf_endpoint,
            app_commands::set_hf_endpoint,
            app_commands::undo_last_dictation,
            app_commands::restore_raw_transcript,
            crash::list_crash_reports,
            crash::read_crash_report,
            crash::delete_crash_report,
            crash::open_crash_report_issue,
            app_commands::get_snippets,
            app_commands::set_snippets,
            app_commands::get_diagnostics,
            app_commands::machine_info,
            app_commands::open_logs,
            app_commands::restart_engine,
            app_commands::get_onboarding_state,
            app_commands::set_onboarding_done,
            app_commands::get_vocabulary_suggestions,
            app_commands::dismiss_vocabulary_suggestion,
            app_commands::assistant_transform,
            app_commands::assistant_insert,
            app_commands::get_compute_info,
            app_commands::set_compute_backend,
            app_commands::set_compute_device,
            sync::get_sync_state,
            sync::set_sync_relay,
            sync::sync_generate,
            sync::sync_push,
            sync::sync_pull,
            history::apply_assistant_result,
            history::restore_history_text,
            app_commands::get_postprocess_prefs,
            app_commands::set_polish_mode,
            app_commands::set_postprocess_prefs,
            app_commands::postprocess_providers,
            app_commands::compose_prompt,
            app_commands::clear_llm_key,
            app_commands::get_writing_prefs,
            app_commands::set_writing_prefs,
            app_commands::get_output_pipeline,
            app_commands::set_output_pipeline,
            app_commands::preview_output_pipeline,
            project_context::get_context_status,
            term_sets::get_term_sets,
            app_commands::export_dict_bundle,
            app_commands::import_dict_bundle,
            app_commands::preview_dict_import,
            app_commands::undo_dict_import,
            app_commands::get_language_prefs,
            app_commands::set_language_prefs,
            local_llm::list_local_llm,
            local_llm::install_local_llm_runtime,
            local_llm::install_local_llm_model,
            local_llm::cancel_local_llm_download,
            local_llm::remove_local_llm_model,
            local_llm::start_local_llm,
            local_llm::stop_local_llm,
        ])
        .setup(move |app| {
            // Taken before any hotkey, hook or launcher flag can start a
            // dictation: a spool created at or after this instant belongs to
            // a live session, not to the crashed previous run (#731).
            let recovery_scan_started_ms = crate::recovery::now_ms();
            if let Ok(dir) = app.path().resource_dir() {
                cleanup_engine::set_resource_dir(dir);
            }
            secrets::migrate_legacy_key(app.handle());
            #[cfg(target_os = "linux")]
            {
                linux_audio::silence_errors();
                provision_linux_backend_modules(app.handle());
            }
            audio_manager::init_silero_vad(app.handle());
            // Meeting recovery moves audio and writes History: keep it off
            // the startup path (#437).
            let recovery_app = app.handle().clone();
            std::thread::spawn(move || meeting::recover_abandoned_meetings(&recovery_app));
            file_transcribe::cleanup_stale_stream_files(app.handle());
            mic_take::cleanup_stale_takes(app.handle());
            // One cleanup-model update check per session, well after the
            // window is up, only when a model is already installed and only
            // while the user keeps automatic update checks on (#699).
            let cleanup_app = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(25));
                cleanup_engine::background_update_check(&cleanup_app);
            });
            local_llm::autostart(app.handle().clone());
            #[cfg(target_os = "linux")]
            {
                let signal_app = app.handle().clone();
                std::thread::spawn(move || {
                    use signal_hook::consts::{SIGUSR1, SIGUSR2};
                    let mut signals = match signal_hook::iterator::Signals::new([SIGUSR1, SIGUSR2])
                    {
                        Ok(signals) => signals,
                        Err(e) => {
                            log::warn!("signals: cannot register SIGUSR1/SIGUSR2: {e}");
                            return;
                        }
                    };
                    for signal in signals.forever() {
                        match signal {
                            SIGUSR1 => crate::hotkey_manager::toggle_from_cli(&signal_app),
                            SIGUSR2 => crate::app_commands::toggle_postprocess_cli(&signal_app),
                            _ => {}
                        }
                    }
                });
            }
            status::spawn_heartbeat(app.handle().clone());
            crate::doctor::spawn_startup_check(app.handle());
            // Enforce the tray-panel window contract at runtime: the panel
            // must never appear at startup, must be frameless, 420x600,
            // out of the taskbar and always on top (independent of how the
            // embedded config was produced).
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.hide();
                let _ = w.set_decorations(false);
                let _ = w.set_size(tauri::LogicalSize::new(360.0, 480.0));
                let _ = w.set_always_on_top(true);
                let _ = w.set_skip_taskbar(true);
                let _ = w.set_resizable(false);
            }
            if let Some(w) = app.get_webview_window("studio") {
                let _ = w.hide();
                let _ = w.set_resizable(true);
                let _ = w.set_skip_taskbar(false);
            }
            let mut startup = crate::settings::load(app.handle());
            if startup.cloud_consent.as_deref() == Some("session") {
                // "This session" never survives a restart; ask again next launch.
                startup.cloud_consent = Some("never".into());
                if let Err(error) = crate::settings::update(app.handle(), |settings| {
                    settings.cloud_consent = Some("never".into());
                }) {
                    log::warn!("cloud consent reset failed: {error}");
                }
            }
            crate::autostart::repair(app.handle());
            // A package downloaded by the background worker is applied before
            // any window is shown. On Windows the updater exits and the
            // installer relaunches the new build.
            crate::update_worker::install_pending(app.handle());
            let dark = startup.theme.as_deref() != Some("light");
            apply_titlebar_theme(app.handle(), dark);
            let log_level = if cli_debug {
                "debug".to_string()
            } else {
                crate::app_commands::startup_log_level(app.handle())
            };
            crate::app_commands::apply_log_level(&log_level);
            crate::status_file::refresh(app.handle());
            let show_tray = !cli_no_tray && startup.show_tray_icon.unwrap_or(true);
            let start_hidden = cli_start_hidden || startup.start_hidden.unwrap_or(true);
            if cli_toggle_postprocess {
                crate::app_commands::toggle_postprocess_cli(app.handle());
            }
            if show_tray {
                if let Err(e) = tray::setup(app.handle()) {
                    log::error!("tray setup failed: {e}");
                    #[cfg(windows)]
                    return Err(e.into());
                    // Linux desktops may have no StatusNotifier host; keep
                    // the app usable by opening Studio instead of exiting.
                    #[cfg(not(windows))]
                    tray::show_studio(app.handle(), Some("system".into()));
                } else if !start_hidden {
                    tray::show_main(app.handle());
                }
            } else {
                // Window-only mode: the tray cannot be the entry point.
                tray::show_studio(app.handle(), Some("system".into()));
            }
            #[cfg(windows)]
            mouse_hook::install(app.handle().clone());
            #[cfg(windows)]
            keyboard_hook::install(app.handle().clone());
            // Background checks run every three hours; automatic updates are
            // downloaded and verified now, then installed on the next launch.
            crate::crash::install(app.handle());
            crate::update_worker::register_notifications(app.handle());
            crate::update_worker::spawn(app.handle().clone());
            crate::loopback_api::autostart(app.handle());
            // Recover pending FIFO delivery items left by a crash (#499).
            let delivery_handle = app.handle().clone();
            std::thread::spawn(move || crate::delivery_queue::recover(&delivery_handle));
            // A long spool is decoded in blocks but can still take time:
            // restore it off the setup thread so the UI appears at once.
            let recovery_handle = app.handle().clone();
            std::thread::spawn(move || {
                crate::recovery::recover_on_startup(&recovery_handle, recovery_scan_started_ms);
            });
            let history_handle = app.handle().clone();
            std::thread::spawn(move || {
                let settings = crate::settings::load(&history_handle);
                crate::history::prune(
                    &history_handle,
                    settings
                        .history_limit
                        .or(Some(crate::history::DEFAULT_HISTORY_LIMIT)),
                    settings.retention_days,
                );
            });
            // A previous run killed mid-recording may have left the sink
            // muted; restore it before anything else (audit 0.1.112).
            crate::audio_mute::reconcile_on_startup();
            crate::audio_mute::reconcile_volume_on_startup();
            if let Err(e) = hotkey_manager::init(app.handle()) {
                // Hotkey conflicts must not take the app down.
                log::error!("hotkey registration failed: {e}");
                let _ = app
                    .handle()
                    .emit("capture-error", format!("Hotkey unavailable: {e}"));
            }
            if std::env::args().any(|arg| arg == "--toggle" || arg == "--toggle-transcription") {
                let app = app.handle().clone();
                std::thread::spawn(move || hotkey_manager::toggle_from_cli(&app));
            }
            if std::env::args().any(|arg| arg == "--record-start") {
                let app = app.handle().clone();
                std::thread::spawn(move || hotkey_manager::start_from_cli(&app));
            }
            if std::env::args().any(|arg| arg == "--record-stop") {
                let app = app.handle().clone();
                std::thread::spawn(move || hotkey_manager::stop_from_cli(&app));
            }
            let raw_startup_args: Vec<String> = std::env::args().collect();
            let startup_args = match std::env::current_dir() {
                Ok(cwd) => resolve_cli_paths(&raw_startup_args, &cwd),
                Err(_) => raw_startup_args,
            };
            if startup_args.iter().any(|arg| arg == "--studio") {
                tray::show_studio(app.handle(), Some("system".into()));
            }
            if let Some(code) = arg_value(&startup_args, "--set-language") {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    if let Err(e) = app_commands::set_dictation_language_cli(&handle, &code) {
                        log::warn!("launcher: set language failed: {e}");
                    }
                });
            }
            if let Some(word) = arg_value(&startup_args, "--add-word") {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    if let Err(e) = app_commands::add_custom_word_cli(&handle, &word) {
                        log::warn!("launcher: add word failed: {e}");
                    }
                });
            }
            if let Some(path) = arg_value(&startup_args, "--set-model") {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    let mgr = handle.state::<models::ModelsManager>();
                    let em = handle.state::<engine_manager::EngineManager>();
                    if let Err(e) =
                        models::activate_model_path(&handle, &mgr, &em, std::path::Path::new(&path))
                    {
                        log::warn!("launcher: set model failed: {e}");
                    }
                });
            }
            // Files passed to the first launch (file association or a drop on
            // the exe/shortcut, #400): queue them in order and show Studio.
            if !collect_open_files(&startup_args).is_empty() {
                let handle = app.handle().clone();
                let args = startup_args.clone();
                std::thread::spawn(move || {
                    open_files_from_argv(&handle, &args);
                });
            }
            // Preload the persisted model in the background so the app is
            // dictation-ready without clicks (#482). Users can turn this off
            // to keep RAM/VRAM free until their first dictation.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let settings = settings::load(&handle);
                if !settings.preload_model_enabled() {
                    log::info!("model preload disabled; waiting for the first dictation");
                    return;
                }
                if let Some(path) = settings.active_model {
                    if std::path::Path::new(&path).exists() {
                        let started = std::time::Instant::now();
                        let em = handle.state::<engine_manager::EngineManager>();
                        let mgr = handle.state::<models::ModelsManager>();
                        let result = models::activate_model_path(
                            &handle,
                            &mgr,
                            &em,
                            std::path::Path::new(&path),
                        );
                        let elapsed_ms = started.elapsed().as_millis() as u64;
                        let ok = result.is_ok();
                        match result {
                            Ok(()) => log::info!("active model preloaded in {elapsed_ms} ms"),
                            Err(e) => log::warn!("model preload failed after {elapsed_ms} ms: {e}"),
                        }
                        let _ = tauri::Emitter::emit(
                            &handle,
                            "model-preload",
                            serde_json::json!({
                                "ok": ok,
                                "elapsed_ms": elapsed_ms
                            }),
                        );
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            let label = window.label();
            match event {
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    // Without a tray icon hiding the window would make the app
                    // unreachable, so closing exits (#141).
                    if !tray::enabled(window.app_handle()) {
                        shutdown_cleanup(window.app_handle());
                        window.app_handle().exit(0);
                        return;
                    }
                    api.prevent_close();
                    if label == "main" {
                        tray::hide_if_idle(window.app_handle());
                    } else {
                        let _ = window.hide();
                    }
                }
                tauri::WindowEvent::Focused(false) if label == "main" => {
                    tray::hide_if_idle(window.app_handle());
                }
                tauri::WindowEvent::Focused(false) if label == "picker" => {
                    picker::hide(window.app_handle());
                }
                _ => {}
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            // Every exit path (tray quit, close without tray, restart) must
            // stop child processes and restore audio state, not only the two
            // call sites that remember to do it.
            if matches!(event, tauri::RunEvent::Exit) {
                shutdown_cleanup(app_handle);
            }
        });
}

#[cfg(test)]
mod cli_tests {
    use super::{collect_open_files, is_doctor_command, resolve_cli_paths};

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn doctor_is_only_leading_positional_or_an_option() {
        assert!(is_doctor_command(&args(&["voicedeck", "doctor"])));
        assert!(is_doctor_command(&args(&[
            "voicedeck",
            "--doctor",
            "--json"
        ])));
        assert!(!is_doctor_command(&args(&[
            "voicedeck",
            "--add-word",
            "doctor"
        ])));
        assert!(!is_doctor_command(&args(&[
            "voicedeck",
            "--set-language",
            "doctor"
        ])));
        assert!(!is_doctor_command(&args(&[
            "voicedeck",
            "--set-model",
            "doctor"
        ])));
    }

    #[test]
    fn secondary_cli_paths_resolve_against_callers_cwd() {
        let root = std::env::temp_dir().join(format!(
            "vd-cli-cwd-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        let sender = root.join("sender");
        let receiver = root.join("receiver");
        std::fs::create_dir_all(&sender).unwrap();
        std::fs::create_dir_all(&receiver).unwrap();
        let wav = sender.join("sample space.wav");
        let model = sender.join("model.gguf");
        let receiver_wav = receiver.join("sample space.wav");
        for path in [&wav, &model, &receiver_wav] {
            std::fs::write(path, b"test").unwrap();
        }
        let argv = vec![
            "voicedeck".to_string(),
            "--start-hidden".to_string(),
            "sample space.wav".to_string(),
            "--set-model".to_string(),
            "model.gguf".to_string(),
            "--open-file".to_string(),
            "sample space.wav".to_string(),
            "--add-word".to_string(),
            "sample space.wav".to_string(),
        ];
        let resolved = resolve_cli_paths(&argv, &sender);
        assert_eq!(resolved[2], wav.to_string_lossy());
        assert_eq!(resolved[4], model.to_string_lossy());
        assert_eq!(resolved[6], wav.to_string_lossy());
        assert_eq!(resolved[8], "sample space.wav");
        let files = collect_open_files(&resolved);
        assert_eq!(files, vec![wav.to_string_lossy().to_string()]);

        let receiver_resolved = resolve_cli_paths(&argv, &receiver);
        assert_eq!(receiver_resolved[2], receiver_wav.to_string_lossy());
        let equals = resolve_cli_paths(&args(&["voicedeck", "--set-model=model.gguf"]), &sender);
        assert_eq!(
            super::arg_value(&equals, "--set-model"),
            Some(model.to_string_lossy().to_string())
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod rotate_tests {
    use super::{rotate_if_large, LOG_ROTATE_BYTES};

    #[test]
    fn rotate_if_large_rotates_only_above_threshold() {
        let dir = std::env::temp_dir().join(format!("vd-rotate-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("x.log");
        std::fs::write(&path, b"small").unwrap();
        rotate_if_large(&path);
        assert!(path.exists());
        let big = vec![b'a'; (LOG_ROTATE_BYTES + 1) as usize];
        std::fs::write(&path, &big).unwrap();
        rotate_if_large(&path);
        assert!(!path.exists());
        assert!(path.with_extension("log.1").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod worker_protocol_tests {
    use super::discard_stream_pcm;
    use std::io::BufRead;

    #[test]
    fn unknown_pcm_command_discards_the_binary_payload() {
        let mut bytes = b"{\"pcm_len\":2}\n".to_vec();
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&2.0f32.to_le_bytes());
        bytes.extend_from_slice(b"{\"id\":7}\n");
        let mut reader = std::io::BufReader::new(bytes.as_slice());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let value: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert!(discard_stream_pcm(&mut reader, &value));
        let mut next = String::new();
        reader.read_line(&mut next).unwrap();
        assert_eq!(next, "{\"id\":7}\n");
    }
}

#[cfg(test)]
mod platform_caps_tests {
    use super::{macos_media_remote_available, macos_system_audio_available, platform_caps};

    #[test]
    fn platform_caps_report_the_compiled_platform() {
        let caps = platform_caps();
        let expected = if cfg!(windows) {
            "windows"
        } else if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else {
            "unknown"
        };
        assert_eq!(caps["platform"], expected);
        assert_eq!(caps["mouse_button"], cfg!(windows));
        assert_eq!(caps["hold_space_mute"], cfg!(windows));
        assert_eq!(caps["side_modifiers"], cfg!(windows));
        let desktop_audio = cfg!(any(windows, target_os = "linux"))
            || (cfg!(target_os = "macos") && macos_system_audio_available());
        assert_eq!(caps["meetings"], desktop_audio);
        assert_eq!(caps["system_audio"], desktop_audio);
        let desktop_media = cfg!(any(windows, target_os = "linux"))
            || (cfg!(target_os = "macos") && macos_media_remote_available());
        assert_eq!(caps["media_pause"], desktop_media);
        let arm_mac = cfg!(all(target_os = "macos", target_arch = "aarch64"));
        let cleanup_family = cfg!(any(windows, target_os = "linux")) || arm_mac;
        assert_eq!(caps["local_cleanup"], cleanup_family);
        assert_eq!(caps["local_translation"], cleanup_family);
        assert_eq!(caps["local_assistant"], cleanup_family);
    }
}

#[cfg(test)]
mod path_tests {
    use super::rebuild_path;
    use std::path::PathBuf;

    #[test]
    fn refresh_removes_stale_managed_dir_and_keeps_user_entries() {
        let managed = PathBuf::from("/managed/cuda");
        let desired = PathBuf::from("/managed/vulkan");
        let user = PathBuf::from("/usr/bin");
        let merged = rebuild_path(
            vec![managed.clone(), user.clone(), desired.clone()],
            &[managed],
            std::slice::from_ref(&desired),
        );
        assert_eq!(merged, vec![desired, user]);
    }

    #[test]
    fn refresh_with_no_verified_dirs_drops_previous_managed_dirs() {
        let managed = PathBuf::from("/managed/cuda");
        let user = PathBuf::from("/usr/bin");
        let merged = rebuild_path(vec![managed.clone(), user.clone()], &[managed], &[]);
        assert_eq!(merged, vec![user]);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod gtk_env_tests {
    use super::filter_appimage_gtk_modules;

    #[test]
    fn removes_host_xapp_module_only() {
        assert_eq!(filter_appimage_gtk_modules("xapp-gtk3-module"), None);
        assert_eq!(
            filter_appimage_gtk_modules("xapp-gtk3-module:other-module"),
            Some("other-module".to_string())
        );
        assert_eq!(
            filter_appimage_gtk_modules("other-module"),
            Some("other-module".to_string())
        );
    }

    #[test]
    fn sanitizes_both_gtk_module_variables() {
        // GTK reads the module list from GTK_MODULES and GTK3_MODULES, and
        // Mint fills either of them with the xapp module.
        let saved: Vec<(&str, Option<std::ffi::OsString>)> =
            ["APPDIR", "GTK_MODULES", "GTK3_MODULES"]
                .into_iter()
                .map(|name| (name, std::env::var_os(name)))
                .collect();
        std::env::set_var("APPDIR", "/tmp/appdir");
        std::env::set_var("GTK_MODULES", "xapp-gtk3-module");
        std::env::set_var("GTK3_MODULES", "xapp-gtk3-module:mesh-module");
        super::sanitize_appimage_gtk_environment();
        let gtk_modules = std::env::var_os("GTK_MODULES");
        let gtk3_modules = std::env::var_os("GTK3_MODULES");
        for (name, value) in saved {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
        assert_eq!(gtk_modules, None);
        assert_eq!(
            gtk3_modules.as_deref(),
            Some(std::ffi::OsStr::new("mesh-module"))
        );
    }
}

#[cfg(test)]
mod backend_sanitize_tests {
    use super::sanitize_backend_modules;

    #[test]
    fn quarantines_unknown_loader_modules_without_touching_core_files() {
        let dir =
            std::env::temp_dir().join(format!("voicedeck-backend-sanitize-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test dir");

        #[cfg(windows)]
        let (allowed, untrusted, benign) =
            ("ggml-cpu-x64.dll", "ggml-vulkan-evil.dll", "ggml-base.dll");
        #[cfg(not(windows))]
        let (allowed, untrusted, benign) = (
            "libggml-cpu-sanitize-test.so",
            "libggml-vulkan-evil.so",
            "libggml.so",
        );
        #[cfg(target_os = "linux")]
        {
            if let Ok(mut names) = super::bundled_cpu_module_names().lock() {
                names.insert(allowed.to_string());
            }
        }
        for name in [allowed, untrusted, benign] {
            std::fs::write(dir.join(name), b"fixture").expect("write fixture");
        }

        sanitize_backend_modules(&dir).expect("sanitize");
        assert!(!dir.join(untrusted).exists(), "untrusted module survived");
        assert!(
            dir.join(".quarantined-backends").is_dir(),
            "quarantine directory missing"
        );
        // macOS has no bundled dynamic CPU module list (Metal is built in),
        // so only Windows/Linux expect the allowed CPU module to survive.
        #[cfg(not(target_os = "macos"))]
        assert!(dir.join(allowed).exists(), "allowed CPU module removed");
        assert!(dir.join(benign).exists(), "unrelated core library removed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_file_arguments_are_collected_in_order() {
        let dir = std::env::temp_dir().join(format!(
            "vd-open-files-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let first = dir.join("first.mp3");
        let second = dir.join("second.wav");
        let third = dir.join("third.m4a");
        let notes = dir.join("notes.txt");
        for path in [&first, &second, &third] {
            std::fs::write(path, b"abc").expect("audio stub");
        }
        std::fs::write(&notes, b"text").expect("text stub");
        let argv = vec![
            "voicedeck.exe".to_string(),
            "--start-hidden".to_string(),
            first.to_string_lossy().to_string(),
            "--set-model".to_string(),
            r"C:\models\model.gguf".to_string(),
            "--open-file".to_string(),
            second.to_string_lossy().to_string(),
            format!("--open-file={}", third.to_string_lossy()),
            notes.to_string_lossy().to_string(),
        ];
        let files = super::collect_open_files(&argv);
        assert_eq!(
            files,
            vec![
                first.to_string_lossy().to_string(),
                second.to_string_lossy().to_string(),
                third.to_string_lossy().to_string(),
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn generic_cpu_module_is_treated_as_bundled() {
        // GGML_CPU_ALL_VARIANTS=OFF produces ggml-cpu.dll instead of the
        // per-architecture variants; missing it here quarantines the CPU
        // backend of every clean dynamic install (found on 0.2.8 r6).
        assert!(
            super::BUNDLED_CPU_MODULES.contains(&"ggml-cpu.dll"),
            "the generic CPU module must never be quarantined"
        );
        for name in super::BUNDLED_CPU_MODULES {
            assert!(
                super::backend_loader_candidate(name),
                "{name} is not a module the ggml loader would pick up"
            );
        }
    }
}

#[cfg(test)]
mod logger_redaction_tests {
    use super::{format_log_line, VoiceLogger};

    #[test]
    fn logger_redacts_secrets_in_line_and_file() {
        let secret = "sk-logger-secret-403-test-value";
        let dir = std::env::temp_dir().join(format!(
            "vd-logger-redact-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("voice.log");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .expect("log file");
        let message = format!(
            "POST /v1/audio/transcriptions?token={secret}&limit=5 Authorization: Bearer {secret}"
        );
        let arguments = format_args!("{message}");
        let record = log::Record::builder()
            .args(arguments)
            .level(log::Level::Info)
            .target("logger_test")
            .build();
        let line = format_log_line(0, &record);
        assert!(!line.contains(secret), "{line}");
        assert!(line.contains("token=***"), "{line}");
        assert!(line.contains("Authorization: ***"), "{line}");
        assert!(line.contains("limit=5"), "{line}");

        let logger = VoiceLogger {
            file: std::sync::Mutex::new(Some(file)),
            path: path.clone(),
            bytes: std::sync::atomic::AtomicU64::new(0),
        };
        log::Log::log(&logger, &record);
        let written = std::fs::read_to_string(&path).expect("log content");
        assert!(!written.contains(secret), "{written}");
        assert!(written.contains("***"), "{written}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
