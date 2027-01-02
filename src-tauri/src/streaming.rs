//! Phrase-level streaming dictation: finalized VAD segments are transcribed,
//! optionally translated, and typed into the focused field immediately.
//! Never sends Enter; auto-submit is intentionally disabled in this mode.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

const SAMPLE_RATE: usize = 16_000;
const MAX_SEGMENT_SAMPLES: usize = SAMPLE_RATE * 3;
const SILENCE_SAMPLES: usize = SAMPLE_RATE * 35 / 100; // 350 ms
/// History WAV is capped at 10 minutes so a forgotten streaming session
/// cannot grow RAM without bound.
const MAX_SESSION_SAMPLES: usize = SAMPLE_RATE * 600;
/// Longest a live or phrase streaming session may run (#725).
const STREAM_SESSION_LIMIT: Duration = Duration::from_secs(30 * 60);

fn session_over_limit(elapsed: Duration) -> bool {
    elapsed > STREAM_SESSION_LIMIT
}

/// Number of live streaming worker threads, including a thread detached after
/// `stop_with_reason` while the live editor waits for user confirmation.
static ACTIVE_STREAMS: AtomicUsize = AtomicUsize::new(0);

struct ActiveStreamGuard;

impl ActiveStreamGuard {
    fn new() -> Self {
        ACTIVE_STREAMS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for ActiveStreamGuard {
    fn drop(&mut self) {
        ACTIVE_STREAMS.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) fn has_active_thread() -> bool {
    ACTIVE_STREAMS.load(Ordering::Acquire) > 0
}

struct Session {
    stop: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    reason: Arc<Mutex<Option<&'static str>>>,
    join: std::thread::JoinHandle<()>,
}

#[derive(Default)]
pub struct StreamingManager {
    session: Mutex<Option<Session>>,
}

pub fn start(
    app: &AppHandle,
    target_window: isize,
    target_exe: &str,
    session: u64,
) -> Result<(), String> {
    log::info!("streaming: start requested");
    let mgr = app.state::<StreamingManager>();
    {
        let mut guard = mgr.session.lock().map_err(|_| "streaming state poisoned")?;
        if let Some(old) = guard.take() {
            if old.join.is_finished() {
                let _ = old.join.join();
            } else {
                *guard = Some(old);
                return Err("streaming session already active".into());
            }
        }
    }
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = Arc::new(AtomicBool::new(false));
    let reason = Arc::new(Mutex::new(None));
    let app2 = app.clone();
    let stop2 = Arc::clone(&stop);
    let cancel2 = Arc::clone(&cancel);
    let reason2 = Arc::clone(&reason);
    let target_exe = target_exe.to_string();
    let join = std::thread::spawn(move || {
        let _active = ActiveStreamGuard::new();
        // A panic in the stream worker used to unwind the thread and leave
        // the island on "transcribing" with the hotkey session stuck (#447):
        // surface it as an error and release the session, like the batch
        // transcription thread does.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(
                app2.clone(),
                stop2,
                cancel2,
                reason2,
                target_window,
                target_exe.clone(),
                session,
            )
        }));
        if outcome.is_err() {
            log::error!("streaming: worker thread panicked");
            crate::hotkey_manager::finish_streaming_from_worker(&app2, session);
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
                serde_json::json!({ "operation": "streaming" }),
                15_000,
            );
        }
    });
    let mut guard = mgr.session.lock().map_err(|_| "streaming state poisoned")?;
    *guard = Some(Session {
        stop,
        cancel,
        reason,
        join,
    });
    Ok(())
}

fn take_session(app: &AppHandle) -> Option<Session> {
    app.state::<StreamingManager>()
        .session
        .lock()
        .ok()
        .and_then(|mut s| s.take())
}

fn join_with_deadline(app: &AppHandle, session: Session, timeout: Duration) {
    let started = Instant::now();
    while !session.join.is_finished() && started.elapsed() < timeout {
        std::thread::sleep(Duration::from_millis(20));
    }
    if !session.join.is_finished() {
        log::warn!("streaming: stop timed out; killing the inference worker");
        let em = app.state::<crate::engine_manager::EngineManager>();
        crate::engine_manager::kill_worker(&em);
        // Killing the engine does not break an in-flight remote request;
        // never block the hotkey dispatcher on it. Dropping the handle
        // detaches the thread and it finishes on its own.
        let deadline = Instant::now() + Duration::from_secs(2);
        while !session.join.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        if !session.join.is_finished() {
            log::warn!("streaming: worker thread detached after stop timeout");
            drop(session.join);
            return;
        }
    }
    let _ = session.join.join();
}

pub fn stop_with_reason(app: &AppHandle, reason: &'static str) {
    if let Some(session) = take_session(app) {
        if let Ok(mut current) = session.reason.lock() {
            if current.is_none() {
                *current = Some(reason);
            }
        }
        session.stop.store(true, Ordering::Relaxed);
        if crate::live_editor::is_active(app) {
            // The live editor keeps the stream thread waiting for Insert or
            // Cancel after the transcript is final. Do not kill the worker or
            // detach-join here; the thread will finish and release the shared
            // worker guard once the user confirms. A session id prevents it
            // from touching a newer editor, and busy guards block updates and
            // new dictation while it is open.
            log::info!("streaming: live editor active; leaving finalization thread to its editor");
            drop(session.join);
            return;
        }
        join_with_deadline(app, session, Duration::from_secs(5));
    }
}

pub fn cancel(app: &AppHandle) {
    crate::live_editor::cancel_active(app);
    if let Some(session) = take_session(app) {
        session.cancel.store(true, Ordering::Relaxed);
        session.stop.store(true, Ordering::Relaxed);
        // A cancel must break an in-flight stream/translate request, not
        // wait for its 30–120 s timeout.
        if !session.join.is_finished() {
            let em = app.state::<crate::engine_manager::EngineManager>();
            crate::engine_manager::kill_worker(&em);
        }
        join_with_deadline(app, session, Duration::from_secs(2));
    }
}

/// Append-only streaming output for re-decodable hypotheses (#571). Only
/// stable words are typed; when a model re-punctuates earlier output, a
/// unique anchor of the last spoken words lets us resume without deleting or
/// rewriting what is already in the target field. Ambiguous revisions stop
/// appending instead of guessing.
#[derive(Default)]
struct WordStream {
    sent: String,
    previous: String,
    revised: bool,
}

#[derive(Debug, PartialEq)]
enum WordUpdate {
    Appended(String),
    Unchanged,
    Ambiguous,
}

fn word_key(word: &str) -> String {
    word.trim_matches(|ch: char| !ch.is_alphanumeric())
        .to_lowercase()
}

impl WordStream {
    fn new() -> Self {
        Self::default()
    }

    fn update(&mut self, text: &str, final_pass: bool) -> WordUpdate {
        let words: Vec<&str> = text.split_whitespace().collect();
        let prior: Vec<String> = self
            .previous
            .split_whitespace()
            .map(str::to_string)
            .collect();
        self.previous = text.to_string();
        let mut limit = words.len();
        if !final_pass {
            limit = 0;
            while limit < words.len().saturating_sub(1)
                && limit < prior.len()
                && words[limit] == prior[limit]
            {
                limit += 1;
            }
        }
        let stable = words[..limit].join(" ");
        if !stable.starts_with(&self.sent) {
            // The model revised text we already typed. Re-anchor only at a
            // unique matching suffix of spoken words near the previous end.
            let old: Vec<&str> = self.sent.split_whitespace().collect();
            let count = old.len().min(3);
            if count == 0 || words.len() < count {
                return if final_pass {
                    WordUpdate::Ambiguous
                } else {
                    WordUpdate::Unchanged
                };
            }
            let anchor: Vec<String> = old[old.len() - count..]
                .iter()
                .map(|word| word_key(word))
                .collect();
            if anchor.iter().any(String::is_empty) {
                return if final_pass {
                    WordUpdate::Ambiguous
                } else {
                    WordUpdate::Unchanged
                };
            }
            let low = count.max(old.len().saturating_sub(3));
            let high = words.len().min(old.len() + 3);
            if low > high {
                return if final_pass {
                    WordUpdate::Ambiguous
                } else {
                    WordUpdate::Unchanged
                };
            }
            let hits: Vec<usize> = (low..=high)
                .filter(|&end| {
                    words[end - count..end]
                        .iter()
                        .map(|word| word_key(word))
                        .eq(anchor.iter().cloned())
                })
                .collect();
            if hits.len() != 1 {
                return if final_pass {
                    WordUpdate::Ambiguous
                } else {
                    WordUpdate::Unchanged
                };
            }
            let boundary = words[..hits[0]].join(" ");
            if !stable.starts_with(&boundary) {
                return if final_pass {
                    WordUpdate::Ambiguous
                } else {
                    WordUpdate::Unchanged
                };
            }
            let addition = stable[boundary.len()..].to_string();
            self.sent = stable;
            self.revised = true;
            return if addition.is_empty() {
                WordUpdate::Unchanged
            } else {
                WordUpdate::Appended(addition)
            };
        }
        let addition = stable[self.sent.len()..].to_string();
        self.sent = stable;
        if addition.is_empty() {
            WordUpdate::Unchanged
        } else {
            WordUpdate::Appended(addition)
        }
    }

    fn pending(&self, full: &str) -> String {
        full.strip_prefix(&self.sent)
            .map(str::to_string)
            .unwrap_or_else(|| full.to_string())
    }
}

/// Apply one worker streaming reply. Returns the uncommitted preview suffix;
/// `committed` accumulates what was actually sent to the target field.
fn update_stream_text(
    commit_only: bool,
    words: &mut WordStream,
    raw_committed: &str,
    tentative: &str,
    committed: &mut String,
) -> String {
    if commit_only {
        // TinyASR's finalized Commit words are append-only; its tentative
        // hypothesis is re-decoded and must never be typed.
        *committed = raw_committed.to_string();
        return tentative.to_string();
    }
    let full = format!("{raw_committed}{tentative}");
    let pending = words.pending(&full);
    let was_revised = words.revised;
    match words.update(&full, false) {
        WordUpdate::Appended(addition) => committed.push_str(&addition),
        WordUpdate::Unchanged => {}
        WordUpdate::Ambiguous => {
            log::warn!("streaming: hypothesis revision could not be anchored; keeping typed text");
        }
    }
    if words.revised && !was_revised {
        log::info!("streaming: hypothesis revised; resumed after a unique word anchor");
    }
    pending
}

/// Fold the final stream text into the typed prefix. For legacy engines the
/// final hypothesis is reconciled through WordStream; an ambiguous revision
/// is reported instead of overwriting the field.
fn apply_stream_final(
    commit_only: bool,
    words: &mut WordStream,
    final_text: &str,
    committed: &mut String,
) -> Result<(), String> {
    if commit_only {
        if crate::engine_manager::is_stream_decoder_loop(final_text) {
            return Err("decoder loop detected".into());
        }
        *committed = final_text.to_string();
        return Ok(());
    }
    match words.update(final_text, true) {
        WordUpdate::Appended(addition) => {
            committed.push_str(&addition);
            Ok(())
        }
        WordUpdate::Unchanged => Ok(()),
        WordUpdate::Ambiguous => Err("stream revision could not be anchored".into()),
    }
}

fn take_editor_cancel(editor: &mut Option<crate::live_editor::EditorSession>) -> bool {
    editor
        .as_mut()
        .is_some_and(|session| session.cancel_requested())
}

