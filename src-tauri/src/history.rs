//! Transcription history (#11): every finished dictation is stored as a
//! WAV recording plus a JSONL index entry. The index is rewritten atomically
//! under a process-wide lock; SQLite migration remains a later pass.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};

static HISTORY_LOCK: Mutex<()> = Mutex::new(());
static ID_SEQ: AtomicU64 = AtomicU64::new(0);

/// One speaker-labelled, timestamped meeting transcript segment.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TranscriptSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    /// Canonical role: "you" (microphone) or "them" (system audio).
    pub speaker: String,
    pub text: String,
}

/// One transcript produced from the same recording by a particular model or
/// workflow. `is_active` marks the variant whose text/model is mirrored in the
/// top-level HistoryEntry fields (exactly one active variant when non-empty).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TranscriptVariant {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub model_id: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub workflow_id: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub raw_text: Option<String>,
    #[serde(default)]
    pub rtf: Option<f64>,
    #[serde(default)]
    pub infer_ms: Option<u64>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub is_active: bool,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct HistoryEntry {
    pub id: String,
    pub created_at: String, // RFC3339-ish local time string
    pub duration_ms: u64,
    pub source: String, // mic | system | file
    /// Original file name for `source == "file"` records (#345).
    #[serde(default)]
    pub original_filename: Option<String>,
    /// Processing status for file records: done | cancelled.
    #[serde(default)]
    pub status: Option<String>,
    pub model: String,
    pub text: String,
    #[serde(default)]
    pub translation: Option<String>,
    pub audio_file: String, // file name inside recordings/
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Non-fatal processing warnings such as `short_utterance: ...`.
    #[serde(default)]
    pub warnings: Vec<String>,
    /// On-demand meeting summary generated via the configured LLM.
    #[serde(default)]
    pub summary: Option<String>,
    /// Timestamped speaker segments for meeting recordings.
    #[serde(default)]
    pub segments: Option<Vec<TranscriptSegment>>,
    #[serde(default)]
    pub original_text: Option<String>,
    /// Raw ASR text before cleanup, when it differs from `text` (#324).
    #[serde(default)]
    pub raw_text: Option<String>,
    #[serde(default)]
    pub assistant_action: Option<String>,
    /// LLM cleanup was skipped by the capability/length rule (#323).
    #[serde(default)]
    pub cleanup_skipped: bool,
    #[serde(default)]
    pub cleanup_skip_reason: Option<String>,
    /// Heuristic warning when skipped text did not look punctuated/cased (#323).
    #[serde(default)]
    pub cleanup_skip_warning: Option<String>,
    /// Live streaming stop reason: hotkey | end_word | limit | vad_silence (#348).
    #[serde(default)]
    pub stop_reason: Option<String>,
    /// Per-app post-insert key and result (#349).
    #[serde(default)]
    pub post_insert_action: Option<String>,
    #[serde(default)]
    pub post_insert_result: Option<String>,
    /// Language chosen for this transcription and its decision source (#325).
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub language_source: Option<String>,
    /// Previous revision kept after a re-transcription (#309).
    #[serde(default)]
    pub previous_text: Option<String>,
    #[serde(default)]
    pub previous_model: Option<String>,
    /// Dictionary layer applied to this entry (#355).
    #[serde(default)]
    pub dictionary_applied: bool,
    #[serde(default)]
    pub applied_dictionary_rules: Vec<crate::dictionary::DictionaryEdit>,
    /// Actual capture device name/id used for the session (#357).
    #[serde(default)]
    pub device_id: Option<String>,
    /// Alternative transcripts of this recording (#387). Empty for legacy
    /// entries, which are treated as having one implicit variant.
    #[serde(default)]
    pub variants: Vec<TranscriptVariant>,
}

fn data_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))?;
    std::fs::create_dir_all(dir.join("recordings")).map_err(|e| e.to_string())?;
    let _ = crate::paths::ensure_private_dir(&dir);
    let _ = crate::paths::ensure_private_dir(&dir.join("recordings"));
    Ok(dir)
}

fn index_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(data_dir(app)?.join("history.jsonl"))
}

/// Local RFC3339-ish timestamp used by history entries and crash reports.
pub(crate) fn now_rfc3339() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    // Days from civil (Howard Hinnant) for a UTC timestamp.
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let rem = secs % 86_400;
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year,
        m,
        d,
        rem / 3_600,
        (rem % 3_600) / 60,
        rem % 60
    )
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn new_id() -> (String, String) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    (format!("{}-{:04}", now.as_millis(), seq), format!("{secs}"))
}

fn read_entries(path: &std::path::Path) -> Vec<HistoryEntry> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    let mut corrupt = String::new();
    for line in content.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<HistoryEntry>(line) {
            Ok(entry) => entries.push(entry),
            Err(_) => {
                corrupt.push_str(line);
                corrupt.push('\n');
            }
        }
    }
    if !corrupt.is_empty() {
        // Keep malformed lines before any later rewrite drops them from the
        // index. The deterministic name avoids creating a new copy per read.
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        corrupt.hash(&mut hasher);
        let backup = path.with_extension(format!("jsonl.corrupt-{:016x}", hasher.finish()));
        if !backup.exists() {
            match crate::atomic_file::write_atomic(&backup, corrupt.as_bytes()) {
                Ok(()) => log::warn!(
                    "history: quarantined {} malformed line(s) to {}",
                    corrupt.lines().count(),
                    backup.display()
                ),
                Err(e) => log::warn!(
                    "history: cannot save corrupt-line backup {}: {e}",
                    backup.display()
                ),
            }
        }
    }
    entries
}

/// Replace the JSONL index atomically: a complete temp file is renamed over
/// the old index, so a crash cannot leave a truncated history.
fn write_entries(path: &Path, entries: &[HistoryEntry]) -> Result<(), String> {
    let mut body = String::new();
    for entry in entries {
        let line = serde_json::to_string(entry).map_err(|e| e.to_string())?;
        body.push_str(&line);
        body.push('\n');
    }
    crate::atomic_file::write_atomic(path, body.as_bytes())
}

fn write_wav(path: &Path, samples: &[f32]) -> Result<(), String> {
    let bytes = samples
        .len()
        .checked_mul(2)
        .ok_or_else(|| "recording is too large for a WAV file".to_string())?;
    if bytes > u32::MAX as usize - 36 {
        return Err("recording exceeds the 4 GiB WAV limit".into());
    }
    let data_len = bytes as u32;
    let riff_len = 36 + data_len;
    let mut out: Vec<u8> = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&16_000u32.to_le_bytes());
    out.extend_from_slice(&(16_000u32 * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    crate::atomic_file::write_atomic(path, &out)
}

struct PrunePlan {
    changed: bool,
    delete_files: Vec<String>,
}

/// Plan retention without touching the filesystem. Files are removed only
/// after the new index has been atomically committed, so a failed commit
/// cannot leave index rows pointing at deleted recordings. Favorites are
/// never removed and their WAVs are never discarded by age cleanup.
/// Default number of entries kept on disk when the user never chose a limit
/// (owner decision 09.12.2026: 2000; favorites are always kept).
pub const DEFAULT_HISTORY_LIMIT: u32 = 2000;

fn plan_prune(
    entries: &mut Vec<HistoryEntry>,
    limit: Option<u32>,
    retention_days: Option<u32>,
) -> PrunePlan {
    let mut changed = false;
    let mut delete_files = Vec::new();
    if let Some(days) = retention_days.filter(|d| *d > 0) {
        let cutoff = now_secs().saturating_sub(days as u64 * 86_400);
        for e in entries.iter_mut() {
            let ts = e.created_at.parse::<u64>().unwrap_or(0);
            if ts > 0 && ts < cutoff && !e.favorite && !e.audio_file.is_empty() {
                delete_files.push(e.audio_file.clone());
                e.audio_file.clear();
                changed = true;
            }
        }
    }
    if let Some(limit) = limit.filter(|l| *l > 0) {
        let excess = entries.len().saturating_sub(limit as usize);
        if excess > 0 {
            let mut drop_at: Vec<usize> = Vec::new();
            for (idx, entry) in entries.iter().enumerate() {
                if drop_at.len() >= excess {
                    break;
                }
                if !entry.favorite {
                    drop_at.push(idx);
                }
            }
            for idx in drop_at.into_iter().rev() {
                let removed = entries.remove(idx);
                if !removed.audio_file.is_empty() {
                    delete_files.push(removed.audio_file);
                }
                changed = true;
            }
        }
    }
    delete_files.sort();
    PrunePlan {
        changed,
        delete_files,
    }
}

fn safe_recording_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\'])
        && std::path::Path::new(name).components().count() == 1
}

fn recording_path(app: &tauri::AppHandle, name: &str) -> Result<std::path::PathBuf, String> {
    if !safe_recording_name(name) {
        return Err("invalid recording file name".into());
    }
    Ok(data_dir(app)?.join("recordings").join(name))
}

fn remove_files(dir: &Path, files: Vec<String>) {
    for file in files {
        if safe_recording_name(&file) {
            let _ = std::fs::remove_file(dir.join("recordings").join(file));
        }
    }
}

fn recording_bytes_by_file(dir: &Path) -> HashMap<String, u64> {
    let mut sizes = HashMap::new();
    let Ok(entries) = std::fs::read_dir(dir.join("recordings")) else {
        return sizes;
    };
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                sizes.insert(entry.file_name().to_string_lossy().to_string(), meta.len());
            }
        }
    }
    sizes
}

/// Evict oldest non-favorite audio files until the stored recordings fit the
/// byte budget. Entries stay in History; only `audio_file` is cleared. The
/// currently recorded entry (`keep_id`) and favorites are never evicted.
fn plan_audio_budget(
    entries: &mut [HistoryEntry],
    sizes: &HashMap<String, u64>,
    limit_bytes: u64,
    keep_id: Option<&str>,
) -> Vec<String> {
    let mut total: u64 = entries
        .iter()
        .filter(|entry| !entry.audio_file.is_empty())
        .map(|entry| sizes.get(&entry.audio_file).copied().unwrap_or(0))
        .sum();
    if total <= limit_bytes {
        return Vec::new();
    }
    let mut candidates: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            !entry.audio_file.is_empty() && !entry.favorite && keep_id != Some(entry.id.as_str())
        })
        .map(|(index, _)| index)
        .collect();
    candidates.sort_by(|a, b| {
        let sa = entries[*a].created_at.parse::<u64>().unwrap_or(0);
        let sb = entries[*b].created_at.parse::<u64>().unwrap_or(0);
        sa.cmp(&sb)
            .then_with(|| entries[*a].id.cmp(&entries[*b].id))
    });
    let mut removed = Vec::new();
    for index in candidates {
        if total <= limit_bytes {
            break;
        }
        let file = entries[index].audio_file.clone();
        let size = sizes.get(&file).copied().unwrap_or(0);
        entries[index].audio_file.clear();
        total = total.saturating_sub(size);
        removed.push(file);
    }
    removed
}

/// Enforce retention: drop whole entries beyond `limit` (oldest first) and
/// delete recordings older than `retention_days` while keeping their text.
pub fn prune(app: &tauri::AppHandle, limit: Option<u32>, retention_days: Option<u32>) {
    let Ok(dir) = data_dir(app) else { return };
    // A poisoned lock means another thread corrupted the state: skip
    // rather than racing the writer without the lock.
    let Ok(_guard) = HISTORY_LOCK.lock() else {
        log::warn!("history prune: lock poisoned; skipping");
        return;
    };
    let path = dir.join("history.jsonl");
    let mut entries = read_entries(&path);
    let mut plan = plan_prune(&mut entries, limit, retention_days);
    let settings = crate::settings::load(app);
    if let Some(limit_bytes) = settings.audio_storage_limit_bytes() {
        let sizes = recording_bytes_by_file(&dir);
        let evicted = plan_audio_budget(&mut entries, &sizes, limit_bytes, None);
        if !evicted.is_empty() {
            plan.changed = true;
            plan.delete_files.extend(evicted);
        }
    }
    if !plan.changed {
        return;
    }
    plan.delete_files.sort();
    plan.delete_files.dedup();
    match write_entries(&path, &entries) {
        Ok(()) => {
            drop(_guard);
            remove_files(&dir, plan.delete_files);
        }
        Err(e) => log::warn!("history prune: index write failed, keeping recordings: {e}"),
    }
}

