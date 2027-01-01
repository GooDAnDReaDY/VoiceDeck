import { readFileSync } from "node:fs";
import type { Page } from "@playwright/test";

const today = new Date().toISOString().slice(0, 10);
const contract = (() => {
  try {
    return JSON.parse(readFileSync("contract/core-ui.json", "utf-8"));
  } catch {
    return { commands: [], window_gates: {} };
  }
})();
const CONTRACT_COMMANDS: string[] = Array.isArray(contract.commands) ? contract.commands : [];
/** The app reports its own package version (#714); the mock must not drift. */
const PACKAGE_VERSION = (() => {
  try {
    return String(JSON.parse(readFileSync("package.json", "utf-8")).version ?? "0.0.0");
  } catch {
    return "0.0.0";
  }
})();
/**
 * Window gates of the Rust core, mirrored by scripts/check-contract.py: a
 * command the application rejects from the current window is rejected here
 * with the same message, so a UI call from the wrong surface fails the test.
 */
const CONTRACT_WINDOW_GATES: Record<string, string> =
  contract.window_gates && typeof contract.window_gates === "object" ? contract.window_gates : {};

/**
 * Minimal IPC fixtures: every command the UI fires on mount, with sane
 * defaults. A command listed in the Core/UI contract but without a fixture
 * still resolves to null (like an optional runtime value); a command missing
 * from the contract fails the test instead of silently looking successful.
 */
