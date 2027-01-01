export type Surface = "flyout" | "studio";
export type ThemeMode = "dark" | "light";
export type UiMode = "simple" | "expert";
export interface ChatSource {
  entry_id: string;
  created_at: string;
  snippet: string;
}

export interface VocabSuggestion {
  word: string;
  count: number;
  reason: "ai" | "acronym" | "name" | "frequent";
}

export type StudioTab =
  | "overview"
  | "meeting"
  | "history"
  | "io"
  | "rules"
  | "models"
  | "slm"
  | "vocab"
  | "chat"
  | "system"
  | "components";

export interface MicLevel {
  rms: number;
  peak: number;
  speech: boolean;
}

export interface DeviceInfo {
  name: string;
  is_default: boolean;
  max_channels: number;
  default_rate: number;
}

export interface HotkeyConfig {
  transcribe: string;
  cancel: string;
  cancel_mode?: "instant" | "double" | "off" | string;
  mode: "push_to_talk" | "toggle" | "hold_or_toggle";
  hold_threshold_ms: number;
  mouse_button?: string;
  postprocess?: string;
  translate?: string;
  paste_last?: string;
  command?: string;
  search?: string;
  pause?: string;
  edit?: string;
  undo?: string;
  translate_selection?: string;
  live_captions?: string;
}

export interface Capabilities {
  translate: boolean;
  languageDetection: boolean;
  streaming: boolean;
  punctuation?: boolean;
  capitalization?: boolean;
}

export interface MachineInfo {
  total_ram_bytes: number | null;
}

export interface ModelStatus {
  id: string;
  name: string;
  description: string;
  family: string;
  license: string;
  parameters: string;
  languages: string[];
  capabilities: Capabilities;
  quality_wer_pct: Record<string, number | null>;
  quality_score: Record<string, number | null>;
  recommended_for: string[];
  filename: string;
  size: number;
  installed: boolean;
  active: boolean;
  downloading: boolean;
  downloaded_bytes: number;
  custom: boolean;
  url: string | null;
}

export interface AudioPrefs {
  mic_device: string | null;
  mic_priority: string[];
  channel: string | null;
  source: string | null;
  input_gain: number;
  input_gain_auto: boolean;
  vad_sensitivity: string;
  audio_feedback: boolean;
  audio_feedback_volume: number;
  audio_feedback_theme: string;
  always_on_microphone: boolean;
  mute_while_recording: boolean;
  duck_volume: number;
  hold_space_mute: boolean;
  private_apps: string[];
  pause_media_while_recording: boolean;
  output_device: string | null;
  extra_recording_buffer_ms: number;
  pre_roll_ms: number;
  auto_stop_silence_ms: number;
  vad_enabled: boolean;
  vad_backend: string;
  model_unload_timeout_secs: number;
  model_keep_loaded: boolean;
  preload_model: boolean;
  overlay_enabled: boolean;
}

export interface LanguagePrefs {
  dictation_language: string;
  policy: "off" | "when_needed" | "always";
  window_secs: number;
  spoken_languages: string[];
  chinese_script: "simplified" | "traditional";
  detector_installed: boolean;
}

export interface OutputPrefs {
  paste_method: string;
  paste_fallback_app: string;
  auto_submit: boolean;
  auto_submit_key: string;
  translate_to_english: boolean;
  translate_to: string;
  translate_from: string;
  translate_style: string;
  translate_selection_replace: boolean;
  dictation_language: string;
  allow_remote_translate_fallback: boolean;
  paste_delay_ms: number;
  paste_delay_after_ms: number;
  clipboard_handling: string;
  terminal_direct: boolean;
  streaming_dictation: boolean;
  copy_only: boolean;
  insertion_whitelist: string;
  insertion_verify_after_write: boolean;
  insertion_on_unverifiable: string;
}

/** Where a dictionary rule came from (#393). */
export type WordSource = "manual" | "voice" | "learned";

/** Provenance of one dictionary rule, keyed by the rule text. */
export interface WordMeta {
  source: WordSource;
  count: number;
  contradictions: number;
  last_seen: number;
}

/** Ready-made term set from the backend catalog (#456). */
export interface TermSet {
  id: string;
  words: string[];
}

/** One installed polish model; the app picks it by the text language. */
export interface CleanupModelInfo {
  /** Version directory name, e.g. `ru-v37`. */
  model: string;
  /** Name shown to a person, e.g. `VoiceDeck_RUv37`. */
  display: string;
  /** Language family: `ru`, `en` or `multi`. */
  language: string;
  /** True when this version is the one compiled into the app. */
  bundled: boolean;
  bytes: number;
}

/** Cleanup model that would load right now, and the bundled fallback. */
export interface CleanupModelStatus {
  installed: string | null;
  bundled: string;
  models?: CleanupModelInfo[];
  last_check: number | null;
  error: string | null;
  /** False on x86 CPUs below SSE4.2: rule-based Polish runs instead. */
  neural_supported?: boolean;
}