/// Store one finished dictation; returns the created entry.
pub fn record(
    app: &tauri::AppHandle,
    samples: &[f32],
    text: &str,
    translation: Option<&str>,
    source: &str,
    model: &str,
) -> Result<HistoryEntry, String> {
    let duration_ms = (samples.len() as u64) * 1000 / 16_000;
    record_with_duration(
        app,
        samples,
        duration_ms,
        text,
        translation,
        source,
        model,
        &[],
    )
}

/// Same as [`record`], but the caller supplies the real session duration. The
/// streaming history buffer is capped, so the WAV may be shorter than the
/// dictation; the index still reports the true duration.
#[allow(clippy::too_many_arguments)]
pub fn record_with_duration(
    app: &tauri::AppHandle,
    samples: &[f32],
    duration_ms: u64,
    text: &str,
    translation: Option<&str>,
    source: &str,
    model: &str,
    tags: &[String],
) -> Result<HistoryEntry, String> {
    let dir = data_dir(app)?;
    let settings = crate::settings::load(app);
    let keep_audio = settings.save_dictation_audio_enabled();
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let (id, created_at) = new_id();
    let file = if keep_audio {
        format!("vd-{id}.wav")
    } else {
        String::new()
    };
    let final_path = keep_audio.then(|| dir.join("recordings").join(&file));
    if let Some(path) = final_path.as_deref() {
        write_wav(path, samples)?;
    }
    let entry = HistoryEntry {
        id: id.clone(),
        created_at,
        duration_ms,
        source: source.to_string(),
        original_filename: None,
        status: None,
        model: model.to_string(),
        text: text.to_string(),
        translation: translation.map(|t| t.to_string()),
        audio_file: file,
        favorite: false,
        tags: tags.to_vec(),
        warnings: Vec::new(),
        summary: None,
        segments: None,
        original_text: None,
        raw_text: None,
        assistant_action: None,
        cleanup_skipped: false,
        cleanup_skip_reason: None,
        cleanup_skip_warning: None,
        stop_reason: None,
        post_insert_action: None,
        post_insert_result: None,
        language: None,
        language_source: None,
        previous_text: None,
        previous_model: None,
        dictionary_applied: false,
        applied_dictionary_rules: Vec::new(),
        device_id: None,
        variants: Vec::new(),
    };
    let path = match index_path(app) {
        Ok(path) => path,
        Err(error) => {
            if let Some(path) = final_path.as_deref() {
                let _ = std::fs::remove_file(path);
            }
            return Err(error);
        }
    };
    let mut entries = read_entries(&path);
    entries.push(entry.clone());
    let mut plan = plan_prune(
        &mut entries,
        settings.history_limit.or(Some(DEFAULT_HISTORY_LIMIT)),
        settings.retention_days,
    );
    if let Some(limit_bytes) = settings.audio_storage_limit_bytes() {
        let sizes = recording_bytes_by_file(&dir);
        let evicted = plan_audio_budget(&mut entries, &sizes, limit_bytes, Some(&id));
        if !evicted.is_empty() {
            plan.changed = true;
            plan.delete_files.extend(evicted);
        }
    }
    if let Err(e) = write_entries(&path, &entries) {
        if let Some(path) = final_path.as_deref() {
            let _ = std::fs::remove_file(path);
        }
        return Err(e);
    }
    plan.delete_files.sort();
    plan.delete_files.dedup();
    drop(_guard);
    remove_files(&dir, plan.delete_files);
    Ok(entry)
}

/// Register a complete WAV produced by the streaming file decoder (#142),
/// moving it into the recordings folder without loading PCM into memory.
pub fn record_from_wav(
    app: &tauri::AppHandle,
    wav_path: &std::path::Path,
    duration_ms: u64,
    text: &str,
    source: &str,
    model: &str,
    tags: &[String],
) -> Result<HistoryEntry, String> {
    record_from_wav_with(
        app,
        wav_path,
        duration_ms,
        text,
        source,
        model,
        tags,
        None,
        None,
    )
}

fn keep_audio_for_entry(settings_enabled: bool, tags: &[String]) -> bool {
    settings_enabled
        || tags
            .iter()
            .any(|tag| tag == "recovered" || tag == "recovery")
}

/// File records carry the original name and processing status (#345).
#[allow(clippy::too_many_arguments)]
pub fn record_from_wav_with(
    app: &tauri::AppHandle,
    wav_path: &std::path::Path,
    duration_ms: u64,
    text: &str,
    source: &str,
    model: &str,
    tags: &[String],
    original_filename: Option<&str>,
    status: Option<&str>,
) -> Result<HistoryEntry, String> {
    let dir = data_dir(app)?;
    let settings = crate::settings::load(app);
    // Crash-recovery clips and failed-meeting salvage are kept even when
    // normal dictation recordings are disabled: they exist to be retried.
    let keep_audio = keep_audio_for_entry(settings.save_dictation_audio_enabled(), tags);
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let (id, created_at) = new_id();
    let file = if keep_audio {
        format!("vd-{id}.wav")
    } else {
        String::new()
    };
    let final_path = keep_audio.then(|| dir.join("recordings").join(&file));
    if let Some(path) = final_path.as_deref() {
        if let Err(error) = std::fs::rename(wav_path, path) {
            let _ = std::fs::remove_file(wav_path);
            return Err(error.to_string());
        }
    } else {
        let _ = std::fs::remove_file(wav_path);
    }
    let entry = HistoryEntry {
        id: id.clone(),
        created_at,
        duration_ms,
        source: source.to_string(),
        original_filename: original_filename.map(str::to_string),
        status: status.map(str::to_string),
        model: model.to_string(),
        text: text.to_string(),
        translation: None,
        audio_file: file,
        favorite: false,
        tags: tags.to_vec(),
        warnings: Vec::new(),
        summary: None,
        segments: None,
        original_text: None,
        raw_text: None,
        assistant_action: None,
        cleanup_skipped: false,
        cleanup_skip_reason: None,
        cleanup_skip_warning: None,
        stop_reason: None,
        post_insert_action: None,
        post_insert_result: None,
        language: None,
        language_source: None,
        previous_text: None,
        previous_model: None,
        dictionary_applied: false,
        applied_dictionary_rules: Vec::new(),
        device_id: None,
        variants: Vec::new(),
    };
    let path = match index_path(app) {
        Ok(path) => path,
        Err(error) => {
            if let Some(path) = final_path.as_deref() {
                let _ = std::fs::remove_file(path);
            }
            return Err(error);
        }
    };
    let mut entries = read_entries(&path);
    entries.push(entry.clone());
    let mut plan = plan_prune(
        &mut entries,
        settings.history_limit.or(Some(DEFAULT_HISTORY_LIMIT)),
        settings.retention_days,
    );
    if let Some(limit_bytes) = settings.audio_storage_limit_bytes() {
        let sizes = recording_bytes_by_file(&dir);
        let evicted = plan_audio_budget(&mut entries, &sizes, limit_bytes, Some(&id));
        if !evicted.is_empty() {
            plan.changed = true;
            plan.delete_files.extend(evicted);
        }
    }
    if let Err(e) = write_entries(&path, &entries) {
        if let Some(path) = final_path.as_deref() {
            let _ = std::fs::remove_file(path);
        }
        return Err(e);
    }
    plan.delete_files.sort();
    plan.delete_files.dedup();
    drop(_guard);
    remove_files(&dir, plan.delete_files);
    Ok(entry)
}

/// Recovery buffer (#347): failed, crash-recovered and the latest successful
/// dictations within a 24-hour TTL.
pub const RECOVERY_TTL_SECS: u64 = 24 * 60 * 60;
const RECOVERY_SUCCESS_LIMIT: usize = 10;
const RECOVERY_TOTAL_LIMIT: usize = 50;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct RecoveryItem {
    pub id: String,
    pub created_at: String,
    /// "failed" | "recovered" | "ok"
    pub status: String,
    pub duration_ms: u64,
    pub text: String,
    pub has_audio: bool,
    pub expires_at: u64,
}

#[tauri::command]
pub async fn get_recovery_buffer(
    app: tauri::AppHandle,
    window: tauri::Window,
) -> Result<Vec<RecoveryItem>, String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || recovery_buffer_impl(app))
        .await
        .map_err(|error| error.to_string())
}

fn recovery_buffer_impl(app: tauri::AppHandle) -> Vec<RecoveryItem> {
    let Ok(path) = index_path(&app) else {
        return Vec::new();
    };
    let recordings = data_dir(&app).ok().map(|d| d.join("recordings"));
    let entries = read_entries(&path);
    let exists = |file: &str| {
        recordings
            .as_ref()
            .map(|dir| !file.is_empty() && dir.join(file).is_file())
            .unwrap_or(false)
    };
    build_recovery(&entries, now_secs(), &exists)
}

pub(crate) fn build_recovery(
    entries: &[HistoryEntry],
    now: u64,
    has_audio: &dyn Fn(&str) -> bool,
) -> Vec<RecoveryItem> {
    let mut items = Vec::new();
    let mut successes = 0usize;
    for entry in entries.iter().rev() {
        // File jobs have their own queue and status; keeping cancelled file
        // records here would label a partial transcript as a successful
        // dictation. History still offers re-transcription for them.
        if entry.source == "file" {
            continue;
        }
        let Ok(created) = entry.created_at.parse::<u64>() else {
            continue;
        };
        if now.saturating_sub(created) > RECOVERY_TTL_SECS {
            continue;
        }
        let status = if entry.tags.iter().any(|t| t == "failed")
            || entry.status.as_deref() == Some("failed")
        {
            "failed"
        } else if entry.tags.iter().any(|t| t == "recovered") {
            "recovered"
        } else {
            "ok"
        };
        if status == "ok" {
            if successes >= RECOVERY_SUCCESS_LIMIT {
                continue;
            }
            successes += 1;
        }
        items.push(RecoveryItem {
            id: entry.id.clone(),
            created_at: entry.created_at.clone(),
            status: status.to_string(),
            duration_ms: entry.duration_ms,
            text: entry.text.clone(),
            has_audio: has_audio(&entry.audio_file),
            expires_at: created.saturating_add(RECOVERY_TTL_SECS),
        });
        if items.len() >= RECOVERY_TOTAL_LIMIT {
            break;
        }
    }
    items
}

/// Store a recovered clip as a History entry with empty text, so the user
/// can re-transcribe it (#276).
pub fn record_recovered(
    app: &tauri::AppHandle,
    samples: &[f32],
    source: &str,
) -> Result<HistoryEntry, String> {
    let dir = data_dir(app)?;
    let (id, _) = new_id();
    let tmp = dir.join(format!("vd-{id}-recovered.wav"));
    write_wav(&tmp, samples)?;
    let duration_ms = (samples.len() as u64).saturating_mul(1_000) / 16_000;
    let result = record_from_wav(
        app,
        &tmp,
        duration_ms,
        "",
        source,
        "recovered",
        &["recovered".to_string()],
    );
    if result.is_err() {
        // record_from_wav only removes the final file on an index failure;
        // a missing recordings directory or a failed rename would leave an
        // unreferenced WAV in the data root forever.
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Entries with text, newest first, for the local history chat (#310).
pub fn recent_entries(app: &tauri::AppHandle, limit: usize) -> Vec<HistoryEntry> {
    let Ok(path) = index_path(app) else {
        return Vec::new();
    };
    read_entries(&path)
        .into_iter()
        .rev()
        .filter(|entry| !entry.text.trim().is_empty())
        .take(limit)
        .collect()
}

/// Store the raw ASR text before cleanup for a History entry (#324).
pub fn set_raw_text(app: &tauri::AppHandle, id: &str, raw: &str) -> Result<(), String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries(&path);
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.raw_text = Some(raw.to_string());
    sync_active_variant(entry);
    write_entries(&path, &entries)
}

/// Store the cleanup-skip metadata on a history entry (#323).
pub fn set_cleanup_meta(
    app: &tauri::AppHandle,
    id: &str,
    skipped: bool,
    reason: Option<&str>,
    warning: Option<&str>,
) -> Result<(), String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries(&path);
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.cleanup_skipped = skipped;
    entry.cleanup_skip_reason = reason.map(str::to_string);
    entry.cleanup_skip_warning = warning.map(str::to_string);
    write_entries(&path, &entries)
}

/// Append a non-fatal processing warning to a history entry.
pub fn add_warning(app: &tauri::AppHandle, id: &str, warning: &str) -> Result<(), String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries(&path);
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    let warning = warning.trim();
    if !warning.is_empty() && !entry.warnings.iter().any(|existing| existing == warning) {
        entry.warnings.push(warning.to_string());
        write_entries(&path, &entries)?;
    }
    Ok(())
}