/// Join the finalized text and the tentative TinyASR suffix for the live
/// editor. Both TinyASR parts are trimmed by `render_words`, while legacy
/// streams already carry a leading space in `pending`.
fn live_editor_display(committed: &str, pending: &str) -> String {
    if committed.is_empty() {
        return pending.to_string();
    }
    if pending.is_empty() {
        return committed.to_string();
    }
    let left_space = committed.chars().last().is_some_and(char::is_whitespace);
    let right_space = pending.chars().next().is_some_and(char::is_whitespace);
    if left_space || right_space {
        format!("{committed}{pending}")
    } else {
        format!("{committed} {pending}")
    }
}

struct LiveEditorDelivery {
    raw_final: String,
    edited: String,
    outcome: crate::paste::PasteOutcome,
}

fn finish_live_editor_delivery(
    app: &AppHandle,
    editor: &mut crate::live_editor::EditorSession,
    raw_final: &str,
    target_window: isize,
) -> Option<LiveEditorDelivery> {
    let edited = editor.finish(app, raw_final)?;
    if target_window != 0 {
        let _ = crate::paste::focus_window(target_window);
    }
    std::thread::sleep(Duration::from_millis(150));
    let outcome = crate::paste::paste_transcript_ex(app, &edited, target_window);
    Some(LiveEditorDelivery {
        raw_final: raw_final.to_string(),
        edited,
        outcome,
    })
}

pub(crate) fn normalize_segment(samples: &mut [f32]) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 0.0005 && peak < 0.7 {
        let gain = (0.7 / peak).min(10.0);
        for s in samples.iter_mut() {
            *s = (*s * gain).clamp(-1.0, 1.0);
        }
    }
}

fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The text as one lowercase word without punctuation.
fn bare_word(text: &str) -> String {
    text.trim()
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

/// Fillers that short silence/noise tails make small ASR models emit, such
/// as "Ohh." or "Mm-hmm".
fn is_filler_word(word: &str) -> bool {
    matches!(
        word,
        "ohh"
            | "oh"
            | "ooh"
            | "hmm"
            | "mm-hmm"
            | "mm"
            | "mmm"
            | "uh"
            | "um"
            | "ah"
            | "eh"
            | "er"
            | "erm"
            | "э"
            | "эм"
            | "мм"
            | "ну"
            | "ага"
            | "угу"
    )
}

/// A bare acknowledgement is the phantom of a click plus a pause: it was
/// recognized as "Ок." (#663). It only marks a whole short clip as a phantom:
/// at the end of a longer transcript the same word is real speech.
fn is_bare_ack(word: &str) -> bool {
    matches!(word, "ok" | "okay" | "ок" | "окей")
}

/// Short silence/noise tails make small ASR models emit fillers such as
/// "Ohh." or "Mm-hmm", or a bare "ok". Drop those segments instead of
/// inserting them. This judges a whole clip; it must not trim words off a
/// longer transcript (#663).
pub(crate) fn is_short_hallucination(text: &str, samples: usize) -> bool {
    if samples > SAMPLE_RATE * 3 / 5 {
        return false;
    }
    let word = bare_word(text);
    is_filler_word(&word) || is_bare_ack(&word)
}

/// Stock phrases that small ASR models hallucinate on long silence or
/// background noise. Only applied to low-energy transcripts so normal
/// speech mentioning these words is unaffected.
pub(crate) fn is_common_hallucination(text: &str) -> bool {
    let normalized = text
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized.is_empty() {
        return false;
    }
    if matches!(
        normalized.as_str(),
        "спасибо за просмотр"
            | "спасибо за внимание"
            | "продолжение следует"
            | "thank you for watching"
            | "thanks for watching"
            | "please subscribe"
            | "subscribe to my channel"
    ) {
        return true;
    }
    ["субтитры сделал", "субтитры создавал", "редактор субтитров"]
        .iter()
        .any(|prefix| normalized.starts_with(prefix))
}

/// Remove a filler the model appended to a native streaming transcript. Only
/// fillers: a trailing "ок" is a word the user said, not a phantom.
fn strip_trailing_hallucination(text: &str) -> String {
    let trimmed = text.trim_end();
    let Some(cut) = trimmed.rfind(char::is_whitespace) else {
        return if is_filler_word(&bare_word(trimmed)) {
            String::new()
        } else {
            text.to_string()
        };
    };
    let last = trimmed[cut..].trim();
    if is_filler_word(&bare_word(last)) {
        trimmed[..cut].trim_end().to_string()
    } else {
        text.to_string()
    }
}

#[allow(clippy::too_many_arguments)]
/// The built-in text cleanup every streaming transcript gets before it is
/// used: the user dictionary, filler removal, spoken punctuation, snippets
/// and punctuation rules, each as `settings` switches it. Local and
/// deterministic, so it is safe to run on the History copy too (#442).
pub(crate) fn built_in_cleanup(
    app: &AppHandle,
    settings: &crate::settings::Settings,
    text: &str,
) -> String {
    let words = settings.custom_words.clone().unwrap_or_default();
    let fillers = settings.custom_filler_words.clone().unwrap_or_default();
    let learned_fixes = settings.learned_fixes.clone().unwrap_or_default();
    let date = crate::history::now_rfc3339();
    let date = date.get(..10).unwrap_or("").to_string();
    let snippets = settings.snippets.clone().unwrap_or_default();
    let needs_clipboard = snippets
        .iter()
        .any(|snippet| snippet.replacement.contains("{{clipboard}}"));
    let clipboard = if needs_clipboard {
        crate::paste::current_clipboard_text()
    } else {
        None
    };
    let snippet_vars = crate::snippets::Variables {
        clipboard: clipboard.as_deref(),
        date: &date,
        first_name: settings.profile_first_name.as_deref().unwrap_or(""),
        email: settings.profile_email.as_deref().unwrap_or(""),
    };
    let punct_language = settings
        .dictation_language
        .clone()
        .filter(|value| !value.trim().is_empty() && !value.eq_ignore_ascii_case("auto"))
        .or_else(|| settings.model_language.clone());
    let punct_rules = crate::punct_rules::load_for_language(app, punct_language.as_deref());
    let cleaned = crate::engine_manager::postprocess(
        text,
        &crate::engine_manager::CleanupOptions {
            custom_words: &words,
            custom_filler_words: &fillers,
            word_correction_threshold: settings
                .word_correction_threshold
                .unwrap_or(crate::engine_manager::DEFAULT_WORD_CORRECTION_THRESHOLD),
            remove_fillers: settings.remove_fillers.unwrap_or(true),
            trailing_space: false,
            voice_commands: settings.voice_commands.unwrap_or(true),
            snippets: &snippets,
            snippet_vars: &snippet_vars,
            punct_rules: &punct_rules,
            keep_paragraphs: settings.keep_paragraphs(),
            keep_bullets: settings.keep_bullets(),
            learned_fixes: &learned_fixes,
            numbers: crate::sentence_shape::NumberStyle::from_settings(settings),
        },
    );
    if settings.profanity_filter.unwrap_or(false) {
        crate::profanity::mask(&cleaned)
    } else {
        cleaned
    }
}

/// Speech-only cleanup for live captions (#505). Dictionary terms, filler
/// removal, learned fixes and number shaping are safe; snippets, `{{clipboard}}`,
/// profile/date variables and spoken commands are deliberately disabled so
/// media speech can never expand into clipboard or profile contents.
pub(crate) fn caption_cleanup(
    app: &AppHandle,
    settings: &crate::settings::Settings,
    text: &str,
) -> String {
    let punct_language = settings
        .dictation_language
        .clone()
        .filter(|value| !value.trim().is_empty() && !value.eq_ignore_ascii_case("auto"))
        .or_else(|| settings.model_language.clone());
    let punct_rules = crate::punct_rules::load_for_language(app, punct_language.as_deref());
    caption_cleanup_text(settings, &punct_rules, text)
}

pub(crate) fn caption_cleanup_text(
    settings: &crate::settings::Settings,
    punct_rules: &[crate::punct_rules::PunctRule],
    text: &str,
) -> String {
    let words = settings.custom_words.clone().unwrap_or_default();
    let fillers = settings.custom_filler_words.clone().unwrap_or_default();
    let learned_fixes = settings.learned_fixes.clone().unwrap_or_default();
    let cleaned = crate::engine_manager::postprocess(
        text,
        &crate::engine_manager::CleanupOptions {
            custom_words: &words,
            custom_filler_words: &fillers,
            word_correction_threshold: settings
                .word_correction_threshold
                .unwrap_or(crate::engine_manager::DEFAULT_WORD_CORRECTION_THRESHOLD),
            remove_fillers: settings.remove_fillers.unwrap_or(true),
            trailing_space: false,
            voice_commands: false,
            snippets: &[],
            snippet_vars: &crate::snippets::Variables::default(),
            punct_rules,
            keep_paragraphs: settings.keep_paragraphs(),
            keep_bullets: settings.keep_bullets(),
            learned_fixes: &learned_fixes,
            numbers: crate::sentence_shape::NumberStyle::from_settings(settings),
        },
    );
    if settings.profanity_filter.unwrap_or(false) {
        crate::profanity::mask(&cleaned)
    } else {
        cleaned
    }
}

fn finalize_segment(
    app: &AppHandle,
    pending: &mut Vec<f32>,
    has_speech: bool,
    target_window: isize,
    cancelled: &AtomicBool,
    all_samples: &mut Vec<f32>,
    total_samples: &mut u64,
    truncated: &mut bool,
    source_all: &mut String,
    translation_all: &mut String,
    short_warning: &mut Option<String>,
    settings: &crate::settings::Settings,
    target: &str,
    editor: Option<&mut crate::live_editor::EditorSession>,
    live_raw: &mut String,
    phrase_insert_status: &mut Option<String>,
    phrase_insert_reason: &mut Option<String>,
) -> bool {
    let policy = settings.utterance_policy();
    let analysis = vd_core::audio::utterance::analyze_utterance(pending, policy);
    // The adaptive VAD is authoritative for quiet microphones: if it heard
    // speech, do not discard the segment on the fixed absolute threshold.
    let class =
        if analysis.class == vd_core::audio::utterance::UtteranceClass::Silence && has_speech {
            vd_core::audio::utterance::UtteranceClass::ShortSpeech
        } else {
            analysis.class
        };
    if class == vd_core::audio::utterance::UtteranceClass::Silence {
        pending.clear();
        return true;
    }
    if class == vd_core::audio::utterance::UtteranceClass::ShortSpeech {
        *short_warning = Some(format!(
            "short_utterance: active_ms={} min_speech_ms={}",
            analysis.active_ms, policy.min_speech_ms
        ));
    }
    let mut samples = std::mem::take(pending);
    normalize_segment(&mut samples);
    let segment_len = samples.len();
    if extend_history_audio(all_samples, &samples, total_samples, truncated) {
        log::warn!("streaming: history audio capped at 10 minutes");
        let _ = app.emit("streaming-audio-truncated", *total_samples / 16_000);
    }

    let em = app.state::<crate::engine_manager::EngineManager>();
    // The idle timer may have unloaded the worker; reload transparently so a
    // streaming phrase is not lost after a long pause.
    let model_path = {
        let g = match em.inner.lock() {
            Ok(g) => g,
            Err(_) => {
                log::warn!("streaming: engine state poisoned");
                return false;
            }
        };
        g.model_path.clone()
    };
    if let Some(path) = model_path {
        if let Err(e) = crate::engine_manager::ensure_model(app, &em, path) {
            log::warn!("streaming: model reload failed: {e}");
            return false;
        }
    }
    // Pure worker transcription: no paste, no history entry, no overlay.
    // The streaming session owns insertion and records one history entry
    // for the whole dictation.
    let text = match crate::engine_manager::transcribe_clip_only(&em, &samples) {
        Ok(t) if !t.trim().is_empty() => t.trim().to_string(),
        Ok(_) => return true,
        Err(e) => {
            log::warn!("streaming: segment transcription failed: {e}");
            return false;
        }
    };
    let cleaned = built_in_cleanup(app, settings, &text);
    if is_short_hallucination(&cleaned, segment_len)
        && class == vd_core::audio::utterance::UtteranceClass::ShortSpeech
    {
        log::info!(
            "streaming: dropped short phantom phrase ({} chars, {} samples)",
            cleaned.chars().count(),
            segment_len
        );
        return true;
    }
    let mut translated: Option<String> = None;
    if settings.translate_to_english.unwrap_or(false) {
        let source_lang = settings
            .translate_from
            .clone()
            .filter(|v| v != "auto" && !v.is_empty());
        let mt_source = source_lang
            .clone()
            .or_else(|| {
                settings
                    .dictation_language
                    .clone()
                    .filter(|v| !v.is_empty() && v != "auto")
            })
            .or_else(|| settings.model_language.clone())
            .unwrap_or_else(|| "auto".into());
        translated = crate::translation_mt::translate(&cleaned, &mt_source, target);
        if translated.is_none() && target == "en" {
            if let Ok(t) = crate::engine_manager::translate_samples(
                app,
                &em,
                &samples,
                &cleaned,
                source_lang.as_deref(),
            ) {
                if !t.trim().is_empty() {
                    translated = Some(t.trim().to_string());
                }
            }
        }
        if translated.is_none() && settings.allow_remote_translate_fallback.unwrap_or(false) {
            translated = crate::postprocess::translate(&cleaned, target, settings);
        }
        if translated.is_none() {
            log::warn!(
                "streaming: translation to {target} unavailable; keeping source (remote fallback disabled)"
            );
        }
    }

    let out = one_line(translated.as_deref().unwrap_or(&cleaned));
    if out.is_empty() {
        return true;
    }
    log::info!(
        "streaming: segment {} samples -> {} chars, translated={}",
        segment_len,
        out.chars().count(),
        translated.is_some()
    );
    // Type the phrase immediately; never press Enter. A trailing space keeps
    // consecutive finalized phrases separated in the focused field.
    if cancelled.load(Ordering::Relaxed) {
        log::info!("streaming: phrase dropped after cancel");
        return true;
    }
    if let Some(editor) = editor {
        // Live editor owns the draft; the phrase is appended to the raw
        // stream and reconciled with any manual edits before being shown.
        if !live_raw.is_empty() {
            live_raw.push(' ');
        }
        live_raw.push_str(&out);
        editor.update(app, live_raw);
        append_history_pair(&cleaned, translated.as_deref(), source_all, translation_all);
        return true;
    }
    if target_window != 0 && crate::paste::foreground_window() != target_window {
        log::warn!("streaming: foreground changed; phrase not inserted");
        // The phrase was recognized, so it still belongs to the session
        // history; only the insertion is skipped.
        append_history_pair(&cleaned, translated.as_deref(), source_all, translation_all);
        return false;
    }
    let insertion_policy = crate::insert_protocol::InsertionPolicy::from_settings(settings);
    let (outcome, typed) =
        type_phrase_reliable(&format!("{out} "), &insertion_policy, target_window);
    // History keeps what was recognized, both sides of a translation pair in
    // full (#443); how much of it reached the app is tracked separately.
    append_history_pair(&cleaned, translated.as_deref(), source_all, translation_all);
    match outcome {
        crate::paste::TypeOutcome::Full => true,
        // A partly written phrase is not a success: the rest is either still
        // missing or unconfirmed, so it gets the same fallback as a failed
        // one instead of being reported as inserted (#665).
        crate::paste::TypeOutcome::Partial | crate::paste::TypeOutcome::Failed => {
            if outcome == crate::paste::TypeOutcome::Partial {
                log::warn!(
                    "streaming: phrase not confirmed by the target ({typed} chars of {})",
                    out.chars().count() + 1
                );
            } else {
                log::warn!("streaming: SendInput failed; phrase not inserted (elevated window?)");
            }
            let reason = crate::paste::take_last_type_stop()
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if outcome == crate::paste::TypeOutcome::Partial {
                        "write_unconfirmed".to_string()
                    } else {
                        "send_input_failed".to_string()
                    }
                });
            let fallback_text = format!("{out} ");
            match insertion_policy.on_unverifiable {
                crate::insert_protocol::OnUnverifiable::Panel => {
                    let _ = crate::result_panel::show(app, &fallback_text, Some("insert_stopped"));
                }
                crate::insert_protocol::OnUnverifiable::Clipboard => {
                    match crate::paste::copy_to_clipboard(&fallback_text) {
                        Ok(()) => log::info!("streaming: phrase placed on the clipboard"),
                        Err(ce) => log::warn!("streaming: clipboard write failed: {ce}"),
                    }
                    let _ = crate::paste_fallback::open_fallback_app(&fallback_text, settings);
                }
                crate::insert_protocol::OnUnverifiable::Block => {}
            }
            let msg = match insertion_policy.on_unverifiable {
                crate::insert_protocol::OnUnverifiable::Panel => crate::overlay::localized_message(
                    app,
                    "Вставка остановлена — текст в панели",
                    "Insertion stopped — transcript is in the panel",
                ),
                crate::insert_protocol::OnUnverifiable::Clipboard => {
                    crate::overlay::localized_message(
                        app,
                        "Вставка остановлена — текст в буфере обмена",
                        "Insertion stopped — transcript is on the clipboard",
                    )
                }
                crate::insert_protocol::OnUnverifiable::Block => crate::overlay::localized_message(
                    app,
                    "Вставка остановлена",
                    "Insertion stopped",
                ),
            };
            crate::notices::publish(
                app,
                "insert.stopped",
                "warning",
                &msg,
                serde_json::json!({
                    "reason": reason,
                    "fallback": insertion_policy.on_unverifiable.as_str(),
                }),
                12_000,
            );
            crate::overlay::set_state(app, "error", None, Some(&msg));
            *phrase_insert_status = Some("insert_failed".into());
            *phrase_insert_reason = Some(reason);
            false
        }
    }
}

