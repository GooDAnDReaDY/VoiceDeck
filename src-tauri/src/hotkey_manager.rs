//! Global hotkeys: push-to-talk / toggle / hold-or-toggle state machine
//! over tauri-plugin-global-shortcut. The cancel key is registered only
//! while a recording session is active (Handy pattern). Config persists
//! to a JSON file in the app data dir; the capture UI builds on these
//! commands in milestone #12.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::Emitter;
use tauri::Manager;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};
use tauri_plugin_notification::NotificationExt;
use vd_core::audio::CaptureConfig;

use crate::audio_manager::{cancel_capture, start_capture, stop_capture, AudioManager};

/// Side-specific shortcuts collected while `register_main` walks the config
/// (#476); published to the Windows keyboard hook when registration ends.
static PENDING_SIDE: Mutex<Vec<(String, crate::side_hotkey::SideCombo)>> = Mutex::new(Vec::new());

/// Post-capture transcription runs after CAPTURE_ACTIVE is cleared (#575).
/// The updater checks this so an install cannot restart mid-recognition.
static PROCESSING_DICTATIONS: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct DictationProcessingGuard;

impl Drop for DictationProcessingGuard {
    fn drop(&mut self) {
        PROCESSING_DICTATIONS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Mark a post-capture dictation as busy until the guard is dropped, even when
/// the transcription thread panics.
pub(crate) fn begin_dictation_processing() -> DictationProcessingGuard {
    PROCESSING_DICTATIONS.fetch_add(1, Ordering::AcqRel);
    DictationProcessingGuard
}

/// True while recording, streaming or recognizing a dictation: the updater
/// must postpone install/restart until it finishes (#575).
pub(crate) fn dictation_busy(app: &tauri::AppHandle) -> bool {
    if crate::audio_manager::capture_active()
        || PROCESSING_DICTATIONS.load(Ordering::Acquire) > 0
        || crate::streaming::has_active_thread()
        || crate::live_editor::is_active(app)
    {
        return true;
    }
    let hm = app.state::<HotkeyManager>();
    hm.inner
        .lock()
        .map(|inner| inner.recording || inner.streaming)
        .unwrap_or(false)
}

/// App handle used by the macOS Fn event tap callback (#574).
#[cfg(target_os = "macos")]
static FN_APP: OnceLock<tauri::AppHandle> = OnceLock::new();

#[cfg(target_os = "macos")]
extern "C" fn macos_fn_event(event: std::ffi::c_int) {
    let Some(app) = FN_APP.get() else {
        return;
    };
    match event {
        1 => dispatch_side_hotkey(app, "transcribe", true),
        0 => dispatch_side_hotkey(app, "transcribe", false),
        2 => dispatch_side_hotkey(app, "cancel", true),
        _ => {}
    }
}

/// Capture mode: while Studio waits for a new combination every global
/// shortcut and hook is suspended, so pressing the current dictation, picker
/// or other combination reaches the capture handler instead of starting a
/// recording, opening a window or triggering an action.
static CAPTURE_SUSPENDED: AtomicBool = AtomicBool::new(false);
static CAPTURE_GENERATION: AtomicU64 = AtomicU64::new(0);
/// If the capture UI disappears without resuming (the window closes mid
/// capture), the shortcuts come back on their own after this delay.
const CAPTURE_RESUME_TIMEOUT: Duration = Duration::from_secs(60);

/// Optional shortcuts that the last `register_main` call could not register:
/// invalid, or occupied by another program. Reported once at startup.
static OPTIONAL_UNAVAILABLE: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// The configuration registered before a hotkey capture opened. A resume
/// whose new combination does not register (occupied by another program)
/// restores this set and its saved config instead of leaving the user with
/// no shortcuts at all (#685).
static CAPTURE_ROLLBACK: Mutex<Option<HotkeyConfig>> = Mutex::new(None);

/// Whether hotkey capture is running: hooks and the portal must ignore keys.
pub(crate) fn capture_suspended() -> bool {
    CAPTURE_SUSPENDED.load(Ordering::Acquire)
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyMode {
    PushToTalk,
    Toggle,
    #[default]
    HoldOrToggle,
}

/// Escape cancel policy (#380). `Instant` keeps the original one-press
/// behavior; `Double` requires two presses inside the window; `Off` leaves
/// the cancel key to the focused application.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum CancelMode {
    #[default]
    Instant,
    Double,
    Off,
}

impl CancelMode {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            // "single" is the wording used by the issue for one-press cancel.
            "instant" | "single" => Some(Self::Instant),
            "double" => Some(Self::Double),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Instant => "instant",
            Self::Double => "double",
            Self::Off => "off",
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::Instant => 0,
            Self::Double => 1,
            Self::Off => 2,
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Double,
            2 => Self::Off,
            _ => Self::Instant,
        }
    }
}

/// Outcome of one cancel-shortcut press.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CancelAction {
    Ignore,
    Armed,
    Trigger,
}

/// Two-press window for `CancelMode::Double`.
pub(crate) const CANCEL_DOUBLE_WINDOW_MS: u64 = 700;

/// Decide what a cancel-shortcut press does. Returns the action and the new
/// remembered press timestamp (0 means no press is armed).
pub(crate) fn cancel_press(
    mode: CancelMode,
    last_ms: u64,
    now_ms: u64,
    window_ms: u64,
) -> (CancelAction, u64) {
    match mode {
        CancelMode::Off => (CancelAction::Ignore, 0),
        CancelMode::Instant => (CancelAction::Trigger, 0),
        CancelMode::Double => {
            let stamp = now_ms.max(1);
            if last_ms != 0 && now_ms.saturating_sub(last_ms) <= window_ms {
                (CancelAction::Trigger, 0)
            } else {
                (CancelAction::Armed, stamp)
            }
        }
    }
}

const CANCEL_MODE_INSTANT: u8 = 0;
static CANCEL_MODE: AtomicU8 = AtomicU8::new(CANCEL_MODE_INSTANT);
static LAST_CANCEL_MS: AtomicU64 = AtomicU64::new(0);
static CANCEL_CLOCK: OnceLock<Instant> = OnceLock::new();

fn cancel_clock_ms() -> u64 {
    CANCEL_CLOCK.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub(crate) fn current_cancel_mode() -> CancelMode {
    CancelMode::from_code(CANCEL_MODE.load(Ordering::Relaxed))
}

fn set_cancel_mode(mode: CancelMode) {
    CANCEL_MODE.store(mode.code(), Ordering::Relaxed);
    LAST_CANCEL_MS.store(0, Ordering::Relaxed);
}

fn default_cancel_mode() -> String {
    "instant".into()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn cancel_shortcut_enabled(cfg: &HotkeyConfig) -> bool {
    CancelMode::parse(&cfg.cancel_mode).unwrap_or_default() != CancelMode::Off
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct HotkeyConfig {
    pub transcribe: String,
    pub cancel: String,
    /// Cancel shortcut policy (#380): instant | double | off.
    #[serde(default = "default_cancel_mode")]
    pub cancel_mode: String,
    pub mode: HotkeyMode,
    pub hold_threshold_ms: u64,
    #[serde(default = "default_mouse_button")]
    pub mouse_button: String,
    /// Optional second shortcut: transcribe and force LLM post-processing (#135).
    #[serde(default = "default_postprocess")]
    pub postprocess: String,
    /// One-shot translation: dictate and paste translated text once.
    #[serde(default = "default_translate")]
    pub translate: String,
    /// Re-paste the latest transcript (Ctrl+Alt+V rescue).
    #[serde(default = "default_paste_last")]
    pub paste_last: String,
    /// Command Mode: dictate a short app action instead of text.
    #[serde(default = "default_command")]
    pub command: String,
    /// Pause/resume the active recording.
    #[serde(default = "default_pause")]
    pub pause: String,
    /// Open the flyout focused on dictation search.
    #[serde(default = "default_search")]
    pub search: String,
    /// Voice edit: copy the selection, dictate an instruction, replace it.
    #[serde(default = "default_edit")]
    pub edit: String,
    /// Undo the last insertion with Ctrl+Z (#324).
    #[serde(default = "default_undo")]
    pub undo: String,
    /// Translate the text selected in the focused window (#458).
    #[serde(default = "default_translate_selection")]
    pub translate_selection: String,
    /// Toggle live bilingual captions (#391).
    #[serde(default = "default_live_captions")]
    pub live_captions: String,
}

fn default_mouse_button() -> String {
    "none".into()
}

fn default_postprocess() -> String {
    "ctrl+alt+space".into()
}

fn default_translate() -> String {
    "ctrl+alt+t".into()
}

fn default_command() -> String {
    "ctrl+alt+c".into()
}

fn default_pause() -> String {
    "ctrl+alt+p".into()
}

fn default_search() -> String {
    "ctrl+alt+s".into()
}

fn default_edit() -> String {
    "ctrl+alt+e".into()
}

fn default_undo() -> String {
    "ctrl+alt+z".into()
}

fn default_translate_selection() -> String {
    "ctrl+alt+y".into()
}

fn default_live_captions() -> String {
    "ctrl+alt+l".into()
}

fn default_paste_last() -> String {
    "ctrl+alt+v".into()
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            transcribe: "ctrl+space".into(),
            cancel: "escape".into(),
            cancel_mode: default_cancel_mode(),
            mode: HotkeyMode::default(),
            hold_threshold_ms: 300,
            mouse_button: default_mouse_button(),
            postprocess: default_postprocess(),
            translate: default_translate(),
            command: default_command(),
            pause: default_pause(),
            search: default_search(),
            paste_last: default_paste_last(),
            edit: default_edit(),
            undo: default_undo(),
            translate_selection: default_translate_selection(),
            live_captions: default_live_captions(),
        }
    }
}

pub struct HotkeyManager {
    pub(crate) inner: Mutex<HotkeyInner>,
    events: Mutex<Option<Sender<HotkeyEvent>>>,
    pub(crate) mouse_button: AtomicU8,
    /// Whether the main shortcuts are currently registered with the OS.
    registered: AtomicBool,
    /// Whether `init` has loaded the saved configuration into `inner.cfg`.
    initialized: AtomicBool,
    registration_error: Mutex<Option<String>>,
}

pub(crate) fn mouse_button_code(value: &str) -> u8 {
    match value {
        "x1" => 1,
        "x2" => 2,
        "middle" => 3,
        _ => 0,
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn mouse_button_name(code: u8) -> Option<&'static str> {
    match code {
        1 => Some("x1"),
        2 => Some("x2"),
        3 => Some("middle"),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug)]
enum HotkeyEvent {
    Key {
        pressed: bool,
        /// When the OS reported the key, not when the dispatcher got to it:
        /// starting the capture can take longer than the hold threshold, and
        /// that time is not part of the user's press (#659).
        at: Instant,
        force: bool,
        translate: bool,
        command: bool,
        edit: bool,
    },
    Button {
        pressed: bool,
        at: Instant,
    },
    Cancel {
        reason: &'static str,
        mode: &'static str,
        /// Like [`HotkeyEvent::Stop`]: a timer of one session (the silence
        /// discard, the capture watchdog) binds its cancel to that session
        /// and can never end a newer one; a user's cancel is unbound.
        session: Option<u64>,
    },
    Toggle,
    Start,
    /// End a session. `session` binds the stop to the session it was armed
    /// for (a capture limit or auto-stop): it dies with that session. An
    /// unbound stop (a user's key release) ends whatever is recording.
    Stop {
        session: Option<u64>,
        /// Session end origin recorded as `stop_reason` in History.
        reason: &'static str,
    },
}

/// Whether a Stop event still applies when the dispatcher reaches it: a
/// stop bound to a session is dropped once that session is over (a newer
/// one must keep running); an unbound stop applies whenever something is
/// active and is a no-op while idle.
fn stop_applies(session: Option<u64>, inner_session: u64, active: bool) -> bool {
    match session {
        Some(expected) => active && expected == inner_session,
        None => active,
    }
}

pub struct HotkeyInner {
    pub cfg: HotkeyConfig,
    pub press_at: Option<Instant>,
    pub recording: bool,
    pub streaming: bool,
    pub cancel_active: bool,
    pub force_postprocess: bool,
    pub force_translate: bool,
    pub command: bool,
    /// Voice edit session: the transcript is an instruction (#296).
    pub edit: bool,
    pub edit_selection: Option<String>,
    /// Foreground window captured at the session start (audit H2).
    pub target_window: isize,
    /// Executable of the target app, resolved at the session start: the
    /// window may be gone by the time transcription finishes.
    pub target_exe: String,
    /// Capture source of the active session: mic | system (#380).
    pub source: String,
    /// Monotonic id of the current session, bumped by every begin. Stops
    /// armed for one session never end the next one.
    pub session: u64,
}

impl Default for HotkeyManager {
    fn default() -> Self {
        Self {
            inner: Mutex::new(HotkeyInner {
                cfg: HotkeyConfig::default(),
                press_at: None,
                recording: false,
                streaming: false,
                cancel_active: false,
                force_postprocess: false,
                force_translate: false,
                command: false,
                edit: false,
                edit_selection: None,
                target_window: 0,
                target_exe: String::new(),
                source: "mic".into(),
                session: 0,
            }),
            events: Mutex::new(None),
            mouse_button: AtomicU8::new(0),
            registered: AtomicBool::new(false),
            initialized: AtomicBool::new(false),
            registration_error: Mutex::new(None),
        }
    }
}

fn settings_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|p| p.join("hotkey.json"))
}

pub(crate) fn current_config(app: &tauri::AppHandle) -> HotkeyConfig {
    load_cfg(app)
}

fn record_registration(app: &tauri::AppHandle, result: &Result<(), String>) {
    let hm = app.state::<HotkeyManager>();
    hm.registered.store(result.is_ok(), Ordering::Relaxed);
    if let Ok(mut error) = hm.registration_error.lock() {
        *error = result.as_ref().err().cloned();
    };
}

fn record_optional_unavailable(role: &str, combo: &str) {
    if let Ok(mut list) = OPTIONAL_UNAVAILABLE.lock() {
        list.push((role.to_string(), combo.to_string()));
    }
}

fn hotkey_role_label(app: &tauri::AppHandle, role: &str) -> String {
    let (ru, en) = match role {
        "transcribe" => ("Диктовка", "Dictation"),
        "postprocess" => ("Диктовка + постобработка", "Dictate + post-process"),
        "translate" => ("Перевести разово", "Translate once"),
        "paste_last" => ("Вставить последнюю", "Paste last"),
        "live_captions" => ("Живые субтитры", "Live captions"),
        "edit" => ("Изменить выделенное", "Edit selection"),
        "undo" => ("Отменить вставку", "Undo last insertion"),
        "translate_selection" => ("Перевести выделенное", "Translate selection"),
        "command" => ("Командный режим", "Command mode"),
        "search" => ("Поиск по диктовкам", "Search dictations"),
        "pause" => ("Пауза записи", "Pause recording"),
        "debug" => ("Диагностика", "Diagnostics"),
        _ => return role.to_string(),
    };
    crate::overlay::localized_message(app, ru, en)
}