/// Store meeting segments and optional summary on a history entry.
pub fn set_meeting_data(
    app: &tauri::AppHandle,
    id: &str,
    segments: &[TranscriptSegment],
    summary: Option<&str>,
) -> Result<HistoryEntry, String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries(&path);
    let entry = entries
        .iter_mut()
        .find(|entry| entry.id == id)
        .ok_or_else(|| "history entry not found".to_string())?;
    entry.segments = Some(segments.to_vec());
    if let Some(summary) = summary {
        entry.summary = Some(summary.to_string());
    }
    let updated = entry.clone();
    write_entries(&path, &entries)?;
    Ok(updated)
}

/// Store a generated summary on a history entry and return the updated row.
pub fn set_meeting_summary(
    app: &tauri::AppHandle,
    id: &str,
    summary: &str,
) -> Result<HistoryEntry, String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries(&path);
    let entry = entries
        .iter_mut()
        .find(|entry| entry.id == id)
        .ok_or_else(|| "history entry not found".to_string())?;
    entry.summary = Some(summary.to_string());
    let updated = entry.clone();
    write_entries(&path, &entries)?;
    Ok(updated)
}

/// Store the live-session stop reason on a history entry (#348).
pub fn set_stop_reason(app: &tauri::AppHandle, id: &str, reason: &str) -> Result<(), String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries(&path);
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.stop_reason = Some(reason.to_string());
    write_entries(&path, &entries)
}

/// Store the language decision and its source for a history entry (#325).
pub fn set_language_decision(
    app: &tauri::AppHandle,
    id: &str,
    language: Option<&str>,
    source: Option<&str>,
) -> Result<(), String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries(&path);
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.language = language.map(str::to_string);
    entry.language_source = source.map(str::to_string);
    write_entries(&path, &entries)
}

/// Store the actual capture device id on a history entry (#357).
pub fn set_device_id(app: &tauri::AppHandle, id: &str, device: &str) -> Result<(), String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries(&path);
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.device_id = Some(device.to_string());
    write_entries(&path, &entries)
}

/// Store the dictionary edits applied to a history entry (#355).
pub fn set_dictionary_meta(
    app: &tauri::AppHandle,
    id: &str,
    edits: &[crate::dictionary::DictionaryEdit],
) -> Result<(), String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries(&path);
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.dictionary_applied = !edits.is_empty();
    entry.applied_dictionary_rules = edits.to_vec();
    write_entries(&path, &entries)
}

/// Store the per-app post-insert action and its result (#349).
pub fn set_post_insert(
    app: &tauri::AppHandle,
    id: &str,
    action: &str,
    result: &str,
) -> Result<(), String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries(&path);
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.post_insert_action = Some(action.to_string());
    entry.post_insert_result = Some(result.to_string());
    write_entries(&path, &entries)
}

pub fn get_entry(app: &tauri::AppHandle, id: &str) -> Option<HistoryEntry> {
    let path = index_path(app).ok()?;
    read_entries(&path).into_iter().find(|entry| entry.id == id)
}

/// Last dictation text (the translation when there is one) for tray actions.
/// Recent transcript texts, newest first, for local vocabulary suggestions.
pub fn recent_texts(app: &tauri::AppHandle, limit: usize) -> Vec<String> {
    let Ok(path) = index_path(app) else {
        return Vec::new();
    };
    read_entries(&path)
        .into_iter()
        .rev()
        .filter(|entry| !entry.text.trim().is_empty())
        .take(limit)
        .map(|entry| entry.text)
        .collect()
}

pub fn latest_text(app: &tauri::AppHandle) -> Option<String> {
    let path = index_path(app).ok()?;
    let content = std::fs::read_to_string(path).ok()?;
    let entry: HistoryEntry = serde_json::from_str(content.lines().last()?).ok()?;
    if let Some(translation) = entry.translation.filter(|t| !t.trim().is_empty()) {
        return Some(translation);
    }
    if entry.text.trim().is_empty() {
        None
    } else {
        Some(entry.text)
    }
}

/// Latest entry selected for "translate last dictation": its stable id and
/// source text. The id prevents a concurrent dictation from receiving the
/// translation when the result is saved later.
pub fn latest_source_entry(app: &tauri::AppHandle) -> Option<(String, String)> {
    let path = index_path(app).ok()?;
    let content = std::fs::read_to_string(path).ok()?;
    let entry: HistoryEntry = serde_json::from_str(content.lines().last()?).ok()?;
    if entry.text.trim().is_empty() {
        None
    } else {
        Some((entry.id.clone(), entry.text))
    }
}

fn set_translation_in(
    entries: &mut [HistoryEntry],
    id: &str,
    translation: &str,
) -> Result<(), String> {
    let entry = entries
        .iter_mut()
        .find(|entry| entry.id == id)
        .ok_or_else(|| format!("history entry not found: {id}"))?;
    entry.translation = Some(translation.to_string());
    Ok(())
}

/// Attach a translation to the entry chosen before translation started.
pub fn set_translation(app: &tauri::AppHandle, id: &str, translation: &str) -> Result<(), String> {
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let path = index_path(app)?;
    let mut entries = read_entries(&path);
    set_translation_in(&mut entries, id, translation)?;
    write_entries(&path, &entries)
}

#[tauri::command]
pub async fn list_history(
    app: tauri::AppHandle,
    limit: usize,
    offset: Option<usize>,
) -> Result<Vec<HistoryEntry>, String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        list_history_impl(app2, limit, offset.unwrap_or(0))
    })
    .await
    .map_err(|e| format!("join: {e}"))?
}

/// Open a recording with the OS default media player. Used for long files
/// that should not be copied through the webview IPC in one piece.
#[tauri::command]
pub fn open_history_audio(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let entry = get_entry(&app, &id).ok_or("entry not found")?;
    if entry.audio_file.is_empty() {
        return Err("recording was removed".into());
    }
    let path = recording_path(&app, &entry.audio_file)?;
    if !path.is_file() {
        return Err("recording file is missing".into());
    }
    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (&app, &path);
        return Err("opening recordings is not supported on this platform".into());
    }
    Ok(())
}

/// Meeting-only history page used by the Meetings tab so older recordings
/// stay reachable after more than 100 ordinary dictations.
#[tauri::command]
pub async fn list_meeting_history(
    app: tauri::AppHandle,
    window: tauri::Window,
    limit: usize,
    offset: Option<usize>,
) -> Result<Vec<HistoryEntry>, String> {
    crate::require_studio(&window)?;
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = index_path(&app2)?;
        let Ok(content) = std::fs::read_to_string(path) else {
            return Ok(Vec::new());
        };
        let mut entries: Vec<HistoryEntry> = content
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .filter(|entry: &HistoryEntry| entry.source == "meeting")
            .collect();
        entries.reverse();
        Ok(entries
            .into_iter()
            .skip(offset.unwrap_or(0))
            .take(limit.min(100))
            .collect())
    })
    .await
    .map_err(|error| format!("join: {error}"))?
}

fn list_history_impl(
    app: tauri::AppHandle,
    limit: usize,
    offset: usize,
) -> Result<Vec<HistoryEntry>, String> {
    let path = index_path(&app)?;
    let Ok(content) = std::fs::read_to_string(path) else {
        return Ok(Vec::new());
    };
    let mut entries: Vec<HistoryEntry> = content
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    entries.reverse();
    Ok(entries
        .into_iter()
        .skip(offset)
        .take(limit.min(200))
        .collect())
}

#[tauri::command]
pub async fn delete_history(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || delete_history_impl(app, id))
        .await
        .map_err(|e| format!("join: {e}"))?
}

fn delete_history_impl(app: tauri::AppHandle, id: String) -> Result<(), String> {
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let path = index_path(&app)?;
    let mut entries = read_entries(&path);
    let mut removed_file: Option<String> = None;
    entries.retain(|e| {
        if e.id == id {
            removed_file = Some(e.audio_file.clone());
            false
        } else {
            true
        }
    });
    write_entries(&path, &entries)?;
    if let Some(file) = removed_file {
        if !file.is_empty() {
            if let Ok(path) = recording_path(&app, &file) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    Ok(())
}

#[derive(Serialize, Clone)]
pub struct HistoryPrefs {
    pub history_limit: Option<u32>,
    pub retention_days: Option<u32>,
    pub save_dictation_audio: bool,
    pub audio_storage_limit_mb: u32,
}

#[tauri::command]
pub fn get_history_prefs(app: tauri::AppHandle) -> HistoryPrefs {
    let s = crate::settings::load(&app);
    HistoryPrefs {
        history_limit: s.history_limit,
        retention_days: s.retention_days,
        save_dictation_audio: s.save_dictation_audio_enabled(),
        audio_storage_limit_mb: {
            let limit = s.audio_storage_limit_mb.unwrap_or(0);
            if limit == 0 {
                0
            } else {
                limit.clamp(16, 5120)
            }
        },
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_history_prefs(
    app: tauri::AppHandle,
    window: tauri::Window,
    history_limit: Option<u32>,
    retention_days: Option<u32>,
    save_dictation_audio: Option<bool>,
    audio_storage_limit_mb: Option<u32>,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::settings::update(&app, |s| {
            s.history_limit = history_limit;
            s.retention_days = retention_days;
            if let Some(value) = save_dictation_audio {
                s.save_dictation_audio = Some(value);
            }
            if let Some(value) = audio_storage_limit_mb {
                s.audio_storage_limit_mb = Some(if value == 0 { 0 } else { value.clamp(16, 5120) });
            }
        })?;
        prune(
            &app,
            history_limit.or(Some(DEFAULT_HISTORY_LIMIT)),
            retention_days,
        );
        let _ = app.emit("history-updated", ());
        Ok(())
    })
    .await
    .map_err(|error| format!("history prefs task: {error}"))?
}

#[tauri::command]
pub async fn set_history_favorite(
    app: tauri::AppHandle,
    id: String,
    favorite: bool,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || set_history_favorite_impl(app, id, favorite))
        .await
        .map_err(|e| format!("join: {e}"))?
}

fn set_history_favorite_impl(
    app: tauri::AppHandle,
    id: String,
    favorite: bool,
) -> Result<(), String> {
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let path = index_path(&app)?;
    let mut entries = read_entries(&path);
    let mut found = false;
    for entry in entries.iter_mut() {
        if entry.id == id {
            entry.favorite = favorite;
            found = true;
        }
    }
    if found {
        write_entries(&path, &entries)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn get_history_audio(
    app: tauri::AppHandle,
    id: String,
) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || get_history_audio_impl(app, id))
        .await
        .map_err(|e| format!("join: {e}"))?
}

fn get_history_audio_impl(
    app: tauri::AppHandle,
    id: String,
) -> Result<tauri::ipc::Response, String> {
    let path = index_path(&app)?;
    let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let entry = content
        .lines()
        .filter_map(|l| serde_json::from_str::<HistoryEntry>(l).ok())
        .find(|e| e.id == id)
        .ok_or("entry not found")?;
    if entry.audio_file.is_empty() {
        return Err("recording was removed".into());
    }
    let bytes =
        std::fs::read(recording_path(&app, &entry.audio_file)?).map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(bytes))
}

fn read_wav_samples(path: &std::path::Path) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("invalid WAV file".into());
    }
    let mut channels = 1usize;
    let mut data_start = 44usize;
    let mut data_end = bytes.len();
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let body = pos + 8;
        if id == b"fmt " && size >= 4 && body + 4 <= bytes.len() {
            channels = u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]).max(1) as usize;
        } else if id == b"data" {
            data_start = body.min(bytes.len());
            data_end = body.saturating_add(size).min(bytes.len());
            break;
        }
        let next = body.saturating_add(size).saturating_add(size % 2);
        if next <= pos {
            break;
        }
        pos = next;
    }
    if data_start >= data_end {
        return Ok(Vec::new());
    }
    let frame_bytes = channels * 2;
    let data = &bytes[data_start..data_end];
    Ok(data
        .chunks_exact(frame_bytes)
        .map(|frame| {
            let sum: f32 = frame
                .chunks_exact(2)
                .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0)
                .sum();
            sum / channels as f32
        })
        .collect())
}