/// Add one recognized phrase to the session's History text: the whole
/// phrase on both sides of a translation pair. What reached the app is
/// tracked separately, so a partly typed phrase never stores a truncated
/// source next to a complete translation (#443).
fn append_history_pair(
    cleaned: &str,
    translated: Option<&str>,
    source_all: &mut String,
    translation_all: &mut String,
) {
    if cleaned.trim().is_empty() {
        return;
    }
    if !source_all.is_empty() {
        source_all.push(' ');
    }
    source_all.push_str(cleaned.trim());
    if let Some(t) = translated.map(str::trim).filter(|t| !t.is_empty()) {
        if !translation_all.is_empty() {
            translation_all.push(' ');
        }
        translation_all.push_str(t);
    }
}

/// How much of the recognition result reached the target app. Tracked
/// separately from the recognition result: a recovered text is not a
/// delivered text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InsertState {
    /// Nothing was typed for this session yet.
    NotAttempted,
    /// Everything committed so far is in the target app.
    Full,
    /// Only the first `typed_chars` characters arrived.
    Partial,
    /// The last insertion attempt failed outright.
    Failed,
}

/// What to do when the batch salvage produced a longer text after the live
/// insertion failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SalvagePlan {
    /// Nothing was typed: deliver the whole batch text.
    DeliverBatch,
    /// The batch starts with exactly what was typed: deliver only the tail,
    /// so nothing already on screen is repeated.
    DeliverTail,
    /// The batch diverges from what was typed: it cannot be appended safely.
    /// Keep it on the clipboard and stay in the error state.
    Clipboard,
    /// The batch is not an improvement: keep the previous error.
    KeepError,
}

/// Decide how a salvaged batch text can be delivered given what the live
/// stream already typed. The typed prefix must match the batch character by
/// character; anything else would corrupt the text in the target app.
fn plan_after_salvage(typed_chars: usize, committed: &str, batch: &str) -> SalvagePlan {
    if batch.chars().count() <= committed.chars().count() {
        return SalvagePlan::KeepError;
    }
    if typed_chars == 0 {
        return SalvagePlan::DeliverBatch;
    }
    let typed_matches = committed
        .chars()
        .take(typed_chars)
        .zip(batch.chars())
        .all(|(a, b)| a == b)
        && batch.chars().nth(typed_chars).is_some();
    if typed_matches {
        SalvagePlan::DeliverTail
    } else {
        SalvagePlan::Clipboard
    }
}

fn insert_committed(
    text: &str,
    typed_chars: &mut usize,
    target_window: isize,
    cancel: &AtomicBool,
    policy: &crate::insert_protocol::InsertionPolicy,
) -> Result<bool, String> {
    if target_window != 0 && crate::paste::foreground_window() != target_window {
        return Err("foreground changed".into());
    }
    let total = text.chars().count();
    if total <= *typed_chars {
        return Ok(true);
    }
    let suffix: Vec<char> = text.chars().skip(*typed_chars).collect();
    if suffix.is_empty() {
        return Ok(true);
    }
    // Type in small pieces so Escape can stop a long committed jump instead of
    // finishing the whole suffix after the user cancelled.
    const CHUNK_CHARS: usize = 16;
    let mut offset = 0usize;
    while offset < suffix.len() {
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let end = (offset + CHUNK_CHARS).min(suffix.len());
        let part: String = suffix[offset..end].iter().collect();
        let part_len = end - offset;
        match crate::paste::type_stream_text(&part, policy, target_window) {
            (crate::paste::TypeOutcome::Full, _) => {
                *typed_chars += part_len;
            }
            (crate::paste::TypeOutcome::Partial, typed) => {
                // The write went in, but the target did not confirm it
                // (#665). Count what was written so nothing repeats it, then
                // stop: more text in an unconfirmed field may be duplicated
                // or cut. The caller applies its fallback policy.
                *typed_chars += typed;
                return Err(stopped_after_write());
            }
            (crate::paste::TypeOutcome::Failed, _) => {
                return Err(match crate::paste::take_last_type_stop() {
                    Some(reason) => format!("insert stopped: {reason}"),
                    None => "SendInput failed".into(),
                });
            }
        }
        offset = end;
    }
    Ok(true)
}

/// The failure of an insertion whose text was written but not confirmed by
/// the target. Salving such a stop must not type the tail again: the field
/// already holds the text (#665).
const STOP_AFTER_WRITE: &str = "insert stopped: write_unconfirmed";

fn stopped_after_write() -> String {
    match crate::paste::take_last_type_stop() {
        Some(reason) => format!("insert stopped: {reason}"),
        None => STOP_AFTER_WRITE.to_string(),
    }
}

/// Whether an insertion failed after its text had reached the target, so a
/// later retry would repeat what is already there.
fn stopped_after_a_write(failure: &Option<String>) -> bool {
    failure.as_deref().is_some_and(|e| {
        e == STOP_AFTER_WRITE
            || e.strip_prefix("insert stopped: ")
                == Some(crate::insert_protocol::StopReason::VerifyMismatch.as_str())
    })
}