/// One clear notice (and a desktop toast) per launch when a shortcut is
/// occupied or invalid: the user learns about it once at startup instead of a
/// silent dead key or a permanent warning.
fn announce_registration_problems(
    app: &tauri::AppHandle,
    cfg: &HotkeyConfig,
    result: &Result<(), String>,
    announce_optional: bool,
) {
    let (code, severity, ru, en) = match result {
        Err(error) => (
            "hotkey.unavailable",
            "error",
            format!(
                "Не удалось назначить хоткей диктовки «{}»: {error}. Назначьте другое сочетание в Studio → Ввод и вывод.",
                cfg.transcribe.trim()
            ),
            format!(
                "The dictation hotkey \"{}\" could not be registered: {error}. Pick another combination in Studio → Input & output.",
                cfg.transcribe.trim()
            ),
        ),
        Ok(()) => {
            // At launch the user is not looking at the hotkeys settings: the
            // Studio card lists occupied optional shortcuts inline, and only a
            // save that leaves them taken toasts right away (#681).
            if !announce_optional {
                return;
            }
            let failed = OPTIONAL_UNAVAILABLE
                .lock()
                .map(|list| list.clone())
                .unwrap_or_default();
            if failed.is_empty() {
                return;
            }
            let list_ru: Vec<String> = failed
                .iter()
                .map(|(role, combo)| format!("{} ({combo})", hotkey_role_label(app, role)))
                .collect();
            let list = list_ru.join(", ");
            (
                "hotkey.optional_unavailable",
                "warn",
                format!(
                    "Эти сочетания заняты другой программой и не работают: {list}. Назначьте другие в Studio → Ввод и вывод."
                ),
                format!(
                    "These shortcuts are taken by another program and do not work: {list}. Assign different ones in Studio → Input & output."
                ),
            )
        }
    };
    let message = crate::overlay::localized_message(app, &ru, &en);
    crate::notices::publish(app, code, severity, &message, serde_json::json!({}), 20_000);
    let _ = app
        .notification()
        .builder()
        .title("VoiceDeck")
        .body(message.as_str())
        .show();
}

/// Default shortcuts for the reset buttons in Studio.
#[tauri::command]
pub fn get_hotkey_defaults() -> HotkeyConfig {
    HotkeyConfig::default()
}

/// Enter or leave hotkey capture mode from the Studio settings.
#[tauri::command]
pub fn set_hotkey_capture(
    app: tauri::AppHandle,
    window: tauri::Window,
    active: bool,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    set_capture_suspended(&app, active)
}

fn capture_watchdog_due(generation: u64, expected: u64, suspended: bool) -> bool {
    suspended && generation == expected
}

/// What a resume after a capture does when the new set does not register:
/// tries the set that was registered before the capture opened (#685).
/// `Ok(None)` means the new set registered (or was the same); `Ok(Some(old))`
/// means the rollback registered `old` instead; `Err` means nothing did.
fn resume_with_rollback(
    mut register: impl FnMut(&HotkeyConfig) -> Result<(), String>,
    new_cfg: &HotkeyConfig,
    previous: Option<HotkeyConfig>,
) -> Result<Option<HotkeyConfig>, String> {
    match register(new_cfg) {
        Ok(()) => Ok(None),
        Err(error) => match previous {
            Some(old) => match register(&old) {
                Ok(()) => Ok(Some(old)),
                Err(rollback) => {
                    log::error!("hotkey rollback failed: {rollback} (after: {error})");
                    Err(rollback)
                }
            },
            None => Err(error),
        },
    }
}

/// Suspends every global shortcut and hook while Studio captures a new
/// combination, and registers the (possibly changed) configuration again on
/// resume. Idempotent: repeated `active = true` keeps the suspension.
pub(crate) fn set_capture_suspended(app: &tauri::AppHandle, active: bool) -> Result<(), String> {
    let generation = CAPTURE_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    if active {
        if !CAPTURE_SUSPENDED.swap(true, Ordering::SeqCst) {
            // Remember what is registered right now: the capture-time save
            // skips the swap, so this is the only copy of the previous set
            // a failed resume can fall back to (#685).
            if let Ok(mut rollback) = CAPTURE_ROLLBACK.lock() {
                *rollback = Some(current_config(app));
            }
            if let Err(e) = app.global_shortcut().unregister_all() {
                log::warn!("hotkey capture: unregister failed: {e}");
            }
        }
        let handle = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(CAPTURE_RESUME_TIMEOUT);
            let still = capture_watchdog_due(
                CAPTURE_GENERATION.load(Ordering::SeqCst),
                generation,
                CAPTURE_SUSPENDED.load(Ordering::SeqCst),
            );
            if still {
                log::warn!(
                    "hotkey capture: no resume after {} s; restoring hotkeys",
                    CAPTURE_RESUME_TIMEOUT.as_secs()
                );
                let _ = set_capture_suspended(&handle, false);
            }
        });
        Ok(())
    } else if CAPTURE_SUSPENDED.swap(false, Ordering::SeqCst) {
        let cfg = current_config(app);
        let previous = CAPTURE_ROLLBACK
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        let attempt = |target: &HotkeyConfig| -> Result<(), String> {
            if let Err(e) = app.global_shortcut().unregister_all() {
                log::debug!("hotkey capture: clear before resume: {e}");
            }
            register_main(app, target)
        };
        // The combination chosen during the capture is occupied or invalid:
        // restoring the set that was registered before the capture opened
        // beats leaving the user with no shortcuts at all, and the saved
        // config follows the restored set (#685).
        let result = match resume_with_rollback(attempt, &cfg, previous) {
            Ok(None) => Ok(()),
            Ok(Some(old)) => {
                log::warn!("hotkey resume failed; restored the previous set");
                if let Err(e) = save_cfg(app, &old) {
                    log::warn!("hotkey rollback: could not save the previous config: {e}");
                }
                if let Ok(mut inner) = app.state::<HotkeyManager>().inner.lock() {
                    inner.cfg = old.clone();
                }
                // The Studio field shows the captured combination; the
                // rolled-back config replaces it (#685).
                let _ = app.emit("hotkey-config", &old);
                Ok(())
            }
            Err(e) => Err(e),
        };
        record_registration(app, &result);
        restore_session_cancel(app);
        let _ = app.emit("hotkey-status", ());
        result
    } else {
        Ok(())
    }
}

/// Registration result reported asynchronously by the Wayland portal thread.
#[cfg(target_os = "linux")]
pub(crate) fn record_portal_registration(app: &tauri::AppHandle, result: &Result<(), String>) {
    record_registration(app, result);
}

/// Actual shortcut registration state for the setup checklist (#290/#350).
#[derive(Serialize, Clone)]
pub struct HotkeyStatus {
    pub registered: bool,
    pub error: Option<String>,
    /// Optional shortcuts that another program occupies (#681): the Studio
    /// hotkeys card lists them inline instead of a toast at launch.
    pub optional_unavailable: Vec<OptionalShortcut>,
}

#[derive(Serialize, Clone)]
pub struct OptionalShortcut {
    pub role: String,
    pub combo: String,
}

#[tauri::command]
pub fn get_hotkey_status(app: tauri::AppHandle) -> HotkeyStatus {
    let (registered, error) = registration_status(&app);
    let optional_unavailable = OPTIONAL_UNAVAILABLE
        .lock()
        .map(|list| {
            list.iter()
                .map(|(role, combo)| OptionalShortcut {
                    role: role.clone(),
                    combo: combo.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    HotkeyStatus {
        registered,
        error,
        optional_unavailable,
    }
}

pub(crate) fn registration_status(app: &tauri::AppHandle) -> (bool, Option<String>) {
    let hm = app.state::<HotkeyManager>();
    // Before `init` runs the registration result is not known yet. Treat it
    // as pending rather than reporting a false red indicator during startup.
    if !hm.initialized.load(Ordering::Acquire) {
        return (true, None);
    }
    let registered = hm.registered.load(Ordering::Relaxed);
    let error = hm
        .registration_error
        .lock()
        .ok()
        .and_then(|err| err.clone());
    (registered, error)
}

const HOTKEY_FIELDS: [&str; 12] = [
    "transcribe",
    "cancel",
    "postprocess",
    "translate",
    "paste_last",
    "live_captions",
    "edit",
    "undo",
    "translate_selection",
    "command",
    "search",
    "pause",
];

fn field_ref<'a>(cfg: &'a HotkeyConfig, field: &str) -> &'a str {
    match field {
        "transcribe" => &cfg.transcribe,
        "cancel" => &cfg.cancel,
        "postprocess" => &cfg.postprocess,
        "translate" => &cfg.translate,
        "paste_last" => &cfg.paste_last,
        "live_captions" => &cfg.live_captions,
        "edit" => &cfg.edit,
        "undo" => &cfg.undo,
        "translate_selection" => &cfg.translate_selection,
        "command" => &cfg.command,
        "search" => &cfg.search,
        "pause" => &cfg.pause,
        _ => "",
    }
}

fn field_mut<'a>(cfg: &'a mut HotkeyConfig, field: &str) -> &'a mut String {
    match field {
        "transcribe" => &mut cfg.transcribe,
        "cancel" => &mut cfg.cancel,
        "postprocess" => &mut cfg.postprocess,
        "translate" => &mut cfg.translate,
        "paste_last" => &mut cfg.paste_last,
        "live_captions" => &mut cfg.live_captions,
        "edit" => &mut cfg.edit,
        "undo" => &mut cfg.undo,
        "translate_selection" => &mut cfg.translate_selection,
        "command" => &mut cfg.command,
        "search" => &mut cfg.search,
        "pause" => &mut cfg.pause,
        _ => unreachable!("unknown hotkey field"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConflictSide {
    Any,
    Left,
    Right,
}

#[derive(Clone, PartialEq, Eq)]
struct ConflictCombo {
    key: String,
    mods: Vec<(char, ConflictSide)>,
}

fn parse_conflict_combo(combo: &str) -> Option<ConflictCombo> {
    let tokens: Vec<&str> = combo
        .split('+')
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let key = tokens[tokens.len() - 1].to_ascii_lowercase();
    let mut mods = Vec::new();
    for token in &tokens[..tokens.len() - 1] {
        let lower = token.to_ascii_lowercase();
        let pair = match lower.as_str() {
            "ctrl" | "control" => ('c', ConflictSide::Any),
            "lctrl" | "ctrlleft" | "leftctrl" => ('c', ConflictSide::Left),
            "rctrl" | "ctrlright" | "rightctrl" => ('c', ConflictSide::Right),
            "shift" => ('s', ConflictSide::Any),
            "lshift" | "shiftleft" | "leftshift" => ('s', ConflictSide::Left),
            "rshift" | "shiftright" | "rightshift" => ('s', ConflictSide::Right),
            "alt" | "option" => ('a', ConflictSide::Any),
            "lalt" | "altleft" | "leftalt" => ('a', ConflictSide::Left),
            "ralt" | "altright" | "rightalt" | "altgr" => ('a', ConflictSide::Right),
            "super" | "win" | "cmd" | "command" | "meta" => ('w', ConflictSide::Any),
            _ => return None,
        };
        mods.push(pair);
    }
    mods.sort_by_key(|(kind, _)| *kind);
    Some(ConflictCombo { key, mods })
}

/// Two shortcuts collide when they use the same key and the same modifier
/// kinds, and the side-specific rhs/generic modifier can fire on that chord.
fn combos_conflict(a: &str, b: &str) -> bool {
    let a = a.trim();
    let b = b.trim();
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    let Some(pa) = parse_conflict_combo(a) else {
        return false;
    };
    let Some(pb) = parse_conflict_combo(b) else {
        return false;
    };
    if pa.key != pb.key || pa.mods.len() != pb.mods.len() {
        return false;
    }
    for ((ka, sa), (kb, sb)) in pa.mods.iter().zip(pb.mods.iter()) {
        if ka != kb {
            return false;
        }
        if *sa != ConflictSide::Any && *sb != ConflictSide::Any && sa != sb {
            return false;
        }
    }
    true
}

/// Reject assigning one chord to two actions before touching live
/// registration (#hotkey-duplicate). Duplicate combos previously reached the
/// Windows global-shortcut registration and could hang the app.
pub(crate) fn validate_unique_hotkeys(cfg: &HotkeyConfig) -> Result<(), String> {
    let roles: Vec<(&str, &str)> = HOTKEY_FIELDS
        .iter()
        .map(|field| (*field, field_ref(cfg, field)))
        .filter(|(_, combo)| !combo.trim().is_empty())
        .collect();
    for i in 0..roles.len() {
        for j in (i + 1)..roles.len() {
            if combos_conflict(roles[i].1, roles[j].1) {
                return Err(format!(
                    "hotkey '{}' is already assigned to {} and {}",
                    roles[j].1.trim(),
                    roles[i].0,
                    roles[j].0
                ));
            }
        }
    }
    Ok(())
}

/// Remove duplicate bindings from an old/damaged config, keeping the first
/// (highest-priority) role and clearing later ones. Returns cleared fields.
fn sanitize_duplicate_hotkeys(cfg: &mut HotkeyConfig) -> Vec<&'static str> {
    let mut kept: Vec<String> = Vec::new();
    let mut cleared = Vec::new();
    for field in HOTKEY_FIELDS {
        let combo = field_ref(cfg, field).trim().to_string();
        if combo.is_empty() {
            continue;
        }
        if kept.iter().any(|other| combos_conflict(other, &combo)) {
            *field_mut(cfg, field) = String::new();
            cleared.push(field);
        } else {
            kept.push(combo);
        }
    }
    if cfg.cancel.trim().is_empty() {
        let escape_conflicts = HOTKEY_FIELDS
            .iter()
            .any(|field| *field != "cancel" && combos_conflict(field_ref(cfg, field), "escape"));
        cfg.cancel = if escape_conflicts {
            "ctrl+alt+escape".into()
        } else {
            "escape".into()
        };
    }
    cleared
}

fn load_cfg(app: &tauri::AppHandle) -> HotkeyConfig {
    let Some(path) = settings_path(app) else {
        return HotkeyConfig::default();
    };
    let (mut cfg, corrupt_backup) = read_cfg(&path);
    let cleared = sanitize_duplicate_hotkeys(&mut cfg);
    if !cleared.is_empty() {
        log::warn!(
            "hotkey config had duplicate shortcuts; cleared later role(s): {}",
            cleared.join(", ")
        );
        if let Err(e) = save_cfg(app, &cfg) {
            log::warn!("hotkey config save failed: {e}");
        }
    }
    if let Some(backup) = corrupt_backup {
        log::warn!(
            "hotkey config was damaged; defaults loaded, the damaged file kept at {}",
            backup.display()
        );
        let msg = crate::overlay::localized_message(
            app,
            "Файл горячих клавиш повреждён — восстановлены стандартные клавиши. Проверьте их в Studio.",
            "The hotkey file was damaged — default shortcuts were restored. Check them in Studio.",
        );
        crate::notices::publish(
            app,
            "hotkey.corrupt",
            "warn",
            &msg,
            serde_json::json!({ "backup": backup.to_string_lossy() }),
            0,
        );
    }
    cfg
}

/// Parse the hotkey config file. A damaged file (a crash or power loss while
/// an older version wrote it non-atomically) is copied next to itself under
/// `hotkey.json.corrupt-<hash>` and the defaults are returned, so the loss of
/// the custom bindings is reported instead of passing silently.
fn read_cfg(path: &Path) -> (HotkeyConfig, Option<PathBuf>) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (HotkeyConfig::default(), None);
    };
    let parsed: Result<HotkeyConfig, _> = serde_json::from_str(&text);
    match parsed {
        Ok(mut cfg) => {
            cfg.cancel_mode = CancelMode::parse(&cfg.cancel_mode)
                .unwrap_or_default()
                .as_str()
                .to_string();
            (cfg, None)
        }
        Err(e) => {
            log::warn!("hotkey config unreadable ({e}); keeping a copy of the damaged file");
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            text.hash(&mut hasher);
            let backup = path.with_extension(format!("json.corrupt-{:016x}", hasher.finish()));
            if crate::atomic_file::write_atomic(&backup, text.as_bytes()).is_ok() {
                // The copy exists, so the damaged original must not be reported again.
                let _ = std::fs::remove_file(path);
                (HotkeyConfig::default(), Some(backup))
            } else {
                (HotkeyConfig::default(), None)
            }
        }
    }
}