fn clear_meeting_derived(entry: &mut HistoryEntry) {
    if entry.segments.is_some() || entry.summary.is_some() {
        entry.segments = None;
        entry.summary = None;
    }
}

fn legacy_variant(entry: &HistoryEntry) -> TranscriptVariant {
    TranscriptVariant {
        id: format!("{}-base", entry.id),
        model: entry.model.clone(),
        model_id: None,
        language: entry.language.clone(),
        workflow_id: None,
        text: entry.text.clone(),
        raw_text: entry.raw_text.clone(),
        rtf: None,
        infer_ms: None,
        created_at: entry.created_at.clone(),
        is_active: true,
    }
}

/// Make sure an entry has a variant list with exactly one active variant.
/// Legacy entries get an implicit first variant from their top-level fields.
fn ensure_variants(entry: &mut HistoryEntry) {
    if entry.variants.is_empty() {
        entry.variants.push(legacy_variant(entry));
        return;
    }
    let active = entry
        .variants
        .iter()
        .position(|variant| variant.is_active)
        .or_else(|| {
            entry
                .variants
                .iter()
                .position(|variant| variant.text == entry.text && variant.model == entry.model)
        })
        .unwrap_or(0);
    for (index, variant) in entry.variants.iter_mut().enumerate() {
        variant.is_active = index == active;
    }
}

fn active_variant_index(entry: &HistoryEntry) -> Option<usize> {
    entry.variants.iter().position(|variant| variant.is_active)
}

/// Mirror top-level text/model/raw edits into the active variant when the
/// entry already keeps variant history. Legacy entries without variants stay
/// untouched until a first variant is added.
fn sync_active_variant(entry: &mut HistoryEntry) {
    if let Some(index) = active_variant_index(entry) {
        let variant = &mut entry.variants[index];
        variant.text = entry.text.clone();
        variant.model = entry.model.clone();
        variant.language = entry.language.clone();
        variant.raw_text = entry.raw_text.clone();
    }
}

/// Switch the top-level text/model fields to the selected variant.
fn activate_variant(entry: &mut HistoryEntry, variant_id: &str) -> Result<(), String> {
    ensure_variants(entry);
    let Some(index) = entry.variants.iter().position(|v| v.id == variant_id) else {
        return Err("variant not found".into());
    };
    let selected = entry.variants[index].clone();
    for (i, variant) in entry.variants.iter_mut().enumerate() {
        variant.is_active = i == index;
    }
    entry.text = selected.text.clone();
    entry.model = selected.model.clone();
    entry.language = selected.language.clone();
    entry.raw_text = selected.raw_text.clone();
    entry.translation = None;
    entry.original_text = None;
    entry.assistant_action = None;
    entry.post_insert_action = None;
    entry.post_insert_result = None;
    entry.cleanup_skipped = false;
    entry.cleanup_skip_reason = None;
    entry.cleanup_skip_warning = None;
    entry.stop_reason = None;
    entry.language_source = None;
    entry.previous_text = None;
    entry.previous_model = None;
    entry.warnings.clear();
    entry.dictionary_applied = false;
    entry.applied_dictionary_rules.clear();
    if !selected.text.trim().is_empty() {
        entry
            .tags
            .retain(|tag| tag != "failed" && tag != "recovered");
        if entry.status.is_some() {
            entry.status = Some("done".into());
        }
    }
    clear_meeting_derived(entry);
    Ok(())
}

fn apply_retranscription(entry: &mut HistoryEntry, text: String, model: Option<String>) {
    ensure_variants(entry);
    if entry.text != text {
        entry.previous_text = Some(entry.text.clone());
        entry.previous_model = Some(entry.model.clone());
        entry.translation = None;
        entry.original_text = None;
        entry.raw_text = None;
        entry.cleanup_skipped = false;
        entry.cleanup_skip_reason = None;
        entry.cleanup_skip_warning = None;
        entry.stop_reason = None;
        entry.language = None;
        entry.language_source = None;
        entry.warnings.clear();
        clear_meeting_derived(entry);
    }
    if let Some(model) = model {
        entry.model = model;
    }
    entry.assistant_action = None;
    entry.post_insert_action = None;
    entry.post_insert_result = None;
    entry.dictionary_applied = false;
    entry.applied_dictionary_rules.clear();
    // A successful retry is no longer failed or a pending salvage: it
    // becomes a normal recent transcript in the recovery buffer.
    entry
        .tags
        .retain(|tag| tag != "failed" && tag != "recovered");
    if entry.status.is_some() {
        entry.status = Some("done".to_string());
    }
    entry.text = text;
    if let Some(index) = active_variant_index(entry) {
        let variant = &mut entry.variants[index];
        variant.text = entry.text.clone();
        variant.model = entry.model.clone();
        variant.language = entry.language.clone();
        variant.raw_text = entry.raw_text.clone();
        variant.workflow_id = Some("replace".into());
    }
}

static RETRANSCRIBE_CANCEL: Mutex<Option<HashMap<String, Arc<AtomicBool>>>> = Mutex::new(None);
const MAX_RETRANSCRIBE_MS: u64 = 60 * 60 * 1000;
const MAX_TRANSCRIPT_VARIANTS: usize = 8;

struct RetranscribeCancelGuard(String);

impl Drop for RetranscribeCancelGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = RETRANSCRIBE_CANCEL.lock() {
            if let Some(map) = guard.as_mut() {
                map.remove(&self.0);
            }
        }
    }
}

fn register_retranscribe_cancel(id: &str) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = RETRANSCRIBE_CANCEL.lock() {
        guard
            .get_or_insert_with(HashMap::new)
            .insert(id.to_string(), Arc::clone(&flag));
    }
    flag
}

/// Cancel an in-flight history re-transcription (#309).
#[tauri::command(rename_all = "snake_case")]
pub fn cancel_retranscribe(
    _app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<bool, String> {
    crate::require_studio(&window)?;
    let mut found = false;
    if let Ok(guard) = RETRANSCRIBE_CANCEL.lock() {
        if let Some(flag) = guard.as_ref().and_then(|map| map.get(&id)) {
            flag.store(true, Ordering::Relaxed);
            found = true;
        }
    }
    Ok(found)
}

fn validate_retranscription(entry: &HistoryEntry) -> Result<(), String> {
    if entry.audio_file.is_empty() {
        return Err("recording was removed".into());
    }
    if entry.duration_ms > MAX_RETRANSCRIBE_MS {
        return Err(
            "recording is longer than 60 minutes; re-transcription is unavailable for this entry"
                .into(),
        );
    }
    if entry.source == "meeting" && (entry.segments.is_some() || entry.summary.is_some()) {
        return Err("Meeting recordings with a speaker transcript or summary cannot be re-transcribed; export or copy the transcript instead.".into());
    }
    Ok(())
}

fn append_variant_bounded(entry: &mut HistoryEntry, variant: TranscriptVariant) {
    entry.variants.push(variant);
    while entry.variants.len() > MAX_TRANSCRIPT_VARIANTS {
        if let Some(position) = entry.variants.iter().position(|v| !v.is_active) {
            entry.variants.remove(position);
        } else {
            break;
        }
    }
}

fn progress_percent(done: usize, total: usize) -> u32 {
    done.saturating_mul(100)
        .checked_div(total)
        .unwrap_or(99)
        .min(99) as u32
}

fn active_model_label(app: &tauri::AppHandle) -> Option<String> {
    crate::settings::load(app).active_model.map(|path| {
        std::path::Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or(path)
    })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn retranscribe_history(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
    model_id: Option<String>,
) -> Result<HistoryEntry, String> {
    crate::require_studio(&window)?;
    retranscribe_history_inner(app, id, model_id, false).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn retranscribe_history_variant(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
    model_id: Option<String>,
) -> Result<HistoryEntry, String> {
    crate::require_studio(&window)?;
    retranscribe_history_inner(app, id, model_id, true).await
}

async fn retranscribe_history_inner(
    app: tauri::AppHandle,
    id: String,
    model_id: Option<String>,
    add_variant: bool,
) -> Result<HistoryEntry, String> {
    let entry = {
        let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
        let path = index_path(&app)?;
        read_entries(&path)
            .into_iter()
            .find(|e| e.id == id)
            .ok_or("entry not found")?
    };
    validate_retranscription(&entry)?;
    let samples = read_wav_samples(&recording_path(&app, &entry.audio_file)?)?;
    if samples.is_empty() {
        return Err("recording is empty".into());
    }
    let cancel = register_retranscribe_cancel(&id);
    let _cancel_guard = RetranscribeCancelGuard(id.clone());
    let total = samples.len();
    let _ = app.emit(
        "history-retranscribe-progress",
        serde_json::json!({"id": id, "progress": 0, "status": "running"}),
    );
    let report = |done: usize, total: usize| {
        let percent = progress_percent(done, total);
        let _ = app.emit(
            "history-retranscribe-progress",
            serde_json::json!({"id": id, "progress": percent, "status": "running"}),
        );
    };
    let mgr = app.state::<crate::engine_manager::EngineManager>();
    // Own the worker for the whole swap: a parallel dictation must never
    // meet the substituted model, and a running dictation wins (this call
    // never waits on it).
    let _exclusive = mgr.take_worker_exclusive()?;
    let plan = crate::engine_manager::restore_plan(&mgr);
    let mut infer_ms = 0u64;
    let mut new_model: Option<String> = None;
    let transcription = (|| {
        if let Some(ref mid) = model_id {
            let model = crate::models::model_path_by_id(&app, mid)?;
            new_model = std::path::Path::new(&model)
                .file_name()
                .map(|name| name.to_string_lossy().to_string());
            crate::engine_manager::ensure_model(&app, &mgr, model)?;
        } else {
            crate::engine_manager::ensure_active_model(&app, &mgr)?;
        }
        let started = std::time::Instant::now();
        let result =
            crate::engine_manager::transcribe_clip_progress(&mgr, &samples, &cancel, &report);
        infer_ms = started.elapsed().as_millis() as u64;
        result
    })();
    let text = match transcription {
        Ok(text) => text,
        Err(e) => {
            crate::engine_manager::restore_worker(&app, &mgr, &plan);
            let cancelled = e.contains("cancelled");
            if cancelled {
                log::info!("history: retranscription cancelled");
            } else {
                log::warn!("history: retranscription failed: {e}");
                crate::notices::publish(
                    &app,
                    "history.retranscribe_failed",
                    "error",
                    "Could not re-transcribe the recording; the previous transcript was kept.",
                    serde_json::json!({"id": id, "error": e}),
                    15_000,
                );
            }
            let _ = app.emit(
                "history-retranscribe-progress",
                serde_json::json!({
                    "id": id,
                    "progress": 0,
                    "status": if cancelled { "cancelled" } else { "failed" },
                    "error": e,
                }),
            );
            return Err(e);
        }
    };
    // Restore the original model after a successful re-transcription.
    if model_id.is_some() {
        crate::engine_manager::restore_worker(&app, &mgr, &plan);
    }
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let path = index_path(&app)?;
    let mut entries = read_entries(&path);
    let Some(updated) = entries.iter_mut().find(|e| e.id == id) else {
        return Err("entry was deleted during retranscription".into());
    };
    if add_variant {
        ensure_variants(updated);
        let label = new_model
            .clone()
            .or_else(|| active_model_label(&app))
            .unwrap_or_else(|| updated.model.clone());
        let (variant_id, variant_created) = new_id();
        let rtf = (updated.duration_ms > 0).then(|| infer_ms as f64 / updated.duration_ms as f64);
        append_variant_bounded(
            updated,
            TranscriptVariant {
                id: variant_id,
                model: label,
                model_id: model_id.clone(),
                language: updated.language.clone(),
                workflow_id: Some("retranscribe".into()),
                text: text.clone(),
                raw_text: Some(text.clone()),
                rtf,
                infer_ms: Some(infer_ms),
                created_at: variant_created,
                is_active: false,
            },
        );
    } else {
        apply_retranscription(updated, text, new_model);
    }
    let result = updated.clone();
    write_entries(&path, &entries)?;
    drop(_guard);
    report(total, total);
    let _ = app.emit(
        "history-retranscribe-progress",
        serde_json::json!({"id": id, "progress": 100, "status": "done"}),
    );
    let _ = app.emit("history-updated", ());
    if add_variant {
        crate::notices::publish(
            &app,
            "history.variant_added",
            "info",
            "A comparison variant was added; the active transcript was kept.",
            serde_json::json!({"id": id.to_lowercase(), "model": result.variants.last().map(|v| v.model.clone())}),
            8_000,
        );
    } else {
        crate::notices::publish(
            &app,
            "history.retranscribed",
            "info",
            "The recording was re-transcribed; the previous transcript is kept as the previous revision.",
            serde_json::json!({"id": id.to_lowercase(), "model": result.model}),
            8_000,
        );
    }
    Ok(result)
}

/// Switch which transcript variant is mirrored in the active History fields.
pub(crate) fn activate_history_variant(
    app: &tauri::AppHandle,
    id: &str,
    variant_id: &str,
) -> Result<HistoryEntry, String> {
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let path = index_path(app)?;
    let mut entries = read_entries(&path);
    let Some(updated) = entries.iter_mut().find(|e| e.id == id) else {
        return Err("entry not found".into());
    };
    activate_variant(updated, variant_id)?;
    let result = updated.clone();
    write_entries(&path, &entries)?;
    drop(_guard);
    let _ = app.emit("history-updated", ());
    Ok(result)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_history_variant(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
    variant_id: String,
) -> Result<HistoryEntry, String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || activate_history_variant(&app, &id, &variant_id))
        .await
        .map_err(|error| format!("history variant task: {error}"))?
}

#[tauri::command]
pub async fn search_history(
    app: tauri::AppHandle,
    query: String,
    limit: usize,
) -> Result<Vec<HistoryEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || search_history_impl(app, query, limit))
        .await
        .map_err(|e| format!("join: {e}"))?
}