/// Fold the attempts of [`type_phrase_reliable`]: each item is the outcome of
/// one write on the text that still remained. A complete write after a
/// partial one is still partial: the earlier part was never confirmed, and
/// an empty remainder has nothing left to retry (#665).
fn phrase_outcome(
    total: usize,
    attempts: &[(crate::paste::TypeOutcome, usize)],
) -> (crate::paste::TypeOutcome, usize) {
    let mut typed_total = 0usize;
    let mut partial_seen = false;
    for (outcome, typed) in attempts {
        match outcome {
            crate::paste::TypeOutcome::Full => {
                return if partial_seen {
                    // The retry wrote the rest of the phrase; the outcome
                    // stays partial because the first part is unconfirmed.
                    (crate::paste::TypeOutcome::Partial, typed_total + typed)
                } else {
                    (crate::paste::TypeOutcome::Full, total)
                };
            }
            crate::paste::TypeOutcome::Partial => {
                partial_seen = true;
                typed_total += typed;
            }
            crate::paste::TypeOutcome::Failed => {
                return (crate::paste::TypeOutcome::Failed, typed_total);
            }
        }
    }
    (crate::paste::TypeOutcome::Partial, typed_total)
}

/// Retry a phrase suffix after a partial write. Returns the outcome and the
/// number of characters the target is known to have accepted.
fn type_phrase_reliable(
    text: &str,
    policy: &crate::insert_protocol::InsertionPolicy,
    target_window: isize,
) -> (crate::paste::TypeOutcome, usize) {
    let total = text.chars().count();
    let mut remaining = text.to_string();
    let mut attempts = Vec::new();
    for _ in 0..3 {
        if remaining.is_empty() {
            break;
        }
        let outcome = crate::paste::type_stream_text(&remaining, policy, target_window);
        if let (crate::paste::TypeOutcome::Partial, typed) = outcome {
            remaining = remaining.chars().skip(typed).collect();
        }
        let stop = matches!(
            outcome,
            (crate::paste::TypeOutcome::Full, _) | (crate::paste::TypeOutcome::Failed, _)
        );
        attempts.push(outcome);
        if stop {
            break;
        }
    }
    if attempts.is_empty() {
        return (crate::paste::TypeOutcome::Full, 0);
    }
    phrase_outcome(total, &attempts)
}

fn append_history_audio(
    all_samples: &mut Vec<f32>,
    samples: &[f32],
    total_samples: &mut u64,
    truncated: &mut bool,
    cap: usize,
) -> bool {
    *total_samples += samples.len() as u64;
    if all_samples.len() >= cap {
        return false;
    }
    let take = (cap - all_samples.len()).min(samples.len());
    all_samples.extend_from_slice(&samples[..take]);
    if take < samples.len() && !*truncated {
        *truncated = true;
        return true;
    }
    false
}

/// Reload the persisted active model into the (possibly respawned)
/// worker so a streaming session survives an idle unload or a crash.
fn reload_stream_model(
    app: &AppHandle,
    em: &crate::engine_manager::EngineManager,
    vocabulary: &[String],
    language: Option<&str>,
) -> Result<(), String> {
    let path = crate::settings::load(app)
        .active_model
        .ok_or("no active model")?;
    if !std::path::Path::new(&path).is_file() {
        return Err("model file missing".into());
    }
    crate::engine_manager::ensure_model(app, em, path)?;
    // Re-open the native stream: after a failed stream command the worker
    // returned to its main loop and no longer has an active stream session.
    crate::engine_manager::stream_begin(app, em, vocabulary, language)
}

fn extend_history_audio(
    all_samples: &mut Vec<f32>,
    samples: &[f32],
    total_samples: &mut u64,
    truncated: &mut bool,
) -> bool {
    append_history_audio(
        all_samples,
        samples,
        total_samples,
        truncated,
        MAX_SESSION_SAMPLES,
    )
}

fn end_word_triggered(
    text: &str,
    words: &std::collections::BTreeMap<String, Vec<String>>,
    language: Option<&str>,
    stop_reason: &mut Option<&'static str>,
    stop: &AtomicBool,
) -> bool {
    let Some(term) = crate::end_word::detect(text, words, language) else {
        return false;
    };
    if stop.load(Ordering::Relaxed) {
        return false;
    }
    log::info!("streaming: end word '{term}' detected");
    *stop_reason = Some("end_word");
    stop.store(true, Ordering::Relaxed);
    true
}

#[allow(clippy::too_many_arguments)]
fn apply_recovered_feed(
    app: &AppHandle,
    editor_session: &mut Option<crate::live_editor::EditorSession>,
    commit_only: bool,
    word_stream: &mut WordStream,
    committed: &mut String,
    typed_chars: &mut usize,
    target_window: isize,
    cancel: &AtomicBool,
    insertion_policy: &crate::insert_protocol::InsertionPolicy,
    text: &str,
    tentative: &str,
) -> Result<(), String> {
    let pending = update_stream_text(commit_only, word_stream, text, tentative, committed);
    let _ = app.emit("stream-preview", &pending);
    if crate::engine_manager::is_stream_decoder_loop(committed) {
        return Err("decoder loop detected".into());
    }
    if cancel.load(Ordering::Relaxed) || take_editor_cancel(editor_session) {
        cancel.store(true, Ordering::Relaxed);
        return Ok(());
    }
    if let Some(editor) = editor_session.as_mut() {
        let raw_display = live_editor_display(committed, &pending);
        editor.update(app, &raw_display);
    } else {
        insert_committed(
            committed,
            typed_chars,
            target_window,
            cancel,
            insertion_policy,
        )?;
    }
    Ok(())
}