/** One pair learned from the user's own corrections (#393). */
export interface LearnedFix {
  heard: string;
  meant: string;
  count: number;
  contradictions: number;
}

export interface LearningStatus {
  enabled: boolean;
  fixes: LearnedFix[];
}

/** One wizard take: what was asked and what the recogniser heard. */
export interface WizardTake {
  expected: string;
  recognized: string;
}

export interface WritingPrefs {
  custom_words: string[];
  profile_first_name: string;
  profile_email: string;
  remove_fillers: boolean;
  stop_word: string;
  custom_filler_words: string[];
  word_correction_threshold: number;
  vocabulary_bias: string;
  long_form_chunking: boolean;
  chunk_overlap_secs: number;
  trailing_space: boolean;
  final_period: boolean;
  sentence_newline: boolean;
  auto_capitalize: boolean;
  yo_to_e: boolean;
  number_style: string;
  profanity_filter: boolean;
  preview_before_insert: boolean;
  live_editor: boolean;
  reconcile_tail_words: number;
  auto_route: boolean;
  island_position: string;
  island_margin_px: number;
  island_scale: string;
  context_enabled: boolean;
  context_roots: string[];
  context_at_prefix: boolean;
  voice_commands: boolean;
  assistant_voice_commands: boolean;
  post_transcript_hook: string;
  post_transcript_hook_timeout_ms: number;
}

export interface ContextStatus {
  enabled: boolean;
  roots: string[];
  active_root?: string | null;
  branch?: string | null;
  files: number;
  symbols: number;
  skipped_secrets: number;
  error?: string | null;
}

export interface HistoryPrefs {
  history_limit: number | null;
  retention_days: number | null;
  save_dictation_audio: boolean;
  audio_storage_limit_mb: number;
  save_history: boolean;
}

export interface FileJob {
  id: number;
  path: string;
  original_filename: string;
  status: "queued" | "running" | "done" | "failed" | "cancelled";
  progress: number;
  duration_ms: number;
  error: string | null;
  error_code?: string | null;
  history_id: string | null;
  txt_path: string | null;
  created_at: string;
  cancel_requested: boolean;
}

export interface TranscriptSegment {
  start_ms: number;
  end_ms: number;
  speaker: string;
  text: string;
}

export interface WordStamp {
  start_ms: number;
  end_ms: number;
  text: string;
}

export interface HistoryEntry {
  id: string;
  created_at: string;
  duration_ms: number;
  source: string;
  app?: string | null;
  app_bundle_id?: string | null;
  host?: string | null;
  profile_id?: string | null;
  matched_by?: string | null;
  original_filename?: string | null;
  status?: string | null;
  cancel_reason?: string | null;
  cancel_mode?: string | null;
  error_code?: string | null;
  model: string;
  text: string;
  translation?: string | null;
  audio_file: string;
  favorite?: boolean;
  tags?: string[];
  warnings?: string[];
  summary?: string | null;
  segments?: TranscriptSegment[] | null;
  words?: WordStamp[] | null;
  original_text?: string | null;
  raw_text?: string | null;
  assistant_action?: string | null;
  delivery?: string | null;
  insert_status?: string | null;
  insert_reason?: string | null;
  import_source?: string | null;
  external_id?: string | null;
  cleanup_skipped?: boolean;
  cleanup_skip_reason?: string | null;
  cleanup_skip_warning?: string | null;
  stop_reason?: string | null;
  post_insert_action?: string | null;
  post_insert_result?: string | null;
  language?: string | null;
  language_source?: string | null;
  previous_text?: string | null;
  previous_model?: string | null;
  dictionary_applied?: boolean;
  applied_dictionary_rules?: {
    term: string;
    start: number;
    end: number;
    before: string;
    after: string;
  }[];
  device_id?: string | null;
  trigger?: string | null;
  confirmed?: string | null;
  variants?: TranscriptVariant[];
}

export interface TranscriptVariant {
  id: string;
  model: string;
  model_id?: string | null;
  language?: string | null;
  workflow_id?: string | null;
  text: string;
  raw_text?: string | null;
  rtf?: number | null;
  infer_ms?: number | null;
  created_at: string;
  is_active: boolean;
}

export interface AppMode {
  match: string;
  id?: string | null;
  match_type?: "app" | "domain" | string | null;
  bundle_ids?: string[];
  host_patterns?: string[];
  path_prefix?: string | null;
  output_steps?: { id: string; enabled: boolean }[] | null;
  translate_to_english?: boolean | null;
  paste_method?: string | null;
  auto_submit?: boolean | null;
  auto_submit_key?: string | null;
  formatting_enabled?: boolean | null;
  style?: string | null;
  prompt_id?: string | null;
  cleanup_skip_enabled?: boolean | null;
  cleanup_skip_max_chars?: number | null;
  post_insert?: {
    enabled: boolean;
    key: string;
    delay_ms: number;
  } | null;
}