fn save_cfg(app: &tauri::AppHandle, cfg: &HotkeyConfig) -> Result<(), String> {
    let Some(path) = settings_path(app) else {
        return Ok(());
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    crate::atomic_file::write_atomic(&path, json.as_bytes())
        .map_err(|e| format!("hotkey config save failed: {e}"))
}

/// Register the main shortcut with the state-machine handler. The
/// closure-based `on_shortcut` keeps the binding alive for the app lifetime.
pub fn init(app: &tauri::AppHandle) -> Result<(), String> {
    let cfg = load_cfg(app);
    set_cancel_mode(CancelMode::parse(&cfg.cancel_mode).unwrap_or_default());
    let hm = app.state::<HotkeyManager>();
    let (tx, rx) = mpsc::channel();
    *hm.events
        .lock()
        .map_err(|_| "hotkey event state poisoned")? = Some(tx);
    let dispatcher_app = app.clone();
    std::thread::Builder::new()
        .name("voicedeck-hotkeys".into())
        .spawn(move || {
            while let Ok(event) = rx.recv() {
                // A panic in one event must not kill hotkey/mouse/CLI control
                // for the rest of the session.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    dispatch_event(&dispatcher_app, event);
                }));
                if result.is_err() {
                    log::error!("hotkey dispatcher panicked; recovering");
                }
            }
        })
        .map_err(|e| format!("spawn hotkey dispatcher: {e}"))?;
    {
        let mut inner = hm.inner.lock().map_err(|_| "hotkey state poisoned")?;
        inner.cfg = cfg.clone();
    }
    hm.initialized.store(true, Ordering::Release);
    apply_mouse_button(&hm.mouse_button, mouse_button_code(&cfg.mouse_button));
    let result = register_main(app, &cfg);
    record_registration(app, &result);
    announce_registration_problems(app, &cfg, &result, false);
    // The UI may have queried config/setup before setup reached init.
    let _ = app.emit("hotkey-status", ());
    let _ = app.emit("settings-changed", ());
    result
}

fn register_optional(
    app: &tauri::AppHandle,
    role: &str,
    combo: &str,
    handler: fn(&tauri::AppHandle, ShortcutEvent),
) {
    let combo = combo.trim();
    if combo.is_empty() {
        return;
    }
    match crate::side_hotkey::parse_side(combo) {
        Ok(Some(side)) => {
            #[cfg(windows)]
            {
                if let Ok(mut list) = PENDING_SIDE.lock() {
                    list.push((role.to_string(), side));
                }
            }
            #[cfg(not(windows))]
            {
                let _ = side;
                log::warn!(
                    "optional hotkey '{role}' ({combo}) uses a side-specific modifier; supported on Windows only"
                );
                record_optional_unavailable(role, combo);
            }
            return;
        }
        Err(e) => {
            log::warn!("invalid optional hotkey '{role}' ({combo}): {e}");
            record_optional_unavailable(role, combo);
            return;
        }
        Ok(None) => {}
    }
    let shortcut: Shortcut = match combo.parse() {
        Ok(shortcut) => shortcut,
        Err(e) => {
            log::warn!("invalid optional hotkey '{role}' ({combo}): {e}");
            record_optional_unavailable(role, combo);
            return;
        }
    };
    if let Err(e) = app
        .global_shortcut()
        .on_shortcut(shortcut, move |app, _shortcut, event| handler(app, event))
    {
        log::warn!("optional hotkey '{role}' ({combo}) unavailable: {e}");
        record_optional_unavailable(role, combo);
    }
}

fn register_main(app: &tauri::AppHandle, cfg: &HotkeyConfig) -> Result<(), String> {
    if let Ok(mut list) = PENDING_SIDE.lock() {
        list.clear();
    }
    if let Ok(mut list) = OPTIONAL_UNAVAILABLE.lock() {
        list.clear();
    }
    #[cfg(windows)]
    crate::keyboard_hook::set_transcribe_is_space(cfg.transcribe.trim() == "space");
    #[cfg(windows)]
    let capslock_transcribe = cfg.transcribe.trim().eq_ignore_ascii_case("capslock");
    #[cfg(windows)]
    crate::keyboard_hook::set_capslock_dictation(capslock_transcribe);

    #[cfg(target_os = "linux")]
    if crate::wayland::is_wayland() {
        // Wayland has no global key grab for ordinary clients. The portal
        // binds the shortcuts in a system dialog; the CLI/compositor
        // binding remains the fallback when the portal is unavailable.
        crate::hotkey_portal::bind(app, cfg);
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    crate::macos::stop_fn_hotkey();

    // Dictation is the only required shortcut: without it nothing works, so
    // the setup checklist must follow its registration only. Every extra
    // shortcut is optional and an occupied combination (a reserved Windows
    // key, another app) must not mark the whole hotkey setup as broken.
    let transcribe = cfg.transcribe.trim();
    match crate::side_hotkey::parse_side(transcribe)
        .map_err(|e| format!("invalid hotkey '{transcribe}': {e}"))?
    {
        Some(side) => {
            #[cfg(windows)]
            {
                let mut list = PENDING_SIDE
                    .lock()
                    .map_err(|_| "hotkey side list poisoned".to_string())?;
                list.push(("transcribe".to_string(), side));
            }
            #[cfg(not(windows))]
            {
                let _ = side;
                return Err(format!(
                    "hotkey '{transcribe}' uses a side-specific modifier; supported on Windows only"
                ));
            }
        }
        None => {
            #[cfg(windows)]
            if capslock_transcribe {
                // The low-level hook owns Caps Lock so it can suppress the
                // normal case-toggle side effect (#574).
            } else {
                let shortcut: Shortcut = transcribe
                    .parse()
                    .map_err(|e| format!("invalid hotkey '{transcribe}': {e}"))?;
                app.global_shortcut()
                    .on_shortcut(shortcut, |app, _shortcut, event| {
                        handle_main(app, event, false, false, false, false);
                    })
                    .map_err(|e| e.to_string())?;
            }
            #[cfg(target_os = "macos")]
            if transcribe.eq_ignore_ascii_case("fn") {
                let _ = FN_APP.set(app.clone());
                if !crate::macos::start_fn_hotkey(macos_fn_event) {
                    crate::macos::open_input_monitoring_settings();
                    return Err(
                        "Fn hotkey needs Input Monitoring permission: enable VoiceDeck in \
                         System Settings → Privacy & Security → Input Monitoring, then choose Fn again"
                            .into(),
                    );
                }
            } else {
                let shortcut: Shortcut = transcribe
                    .parse()
                    .map_err(|e| format!("invalid hotkey '{transcribe}': {e}"))?;
                app.global_shortcut()
                    .on_shortcut(shortcut, |app, _shortcut, event| {
                        handle_main(app, event, false, false, false, false);
                    })
                    .map_err(|e| e.to_string())?;
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            {
                let shortcut: Shortcut = transcribe
                    .parse()
                    .map_err(|e| format!("invalid hotkey '{transcribe}': {e}"))?;
                app.global_shortcut()
                    .on_shortcut(shortcut, |app, _shortcut, event| {
                        handle_main(app, event, false, false, false, false);
                    })
                    .map_err(|e| e.to_string())?;
            }
        }
    }

    let post = cfg.postprocess.trim();
    let translate = cfg.translate.trim();
    let edit = cfg.edit.trim();
    let undo = cfg.undo.trim();
    let translate_sel = cfg.translate_selection.trim();
    let command = cfg.command.trim();
    let paste_last = cfg.paste_last.trim();
    let search = cfg.search.trim();
    let pause = cfg.pause.trim();
    let live_captions = cfg.live_captions.trim();

    if !post.is_empty() && post != transcribe {
        register_optional(app, "postprocess", post, |app, event| {
            handle_main(app, event, true, false, false, false);
        });
    }

    if !translate.is_empty() && translate != transcribe && translate != post {
        register_optional(app, "translate", translate, |app, event| {
            handle_main(app, event, false, true, false, false);
        });
    }

    // Voice edit: copy the selection, dictate an instruction, replace it.
    if !edit.is_empty()
        && edit != transcribe
        && edit != post
        && edit != translate
        && edit != command
        && edit != paste_last
        && edit != search
        && edit != pause
    {
        register_optional(app, "edit", edit, |app, event| {
            handle_main(app, event, false, false, false, true);
        });
    }

    // Undo the last insertion with Ctrl+Z (#324).
    if !undo.is_empty()
        && undo != transcribe
        && undo != post
        && undo != translate
        && undo != command
        && undo != paste_last
        && undo != search
        && undo != pause
        && undo != edit
    {
        register_optional(app, "undo", undo, |app, event| {
            if event.state() != ShortcutState::Pressed {
                return;
            }
            if let Err(e) = crate::paste::undo_last_dictation() {
                log::warn!("undo: {e}");
                let msg =
                    crate::overlay::localized_message(app, "Нечего отменять", "Nothing to undo");
                crate::overlay::set_state(app, "error", Some(0), Some(&msg));
            }
        });
    }

    // Translate the text selected in the focused window (#458).
    if !translate_sel.is_empty()
        && translate_sel != transcribe
        && translate_sel != post
        && translate_sel != translate
        && translate_sel != edit
        && translate_sel != undo
        && translate_sel != command
        && translate_sel != paste_last
        && translate_sel != search
        && translate_sel != pause
    {
        register_optional(app, "translate_selection", translate_sel, |app, event| {
            if event.state() != ShortcutState::Pressed {
                return;
            }
            translate_selection_now(app);
        });
    }

    // Command Mode: dictate an app action instead of text.
    if !command.is_empty()
        && command != transcribe
        && command != post
        && command != translate
        && command != paste_last
    {
        register_optional(app, "command", command, |app, event| {
            handle_main(app, event, false, false, true, false);
        });
    }

    // Re-paste the latest transcript: rescue path when insertion failed.
    if !paste_last.is_empty()
        && paste_last != transcribe
        && paste_last != post
        && paste_last != command
    {
        register_optional(app, "paste_last", paste_last, |app, event| {
            if event.state() != ShortcutState::Pressed {
                return;
            }
            if let Err(error) = crate::picker::show(app) {
                log::warn!("picker: {error}");
                crate::overlay::set_state(app, "error", Some(0), Some(&error));
            }
        });
    }

    // Search dictations: open the flyout with the search field focused.
    if !search.is_empty()
        && search != transcribe
        && search != post
        && search != translate
        && search != command
        && search != paste_last
    {
        register_optional(app, "search", search, |app, event| {
            if event.state() == ShortcutState::Pressed {
                crate::tray::show_main(app);
                let _ = app.emit("open-search", ());
            }
        });
    }

    // Pause/resume the active recording.
    if !pause.is_empty()
        && pause != transcribe
        && pause != post
        && pause != translate
        && pause != command
        && pause != paste_last
        && pause != search
    {
        register_optional(app, "pause", pause, |app, event| {
            if event.state() == ShortcutState::Pressed {
                crate::audio_manager::toggle_pause(app);
            }
        });
    }

    // Live bilingual captions (#391): press to start, press again to stop.
    if !live_captions.is_empty()
        && live_captions != transcribe
        && live_captions != post
        && live_captions != translate
        && live_captions != command
        && live_captions != paste_last
        && live_captions != search
        && live_captions != pause
    {
        register_optional(app, "live_captions", live_captions, |app, event| {
            if event.state() != ShortcutState::Pressed {
                return;
            }
            let handle = app.clone();
            std::thread::spawn(move || {
                if let Err(error) = crate::live_captions::toggle(&handle) {
                    log::warn!("live captions toggle failed: {error}");
                    let msg = crate::overlay::localized_error(&handle, &error);
                    crate::notices::publish(
                        &handle,
                        "live-captions.failed",
                        "error",
                        &msg,
                        serde_json::json!({}),
                        8_000,
                    );
                }
            });
        });
    }

    // Fixed diagnostics shortcut: open Studio on System & Logs. Skip it when
    // the user has bound the same combination to dictation.
    let debug_combo = "ctrl+shift+q";
    if debug_combo != transcribe && debug_combo != post {
        register_optional(app, "debug", debug_combo, |app, event| {
            if event.state() == ShortcutState::Pressed {
                crate::tray::show_studio(app, Some("system".into()));
            }
        });
    }
    #[cfg(windows)]
    {
        let bindings = PENDING_SIDE
            .lock()
            .map(|mut list| std::mem::take(&mut *list))
            .unwrap_or_default();
        crate::keyboard_hook::set_side_hotkeys(bindings);
    }
    Ok(())
}

/// Dispatch a side-specific shortcut event from the Windows keyboard hook
/// (#476) through the same handlers as the global shortcut callbacks.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn dispatch_side_hotkey(app: &tauri::AppHandle, role: &str, pressed: bool) {
    if capture_suspended() {
        return;
    }
    let main = |force: bool, translate: bool, command: bool, edit: bool| HotkeyEvent::Key {
        pressed,
        at: Instant::now(),
        force,
        translate,
        command,
        edit,
    };
    match role {
        "transcribe" => enqueue(app, main(false, false, false, false)),
        "cancel" if pressed => enqueue(
            app,
            HotkeyEvent::Cancel {
                reason: "chord",
                mode: current_cancel_mode().as_str(),
                session: None,
            },
        ),
        "postprocess" => enqueue(app, main(true, false, false, false)),
        "translate" => enqueue(app, main(false, true, false, false)),
        "edit" => enqueue(app, main(false, false, false, true)),
        "command" => enqueue(app, main(false, false, true, false)),
        "undo" if pressed => {
            if let Err(e) = crate::paste::undo_last_dictation() {
                log::warn!("undo: {e}");
                let msg =
                    crate::overlay::localized_message(app, "Нечего отменять", "Nothing to undo");
                crate::overlay::set_state(app, "error", Some(0), Some(&msg));
            }
        }
        "translate_selection" if pressed => translate_selection_now(app),
        "paste_last" if pressed => {
            if let Err(error) = crate::picker::show(app) {
                log::warn!("picker: {error}");
                crate::overlay::set_state(app, "error", Some(0), Some(&error));
            }
        }
        "search" if pressed => {
            crate::tray::show_main(app);
            let _ = app.emit("open-search", ());
        }
        "pause" if pressed => {
            crate::audio_manager::toggle_pause(app);
        }
        "debug" if pressed => crate::tray::show_studio(app, Some("system".into())),
        _ => {}
    }
}

fn enqueue(app: &tauri::AppHandle, event: HotkeyEvent) {
    let hm = app.state::<HotkeyManager>();
    let sender = hm
        .events
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().cloned());
    match sender {
        Some(tx) => {
            if tx.send(event).is_err() {
                log::warn!("hotkey dispatcher stopped; event dropped");
            }
        }
        None => log::warn!("hotkey dispatcher not initialized; event dropped"),
    }
}

