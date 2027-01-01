// Stateful browser mock for the GitHub Pages demo. No Tauri runtime, no
// microphone and no real transcription: every command resolves from fixtures.

import { version } from "../package.json";
import type { StudioTab } from "../src/types";

type Dict = Record<string, any>;

const nowSecs = Math.floor(Date.now() / 1000);
const today = new Date().toISOString().slice(0, 10);

const history: Dict[] = [
  {
    id: "demo-1",
    created_at: String(nowSecs),
    duration_ms: 4200,
    source: "mic",
    original_filename: null,
    status: null,
    model: "gigaam-v3-e2e-rnnt-Q5_K_M.gguf",
    text: "Давай перенесём встречу на четверг. Утром я пришлю обновлённые макеты.",
    translation: null,
    audio_file: "",
    favorite: true,
    tags: ["demo"],
    original_text: null,
    raw_text: null,
    assistant_action: null,
    cleanup_skipped: false,
    cleanup_skip_reason: null,
    cleanup_skip_warning: null,
    stop_reason: "hotkey",
    language: "ru",
    language_source: "detector",
  },
  {
    id: "demo-2",
    created_at: String(nowSecs - 3600),
    duration_ms: 6100,
    source: "mic",
    original_filename: null,
    status: null,
    model: "gigaam-v3-e2e-rnnt-Q5_K_M.gguf",
    text: "Собери вопросы к презентации и отправь их команде до обеда.",
    translation: null,
    audio_file: "",
    favorite: false,
    tags: ["work"],
    original_text: null,
    raw_text: null,
    assistant_action: "letter",
    cleanup_skipped: false,
    cleanup_skip_reason: null,
    cleanup_skip_warning: null,
    stop_reason: null,
    language: "ru",
    language_source: "explicit",
  },
  {
    id: "demo-3",
    created_at: String(nowSecs - 7200),
    duration_ms: 24100,
    source: "system",
    original_filename: null,
    status: null,
    model: "whisper-large-v3-turbo-Q5_K_M.gguf",
    text: "Let's ship the next release with signed installers and a one-command setup.",
    translation: "Давайте выпустим следующий релиз с подписанными установщиками и установкой одной командой.",
    audio_file: "",
    favorite: false,
    tags: [],
    original_text: null,
    raw_text: null,
    assistant_action: null,
    cleanup_skipped: false,
    cleanup_skip_reason: null,
    cleanup_skip_warning: null,
    stop_reason: null,
    language: "en",
    language_source: "detector",
  },
];

const models: Dict[] = [
  {
    id: "gigaam-v3-e2e-rnnt",
    name: "GigaAM v3 E2E RNNT (Q5_K_M)",
    description: "Russian-first speech recognition with punctuation out of the box.",
    family: "gigaam",
    license: "MIT",
    parameters: "240M",
    languages: ["ru"],
    capabilities: {
      translate: false,
      languageDetection: false,
      streaming: false,
      punctuation: true,
      capitalization: true,
    },
    quality_wer_pct: { ru: 5.2 },
    quality_score: { ru: 9 },
    recommended_for: ["ru"],
    filename: "gigaam-v3-e2e-rnnt-Q5_K_M.gguf",
    size: 1_020_000_000,
    installed: true,
    active: true,
    downloading: false,
    downloaded_bytes: 0,
    custom: false,
    url: null,
  },
  {
    id: "whisper-large-v3-turbo",
    name: "Whisper Large v3 Turbo (Q5_K_M)",
    description: "Multilingual transcription and translation at a practical size.",
    family: "whisper",
    license: "MIT",
    parameters: "809M",
    languages: ["multilingual"],
    capabilities: {
      translate: true,
      languageDetection: true,
      streaming: false,
      punctuation: true,
      capitalization: true,
    },
    quality_wer_pct: { en: 5.1, ru: 7.9 },
    quality_score: { en: 9, ru: 8 },
    recommended_for: ["en"],
    filename: "whisper-large-v3-turbo-Q5_K_M.gguf",
    size: 574_000_000,
    installed: true,
    active: false,
    downloading: false,
    downloaded_bytes: 0,
    custom: false,
    url: null,
  },
  {
    id: "parakeet-tdt-0-6b-v3",
    name: "Parakeet TDT 0.6B v3",
    description: "Fast English streaming model with live preview support.",
    family: "parakeet",
    license: "CC-BY-4.0",
    parameters: "600M",
    languages: ["en"],
    capabilities: {
      translate: false,
      languageDetection: false,
      streaming: true,
      punctuation: true,
      capitalization: true,
    },
    quality_wer_pct: { en: 6.2 },
    quality_score: { en: 9 },
    recommended_for: ["en"],
    filename: "parakeet-tdt-0.6b-v3-Q5_K_M.gguf",
    size: 646_000_000,
    installed: false,
    active: false,
    downloading: false,
    downloaded_bytes: 0,
    custom: false,
    url: null,
  },
];