fn search_history_impl(
    app: tauri::AppHandle,
    query: String,
    limit: usize,
) -> Result<Vec<HistoryEntry>, String> {
    let path = index_path(&app)?;
    let Ok(content) = std::fs::read_to_string(path) else {
        return Ok(Vec::new());
    };
    let entries: Vec<HistoryEntry> = content
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    Ok(crate::history_search::search_ranked(
        &entries, &query, limit,
    ))
}

/// Mark a salvaged entry (audio kept after a failed recognition).
pub(crate) fn tag_failed(app: &tauri::AppHandle, id: &str) {
    let Ok(path) = index_path(app) else { return };
    let Ok(_guard) = HISTORY_LOCK.lock() else {
        return;
    };
    let Ok(content) = std::fs::read_to_string(&path) else {
        return;
    };
    let mut lines: Vec<String> = Vec::new();
    for line in content.lines() {
        let updated = match serde_json::from_str::<HistoryEntry>(line) {
            Ok(mut entry) if entry.id == id => {
                if !entry.tags.iter().any(|t| t == "failed") {
                    entry.tags.push("failed".into());
                }
                serde_json::to_string(&entry).unwrap_or_else(|_| line.to_string())
            }
            _ => line.to_string(),
        };
        lines.push(updated);
    }
    let body = format!("{}\n", lines.join("\n"));
    let _ = crate::atomic_file::write_atomic(&path, body.as_bytes());
}

#[tauri::command]
pub async fn set_history_tags(
    app: tauri::AppHandle,
    id: String,
    tags: Vec<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || set_history_tags_impl(app, id, tags))
        .await
        .map_err(|e| format!("join: {e}"))?
}

fn set_history_tags_impl(
    app: tauri::AppHandle,
    id: String,
    tags: Vec<String>,
) -> Result<(), String> {
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let path = index_path(&app)?;
    let mut entries = read_entries(&path);
    let cleaned: Vec<String> = tags
        .into_iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .take(20)
        .collect();
    let mut found = false;
    for entry in entries.iter_mut() {
        if entry.id == id {
            entry.tags = cleaned.clone();
            found = true;
        }
    }
    if found {
        write_entries(&path, &entries)?;
    }
    Ok(())
}

pub(crate) fn civil_from_epoch(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m) = (rem / 3600, (rem % 3600) / 60);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", y, mo, d, h, m)
}

#[tauri::command]
pub fn export_history(
    app: tauri::AppHandle,
    window: tauri::Window,
    format: String,
    path: String,
) -> Result<usize, String> {
    crate::require_studio(&window)?;
    let idx = index_path(&app)?;
    let content = std::fs::read_to_string(idx).map_err(|e| e.to_string())?;
    let entries: Vec<HistoryEntry> = content
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let body = match format.as_str() {
        "json" => serde_json::to_string_pretty(&entries).map_err(|e| e.to_string())?,
        "md" => {
            let mut out = String::from(
                "# VoiceDeck history

",
            );
            for e in &entries {
                let secs = e.created_at.parse::<u64>().unwrap_or(0);
                out.push_str(&format!(
                    "## {} · {} · {:.1}s
",
                    civil_from_epoch(secs),
                    e.model,
                    e.duration_ms as f64 / 1000.0
                ));
                if !e.tags.is_empty() {
                    out.push_str(&format!(
                        "`{}`

",
                        e.tags
                            .iter()
                            .map(|tag| tag.replace('`', "\\`").replace(['\r', '\n'], " "))
                            .collect::<Vec<_>>()
                            .join("`, `")
                    ));
                } else {
                    out.push('\n');
                }
                out.push_str(&e.text);
                out.push_str(
                    "

",
                );
                if let Some(t) = &e.translation {
                    out.push_str(&format!(
                        "> {t}

"
                    ));
                }
                out.push_str(
                    "---

",
                );
            }
            out
        }
        "txt" => {
            let mut out = String::new();
            for e in &entries {
                let secs = e.created_at.parse::<u64>().unwrap_or(0);
                out.push_str(&format!(
                    "[{}] {}
{}
",
                    civil_from_epoch(secs),
                    e.model,
                    e.text
                ));
                if let Some(t) = &e.translation {
                    out.push_str(&format!(
                        "-> {t}
"
                    ));
                }
                out.push('\n');
            }
            out
        }
        other => return Err(format!("unsupported format: {other}")),
    };
    // Atomic rename replaces a symlink itself instead of following it.
    crate::atomic_file::write_atomic(std::path::Path::new(&path), body.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(entries.len())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Builds the full stats payload for the UI. Always returns every field, even
/// with no history yet: the frontend expects `daily`/`models` to exist.
fn history_stats_json(
    entries: &[HistoryEntry],
    recordings_bytes: u64,
    now: u64,
) -> serde_json::Value {
    let words: u64 = entries
        .iter()
        .map(|e| e.text.split_whitespace().count() as u64)
        .sum();
    let duration_ms: u64 = entries.iter().map(|e| e.duration_ms).sum();
    let favorites = entries.iter().filter(|e| e.favorite).count();
    let since = now.saturating_sub(86_400);
    let recent: Vec<&HistoryEntry> = entries
        .iter()
        .filter(|e| e.created_at.parse::<u64>().unwrap_or(0) >= since)
        .collect();
    let last_24h_count = recent.len();
    let last_24h_duration_ms: u64 = recent.iter().map(|e| e.duration_ms).sum();
    let cleanup_changed = entries.iter().filter(|e| e.raw_text.is_some()).count();
    let dictionary_applied = entries.iter().filter(|e| e.dictionary_applied).count();
    let edited = entries.iter().filter(|e| e.original_text.is_some()).count();
    let mut daily = Vec::new();
    for back in (0..14).rev() {
        let day = now.saturating_sub(back * 86_400);
        let date = epoch_date(day);
        let count = entries
            .iter()
            .filter(|e| {
                let secs = e.created_at.parse::<u64>().unwrap_or(0);
                secs / 86_400 == day / 86_400
            })
            .count();
        daily.push(serde_json::json!({"date": date, "count": count}));
    }
    let mut models = std::collections::BTreeMap::new();
    let mut sources = std::collections::BTreeMap::new();
    let mut active_days = std::collections::HashSet::new();
    for e in entries {
        *models.entry(e.model.clone()).or_insert(0u64) += 1;
        *sources.entry(e.source.clone()).or_insert(0u64) += 1;
        let ts = e.created_at.parse::<u64>().unwrap_or(0);
        if ts > 0 {
            active_days.insert((ts / 86_400) as i64);
        }
    }
    let today = (now / 86_400) as i64;
    let streak_start = if active_days.contains(&today) {
        Some(today)
    } else if active_days.contains(&(today - 1)) {
        Some(today - 1)
    } else {
        None
    };
    let mut streak_days = 0u32;
    if let Some(mut day) = streak_start {
        while active_days.contains(&day) {
            streak_days = streak_days.saturating_add(1);
            day -= 1;
        }
    }
    let wpm = if duration_ms > 0 {
        ((words as f64) / (duration_ms as f64 / 60_000.0) * 10.0).round() / 10.0
    } else {
        0.0
    };
    let mut daily_30 = Vec::new();
    for back in (0..30).rev() {
        let day = now.saturating_sub(back * 86_400);
        let date = epoch_date(day);
        let count = entries
            .iter()
            .filter(|e| {
                let secs = e.created_at.parse::<u64>().unwrap_or(0);
                secs / 86_400 == day / 86_400
            })
            .count();
        daily_30.push(serde_json::json!({"date": date, "count": count}));
    }
    serde_json::json!({
        "entries": entries.len(),
        "recordings_bytes": recordings_bytes,
        "words": words,
        "duration_secs": duration_ms / 1000,
        "wpm": wpm,
        "favorites": favorites,
        "active_days": active_days.len(),
        "streak_days": streak_days,
        "models": models,
        "sources": sources,
        "daily": daily,
        "daily_30": daily_30,
        "last_24h_count": last_24h_count,
        "last_24h_duration_ms": last_24h_duration_ms,
        "cleanup_changed": cleanup_changed,
        "dictionary_applied": dictionary_applied,
        "edited": edited,
    })
}

#[tauri::command]
pub async fn get_history_stats(app: tauri::AppHandle) -> serde_json::Value {
    tauri::async_runtime::spawn_blocking(move || get_history_stats_impl(app))
        .await
        .unwrap_or_else(|_| history_stats_json(&[], 0, unix_now()))
}

fn get_history_stats_impl(app: tauri::AppHandle) -> serde_json::Value {
    let entries: Vec<HistoryEntry> = index_path(&app)
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|content| {
            content
                .lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect()
        })
        .unwrap_or_default();
    let recordings_bytes = data_dir(&app)
        .ok()
        .and_then(|dir| std::fs::read_dir(dir.join("recordings")).ok())
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum::<u64>()
        })
        .unwrap_or(0);
    history_stats_json(&entries, recordings_bytes, unix_now())
}

fn epoch_date(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02}", y, mo, d)
}