export const fixtures: Record<string, unknown> = {
  app_info: { version: PACKAGE_VERSION },
  platform_caps: {
    platform: "linux",
    mouse_button: true,
    hold_space_mute: true,
    side_modifiers: true,
    meetings: true,
    system_audio: true,
    media_pause: true,
    local_cleanup: true,
    local_translation: true,
    local_assistant: true,
  },
  engine_state: { model_path: null, worker_alive: false },
  list_mics: [],
  list_output_devices: [],
  list_models: [],
  recommend_models: [],
  list_runtime_packages: [],
  list_local_llm: {
    supported: true,
    runtime_version: "b7421",
    runtime_installed: true,
    running: false,
    endpoint: "",
    active_model: null,
    models: [
      {
        id: "t-lite-8b",
        name: "T-lite IT 1.0 (8B)",
        description: "Russian-first assistant tuned from Qwen2.5 8B.",
        license: "Apache-2.0",
        params: "8B",
        size_bytes: 4681084576,
        ram_bytes: 5282230720,
        ratings: [
          ["ru", 9],
          ["en", 6],
        ],
        installed: false,
        downloading: false,
        downloaded_bytes: 0,
      },
      {
        id: "vikhr-llama-1b",
        name: "Vikhr Llama 3.2 1B (RU)",
        description: "Russian-tuned Llama 3.2 1B.",
        license: "Llama 3.2",
        params: "1B",
        size_bytes: 807694432,
        ram_bytes: 1410330688,
        ratings: [
          ["ru", 7],
          ["en", 6],
        ],
        installed: true,
        downloading: false,
        downloaded_bytes: 0,
      },
    ],
  },
  list_history: [],
  list_meeting_history: [],
  get_history_prefs: {
    history_limit: 2000,
    retention_days: null,
    save_dictation_audio: true,
    audio_storage_limit_mb: 0,
    save_history: true,
  },
  get_history_stats: {
    entries: 42,
    recordings_bytes: 0,
    words: 1234,
    duration_secs: 300,
    wpm: 45.2,
    active_days: 4,
    streak_days: 2,
    favorites: 3,
    models: {},
    sources: { mic: 42 },
    daily: [{ date: today, count: 5 }],
    daily_30: [{ date: today, count: 5 }],
  },
  search_history: [
    {
      id: "e1",
      created_at: String(Math.floor(Date.now() / 1000)),
      duration_ms: 1500,
      text: "hello from mock",
      translation: null,
      audio_file: null,
      favorite: false,
      tags: [],
      model: "mock",
      source: "mic",
      language: "en",
    },
  ],
  get_hotkey_config: {},
  get_hotkey_defaults: {
    transcribe: "ctrl+space",
    cancel: "escape",
    cancel_mode: "instant",
    mode: "hold_or_toggle",
    hold_threshold_ms: 300,
    mouse_button: "none",
    postprocess: "ctrl+alt+space",
    translate: "ctrl+alt+t",
    paste_last: "ctrl+alt+v",
    command: "ctrl+alt+c",
    search: "ctrl+alt+s",
    pause: "ctrl+alt+p",
    edit: "ctrl+alt+e",
    undo: "ctrl+alt+z",
    translate_selection: "ctrl+alt+y",
    live_captions: "ctrl+alt+l",
  },
  get_language_prefs: {
    dictation_language: "auto",
    policy: "when_needed",
    window_secs: 2,
    spoken_languages: [],
    chinese_script: "simplified",
    detector_installed: false,
  },
  get_audio_prefs: {
    mic_device: null,
    mic_priority: [],
    channel: null,
    source: "mic",
    input_gain: 1,
    input_gain_auto: true,
    vad_sensitivity: "normal",
    audio_feedback: false,
    audio_feedback_volume: 60,
    audio_feedback_theme: "soft",
    always_on_microphone: false,
    mute_while_recording: false,
    pause_media_while_recording: false,
    output_device: null,
    extra_recording_buffer_ms: 0,
    pre_roll_ms: 500,
    auto_stop_silence_ms: 5000,
    vad_enabled: true,
    vad_backend: "auto",
    model_unload_timeout_secs: 300,
    model_keep_loaded: false,
    preload_model: true,
    overlay_enabled: true,
    hold_space_mute: true,
  },
  get_output_prefs: {
    paste_method: "clipboard",
    paste_fallback_app: "",
    auto_submit: false,
    auto_submit_key: "enter",
    translate_to_english: false,
    translate_to: "en",
    translate_from: "auto",
    translate_style: "neutral",
    translate_selection_replace: false,
    dictation_language: "auto",
    allow_remote_translate_fallback: false,
    paste_delay_ms: 0,
    paste_delay_after_ms: 800,
    clipboard_handling: "restore",
    terminal_direct: true,
    streaming_dictation: false,
    copy_only: false,
  },
  get_writing_prefs: {
    custom_words: [],
    remove_fillers: true,
    stop_word: "",
    custom_filler_words: [],
    word_correction_threshold: 0.18,
    vocabulary_bias: "normal",
    long_form_chunking: true,
    chunk_overlap_secs: 1,
    trailing_space: false,
    final_period: false,
    sentence_newline: false,
    auto_capitalize: false,
    yo_to_e: false,
    number_style: "as_spoken",
    profanity_filter: false,
    preview_before_insert: false,
    auto_route: true,
    island_position: "bottom",
    island_margin_px: 52,
    island_scale: "normal",
    context_enabled: false,
    context_roots: [],
    context_at_prefix: true,
    voice_commands: true,
    assistant_voice_commands: true,
    post_transcript_hook: "",
    post_transcript_hook_timeout_ms: 5000,
  },
  get_app_behavior: {
    show_tray_icon: true,
    start_hidden: true,
    log_level: "info",
    status_file: "auto",
    experimental_enabled: false,
    file_transcription_enabled: true,
    file_save_txt: true,
    file_copy_text: true,
    diarize_files: false,
    lazy_stream_close: true,
    stream_preview: false,
    update_checks_enabled: true,
    show_whats_new_on_update: false,
    crash_report_log_tail: false,
    download_limit_kbps: 0,
  },
  get_models_dir: {
    current: "/data/models",
    default_dir: "/data/models",
    custom: false,
    size_bytes: 1073741824,
    free_bytes: 10737418240,
    files: 2,
  },
  get_context_status: {
    enabled: false,
    roots: [],
    active_root: null,
    branch: null,
    files: 0,
    symbols: 0,
    skipped_secrets: 0,
    error: null,
  },
  get_term_sets: [
    { id: "it_ru", words: ["коммит", "пуш", "пул-реквест"] },
    { id: "tech_en", words: ["Ollama", "GitHub", "Kubernetes"] },
  ],
  get_app_modes: [],
  get_snippets: [],
  get_postprocess_prefs: {
    enabled: false,
    provider: "voicedeck-local",
    url: "",
    model: "",
    style: "clean",
    profiles: [],
    prompts: [],
    api_key: "",
    has_api_key: false,
    fallback_enabled: false,
    fallback_provider: "openai",
    fallback_url: "",
    fallback_model: "",
    fallback_has_api_key: false,
    cleanup_skip_enabled: true,
    cleanup_skip_max_chars: 80,
  },
  get_sync_state: { relay: "", code: "", last_sync: "" },
  get_compute_info: {
    backend: "cpu",
    device: null,
    device_available: false,
    devices: [],
    available: { cpu: true, vulkan: false, cuda: false, metal: false, rocm: false },
  },
  get_vocabulary_suggestions: [],
  postprocess_providers: [],
  get_word_meta: {},
  cleanup_model_status: { installed: null, bundled: null, last_check: null, error: null, models: [], neural_supported: true },
  get_onboarding_state: {
    onboarded: true,
    last_seen_version: PACKAGE_VERSION,
    version: PACKAGE_VERSION,
    show_whats_new: false,
  },
  get_diagnostics: {
    version: PACKAGE_VERSION,
    logs_dir: "/tmp",
    log_tail: "",
    model: null,
    worker_alive: false,
  },
  autostart_status: false,
  get_file_jobs: [],
  get_pending_update: null,
  get_available_update: null,
  get_update_silent: false,
  get_theme: "dark",
  get_ui_mode: "expert",
  get_ui_language: "en",
  meeting_status: {
    state: "idle",
    session: 0,
    elapsed_ms: 0,
    mic_level: 0,
    system_level: 0,
    error: null,
    history_id: null,
  },
  get_translation_display: null,
  get_preview_display: {
    original: "raw text",
    corrected: "Raw text.",
    timeout_ms: 8000,
  },
  get_live_captions_prefs: {
    source: "system",
    from: "en",
    to: "ru",
    show_original: true,
    font_size: 20,
    opacity: 80,
    save_history: false,
  },
  get_live_captions_state: {
    active: false,
    status: "stopped",
    source: "",
    translation: "",
    dropped: 0,
    message: null,
    prefs: {
      source: "system",
      from: "en",
      to: "ru",
      show_original: true,
      font_size: 20,
      opacity: 80,
      save_history: false,
    },
  },
  picker_entries: [],
  get_assistant_result: null,
  get_assistant_delivery: "auto",
  import_hub_preview: { source: "generic", format: "json", content_sha256: "test", dictionary: { total: 0, new: 0, duplicates: 0 }, snippets: { total: 0, new: 0, duplicates: 0 }, history: { total: 0, new: 0, duplicates: 0 }, history_evicted_entries: 0, history_evicted_audio: 0, history_blocked_reason: null, history_repeated_rows: 0, malformed_lines: [] },
};