fn run_stream(
    app: &AppHandle,
    stop: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    reason: Arc<Mutex<Option<&'static str>>>,
    target_window: isize,
    target_exe: &str,
) -> Result<(), String> {
    let am = app.state::<crate::audio_manager::AudioManager>();
    let settings = crate::settings::load(app);
    let insertion_policy = crate::insert_protocol::InsertionPolicy::from_settings(&settings);
    let em = app.state::<crate::engine_manager::EngineManager>();
    // The app the session was started in decides about History.
    // The app captured when the session started; only a session without a
    // captured target falls back to the current foreground app.
    let target_exe = if target_exe.is_empty() {
        crate::app_modes::target_exe(target_window)
    } else {
        target_exe.to_string()
    };
    let vocabulary = crate::dictionary::decode_terms(
        &settings.custom_words.clone().unwrap_or_default(),
        settings.vocabulary_bias_strength(),
    );
    let language = settings
        .dictation_language
        .clone()
        .filter(|v| !v.is_empty() && v != "auto");
    crate::engine_manager::stream_begin(app, &em, &vocabulary, language.as_deref())?;
    // Use the model actually loaded in the worker, not just the persisted
    // selection: they can differ briefly during a model switch.
    let commit_only = {
        let g = em.inner.lock().map_err(|_| "engine state poisoned")?;
        g.model_path
            .as_deref()
            .is_some_and(crate::tinyasr_engine::is_tinyasr_path)
    };
    let live_editor_mode = settings.live_editor.unwrap_or(false);
    let tail_words = settings.reconcile_tail_words.unwrap_or(6).clamp(1, 12) as usize;
    let mut editor_session = if live_editor_mode {
        match crate::live_editor::EditorSession::start(app, tail_words) {
            Ok(session) => Some(session),
            Err(e) => {
                log::warn!("streaming: live editor unavailable ({e}); typing directly");
                None
            }
        }
    } else {
        None
    };

    let mut all_samples: Vec<f32> = Vec::new();
    let mut total_samples = 0u64;
    let mut truncated = false;
    let mut typed_chars = 0usize;
    let mut committed = String::new();
    let mut word_stream = WordStream::new();
    let mut failure: Option<String> = None;
    // Only a stream_feed error can be retried transparently. Loop, insert
    // and capture failures need batch salvage instead of a fresh stream.
    let mut recover_stream = false;
    let mut retry_samples: Option<Vec<f32>> = None;
    let mut recovery_tail: Vec<f32> = Vec::new();
    let mut stream_ended_ok = false;
    let mut stop_reason: Option<&'static str> = None;
    let end_words =
        crate::settings::sanitize_end_words(settings.end_words.clone().unwrap_or_default());
    // Explicit dictation language scopes the list; auto searches all
    // configured languages (the streaming worklet has no detected code yet).
    let end_language = settings
        .dictation_language
        .clone()
        .filter(|value| !value.is_empty() && value != "auto");
    let session_started = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if session_over_limit(session_started.elapsed()) {
            log::warn!("streaming: session reached the 30-minute limit");
            stop_reason = Some("limit");
            stop.store(true, Ordering::Relaxed);
            break;
        }
        if take_editor_cancel(&mut editor_session) {
            cancel.store(true, Ordering::Relaxed);
            break;
        }
        match crate::audio_manager::drain_stream(&am) {
            Ok((samples, _)) => {
                if !samples.is_empty() {
                    if extend_history_audio(
                        &mut all_samples,
                        &samples,
                        &mut total_samples,
                        &mut truncated,
                    ) {
                        log::warn!("streaming: history audio capped at 10 minutes");
                        let _ = app.emit("streaming-audio-truncated", total_samples / 16_000);
                    }
                    match crate::engine_manager::stream_feed(&em, &samples) {
                        Ok((text, tentative)) => {
                            let pending = update_stream_text(
                                commit_only,
                                &mut word_stream,
                                &text,
                                &tentative,
                                &mut committed,
                            );
                            // Live mode shows only the uncommitted suffix.
                            let _ = app.emit("stream-preview", &pending);
                            if crate::engine_manager::is_stream_decoder_loop(&committed) {
                                failure = Some("decoder loop detected".into());
                                break;
                            }
                            if cancel.load(Ordering::Relaxed) {
                                break;
                            }
                            if let Some(editor) = editor_session.as_mut() {
                                let raw_display = live_editor_display(&committed, &pending);
                                editor.update(app, &raw_display);
                            } else if let Err(e) = insert_committed(
                                &committed,
                                &mut typed_chars,
                                target_window,
                                &cancel,
                                &insertion_policy,
                            ) {
                                failure = Some(e);
                                break;
                            }
                            if cancel.load(Ordering::Relaxed) {
                                break;
                            }
                            if end_word_triggered(
                                &committed,
                                &end_words,
                                end_language.as_deref(),
                                &mut stop_reason,
                                &stop,
                            ) {
                                break;
                            }
                        }
                        Err(e) => {
                            if cancel.load(Ordering::Relaxed)
                                || take_editor_cancel(&mut editor_session)
                            {
                                cancel.store(true, Ordering::Relaxed);
                                break;
                            }
                            if commit_only {
                                // A restarted commit-only stream would start
                                // from an empty prefix that cannot be
                                // reconciled with text already typed; let the
                                // batch salvage below deliver the full audio.
                                failure = Some(e);
                                break;
                            }
                            // A respawned worker starts without a model.
                            // One transparent reload attempt keeps the
                            // rest of the dictation from being lost.
                            retry_samples = Some(samples.clone());
                            if reload_stream_model(app, &em, &vocabulary, language.as_deref())
                                .is_ok()
                            {
                                match crate::engine_manager::stream_feed(&em, &samples) {
                                    Ok((text, tentative)) => {
                                        retry_samples = None;
                                        let pending = update_stream_text(
                                            commit_only,
                                            &mut word_stream,
                                            &text,
                                            &tentative,
                                            &mut committed,
                                        );
                                        let _ = app.emit("stream-preview", &pending);
                                        if crate::engine_manager::is_stream_decoder_loop(&committed)
                                        {
                                            failure = Some("decoder loop detected".into());
                                            break;
                                        }
                                        if cancel.load(Ordering::Relaxed)
                                            || take_editor_cancel(&mut editor_session)
                                        {
                                            cancel.store(true, Ordering::Relaxed);
                                            break;
                                        }
                                        if let Some(editor) = editor_session.as_mut() {
                                            let raw_display =
                                                live_editor_display(&committed, &pending);
                                            editor.update(app, &raw_display);
                                        } else if let Err(e2) = insert_committed(
                                            &committed,
                                            &mut typed_chars,
                                            target_window,
                                            &cancel,
                                            &insertion_policy,
                                        ) {
                                            failure = Some(e2);
                                            break;
                                        }
                                        if cancel.load(Ordering::Relaxed) {
                                            break;
                                        }
                                        if end_word_triggered(
                                            &committed,
                                            &end_words,
                                            end_language.as_deref(),
                                            &mut stop_reason,
                                            &stop,
                                        ) {
                                            break;
                                        }
                                    }
                                    Err(e2) => {
                                        if cancel.load(Ordering::Relaxed)
                                            || take_editor_cancel(&mut editor_session)
                                        {
                                            cancel.store(true, Ordering::Relaxed);
                                            break;
                                        }
                                        failure = Some(e2);
                                        recover_stream = true;
                                        break;
                                    }
                                }
                            } else {
                                failure = Some(e);
                                recover_stream = true;
                                break;
                            }
                        }
                    }
                }
            }
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    }

    if !cancel.load(Ordering::Relaxed) && stop_reason.is_none() && stop.load(Ordering::Relaxed) {
        stop_reason = Some(
            reason
                .lock()
                .ok()
                .and_then(|current| *current)
                .unwrap_or("hotkey"),
        );
    }
    if take_editor_cancel(&mut editor_session) {
        cancel.store(true, Ordering::Relaxed);
    }
    if cancel.load(Ordering::Relaxed) {
        if let Some(editor) = editor_session.as_mut() {
            editor.abort(app);
        }
        crate::engine_manager::stream_cancel(&em);
        let _ = crate::audio_manager::cancel_capture(app, &am);
        crate::overlay::set_state(app, "hidden", None, None);
        log::info!("streaming: stream cancelled");
        return Ok(());
    }

    if let Ok((samples, _)) = crate::audio_manager::drain_stream(&am) {
        if !samples.is_empty() {
            if extend_history_audio(
                &mut all_samples,
                &samples,
                &mut total_samples,
                &mut truncated,
            ) {
                log::warn!("streaming: history audio capped at 10 minutes");
                let _ = app.emit("streaming-audio-truncated", total_samples / 16_000);
            }
            if failure.is_none() {
                match crate::engine_manager::stream_feed(&em, &samples) {
                    Ok((text, tentative)) => {
                        if let Err(error) = apply_recovered_feed(
                            app,
                            &mut editor_session,
                            commit_only,
                            &mut word_stream,
                            &mut committed,
                            &mut typed_chars,
                            target_window,
                            &cancel,
                            &insertion_policy,
                            &text,
                            &tentative,
                        ) {
                            failure = Some(error);
                        }
                    }
                    Err(error) => log::warn!("streaming: final drained feed failed: {error}"),
                }
            } else if recover_stream && !commit_only {
                recovery_tail.extend_from_slice(&samples);
            }
        }
    }
    if failure.is_some() && recover_stream && !commit_only {
        // Retry the chunk that failed once after a model reload. Clearing
        // `failure` without re-feeding the audio lost the failed chunk; keep
        // the error for batch salvage unless the retry actually succeeded.
        if let Some(samples) = retry_samples.take() {
            if reload_stream_model(app, &em, &vocabulary, language.as_deref()).is_ok() {
                match crate::engine_manager::stream_feed(&em, &samples) {
                    Ok((text, tentative)) => match apply_recovered_feed(
                        app,
                        &mut editor_session,
                        commit_only,
                        &mut word_stream,
                        &mut committed,
                        &mut typed_chars,
                        target_window,
                        &cancel,
                        &insertion_policy,
                        &text,
                        &tentative,
                    ) {
                        Ok(()) => failure = None,
                        Err(error) => failure = Some(error),
                    },
                    Err(error) => failure = Some(error),
                }
            }
        }
        // Audio that arrived after the failed feed was drained while the
        // worker was being reloaded; feed it too when the retry succeeded.
        if failure.is_none() && !cancel.load(Ordering::Relaxed) && !recovery_tail.is_empty() {
            let tail = std::mem::take(&mut recovery_tail);
            match crate::engine_manager::stream_feed(&em, &tail) {
                Ok((text, tentative)) => match apply_recovered_feed(
                    app,
                    &mut editor_session,
                    commit_only,
                    &mut word_stream,
                    &mut committed,
                    &mut typed_chars,
                    target_window,
                    &cancel,
                    &insertion_policy,
                    &text,
                    &tentative,
                ) {
                    Ok(()) => failure = None,
                    Err(error) => failure = Some(error),
                },
                Err(error) => failure = Some(error),
            }
        }
    }
    let _ = crate::audio_manager::stop_capture(app, &am);
    let mut spool_session = None;
    if let Ok(crate::engine_manager::LastClip {
        samples: tail,
        spool_session: session,
        ..
    }) = crate::engine_manager::take_last_clip(&am)
    {
        spool_session = session;
        if !tail.is_empty() {
            if extend_history_audio(&mut all_samples, &tail, &mut total_samples, &mut truncated) {
                log::warn!("streaming: history audio capped at 10 minutes");
                let _ = app.emit("streaming-audio-truncated", total_samples / 16_000);
            }
            if failure.is_none() {
                match crate::engine_manager::stream_feed(&em, &tail) {
                    Ok((text, tentative)) => {
                        if let Err(error) = apply_recovered_feed(
                            app,
                            &mut editor_session,
                            commit_only,
                            &mut word_stream,
                            &mut committed,
                            &mut typed_chars,
                            target_window,
                            &cancel,
                            &insertion_policy,
                            &text,
                            &tentative,
                        ) {
                            failure = Some(error);
                        }
                    }
                    Err(error) => log::warn!("streaming: final tail feed failed: {error}"),
                }
            } else if recover_stream && !commit_only {
                recovery_tail.extend_from_slice(&tail);
            }
        }
    }
    if failure.is_none() {
        match crate::engine_manager::stream_end(&em) {
            Ok(final_text) => {
                stream_ended_ok = true;
                if !final_text.trim().is_empty() {
                    if let Err(e) = apply_stream_final(
                        commit_only,
                        &mut word_stream,
                        &final_text,
                        &mut committed,
                    ) {
                        failure = Some(e);
                    }
                }
            }
            Err(e) => failure = Some(e),
        }
    }
    if take_editor_cancel(&mut editor_session) {
        cancel.store(true, Ordering::Relaxed);
    }
    if cancel.load(Ordering::Relaxed) {
        if let Some(editor) = editor_session.as_mut() {
            editor.abort(app);
        }
        crate::engine_manager::stream_cancel(&em);
        if let Some(session) = spool_session {
            crate::recovery::discard_session(session);
        }
        crate::overlay::set_state(app, "hidden", None, None);
        log::info!("streaming: stream cancelled before final insert");
        return Ok(());
    }
    let mut insert_state = InsertState::NotAttempted;
    let mut raw_final_override: Option<String> = None;
    let mut final_text_override: Option<String> = None;
    let mut paste_status_override: Option<String> = None;
    let mut paste_reason_override: Option<String> = None;
    let mut delivery_failed = false;
    if failure.is_none() && !cancel.load(Ordering::Relaxed) {
        if let Some(editor) = editor_session.as_mut() {
            let raw_final = strip_trailing_hallucination(committed.trim()).to_string();
            if let Some(delivery) =
                finish_live_editor_delivery(app, editor, &raw_final, target_window)
            {
                raw_final_override = Some(delivery.raw_final);
                final_text_override = Some(delivery.edited);
                paste_status_override = delivery.outcome.insert_status.clone();
                if delivery.outcome.inserted {
                    insert_state = InsertState::Full;
                } else {
                    insert_state = InsertState::Failed;
                    delivery_failed = true;
                    paste_reason_override = delivery.outcome.insert_reason;
                }
            } else {
                crate::overlay::set_state(app, "hidden", None, None);
                if let Some(session) = spool_session {
                    crate::recovery::discard_session(session);
                }
                log::info!("streaming: live editor cancelled");
                return Ok(());
            }
        } else {
            match insert_committed(
                &committed,
                &mut typed_chars,
                target_window,
                &cancel,
                &insertion_policy,
            ) {
                Ok(true) => insert_state = InsertState::Full,
                Ok(false) => {
                    insert_state = InsertState::Partial;
                    failure = Some("only part of the text was inserted".into());
                }
                Err(e) => {
                    insert_state = InsertState::Failed;
                    failure = Some(e);
                }
            }
        }
    }

    if cancel.load(Ordering::Relaxed) {
        if let Some(editor) = editor_session.as_mut() {
            editor.abort(app);
        }
        crate::engine_manager::stream_cancel(&em);
        if let Some(session) = spool_session {
            crate::recovery::discard_session(session);
        }
        crate::overlay::set_state(app, "hidden", None, None);
        log::info!("streaming: stream cancelled during final insertion");
        return Ok(());
    }

    // A failed stream leaves the worker inside its stream loop. Close that
    // session first so the batch salvage command is not rejected as an
    // unknown stream command. If stream_end already ran, the worker is back
    // in its main loop and there is nothing to cancel.
    if failure.is_some() && !stream_ended_ok {
        crate::engine_manager::stream_cancel(&em);
    }

    // Salvage: if streaming failed but audio was captured, fall back to
    // batch transcription of the whole session. A recovered text only
    // counts when it is actually delivered to the target app; what was
    // already typed is never repeated (idea #306). An insertion that stopped
    // because the target did not confirm a write is not salved at all: the
    // text is in the field, and only the fallback policy may handle it
    // (#665).
    if failure.is_some() && !all_samples.is_empty() && !stopped_after_a_write(&failure) {
        let mgr = app.state::<crate::engine_manager::EngineManager>();
        // A crashed/respawned worker starts without a model; reload the
        // persisted active model before sending the salvage transcribe.
        let salvage_ready = match crate::engine_manager::ensure_active_model(app, &mgr) {
            Ok(_) => true,
            Err(e) => {
                log::warn!("streaming: salvage model reload failed: {e}");
                false
            }
        };
        if salvage_ready {
            if let Ok(batch_text) = crate::engine_manager::transcribe_clip_only(&mgr, &all_samples)
            {
                let batch = batch_text.trim();
                if !batch.is_empty() {
                    if editor_session.is_some() {
                        log::info!(
                            "streaming: salvage batch transcription for live editor ({} chars)",
                            batch.chars().count()
                        );
                        committed = batch.to_string();
                        failure = None;
                    } else {
                        match plan_after_salvage(typed_chars, &committed, batch) {
                            SalvagePlan::DeliverBatch | SalvagePlan::DeliverTail => {
                                log::info!(
                                "streaming: salvage batch transcription, {} chars vs streamed {}",
                                batch.chars().count(),
                                committed.chars().count()
                            );
                                match insert_committed(
                                    batch,
                                    &mut typed_chars,
                                    target_window,
                                    &cancel,
                                    &insertion_policy,
                                ) {
                                    Ok(true) => {
                                        committed = batch.to_string();
                                        insert_state = InsertState::Full;
                                        failure = None;
                                    }
                                    Ok(false) => {
                                        committed = batch.to_string();
                                        insert_state = InsertState::Partial;
                                    }
                                    Err(e) => {
                                        committed = batch.to_string();
                                        insert_state = InsertState::Failed;
                                        failure = Some(e);
                                    }
                                }
                            }
                            SalvagePlan::Clipboard => {
                                log::info!(
                                "streaming: salvage text diverges from what was typed; keeping it on the clipboard"
                            );
                                if let Err(e) = crate::paste::copy_to_clipboard(batch) {
                                    log::warn!("streaming: salvage clipboard write failed: {e}");
                                }
                                committed = batch.to_string();
                            }
                            SalvagePlan::KeepError => {}
                        }
                    }
                }
            }
        }
    }
    if cancel.load(Ordering::Relaxed) {
        if let Some(editor) = editor_session.as_mut() {
            editor.abort(app);
        }
        crate::engine_manager::stream_cancel(&em);
        if let Some(session) = spool_session {
            crate::recovery::discard_session(session);
        }
        crate::overlay::set_state(app, "hidden", None, None);
        log::info!("streaming: stream cancelled during salvage");
        return Ok(());
    }
    // A live editor opened before salvage was skipped by the normal delivery
    // block above. Now that batch recovery has text, finish and deliver it
    // through the editor instead of closing the panel with nothing inserted.
    if failure.is_none() && final_text_override.is_none() {
        if let Some(editor) = editor_session.as_mut() {
            let raw_final = strip_trailing_hallucination(committed.trim()).to_string();
            if let Some(delivery) =
                finish_live_editor_delivery(app, editor, &raw_final, target_window)
            {
                raw_final_override = Some(delivery.raw_final);
                final_text_override = Some(delivery.edited);
                paste_status_override = delivery.outcome.insert_status.clone();
                if delivery.outcome.inserted {
                    insert_state = InsertState::Full;
                } else {
                    insert_state = InsertState::Failed;
                    delivery_failed = true;
                    paste_reason_override = delivery.outcome.insert_reason;
                }
            } else {
                crate::overlay::set_state(app, "hidden", None, None);
                if let Some(session) = spool_session {
                    crate::recovery::discard_session(session);
                }
                log::info!("streaming: live editor cancelled after salvage");
                return Ok(());
            }
        }
    }
    if failure.is_some() {
        if let Some(editor) = editor_session.as_mut() {
            editor.abort(app);
        }
    }

    let raw_text = raw_final_override
        .unwrap_or_else(|| strip_trailing_hallucination(committed.trim()).to_string());
    let text = final_text_override
        .clone()
        .unwrap_or_else(|| raw_text.clone());
    // The phrases were typed as the model produced them; the History copy
    // still gets the built-in cleanup every other transcript receives
    // (#442), with the raw words kept next to it. In the live editor the
    // user's confirmed text is already final and is stored as-is.
    let history_text = if final_text_override.is_some() {
        text.clone()
    } else if text.is_empty() {
        String::new()
    } else {
        built_in_cleanup(app, &settings, &text).trim().to_string()
    };
    let history_text = if history_text.is_empty() {
        text.clone()
    } else {
        history_text
    };
    let raw_history_text = if final_text_override.is_some() {
        raw_text.clone()
    } else {
        text.clone()
    };
    if !text.is_empty() && !all_samples.is_empty() {
        let source = settings.source.clone().unwrap_or_else(|| "mic".into());
        let duration_ms = total_samples * 1000 / 16_000;
        let tags: Vec<String> = if truncated {
            vec!["audio-truncated".to_string()]
        } else {
            Vec::new()
        };
        let recorded = if !crate::history::dictation_history_allowed(&settings, &target_exe) {
            if settings.save_history_enabled() {
                log::info!("history: private app, streaming dictation not recorded");
            } else {
                log::info!("history: saving is turned off, streaming dictation not recorded");
            }
            None
        } else {
            match crate::history::record_with_duration(
                app,
                &all_samples,
                duration_ms,
                &history_text,
                None,
                &source,
                "streaming",
                &tags,
            ) {
                Ok(entry) => {
                    if let Some(session) = spool_session {
                        crate::recovery::commit(session);
                    }
                    if history_text != raw_history_text {
                        if let Err(e) =
                            crate::history::set_raw_text(app, &entry.id, &raw_history_text)
                        {
                            log::warn!("streaming: history raw text failed: {e}");
                        }
                    }
                    if let Some(status) = paste_status_override.as_deref() {
                        if let Err(e) = crate::history::set_insert_status(app, &entry.id, status) {
                            log::warn!("streaming: history insert status failed: {e}");
                        }
                    }
                    if let Some(reason) = paste_reason_override.as_deref() {
                        if let Err(e) = crate::history::set_insert_reason(app, &entry.id, reason) {
                            log::warn!("streaming: history insert reason failed: {e}");
                        }
                    }
                    if let Some(reason) = failure
                        .as_deref()
                        .and_then(|failure| failure.strip_prefix("insert stopped: "))
                    {
                        if let Err(e) =
                            crate::history::set_insert_status(app, &entry.id, "insert_failed")
                        {
                            log::warn!("streaming: history insert status failed: {e}");
                        }
                        if let Err(e) = crate::history::set_insert_reason(app, &entry.id, reason) {
                            log::warn!("streaming: history insert reason failed: {e}");
                        }
                    }
                    if let Some(device) = crate::audio_manager::last_input_device(app) {
                        if let Err(e) = crate::history::set_device_id(app, &entry.id, &device) {
                            log::warn!("streaming history device id failed: {e}");
                        }
                    }
                    if let Some(reason) = stop_reason {
                        if let Err(e) = crate::history::set_stop_reason(app, &entry.id, reason) {
                            log::warn!("streaming: stop reason update failed: {e}");
                        }
                    }
                    let policy = settings.utterance_policy();
                    let analysis =
                        vd_core::audio::utterance::analyze_utterance(&all_samples, policy);
                    if analysis.class == vd_core::audio::utterance::UtteranceClass::ShortSpeech {
                        let warning = format!(
                            "short_utterance: active_ms={} min_speech_ms={}",
                            analysis.active_ms, policy.min_speech_ms
                        );
                        if let Err(e) = crate::history::add_warning(app, &entry.id, &warning) {
                            log::warn!("streaming: warning update failed: {e}");
                        }
                    }
                    let _ = app.emit("history-updated", ());
                    Some(entry)
                }
                Err(e) => {
                    log::warn!("streaming: history record failed: {e}");
                    None
                }
            }
        };
        // A failed insertion must not look like a successful dictation: the
        // entry is marked failed so it is visible in History, and the
        // transcript sits on the clipboard.
        if let (Some(entry), false) = (recorded, matches!(insert_state, InsertState::Full)) {
            if failure.is_some() || delivery_failed {
                crate::history::tag_failed(app, &entry.id);
            }
        }
    }
    if let Some(e) = failure {
        log::warn!("streaming: {e}");
        let stopped_reason = e.strip_prefix("insert stopped: ").map(str::to_string);
        let mut shown = crate::overlay::localized_error(app, &e);
        if let Some(reason) = stopped_reason.as_deref() {
            if !text.is_empty() {
                match insertion_policy.on_unverifiable {
                    crate::insert_protocol::OnUnverifiable::Panel => {
                        let _ = crate::result_panel::show(app, &text, None);
                    }
                    crate::insert_protocol::OnUnverifiable::Clipboard => {
                        match crate::paste::copy_to_clipboard(&text) {
                            Ok(()) => log::info!("streaming: transcript placed on the clipboard"),
                            Err(ce) => log::warn!("streaming: clipboard write failed: {ce}"),
                        }
                        let _ = crate::paste_fallback::open_fallback_app(&text, &settings);
                    }
                    crate::insert_protocol::OnUnverifiable::Block => {}
                }
            }
            let msg = match insertion_policy.on_unverifiable {
                crate::insert_protocol::OnUnverifiable::Panel => crate::overlay::localized_message(
                    app,
                    "Вставка остановлена — текст в панели",
                    "Insertion stopped — transcript is in the panel",
                ),
                crate::insert_protocol::OnUnverifiable::Clipboard => {
                    crate::overlay::localized_message(
                        app,
                        "Вставка остановлена — текст в буфере обмена",
                        "Insertion stopped — transcript is on the clipboard",
                    )
                }
                crate::insert_protocol::OnUnverifiable::Block => crate::overlay::localized_message(
                    app,
                    "Вставка остановлена",
                    "Insertion stopped",
                ),
            };
            crate::notices::publish(
                app,
                "insert.stopped",
                "warning",
                &msg,
                serde_json::json!({
                    "reason": reason,
                    "fallback": insertion_policy.on_unverifiable.as_str(),
                }),
                12_000,
            );
            shown = msg;
        } else if !matches!(insert_state, InsertState::Full) && !text.is_empty() {
            match crate::paste::copy_to_clipboard(&text) {
                Ok(()) => log::info!("streaming: transcript placed on the clipboard"),
                Err(ce) => log::warn!("streaming: clipboard write failed: {ce}"),
            }
        }
        crate::overlay::set_state(app, "error", None, Some(&shown));
    } else if delivery_failed {
        // paste_transcript_ex already published the error/fallback notice.
    } else {
        crate::overlay::set_state(app, "done", Some(text.chars().count() as u64), None);
    }
    log::info!("streaming: stream stopped, {} chars", text.chars().count());
    Ok(())
}