/// Store an assistant result in History. Shared by the Studio command and
/// tray actions; the original text is kept for "restore".
pub(crate) fn apply_assistant_text(
    app: &tauri::AppHandle,
    id: &str,
    text: &str,
    action: &str,
) -> Result<(), String> {
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let path = index_path(app)?;
    let mut entries = read_entries(&path);
    let mut found = false;
    for entry in entries.iter_mut() {
        if entry.id == id {
            if entry.original_text.is_none() {
                entry.original_text = Some(entry.text.clone());
            }
            entry.text = text.to_string();
            entry.assistant_action = Some(action.to_string());
            sync_active_variant(entry);
            clear_meeting_derived(entry);
            found = true;
        }
    }
    if found {
        write_entries(&path, &entries)?;
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn apply_assistant_result(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
    text: String,
    action: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    apply_assistant_text(&app, &id, &text, &action)
}

fn merge_dictionary_rules(app: &tauri::AppHandle, rules: &[String]) -> Result<Vec<String>, String> {
    let mut added = Vec::new();
    if rules.is_empty() {
        return Ok(added);
    }
    crate::settings::update(app, |settings| {
        let mut words = settings.custom_words.clone().unwrap_or_default();
        for rule in rules {
            let Some((source, target)) = crate::dictionary::parse_rule_entry(rule) else {
                continue;
            };
            if source == target {
                continue;
            }
            let source_lower = source.to_lowercase();
            words.retain(|existing| {
                crate::dictionary::parse_rule_entry(existing)
                    .map(|(existing_source, _)| existing_source.to_lowercase() != source_lower)
                    .unwrap_or(true)
            });
            if !words.iter().any(|existing| existing == rule) {
                words.push(rule.clone());
                added.push(rule.clone());
            }
        }
        settings.custom_words = Some(words);
    })?;
    Ok(added)
}

/// Save a manual History edit. With `remember_rules` the token diff between
/// the old and new text becomes `from => to` dictionary rules in settings.
#[tauri::command(rename_all = "snake_case")]
pub fn update_history_text(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
    text: String,
    remember_rules: bool,
) -> Result<Vec<String>, String> {
    crate::require_studio(&window)?;
    let corrected = text.trim().to_string();
    if corrected.is_empty() || corrected.chars().count() > 200_000 {
        return Err("text must be 1..200000 characters".into());
    }
    let entry = get_entry(&app, &id).ok_or("history entry not found")?;
    if corrected == entry.text {
        return Ok(Vec::new());
    }
    let derived = if remember_rules {
        crate::dictionary::derive_correction_rules(&entry.text, &corrected)
    } else {
        Vec::new()
    };
    let guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let path = index_path(&app)?;
    let mut entries = read_entries(&path);
    let mut found = false;
    for item in entries.iter_mut() {
        if item.id == id {
            if item.original_text.is_none() {
                item.original_text = Some(item.text.clone());
            }
            item.text = corrected.clone();
            item.assistant_action = Some("edit".to_string());
            sync_active_variant(item);
            clear_meeting_derived(item);
            found = true;
        }
    }
    if !found {
        return Err("history entry not found".into());
    }
    write_entries(&path, &entries)?;
    drop(guard);
    let added = merge_dictionary_rules(&app, &derived)?;
    let _ = app.emit("history-updated", ());
    if !added.is_empty() {
        let _ = app.emit("settings-changed", ());
    }
    Ok(added)
}

#[tauri::command]
pub async fn restore_history_text(
    app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || restore_history_text_impl(app, id))
        .await
        .map_err(|e| format!("join: {e}"))?
}

fn restore_history_text_impl(app: tauri::AppHandle, id: String) -> Result<(), String> {
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let path = index_path(&app)?;
    let mut entries = read_entries(&path);
    let mut found = false;
    for entry in entries.iter_mut() {
        if entry.id == id {
            if let Some(orig) = entry.original_text.take() {
                entry.text = orig;
                sync_active_variant(entry);
                clear_meeting_derived(entry);
            }
            entry.assistant_action = None;
            found = true;
        }
    }
    if found {
        write_entries(&path, &entries)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_limit_prunes_oldest_and_keeps_favorites() {
        let mut entries: Vec<HistoryEntry> = (0..2005)
            .map(|i| HistoryEntry {
                id: format!("id-{i}"),
                created_at: (1_700_000_000u64 + i).to_string(),
                duration_ms: 1000,
                source: "mic".into(),
                original_filename: None,
                status: None,
                model: "m".into(),
                text: format!("text {i}"),
                translation: None,
                audio_file: format!("vd-{i}.wav"),
                favorite: i == 2,
                tags: Vec::new(),
                warnings: Vec::new(),
                summary: None,
                segments: None,
                original_text: None,
                raw_text: None,
                assistant_action: None,
                cleanup_skipped: false,
                cleanup_skip_reason: None,
                cleanup_skip_warning: None,
                stop_reason: None,
                post_insert_action: None,
                post_insert_result: None,
                language: None,
                language_source: None,
                previous_text: None,
                previous_model: None,
                dictionary_applied: false,
                applied_dictionary_rules: Vec::new(),
                device_id: None,
                variants: Vec::new(),
            })
            .collect();
        let plan = plan_prune(&mut entries, Some(DEFAULT_HISTORY_LIMIT), None);
        assert_eq!(entries.len(), DEFAULT_HISTORY_LIMIT as usize);
        assert!(entries.iter().any(|e| e.id == "id-2"));
        assert!(!entries.iter().any(|e| e.id == "id-0"));
        assert!(plan.delete_files.iter().any(|f| f == "vd-0.wav"));
    }

    use super::*;

    fn entry(id: &str, age_days: u64, favorite: bool, audio: &str) -> HistoryEntry {
        HistoryEntry {
            id: id.into(),
            created_at: now_secs().saturating_sub(age_days * 86_400).to_string(),
            duration_ms: 1_000,
            source: "mic".into(),
            original_filename: None,
            status: None,
            model: "test".into(),
            text: id.into(),
            translation: None,
            audio_file: audio.into(),
            favorite,
            tags: Vec::new(),
            warnings: Vec::new(),
            summary: None,
            segments: None,
            original_text: None,
            raw_text: None,
            assistant_action: None,
            cleanup_skipped: false,
            cleanup_skip_reason: None,
            cleanup_skip_warning: None,
            stop_reason: None,
            post_insert_action: None,
            post_insert_result: None,
            language: None,
            language_source: None,
            previous_text: None,
            previous_model: None,
            dictionary_applied: false,
            applied_dictionary_rules: Vec::new(),
            device_id: None,
            variants: Vec::new(),
        }
    }

    #[test]
    fn age_retention_keeps_favorite_recording() {
        let mut entries = vec![
            entry("old-favorite", 40, true, "fav.wav"),
            entry("old-plain", 40, false, "plain.wav"),
            entry("new", 1, false, "new.wav"),
        ];
        let plan = plan_prune(&mut entries, None, Some(30));
        assert_eq!(plan.delete_files, vec!["plain.wav".to_string()]);
        assert_eq!(entries[0].audio_file, "fav.wav");
        assert!(entries[1].audio_file.is_empty());
        assert_eq!(entries[2].audio_file, "new.wav");
    }

    #[test]
    fn retranscription_clears_a_stale_translation_and_cleanup_metadata() {
        let mut e = entry("retry", 0, false, "r.wav");
        e.translation = Some("old translation".into());
        e.original_text = Some("old original".into());
        e.raw_text = Some("old raw".into());
        e.cleanup_skipped = true;
        e.cleanup_skip_reason = Some("capability_short_text".into());
        e.cleanup_skip_warning = Some("missing-punctuation".into());
        e.stop_reason = Some("end_word".into());
        apply_retranscription(
            &mut e,
            "new source text".into(),
            Some("new-model.gguf".into()),
        );
        assert_eq!(e.text, "new source text");
        assert_eq!(e.model, "new-model.gguf");
        assert_eq!(e.previous_text.as_deref(), Some("retry"));
        assert_eq!(e.previous_model.as_deref(), Some("test"));
        assert!(e.translation.is_none());
        assert!(e.original_text.is_none());
        assert!(e.raw_text.is_none());
        assert!(!e.cleanup_skipped);
        assert!(e.cleanup_skip_reason.is_none());
        assert!(e.cleanup_skip_warning.is_none());
        assert!(e.stop_reason.is_none());
    }

    #[test]
    fn translation_is_applied_to_selected_id_not_the_latest_entry() {
        let mut entries = vec![
            entry("first", 2, false, "a.wav"),
            entry("second", 1, false, "b.wav"),
        ];
        set_translation_in(&mut entries, "first", "translated").unwrap();
        assert_eq!(entries[0].translation.as_deref(), Some("translated"));
        assert!(entries[1].translation.is_none());
        assert!(set_translation_in(&mut entries, "missing", "x").is_err());
        assert!(entries
            .iter()
            .all(|e| e.translation.as_deref() != Some("x")));
    }

    #[test]
    fn count_retention_drops_oldest_non_favorites_only() {
        let mut entries = vec![
            entry("old-favorite", 40, true, "fav.wav"),
            entry("old-plain", 39, false, "plain.wav"),
            entry("new", 1, false, "new.wav"),
        ];
        let plan = plan_prune(&mut entries, Some(2), None);
        assert_eq!(plan.delete_files, vec!["plain.wav".to_string()]);
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["old-favorite", "new"]);
    }

    #[test]
    fn successful_retry_clears_failed_state_and_cancelled_status() {
        let mut failed = entry("retry", 1, true, "old.wav");
        failed.tags = vec!["failed".into()];
        super::apply_retranscription(&mut failed, "new text".into(), None);
        assert_eq!(failed.text, "new text");
        assert!(!failed.tags.iter().any(|tag| tag == "failed"));
        assert!(!failed.tags.iter().any(|tag| tag == "recovered"));

        let mut cancelled_file = entry("file-retry", 2, false, "file.wav");
        cancelled_file.source = "file".into();
        cancelled_file.status = Some("cancelled".into());
        super::apply_retranscription(&mut cancelled_file, "full text".into(), None);
        assert_eq!(cancelled_file.status.as_deref(), Some("done"));
    }

    #[test]
    fn file_metadata_round_trips_and_legacy_rows_stay_readable() {
        let value = serde_json::json!({
            "id": "x",
            "created_at": "1",
            "duration_ms": 1000,
            "source": "file",
            "model": "m",
            "text": "hello",
            "audio_file": "a.wav",
            "original_filename": "talk.m4a",
            "status": "done"
        });
        let entry: super::HistoryEntry = serde_json::from_value(value.clone()).expect("file entry");
        assert_eq!(entry.original_filename.as_deref(), Some("talk.m4a"));
        assert_eq!(entry.status.as_deref(), Some("done"));
        assert!(!entry.cleanup_skipped);
        assert!(entry.stop_reason.is_none());

        let mut metadata = value.clone();
        metadata["cleanup_skipped"] = serde_json::json!(true);
        metadata["cleanup_skip_reason"] = serde_json::json!("capability_short_text");
        metadata["cleanup_skip_warning"] = serde_json::json!("missing-punctuation");
        metadata["stop_reason"] = serde_json::json!("end_word");
        let entry: super::HistoryEntry = serde_json::from_value(metadata).expect("metadata entry");
        assert!(entry.cleanup_skipped);
        assert_eq!(
            entry.cleanup_skip_reason.as_deref(),
            Some("capability_short_text")
        );
        assert_eq!(
            entry.cleanup_skip_warning.as_deref(),
            Some("missing-punctuation")
        );
        assert_eq!(entry.stop_reason.as_deref(), Some("end_word"));
        let mut legacy = value;
        legacy
            .as_object_mut()
            .expect("object")
            .remove("original_filename");
        legacy.as_object_mut().expect("object").remove("status");
        let entry: super::HistoryEntry = serde_json::from_value(legacy).expect("legacy entry");
        assert!(entry.original_filename.is_none());
        assert!(entry.status.is_none());
    }

    #[test]
    fn count_limit_below_favorites_keeps_every_favorite() {
        let mut entries = vec![
            entry("fav-a", 40, true, "a.wav"),
            entry("plain", 30, false, "plain.wav"),
            entry("fav-b", 20, true, "b.wav"),
            entry("new", 1, false, "new.wav"),
        ];
        let plan = plan_prune(&mut entries, Some(1), None);
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["fav-a", "fav-b"]);
        assert_eq!(
            plan.delete_files,
            vec!["new.wav".to_string(), "plain.wav".to_string()]
        );
    }
}

#[cfg(test)]
mod transcript_variant_tests {
    use super::*;
    use serde_json::json;

    fn base() -> HistoryEntry {
        serde_json::from_value(json!({
            "id": "e1",
            "created_at": "100",
            "duration_ms": 1000,
            "source": "mic",
            "model": "model-a",
            "text": "original text",
            "audio_file": "e1.wav"
        }))
        .expect("entry")
    }

    #[test]
    fn legacy_entry_gets_implicit_variant_and_switching_updates_active_fields() {
        let mut entry = base();
        ensure_variants(&mut entry);
        assert_eq!(entry.variants.len(), 1);
        assert!(entry.variants[0].is_active);
        assert_eq!(entry.variants[0].text, "original text");

        entry.variants.push(TranscriptVariant {
            id: "v2".into(),
            model: "model-b".into(),
            model_id: Some("model-b".into()),
            language: Some("ru".into()),
            workflow_id: Some("retranscribe".into()),
            text: "better text".into(),
            raw_text: Some("better text".into()),
            rtf: Some(0.5),
            infer_ms: Some(500),
            created_at: "200".into(),
            is_active: false,
        });
        activate_variant(&mut entry, "v2").expect("activate");
        assert_eq!(entry.text, "better text");
        assert_eq!(entry.model, "model-b");
        assert_eq!(entry.variants.iter().filter(|v| v.is_active).count(), 1);
        assert!(
            entry
                .variants
                .iter()
                .find(|v| v.id == "v2")
                .unwrap()
                .is_active
        );
        assert_eq!(entry.variants[0].text, "original text");
        assert!(activate_variant(&mut entry, "missing").is_err());
    }