fn dispatch_event(app: &tauri::AppHandle, event: HotkeyEvent) {
    match event {
        HotkeyEvent::Key {
            pressed,
            at,
            force,
            translate,
            command,
            edit,
        } => handle_main_worker(app, pressed, at, force, translate, command, edit),
        HotkeyEvent::Button { pressed, at } => {
            handle_main_worker(app, pressed, at, false, false, false, false)
        }
        HotkeyEvent::Cancel {
            reason,
            mode,
            session,
        } => {
            let hm = app.state::<HotkeyManager>();
            end_with_reason(
                app,
                &hm,
                EndMode::Cancel { reason, mode },
                "cancel",
                session,
                None,
            );
        }
        HotkeyEvent::Toggle => {
            let hm = app.state::<HotkeyManager>();
            let ending = hm
                .inner
                .lock()
                .map(|inner| inner.recording)
                .unwrap_or(false);
            if ending {
                end(app, &hm, EndMode::Finish);
            } else if let Ok(mut inner) = hm.inner.lock() {
                if !inner.recording {
                    begin(app, &mut inner, false, false, false, false, None);
                }
            }
        }
        HotkeyEvent::Start => {
            let hm = app.state::<HotkeyManager>();
            if let Ok(mut inner) = hm.inner.lock() {
                if !inner.recording && !inner.streaming {
                    begin(app, &mut inner, false, false, false, false, None);
                }
            };
        }
        HotkeyEvent::Stop { session, reason } => {
            let hm = app.state::<HotkeyManager>();
            let applies = hm
                .inner
                .lock()
                .map(|inner| {
                    let active = inner.recording || inner.streaming;
                    // Events are handled in order: a Stop that was queued before
                    // the session it belongs to ended is a no-op, and a Stop
                    // queued behind a not-yet-started session still ends it.
                    stop_applies(session, inner.session, active)
                })
                .unwrap_or(false);
            if applies {
                end_with_reason(app, &hm, EndMode::Finish, reason, None, None);
            }
        }
    }
}

fn handle_main(
    app: &tauri::AppHandle,
    event: ShortcutEvent,
    force_postprocess: bool,
    force_translate: bool,
    command: bool,
    edit: bool,
) {
    // The shortcut handler fires on the MAIN thread. Queue the event so
    // press and release are processed in order on one dispatcher thread.
    enqueue(
        app,
        HotkeyEvent::Key {
            pressed: event.state() == ShortcutState::Pressed,
            at: Instant::now(),
            force: force_postprocess,
            translate: force_translate,
            command,
            edit,
        },
    );
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn handle_button(app: &tauri::AppHandle, pressed: bool) {
    enqueue(
        app,
        HotkeyEvent::Button {
            pressed,
            at: Instant::now(),
        },
    );
}

/// The audio watchdog lost the stream. Cancel the hotkey session so Escape,
/// mute and the recording state are cleaned up even though no key-up arrives.
pub(crate) fn abort_session(app: &tauri::AppHandle) -> bool {
    let hm = app.state::<HotkeyManager>();
    let had_session = hm
        .inner
        .lock()
        .map(|inner| inner.recording || inner.streaming || inner.cancel_active)
        .unwrap_or(false);
    if had_session {
        log::warn!("hotkey: aborting session after capture failure");
    }
    enqueue(
        app,
        HotkeyEvent::Cancel {
            reason: "discard",
            mode: current_cancel_mode().as_str(),
            // Unbound on purpose: the capture is gone and whatever is left
            // of the session (an armed cancel, mute, the overlay) must be
            // cleaned up even when no session is recording any more.
            session: None,
        },
    );
    had_session
}

/// End a dictation that never heard sustained speech: the silence timer ran
/// out on room noise or the click of the hotkey itself, so there is nothing
/// worth transcribing and the clip is discarded instead of recognized
/// (#663). Queued like the watchdog's abort, never run on the level thread.
/// Like [`finish_from_limit`], it is bound to the session the timer judged:
/// events are handled in order, and by then that dictation may be over with
/// a newer one running, which must not be cancelled.
pub(crate) fn discard_silent_session(app: &tauri::AppHandle, judged: Option<u64>) -> bool {
    // The session whose audio the silence timer judged: the level thread
    // remembers it when the recording starts. Reading the current session
    // here would cancel a dictation that started since then.
    let Some(session) = judged else {
        // A direct capture without a hotkey session: the level thread falls
        // back to the audio-manager cancel.
        return false;
    };
    let hm = app.state::<HotkeyManager>();
    let current = hm
        .inner
        .lock()
        .map(|inner| (inner.recording || inner.streaming).then_some(inner.session))
        .unwrap_or(None);
    if !silence_discard_applies(session, current) {
        // The judged dictation is over. A newer one that started since then
        // is left alone, and the audio capture must not be cancelled either.
        return current.is_some();
    }
    enqueue(
        app,
        HotkeyEvent::Cancel {
            reason: SILENT_DISCARD,
            mode: current_cancel_mode().as_str(),
            session: Some(session),
        },
    );
    true
}

/// The hotkey session that is recording or streaming right now, if any.
pub(crate) fn active_session(app: &tauri::AppHandle) -> Option<u64> {
    let hm = app.state::<HotkeyManager>();
    hm.inner
        .lock()
        .ok()
        .and_then(|inner| (inner.recording || inner.streaming).then_some(inner.session))
}

/// Whether the silence discard of `judged` may cancel the session `current`:
/// only while that same session is still running.
fn silence_discard_applies(judged: u64, current: Option<u64>) -> bool {
    current == Some(judged)
}

/// Toggle recording from the command line (`voicedeck --toggle`). Wayland
/// compositors generally reserve global shortcuts, so users can bind this
/// command as a compositor-level shortcut instead.
pub(crate) fn toggle_from_cli(app: &tauri::AppHandle) {
    enqueue(app, HotkeyEvent::Toggle);
}

/// Start dictation from a compositor shortcut (Wayland key press). Unlike
/// `--toggle`, a repeated press while already recording is a no-op.
pub(crate) fn start_from_cli(app: &tauri::AppHandle) {
    enqueue(app, HotkeyEvent::Start);
}

/// Stop the active dictation session from the capture watchdog (the
/// recording limit or auto-stop). The stop is bound to the session that is
/// running when it fires, so it cannot end a session started later.
pub(crate) fn finish_from_limit(app: &tauri::AppHandle, reason: &'static str) -> bool {
    let hm = app.state::<HotkeyManager>();
    let session = hm
        .inner
        .lock()
        .map(|inner| (inner.recording || inner.streaming, inner.session))
        .unwrap_or((false, 0));
    if session.0 {
        enqueue(
            app,
            HotkeyEvent::Stop {
                session: Some(session.1),
                reason,
            },
        );
    }
    session.0
}

/// Stop dictation from a compositor shortcut (Wayland key release). Always
/// queued, so press and release are processed in the order they arrived: a
/// release that overtakes a queued press still ends that session, and a
/// release while idle is a no-op.
pub(crate) fn stop_from_cli(app: &tauri::AppHandle) {
    enqueue(
        app,
        HotkeyEvent::Stop {
            session: None,
            reason: "hotkey",
        },
    );
}

/// Cancel the active session from a launcher (`voicedeck --cancel`).
pub(crate) fn cancel_from_cli(app: &tauri::AppHandle) {
    enqueue(
        app,
        HotkeyEvent::Cancel {
            reason: "cancel",
            mode: current_cancel_mode().as_str(),
            session: None,
        },
    );
}

/// Dispatch an action triggered by the Wayland GlobalShortcuts portal.
/// `has_release` tells whether the portal sends Deactivated; version 1 portals
/// only deliver press, so the main shortcut behaves as a toggle there.
#[cfg(target_os = "linux")]
pub(crate) fn portal_action(
    app: &tauri::AppHandle,
    action: &str,
    pressed: bool,
    has_release: bool,
) {
    if capture_suspended() {
        return;
    }
    let key = |pressed: bool, force: bool, translate: bool, command: bool, edit: bool| {
        enqueue(
            app,
            HotkeyEvent::Key {
                pressed,
                at: Instant::now(),
                force,
                translate,
                command,
                edit,
            },
        );
    };
    match action {
        "transcribe" => {
            if pressed && !has_release {
                enqueue(app, HotkeyEvent::Toggle);
            } else {
                key(pressed, false, false, false, false);
            }
        }
        "postprocess" => key(pressed, true, false, false, false),
        "translate" => key(pressed, false, true, false, false),
        "command" => key(pressed, false, false, true, false),
        "edit" => key(pressed, false, false, false, true),
        "cancel" => {
            if pressed {
                trigger_cancel_from_shortcut(app, current_cancel_mode());
            }
        }
        "pause" => {
            if pressed {
                crate::audio_manager::toggle_pause(app);
            }
        }
        "search" => {
            if pressed {
                crate::tray::show_main(app);
                let _ = app.emit("open-search", ());
            }
        }
        "paste_last" => {
            // #523: the Wayland portal must open the same Paste Last picker as
            // the Windows/X11 shortcut (search, Cleaned/Raw, cancel), not
            // directly paste the latest transcript.
            if pressed {
                if let Err(error) = crate::picker::show(app) {
                    log::warn!("picker: {error}");
                    crate::overlay::set_state(app, "error", Some(0), Some(&error));
                }
            }
        }
        "translate_selection" => {
            if pressed {
                translate_selection_now(app);
            }
        }
        "live_captions" => {
            if pressed {
                let handle = app.clone();
                std::thread::spawn(move || {
                    if let Err(error) = crate::live_captions::toggle(&handle) {
                        log::warn!("live captions toggle failed: {error}");
                    }
                });
            }
        }
        other => log::debug!("wayland portal: unknown shortcut action {other}"),
    }
}

/// Translate the text selected in the focused window (#458): copy the
/// selection, translate it into the configured target and show the
/// translation window or replace the selection, depending on the setting.
pub(crate) fn translate_selection_now(app: &tauri::AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || translate_selection_worker(&handle));
}

fn translate_selection_worker(app: &tauri::AppHandle) {
    let selection = match crate::paste::copy_selection() {
        Ok(text) if !text.trim().is_empty() => text,
        Ok(_) => {
            selection_notice(app);
            return;
        }
        Err(e) => {
            log::info!("translate selection: nothing to copy: {e}");
            selection_notice(app);
            return;
        }
    };
    let settings = crate::settings::load(app);
    match translate_selected_text(&selection, &settings) {
        Some(translation) => {
            if settings.translate_selection_mode_choice() == "replace" {
                crate::paste::paste_transcript(app, &translation, 0);
                log::info!("translate selection: selection replaced");
            } else {
                crate::translation::show(app, &selection, &translation);
                log::info!("translate selection: shown in the translation window");
            }
        }
        None => {
            log::warn!("translate selection: no translator available");
            let msg = crate::overlay::localized_message(
                app,
                "Перевод недоступен: установите языковой пакет или настройте провайдера",
                "Translation is unavailable: install a language pack or set up a provider",
            );
            crate::overlay::set_state(app, "error", Some(0), Some(&msg));
        }
    }
}

fn selection_notice(app: &tauri::AppHandle) {
    let msg = crate::overlay::localized_message(
        app,
        "Выделите текст для перевода",
        "Select some text to translate",
    );
    crate::overlay::set_state(app, "error", Some(0), Some(&msg));
}

/// Script-based source guess for local MT: Cyrillic text is treated as
/// Russian, Latin text as English. Only used when `translate_from` is
/// "auto"; anything else without alphabetic characters stays unknown.
fn guess_source_language(text: &str) -> Option<&'static str> {
    let mut cyrillic = 0usize;
    let mut latin = 0usize;
    for ch in text.chars() {
        if !ch.is_alphabetic() {
            continue;
        }
        if ('\u{0400}'..='\u{04FF}').contains(&ch) {
            cyrillic += 1;
        } else if ch.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    if cyrillic > 0 && cyrillic >= latin {
        Some("ru")
    } else if latin > 0 {
        Some("en")
    } else {
        None
    }
}