/// Where the stream thread hands the session back (#661). The thread ends
/// the session on its own for more reasons than the end word: a failed feed,
/// a decoder loop, a stopped insertion, a lost target window, the duration
/// limit. Every one of them must release the hotkey session, or the next
/// key press is spent on a ghost, mute stays off and updates stay blocked.
/// When the hotkey dispatcher asked for the stop it holds the hotkey lock
/// and finishes the session itself: the session-id check inside makes this
/// call a no-op then.
fn run(
    app: AppHandle,
    stop: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    reason: Arc<Mutex<Option<&'static str>>>,
    target_window: isize,
    target_exe: String,
    session: u64,
) {
    log::info!("streaming: run enter");
    // The streaming session owns the worker until it is done; a History
    // re-transcription waits instead of swapping the model underneath it.
    let app_state = app.clone();
    let em = app_state.state::<crate::engine_manager::EngineManager>();
    let _worker = em.hold_worker_shared();
    let active = crate::settings::load(&app).active_model.unwrap_or_default();
    if !active.is_empty() && crate::engine_manager::model_supports_streaming(&active) {
        log::info!("streaming: native stream path for {active}");
        match run_stream(
            &app,
            Arc::clone(&stop),
            Arc::clone(&cancel),
            Arc::clone(&reason),
            target_window,
            &target_exe,
        ) {
            Ok(()) => {
                crate::hotkey_manager::finish_streaming_from_worker(&app, session);
                return;
            }
            Err(e) => {
                log::warn!("streaming: native stream failed ({e})");
                // `run_stream` only returns Err before it owns the audio
                // session (stream_begin/load failure). Falling back keeps
                // the user's speech instead of cancelling the capture.
                log::info!("streaming: falling back to phrase path");
            }
        }
    }
    log::info!("streaming: phrase fallback path");
    run_phrases(
        app.clone(),
        stop,
        cancel,
        reason,
        target_window,
        &target_exe,
    );
    crate::hotkey_manager::finish_streaming_from_worker(&app, session);
}