export interface Snippet {
  trigger: string;
  replacement: string;
}

export interface PostprocessProfile {
  id: string;
  url: string;
  model: string;
}

export interface PostprocessPrompt {
  id: string;
  name: string;
  prompt: string;
}

export interface ProviderPreset {
  id: string;
  name: string;
  url: string;
  model: string;
  format: string;
}

export interface PostprocessPrefs {
  enabled: boolean;
  provider: string;
  url: string;
  model: string;
  style: string;
  profiles: PostprocessProfile[];
  prompts: PostprocessPrompt[];
  api_key: string;
  has_api_key: boolean;
  fallback_api_key?: string;
  fallback_enabled: boolean;
  fallback_provider: string;
  fallback_url: string;
  fallback_model: string;
  fallback_has_api_key: boolean;
  cleanup_skip_enabled?: boolean;
  cleanup_skip_max_chars?: number;
  cleanup_keep_paragraphs?: boolean;
  cleanup_keep_bullets?: boolean;
  cleanup_budget_dictation_ms?: number;
  cleanup_budget_command_ms?: number;
  cleanup_budget_long_ms?: number;
  cleanup_warmup?: boolean;
}

export interface Diagnostics {
  version: string;
  logs_dir: string;
  log_tail: string;
  model: string | null;
  worker_alive: boolean;
  llm_cached_tokens?: number;
}

export interface OnboardingState {
  onboarded: boolean;
  last_seen_version: string;
  version: string;
  show_whats_new: boolean;
}

export interface AppBehaviorPrefs {
  show_tray_icon: boolean;
  start_hidden: boolean;
  log_level: string;
  status_file: string;
  experimental_enabled: boolean;
  file_transcription_enabled: boolean;
  file_save_txt: boolean;
  file_copy_text: boolean;
  diarize_files: boolean;
  lazy_stream_close: boolean;
  stream_preview: boolean;
  update_checks_enabled: boolean;
  show_whats_new_on_update: boolean;
  crash_report_log_tail: boolean;
  download_limit_kbps: number;
}

export interface ModelsDirInfo {
  current: string;
  default_dir: string;
  custom: boolean;
  size_bytes: number;
  free_bytes: number | null;
  files: number;
}

export interface RecoveryItem {
  id: string;
  created_at: string;
  status: string;
  duration_ms: number;
  text: string;
  has_audio: boolean;
  expires_at: number;
}

export interface Notice {
  id: number;
  code: string;
  severity: string;
  message: string;
  context: Record<string, unknown> | null;
  timestamp: number;
  count: number;
  ttl_ms: number;
}

export interface HistoryStats {
  entries: number;
  recordings_bytes: number;
  words: number;
  duration_secs: number;
  words_today?: number;
  wpm?: number;
  active_days?: number;
  streak_days?: number;
  favorites: number;
  models: Record<string, number>;
  sources?: Record<string, number>;
  apps?: Record<string, number>;
  daily: { date: string; count: number; words?: number }[];
  daily_30?: { date: string; count: number }[];
  last_24h_count?: number;
  last_24h_duration_ms?: number;
  cleanup_changed?: number;
  dictionary_applied?: number;
  edited?: number;
}

export interface SyncState {
  relay: string;
  code: string;
  last_sync: string;
}

export interface ComputeDevice {
  key: string;
  name: string;
  kind: string;
  description: string;
  device_type: string;
  memory_total: number;
  memory_free: number;
  selectable: boolean;
}

export interface ComputeInfo {
  backend: string;
  device: string | null;
  device_available: boolean;
  devices: ComputeDevice[];
  available: Record<string, boolean>;
  cuda_blocked_reason?: string | null;
}

export interface RuntimePackageStatus {
  id: string;
  name: string;
  description: string;
  version: string;
  size: number;
  installed: boolean;
  system: boolean;
  downloading: boolean;
  downloaded_bytes: number;
  blocked_reason?: string | null;
  has_files?: boolean;
}

export interface AiStatus {
  master: boolean;
  polish: boolean;
  commands: boolean;
  llm: boolean;
  translation: boolean;
  provider: string;
  model: string;
  cloud_remote: boolean;
  cloud_consent: string;
  cloud_allowed: boolean;
  missing: string[];
}

export interface LocalLlmModelStatus {
  id: string;
  name: string;
  description: string;
  license: string;
  params: string;
  size_bytes: number;
  /** Estimated memory while running (weights + context overhead). */
  ram_bytes: number;
  /** Cleanup quality per language, 1-10. */
  ratings: [string, number][];
  use_cases: string[];
  installed: boolean;
  downloading: boolean;
  downloaded_bytes: number;
}

export interface LocalLlmStatus {
  supported: boolean;
  runtime_version: string;
  runtime_installed: boolean;
  running: boolean;
  endpoint: string;
  active_model: string | null;
  models: LocalLlmModelStatus[];
}