const fixtures: Dict = {
  app_info: { version },
  autostart_status: true,
  get_hf_endpoint: "https://huggingface.co",
  get_update_channel: "stable",
  get_update_silent: false,
  get_history_prefs: { history_limit: 2000, retention_days: 30 },
  machine_info: { total_ram_bytes: 34_359_738_368 },
  postprocess_providers: [
    { id: "openai", name: "OpenAI", url: "https://api.openai.com/v1/chat/completions", model: "gpt-4o-mini", format: "openai" },
    { id: "anthropic", name: "Anthropic", url: "https://api.anthropic.com/v1/messages", model: "claude-3-5-haiku-latest", format: "anthropic" },
    { id: "ollama", name: "Ollama", url: "http://127.0.0.1:11434/v1/chat/completions", model: "qwen2.5:3b-instruct", format: "openai" },
    { id: "voicedeck-local", name: "VoiceDeck Local", url: "http://127.0.0.1:8080/v1/chat/completions", model: "Qwen3 1.7B", format: "openai" },
  ],
  suggest_vocabulary: [
    { word: "VoiceDeck", count: 7, reason: "name" },
    { word: "GigaAM", count: 4, reason: "acronym" },
  ],
  get_crash_reports: [],
  engine_state: {
    model_path: "/demo/models/gigaam-v3-e2e-rnnt-Q5_K_M.gguf",
    worker_alive: true,
  },
  list_mics: [{ name: "Demo microphone (disabled)", is_default: true, max_channels: 2, default_rate: 48000 }],
  list_output_devices: [],
  list_models: models,
  recommend_models: models.slice(0, 2).map((m) => ({
    id: m.id,
    name: m.name,
    family: m.family,
    size_bytes: m.size,
    reason: "Recommended for your language",
    installed: m.installed,
  })),
  list_runtime_packages: [],
  list_local_llm: {
    supported: true,
    runtime_version: "b7421",
    runtime_installed: true,
    running: true,
    endpoint: "http://127.0.0.1:demo/v1/chat/completions",
    active_model: "qwen3-1.7b",
    models: [
      {
        id: "qwen3-1.7b",
        name: "Qwen3 1.7B",
        description: "Fast local cleanup model.",
        license: "Apache-2.0",
        params: "1.7B",
        size_bytes: 1_100_000_000,
        ram_bytes: 1_400_000_000,
        ratings: [["ru", 8], ["en", 8]],
        installed: true,
        downloading: false,
        downloaded_bytes: 0,
      },
      {
        id: "t-lite-8b",
        name: "T-lite IT 1.0 (8B)",
        description: "Russian-first assistant tuned from Qwen2.5 8B.",
        license: "Apache-2.0",
        params: "8B",
        size_bytes: 4_681_084_576,
        ram_bytes: 5_282_230_720,
        ratings: [["ru", 9], ["en", 6]],
        installed: false,
        downloading: false,
        downloaded_bytes: 0,
      },
    ],
  },
  list_history: history,
  get_recovery_buffer: [],
  get_hotkey_config: {
    transcribe: "Ctrl+Space",
    cancel: "Escape",
    mode: "hold_or_toggle",
    hold_threshold_ms: 350,
    mouse_button: "",
    postprocess: "Ctrl+Alt+Space",
    translate: "Ctrl+Alt+T",
    command: "",
    paste_last: "Ctrl+Alt+V",
    search: "Ctrl+Alt+F",
    pause: "",
    edit: "Ctrl+Alt+E",
  },
  get_language_prefs: {
    dictation_language: "auto",
    policy: "when_needed",
    window_secs: 5,
    spoken_languages: ["ru", "en"],
    chinese_script: "simplified",
    detector_installed: true,
  },
  get_audio_prefs: {
    mic_device: null,
    mic_priority: [],
    channel: null,
    source: "mic",
    input_gain: 1,
    vad_sensitivity: "normal",
    audio_feedback: true,
    audio_feedback_volume: 60,
    audio_feedback_theme: "soft",
    always_on_microphone: false,
    mute_while_recording: false,
    duck_volume: 100,
    pause_media_while_recording: true,
    output_device: null,
    extra_recording_buffer_ms: 0,
    auto_stop_silence_ms: 5000,
    vad_enabled: true,
    vad_backend: "silero",
    model_unload_timeout_secs: 300,
    overlay_enabled: true,
    hold_space_mute: true,
  },
  get_output_prefs: {
    paste_method: "clipboard",
    auto_submit: false,
    auto_submit_key: "enter",
    translate_to_english: false,
    translate_to: "en",
    translate_from: "auto",
    translate_style: "neutral",
    dictation_language: "auto",
    allow_remote_translate_fallback: false,
    paste_delay_ms: 0,
    paste_delay_after_ms: 800,
    clipboard_handling: "restore",
    terminal_direct: true,
    streaming_dictation: true,
    copy_only: false,
  },
  get_writing_prefs: {
    custom_words: ["VoiceDeck", "GigaAM"],
    remove_fillers: true,
    stop_word: "готово",
    custom_filler_words: ["как бы"],
    word_correction_threshold: 0.18,
    long_form_chunking: true,
    chunk_overlap_secs: 1,
    trailing_space: false,
    auto_route: true,
    island_position: "bottom",
    island_margin_px: 52,
    voice_commands: true,
    assistant_voice_commands: true,
    post_transcript_hook: "",
    post_transcript_hook_timeout_ms: 5000,
  },
  get_app_behavior: {
    show_tray_icon: true,
    start_hidden: false,
    log_level: "info",
    status_file: "auto",
    experimental_enabled: true,
    file_transcription_enabled: true,
    lazy_stream_close: true,
    stream_preview: true,
    update_checks_enabled: true,
    show_whats_new_on_update: false,
    crash_report_log_tail: false,
  },
  get_app_modes: [
    { match: "Telegram", translate_to_english: false, paste_method: "clipboard" },
    { match: "Code", paste_method: "direct", formatting_enabled: false },
  ],
  get_snippets: [{ trigger: "подпись", replacement: "С уважением,\nВадим" }],
  get_postprocess_prefs: {
    enabled: true,
    provider: "voicedeck-local",
    url: "",
    model: "",
    style: "clean",
    profiles: [],
    prompts: [],
    api_key: "",
    has_api_key: true,
    fallback_enabled: false,
    fallback_provider: "openai",
    fallback_url: "",
    fallback_model: "",
    fallback_has_api_key: false,
    cleanup_skip_enabled: true,
    cleanup_skip_max_chars: 80,
    cleanup_budget_dictation_ms: 20000,
    cleanup_budget_command_ms: 60000,
    cleanup_budget_long_ms: 180000,
    cleanup_warmup: true,
  },
  get_ai_status: {
    ready: true,
    master: true,
    polish: true,
    commands: true,
    llm: true,
    translation: true,
    provider: "voicedeck-local",
    model: "Qwen3 1.7B",
    cloud_remote: false,
    cloud_consent: "never",
    cloud_allowed: true,
    missing: [],
  },
  get_setup_status: {
    ready: true,
    onboarded: true,
    checks: [
      { id: "model", ok: true, detail: "GigaAM v3" },
      { id: "microphone", ok: true, detail: "Demo microphone" },
      { id: "hotkey", ok: true, detail: "Ctrl+Space" },
      { id: "platform", ok: true, detail: "windows" },
    ],
  },
  get_sync_state: { relay: "", code: "", last_sync: "" },
  get_compute_info: {
    backend: "cpu",
    device: null,
    device_available: false,
    devices: [],
    available: { cpu: true, vulkan: false, cuda: false, metal: false, rocm: false },
  },
  get_vocabulary_suggestions: [
    { word: "VoiceDeck", count: 7, reason: "frequent term" },
    { word: "диктовка", count: 4, reason: "repeated word" },
  ],
  ignore_vocabulary_word: null,
  get_punctuation_rules: [
    { from: "запятая", to: "," },
    { from: "точка", to: "." },
    { from: "comma", to: "," },
    { from: "period", to: "." },
  ],
  get_end_words: { ru: ["готово"], en: ["over"] },
  get_onboarding_state: {
    onboarded: true,
    last_seen_version: version,
    version,
    show_whats_new: false,
  },
  get_diagnostics: {
    version,
    logs_dir: "/demo/logs",
    log_tail: "logger initialized\ntranscribe: done in 850ms, 84 chars\ncleanup: prompt cache hit\n",
    model: "/demo/models/gigaam-v3-e2e-rnnt-Q5_K_M.gguf",
    worker_alive: true,
    llm_cached_tokens: 1234,
  },
  get_file_jobs: [],
  get_pending_update: null,
  get_available_update: null,
  get_theme: "dark",
  get_ui_mode: "expert",
  get_ui_language: "en",
  get_translation_display: null,
  get_local_llm_status: null,
  get_slm_models: [],
};