fn run_phrases(
    app: AppHandle,
    stop: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    reason: Arc<Mutex<Option<&'static str>>>,
    target_window: isize,
    target_exe: &str,
) {
    // Phrase segments are inserted as they arrive, so end-word detection is
    // intentionally native-streaming only (#348). The stop reason still
    // records how the session ended.
    log::info!("streaming: session started");
    let am = app.state::<crate::audio_manager::AudioManager>();
    let settings = crate::settings::load(&app);
    let target = settings.translate_to.clone().unwrap_or_else(|| "en".into());
    // The app captured when the session started; only a session without a
    // captured target falls back to the current foreground app.
    let target_exe = if target_exe.is_empty() {
        crate::app_modes::target_exe(target_window)
    } else {
        target_exe.to_string()
    };
    let mut pending: Vec<f32> = Vec::new();
    let mut all_samples: Vec<f32> = Vec::new();
    let mut total_samples = 0u64;
    let mut truncated = false;
    let mut source_all = String::new();
    let mut translation_all = String::new();
    let mut short_warning: Option<String> = None;
    let mut speech_seen = false;
    let mut silence = 0usize;
    let mut insertion_failed = false;
    let live_editor_mode = settings.live_editor.unwrap_or(false);
    let tail_words = settings.reconcile_tail_words.unwrap_or(6).clamp(1, 12) as usize;
    let mut editor = if live_editor_mode {
        match crate::live_editor::EditorSession::start(&app, tail_words) {
            Ok(session) => Some(session),
            Err(e) => {
                log::warn!("streaming: live editor unavailable ({e}); typing directly");
                None
            }
        }
    } else {
        None
    };
    let mut live_raw = String::new();
    let mut live_final_text: Option<String> = None;
    let mut live_delivery_failed = false;
    let mut live_insert_status: Option<String> = None;
    let mut live_insert_reason: Option<String> = None;
    let mut phrase_insert_status: Option<String> = None;
    let mut phrase_insert_reason: Option<String> = None;
    let session_started = Instant::now();

    while !stop.load(Ordering::Relaxed) {
        // The same 30-minute cap as the live stream (#725): a forgotten
        // session must not run forever and fill the history buffer.
        if session_over_limit(session_started.elapsed()) {
            log::warn!("streaming: phrase session reached the 30-minute limit");
            if let Ok(mut current) = reason.lock() {
                if current.is_none() {
                    *current = Some("limit");
                }
            }
            stop.store(true, Ordering::Relaxed);
            break;
        }
        if take_editor_cancel(&mut editor) {
            cancel.store(true, Ordering::Relaxed);
            break;
        }
        match crate::audio_manager::drain_stream(&am) {
            Ok((samples, speech)) => {
                if !samples.is_empty() {
                    pending.extend_from_slice(&samples);
                    if speech {
                        speech_seen = true;
                        silence = 0;
                    } else if speech_seen {
                        silence += samples.len();
                    }
                }
            }
            Err(_) => break,
        }
        if pending.len() >= MAX_SEGMENT_SAMPLES || (speech_seen && silence >= SILENCE_SAMPLES) {
            insertion_failed |= !finalize_segment(
                &app,
                &mut pending,
                speech_seen,
                target_window,
                &cancel,
                &mut all_samples,
                &mut total_samples,
                &mut truncated,
                &mut source_all,
                &mut translation_all,
                &mut short_warning,
                &settings,
                &target,
                editor.as_mut(),
                &mut live_raw,
                &mut phrase_insert_status,
                &mut phrase_insert_reason,
            );
            speech_seen = false;
            silence = 0;
        }
        std::thread::sleep(Duration::from_millis(120));
    }

    // Capture the last samples before closing the stream, then pick up the
    // post-stop tail that finish_capture stores.
    if let Ok((samples, _)) = crate::audio_manager::drain_stream(&am) {
        pending.extend_from_slice(&samples);
    }
    let cancelled = cancel.load(Ordering::Relaxed);
    if cancelled {
        if let Some(editor) = editor.as_mut() {
            editor.abort(&app);
        }
        let _ = crate::audio_manager::cancel_capture(&app, &am);
        crate::overlay::set_state(&app, "hidden", None, None);
        log::info!("streaming: session cancelled");
        return;
    }
    let _ = crate::audio_manager::stop_capture(&app, &am);
    let mut spool_session = None;
    if let Ok(crate::engine_manager::LastClip {
        samples: tail,
        spool_session: session,
        ..
    }) = crate::engine_manager::take_last_clip(&am)
    {
        spool_session = session;
        pending.extend_from_slice(&tail);
    }
    insertion_failed |= !finalize_segment(
        &app,
        &mut pending,
        speech_seen,
        target_window,
        &cancel,
        &mut all_samples,
        &mut total_samples,
        &mut truncated,
        &mut source_all,
        &mut translation_all,
        &mut short_warning,
        &settings,
        &target,
        editor.as_mut(),
        &mut live_raw,
        &mut phrase_insert_status,
        &mut phrase_insert_reason,
    );

    if let Some(editor) = editor.as_mut() {
        let raw_final = live_raw.trim().to_string();
        if let Some(edited) = editor.finish(&app, &raw_final) {
            if target_window != 0 {
                let _ = crate::paste::focus_window(target_window);
            }
            std::thread::sleep(Duration::from_millis(150));
            let delivered = crate::paste::paste_transcript_ex(&app, &edited, target_window);
            live_insert_status = delivered.insert_status.clone();
            live_insert_reason = delivered.insert_reason.clone();
            if !delivered.inserted {
                live_delivery_failed = true;
            }
            live_final_text = Some(edited);
        } else {
            crate::overlay::set_state(&app, "hidden", None, None);
            if let Some(session) = spool_session {
                crate::recovery::discard_session(session);
            }
            log::info!("streaming: live editor cancelled (phrases)");
            return;
        }
    }

    if !source_all.trim().is_empty() && !all_samples.is_empty() {
        let source = settings.source.clone().unwrap_or_else(|| "mic".into());
        let translation_owned: Option<String> = if translation_all.trim().is_empty() {
            None
        } else if live_final_text.is_some() {
            live_final_text.clone()
        } else {
            Some(translation_all.clone())
        };
        let history_source: String = if live_final_text.is_some() && translation_owned.is_none() {
            live_final_text.clone().unwrap_or_default()
        } else {
            source_all.clone()
        };
        let translation = translation_owned.as_deref();
        let duration_ms = total_samples * 1000 / 16_000;
        let tags: Vec<String> = if truncated {
            vec!["audio-truncated".to_string()]
        } else {
            Vec::new()
        };
        if !crate::history::dictation_history_allowed(&settings, &target_exe) {
            if settings.save_history_enabled() {
                log::info!("history: private app, streaming translation not recorded");
            } else {
                log::info!("history: saving is turned off, streaming translation not recorded");
            }
        } else {
            match crate::history::record_with_duration(
                &app,
                &all_samples,
                duration_ms,
                &history_source,
                translation,
                &source,
                "streaming",
                &tags,
            ) {
                Ok(entry) => {
                    if let Some(session) = spool_session {
                        crate::recovery::commit(session);
                    }
                    let stop_reason = reason
                        .lock()
                        .ok()
                        .and_then(|current| *current)
                        .unwrap_or("hotkey");
                    if live_final_text.is_some()
                        && translation_owned.is_none()
                        && history_source != source_all
                    {
                        if let Err(e) = crate::history::set_raw_text(&app, &entry.id, &source_all) {
                            log::warn!("streaming: history raw text failed: {e}");
                        }
                    }
                    if let Some(status) = live_insert_status.as_deref() {
                        if let Err(e) = crate::history::set_insert_status(&app, &entry.id, status) {
                            log::warn!("streaming: history insert status failed: {e}");
                        }
                    }
                    if let Some(reason) = live_insert_reason.as_deref() {
                        if let Err(e) = crate::history::set_insert_reason(&app, &entry.id, reason) {
                            log::warn!("streaming: history insert reason failed: {e}");
                        }
                    }
                    if let Some(status) = phrase_insert_status.as_deref() {
                        if let Err(e) = crate::history::set_insert_status(&app, &entry.id, status) {
                            log::warn!("streaming: history insert status failed: {e}");
                        }
                    }
                    if let Some(reason) = phrase_insert_reason.as_deref() {
                        if let Err(e) = crate::history::set_insert_reason(&app, &entry.id, reason) {
                            log::warn!("streaming: history insert reason failed: {e}");
                        }
                    }
                    if live_delivery_failed || phrase_insert_reason.is_some() {
                        crate::history::tag_failed(&app, &entry.id);
                    }
                    if let Some(device) = crate::audio_manager::last_input_device(&app) {
                        if let Err(e) = crate::history::set_device_id(&app, &entry.id, &device) {
                            log::warn!("streaming history device id failed: {e}");
                        }
                    }
                    if let Err(e) = crate::history::set_stop_reason(&app, &entry.id, stop_reason) {
                        log::warn!("streaming: stop reason update failed: {e}");
                    }
                    if let Some(warning) = short_warning.as_deref() {
                        if let Err(e) = crate::history::add_warning(&app, &entry.id, warning) {
                            log::warn!("streaming: warning update failed: {e}");
                        }
                    }
                    let _ = app.emit("history-updated", ());
                }
                Err(e) => log::warn!("streaming: history record failed: {e}"),
            }
        }
        if let Some(translation) = translation {
            crate::translation::show(&app, &source_all, translation);
        }
    }
    let final_chars = live_final_text
        .as_deref()
        .unwrap_or(source_all.as_str())
        .chars()
        .count();
    if live_delivery_failed {
        // paste_transcript_ex already published the error/fallback notice.
    } else if insertion_failed && live_final_text.is_none() {
        if phrase_insert_reason.is_none() {
            let msg = crate::overlay::localized_message(
                &app,
                "Вставлена только часть текста",
                "Only part of the text was inserted",
            );
            crate::overlay::set_state(&app, "error", None, Some(&msg));
        }
    } else {
        crate::overlay::set_state(&app, "done", Some(final_chars as u64), None);
    }
    log::info!(
        "streaming: session stopped, {} chars, {} samples",
        final_chars,
        all_samples.len()
    );
}

#[cfg(test)]
mod word_stream_tests {
    use super::{live_editor_display, WordStream, WordUpdate};

    #[test]
    fn live_editor_display_keeps_word_boundaries_for_tinyasr() {
        // TinyASR's committed and tentative parts are both trimmed.
        assert_eq!(live_editor_display("hello", "world"), "hello world");
        assert_eq!(live_editor_display("Привет", "мир."), "Привет мир.");
        // Legacy streams already carry the separator in the pending suffix.
        assert_eq!(live_editor_display("hello", " world"), "hello world");
        assert_eq!(live_editor_display("hello ", "world"), "hello world");
        assert_eq!(live_editor_display("", "hello"), "hello");
        assert_eq!(live_editor_display("hello", ""), "hello");
    }

    #[test]
    fn types_only_stable_words_and_finishes_the_last_word() {
        let mut stream = WordStream::new();
        assert_eq!(stream.update("Добрый", false), WordUpdate::Unchanged);
        assert_eq!(
            stream.update("Добрый ден", false),
            WordUpdate::Appended("Добрый".into())
        );
        assert_eq!(
            stream.update("Добрый день!", true),
            WordUpdate::Appended(" день!".into())
        );
        assert!(!stream.revised);
    }

    #[test]
    fn resumes_after_repunctuation_instead_of_erasing() {
        let mut stream = WordStream::new();
        assert_eq!(stream.update("В лесу", false), WordUpdate::Unchanged);
        assert_eq!(
            stream.update("В лесу гуляем", false),
            WordUpdate::Appended("В лесу".into())
        );
        assert_eq!(
            stream.update("В, лесу гуляем.", true),
            WordUpdate::Appended(" гуляем.".into())
        );
        assert!(stream.revised);
    }