/// Translate the selected text: local MT first when a source language is
/// known (configured or guessed by script), then the configured LLM.
pub(crate) fn translate_selected_text(
    text: &str,
    settings: &crate::settings::Settings,
) -> Option<String> {
    let source_text = text.trim();
    if source_text.is_empty() {
        return None;
    }
    let target = settings
        .translate_to
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "en".into());
    let configured = settings
        .translate_from
        .clone()
        .filter(|value| !value.trim().is_empty() && !value.eq_ignore_ascii_case("auto"));
    let source = configured.or_else(|| guess_source_language(source_text).map(str::to_string));
    if let Some(source) = source.as_deref() {
        if let Some(translated) = crate::translation_mt::translate(source_text, source, &target) {
            log::info!("translate selection: local MT {source} -> {target}");
            return Some(translated);
        }
    }
    match crate::assistant::transform(source_text, "translate", &target, 0, settings) {
        Ok(reply) if !reply.trim().is_empty() => Some(reply.trim().to_string()),
        Ok(_) => None,
        Err(e) => {
            log::warn!("translate selection: {e}");
            None
        }
    }
}

fn handle_main_worker(
    app: &tauri::AppHandle,
    pressed: bool,
    at: Instant,
    force_postprocess: bool,
    force_translate: bool,
    command: bool,
    edit: bool,
) {
    // Copying the selection takes up to a second; do it before the hotkey
    // lock so Escape, the watchdog and the CLI are never serialized behind it.
    let selection = if pressed && edit {
        match crate::paste::copy_selection() {
            Ok(text) => Some(text),
            Err(e) => {
                log::info!("edit: no selection to edit: {e}");
                let msg = crate::overlay::localized_message(
                    app,
                    "Выделите текст для голосовой правки",
                    "Select some text to edit by voice",
                );
                crate::overlay::set_state(app, "error", Some(0), Some(&msg));
                return;
            }
        }
    } else {
        None
    };
    let hm = app.state::<HotkeyManager>();
    let mode = match hm.inner.lock() {
        Ok(inner) => inner.cfg.mode,
        Err(_) => return,
    };
    match mode {
        HotkeyMode::PushToTalk => {
            if pressed {
                if let Ok(mut inner) = hm.inner.lock() {
                    begin(
                        app,
                        &mut inner,
                        force_postprocess,
                        force_translate,
                        command,
                        edit,
                        selection.clone(),
                    );
                }
            } else {
                end(app, &hm, EndMode::Finish);
            }
        }
        HotkeyMode::Toggle => {
            if pressed {
                let mut start_now = false;
                let mut end_now = false;
                if let Ok(mut inner) = hm.inner.lock() {
                    if inner.recording {
                        if force_postprocess {
                            inner.force_postprocess = true;
                        }
                        if force_translate {
                            inner.force_translate = true;
                        }
                        if command {
                            inner.command = true;
                        }
                        end_now = true;
                    } else {
                        start_now = true;
                    }
                }
                if end_now {
                    end(app, &hm, EndMode::Finish);
                } else if start_now {
                    if let Ok(mut inner) = hm.inner.lock() {
                        if !inner.recording {
                            begin(
                                app,
                                &mut inner,
                                force_postprocess,
                                force_translate,
                                command,
                                edit,
                                selection.clone(),
                            );
                        }
                    }
                }
            }
        }
        HotkeyMode::HoldOrToggle => {
            if pressed {
                let mut start_now = false;
                let mut end_now = false;
                if let Ok(mut inner) = hm.inner.lock() {
                    if inner.recording {
                        // Second quick tap while recording: toggle off.
                        if force_postprocess {
                            inner.force_postprocess = true;
                        }
                        if force_translate {
                            inner.force_translate = true;
                        }
                        if command {
                            inner.command = true;
                        }
                        end_now = true;
                    } else {
                        // The OS time of the press, so the hold measured on
                        // release excludes the capture start below (#659).
                        inner.press_at = Some(at);
                        start_now = true;
                    }
                }
                if end_now {
                    end_at(app, &hm, EndMode::Finish, Some(at));
                    if let Ok(mut inner) = hm.inner.lock() {
                        inner.press_at = None;
                    }
                } else if start_now {
                    if let Ok(mut inner) = hm.inner.lock() {
                        if !inner.recording {
                            begin(
                                app,
                                &mut inner,
                                force_postprocess,
                                force_translate,
                                command,
                                edit,
                                selection.clone(),
                            );
                        } else {
                            inner.press_at = None;
                        }
                    }
                }
            } else {
                // Release after a hold: that was push-to-talk, stop.
                // Release after a quick tap: keep recording (toggle stays on).
                let mut end_now = false;
                if let Ok(mut inner) = hm.inner.lock() {
                    if inner.recording {
                        let held = held_ms(inner.press_at, at);
                        if held >= inner.cfg.hold_threshold_ms {
                            end_now = true;
                        } else {
                            inner.press_at = None;
                        }
                    } else {
                        inner.press_at = None;
                    }
                }
                if end_now {
                    end_at(app, &hm, EndMode::Finish, Some(at));
                    if let Ok(mut inner) = hm.inner.lock() {
                        inner.press_at = None;
                    }
                }
            }
        }
    }
}

/// How long the user physically held the key: from the OS report of the
/// press to the OS report of the release. The dispatcher may reach the press
/// long after it happened, and starting the capture may take longer than the
/// hold threshold; neither delay is part of the hold. Without a recorded
/// press the release ends the session, as before.
/// Duration of a session end: the physical press-to-release span when the
/// release event carries the OS time, up to now for timer- and cancel-driven
/// ends, zero without a recorded press (#659).
fn session_held(press_at: Option<Instant>, released_at: Option<Instant>) -> u64 {
    match press_at {
        Some(press) => held_ms(Some(press), released_at.unwrap_or_else(Instant::now)),
        None => 0,
    }
}

fn held_ms(press_at: Option<Instant>, released_at: Instant) -> u64 {
    press_at
        .map(|pressed| released_at.saturating_duration_since(pressed).as_millis() as u64)
        .unwrap_or(u64::MAX)
}

/// Auto-stop is a dictation aid: only microphone sessions may end on a
/// pause. System audio (a meeting, a video) stays silent for long stretches
/// on purpose and must keep running until the user stops it.
fn auto_stop_for(source: vd_core::audio::Source, configured: Option<u32>) -> u32 {
    if source == vd_core::audio::Source::Mic {
        configured.unwrap_or(5_000).min(30_000)
    } else {
        0
    }
}

fn begin(
    app: &tauri::AppHandle,
    inner: &mut HotkeyInner,
    force_postprocess: bool,
    force_translate: bool,
    command: bool,
    edit: bool,
    selection: Option<String>,
) {
    if inner.recording {
        return;
    }
    let Some(_start_guard) = crate::audio_manager::try_begin_session_start() else {
        log::info!("session start skipped: another capture start is in progress");
        return;
    };
    // Starting dictation cancels a pending auto-meeting countdown (#422).
    crate::meeting::dictation_started(app);
    let start_mode = if crate::settings::load(app)
        .streaming_dictation
        .unwrap_or(false)
    {
        "streaming"
    } else {
        "dictation"
    };
    if let Err(error) = crate::mode_setup::prepare(app, start_mode) {
        log::info!("mode setup before {start_mode}: {error}");
    }
    if let Err(block) = crate::setup::dictation_preflight(app) {
        crate::setup::report_blocked(app, &block);
        return;
    }
    if crate::meeting::is_active(app) {
        let msg = crate::overlay::localized_message(
            app,
            "Идёт встреча — остановите запись в разделе «Встречи»",
            "Meeting recording is active — stop it in Meetings",
        );
        crate::overlay::set_state(app, "error", None, Some(&msg));
        return;
    }
    if crate::mic_take::is_active() {
        let msg = crate::overlay::localized_message(
            app,
            "Идёт запись слова — закончите мастер в разделе «Словарь»",
            "A word take is recording — finish the wizard in Vocabulary",
        );
        crate::overlay::set_state(app, "error", None, Some(&msg));
        return;
    }
    if crate::live_editor::is_active(app) {
        let msg = crate::overlay::localized_message(
            app,
            "Живой редактор открыт — вставьте или отмените черновик",
            "Live editor is open — insert or cancel the draft",
        );
        crate::overlay::set_state(app, "error", None, Some(&msg));
        return;
    }
    if crate::streaming::has_active_thread() {
        let msg = crate::overlay::localized_message(
            app,
            "Предыдущая диктовка ещё завершается — подождите",
            "Previous dictation is still finishing — please wait",
        );
        crate::overlay::set_state(app, "error", None, Some(&msg));
        return;
    }
    // Passive learning compares the previous insertion with the field it
    // landed in. Focus is still there at the moment the hotkey is pressed,
    // and the comparison must not delay the recording.
    {
        let handle = app.clone();
        std::thread::spawn(move || crate::corrections::harvest(&handle));
    }
    if edit {
        let copied = match selection {
            Some(text) => Ok(text),
            None => crate::paste::copy_selection(),
        };
        match copied {
            Ok(text) => {
                inner.edit = true;
                inner.edit_selection = Some(text);
            }
            Err(e) => {
                log::info!("edit: no selection to edit: {e}");
                let msg = crate::overlay::localized_message(
                    app,
                    "Выделите текст для голосовой правки",
                    "Select some text to edit by voice",
                );
                crate::overlay::set_state(app, "error", Some(0), Some(&msg));
                return;
            }
        }
    } else {
        inner.edit = false;
        inner.edit_selection = None;
    }
    inner.session += 1;
    inner.force_postprocess = force_postprocess;
    inner.force_translate = force_translate;
    inner.command = command;
    // Honor persisted audio preferences (device/channel) from settings.
    let settings = crate::settings::load(app);
    let mut cfg = CaptureConfig::default();
    cfg.source = match settings.source.as_deref() {
        Some("system") => vd_core::audio::Source::System,
        _ => vd_core::audio::Source::Mic,
    };
    cfg.device = settings.mic_device.clone();
    // Keeps the first word when the input stream was already open.
    cfg.pre_roll_ms = settings.pre_roll_ms_value();
    cfg.input_gain = settings.input_gain.unwrap_or(1.0);
    cfg.always_on = settings.always_on_microphone.unwrap_or(false);
    cfg.lazy_close_secs = if settings.lazy_stream_close.unwrap_or(true) {
        30
    } else {
        0
    };
    cfg.tail_ms = 200 + settings.extra_recording_buffer_ms.unwrap_or(0).min(2_000);
    cfg.auto_stop_silence_ms = auto_stop_for(cfg.source, settings.auto_stop_silence_ms);
    cfg.vad_margin_db = match settings.vad_sensitivity.as_deref() {
        Some("low") => 12.0,
        Some("high") => 5.0,
        _ => 8.0,
    };
    if let Some(ch) = settings.channel.as_deref() {
        cfg.channel = match ch {
            "Left" => vd_core::audio::ChannelSelection::Left,
            "Right" => vd_core::audio::ChannelSelection::Right,
            "Mix" => vd_core::audio::ChannelSelection::Mix,
            other => vd_core::audio::ChannelSelection::Index(other.parse().unwrap_or(0)),
        };
    }
    log::info!(
        "session start: mode={:?} source={:?} device={:?}",
        inner.cfg.mode,
        cfg.source,
        cfg.device
    );
    // Capture the insertion target before the island is shown; showing the
    // overlay may briefly change the foreground window on Windows.
    let target_window = crate::paste::foreground_window();
    inner.target_window = target_window;
    inner.target_exe = crate::app_modes::target_exe(target_window);
    inner.streaming = false;
    let is_mic = cfg.source == vd_core::audio::Source::Mic;
    let private = crate::app_modes::is_private_app(&settings, &inner.target_exe);
    let am = app.state::<AudioManager>();
    inner.source = match cfg.source {
        vd_core::audio::Source::System => "system",
        vd_core::audio::Source::Mic => "mic",
    }
    .to_string();
    match start_capture(app, &am, cfg, private) {
        Ok(_) => {
            inner.recording = true;
            // Cue before muting so the start sound stays audible (#136).
            if settings.audio_feedback.unwrap_or(false) {
                crate::audio_cue::play(app, true);
            }
            if is_mic && settings.mute_while_recording.unwrap_or(false) {
                if let Ok(mut audio) = am.inner.lock() {
                    audio.muted = crate::audio_mute::set_mute(true);
                    if let Some(previous) = audio.muted {
                        crate::audio_mute::persist_previous(previous);
                        log::info!("audio output muted for recording");
                    }
                }
            }
            if is_mic {
                let duck = settings.duck_volume.unwrap_or(100).min(100);
                if duck < 100 {
                    if let Ok(mut audio) = am.inner.lock() {
                        audio.duck_prev = crate::audio_mute::set_volume(duck as f32 / 100.0);
                        if let Some(previous) = audio.duck_prev {
                            crate::audio_mute::persist_previous_volume(previous);
                            log::info!("audio output ducked to {duck}% for recording");
                        }
                    }
                }
            }
            // Warm the built-in cleanup model while the user speaks so
            // post-processing does not wait for the server on release.
            if settings.ai_polish_enabled()
                && settings.cleanup_warmup_enabled()
                && settings.postprocess_provider.as_deref() == Some("voicedeck-local")
            {
                crate::local_llm::warm_start(app);
            }
            let stream_ok = settings.streaming_dictation.unwrap_or(false)
                && !settings.copy_only.unwrap_or(false)
                && !command;
            log::info!("streaming setting: {stream_ok}");
            if stream_ok {
                match crate::streaming::start(app, target_window, &inner.target_exe, inner.session)
                {
                    Ok(()) => inner.streaming = true,
                    Err(e) => log::warn!("streaming dictation unavailable: {e}"),
                }
            }
            register_session_cancel(app, inner);
        }
        Err(e) => {
            log::error!("hotkey capture start failed: {e}");
            crate::notices::publish(
                app,
                "capture.failed",
                "error",
                &e,
                serde_json::json!({}),
                10_000,
            );
            let _ = app.emit("capture-error", e);
        }
    }
}

fn finish_streaming_state(app: &tauri::AppHandle, inner: &mut HotkeyInner, session: u64) -> bool {
    if inner.session != session || !(inner.streaming || inner.recording) {
        return false;
    }
    inner.recording = false;
    inner.streaming = false;
    inner.force_postprocess = false;
    inner.force_translate = false;
    inner.command = false;
    inner.edit = false;
    inner.edit_selection = None;
    release_cancel(app, inner);
    crate::audio_mute::restore(app);
    let _ = app.emit("capture-state", "idle");
    log::info!("streaming session finished from worker thread");
    true
}