export function installDemoMock(language: string, onSampleFile: () => void) {
  const state = structuredClone(fixtures);
  state.get_ui_language = language;
  if (language === "en") {
    state.list_history[0].text = "Let's move our meeting to Thursday. I'll send the updated designs in the morning.";
    state.list_history[1].text = "Collect questions for the presentation and share them with the team before lunch.";
    for (const item of state.list_history) {
      item.language = "en";
      item.model = models[1].filename;
    }
    state.list_models[0].active = false;
    state.list_models[1].active = true;
    state.engine_state.model_path = "/demo/models/" + models[1].filename;
  }
  const callbacks: ((event: { payload: unknown }) => void)[] = [];
  const listeners = new Map<string, Set<number>>();
  const surface =
    new URLSearchParams(window.location.search).get("surface") === "main"
      ? "main"
      : "studio";
  const emit = (name: string, payload: unknown) => {
    for (const id of listeners.get(name) ?? []) callbacks[id]?.({ payload });
  };
  const update = (cmd: string, patch: Dict) => {
    const current = state[cmd.replace(/^set_/, "get_") as string];
    if (current && typeof current === "object" && !Array.isArray(current)) {
      Object.assign(current, patch);
    }
  };
  (window as unknown as { __TAURI_EVENT_PLUGIN_INTERNALS__: unknown }).__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener: (event: string, id: number) => {
      listeners.get(event)?.delete(id);
    },
  };
  (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: surface },
      currentWebview: { label: surface },
    },
    transformCallback: (fn: (event: { payload: unknown }) => void) => callbacks.push(fn) - 1,
    invoke: (cmd: string, args?: Dict) => {
      const a = args ?? {};
      if (cmd === "plugin:event|listen") {
        const handler = a.handler as number;
        const event = a.event as string;
        let set = listeners.get(event);
        if (!set) {
          set = new Set();
          listeners.set(event, set);
        }
        set.add(handler);
        return Promise.resolve(handler);
      }
      if (cmd === "plugin:event|unlisten") {
        listeners.get(a.event as string)?.delete(a.eventId as number);
        return Promise.resolve();
      }
      if (cmd === "plugin:dialog|open" && a.options?.filters?.[0]?.name === "Audio") {
        onSampleFile();
        return Promise.resolve(null);
      }
      if (cmd === "open_studio") {
        if (surface === "main") location.search = "?surface=studio";
        else emit("studio-navigate", a.tab || "overview");
        return Promise.resolve();
      }
      if (cmd === "search_history") {
        const query = String(a.query ?? "").trim().toLowerCase();
        return Promise.resolve(structuredClone(state.list_history.filter((row: Dict) =>
          row.text.toLowerCase().includes(query) || row.tags.some((tag: string) => tag.includes(query)))));
      }
      if (cmd === "get_history_stats") {
        const rows: Dict[] = state.list_history;
        const count = rows.filter(row => new Date(+row.created_at * 1000).toISOString().startsWith(today)).length;
        return Promise.resolve({
          recordings_bytes: 0,
          models: rows.reduce((counts: Record<string,number>, row) => {
            counts[row.model] = (counts[row.model] || 0) + 1;
            return counts;
          }, {}),
          entries: rows.length,
          favorites: rows.filter(row => row.favorite).length,
          duration_secs: rows.reduce((total, row) => total + row.duration_ms, 0) / 1000,
          words: rows.reduce((total, row) => total + row.text.trim().split(/\s+/).length, 0),
          daily: [{date: today, count}],
        });
      }
      if (cmd.startsWith("plugin:dialog") || cmd.startsWith("plugin:process")) {
        return Promise.resolve(null);
      }
      if (cmd === "capture_start") {
        return Promise.reject("Voice input is disabled in the interactive demo");
      }
      if (cmd === "set_theme") {
        state.get_theme = a.theme ?? "dark";
        emit("settings-changed", null);
        return Promise.resolve();
      }
      if (cmd === "set_ui_language") {
        state.get_ui_language = a.language ?? "en";
        emit("ui-language-changed", state.get_ui_language);
        return Promise.resolve();
      }
      if (cmd === "set_ai_prefs") {
        state.get_ai_status.master = a.enabled ?? state.get_ai_status.master;
        state.get_ai_status.polish = a.polish ?? state.get_ai_status.polish;
        state.get_ai_status.commands = a.commands ?? state.get_ai_status.commands;
        state.get_postprocess_prefs.enabled = state.get_ai_status.master;
        emit("settings-changed", null);
        return Promise.resolve();
      }
      if (cmd === "set_cloud_consent") {
        state.get_ai_status.cloud_consent = a.scope ?? "never";
        emit("settings-changed", null);
        return Promise.resolve();
      }
      if (cmd === "set_cleanup_skip") {
        state.get_postprocess_prefs.cleanup_skip_enabled = a.enabled;
        state.get_postprocess_prefs.cleanup_skip_max_chars = a.maxChars;
        emit("settings-changed", null);
        return Promise.resolve();
      }
      if (cmd === "set_end_words") {
        state.get_end_words = a.endWords ?? {};
        return Promise.resolve(state.get_end_words);
      }
      if (cmd === "set_postprocess_prefs") {
        update("set_postprocess_prefs", a);
        state.get_ai_status.master = a.enabled ?? state.get_ai_status.master;
        emit("settings-changed", null);
        return Promise.resolve();
      }
      if (cmd === "set_writing_prefs" || cmd === "set_audio_prefs" || cmd === "set_output_prefs" || cmd === "set_app_behavior" || cmd === "set_writing") {
        const key = cmd === "set_writing" ? "get_writing_prefs" : `get_${cmd.slice(4)}`;
        if (state[key]) Object.assign(state[key], a);
        if (cmd === "set_output_prefs") Object.assign(state.get_output_prefs, a);
        emit("settings-changed", null);
        return Promise.resolve();
      }
      if (cmd === "set_app_modes") {
        state.get_app_modes = a.modes ?? [];
        return Promise.resolve();
      }
      if (cmd === "set_snippets") {
        state.get_snippets = a.snippets ?? [];
        return Promise.resolve();
      }
      if (cmd === "set_history_tags" || cmd === "set_history_favorite") {
        const entry = state.list_history.find((e: Dict) => e.id === a.id);
        if (entry && cmd === "set_history_tags") entry.tags = a.tags ?? [];
        if (entry && cmd === "set_history_favorite") entry.favorite = a.favorite;
        emit("history-updated", null);
        return Promise.resolve();
      }
      if (cmd === "delete_history") {
        state.list_history = state.list_history.filter((e: Dict) => e.id !== a.id);
        emit("history-updated", null);
        return Promise.resolve();
      }
      if (cmd === "dismiss_setup") {
        state.get_setup_status.onboarded = true;
        return Promise.resolve();
      }
      if (cmd === "set_onboarding_done") {
        state.get_onboarding_state.onboarded = true;
        return Promise.resolve();
      }
      if (cmd === "get_notices") return Promise.resolve([]);
      if (cmd === "get_theme") return Promise.resolve(state.get_theme);
      if (cmd === "get_ui_language") return Promise.resolve(state.get_ui_language);
      if (cmd in state) return Promise.resolve(structuredClone(state[cmd]));
      return Promise.resolve(null);
    },
  };

  // Drive the same events Studio receives from the desktop runtime.
  return {
    navigate: (tab: StudioTab) => emit("studio-navigate", tab),
    start() {
      emit("studio-navigate", "overview");
      emit("capture-state", "recording");
    },
    cancel() {
      emit("mic-level", { rms: 0, peak: 0, speech: false });
      emit("capture-state", "idle");
      emit("transcript-ready", { text: state.list_history[0]?.text || "" });
    },
    preview(text: string, level: number) {
      emit("mic-level", { rms: level, peak: level, speech: true });
      emit("transcript-ready", { text });
    },
    finish(text: string, file: boolean) {
      const model = state.list_models.find((m: Dict) => m.active);
      state.list_history.unshift({
        ...history[0], id: crypto.randomUUID(), created_at: String(Math.floor(Date.now() / 1000)),
        text, model: model?.filename, duration_ms: 5000, favorite: false,
        language: state.get_ui_language, source: file ? "file" : "mic",
        original_filename: file ? "meeting.wav" : null,
      });
      emit("mic-level", { rms: 0, peak: 0, speech: false });
      emit("capture-state", "idle");
      emit("transcript-ready", { text });
      emit("history-updated", null);
    },
  };
}