    #[test]
    fn ambiguous_revision_never_guesses_on_final() {
        let mut stream = WordStream::new();
        assert_eq!(
            stream.update("Это старый текст", true),
            WordUpdate::Appended("Это старый текст".into())
        );
        assert_eq!(
            stream.update("совсем другая фраза", true),
            WordUpdate::Ambiguous
        );
        assert_eq!(stream.sent, "Это старый текст");
    }

    #[test]
    fn unreachable_anchor_is_ambiguous() {
        let mut stream = WordStream::new();
        assert_eq!(
            stream.update("раз два три", true),
            WordUpdate::Appended("раз два три".into())
        );
        assert_eq!(stream.update("раз два четыре", true), WordUpdate::Ambiguous);
        assert_eq!(stream.sent, "раз два три");
    }
}

#[cfg(test)]
mod salvage_plan_tests {
    use super::{append_history_pair, plan_after_salvage, InsertState, SalvagePlan};

    #[test]
    fn nothing_typed_delivers_the_whole_batch() {
        assert_eq!(
            plan_after_salvage(0, "", "recovered text"),
            SalvagePlan::DeliverBatch
        );
        assert_eq!(
            plan_after_salvage(0, "ab", "recovered text"),
            SalvagePlan::DeliverBatch
        );
    }

    #[test]
    fn a_matching_prefix_delivers_only_the_tail() {
        // Three chars typed, the batch continues them.
        assert_eq!(
            plan_after_salvage(3, "hel", "hello from salvage"),
            SalvagePlan::DeliverTail
        );
    }

    #[test]
    fn a_diverging_batch_is_clipboard_only() {
        // The typed prefix disagrees with the batch: appending would corrupt.
        assert_eq!(
            plan_after_salvage(3, "hél", "hello from salvage"),
            SalvagePlan::Clipboard
        );
        assert_eq!(
            plan_after_salvage(4, "hell", "help me"),
            SalvagePlan::Clipboard
        );
    }

    #[test]
    fn a_shorter_batch_is_ignored() {
        assert_eq!(
            plan_after_salvage(0, "long committed text", "short"),
            SalvagePlan::KeepError
        );
    }

    #[test]
    fn a_batch_that_adds_nothing_new_is_ignored() {
        assert_eq!(
            plan_after_salvage(4, "hell", "hell"),
            SalvagePlan::KeepError
        );
    }

    #[test]
    fn insert_state_tracks_the_outcome_separately_from_recognition() {
        // The enum documents the separation the fix needs; the values must
        // stay distinguishable so a successful salvage cannot mask a failed
        // insertion.
        assert_ne!(InsertState::Full, InsertState::Partial);
        assert_ne!(InsertState::Full, InsertState::Failed);
    }

    #[test]
    fn history_keeps_the_whole_phrase_on_both_sides() {
        // A phrase that was only partly typed still lands in History in
        // full, translation included (#443).
        let mut source = String::new();
        let mut translation = String::new();
        append_history_pair(
            "Привет мир",
            Some("Hello world"),
            &mut source,
            &mut translation,
        );
        append_history_pair("второй", None, &mut source, &mut translation);
        assert_eq!(source, "Привет мир второй");
        assert_eq!(translation, "Hello world");
        // Nothing recognized adds nothing.
        append_history_pair("   ", Some("  "), &mut source, &mut translation);
        assert_eq!(source, "Привет мир второй");
        assert_eq!(translation, "Hello world");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_streaming_session_stops_at_the_30_minute_limit() {
        // #725: the live stream and the phrase stream share one limit.
        use super::session_over_limit;
        assert!(!session_over_limit(Duration::from_secs(30 * 60)));
        assert!(session_over_limit(
            Duration::from_secs(30 * 60) + Duration::from_millis(1)
        ));
    }

    #[test]
    fn commit_only_stream_never_types_tentative_words() {
        let mut words = WordStream::new();
        let mut committed = String::new();
        // TinyASR often re-decodes open words: "было" -> "была" -> "она".
        let p1 = update_stream_text(
            true,
            &mut words,
            "Раз, два.",
            "Но зато не было.",
            &mut committed,
        );
        assert_eq!(committed, "Раз, два.");
        assert_eq!(p1, "Но зато не было.");
        let p2 = update_stream_text(
            true,
            &mut words,
            "Раз, два.",
            "Но зато она не была.",
            &mut committed,
        );
        assert_eq!(committed, "Раз, два.");
        assert_eq!(p2, "Но зато она не была.");
        // Legacy engines type only the stable word prefix.
        let mut legacy_words = WordStream::new();
        let mut legacy_committed = String::new();
        let _ = update_stream_text(
            false,
            &mut legacy_words,
            "Привет ",
            "мир",
            &mut legacy_committed,
        );
        assert_eq!(legacy_committed, "");
        let _ = update_stream_text(
            false,
            &mut legacy_words,
            "Привет ",
            "мир",
            &mut legacy_committed,
        );
        assert_eq!(legacy_committed, "Привет");
        assert_eq!(
            apply_stream_final(
                false,
                &mut legacy_words,
                "Привет мир!",
                &mut legacy_committed
            ),
            Ok(())
        );
        assert_eq!(legacy_committed, "Привет мир!");
    }

    #[test]
    fn short_filler_is_dropped() {
        assert!(is_short_hallucination("Ohh.", 7_040));
        assert!(is_short_hallucination(" Mm-hmm ", 5_000));
        assert!(!is_short_hallucination("Привет, как дела?", 7_040));
        assert!(!is_short_hallucination("Ohh.", SAMPLE_RATE));
    }

    #[test]
    fn a_bare_ok_on_a_short_clip_is_a_filler() {
        // #663: the phantom of a hotkey click. Only a bare word counts, and
        // the length limit of the phantom check still applies.
        assert!(is_short_hallucination("Ок.", 7_040));
        assert!(is_short_hallucination("Okay.", 7_040));
        assert!(is_short_hallucination(" окей ", 7_040));
        assert!(is_short_hallucination("OK", 7_040));
        assert!(!is_short_hallucination("Ок, делаю.", 7_040));
        assert!(!is_short_hallucination("Окей, давай", 7_040));
        assert!(!is_short_hallucination("Ок.", SAMPLE_RATE));
    }

    #[test]
    fn an_unconfirmed_write_is_never_a_complete_phrase() {
        // #665: the whole phrase was written but the field did not confirm
        // it. Retrying an empty remainder used to report Full.
        use super::phrase_outcome;
        use crate::paste::TypeOutcome as O;
        assert_eq!(phrase_outcome(12, &[(O::Partial, 12)]), (O::Partial, 12));
        // A complete retry after a partial write is still partial: the
        // earlier part was never confirmed. Every character reached the
        // field, so the count reports all of them.
        assert_eq!(
            phrase_outcome(12, &[(O::Partial, 5), (O::Full, 7)]),
            (O::Partial, 12)
        );
        assert_eq!(phrase_outcome(12, &[(O::Full, 12)]), (O::Full, 12));
        assert_eq!(
            phrase_outcome(12, &[(O::Partial, 4), (O::Partial, 4), (O::Partial, 4)]),
            (O::Partial, 12)
        );
        assert_eq!(
            phrase_outcome(12, &[(O::Partial, 4), (O::Failed, 0)]),
            (O::Failed, 4)
        );
        assert_eq!(phrase_outcome(12, &[]), (O::Partial, 0));
    }

    #[test]
    fn only_a_stop_after_a_write_blocks_salvage() {
        use super::{stopped_after_a_write, STOP_AFTER_WRITE};
        assert!(stopped_after_a_write(&Some(
            "insert stopped: verify_mismatch".into()
        )));
        assert!(stopped_after_a_write(&Some(STOP_AFTER_WRITE.to_string())));
        // Nothing was written in these cases: the tail may still be delivered.
        assert!(!stopped_after_a_write(&Some(
            "insert stopped: focus_changed".into()
        )));
        assert!(!stopped_after_a_write(&Some(
            "decoder loop detected".into()
        )));
        assert!(!stopped_after_a_write(&None));
    }

    #[test]
    fn long_quiet_hallucinations_are_flagged() {
        assert!(is_common_hallucination("Спасибо за просмотр!"));
        assert!(is_common_hallucination("Продолжение следует..."));
        assert!(is_common_hallucination("Thank you for watching."));
        assert!(!is_common_hallucination("Спасибо за просмотр договора."));
    }

    #[test]
    fn trailing_filler_is_stripped_from_native_text() {
        assert_eq!(
            strip_trailing_hallucination("Проверка живого ввода. Ohh."),
            "Проверка живого ввода."
        );
        assert_eq!(strip_trailing_hallucination("Ohh."), "");
        assert_eq!(
            strip_trailing_hallucination("Обычный текст"),
            "Обычный текст"
        );
    }

    #[test]
    fn a_real_trailing_ack_survives_streaming_finalization() {
        // #663 added "ок"/"окей"/"ok"/"okay" to the short-clip phantom
        // check. The trailing-word trim shares the list, so it cut a real
        // word off the end of every native streaming transcript.
        for text in ["Готово, ок.", "Нажми ОК", "Всё хорошо, okay.", "Ok", "Окей"]
        {
            assert_eq!(strip_trailing_hallucination(text), text, "{text}");
        }
        // The whole-clip check still treats a bare "ок" on a short clip as
        // the phantom of a click.
        assert!(is_short_hallucination("Ок.", 7_040));
        assert!(is_short_hallucination("Okay.", 7_040));
    }

    #[test]
    fn history_audio_cap_keeps_total_duration_and_warns_once() {
        let mut all = Vec::new();
        let mut total = 0u64;
        let mut truncated = false;
        assert!(!append_history_audio(
            &mut all,
            &[1.0, 2.0, 3.0],
            &mut total,
            &mut truncated,
            4
        ));
        assert_eq!(all.len(), 3);
        assert!(!truncated);
        assert!(append_history_audio(
            &mut all,
            &[4.0, 5.0, 6.0],
            &mut total,
            &mut truncated,
            4
        ));
        assert_eq!(all.len(), 4);
        assert_eq!(total, 6);
        assert!(truncated);
        assert!(!append_history_audio(
            &mut all,
            &[7.0, 8.0],
            &mut total,
            &mut truncated,
            4
        ));
        assert_eq!(total, 8);
    }
    #[test]
    fn caption_cleanup_never_expands_clipboard_or_profile_snippets() {
        let mut settings = crate::settings::Settings::default();
        settings.snippets = Some(vec![crate::snippets::Snippet {
            trigger: "sig".into(),
            replacement: "{{clipboard}} {{first_name}} {{email}} {{date}}".into(),
        }]);
        settings.profile_first_name = Some("SECRET_NAME".into());
        settings.profile_email = Some("secret@example.com".into());
        let out = caption_cleanup_text(&settings, &[], "sig");
        assert_eq!(
            out.trim(),
            "sig",
            "caption must not expand snippets: {out:?}"
        );
        for leaked in ["SECRET_NAME", "secret@example.com", "{{"] {
            assert!(!out.contains(leaked), "caption leaked {leaked}: {out:?}");
        }
        // Spoken command words are speech in captions, not commands.
        let spoken = caption_cleanup_text(&settings, &[], "привет запятая мир");
        assert!(
            spoken.contains("запятая"),
            "caption expanded spoken command: {spoken:?}"
        );
    }
}