/// Clear the live-session state when the streaming thread itself ends the
/// session (end word, #348). Called from that thread, not from the hotkey
/// dispatcher, so it must not join the streaming session.
///
/// The hotkey dispatcher holds `inner` while it joins this thread, so a
/// blocking lock here can deadlock. Try the lock once and defer cleanup to
/// a detached helper if the dispatcher is unwinding the session. The session
/// id check keeps a stale worker from clearing a newer session.
pub(crate) fn finish_streaming_from_worker(app: &tauri::AppHandle, session: u64) {
    let hm = app.state::<HotkeyManager>();
    if let Ok(mut inner) = hm.inner.try_lock() {
        finish_streaming_state(app, &mut inner, session);
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(25));
            let hm = app.state::<HotkeyManager>();
            if let Ok(mut inner) = hm.inner.try_lock() {
                finish_streaming_state(&app, &mut inner, session);
                return;
            };
        }
    });
}

/// Re-register the session-scoped cancel key after a shortcut swap (the
/// full re-registration releases it along with everything else). A no-op
/// while no session is recording.
fn restore_session_cancel(app: &tauri::AppHandle) {
    let hm = app.state::<HotkeyManager>();
    let inner = hm.inner.lock();
    if let Ok(mut inner) = inner {
        if inner.cancel_active {
            inner.cancel_active = false;
            register_session_cancel(app, &mut inner);
        }
    }
}

/// Apply the configured cancel policy to a cancel-shortcut press (#380).
/// Instant triggers on the first press; double requires two presses inside
/// `CANCEL_DOUBLE_WINDOW_MS`; off leaves the shortcut alone.
fn trigger_cancel_from_shortcut(app: &tauri::AppHandle, mode: CancelMode) {
    match mode {
        CancelMode::Off => {}
        CancelMode::Instant => enqueue(
            app,
            HotkeyEvent::Cancel {
                reason: "cancel",
                mode: mode.as_str(),
                session: None,
            },
        ),
        CancelMode::Double => {
            let now = cancel_clock_ms();
            let last = LAST_CANCEL_MS.load(Ordering::Relaxed);
            let (action, next) = cancel_press(mode, last, now, CANCEL_DOUBLE_WINDOW_MS);
            LAST_CANCEL_MS.store(next, Ordering::Relaxed);
            match action {
                CancelAction::Trigger => enqueue(
                    app,
                    HotkeyEvent::Cancel {
                        reason: "cancel",
                        mode: mode.as_str(),
                        session: None,
                    },
                ),
                CancelAction::Armed => {
                    let msg = crate::overlay::localized_message(
                        app,
                        "Нажмите отмену ещё раз, чтобы отменить диктовку",
                        "Press cancel again to discard the dictation",
                    );
                    crate::notices::publish(
                        app,
                        "dictation.cancel_armed",
                        "info",
                        &msg,
                        serde_json::json!({ "mode": mode.as_str() }),
                        1_500,
                    );
                }
                CancelAction::Ignore => {}
            }
        }
    }
}

/// Register the session-scoped cancel key (Escape by default). Only while
/// recording, so Escape keeps working system-wide outside sessions.
fn register_session_cancel(app: &tauri::AppHandle, inner: &mut HotkeyInner) {
    if inner.cancel_active {
        return;
    }
    let mode = CancelMode::parse(&inner.cfg.cancel_mode).unwrap_or_default();
    if mode == CancelMode::Off {
        return;
    }
    #[cfg(target_os = "linux")]
    if crate::wayland::is_wayland() {
        // Escape is bound through the portal's "cancel" action on Wayland.
        return;
    }
    let cancel: Shortcut = inner
        .cfg
        .cancel
        .parse()
        .unwrap_or_else(|_| "escape".parse().unwrap());
    let started = app.global_shortcut().on_shortcut(cancel, |app, _s, ev| {
        if ev.state() == ShortcutState::Pressed {
            // The UI labels Escape as cancel: discard the clip and
            // do not transcribe/paste it. Queue it so the main
            // thread never waits on the hotkey state lock.
            trigger_cancel_from_shortcut(app, current_cancel_mode());
        }
    });
    if started.is_ok() {
        inner.cancel_active = true;
        LAST_CANCEL_MS.store(0, Ordering::Relaxed);
    }
}

/// The shortcut roles whose combination changed between two configurations.
/// An empty list means the registrations are untouched (a pure mode change)
/// and must not be re-registered at all.
fn changed_shortcut_roles(old: &HotkeyConfig, new: &HotkeyConfig) -> Vec<&'static str> {
    let roles = [
        ("transcribe", old.transcribe.trim(), new.transcribe.trim()),
        (
            "postprocess",
            old.postprocess.trim(),
            new.postprocess.trim(),
        ),
        ("translate", old.translate.trim(), new.translate.trim()),
        ("command", old.command.trim(), new.command.trim()),
        ("paste_last", old.paste_last.trim(), new.paste_last.trim()),
        ("search", old.search.trim(), new.search.trim()),
        ("pause", old.pause.trim(), new.pause.trim()),
        ("edit", old.edit.trim(), new.edit.trim()),
        ("undo", old.undo.trim(), new.undo.trim()),
        (
            "translate_selection",
            old.translate_selection.trim(),
            new.translate_selection.trim(),
        ),
        (
            "live_captions",
            old.live_captions.trim(),
            new.live_captions.trim(),
        ),
    ];
    roles
        .iter()
        .filter(|(_, a, b)| a != b)
        .map(|(role, _, _)| *role)
        .collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum EndMode {
    Finish,
    Cancel {
        reason: &'static str,
        mode: &'static str,
    },
}

impl EndMode {
    fn is_cancel(self) -> bool {
        matches!(self, Self::Cancel { .. })
    }
}

#[derive(Clone)]
struct CancelInfo {
    reason: &'static str,
    mode: &'static str,
    duration_ms: u64,
    target_exe: String,
    source: String,
}

/// Cancel reason of a dictation discarded because nothing like speech was
/// heard (`discard_silent_session`).
const SILENT_DISCARD: &str = "silence";

/// Whether a cancel ended a dictation that never contained speech. Such a
/// dictation is not a cancelled one: it is not written to History, and the
/// user hears why nothing happened (#663).
fn is_silent_discard(reason: &str) -> bool {
    reason == SILENT_DISCARD
}

fn finish_cancelled(app: &tauri::AppHandle, info: CancelInfo) {
    crate::notices::dismiss_code(app, "dictation.cancel_armed");
    if is_silent_discard(info.reason) {
        let msg = crate::overlay::localized_message(
            app,
            "Речь не распознана — запись сброшена",
            "No speech detected — the recording was discarded",
        );
        crate::notices::publish(
            app,
            "dictation.discarded",
            "info",
            &msg,
            serde_json::json!({
                "reason": info.reason,
                "duration_ms": info.duration_ms,
            }),
            2_500,
        );
        return;
    }
    let msg = crate::overlay::localized_message(app, "Диктовка отменена", "Dictation cancelled");
    crate::notices::publish(
        app,
        "dictation.cancelled",
        "info",
        &msg,
        serde_json::json!({
            "reason": info.reason,
            "mode": info.mode,
            "duration_ms": info.duration_ms,
        }),
        2_500,
    );
    let settings = crate::settings::load(app);
    if !settings.save_history_enabled()
        || crate::app_modes::is_private_app(&settings, &info.target_exe)
    {
        return;
    }
    let model = settings.active_model.clone().unwrap_or_default();
    match crate::history::record_dictation_cancelled(
        app,
        &info.source,
        &model,
        info.duration_ms,
        info.reason,
        info.mode,
    ) {
        Ok(_) => {
            let _ = app.emit("history-updated", ());
            log::info!(
                "cancelled dictation recorded: reason={} mode={} source={}",
                info.reason,
                info.mode,
                info.source
            );
        }
        Err(e) => log::warn!("cancelled dictation history entry failed: {e}"),
    }
}

fn release_cancel(app: &tauri::AppHandle, inner: &mut HotkeyInner) {
    #[cfg(target_os = "linux")]
    if crate::wayland::is_wayland() {
        inner.cancel_active = false;
        return;
    }
    if inner.cancel_active {
        let cancel: Shortcut = inner
            .cfg
            .cancel
            .parse()
            .unwrap_or_else(|_| "escape".parse().unwrap());
        let _ = app.global_shortcut().unregister(cancel);
        inner.cancel_active = false;
    }
}

fn end(app: &tauri::AppHandle, hm: &HotkeyManager, mode: EndMode) {
    end_at(app, hm, mode, None);
}

/// End the session with the OS time of the release that caused it, so the
/// recorded hold is the physical press-to-release span (#659).
fn end_at(app: &tauri::AppHandle, hm: &HotkeyManager, mode: EndMode, released_at: Option<Instant>) {
    end_with_reason(app, hm, mode, "hotkey", None, released_at);
}

/// Cancel a live-editor recording from the preview window. Going through the
/// normal streaming cancel plan releases audio mute, the cancel shortcut and
/// the recording flags that the hotkey transaction owns while recording.
pub(crate) fn cancel_live_editor_session(app: &tauri::AppHandle) {
    let hm = app.state::<HotkeyManager>();
    end_with_reason(
        app,
        &hm,
        EndMode::Cancel {
            reason: "cancel",
            mode: "live_editor",
        },
        "cancel",
        None,
        None,
    );
    // If the stop key was already released, `end_with_reason` had no active
    // recording to cancel; still wake the editor/streaming thread.
    crate::streaming::cancel(app);
}

struct CaptureEnd {
    held: u64,
    cfg_mode: HotkeyMode,
    force_postprocess: bool,
    force_translate: bool,
    command: bool,
    edit_selection: Option<String>,
    target_window: isize,
    target_exe: String,
    cancel: Option<CancelInfo>,
}

enum EndPlan {
    Streaming {
        held: u64,
        cancel: Option<CancelInfo>,
    },
    Capture(CaptureEnd),
}

/// End the active session. `bound` is the session a timer armed the event
/// for (`finish_from_limit`, `discard_silent_session`): once that session is
/// over the event is a no-op and a newer session keeps running. `None` is a
/// stop or cancel by the user and ends whatever is active.
fn end_with_reason(
    app: &tauri::AppHandle,
    hm: &HotkeyManager,
    mode: EndMode,
    reason: &'static str,
    bound: Option<u64>,
    released_at: Option<Instant>,
) {
    // Transition the session under the lock, then release it before any slow
    // audio stop / worker join / mute restore work. Status heartbeats and the
    // loopback API no longer wait for a dying streaming worker.
    let plan = {
        let Ok(mut inner) = hm.inner.lock() else {
            return;
        };
        if let Some(expected) = bound {
            if !stop_applies(
                Some(expected),
                inner.session,
                inner.recording || inner.streaming,
            ) {
                log::info!(
                    "hotkey: event for session {expected} arrived late; session {} is running",
                    inner.session
                );
                return;
            }
        }
        if !inner.recording {
            release_cancel(app, &mut inner);
            if mode.is_cancel() {
                crate::overlay::set_state(app, "hidden", None, None);
            }
            return;
        }
        let held = session_held(inner.press_at, released_at);
        let cancel = match mode {
            EndMode::Cancel { reason, mode } => Some(CancelInfo {
                reason,
                mode,
                duration_ms: held,
                target_exe: inner.target_exe.clone(),
                source: inner.source.clone(),
            }),
            EndMode::Finish => None,
        };
        if mode.is_cancel() {
            crate::local_llm::cancel_warm_start(app);
        }
        if inner.streaming {
            inner.recording = false;
            inner.streaming = false;
            inner.force_postprocess = false;
            inner.force_translate = false;
            inner.command = false;
            inner.edit = false;
            inner.edit_selection = None;
            release_cancel(app, &mut inner);
            EndPlan::Streaming { held, cancel }
        } else {
            let plan = CaptureEnd {
                held,
                cfg_mode: inner.cfg.mode,
                force_postprocess: inner.force_postprocess,
                force_translate: inner.force_translate,
                command: inner.command,
                edit_selection: inner.edit_selection.take(),
                target_window: inner.target_window,
                target_exe: inner.target_exe.clone(),
                cancel,
            };
            inner.recording = false;
            inner.force_postprocess = false;
            inner.force_translate = false;
            inner.command = false;
            inner.edit = false;
            release_cancel(app, &mut inner);
            EndPlan::Capture(plan)
        }
    };
    let am = app.state::<AudioManager>();
    match plan {
        EndPlan::Streaming { held, cancel } => {
            log::info!("streaming session end: {:?} held={}ms", mode, held);
            if mode.is_cancel() {
                crate::streaming::cancel(app);
            } else {
                crate::streaming::stop_with_reason(app, reason);
            }
            // The stream thread may have aborted before closing capture. Always
            // close the audio session and dismiss a stuck island in that case.
            let stored = if mode.is_cancel() {
                crate::audio_manager::cancel_capture(app, &am).unwrap_or(0)
            } else {
                crate::audio_manager::stop_capture(app, &am).unwrap_or(0)
            };
            if mode.is_cancel() || stored > 0 {
                crate::overlay::set_state(app, "hidden", None, None);
            }
            crate::audio_mute::restore(app);
            if crate::settings::load(app).audio_feedback.unwrap_or(false) {
                crate::audio_cue::play(app, false);
            }
            if let Some(info) = cancel {
                finish_cancelled(app, info);
            }
        }
        EndPlan::Capture(cap) => {
            let res = match mode {
                EndMode::Finish => stop_capture(app, &am),
                EndMode::Cancel { .. } => cancel_capture(app, &am),
            };
            match &res {
                Ok(stored) => log::info!(
                    "session end: {:?} mode={:?} held={}ms clip={} samples ({:.2}s)",
                    mode,
                    format!("{:?}", cap.cfg_mode),
                    cap.held,
                    stored,
                    *stored as f32 / 16_000.0
                ),
                Err(e) => log::error!("hotkey capture stop failed: {e}"),
            }
            // Unmute before the stop cue so it is audible (#136).
            crate::audio_mute::restore(app);
            if res.is_ok() && crate::settings::load(app).audio_feedback.unwrap_or(false) {
                crate::audio_cue::play(app, false);
            }
            if mode.is_cancel() {
                if let Some(info) = cap.cancel {
                    finish_cancelled(app, info);
                }
                return;
            }
            crate::overlay::set_state(app, "transcribing", None, None);
            let _ = app.emit("capture-state", "transcribing");
            // Fire-and-forget: transcribe the finished clip if a model is loaded.
            let app2 = app.clone();
            let processing = begin_dictation_processing();
            std::thread::spawn(move || {
                let _processing = processing;
                // The island already says "transcribing": a panic in this
                // thread must surface as an error instead of leaving it there.
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    crate::engine_manager::transcribe_last_core(
                        &app2,
                        cap.force_postprocess,
                        cap.force_translate,
                        cap.command,
                        cap.target_window,
                        &cap.target_exe,
                        cap.edit_selection,
                        reason,
                    )
                }));
                match outcome {
                    Ok(Ok(_text)) => {}
                    Ok(Err(e)) => {
                        log::info!("auto-transcribe skipped: {e}");
                        let shown = crate::overlay::localized_error(&app2, &e);
                        crate::overlay::set_state(&app2, "error", None, Some(&shown));
                    }
                    Err(_) => {
                        log::error!("transcription thread panicked; the clip was not inserted");
                        let msg = crate::overlay::localized_message(
                            &app2,
                            "Распознавание не удалось — повторите диктовку",
                            "Transcription failed — please dictate again",
                        );
                        crate::overlay::set_state(&app2, "error", None, Some(&msg));
                        crate::notices::publish(
                            &app2,
                            "transcribe.panic",
                            "error",
                            &msg,
                            serde_json::json!({ "operation": "dictation" }),
                            15_000,
                        );
                    }
                }
            });
        }
    }
}