/**
 * Stub window.__TAURI_INTERNALS__ before the app boots: the webview API
 * reads the window label from metadata and routes every invoke through
 * this object, so the whole app runs against fixtures.
 */
export async function installTauriMock(
  page: Page,
  label: "studio" | "main" | "overlay" | "preview" | "live" | "picker" | "result",
  overrides: Record<string, unknown> = {},
) {
  await page.addInitScript(
    ({ label, fixtures, knownCommands, windowGates }) => {
      const callbacks: ((event: { payload: unknown }) => void)[] = [];
      const listeners = new Map<string, Set<number>>();
      window.addEventListener("vd-test-event", (event) => {
        const { name, payload } = (event as CustomEvent).detail;
        for (const id of listeners.get(name) ?? []) callbacks[id]?.({ payload });
      });
      const calls: { cmd: string; args?: unknown }[] = [];
      (window as unknown as { __VD_CALLS__: unknown }).__VD_CALLS__ = calls;
      (window as unknown as { __VD_FIXTURES__: unknown }).__VD_FIXTURES__ = fixtures;
      (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
        metadata: {
          currentWindow: { label },
          currentWebview: { label },
        },
        transformCallback: (fn: typeof callbacks[number]) => callbacks.push(fn) - 1,
        invoke: (cmd: string, args?: unknown) => {
          calls.push({ cmd, args });
          if (cmd === "plugin:event|listen") {
            const { event, handler } = args as { event: string; handler: number };
            const set = listeners.get(event) ?? new Set<number>();
            set.add(handler);
            listeners.set(event, set);
            return Promise.resolve(handler);
          }
          if (cmd === "plugin:event|unlisten") {
            const { event, eventId } = args as { event: string; eventId?: number };
            if (eventId !== undefined) listeners.get(event)?.delete(eventId);
            else listeners.delete(event);
            return Promise.resolve();
          }
          const gate = windowGates[cmd];
          if (gate === "studio" && label !== "studio") {
            // The exact text of `require_studio` in the Rust core.
            return Promise.reject(new Error("this action is only available in the Studio window"));
          }
          if (gate === "desktop" && label !== "studio" && label !== "main") {
            // The exact text of `require_desktop` in the Rust core.
            return Promise.reject(
              new Error("this command requires the flyout or Studio window"),
            );
          }
          if (cmd in fixtures) {
            return Promise.resolve(structuredClone(fixtures[cmd as string]));
          }
          if (knownCommands.includes(cmd)) {
            return Promise.resolve(null);
          }
          // Never silently resolve an unknown IPC call: a typo or a renamed
          // Rust command must fail the test, not look like success.
          return Promise.reject(new Error(`Unknown IPC command: ${cmd}`));
        },
      };
    },
    {
      label,
      fixtures: { ...fixtures, ...overrides },
      knownCommands: CONTRACT_COMMANDS,
      windowGates: CONTRACT_WINDOW_GATES,
    },
  );
}

export function recordedCalls(page: Page) {
  return page.evaluate(
    () => (window as unknown as { __VD_CALLS__: { cmd: string; args?: Record<string, unknown> }[] }).__VD_CALLS__,
  );
}