    #[test]
    fn top_level_edits_sync_into_active_variant() {
        let mut entry = base();
        ensure_variants(&mut entry);
        entry.text = "edited text".into();
        entry.raw_text = Some("edited raw".into());
        sync_active_variant(&mut entry);
        assert_eq!(entry.variants[0].text, "edited text");
        assert_eq!(entry.variants[0].raw_text.as_deref(), Some("edited raw"));
    }

    #[test]
    fn activating_empty_recovery_variant_keeps_recovery_status() {
        let mut entry = base();
        entry.text = String::new();
        entry.status = Some("failed".into());
        entry.tags = vec!["recovery".into(), "failed".into()];
        ensure_variants(&mut entry);
        let base_id = entry.variants[0].id.clone();
        entry.variants.push(TranscriptVariant {
            id: "good".into(),
            model: "m2".into(),
            model_id: None,
            language: None,
            workflow_id: None,
            text: "recognized".into(),
            raw_text: None,
            rtf: None,
            infer_ms: None,
            created_at: "200".into(),
            is_active: false,
        });
        activate_variant(&mut entry, &base_id).expect("activate base");
        assert_eq!(entry.status.as_deref(), Some("failed"));
        assert!(entry.tags.contains(&"failed".to_string()));
        activate_variant(&mut entry, "good").expect("activate good");
        assert_eq!(entry.status.as_deref(), Some("done"));
        assert!(!entry.tags.contains(&"failed".to_string()));
    }

    #[test]
    fn replace_retranscription_updates_active_variant_in_place() {
        let mut entry = base();
        apply_retranscription(&mut entry, "new text".into(), Some("model-c".into()));
        assert_eq!(entry.variants.len(), 1);
        assert_eq!(entry.variants[0].text, "new text");
        assert_eq!(entry.variants[0].model, "model-c");
        assert!(entry.variants[0].is_active);
        assert_eq!(entry.text, "new text");
    }
}

#[cfg(test)]
mod audio_budget_tests {
    use super::*;
    use serde_json::json;

    fn entry(id: &str, created: &str, audio: &str, favorite: bool) -> HistoryEntry {
        serde_json::from_value(json!({
            "id": id,
            "created_at": created,
            "duration_ms": 1000,
            "source": "mic",
            "model": "m",
            "text": "t",
            "audio_file": audio,
            "favorite": favorite
        }))
        .expect("entry")
    }

    #[test]
    fn audio_budget_evicts_oldest_non_favorites_but_keeps_text_and_current() {
        let mut entries = vec![
            entry("old", "100", "old.wav", false),
            entry("fav", "200", "fav.wav", true),
            entry("new", "300", "new.wav", false),
        ];
        let mut sizes = HashMap::new();
        sizes.insert("old.wav".to_string(), 600u64);
        sizes.insert("fav.wav".to_string(), 700u64);
        sizes.insert("new.wav".to_string(), 500u64);
        let evicted = plan_audio_budget(&mut entries, &sizes, 1000, Some("new"));
        assert_eq!(evicted, vec!["old.wav"]);
        assert!(entries[0].audio_file.is_empty());
        assert_eq!(entries[0].text, "t");
        assert_eq!(entries[1].audio_file, "fav.wav");
        assert_eq!(entries[2].audio_file, "new.wav");
        let evicted = plan_audio_budget(&mut entries, &sizes, 1000, None);
        assert_eq!(evicted, vec!["new.wav"]);
        assert_eq!(entries[1].audio_file, "fav.wav");
        assert!(entries[2].audio_file.is_empty());
    }
}

#[cfg(test)]
mod recovery_buffer_tests {
    use super::{build_recovery, HistoryEntry, RECOVERY_TTL_SECS};

    fn entry(id: &str, created: u64, tags: &[&str], text: &str) -> HistoryEntry {
        HistoryEntry {
            id: id.into(),
            created_at: created.to_string(),
            duration_ms: 1_000,
            source: "mic".into(),
            original_filename: None,
            status: None,
            model: "test".into(),
            text: text.into(),
            translation: None,
            audio_file: format!("{id}.wav"),
            favorite: false,
            tags: tags.iter().map(|t| t.to_string()).collect(),
            warnings: Vec::new(),
            summary: None,
            segments: None,
            original_text: None,
            raw_text: None,
            assistant_action: None,
            cleanup_skipped: false,
            cleanup_skip_reason: None,
            cleanup_skip_warning: None,
            stop_reason: None,
            post_insert_action: None,
            post_insert_result: None,
            language: None,
            language_source: None,
            previous_text: None,
            previous_model: None,
            dictionary_applied: false,
            applied_dictionary_rules: Vec::new(),
            device_id: None,
            variants: Vec::new(),
        }
    }

    #[test]
    fn keeps_failed_and_limits_successes_within_ttl() {
        let now = 1_000_000u64;
        let mut entries = vec![entry("old", now - RECOVERY_TTL_SECS - 1, &["failed"], "")];
        entries.push(entry("failed", now - 60, &["failed"], ""));
        entries.push(entry("recovered", now - 30, &["recovered"], ""));
        for i in 0..15 {
            entries.push(entry(&format!("ok{i}"), now - 10 - i, &[], "text"));
        }
        let mut file = entry("file", now - 5, &[], "partial file text");
        file.source = "file".into();
        file.status = Some("cancelled".into());
        entries.push(file);
        let items = build_recovery(&entries, now, &|_| true);
        assert!(items.iter().all(|item| item.id != "old"));
        assert!(items.iter().any(|item| item.id == "failed"));
        assert!(items.iter().any(|item| item.id == "recovered"));
        assert_eq!(items.iter().filter(|item| item.status == "ok").count(), 10);
        assert!(items.iter().all(|item| item.id != "file"));
        let recovered = items.iter().find(|item| item.id == "recovered").unwrap();
        assert_eq!(recovered.expires_at, now - 30 + RECOVERY_TTL_SECS);
    }

    #[test]
    fn failed_status_with_recovery_tag_is_classified_failed() {
        let now = 1_000_000u64;
        let mut failed = entry("meeting-failed", now - 10, &["recovery"], "");
        failed.source = "meeting".into();
        failed.status = Some("failed".into());
        let items = build_recovery(&[failed], now, &|_| true);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].status, "failed");
    }
}

#[cfg(test)]
mod history_stats_tests {
    use super::{history_stats_json, HistoryEntry};

    fn entry(created: u64, text: &str, model: &str, favorite: bool) -> HistoryEntry {
        serde_json::from_value(serde_json::json!({
            "id": format!("id-{created}-{model}"),
            "created_at": created.to_string(),
            "duration_ms": 1_000,
            "source": "mic",
            "model": model,
            "text": text,
            "audio_file": "a.wav",
            "favorite": favorite,
        }))
        .unwrap()
    }

    #[test]
    fn empty_history_returns_full_stats_shape() {
        let now = 1_700_000_000u64;
        let stats = history_stats_json(&[], 0, now);
        assert_eq!(stats["entries"], 0);
        assert_eq!(stats["words"], 0);
        assert_eq!(stats["duration_secs"], 0);
        assert_eq!(stats["favorites"], 0);
        assert_eq!(stats["recordings_bytes"], 0);
        assert!(stats["models"].as_object().unwrap().is_empty());
        let daily = stats["daily"].as_array().unwrap();
        assert_eq!(daily.len(), 14);
        assert!(daily.iter().all(|d| d["count"] == 0));
        assert_eq!(daily[13]["date"], super::epoch_date(now));
    }

    #[test]
    fn stats_group_entries_by_day_and_model() {
        let now = 1_700_000_000u64;
        let stats = history_stats_json(
            &[
                entry(now, "hello world", "m1", true),
                entry(now - 86_400, "one", "m2", false),
            ],
            1_234,
            now,
        );
        assert_eq!(stats["entries"], 2);
        assert_eq!(stats["words"], 3);
        assert_eq!(stats["duration_secs"], 2);
        assert_eq!(stats["favorites"], 1);
        assert_eq!(stats["recordings_bytes"], 1_234);
        assert_eq!(stats["models"]["m1"], 1);
        assert_eq!(stats["models"]["m2"], 1);
        let daily = stats["daily"].as_array().unwrap();
        assert_eq!(daily[13]["count"], 1);
        assert_eq!(daily[12]["count"], 1);
        assert_eq!(daily[11]["count"], 0);
    }
}

#[cfg(test)]
mod wav_reader_tests {
    use super::read_wav_samples;

    fn stereo_wav(frames: &[(i16, i16)]) -> Vec<u8> {
        let data_len = (frames.len() * 4) as u32;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16_000u32.to_le_bytes());
        out.extend_from_slice(&64_000u32.to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for (left, right) in frames {
            out.extend_from_slice(&left.to_le_bytes());
            out.extend_from_slice(&right.to_le_bytes());
        }
        out
    }