/// Single keys without modifiers are accepted only when they cannot steal
/// ordinary typing (#401: USB pedals emulating F9, F12, Scroll Lock, Caps
/// Lock). Bare Space and Escape are kept: they are existing dictation and
/// cancel bindings.
fn is_safe_single_key(key: &str) -> bool {
    let key = key.trim().to_ascii_lowercase();
    if matches!(key.as_str(), "escape" | "space") {
        return true;
    }
    if key == "fn" {
        return cfg!(target_os = "macos");
    }
    if let Some(num) = key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        return (1..=24).contains(&num) && key == format!("f{num}");
    }
    matches!(
        key.as_str(),
        "capslock" | "scrolllock" | "numlock" | "pause" | "printscreen"
    )
}

/// Parse and validate one shortcut string before it reaches the live
/// registration. A single key without a modifier must be a non-typing key,
/// otherwise a stray letter or digit would become a global shortcut.
pub(crate) fn validate_shortcut(role: &str, combo: &str) -> Result<(), String> {
    let trimmed = combo.trim();
    if trimmed.is_empty() {
        return Err(format!("{role} hotkey is empty"));
    }
    // Fn sends only flagsChanged events on macOS, so it is handled by the
    // macOS event tap rather than the global-shortcut parser (#574).
    if trimmed.eq_ignore_ascii_case("fn") {
        if !cfg!(target_os = "macos") {
            return Err(format!("{role} hotkey 'fn' is only available on macOS"));
        }
        if role != "transcribe" {
            return Err(format!(
                "{role} hotkey cannot use Fn; only dictation supports Fn"
            ));
        }
        return Ok(());
    }
    if let Some(_side) = crate::side_hotkey::parse_side(trimmed)
        .map_err(|e| format!("invalid {role} hotkey '{trimmed}': {e}"))?
    {
        let generic = crate::side_hotkey::to_generic(trimmed);
        let _: Shortcut = generic
            .parse()
            .map_err(|e| format!("invalid {role} hotkey '{trimmed}': {e}"))?;
        return Ok(());
    }
    let _: Shortcut = trimmed
        .parse()
        .map_err(|e| format!("invalid {role} hotkey '{trimmed}': {e}"))?;
    if !trimmed.contains('+') && !is_safe_single_key(trimmed) {
        return Err(format!(
            "{role} hotkey '{trimmed}' needs a modifier; single keys are limited to F1-F24, Caps Lock, Scroll Lock, Num Lock, Pause, Print Screen, Esc and Space"
        ));
    }
    Ok(())
}

#[tauri::command]
pub fn get_hotkey_config(app: tauri::AppHandle) -> HotkeyConfig {
    let hm = app.state::<HotkeyManager>();
    if !hm.initialized.load(Ordering::Acquire) {
        // The Studio frontend can query before setup reaches hotkey init;
        // reading the saved file prevents a false "defaults" UI (#hotkey-init).
        return load_cfg(&app);
    }
    hm.inner.lock().map(|g| g.cfg.clone()).unwrap_or_default()
}

#[tauri::command]
pub fn set_hotkey_config(
    app: tauri::AppHandle,
    window: tauri::Window,
    config: HotkeyConfig,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let cancel_mode = CancelMode::parse(&config.cancel_mode)
        .ok_or_else(|| format!("invalid cancel mode '{}'", config.cancel_mode))?;
    let mut config = config;
    config.cancel_mode = cancel_mode.as_str().to_string();
    // Validate every shortcut before touching the live registration.
    validate_shortcut("transcribe", &config.transcribe)?;
    validate_shortcut("cancel", &config.cancel)?;
    validate_unique_hotkeys(&config)?;
    for (role, combo) in [
        ("post-process", &config.postprocess),
        ("translate", &config.translate),
        ("edit", &config.edit),
        ("undo", &config.undo),
        ("translate-selection", &config.translate_selection),
        ("command", &config.command),
        ("paste-last", &config.paste_last),
        ("search", &config.search),
        ("pause", &config.pause),
        ("live-captions", &config.live_captions),
    ] {
        if !combo.trim().is_empty() {
            validate_shortcut(role, combo)?;
        }
    }

    let old = get_hotkey_config(app.clone());
    let old_cancel_mode = CancelMode::parse(&old.cancel_mode).unwrap_or_default();
    let cancel_changed =
        old.cancel.trim() != config.cancel.trim() || old_cancel_mode != cancel_mode;
    // Mode/threshold changes do not touch the registered shortcuts. Re-
    // registering unconditionally made a transient "already registered" error
    // (or a second instance) reject a simple mode switch.
    let changed = changed_shortcut_roles(&old, &config);
    // While a hotkey is being captured the shortcuts are suspended; the new
    // configuration is saved and the resume registers it.
    if !changed.is_empty() && !capture_suspended() {
        // One atomic swap: everything is released, then the new set is
        // registered, so no combination survives from a half-applied set.
        if let Err(e) = app.global_shortcut().unregister_all() {
            log::warn!("hotkey unregister failed: {e}");
        }
        if let Err(e) = register_main(&app, &config) {
            log::warn!("hotkey re-registration failed ({e}); restoring the previous set");
            // The failed try may have registered part of the new set; clear
            // everything before the rollback.
            if let Err(e) = app.global_shortcut().unregister_all() {
                log::warn!("hotkey unregister failed: {e}");
            }
            if let Err(rollback) = register_main(&app, &old) {
                log::error!("hotkey rollback failed: {rollback}");
                record_registration(&app, &Err(rollback));
            } else {
                record_registration(&app, &Ok(()));
            }
            // The rollback path loses the session-scoped cancel key just
            // like a successful swap; put it back here as well.
            restore_session_cancel(&app);
            return Err(e);
        }
        record_registration(&app, &Ok(()));
        // The user just chose these shortcuts: tell them right now which
        // optional ones another program occupies (#681).
        announce_registration_problems(&app, &config, &Ok::<(), String>(()), true);
        // A session that is recording right now lost its session-scoped
        // cancel key in the swap; put it back.
        restore_session_cancel(&app);
    }
    // A failed write means the old shortcuts come back at the next start:
    // the user must hear about it instead of thinking the change was saved (#687).
    save_cfg(&app, &config)?;
    set_cancel_mode(cancel_mode);
    let mouse_code = mouse_button_code(&config.mouse_button);
    #[cfg(target_os = "linux")]
    let portal_cfg = config.clone();
    if let Ok(mut inner) = app.state::<HotkeyManager>().inner.lock() {
        if cancel_changed {
            if inner.cancel_active {
                release_cancel(&app, &mut inner);
            }
            inner.cfg = config;
            if inner.recording || inner.streaming {
                register_session_cancel(&app, &mut inner);
            }
        } else {
            inner.cfg = config;
        }
    }
    #[cfg(target_os = "linux")]
    if cancel_changed && crate::wayland::is_wayland() && !capture_suspended() {
        crate::hotkey_portal::bind(&app, &portal_cfg);
    }
    apply_mouse_button(&app.state::<HotkeyManager>().mouse_button, mouse_code);
    Ok(())
}

/// Store the configured mouse button and hand it to the live mouse hook (#684):
/// a button chosen in the settings must work right after saving, not after a
/// restart.
fn apply_mouse_button(slot: &std::sync::atomic::AtomicU8, code: u8) {
    slot.store(code, Ordering::Relaxed);
    #[cfg(windows)]
    crate::mouse_hook::set_button(code);
}

#[cfg(test)]
mod rebind_tests {
    use super::{changed_shortcut_roles, HotkeyConfig};

    fn cfg(overrides: &[(&str, &str)]) -> HotkeyConfig {
        let mut cfg = HotkeyConfig::default();
        for &(field, value) in overrides {
            match field {
                "transcribe" => cfg.transcribe = value.to_string(),
                "postprocess" => cfg.postprocess = value.to_string(),
                "translate" => cfg.translate = value.to_string(),
                "command" => cfg.command = value.to_string(),
                "paste_last" => cfg.paste_last = value.to_string(),
                "search" => cfg.search = value.to_string(),
                "pause" => cfg.pause = value.to_string(),
                "edit" => cfg.edit = value.to_string(),
                "undo" => cfg.undo = value.to_string(),
                "translate_selection" => cfg.translate_selection = value.to_string(),
                "live_captions" => cfg.live_captions = value.to_string(),
                other => panic!("unknown field {other}"),
            }
        }
        cfg
    }

    #[test]
    fn capture_watchdog_only_resumes_the_same_capture() {
        assert!(super::capture_watchdog_due(5, 5, true));
        // A newer capture took over: the old watchdog must not resume it.
        assert!(!super::capture_watchdog_due(6, 5, true));
        // Already resumed.
        assert!(!super::capture_watchdog_due(5, 5, false));
    }

    #[test]
    fn default_hotkeys_are_unique_and_valid() {
        let defaults = HotkeyConfig::default();
        assert!(super::validate_unique_hotkeys(&defaults).is_ok());
        for role in super::HOTKEY_FIELDS {
            let combo = super::field_ref(&defaults, role);
            assert!(
                super::validate_shortcut(role, combo).is_ok(),
                "{role}: {combo}"
            );
        }
    }

    #[test]
    fn duplicate_shortcuts_are_rejected_and_sanitized() {
        let mut sample = cfg(&[]);
        sample.postprocess = "lalt+f1".into();
        sample.paste_last = "lalt+f1".into();
        assert!(super::validate_unique_hotkeys(&sample).is_err());
        // Generic and side forms overlap on the left key as well.
        sample.paste_last = "alt+f1".into();
        assert!(super::validate_unique_hotkeys(&sample).is_err());
        // Opposite sides are distinct chords and stay allowed.
        sample.paste_last = "ralt+f1".into();
        assert!(super::validate_unique_hotkeys(&sample).is_ok());
        // Sanitizing an old duplicate file keeps the first role and clears later one.
        let mut old = cfg(&[]);
        old.postprocess = "lalt+f1".into();
        old.paste_last = "lalt+f1".into();
        let cleared = super::sanitize_duplicate_hotkeys(&mut old);
        assert_eq!(cleared, vec!["paste_last"]);
        assert_eq!(old.postprocess, "lalt+f1");
        assert!(old.paste_last.is_empty());
        assert!(super::validate_unique_hotkeys(&old).is_ok());
    }

    #[test]
    fn a_changed_secondary_role_is_re_registered() {
        let old = cfg(&[]);
        let new = cfg(&[("translate", "ctrl+alt+y")]);
        assert_eq!(changed_shortcut_roles(&old, &new), vec!["translate"]);
    }

    #[test]
    fn a_pure_mode_change_touches_no_registration() {
        let mut old = cfg(&[]);
        let mut new = cfg(&[]);
        old.mode = super::HotkeyMode::Toggle;
        new.mode = super::HotkeyMode::HoldOrToggle;
        assert!(changed_shortcut_roles(&old, &new).is_empty());
        // Trimming only must not count as a change either.
        let mut spaced = cfg(&[]);
        spaced.transcribe = " ctrl+space ".into();
        assert!(changed_shortcut_roles(&cfg(&[]), &spaced).is_empty());
    }

    #[test]
    fn every_edited_role_is_listed() {
        let old = cfg(&[]);
        let new = cfg(&[
            ("transcribe", "ctrl+shift+1"),
            ("postprocess", "ctrl+shift+2"),
            ("command", "ctrl+shift+3"),
            ("paste_last", "ctrl+shift+4"),
            ("search", "ctrl+shift+5"),
            ("pause", "ctrl+shift+6"),
            ("edit", "ctrl+shift+7"),
            ("undo", "ctrl+shift+8"),
            ("translate_selection", "ctrl+shift+9"),
            ("live_captions", "ctrl+shift+0"),
        ]);
        let changed = changed_shortcut_roles(&old, &new);
        assert_eq!(changed.len(), 10, "{changed:?}");
        assert!(changed.contains(&"pause"));
        assert!(changed.contains(&"search"));
        assert!(changed.contains(&"command"));
        assert!(changed.contains(&"edit"));
        assert!(changed.contains(&"undo"));
        assert!(changed.contains(&"translate_selection"));
        assert!(changed.contains(&"live_captions"));
    }

    #[test]
    fn single_keys_are_accepted_only_on_pedal_and_cancel_keys() {
        for combo in [
            "f9",
            "F9",
            "f12",
            "f1",
            "f24",
            "scrolllock",
            "ScrollLock",
            "capslock",
            "numlock",
            "pause",
            "printscreen",
            "escape",
            "space",
            "ctrl+space",
            "shift+f9",
        ] {
            assert!(
                super::validate_shortcut("transcribe", combo).is_ok(),
                "expected '{combo}' to be accepted"
            );
        }
    }

    #[test]
    fn side_specific_modifiers_are_accepted_and_checked() {
        for combo in [
            "rctrl+space",
            "lctrl+space",
            "lshift+space",
            "rshift+f9",
            "altgr+k",
            "ralt+space",
            "lctrl+rshift+f9",
        ] {
            assert!(
                super::validate_shortcut("transcribe", combo).is_ok(),
                "expected '{combo}' to be accepted"
            );
        }
        for combo in [
            "rctrl",
            "rctrl+space+",
            "space+rctrl",
            "rctrl+a+b",
            "lctrl+rctrl+space",
            "altgr+",
        ] {
            assert!(
                super::validate_shortcut("transcribe", combo).is_err(),
                "expected '{combo}' to be rejected"
            );
        }
    }

    #[test]
    fn bare_typing_keys_are_rejected() {
        for combo in ["a", "1", "enter", "tab", "backspace", "f25", "ctrl+a+b"] {
            assert!(
                super::validate_shortcut("transcribe", combo).is_err(),
                "expected '{combo}' to be rejected"
            );
        }
        assert!(super::validate_shortcut("transcribe", "  ").is_err());
    }

    #[test]
    fn fn_is_only_a_dictation_key_on_macos() {
        let accepted = super::validate_shortcut("transcribe", "fn").is_ok();
        assert_eq!(accepted, cfg!(target_os = "macos"));
        assert_eq!(
            super::validate_shortcut("transcribe", "FN").is_ok(),
            cfg!(target_os = "macos")
        );
        // Fn is a flagsChanged-only key and cannot be bound to optional roles.
        assert!(super::validate_shortcut("translate", "fn").is_err());
        assert!(super::validate_shortcut("postprocess", "fn").is_err());
    }
}

#[cfg(test)]
mod translate_selection_tests {
    use super::{guess_source_language, translate_selected_text, HotkeyConfig};
    use crate::settings::Settings;

    #[test]
    fn source_language_is_guessed_by_script() {
        assert_eq!(guess_source_language("Привет, как дела?"), Some("ru"));
        assert_eq!(guess_source_language("Hello, how are you?"), Some("en"));
        // A Russian sentence with an English word stays Russian.
        assert_eq!(
            guess_source_language("Открой GitHub и посмотри пул-реквест"),
            Some("ru")
        );
        assert_eq!(guess_source_language("12345 !!!"), None);
        assert_eq!(guess_source_language(""), None);
    }

    #[test]
    fn empty_selection_has_no_translation() {
        let settings = Settings::default();
        assert_eq!(translate_selected_text("   ", &settings), None);
    }

    #[test]
    fn selection_result_mode_defaults_to_the_window() {
        let settings = Settings::default();
        assert_eq!(settings.translate_selection_mode_choice(), "window");
        let replace = Settings {
            translate_selection_mode: Some("replace".into()),
            ..Default::default()
        };
        assert_eq!(replace.translate_selection_mode_choice(), "replace");
        let unknown = Settings {
            translate_selection_mode: Some("other".into()),
            ..Default::default()
        };
        assert_eq!(unknown.translate_selection_mode_choice(), "window");
    }

    #[test]
    fn default_selection_hotkey_is_present_when_the_file_has_no_field() {
        let cfg: HotkeyConfig = serde_json::from_str(
            r#"{"transcribe":"ctrl+space","cancel":"escape","mode":"toggle","hold_threshold_ms":300}"#,
        )
        .expect("deserialize defaults");
        assert_eq!(
            cfg.translate_selection,
            HotkeyConfig::default().translate_selection
        );
        assert_eq!(cfg.translate_selection, "ctrl+alt+y");
        assert!(super::validate_shortcut("translate-selection", &cfg.translate_selection).is_ok());
    }
}

#[cfg(test)]
mod stop_tests {
    use super::{is_silent_discard, silence_discard_applies, stop_applies};

    #[test]
    fn a_stop_bound_to_a_session_dies_with_it() {
        // The watchdog armed a stop for session 3, but session 4 is running.
        assert!(!stop_applies(Some(3), 4, true));
        // Still the session it was armed for.
        assert!(stop_applies(Some(3), 3, true));
        // Nothing active any more.
        assert!(!stop_applies(Some(3), 3, false));
    }

    #[test]
    fn a_user_stop_applies_whenever_something_records() {
        assert!(stop_applies(None, 5, true));
        assert!(!stop_applies(None, 5, false));
    }

    #[test]
    fn a_timer_cancel_cannot_end_a_newer_session() {
        // The silence timer of session 9 is still in the queue when session
        // 10 starts: it must leave the new dictation alone, while a user's
        // cancel still ends whatever is active.
        assert!(!stop_applies(Some(9), 10, true));
        assert!(stop_applies(Some(10), 10, true));
        assert!(stop_applies(None, 10, true));
    }

    #[test]
    fn a_silence_discard_names_only_the_session_it_judged() {
        // The level thread judged session 9; by the time the discard runs,
        // session 10 is recording. Session 10 must not be cancelled.
        assert!(silence_discard_applies(9, Some(9)));
        assert!(!silence_discard_applies(9, Some(10)));
        assert!(!silence_discard_applies(9, None));
    }

    #[test]
    fn only_the_silence_discard_is_a_silent_discard() {
        // A capture failure and a user's cancel are recorded as cancelled
        // dictations; a recording without speech is not a dictation at all.
        assert!(is_silent_discard("silence"));
        for reason in ["cancel", "chord", "discard", "live_editor", ""] {
            assert!(!is_silent_discard(reason), "{reason}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{mouse_button_code, mouse_button_name};

    #[test]
    fn a_failed_resume_after_capture_restores_the_previous_hotkeys() {
        // #685: the capture-time save skips the swap, so a combination that
        // another program occupies fails on resume; the set registered
        // before the capture comes back instead of nothing.
        use super::{resume_with_rollback, HotkeyConfig};
        let old = HotkeyConfig {
            transcribe: "Ctrl+Alt+D".into(),
            ..Default::default()
        };
        let new = HotkeyConfig {
            transcribe: "Ctrl+Alt+F".into(),
            ..Default::default()
        };
        let mut tried: Vec<String> = Vec::new();
        let result = resume_with_rollback(
            |cfg| {
                tried.push(cfg.transcribe.clone());
                if cfg.transcribe == new.transcribe {
                    Err("already registered".into())
                } else {
                    Ok(())
                }
            },
            &new,
            Some(old.clone()),
        );
        assert_eq!(tried, vec![new.transcribe.clone(), old.transcribe.clone()]);
        assert_eq!(
            result.unwrap().map(|cfg| cfg.transcribe),
            Some(old.transcribe.clone()),
            "the previous set is the one restored"
        );
        // A new combination that registers needs no rollback.
        let mut tried = Vec::new();
        let ok = resume_with_rollback(
            |cfg| {
                tried.push(cfg.transcribe.clone());
                Ok(())
            },
            &new,
            Some(old.clone()),
        );
        assert!(ok.unwrap().is_none());
        assert_eq!(tried, vec![new.transcribe.clone()]);
        // Nothing was registered before the capture: the error stands.
        let failed = resume_with_rollback(|_| Err("occupied".into()), &new, None)
            .map(|restored| restored.map(|cfg| cfg.transcribe));
        assert_eq!(failed, Err("occupied".to_string()));
        // A rollback that also fails reports the rollback error.
        let double = resume_with_rollback(|_| Err("occupied".into()), &new, Some(old))
            .map(|restored| restored.map(|cfg| cfg.transcribe));
        assert_eq!(double, Err("occupied".to_string()));
    }

    #[test]
    fn a_saved_mouse_button_applies_to_the_live_hook() {
        // #684: the low-level mouse hook keeps its own copy of the button;
        // the save path and the startup share one setter that updates both.
        use super::apply_mouse_button;
        let slot = std::sync::atomic::AtomicU8::new(0);
        apply_mouse_button(&slot, 2);
        assert_eq!(slot.load(std::sync::atomic::Ordering::Relaxed), 2);
        #[cfg(windows)]
        assert_eq!(crate::mouse_hook::configured_code(), 2);
    }

    #[test]
    fn mouse_button_codes_roundtrip() {
        for name in ["x1", "x2", "middle"] {
            assert_eq!(mouse_button_name(mouse_button_code(name)), Some(name));
        }
        assert_eq!(mouse_button_code("none"), 0);
        assert_eq!(mouse_button_name(0), None);
    }
}

#[cfg(test)]
mod hold_tests {
    use super::{held_ms, session_held};
    use std::time::{Duration, Instant};

    #[test]
    fn a_tap_stays_a_tap_when_the_capture_start_is_slow() {
        // #659: the OS reported press and release 100 ms apart; the
        // dispatcher only reached the press two seconds later and starting
        // the capture took another 400 ms. The user held the key for 100 ms.
        let pressed = Instant::now();
        let released = pressed + Duration::from_millis(100);
        let handled = pressed + Duration::from_millis(2_400);
        assert_eq!(held_ms(Some(pressed), released), 100);
        assert!(handled.duration_since(pressed).as_millis() >= 2_400);
    }

    #[test]
    fn a_real_hold_is_measured_from_the_press() {
        let pressed = Instant::now();
        assert_eq!(
            held_ms(Some(pressed), pressed + Duration::from_millis(450)),
            450
        );
    }

    #[test]
    fn a_release_without_a_press_ends_the_session() {
        assert_eq!(held_ms(None, Instant::now()), u64::MAX);
    }

    #[test]
    fn the_logged_hold_uses_the_release_time_not_the_processing_time() {
        // #659: the session end is processed long after the release; the
        // recorded hold is the physical press-to-release span, and a
        // timer-driven end without a release event still records a duration.
        let pressed = Instant::now();
        let released = pressed + Duration::from_millis(500);
        assert_eq!(session_held(Some(pressed), Some(released)), 500);
        assert_eq!(session_held(None, Some(released)), 0);
        assert!(session_held(Some(pressed), None) < u64::MAX);
    }
}

#[cfg(test)]
mod auto_stop_tests {
    use super::auto_stop_for;
    use vd_core::audio::Source;

    #[test]
    fn auto_stop_applies_to_the_microphone_only() {
        assert_eq!(auto_stop_for(Source::Mic, None), 5_000);
        assert_eq!(auto_stop_for(Source::Mic, Some(12_000)), 12_000);
        assert_eq!(auto_stop_for(Source::Mic, Some(u32::MAX)), 30_000);
        assert_eq!(auto_stop_for(Source::System, None), 0);
        assert_eq!(auto_stop_for(Source::System, Some(5_000)), 0);
    }
}

#[cfg(test)]
mod cfg_file_tests {
    use super::{read_cfg, HotkeyConfig};

    fn temp_cfg(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("vd-hotkey-cfg-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join("hotkey.json")
    }

    #[test]
    fn a_damaged_file_is_kept_as_a_copy_and_reported() {
        let path = temp_cfg("damaged");
        std::fs::write(&path, "{\"transcribe\": \"ctrl+sp").expect("write damaged file");
        let (cfg, backup) = read_cfg(&path);
        assert_eq!(cfg.transcribe, HotkeyConfig::default().transcribe);
        let backup = backup.expect("a damaged file must be reported");
        assert!(backup.to_string_lossy().contains("json.corrupt-"));
        assert_eq!(
            std::fs::read_to_string(&backup).expect("backup exists"),
            "{\"transcribe\": \"ctrl+sp"
        );
        // Reported once: the damaged original is gone after the copy exists.
        assert!(!path.exists());
        let (_, again) = read_cfg(&path);
        assert!(again.is_none());
    }

    #[test]
    fn a_valid_file_keeps_its_bindings() {
        let path = temp_cfg("valid");
        let mut cfg = HotkeyConfig::default();
        cfg.transcribe = "f9".into();
        std::fs::write(&path, serde_json::to_string(&cfg).expect("json")).expect("write file");
        let (loaded, backup) = read_cfg(&path);
        assert_eq!(loaded.transcribe, "f9");
        assert!(backup.is_none());
        assert!(path.exists());
    }

    #[test]
    fn a_missing_file_means_defaults_without_a_report() {
        let path = temp_cfg("missing");
        let _ = std::fs::remove_file(&path);
        let (cfg, backup) = read_cfg(&path);
        assert_eq!(cfg.transcribe, HotkeyConfig::default().transcribe);
        assert!(backup.is_none());
    }
}

#[cfg(test)]
mod cancel_policy_tests {
    use super::{
        cancel_press, read_cfg, CancelAction, CancelMode, HotkeyConfig, CANCEL_DOUBLE_WINDOW_MS,
    };

    #[test]
    fn modes_parse_case_insensitively_and_keep_default_instant() {
        assert_eq!(CancelMode::parse("instant"), Some(CancelMode::Instant));
        assert_eq!(CancelMode::parse(" SINGLE "), Some(CancelMode::Instant));
        assert_eq!(CancelMode::parse("Double"), Some(CancelMode::Double));
        assert_eq!(CancelMode::parse("off"), Some(CancelMode::Off));
        assert_eq!(CancelMode::parse("sometimes"), None);
        assert_eq!(CancelMode::default().as_str(), "instant");
        assert_eq!(HotkeyConfig::default().cancel_mode, "instant");
    }

    #[test]
    fn legacy_hotkey_config_without_cancel_mode_defaults_to_instant() {
        let cfg: HotkeyConfig = serde_json::from_str(
            r#"{"transcribe":"ctrl+space","cancel":"escape","mode":"toggle","hold_threshold_ms":300}"#,
        )
        .expect("deserialize legacy config");
        assert_eq!(cfg.cancel_mode, "instant");
    }

    #[test]
    fn cancel_press_matrix() {
        assert_eq!(
            cancel_press(CancelMode::Instant, 0, 1000, 700),
            (CancelAction::Trigger, 0)
        );
        assert_eq!(
            cancel_press(CancelMode::Off, 0, 1000, 700),
            (CancelAction::Ignore, 0)
        );
        // First press arms, second inside the window triggers and clears.
        let (action, armed) = cancel_press(CancelMode::Double, 0, 1000, CANCEL_DOUBLE_WINDOW_MS);
        assert_eq!((action, armed), (CancelAction::Armed, 1000));
        let (action, after) =
            cancel_press(CancelMode::Double, armed, 1500, CANCEL_DOUBLE_WINDOW_MS);
        assert_eq!((action, after), (CancelAction::Trigger, 0));
        // Exactly on the boundary still counts.
        let (action, _) = cancel_press(CancelMode::Double, 1000, 1700, CANCEL_DOUBLE_WINDOW_MS);
        assert_eq!(action, CancelAction::Trigger);
        // Too late: treated as a fresh first press.
        let (action, armed) = cancel_press(CancelMode::Double, 1000, 1701, CANCEL_DOUBLE_WINDOW_MS);
        assert_eq!((action, armed), (CancelAction::Armed, 1701));
        // After a trigger the next press arms again.
        let (action, armed) = cancel_press(CancelMode::Double, 0, 9000, CANCEL_DOUBLE_WINDOW_MS);
        assert_eq!((action, armed), (CancelAction::Armed, 9000));
    }

    #[test]
    fn reading_a_config_normalizes_unknown_cancel_mode_to_instant() {
        let dir =
            std::env::temp_dir().join(format!("vd-hotkey-cancel-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("hotkey.json");
        std::fs::write(
            &path,
            r#"{"transcribe":"ctrl+space","cancel":"escape","cancel_mode":"bogus","mode":"toggle","hold_threshold_ms":300}"#,
        )
        .expect("write config");
        let (cfg, backup) = read_cfg(&path);
        assert_eq!(cfg.cancel_mode, "instant");
        assert!(backup.is_none());
    }
}