    #[test]
    fn stereo_meeting_wav_is_mixed_to_mono_for_retranscription() {
        let path = std::env::temp_dir().join(format!(
            "vd-stereo-mix-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let bytes = stereo_wav(&[(16_000, -16_000), (8_000, 8_000)]);
        std::fs::write(&path, bytes).expect("write wav");
        let samples = read_wav_samples(&path).expect("read samples");
        let _ = std::fs::remove_file(&path);
        assert_eq!(samples.len(), 2);
        assert!(samples[0].abs() < 0.001);
        assert!((samples[1] - 8_000.0 / 32_768.0).abs() < 0.001);
    }
}

#[cfg(test)]
mod readiness_tests {
    use super::*;
    use serde_json::json;

    fn entry(
        id: &str,
        created: u64,
        text: &str,
        source: &str,
        model: &str,
        tags: &[&str],
        favorite: bool,
    ) -> HistoryEntry {
        serde_json::from_value(json!({
            "id": id,
            "created_at": created.to_string(),
            "duration_ms": 1000,
            "source": source,
            "model": model,
            "text": text,
            "audio_file": format!("{id}.wav"),
            "favorite": favorite,
            "tags": tags
        }))
        .expect("entry")
    }

    fn variant(id: &str, model: &str, text: &str, active: bool) -> TranscriptVariant {
        TranscriptVariant {
            id: id.into(),
            model: model.into(),
            model_id: None,
            language: None,
            workflow_id: None,
            text: text.into(),
            raw_text: None,
            rtf: None,
            infer_ms: None,
            created_at: "10".into(),
            is_active: active,
        }
    }

    #[test]
    fn ensure_variants_normalizes_exactly_one_active_variant() {
        let mut e = entry("e", 10, "base", "mic", "m", &[], false);
        e.variants = vec![
            variant("a", "m", "base", true),
            variant("b", "m2", "other", true),
        ];
        ensure_variants(&mut e);
        assert_eq!(e.variants.iter().filter(|v| v.is_active).count(), 1);
        assert!(e.variants[0].is_active);
        assert!(!e.variants[1].is_active);

        e.variants = vec![
            variant("a", "m", "old", false),
            variant("b", "m", "base", false),
        ];
        ensure_variants(&mut e);
        assert!(!e.variants[0].is_active);
        assert!(e.variants[1].is_active);

        e.variants = vec![
            variant("a", "x", "nope", false),
            variant("b", "y", "nope2", false),
        ];
        ensure_variants(&mut e);
        assert!(e.variants[0].is_active);
        assert_eq!(e.variants.iter().filter(|v| v.is_active).count(), 1);
    }

    #[test]
    fn activate_variant_clears_derived_fields_and_keeps_unrelated_tags() {
        let mut e: HistoryEntry = serde_json::from_value(json!({
            "id": "e",
            "created_at": "10",
            "duration_ms": 1000,
            "source": "meeting",
            "model": "m",
            "text": "base",
            "audio_file": "e.wav",
            "favorite": true,
            "tags": ["failed", "recovered", "keep"],
            "status": "failed",
            "translation": "old translation",
            "original_text": "old original",
            "raw_text": "old raw",
            "assistant_action": "fix",
            "post_insert_action": "letter",
            "post_insert_result": "ok",
            "cleanup_skipped": true,
            "cleanup_skip_reason": "capability_short_text",
            "cleanup_skip_warning": "missing-punctuation",
            "stop_reason": "end_word",
            "language": "ru",
            "language_source": "detected",
            "previous_text": "prev",
            "previous_model": "prev-model",
            "warnings": ["w1"],
            "dictionary_applied": true,
            "applied_dictionary_rules": [{
                "term": "b", "start": 0, "end": 1, "before": "a", "after": "b"
            }],
            "summary": "old summary",
            "segments": [{"start_ms": 0, "end_ms": 100, "speaker": "you", "text": "base"}]
        }))
        .expect("entry");
        e.variants = vec![
            variant("base", "m", "base", true),
            TranscriptVariant {
                raw_text: Some("fresh raw".into()),
                language: Some("en".into()),
                ..variant("alt", "m2", "fresh text", false)
            },
        ];
        activate_variant(&mut e, "alt").expect("activate");
        assert_eq!(e.text, "fresh text");
        assert_eq!(e.model, "m2");
        assert_eq!(e.language.as_deref(), Some("en"));
        assert_eq!(e.raw_text.as_deref(), Some("fresh raw"));
        assert!(e.favorite);
        assert_eq!(e.tags, vec!["keep".to_string()]);
        assert_eq!(e.status.as_deref(), Some("done"));
        assert!(e.translation.is_none());
        assert!(e.original_text.is_none());
        assert!(e.assistant_action.is_none());
        assert!(e.post_insert_action.is_none());
        assert!(e.post_insert_result.is_none());
        assert!(!e.cleanup_skipped);
        assert!(e.cleanup_skip_reason.is_none());
        assert!(e.cleanup_skip_warning.is_none());
        assert!(e.stop_reason.is_none());
        assert!(e.language_source.is_none());
        assert!(e.previous_text.is_none());
        assert!(e.previous_model.is_none());
        assert!(e.warnings.is_empty());
        assert!(!e.dictionary_applied);
        assert!(e.applied_dictionary_rules.is_empty());
        assert!(e.summary.is_none());
        assert!(e.segments.is_none());
        assert!(!e.variants[0].is_active && e.variants[1].is_active);
    }

    #[test]
    fn model_only_retranscription_keeps_previous_text_absent() {
        let mut e = entry("e", 10, "same", "mic", "old-model", &[], false);
        apply_retranscription(&mut e, "same".into(), Some("new-model".into()));
        assert_eq!(e.model, "new-model");
        assert_eq!(e.variants[0].model, "new-model");
        assert!(e.previous_text.is_none());
        assert!(e.previous_model.is_none());
    }

    #[test]
    fn audio_retention_helper_and_budget_edges() {
        assert!(!keep_audio_for_entry(false, &[]));
        assert!(!keep_audio_for_entry(false, &["other".into()]));
        assert!(keep_audio_for_entry(false, &["recovered".into()]));
        assert!(keep_audio_for_entry(false, &["recovery".into()]));
        assert!(keep_audio_for_entry(true, &[]));
        let mut entries = vec![
            entry("old", 100, "a", "mic", "m", &[], false),
            entry("fav", 200, "b", "mic", "m", &[], true),
            entry("cur", 300, "c", "mic", "m", &[], false),
        ];
        let sizes: HashMap<String, u64> = [
            ("old.wav".to_string(), 600),
            ("fav.wav".to_string(), 700),
            ("cur.wav".to_string(), 500),
        ]
        .into_iter()
        .collect();
        assert!(plan_audio_budget(&mut entries, &sizes, 1800, Some("cur")).is_empty());
        assert_eq!(
            plan_audio_budget(&mut entries, &sizes, 1000, Some("cur")),
            vec!["old.wav"]
        );
        assert!(entries[0].audio_file.is_empty());
        assert_eq!(entries[1].audio_file, "fav.wav");
        assert_eq!(entries[2].audio_file, "cur.wav");
        let mut protected = vec![
            entry("old", 100, "a", "mic", "m", &[], false),
            entry("fav", 200, "b", "mic", "m", &[], true),
        ];
        let sizes2: HashMap<String, u64> =
            [("old.wav".to_string(), 600), ("fav.wav".to_string(), 700)]
                .into_iter()
                .collect();
        assert!(plan_audio_budget(&mut protected, &sizes2, 1, Some("old")).is_empty());
        assert_eq!(protected[0].audio_file, "old.wav");
    }

    #[allow(clippy::too_many_arguments)]
    fn stat_entry(
        id: &str,
        created: u64,
        text: &str,
        duration_ms: u64,
        model: &str,
        source: &str,
        favorite: bool,
        raw: bool,
        dict: bool,
        edited: bool,
    ) -> HistoryEntry {
        let mut value = json!({
            "id": id,
            "created_at": created.to_string(),
            "duration_ms": duration_ms,
            "source": source,
            "model": model,
            "text": text,
            "audio_file": format!("{id}.wav"),
            "favorite": favorite,
            "tags": []
        });
        if raw {
            value["raw_text"] = json!("raw text");
        }
        if dict {
            value["dictionary_applied"] = json!(true);
        }
        if edited {
            value["original_text"] = json!("original text");
        }
        serde_json::from_value(value).expect("entry")
    }

    #[test]
    fn extended_stats_report_wpm_activity_streak_sources_and_daily() {
        let now = 1_700_000_000u64;
        let day = (now / 86_400) * 86_400;
        let entries = vec![
            stat_entry(
                "today",
                day + 10,
                "one two three four",
                60_000,
                "m1",
                "mic",
                true,
                true,
                true,
                true,
            ),
            stat_entry(
                "yesterday",
                day - 1,
                "two three",
                30_000,
                "m2",
                "system",
                false,
                false,
                false,
                false,
            ),
            stat_entry(
                "two",
                day - 86_401,
                "four",
                30_000,
                "m1",
                "file",
                false,
                false,
                false,
                false,
            ),
            stat_entry(
                "ten",
                day - 10 * 86_400 + 10,
                "five six",
                30_000,
                "m2",
                "mic",
                false,
                false,
                false,
                false,
            ),
        ];
        let stats = history_stats_json(&entries, 999, now);
        assert_eq!(stats["entries"], 4);
        assert_eq!(stats["words"], 9);
        assert_eq!(stats["duration_secs"], 150);
        assert_eq!(stats["wpm"], 3.6);
        assert_eq!(stats["favorites"], 1);
        assert_eq!(stats["active_days"], 4);
        assert_eq!(stats["streak_days"], 3);
        assert_eq!(stats["recordings_bytes"], 999);
        assert_eq!(stats["models"]["m1"], 2);
        assert_eq!(stats["models"]["m2"], 2);
        assert_eq!(stats["sources"]["mic"], 2);
        assert_eq!(stats["sources"]["system"], 1);
        assert_eq!(stats["sources"]["file"], 1);
        assert_eq!(stats["last_24h_count"], 2);
        assert_eq!(stats["last_24h_duration_ms"], 90_000);
        assert_eq!(stats["cleanup_changed"], 1);
        assert_eq!(stats["dictionary_applied"], 1);
        assert_eq!(stats["edited"], 1);
        let daily = stats["daily_30"].as_array().unwrap();
        assert_eq!(daily.len(), 30);
        assert_eq!(daily[29]["date"], epoch_date(now));
        assert_eq!(daily[29]["count"], 1);
        assert_eq!(daily[28]["count"], 1);
        assert_eq!(daily[27]["count"], 1);
        assert_eq!(daily[19]["count"], 1);
    }

    #[test]
    fn stats_streak_handles_yesterday_only_and_bad_timestamps() {
        let now = 1_700_000_000u64;
        let day = (now / 86_400) * 86_400;
        let mut bad = stat_entry(
            "bad", day, "ignored", 1_000, "m", "api", false, false, false, false,
        );
        bad.created_at = "not-a-timestamp".into();
        let stats = history_stats_json(
            &[
                stat_entry(
                    "y",
                    day - 1,
                    "one",
                    1_000,
                    "m",
                    "mic",
                    false,
                    false,
                    false,
                    false,
                ),
                stat_entry(
                    "y2",
                    day - 86_400 - 1,
                    "two",
                    1_000,
                    "m",
                    "mic",
                    false,
                    false,
                    false,
                    false,
                ),
                bad,
            ],
            0,
            now,
        );
        assert_eq!(stats["active_days"], 2);
        assert_eq!(stats["streak_days"], 2);
        let empty = history_stats_json(&[], 0, now);
        assert_eq!(empty["wpm"], 0.0);
        assert_eq!(empty["active_days"], 0);
        assert_eq!(empty["streak_days"], 0);
        assert_eq!(empty["daily_30"].as_array().unwrap().len(), 30);
        assert_eq!(empty["sources"].as_object().unwrap().len(), 0);
    }

    #[test]
    fn progress_epoch_and_recording_name_guards() {
        assert_eq!(progress_percent(0, 10), 0);
        assert_eq!(progress_percent(1, 2), 50);
        assert_eq!(progress_percent(10, 10), 99);
        assert_eq!(progress_percent(0, 0), 99);
        assert_eq!(epoch_date(0), "1970-01-01");
        assert_eq!(epoch_date(86_400), "1970-01-02");
        assert_eq!(epoch_date(1_700_000_000), "2023-11-14");
        assert!(safe_recording_name("vd-1.wav"));
        for bad in ["", ".", "..", "a/b.wav", r"a\b.wav"] {
            assert!(!safe_recording_name(bad), "{bad}");
        }
    }
}

#[cfg(test)]
mod variant_limit_tests {
    use super::*;
    use serde_json::json;

    fn entry(source: &str, duration_ms: u64, audio: &str) -> HistoryEntry {
        serde_json::from_value(json!({
            "id": "e1",
            "created_at": "10",
            "duration_ms": duration_ms,
            "source": source,
            "model": "m",
            "text": "text",
            "audio_file": audio
        }))
        .expect("entry")
    }

    #[test]
    fn retranscription_eligibility_rejects_removed_long_and_meeting_entries() {
        let mut e = entry("mic", 60_000, "");
        assert!(validate_retranscription(&e)
            .unwrap_err()
            .contains("removed"));
        e.audio_file = "e.wav".into();
        assert!(validate_retranscription(&e).is_ok());
        e.duration_ms = MAX_RETRANSCRIBE_MS;
        assert!(validate_retranscription(&e).is_ok());
        e.duration_ms = MAX_RETRANSCRIBE_MS + 1;
        assert!(validate_retranscription(&e)
            .unwrap_err()
            .contains("60 minutes"));
        e.duration_ms = 1_000;
        e.source = "meeting".into();
        e.segments = Some(Vec::new());
        assert!(validate_retranscription(&e)
            .unwrap_err()
            .contains("Meeting recordings"));
        e.segments = None;
        e.summary = Some("summary".into());
        assert!(validate_retranscription(&e)
            .unwrap_err()
            .contains("Meeting recordings"));
        e.summary = None;
        assert!(validate_retranscription(&e).is_ok());
        e.source = "mic".into();
        e.summary = Some("summary".into());
        assert!(validate_retranscription(&e).is_ok());
    }

    #[test]
    fn append_variant_bounded_keeps_active_and_drops_oldest_inactive() {
        let mut e = entry("mic", 1_000, "e.wav");
        e.variants = (0..MAX_TRANSCRIPT_VARIANTS)
            .map(|index| TranscriptVariant {
                id: format!("v{index}"),
                model: "m".into(),
                model_id: None,
                language: None,
                workflow_id: None,
                text: format!("text {index}"),
                raw_text: None,
                rtf: None,
                infer_ms: None,
                created_at: "10".into(),
                is_active: index == 0,
            })
            .collect();
        append_variant_bounded(
            &mut e,
            TranscriptVariant {
                id: "new".into(),
                model: "m2".into(),
                model_id: None,
                language: None,
                workflow_id: Some("retranscribe".into()),
                text: "new text".into(),
                raw_text: Some("new text".into()),
                rtf: None,
                infer_ms: Some(100),
                created_at: "20".into(),
                is_active: false,
            },
        );
        assert_eq!(e.variants.len(), MAX_TRANSCRIPT_VARIANTS);
        assert!(e.variants[0].is_active);
        assert!(!e.variants.iter().any(|v| v.id == "v1"));
        assert!(e.variants.iter().any(|v| v.id == "new"));
        assert_eq!(e.variants.iter().filter(|v| v.is_active).count(), 1);
    }
}
