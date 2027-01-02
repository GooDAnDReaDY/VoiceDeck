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
    /// Application the dictation was inserted into (normalized exe name, #361).
    #[serde(default)]
    pub app: Option<String>,
    /// Resolved profile context (#409): app bundle id, normalized page host,
    /// selected profile id and the matching source.
    #[serde(default)]
    pub app_bundle_id: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub matched_by: Option<String>,
    /// Ordered deterministic output steps applied to this dictation (#359).
    #[serde(default)]
    pub applied_steps: Option<Vec<String>>,
    /// Meeting confirmation metadata (#422): manual | auto-detected trigger
    /// and manual | countdown | cancelled | auto confirmation.
    #[serde(default)]
    pub trigger: Option<String>,
    #[serde(default)]
    pub confirmed: Option<String>,
    /// Original file name for `source == "file"` records (#345).
    #[serde(default)]
    pub original_filename: Option<String>,
    /// Processing status for file records: done | cancelled.
    #[serde(default)]
    pub status: Option<String>,
    /// Why a cancelled dictation ended (#380): cancel | discard.
    #[serde(default)]
    pub cancel_reason: Option<String>,
    /// Cancel shortcut policy active when cancelled (#380): instant | double | off.
    #[serde(default)]
    pub cancel_mode: Option<String>,
    /// Stable file-processing error code (#485): no_audio_stream |
    /// decode_failed | empty_audio | unsupported_container.
    #[serde(default)]
    pub error_code: Option<String>,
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
    /// Word timings aligned to `text` for click-to-play and subtitles
    /// (#392, #461). Absent on entries created before this field existed.
    #[serde(default)]
    pub words: Option<Vec<crate::timestamps::WordStamp>>,
    #[serde(default)]
    pub original_text: Option<String>,
    /// Raw ASR text before cleanup, when it differs from `text` (#324).
    #[serde(default)]
    pub raw_text: Option<String>,
    #[serde(default)]
    pub assistant_action: Option<String>,
    /// Assistant result delivery route (#375): insert | panel.
    #[serde(default)]
    pub delivery: Option<String>,
    /// Idempotent insertion outcome (#496): insert_confirmed |
    /// duplicate_suppressed | insert_unverified | insert_failed | expired.
    #[serde(default)]
    pub insert_status: Option<String>,
    /// Why a direct verified insertion stopped (#569), e.g. password_field,
    /// read_only_field, focus_changed, verify_mismatch. None when the legacy
    /// path was used or insertion completed.
    #[serde(default)]
    pub insert_reason: Option<String>,
    /// Import Hub provenance (#415): importer name and original external id.
    #[serde(default)]
    pub import_source: Option<String>,
    #[serde(default)]
    pub external_id: Option<String>,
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

/// Read history line by line from raw bytes. One invalid UTF-8 byte or a
/// malformed JSON line is quarantined without hiding the other valid rows.
/// Missing index is an empty history; other I/O or backup failures are errors
/// so mutating callers never overwrite the original file (#585).
fn read_entries_checked(path: &std::path::Path) -> Result<Vec<HistoryEntry>, String> {
    use std::io::{BufRead, BufReader};
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("read {}: {error}", path.display())),
    };
    let mut reader = BufReader::new(file);
    let mut entries = Vec::new();
    let mut corrupt: Vec<u8> = Vec::new();
    let mut corrupt_lines = 0usize;
    loop {
        let mut raw = Vec::new();
        let read = reader
            .read_until(b'\n', &mut raw)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        let mut line = raw.as_slice();
        if let Some(stripped) = line.strip_suffix(b"\n") {
            line = stripped;
        }
        if let Some(stripped) = line.strip_suffix(b"\r") {
            line = stripped;
        }
        if line.iter().all(|byte| byte.is_ascii_whitespace()) {
            continue;
        }
        let parsed = std::str::from_utf8(line)
            .ok()
            .and_then(|text| serde_json::from_str::<HistoryEntry>(text).ok());
        match parsed {
            Some(entry) => entries.push(entry),
            None => {
                corrupt.extend_from_slice(&raw);
                corrupt_lines += 1;
            }
        }
    }
    if !corrupt.is_empty() {
        // Keep malformed and invalid-UTF-8 lines before any later rewrite
        // drops them from the index. The deterministic name avoids creating a
        // new copy per read.
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        corrupt.hash(&mut hasher);
        let backup = path.with_extension(format!("jsonl.corrupt-{:016x}", hasher.finish()));
        if !backup.exists() {
            match crate::atomic_file::write_atomic(&backup, &corrupt) {
                Ok(()) => log::warn!(
                    "history: quarantined {corrupt_lines} malformed line(s) to {}",
                    backup.display()
                ),
                Err(error) => {
                    return Err(format!(
                        "cannot save corrupt-line backup {}: {error}",
                        backup.display()
                    ))
                }
            }
        }
    }
    Ok(entries)
}

/// Entries from the tail of the history index within a byte budget, read
/// with the same tolerance as [`read_entries_checked`]: a malformed line or
/// an invalid UTF-8 byte skips only itself and never hides the valid rows
/// (#720). With a non-zero skip the first, cut-off line of the window is
/// dropped.
pub(crate) fn read_recent_entries(path: &std::path::Path, budget: u64) -> Vec<HistoryEntry> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let skip = len.saturating_sub(budget);
    if skip > 0 && file.seek(SeekFrom::Start(skip)).is_err() {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let mut lines = bytes.split(|byte| *byte == b'\n');
    if skip > 0 {
        lines.next();
    }
    let mut entries = Vec::new();
    for line in lines {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(|byte| byte.is_ascii_whitespace()) {
            continue;
        }
        if let Ok(text) = std::str::from_utf8(line) {
            if let Ok(entry) = serde_json::from_str::<HistoryEntry>(text) {
                entries.push(entry);
            }
        }
    }
    entries
}

fn read_entries(path: &std::path::Path) -> Vec<HistoryEntry> {
    match read_entries_checked(path) {
        Ok(entries) => entries,
        Err(error) => {
            log::warn!("history: cannot read index {}: {error}", path.display());
            Vec::new()
        }
    }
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
            // Retention is chronological (#504): imported older rows may sit
            // at the end of the JSONL, so position in the array must never
            // decide which dictation and WAV are deleted.
            let mut candidates: Vec<usize> = entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| !entry.favorite)
                .map(|(idx, _)| idx)
                .collect();
            candidates.sort_by(|&a, &b| {
                let ta = entries[a].created_at.parse::<u64>().unwrap_or(0);
                let tb = entries[b].created_at.parse::<u64>().unwrap_or(0);
                ta.cmp(&tb).then_with(|| entries[a].id.cmp(&entries[b].id))
            });
            let mut drop_at: Vec<usize> = candidates.into_iter().take(excess).collect();
            drop_at.sort_unstable();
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

/// Files in `recordings/` that no history entry references and that are old
/// enough (24 h) that an active writer cannot own them (#361).
fn plan_orphan_recordings(
    files: &[(String, u64)],
    referenced: &std::collections::HashSet<String>,
    now: u64,
) -> Vec<String> {
    files
        .iter()
        .filter(|(name, modified)| {
            !name.starts_with('.')
                && !name.ends_with(".partial")
                && !referenced.contains(name)
                && now.saturating_sub(*modified) >= 86_400
        })
        .map(|(name, _)| name.clone())
        .collect()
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
    let Ok(mut entries) = read_entries_checked(&path).map_err(|error| {
        log::warn!("history prune: cannot read index; skipping: {error}");
        error
    }) else {
        return;
    };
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
    if plan.changed {
        plan.delete_files.sort();
        plan.delete_files.dedup();
        match write_entries(&path, &entries) {
            Ok(()) => remove_files(&dir, plan.delete_files),
            Err(e) => {
                log::warn!("history prune: index write failed, keeping recordings: {e}");
                return;
            }
        }
    }
    // Remove orphaned WAVs after the index is consistent (the lock is still
    // held, so no entry can start referencing them between the scan and the
    // delete).
    let referenced: std::collections::HashSet<String> = entries
        .iter()
        .map(|entry| entry.audio_file.clone())
        .filter(|file| !file.is_empty())
        .collect();
    let recording_dir = dir.join("recordings");
    let files: Vec<(String, u64)> = std::fs::read_dir(&recording_dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let modified = entry
                        .metadata()
                        .ok()?
                        .modified()
                        .ok()?
                        .duration_since(std::time::UNIX_EPOCH)
                        .ok()?
                        .as_secs();
                    Some((name, modified))
                })
                .collect()
        })
        .unwrap_or_default();
    let orphans = plan_orphan_recordings(&files, &referenced, unix_now());
    if !orphans.is_empty() {
        log::info!(
            "history prune: removing {} orphan recording(s)",
            orphans.len()
        );
        remove_files(&dir, orphans);
    }
}

/// Single storage policy for dictation paths (#488): history is written only
/// when saving is enabled and the target application is not private.
pub(crate) fn dictation_history_allowed(
    settings: &crate::settings::Settings,
    target_exe: &str,
) -> bool {
    settings.save_history_enabled() && !crate::app_modes::is_private_app(settings, target_exe)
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
    if !settings.save_history_enabled() {
        return Err("history saving is disabled".into());
    }
    let keep_audio = settings.save_dictation_audio_enabled();
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let (id, created_at) = new_id();
    let file = if keep_audio {
        format!("vd-{id}.wav")
    } else {
        String::new()
    };
    let final_path = keep_audio.then(|| dir.join("recordings").join(&file));
    let entry = HistoryEntry {
        id: id.clone(),
        created_at,
        duration_ms,
        source: source.to_string(),
        app: None,
        app_bundle_id: None,
        host: None,
        profile_id: None,
        matched_by: None,
        applied_steps: None,
        trigger: None,
        confirmed: None,
        original_filename: None,
        status: None,
        cancel_reason: None,
        cancel_mode: None,
        error_code: None,
        model: model.to_string(),
        text: text.to_string(),
        translation: translation.map(|t| t.to_string()),
        audio_file: file,
        favorite: false,
        tags: tags.to_vec(),
        warnings: Vec::new(),
        summary: None,
        segments: None,
        words: None,
        original_text: None,
        raw_text: None,
        assistant_action: None,
        delivery: None,
        insert_status: None,
        insert_reason: None,
        import_source: None,
        external_id: None,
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
    // Read the index before creating the WAV: a corrupt/unreadable index must
    // not leave an orphan recording behind.
    let path = index_path(app)?;
    let mut entries = read_entries_checked(&path)?;
    if let Some(path) = final_path.as_deref() {
        if let Err(error) = write_wav(path, samples) {
            let _ = std::fs::remove_file(path);
            return Err(error);
        }
    }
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
    let keep_audio = settings.save_dictation_audio_enabled()
        || tags
            .iter()
            .any(|tag| tag == "recovered" || tag == "recovery");
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let (id, created_at) = new_id();
    let file = if keep_audio {
        format!("vd-{id}.wav")
    } else {
        String::new()
    };
    let final_path = keep_audio.then(|| dir.join("recordings").join(&file));
    let entry = HistoryEntry {
        id: id.clone(),
        created_at,
        duration_ms,
        source: source.to_string(),
        app: None,
        app_bundle_id: None,
        host: None,
        profile_id: None,
        matched_by: None,
        applied_steps: None,
        trigger: None,
        confirmed: None,
        original_filename: original_filename.map(str::to_string),
        status: status.map(str::to_string),
        cancel_reason: None,
        cancel_mode: None,
        error_code: None,
        model: model.to_string(),
        text: text.to_string(),
        translation: None,
        audio_file: file,
        favorite: false,
        tags: tags.to_vec(),
        warnings: Vec::new(),
        summary: None,
        segments: None,
        words: None,
        original_text: None,
        raw_text: None,
        assistant_action: None,
        delivery: None,
        insert_status: None,
        insert_reason: None,
        import_source: None,
        external_id: None,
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
    // Read the index before moving/deleting the source WAV; on any later
    // failure return the source file instead of destroying the recording.
    let path = index_path(app)?;
    let mut entries = read_entries_checked(&path)?;
    if let Some(target) = final_path.as_deref() {
        std::fs::rename(wav_path, target).map_err(|error| error.to_string())?;
    }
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
        if let Some(target) = final_path.as_deref() {
            // Put the source WAV back where the caller expects it; only a
            // failed rollback would leave the moved file behind (#687).
            if let Err(rollback) = std::fs::rename(target, wav_path) {
                log::warn!(
                    "history: failed to put {} back after a write failure: {rollback}",
                    wav_path.display()
                );
            }
        }
        return Err(e);
    }
    if final_path.is_none() {
        let _ = std::fs::remove_file(wav_path);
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
    if !crate::settings::load(app).save_history_enabled() {
        return Err("history saving is disabled".into());
    }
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
    let mut entries = read_entries_checked(&path)?;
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
    let mut entries = read_entries_checked(&path)?;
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
    let mut entries = read_entries_checked(&path)?;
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
    let mut entries = read_entries_checked(&path)?;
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

/// Store word timestamps aligned to the entry's final text (#392).
pub fn set_words(
    app: &tauri::AppHandle,
    id: &str,
    words: &[crate::timestamps::WordStamp],
) -> Result<(), String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries_checked(&path)?;
    let entry = entries
        .iter_mut()
        .find(|entry| entry.id == id)
        .ok_or_else(|| "history entry not found".to_string())?;
    entry.words = if words.is_empty() {
        None
    } else {
        Some(words.to_vec())
    };
    write_entries(&path, &entries)
}

/// Store a generated summary on a history entry and return the updated row.
pub fn set_meeting_summary(
    app: &tauri::AppHandle,
    id: &str,
    summary: &str,
) -> Result<HistoryEntry, String> {
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries_checked(&path)?;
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
    let mut entries = read_entries_checked(&path)?;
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
    let mut entries = read_entries_checked(&path)?;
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
    let mut entries = read_entries_checked(&path)?;
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.device_id = Some(device.to_string());
    write_entries(&path, &entries)
}

/// Store the application a dictation was inserted into (#361).
pub fn set_app(app_handle: &tauri::AppHandle, id: &str, target_app: &str) -> Result<(), String> {
    let name = target_app.trim();
    if name.is_empty() {
        return Ok(());
    }
    let path = index_path(app_handle)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries_checked(&path)?;
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.app = Some(name.chars().take(120).collect());
    write_entries(&path, &entries)
}

/// Store the ordered output steps applied to a dictation (#359).
pub fn set_applied_steps(
    app_handle: &tauri::AppHandle,
    id: &str,
    steps: &[String],
) -> Result<(), String> {
    if steps.is_empty() {
        return Ok(());
    }
    let path = index_path(app_handle)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries_checked(&path)?;
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.applied_steps = Some(
        steps
            .iter()
            .filter(|step| crate::output_pipeline::STEP_IDS.contains(&step.as_str()))
            .map(|step| step.chars().take(40).collect())
            .collect(),
    );
    write_entries(&path, &entries)
}

/// Copy a resolved profile context onto a History entry (#409). Only the
/// normalized host is stored; a full URL never reaches History.
pub(crate) fn apply_profile_context(
    entry: &mut HistoryEntry,
    resolution: &crate::app_modes::ProfileResolution,
) {
    let bundle = resolution.app_bundle_id.trim();
    entry.app_bundle_id = if bundle.is_empty() {
        None
    } else {
        Some(bundle.chars().take(80).collect())
    };
    entry.host = resolution
        .host
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(255).collect());
    entry.profile_id = resolution
        .profile_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(64).collect());
    let matched = resolution.matched_by.trim();
    entry.matched_by = if matched.is_empty() {
        None
    } else {
        Some(matched.chars().take(32).collect())
    };
}

/// Copy meeting trigger/confirmation metadata onto a History entry (#422).
pub(crate) fn apply_meeting_meta(entry: &mut HistoryEntry, trigger: &str, confirmed: &str) {
    let trigger = trigger.trim();
    let confirmed = confirmed.trim();
    entry.trigger = if trigger.is_empty() {
        None
    } else {
        Some(trigger.chars().take(32).collect())
    };
    entry.confirmed = if confirmed.is_empty() {
        None
    } else {
        Some(confirmed.chars().take(32).collect())
    };
}

/// Store meeting trigger/confirmation metadata on an existing meeting entry
/// (#422). Used when the recording finishes processing.
pub fn set_meeting_meta(
    app_handle: &tauri::AppHandle,
    id: &str,
    trigger: &str,
    confirmed: &str,
) -> Result<(), String> {
    let path = index_path(app_handle)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries_checked(&path)?;
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    apply_meeting_meta(entry, trigger, confirmed);
    write_entries(&path, &entries)
}

/// Build a minimal History entry recording a meeting decision event (#422).
pub(crate) fn meeting_event_entry(
    id: &str,
    created_at: &str,
    trigger: &str,
    confirmed: &str,
    status: &str,
) -> HistoryEntry {
    let mut entry = HistoryEntry {
        id: id.to_string(),
        created_at: created_at.to_string(),
        duration_ms: 0,
        source: "meeting".into(),
        app: None,
        app_bundle_id: None,
        host: None,
        profile_id: None,
        matched_by: None,
        applied_steps: None,
        trigger: None,
        confirmed: None,
        original_filename: None,
        status: None,
        cancel_reason: None,
        cancel_mode: None,
        error_code: None,
        model: String::new(),
        text: String::new(),
        translation: None,
        audio_file: String::new(),
        favorite: false,
        tags: Vec::new(),
        warnings: Vec::new(),
        summary: None,
        segments: None,
        words: None,
        original_text: None,
        raw_text: None,
        assistant_action: None,
        delivery: None,
        insert_status: None,
        insert_reason: None,
        import_source: None,
        external_id: None,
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
    apply_meeting_meta(&mut entry, trigger, confirmed);
    entry.status = Some(status.to_string());
    entry
}

/// Append a meeting cancellation event (no audio file, no transcript) and
/// return its id. Used when an auto-detected meeting countdown is cancelled
/// (#422).
pub fn record_meeting_cancelled(
    app_handle: &tauri::AppHandle,
    trigger: &str,
) -> Result<String, String> {
    let path = index_path(app_handle)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let (id, created_at) = new_id();
    let entry = meeting_event_entry(&id, &created_at, trigger, "cancelled", "cancelled");
    let mut entries = read_entries_checked(&path)?;
    entries.push(entry);
    write_entries(&path, &entries)?;
    Ok(id)
}

/// Build a minimal History entry for a cancelled dictation (#380): no audio
/// file and no transcript, only the reason and the active cancel policy.
pub(crate) fn dictation_cancelled_entry(
    id: &str,
    created_at: &str,
    source: &str,
    model: &str,
    duration_ms: u64,
    reason: &str,
    mode: &str,
) -> HistoryEntry {
    HistoryEntry {
        id: id.to_string(),
        created_at: created_at.to_string(),
        duration_ms,
        source: source.to_string(),
        app: None,
        app_bundle_id: None,
        host: None,
        profile_id: None,
        matched_by: None,
        applied_steps: None,
        trigger: None,
        confirmed: None,
        original_filename: None,
        status: Some("cancelled".into()),
        cancel_reason: Some(reason.to_string()),
        cancel_mode: Some(mode.to_string()),
        error_code: None,
        model: model.to_string(),
        text: String::new(),
        translation: None,
        audio_file: String::new(),
        favorite: false,
        tags: Vec::new(),
        warnings: Vec::new(),
        summary: None,
        segments: None,
        words: None,
        original_text: None,
        raw_text: None,
        assistant_action: None,
        delivery: None,
        insert_status: None,
        insert_reason: None,
        import_source: None,
        external_id: None,
        cleanup_skipped: false,
        cleanup_skip_reason: None,
        cleanup_skip_warning: None,
        stop_reason: Some("cancelled".into()),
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

/// Append a cancelled dictation event (no audio, no transcript) and return
/// its id (#380).
pub fn record_dictation_cancelled(
    app_handle: &tauri::AppHandle,
    source: &str,
    model: &str,
    duration_ms: u64,
    reason: &str,
    mode: &str,
) -> Result<String, String> {
    let path = index_path(app_handle)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let (id, created_at) = new_id();
    let entry =
        dictation_cancelled_entry(&id, &created_at, source, model, duration_ms, reason, mode);
    let mut entries = read_entries_checked(&path)?;
    entries.push(entry);
    write_entries(&path, &entries)?;
    Ok(id)
}

/// Build a failed file-processing History entry (#485): no audio or text,
/// only the stable error code and the original file name.
pub(crate) fn file_failed_entry(
    id: &str,
    created_at: &str,
    original_filename: &str,
    model: &str,
    error_code: &str,
) -> HistoryEntry {
    HistoryEntry {
        id: id.to_string(),
        created_at: created_at.to_string(),
        duration_ms: 0,
        source: "file".into(),
        app: None,
        app_bundle_id: None,
        host: None,
        profile_id: None,
        matched_by: None,
        applied_steps: None,
        trigger: None,
        confirmed: None,
        original_filename: Some(original_filename.to_string()),
        status: Some("failed".into()),
        cancel_reason: None,
        cancel_mode: None,
        error_code: Some(error_code.to_string()),
        model: model.to_string(),
        text: String::new(),
        translation: None,
        audio_file: String::new(),
        favorite: false,
        tags: Vec::new(),
        warnings: Vec::new(),
        summary: None,
        segments: None,
        words: None,
        original_text: None,
        raw_text: None,
        assistant_action: None,
        delivery: None,
        insert_status: None,
        insert_reason: None,
        import_source: None,
        external_id: None,
        cleanup_skipped: false,
        cleanup_skip_reason: None,
        cleanup_skip_warning: None,
        stop_reason: Some("failed".into()),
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

/// Whether a failed file transcription leaves a History entry: the same
/// master switch as any other history write (#689).
pub(crate) fn file_failure_recorded(settings: &crate::settings::Settings) -> bool {
    settings.save_history_enabled()
}

/// Append a failed file-transcription event with its stable error code
/// (#485) and return its id.
pub fn record_file_failed(
    app_handle: &tauri::AppHandle,
    original_filename: &str,
    error_code: &str,
) -> Result<String, String> {
    // History saving is off: the failure is logged, not stored (#689). An
    // empty id tells the caller nothing was written.
    if !file_failure_recorded(&crate::settings::load(app_handle)) {
        return Ok(String::new());
    }
    let path = index_path(app_handle)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let (id, created_at) = new_id();
    let model = crate::settings::load(app_handle)
        .active_model
        .and_then(|path| {
            std::path::Path::new(&path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
        })
        .unwrap_or_default();
    let entry = file_failed_entry(&id, &created_at, original_filename, &model, error_code);
    let mut entries = read_entries_checked(&path)?;
    entries.push(entry);
    write_entries(&path, &entries)?;
    Ok(id)
}

/// Store the resolved profile context (#409). Only the normalized host is
/// persisted; the full URL never reaches History.
pub fn set_profile_context(
    app_handle: &tauri::AppHandle,
    id: &str,
    resolution: &crate::app_modes::ProfileResolution,
) -> Result<(), String> {
    let path = index_path(app_handle)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries_checked(&path)?;
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    apply_profile_context(entry, resolution);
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
    let mut entries = read_entries_checked(&path)?;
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
    let mut entries = read_entries_checked(&path)?;
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.post_insert_action = Some(action.to_string());
    entry.post_insert_result = Some(result.to_string());
    write_entries(&path, &entries)
}

pub fn set_delivery(app: &tauri::AppHandle, id: &str, delivery: &str) -> Result<(), String> {
    if !matches!(delivery, "insert" | "panel") {
        return Err("invalid assistant delivery route".into());
    }
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries_checked(&path)?;
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.delivery = Some(delivery.to_string());
    write_entries(&path, &entries)
}

pub type ImportKeySet = std::collections::HashSet<(String, String)>;

pub struct ImportedHistoryInput {
    pub external_id: String,
    pub created_at: String,
    pub text: String,
    pub translation: Option<String>,
    pub raw_text: Option<String>,
    pub duration_ms: u64,
}

/// Existing import provenance keys for preview deduplication (#415).
pub fn import_existing_keys(app: &tauri::AppHandle) -> (ImportKeySet, ImportKeySet) {
    let mut by_id = std::collections::HashSet::new();
    let mut by_content = std::collections::HashSet::new();
    let Ok(path) = index_path(app) else {
        return (by_id, by_content);
    };
    for entry in read_entries(&path) {
        if let (Some(source), Some(external)) =
            (entry.import_source.as_deref(), entry.external_id.as_deref())
        {
            by_id.insert((source.to_string(), external.to_string()));
        }
        if entry.source == "import" {
            by_content.insert((entry.created_at.clone(), entry.text.clone()));
        }
    }
    (by_id, by_content)
}

/// Snapshot of the history state that affects import storage eviction and
/// deduplication. Bound into the import confirmation fingerprint so apply
/// cannot delete rows/WAVs that the preview did not show (#504).
#[allow(dead_code)]
pub fn import_storage_state(app: &tauri::AppHandle) -> String {
    prepare_import_storage(app, &[]).1
}

#[derive(Clone, Debug, Default)]
pub struct ImportStoragePlan {
    /// Which incoming entries survive the history limit after insertion.
    pub keep: Vec<bool>,
    /// Existing entries that the limit will remove.
    pub evicted_entries: usize,
    /// Existing WAV files that will be deleted (limit, retention or audio budget).
    pub evicted_audio: usize,
    /// Exact existing entry ids removed by the limit (for import confirmation).
    pub evicted_entry_ids: Vec<String>,
    /// Exact existing WAV files removed/cleared by retention, limit or budget.
    pub evicted_audio_files: Vec<String>,
}

#[allow(dead_code)]
pub(crate) fn plan_import_storage_entries(
    entries: &[HistoryEntry],
    created_ats: &[String],
    limit: Option<u32>,
    retention_days: Option<u32>,
    now: u64,
) -> ImportStoragePlan {
    plan_import_storage_entries_with_audio(
        entries,
        created_ats,
        limit,
        retention_days,
        now,
        &HashMap::new(),
        None,
    )
}

/// Predict every deletion/eviction `record_imported` will perform, including
/// retention cutoff, chronological history limit and the audio byte budget
/// (#504). This runs on cloned in-memory rows and never touches disk.
pub(crate) fn plan_import_storage_entries_with_audio(
    entries: &[HistoryEntry],
    created_ats: &[String],
    limit: Option<u32>,
    retention_days: Option<u32>,
    now: u64,
    audio_sizes: &HashMap<String, u64>,
    audio_limit: Option<u64>,
) -> ImportStoragePlan {
    struct Row {
        created: u64,
        id: String,
        existing: bool,
        new_idx: Option<usize>,
        favorite: bool,
        audio_file: String,
    }
    let mut rows: Vec<Row> = entries
        .iter()
        .map(|entry| Row {
            created: entry.created_at.parse::<u64>().unwrap_or(0),
            id: entry.id.clone(),
            existing: true,
            new_idx: None,
            favorite: entry.favorite,
            audio_file: entry.audio_file.clone(),
        })
        .collect();
    for (index, created) in created_ats.iter().enumerate() {
        rows.push(Row {
            created: created.parse::<u64>().unwrap_or(0),
            id: format!("__import_new_{index}"),
            existing: false,
            new_idx: Some(index),
            favorite: false,
            audio_file: String::new(),
        });
    }
    let mut plan = ImportStoragePlan {
        keep: vec![true; created_ats.len()],
        ..Default::default()
    };
    // Retention first: old WAVs are detached from their rows (rows stay).
    if let Some(days) = retention_days.filter(|days| *days > 0) {
        let cutoff = now.saturating_sub(days as u64 * 86_400);
        for row in rows.iter_mut() {
            if row.existing
                && !row.audio_file.is_empty()
                && !row.favorite
                && row.created > 0
                && row.created < cutoff
            {
                let file = std::mem::take(&mut row.audio_file);
                plan.evicted_audio_files.push(file);
                plan.evicted_audio += 1;
            }
        }
    }
    // Then the chronological entry limit (ties by id, like plan_prune).
    let limit = limit.unwrap_or(DEFAULT_HISTORY_LIMIT);
    if limit > 0 {
        let excess = rows.len().saturating_sub(limit as usize);
        if excess > 0 {
            let mut candidates: Vec<usize> = rows
                .iter()
                .enumerate()
                .filter(|(_, row)| !row.favorite)
                .map(|(index, _)| index)
                .collect();
            candidates.sort_by(|&a, &b| {
                rows[a]
                    .created
                    .cmp(&rows[b].created)
                    .then_with(|| rows[a].id.cmp(&rows[b].id))
            });
            let mut remove = vec![false; rows.len()];
            for index in candidates.into_iter().take(excess) {
                remove[index] = true;
                if rows[index].existing {
                    plan.evicted_entries += 1;
                    plan.evicted_entry_ids.push(rows[index].id.clone());
                    if !rows[index].audio_file.is_empty() {
                        plan.evicted_audio_files
                            .push(std::mem::take(&mut rows[index].audio_file));
                        plan.evicted_audio += 1;
                    }
                } else if let Some(new_index) = rows[index].new_idx {
                    plan.keep[new_index] = false;
                }
            }
            rows = rows
                .into_iter()
                .enumerate()
                .filter(|(index, _)| !remove[*index])
                .map(|(_, row)| row)
                .collect();
        }
    }
    // Finally the audio byte budget clears the oldest non-favorite WAVs.
    if let Some(limit_bytes) = audio_limit {
        let mut total: u64 = rows
            .iter()
            .filter(|row| !row.audio_file.is_empty())
            .map(|row| audio_sizes.get(&row.audio_file).copied().unwrap_or(0))
            .sum();
        if total > limit_bytes {
            let mut candidates: Vec<usize> = rows
                .iter()
                .enumerate()
                .filter(|(_, row)| !row.audio_file.is_empty() && !row.favorite)
                .map(|(index, _)| index)
                .collect();
            candidates.sort_by(|&a, &b| {
                rows[a]
                    .created
                    .cmp(&rows[b].created)
                    .then_with(|| rows[a].id.cmp(&rows[b].id))
            });
            for index in candidates {
                if total <= limit_bytes {
                    break;
                }
                let file = std::mem::take(&mut rows[index].audio_file);
                let size = audio_sizes.get(&file).copied().unwrap_or(0);
                total = total.saturating_sub(size);
                if rows[index].existing {
                    plan.evicted_audio_files.push(file);
                    plan.evicted_audio += 1;
                }
            }
        }
    }
    plan.evicted_entry_ids.sort();
    plan.evicted_audio_files.sort();
    plan
}

fn import_storage_state_text(
    entries: &[HistoryEntry],
    settings: &crate::settings::Settings,
    audio_sizes: &HashMap<String, u64>,
    plan: &ImportStoragePlan,
) -> String {
    let mut state = format!(
        "limit={:?};retention={:?};save={};audio_limit={:?};",
        settings.history_limit,
        settings.retention_days,
        settings.save_history_enabled(),
        settings.audio_storage_limit_bytes()
    );
    for entry in entries {
        let size = if entry.audio_file.is_empty() {
            0
        } else {
            audio_sizes.get(&entry.audio_file).copied().unwrap_or(0)
        };
        state.push_str(&format!(
            "{}|{}|{}|{}|{}|{}|{}|size={};",
            entry.id,
            entry.created_at,
            entry.audio_file,
            entry.favorite,
            entry.source,
            entry.import_source.as_deref().unwrap_or(""),
            entry.external_id.as_deref().unwrap_or(""),
            size
        ));
    }
    state.push_str("plan_keep=");
    for keep in &plan.keep {
        state.push(if *keep { '1' } else { '0' });
    }
    state.push_str(";evicted_ids=");
    for id in &plan.evicted_entry_ids {
        state.push_str(id);
        state.push('|');
    }
    state.push_str(";evicted_audio=");
    for file in &plan.evicted_audio_files {
        state.push_str(file);
        state.push('|');
    }
    state.push(';');
    state
}

/// Compute both the exact import storage plan and a fingerprint state string
/// from one consistent snapshot. Preview and apply both include this state in
/// the confirmation hash, so a retention boundary or audio-budget change
/// between them invalidates the confirmation and requires a new preview (#504).
pub fn prepare_import_storage(
    app: &tauri::AppHandle,
    created_ats: &[String],
) -> (ImportStoragePlan, String) {
    let settings = crate::settings::load(app);
    let Some(path) = index_path(app).ok() else {
        let plan = ImportStoragePlan {
            keep: vec![true; created_ats.len()],
            ..Default::default()
        };
        let state = import_storage_state_text(&[], &settings, &HashMap::new(), &plan);
        return (plan, state);
    };
    let entries = read_entries(&path);
    let sizes = data_dir(app)
        .map(|dir| recording_bytes_by_file(&dir))
        .unwrap_or_default();
    // Import Hub only prunes history when it actually inserts history rows;
    // a dictionary-only or fully duplicate import must not announce WAV
    // evictions that apply will never perform.
    let plan = if created_ats.is_empty() {
        ImportStoragePlan::default()
    } else {
        plan_import_storage_entries_with_audio(
            &entries,
            created_ats,
            settings.history_limit.or(Some(DEFAULT_HISTORY_LIMIT)),
            settings.retention_days,
            now_secs(),
            &sizes,
            settings.audio_storage_limit_bytes(),
        )
    };
    let state = import_storage_state_text(&entries, &settings, &sizes, &plan);
    (plan, state)
}

#[allow(dead_code)]
pub fn plan_import_storage(app: &tauri::AppHandle, created_ats: &[String]) -> ImportStoragePlan {
    prepare_import_storage(app, created_ats).0
}

/// Append imported History entries with `source=import`, preserving the
/// original timestamps and skipping duplicates by (source, external_id) or
/// (created_at, text). Returns (imported, skipped).
pub fn record_imported(
    app: &tauri::AppHandle,
    import_source: &str,
    inputs: &[ImportedHistoryInput],
    storage: &ImportStoragePlan,
) -> Result<(usize, usize), String> {
    let dir = data_dir(app)?;
    let path = index_path(app)?;
    let settings = crate::settings::load(app);
    if !settings.save_history_enabled() {
        return Ok((0, inputs.len()));
    }
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries_checked(&path)?;
    let mut by_id: std::collections::HashSet<(String, String)> = entries
        .iter()
        .filter_map(
            |entry| match (entry.import_source.as_deref(), entry.external_id.as_deref()) {
                (Some(source), Some(external)) => Some((source.to_string(), external.to_string())),
                _ => None,
            },
        )
        .collect();
    let mut by_content: std::collections::HashSet<(String, String)> = entries
        .iter()
        .filter(|entry| entry.source == "import")
        .map(|entry| (entry.created_at.clone(), entry.text.clone()))
        .collect();
    let mut imported = 0usize;
    let mut skipped = 0usize;
    let mut imported_ids: Vec<String> = Vec::new();
    for input in inputs {
        let text = input.text.trim();
        if text.is_empty() {
            skipped += 1;
            continue;
        }
        let id_key = (import_source.to_string(), input.external_id.clone());
        let content_key = (input.created_at.clone(), text.to_string());
        if by_id.contains(&id_key) || by_content.contains(&content_key) {
            skipped += 1;
            continue;
        }
        let (id, _) = new_id();
        imported_ids.push(id.clone());
        entries.push(HistoryEntry {
            id,
            created_at: input.created_at.clone(),
            duration_ms: input.duration_ms,
            source: "import".into(),
            app: None,
            app_bundle_id: None,
            host: None,
            profile_id: None,
            matched_by: None,
            applied_steps: None,
            trigger: None,
            confirmed: None,
            original_filename: None,
            status: None,
            cancel_reason: None,
            cancel_mode: None,
            error_code: None,
            model: "import".into(),
            text: text.to_string(),
            translation: input.translation.clone().filter(|t| !t.trim().is_empty()),
            audio_file: String::new(),
            favorite: false,
            tags: vec!["import".into()],
            warnings: Vec::new(),
            summary: None,
            segments: None,
            words: None,
            original_text: None,
            raw_text: input.raw_text.clone().filter(|r| !r.trim().is_empty()),
            assistant_action: None,
            delivery: None,
            insert_status: None,
            insert_reason: None,
            import_source: Some(import_source.to_string()),
            external_id: Some(input.external_id.clone()),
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
        });
        by_id.insert(id_key);
        by_content.insert(content_key);
        imported += 1;
    }
    // #504: apply exactly the storage plan the preview confirmed. Re-running
    // the prune here with a fresh clock could cross the retention cutoff or
    // the audio budget between the confirmation check and this write and
    // delete a WAV the preview never announced.
    let evicted_ids: std::collections::HashSet<&str> = storage
        .evicted_entry_ids
        .iter()
        .map(String::as_str)
        .collect();
    let evicted_audio: std::collections::HashSet<&str> = storage
        .evicted_audio_files
        .iter()
        .map(String::as_str)
        .collect();
    let before = entries.len();
    entries.retain(|entry| !evicted_ids.contains(entry.id.as_str()));
    let removed_rows = before - entries.len();
    let mut detached_audio = false;
    for entry in entries.iter_mut() {
        if !entry.audio_file.is_empty() && evicted_audio.contains(entry.audio_file.as_str()) {
            entry.audio_file.clear();
            detached_audio = true;
        }
    }
    // #504: imported old rows can themselves be the oldest records and be
    // dropped by the limit in the plan; the caller only passes the rows the
    // plan keeps, so every accepted input survives.
    let survived = imported_ids
        .iter()
        .filter(|id| entries.iter().any(|entry| &entry.id == *id))
        .count();
    let pruned_imported = imported.saturating_sub(survived);
    imported = survived;
    skipped += pruned_imported;
    if imported > 0 || removed_rows > 0 || detached_audio {
        write_entries(&path, &entries)?;
    }
    drop(_guard);
    if !storage.evicted_audio_files.is_empty() {
        remove_files(&dir, storage.evicted_audio_files.clone());
    }
    Ok((imported, skipped))
}

pub fn set_insert_status(app: &tauri::AppHandle, id: &str, status: &str) -> Result<(), String> {
    if !matches!(
        status,
        "insert_confirmed"
            | "duplicate_suppressed"
            | "insert_unverified"
            | "insert_failed"
            | "expired"
    ) {
        return Err("invalid insert status".into());
    }
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries_checked(&path)?;
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.insert_status = Some(status.to_string());
    write_entries(&path, &entries)
}

/// Store the refusal/failure reason for a direct verified insertion (#569).
pub fn set_insert_reason(app: &tauri::AppHandle, id: &str, reason: &str) -> Result<(), String> {
    let reason = reason.trim();
    if reason.is_empty() || reason.len() > 80 {
        return Err("invalid insert reason".into());
    }
    let path = index_path(app)?;
    let _guard = HISTORY_LOCK.lock().map_err(|_| "history lock poisoned")?;
    let mut entries = read_entries_checked(&path)?;
    let Some(entry) = entries.iter_mut().find(|entry| entry.id == id) else {
        return Err("history entry not found".into());
    };
    entry.insert_reason = Some(reason.to_string());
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
    let entries = read_entries_checked(&path).ok()?;
    let entry = entries.last()?;
    if let Some(translation) = entry
        .translation
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        return Some(translation.to_string());
    }
    if entry.text.trim().is_empty() {
        None
    } else {
        Some(entry.text.clone())
    }
}

/// Latest entry selected for "translate last dictation": its stable id and
/// source text. The id prevents a concurrent dictation from receiving the
/// translation when the result is saved later.
pub fn latest_source_entry(app: &tauri::AppHandle) -> Option<(String, String)> {
    let path = index_path(app).ok()?;
    let entries = read_entries_checked(&path).ok()?;
    let entry = entries.last()?;
    if entry.text.trim().is_empty() {
        None
    } else {
        Some((entry.id.clone(), entry.text.clone()))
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
    let mut entries = read_entries_checked(&path)?;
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
        std::process::Command::new(crate::paths::file_manager())
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new(crate::paths::open_handler())
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new(crate::paths::open_handler())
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
        let mut entries: Vec<HistoryEntry> = read_entries_checked(&path)?
            .into_iter()
            .filter(|entry| entry.source == "meeting")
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
    let mut entries = read_entries_checked(&path)?;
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
    let mut entries = read_entries_checked(&path)?;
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
    /// Whether dictations are written to History at all (#452).
    pub save_history: bool,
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
        save_history: s.save_history_enabled(),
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
    save_history: Option<bool>,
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
            if let Some(value) = save_history {
                s.save_history = Some(value);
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
    let mut entries = read_entries_checked(&path)?;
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
    let entry = read_entries_checked(&path)?
        .into_iter()
        .find(|e| e.id == id)
        .ok_or("entry not found")?;
    if entry.audio_file.is_empty() {
        return Err("recording was removed".into());
    }
    let bytes =
        std::fs::read(recording_path(&app, &entry.audio_file)?).map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Padding around a clicked word/segment clip, and the longest clip served.
const CLIP_PAD_BEFORE_MS: u64 = 150;
const CLIP_PAD_AFTER_MS: u64 = 300;
const MAX_CLIP_MS: u64 = 15_000;

/// Slice a 16-bit PCM WAV recording into a small standalone WAV around
/// `[start_ms, end_ms]` (#461). Only the needed bytes are read, so clicking a
/// word in a multi-hour recording stays cheap.
fn clip_wav<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
    start_ms: u64,
    end_ms: u64,
) -> Result<Vec<u8>, String> {
    let mut riff = [0u8; 12];
    reader
        .read_exact(&mut riff)
        .map_err(|_| "invalid WAV header".to_string())?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
        return Err("invalid WAV header".into());
    }
    let mut channels = 1u16;
    let mut rate = 16_000u32;
    let mut bits = 16u16;
    let mut data_offset = 0u64;
    let mut data_len = 0u64;
    let mut pos = 12u64;
    loop {
        let mut hdr = [0u8; 8];
        if reader.read_exact(&mut hdr).is_err() {
            break;
        }
        let id = [hdr[0], hdr[1], hdr[2], hdr[3]];
        let size = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
        let body = pos + 8;
        if &id == b"fmt " && size >= 16 {
            let mut fmt = [0u8; 16];
            reader
                .read_exact(&mut fmt)
                .map_err(|_| "truncated WAV fmt chunk".to_string())?;
            channels = u16::from_le_bytes([fmt[2], fmt[3]]).max(1);
            rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]).max(1);
            bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            let skip = size - 16 + size % 2;
            if skip > 0 {
                reader
                    .seek(std::io::SeekFrom::Current(skip as i64))
                    .map_err(|e| e.to_string())?;
            }
        } else if &id == b"data" {
            data_offset = body;
            data_len = size;
            break;
        } else {
            reader
                .seek(std::io::SeekFrom::Current((size + size % 2) as i64))
                .map_err(|e| e.to_string())?;
        }
        pos = body + size + size % 2;
    }
    if data_offset == 0 || data_len == 0 {
        return Err("WAV has no audio data".into());
    }
    if bits != 16 {
        return Err("only 16-bit PCM recordings can be clipped".into());
    }
    if !(1..=2).contains(&channels) {
        return Err("unsupported WAV channel count".into());
    }
    if !(8_000..=48_000).contains(&rate) {
        return Err("unsupported WAV sample rate".into());
    }
    let frame_bytes = channels as u64 * 2;
    let total_frames = data_len / frame_bytes;
    let frame_for_ms = |ms: u64| (ms.saturating_mul(rate as u64) / 1000).min(total_frames);
    let start = start_ms
        .min(end_ms)
        .saturating_sub(CLIP_PAD_BEFORE_MS)
        .min(total_frames.saturating_mul(1000) / rate as u64);
    let mut end = end_ms.max(start_ms).saturating_add(CLIP_PAD_AFTER_MS);
    if end.saturating_sub(start) > MAX_CLIP_MS {
        end = start.saturating_add(MAX_CLIP_MS);
    }
    let start_frame = frame_for_ms(start).min(total_frames);
    let end_frame = frame_for_ms(end).min(total_frames).max(start_frame);
    if end_frame == start_frame {
        return Err("clip range is outside the recording".into());
    }
    let byte_start = data_offset + start_frame * frame_bytes;
    let byte_len = (end_frame - start_frame) * frame_bytes;
    reader
        .seek(std::io::SeekFrom::Start(byte_start))
        .map_err(|e| e.to_string())?;
    let mut pcm = vec![0u8; byte_len as usize];
    reader
        .read_exact(&mut pcm)
        .map_err(|_| "recording is shorter than its WAV header says".to_string())?;
    let byte_rate = rate * channels as u32 * 2;
    let block_align = channels * 2;
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + pcm.len()) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(&pcm);
    Ok(out)
}

/// Return a short standalone WAV slice around a word or segment (#461).
#[tauri::command(rename_all = "snake_case")]
pub async fn get_history_audio_clip(
    window: tauri::Window,
    app: tauri::AppHandle,
    id: String,
    start_ms: u64,
    end_ms: u64,
) -> Result<tauri::ipc::Response, String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let entry = get_entry(&app, &id).ok_or("entry not found")?;
        if entry.audio_file.is_empty() {
            return Err("recording was removed".into());
        }
        let path = recording_path(&app, &entry.audio_file)?;
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let duration = entry.duration_ms.max(1);
        let start_ms = start_ms.min(duration);
        let end_ms = end_ms.clamp(start_ms, duration);
        let bytes = clip_wav(&mut file, start_ms, end_ms)?;
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
    .map_err(|e| format!("join: {e}"))?
}

pub(crate) fn read_wav_samples(path: &std::path::Path) -> Result<Vec<f32>, String> {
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
    entry.words = None;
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
    entry.words = None;
    if let Some(index) = active_variant_index(entry) {
        let variant = &mut entry.variants[index];
        variant.text = entry.text.clone();
        variant.model = entry.model.clone();
        variant.language = entry.language.clone();
        variant.raw_text = entry.raw_text.clone();
        variant.workflow_id = Some("replace".into());
    }
}

struct RetranscribeCancelEntry {
    owner: u64,
    flag: Arc<AtomicBool>,
}

struct RetranscribeCancelGuard {
    id: String,
    owner: u64,
}

impl Drop for RetranscribeCancelGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = RETRANSCRIBE_CANCEL.lock() {
            if let Some(map) = guard.as_mut() {
                if map
                    .get(&self.id)
                    .is_some_and(|entry| entry.owner == self.owner)
                {
                    map.remove(&self.id);
                }
            }
        }
    }
}

static RETRANSCRIBE_CANCEL: Mutex<Option<HashMap<String, RetranscribeCancelEntry>>> =
    Mutex::new(None);
static RETRANSCRIBE_OWNER: AtomicU64 = AtomicU64::new(1);
const MAX_RETRANSCRIBE_MS: u64 = 60 * 60 * 1000;
const MAX_TRANSCRIPT_VARIANTS: usize = 8;

/// Register a cancellation flag for one re-transcription owner (#492). If
/// another operation already owns the same history id, the existing entry is
/// left untouched (Cancel keeps addressing the owner); the extra guard simply
/// does not own it and its Drop cannot remove the active operation.
fn register_retranscribe_cancel(id: &str) -> (Arc<AtomicBool>, RetranscribeCancelGuard) {
    let owner = RETRANSCRIBE_OWNER.fetch_add(1, Ordering::Relaxed);
    let flag = Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = RETRANSCRIBE_CANCEL.lock() {
        let map = guard.get_or_insert_with(HashMap::new);
        map.entry(id.to_string())
            .or_insert_with(|| RetranscribeCancelEntry {
                owner,
                flag: Arc::clone(&flag),
            });
    }
    (
        flag,
        RetranscribeCancelGuard {
            id: id.to_string(),
            owner,
        },
    )
}

fn cancel_registered_retranscription(id: &str) -> bool {
    let mut found = false;
    if let Ok(guard) = RETRANSCRIBE_CANCEL.lock() {
        if let Some(entry) = guard.as_ref().and_then(|map| map.get(id)) {
            entry.flag.store(true, Ordering::Relaxed);
            found = true;
        }
    }
    found
}

/// Cancel an in-flight history re-transcription (#309).
#[tauri::command(rename_all = "snake_case")]
pub fn cancel_retranscribe(
    _app: tauri::AppHandle,
    window: tauri::Window,
    id: String,
) -> Result<bool, String> {
    crate::require_studio(&window)?;
    Ok(cancel_registered_retranscription(&id))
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
        read_entries_checked(&path)?
            .into_iter()
            .find(|e| e.id == id)
            .ok_or("entry not found")?
    };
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
    let samples = read_wav_samples(&recording_path(&app, &entry.audio_file)?)?;
    if samples.is_empty() {
        return Err("recording is empty".into());
    }
    let mgr = app.state::<crate::engine_manager::EngineManager>();
    // Own the worker for the whole swap: a parallel dictation must never
    // meet the substituted model, and a running dictation wins (this call
    // never waits on it). Register the cancel flag only after this operation
    // owns the worker so a rejected parallel request cannot touch it (#492).
    let _exclusive = mgr.take_worker_exclusive()?;
    let (cancel, _cancel_guard) = register_retranscribe_cancel(&id);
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
    let plan = crate::engine_manager::restore_plan(&mgr);
    let mut infer_ms = 0u64;
    let mut new_model: Option<String> = None;
    let mut decoder_loops = 0u32;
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
        let result = crate::engine_manager::transcribe_clip_progress(
            &app,
            &mgr,
            &samples,
            &cancel,
            &report,
            &mut decoder_loops,
        );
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
    let mut entries = read_entries_checked(&path)?;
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
        updated.variants.push(TranscriptVariant {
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
        });
        while updated.variants.len() > MAX_TRANSCRIPT_VARIANTS {
            if let Some(position) = updated.variants.iter().position(|v| !v.is_active) {
                updated.variants.remove(position);
            } else {
                break;
            }
        }
    } else {
        apply_retranscription(updated, text, new_model);
    }
    if decoder_loops > 0 {
        // The new transcript is missing chunks (#430): keep that fact with it.
        // HISTORY_LOCK is already held here; never call add_warning(), which
        // would try to take the same non-reentrant lock and deadlock.
        let warning = format!("decoder_loop_discarded: {decoder_loops}");
        updated.warnings.push(warning);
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
    let mut entries = read_entries_checked(&path)?;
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
    let entries = read_entries_checked(&path)?;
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
    let Ok(mut entries) = read_entries_checked(&path) else {
        return;
    };
    let mut changed = false;
    for entry in entries.iter_mut() {
        if entry.id == id && !entry.tags.iter().any(|tag| tag == "failed") {
            entry.tags.push("failed".into());
            changed = true;
        }
    }
    if changed {
        if let Err(error) = write_entries(&path, &entries) {
            log::warn!("history: failed to tag entry as failed: {error}");
        }
    }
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
    let mut entries = read_entries_checked(&path)?;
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

fn segment_lines(entry: &HistoryEntry, voice: &str) -> Option<Vec<String>> {
    let segments = entry.segments.as_deref().filter(|list| !list.is_empty())?;
    Some(
        segments
            .iter()
            .map(|segment| {
                let total = segment.start_ms / 1000;
                format!(
                    "{} {:02}:{:02}:{:02}: {}",
                    crate::meeting::meeting_label(&segment.speaker, "You", "Them", voice),
                    total / 3600,
                    (total % 3600) / 60,
                    total % 60,
                    segment.text.trim()
                )
            })
            .collect(),
    )
}

#[tauri::command]
pub fn export_history(
    app: tauri::AppHandle,
    window: tauri::Window,
    format: String,
    path: String,
    voice_label: Option<String>,
) -> Result<usize, String> {
    crate::require_studio(&window)?;
    let idx = index_path(&app)?;
    let entries = read_entries_checked(&idx)?;
    let voice = voice_label
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "Voice".into());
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
                if let Some(lines) = segment_lines(e, &voice) {
                    for line in lines {
                        out.push_str(&format!("- {line}\n"));
                    }
                    out.push_str(
                        "

",
                    );
                } else {
                    out.push_str(&e.text);
                    out.push_str(
                        "

",
                    );
                }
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
                    segment_lines(e, &voice)
                        .map(|lines| lines.join("\n"))
                        .unwrap_or_else(|| e.text.clone())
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

/// Seconds east of UTC for the local timezone. Dates shown to the user must
/// follow the local calendar day, not UTC midnight (#396).
#[cfg(windows)]
fn local_utc_offset_secs() -> i64 {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    fn components_to_epoch(st: SYSTEMTIME) -> i64 {
        let y = st.wYear as i64;
        let m = st.wMonth as i64;
        let d = st.wDay as i64;
        let y_adj = if m <= 2 { y - 1 } else { y };
        let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
        let yoe = y_adj - era * 400;
        let mp = if m > 2 { m - 3 } else { m + 9 };
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        days * 86_400 + st.wHour as i64 * 3_600 + st.wMinute as i64 * 60 + st.wSecond as i64
    }
    // The two calls are a moment apart; timezone offsets are whole minutes,
    // so round away a possible one-second race at the sampling instant.
    let diff =
        unsafe { components_to_epoch(GetLocalTime()) - components_to_epoch(GetSystemTime()) };
    ((diff as f64) / 60.0).round() as i64 * 60
}

#[cfg(not(windows))]
fn local_utc_offset_secs() -> i64 {
    unsafe {
        let now = unix_now() as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            0
        } else {
            tm.tm_gmtoff as i64
        }
    }
}

/// Local calendar day index for a UTC timestamp.
fn local_day_index(secs: u64, offset_secs: i64) -> i64 {
    ((secs as i128 + offset_secs as i128).div_euclid(86_400)) as i64
}

/// `YYYY-MM-DD` of a local day index.
fn local_date(day: i64) -> String {
    epoch_date(day.max(0) as u64 * 86_400)
}

fn entry_words(entry: &HistoryEntry) -> u64 {
    entry.text.split_whitespace().count() as u64
}

/// Builds the full stats payload for the UI. Always returns every field, even
/// with no history yet: the frontend expects `daily`/`models` to exist.
fn history_stats_json(
    entries: &[HistoryEntry],
    recordings_bytes: u64,
    now: u64,
) -> serde_json::Value {
    history_stats_json_at(entries, recordings_bytes, now, local_utc_offset_secs(), 14)
}

/// Same as [`history_stats_json`] with an explicit UTC offset and chart width,
/// so the calendar-day arithmetic is testable and the chart can follow the
/// configured history retention window (#396).
fn history_stats_json_at(
    entries: &[HistoryEntry],
    recordings_bytes: u64,
    now: u64,
    offset_secs: i64,
    chart_days: usize,
) -> serde_json::Value {
    let chart_days = chart_days.clamp(1, 14);
    let words: u64 = entries.iter().map(entry_words).sum();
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
    let today_local = local_day_index(now, offset_secs);
    let entry_day = |e: &HistoryEntry| -> i64 {
        local_day_index(e.created_at.parse::<u64>().unwrap_or(0), offset_secs)
    };
    let words_today: u64 = entries
        .iter()
        .filter(|e| entry_day(e) == today_local)
        .map(entry_words)
        .sum();
    let mut daily = Vec::new();
    for back in (0..chart_days as i64).rev() {
        let day = today_local - back;
        let mut count = 0usize;
        let mut day_words = 0u64;
        for entry in entries.iter().filter(|e| entry_day(e) == day) {
            count += 1;
            day_words += entry_words(entry);
        }
        daily.push(serde_json::json!({
            "date": local_date(day),
            "count": count,
            "words": day_words,
        }));
    }
    let mut models = std::collections::BTreeMap::new();
    let mut sources = std::collections::BTreeMap::new();
    let mut apps = std::collections::BTreeMap::new();
    let mut active_days = std::collections::HashSet::new();
    for e in entries {
        *models.entry(e.model.clone()).or_insert(0u64) += 1;
        *sources.entry(e.source.clone()).or_insert(0u64) += 1;
        if let Some(target_app) = e.app.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            *apps.entry(target_app.to_string()).or_insert(0u64) += 1;
        }
        let ts = e.created_at.parse::<u64>().unwrap_or(0);
        if ts > 0 {
            active_days.insert(local_day_index(ts, offset_secs));
        }
    }
    let today = today_local;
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
        let day = today_local - back;
        let count = entries.iter().filter(|e| entry_day(e) == day).count();
        daily_30.push(serde_json::json!({
            "date": local_date(day),
            "count": count,
        }));
    }
    serde_json::json!({
        "entries": entries.len(),
        "recordings_bytes": recordings_bytes,
        "words": words,
        "words_today": words_today,
        "duration_secs": duration_ms / 1000,
        "wpm": wpm,
        "favorites": favorites,
        "active_days": active_days.len(),
        "streak_days": streak_days,
        "models": models,
        "sources": sources,
        "apps": apps,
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

/// Entries for the stats view: read with the same tolerance as the checked
/// reader, so one broken or invalid-UTF-8 line never zeroes the numbers
/// (#720).
fn entries_for_stats(path: &std::path::Path) -> Vec<HistoryEntry> {
    read_entries_checked(path).unwrap_or_default()
}

fn get_history_stats_impl(app: tauri::AppHandle) -> serde_json::Value {
    let entries: Vec<HistoryEntry> = index_path(&app)
        .ok()
        .map(|path| entries_for_stats(&path))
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
    // The activity chart never shows days that history retention has already
    // removed: a 7-day window needs 7 bars, not 14 (#396).
    let retention_days = crate::settings::load(&app).retention_days;
    let chart_days = retention_days
        .filter(|days| *days > 0)
        .map(|days| (days as usize).min(14))
        .unwrap_or(14);
    history_stats_json_at(
        &entries,
        recordings_bytes,
        unix_now(),
        local_utc_offset_secs(),
        chart_days,
    )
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
    let mut entries = read_entries_checked(&path)?;
    let mut found = false;
    for entry in entries.iter_mut() {
        if entry.id == id {
            if entry.original_text.is_none() {
                entry.original_text = Some(entry.text.clone());
            }
            entry.text = text.to_string();
            entry.words = None;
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
    let mut entries = read_entries_checked(&path)?;
    let mut found = false;
    for item in entries.iter_mut() {
        if item.id == id {
            if item.original_text.is_none() {
                item.original_text = Some(item.text.clone());
            }
            item.text = corrected.clone();
            item.words = None;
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
    let mut entries = read_entries_checked(&path)?;
    let mut found = false;
    for entry in entries.iter_mut() {
        if entry.id == id {
            if let Some(orig) = entry.original_text.take() {
                entry.text = orig;
                entry.words = None;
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
    use super::{
        apply_meeting_meta, apply_profile_context, cancel_registered_retranscription,
        dictation_cancelled_entry, dictation_history_allowed, file_failed_entry,
        meeting_event_entry, register_retranscribe_cancel, HistoryEntry,
    };

    #[test]
    fn second_retranscription_registration_keeps_first_cancel_owner() {
        let id = format!("retranscribe-owner-{}", std::process::id());
        let (first_flag, first_guard) = register_retranscribe_cancel(&id);
        let (second_flag, second_guard) = register_retranscribe_cancel(&id);
        drop(second_guard);
        assert!(cancel_registered_retranscription(&id));
        assert!(first_flag.load(std::sync::atomic::Ordering::Relaxed));
        assert!(!second_flag.load(std::sync::atomic::Ordering::Relaxed));
        drop(first_guard);
        assert!(!cancel_registered_retranscription(&id));
    }

    #[test]
    fn dictation_history_allowed_follows_save_history_and_private_apps() {
        let defaults = crate::settings::Settings::default();
        assert!(dictation_history_allowed(&defaults, "notepad.exe"));
        let off = crate::settings::Settings {
            save_history: Some(false),
            ..Default::default()
        };
        assert!(!dictation_history_allowed(&off, "notepad.exe"));
        let private = crate::settings::Settings {
            private_apps: Some(vec!["telegram".into()]),
            ..Default::default()
        };
        assert!(!dictation_history_allowed(&private, "telegram.exe"));
        assert!(dictation_history_allowed(&private, "notepad.exe"));
    }

    #[test]
    fn a_failed_file_job_obeys_the_history_switch() {
        // #689: with history saving off a failed file job leaves no entry.
        let defaults = crate::settings::Settings::default();
        assert!(file_failure_recorded(&defaults));
        let off = crate::settings::Settings {
            save_history: Some(false),
            ..Default::default()
        };
        assert!(!file_failure_recorded(&off));
    }

    #[test]
    fn failed_file_entry_carries_error_code_and_no_audio() {
        let entry = file_failed_entry(
            "f-fail",
            "2026-12-28T12:00:00Z",
            "meeting.m4a",
            "m",
            "no_audio_stream",
        );
        assert_eq!(entry.source, "file");
        assert_eq!(entry.status.as_deref(), Some("failed"));
        assert_eq!(entry.error_code.as_deref(), Some("no_audio_stream"));
        assert_eq!(entry.original_filename.as_deref(), Some("meeting.m4a"));
        assert!(entry.audio_file.is_empty());
        assert!(entry.text.is_empty());
    }

    #[test]
    fn cancelled_dictation_records_reason_and_mode_without_audio() {
        let entry = dictation_cancelled_entry(
            "d-cancel",
            "2026-12-28T12:00:00Z",
            "mic",
            "m",
            4_200,
            "cancel",
            "double",
        );
        assert_eq!(entry.status.as_deref(), Some("cancelled"));
        assert_eq!(entry.cancel_reason.as_deref(), Some("cancel"));
        assert_eq!(entry.cancel_mode.as_deref(), Some("double"));
        assert_eq!(entry.duration_ms, 4_200);
        assert!(entry.audio_file.is_empty());
        assert!(entry.text.is_empty());
    }

    #[test]
    fn meeting_events_carry_trigger_and_confirmed() {
        let entry = meeting_event_entry(
            "m-cancel",
            "2026-12-28T12:00:00",
            "auto-detected",
            "cancelled",
            "cancelled",
        );
        assert_eq!(entry.source, "meeting");
        assert_eq!(entry.status.as_deref(), Some("cancelled"));
        assert_eq!(entry.trigger.as_deref(), Some("auto-detected"));
        assert_eq!(entry.confirmed.as_deref(), Some("cancelled"));
        assert_eq!(entry.audio_file, "");
        let json = serde_json::to_string(&entry).unwrap();
        for needle in [
            "\"trigger\":\"auto-detected\"",
            "\"confirmed\":\"cancelled\"",
            "\"status\":\"cancelled\"",
        ] {
            assert!(json.contains(needle), "{json}");
        }
        let mut manual: HistoryEntry = serde_json::from_value(serde_json::json!({
            "id": "m-manual",
            "created_at": "1700000000",
            "duration_ms": 1000,
            "source": "meeting",
            "model": "m1",
            "text": "hi",
            "audio_file": "vd-m.wav",
        }))
        .unwrap();
        apply_meeting_meta(&mut manual, "manual", "manual");
        assert_eq!(manual.trigger.as_deref(), Some("manual"));
        assert_eq!(manual.confirmed.as_deref(), Some("manual"));
    }

    #[test]
    fn profile_context_serializes_host_without_full_url() {
        let mut entry: HistoryEntry = serde_json::from_value(serde_json::json!({
            "id": "p1",
            "created_at": "1700000000",
            "duration_ms": 1000,
            "source": "mic",
            "model": "m1",
            "text": "hi",
            "audio_file": "a.wav",
        }))
        .unwrap();
        let resolution = crate::app_modes::ProfileResolution {
            app_bundle_id: "chrome".into(),
            host: Some("chat.example.com".into()),
            profile_id: Some("site-chat".into()),
            matched_by: "domain".into(),
            reason: None,
        };
        apply_profile_context(&mut entry, &resolution);
        let json = serde_json::to_string(&entry).unwrap();
        assert!(json.contains("\"host\":\"chat.example.com\""));
        assert!(json.contains("\"profile_id\":\"site-chat\""));
        assert!(json.contains("\"matched_by\":\"domain\""));
        assert!(json.contains("\"app_bundle_id\":\"chrome\""));
        for secret in ["https://", "token=", "User:Pass", "/room/"] {
            assert!(!json.contains(secret), "leaked {secret}: {json}");
        }
        // Legacy entries without the context fields still deserialize.
        let legacy: HistoryEntry = serde_json::from_value(serde_json::json!({
            "id": "old",
            "created_at": "1700000000",
            "duration_ms": 1000,
            "source": "mic",
            "model": "m1",
            "text": "hi",
            "audio_file": "a.wav",
        }))
        .unwrap();
        assert_eq!(legacy.host, None);
        assert_eq!(legacy.matched_by, None);
    }

    #[test]
    fn default_limit_prunes_oldest_and_keeps_favorites() {
        let mut entries: Vec<HistoryEntry> = (0..2005)
            .map(|i| HistoryEntry {
                id: format!("id-{i}"),
                created_at: (1_700_000_000u64 + i).to_string(),
                duration_ms: 1000,
                source: "mic".into(),
                app: None,
                app_bundle_id: None,
                host: None,
                profile_id: None,
                matched_by: None,
                applied_steps: None,
                trigger: None,
                confirmed: None,
                original_filename: None,
                status: None,
                cancel_reason: None,
                cancel_mode: None,
                error_code: None,
                model: "m".into(),
                text: format!("text {i}"),
                translation: None,
                audio_file: format!("vd-{i}.wav"),
                favorite: i == 2,
                tags: Vec::new(),
                warnings: Vec::new(),
                summary: None,
                segments: None,
                words: None,
                original_text: None,
                raw_text: None,
                assistant_action: None,
                delivery: None,
                insert_status: None,
                insert_reason: None,
                import_source: None,
                external_id: None,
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
            app: None,
            app_bundle_id: None,
            host: None,
            profile_id: None,
            matched_by: None,
            applied_steps: None,
            trigger: None,
            confirmed: None,
            original_filename: None,
            status: None,
            cancel_reason: None,
            cancel_mode: None,
            error_code: None,
            model: "test".into(),
            text: id.into(),
            translation: None,
            audio_file: audio.into(),
            favorite,
            tags: Vec::new(),
            warnings: Vec::new(),
            summary: None,
            segments: None,
            words: None,
            original_text: None,
            raw_text: None,
            assistant_action: None,
            delivery: None,
            insert_status: None,
            insert_reason: None,
            import_source: None,
            external_id: None,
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

    #[test]
    fn prune_keeps_newer_native_dictation_when_older_import_is_appended() {
        let mut fresh = base();
        fresh.id = "fresh".into();
        fresh.created_at = "2000".into();
        fresh.audio_file = "fresh.wav".into();
        let mut old = base();
        old.id = "old-import".into();
        old.created_at = "1000".into();
        old.audio_file = "old.wav".into();
        old.source = "import".into();
        let mut entries = vec![fresh, old];
        let plan = plan_prune(&mut entries, Some(1), None);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].id, "fresh",
            "newer native dictation must survive"
        );
        assert_eq!(plan.delete_files, vec!["old.wav"]);
    }

    #[test]
    fn import_storage_plan_includes_audio_budget_and_retention_boundary() {
        let mut existing = base();
        existing.id = "existing".into();
        existing.created_at = "1000".into();
        existing.audio_file = "existing.wav".into();
        let mut sizes = HashMap::new();
        sizes.insert("existing.wav".to_string(), 20 * 1024 * 1024u64);
        // Audio budget: a single WAV larger than 16 MiB is evicted and
        // reported in preview instead of staying hidden until apply (#504).
        let plan = plan_import_storage_entries_with_audio(
            std::slice::from_ref(&existing),
            &["2000".to_string()],
            Some(10),
            None,
            2000,
            &sizes,
            Some(16 * 1024 * 1024),
        );
        assert_eq!(plan.evicted_audio, 1);
        assert_eq!(plan.evicted_audio_files, vec!["existing.wav".to_string()]);

        // Retention boundary crossing changes the planned deletion set, so
        // the state string bound into the preview fingerprint changes too.
        let settings = crate::settings::Settings::default();
        let before = plan_import_storage_entries_with_audio(
            std::slice::from_ref(&existing),
            &[],
            Some(10),
            Some(10),
            10 * 86_400 + 1000,
            &sizes,
            None,
        );
        let after = plan_import_storage_entries_with_audio(
            std::slice::from_ref(&existing),
            &[],
            Some(10),
            Some(10),
            10 * 86_400 + 1001,
            &sizes,
            None,
        );
        assert_eq!(before.evicted_audio, 0);
        assert_eq!(after.evicted_audio, 1);
        let state_before =
            import_storage_state_text(std::slice::from_ref(&existing), &settings, &sizes, &before);
        let state_after =
            import_storage_state_text(std::slice::from_ref(&existing), &settings, &sizes, &after);
        assert_ne!(state_before, state_after);
    }

    #[test]
    fn import_storage_plan_reports_evicted_rows_and_wav() {
        let mut existing = base();
        existing.id = "existing".into();
        existing.created_at = "1000".into();
        existing.audio_file = "existing.wav".into();
        let plan = plan_import_storage_entries(
            std::slice::from_ref(&existing),
            &["2000".to_string()],
            Some(1),
            None,
            2000,
        );
        assert!(plan.keep[0]);
        assert_eq!(plan.evicted_entries, 1);
        assert_eq!(plan.evicted_audio, 1);

        // Old imported entry is the one pruned: newer existing survives.
        let mut fresh = existing.clone();
        fresh.id = "fresh".into();
        fresh.created_at = "2000".into();
        fresh.audio_file = "fresh.wav".into();
        let plan = plan_import_storage_entries(
            std::slice::from_ref(&fresh),
            &["1000".to_string()],
            Some(1),
            None,
            2000,
        );
        assert!(!plan.keep[0]);
        assert_eq!(plan.evicted_entries, 0);
        assert_eq!(plan.evicted_audio, 0);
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
            app: None,
            app_bundle_id: None,
            host: None,
            profile_id: None,
            matched_by: None,
            applied_steps: None,
            trigger: None,
            confirmed: None,
            original_filename: None,
            status: None,
            cancel_reason: None,
            cancel_mode: None,
            error_code: None,
            model: "test".into(),
            text: text.into(),
            translation: None,
            audio_file: format!("{id}.wav"),
            favorite: false,
            tags: tags.iter().map(|t| t.to_string()).collect(),
            warnings: Vec::new(),
            summary: None,
            segments: None,
            words: None,
            original_text: None,
            raw_text: None,
            assistant_action: None,
            delivery: None,
            insert_status: None,
            insert_reason: None,
            import_source: None,
            external_id: None,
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
    use super::{epoch_date, history_stats_json_at, HistoryEntry};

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
        let stats = history_stats_json_at(&[], 0, now, 0, 14);
        assert_eq!(stats["entries"], 0);
        assert_eq!(stats["words"], 0);
        assert_eq!(stats["words_today"], 0);
        assert_eq!(stats["duration_secs"], 0);
        assert_eq!(stats["favorites"], 0);
        assert_eq!(stats["recordings_bytes"], 0);
        assert!(stats["models"].as_object().unwrap().is_empty());
        let daily = stats["daily"].as_array().unwrap();
        assert_eq!(daily.len(), 14);
        assert!(daily.iter().all(|d| d["count"] == 0 && d["words"] == 0));
        assert_eq!(daily[13]["date"], epoch_date(now));
    }

    #[test]
    fn stats_group_entries_by_day_and_model() {
        let now = 1_700_000_000u64;
        let stats = history_stats_json_at(
            &[
                entry(now, "hello world", "m1", true),
                entry(now - 86_400, "one", "m2", false),
            ],
            1_234,
            now,
            0,
            14,
        );
        assert_eq!(stats["entries"], 2);
        assert_eq!(stats["words"], 3);
        assert_eq!(stats["words_today"], 2);
        assert_eq!(stats["duration_secs"], 2);
        assert_eq!(stats["favorites"], 1);
        assert_eq!(stats["recordings_bytes"], 1_234);
        assert_eq!(stats["models"]["m1"], 1);
        assert_eq!(stats["models"]["m2"], 1);
        let daily = stats["daily"].as_array().unwrap();
        assert_eq!(daily[13]["count"], 1);
        assert_eq!(daily[13]["words"], 2);
        assert_eq!(daily[12]["count"], 1);
        assert_eq!(daily[12]["words"], 1);
        assert_eq!(daily[11]["count"], 0);
        assert_eq!(daily[11]["words"], 0);
    }

    #[test]
    fn chart_days_follow_local_midnight_not_utc() {
        // 1_700_000_000 is 2023-11-14 22:13:20 UTC; at UTC+3 that is already
        // 2023-11-15 01:13 local, so the same instant lands on the next day.
        let now = 1_700_000_000u64;
        let offset = 3 * 3_600;
        let stats = history_stats_json_at(
            &[
                entry(now, "a b", "m1", false),
                entry(now - 4 * 3_600, "c d e", "m1", false),
            ],
            0,
            now,
            offset,
            14,
        );
        let daily = stats["daily"].as_array().unwrap();
        assert_eq!(
            daily[13]["date"],
            epoch_date((now + offset as u64) / 86_400 * 86_400)
        );
        assert_eq!(daily[13]["count"], 1);
        assert_eq!(daily[13]["words"], 2);
        // 18:13 UTC is still 21:13 on the previous local day.
        assert_eq!(daily[12]["count"], 1);
        assert_eq!(daily[12]["words"], 3);
        assert_eq!(stats["words_today"], 2);
    }

    #[test]
    fn chart_window_follows_retention_and_clamps() {
        let now = 1_700_000_000u64;
        assert_eq!(
            history_stats_json_at(&[], 0, now, 0, 7)["daily"]
                .as_array()
                .unwrap()
                .len(),
            7
        );
        assert_eq!(
            history_stats_json_at(&[], 0, now, 0, 0)["daily"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            history_stats_json_at(&[], 0, now, 0, 30)["daily"]
                .as_array()
                .unwrap()
                .len(),
            14
        );
    }

    #[test]
    fn wpm_stays_zero_without_duration() {
        let now = 1_700_000_000u64;
        let mut zero = entry(now, "one two three", "m1", false);
        zero.duration_ms = 0;
        let stats = history_stats_json_at(&[zero], 0, now, 0, 14);
        assert_eq!(stats["duration_secs"], 0);
        assert_eq!(stats["wpm"], 0.0);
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
mod batch4_history_tests {
    use super::{
        history_stats_json_at, plan_orphan_recordings, read_entries, read_entries_checked,
        write_entries, HistoryEntry,
    };
    use std::collections::HashSet;

    fn entry(created: u64, app: Option<&str>) -> HistoryEntry {
        serde_json::from_value(serde_json::json!({
            "id": format!("id-{created}"),
            "created_at": created.to_string(),
            "duration_ms": 1_000,
            "source": "mic",
            "app": app,
            "model": "m1",
            "text": "hello world",
            "audio_file": format!("vd-{created}.wav"),
            "favorite": false,
        }))
        .unwrap()
    }

    #[test]
    fn legacy_entries_without_app_still_deserialize() {
        let legacy: HistoryEntry = serde_json::from_value(serde_json::json!({
            "id": "old",
            "created_at": "1700000000",
            "duration_ms": 1000,
            "source": "mic",
            "model": "m1",
            "text": "hi",
            "audio_file": "a.wav",
        }))
        .unwrap();
        assert_eq!(legacy.app, None);
    }

    #[test]
    fn stats_count_top_applications() {
        let now = 1_700_000_000u64;
        let stats = history_stats_json_at(
            &[
                entry(now, Some("telegram")),
                entry(now - 100, Some("telegram")),
                entry(now - 200, Some("code")),
                entry(now - 300, None),
            ],
            0,
            now,
            0,
            14,
        );
        assert_eq!(stats["apps"]["telegram"], 2);
        assert_eq!(stats["apps"]["code"], 1);
    }

    #[test]
    fn orphan_recordings_keep_fresh_referenced_and_hidden_files() {
        let now = 1_700_000_000u64;
        let files = vec![
            ("vd-old.wav".to_string(), now - 2 * 86_400),
            ("vd-new.wav".to_string(), now - 60),
            ("vd-used.wav".to_string(), now - 2 * 86_400),
            (".stream-1.wav".to_string(), now - 2 * 86_400),
        ];
        let referenced: HashSet<String> = ["vd-used.wav".to_string()].into_iter().collect();
        let orphans = plan_orphan_recordings(&files, &referenced, now);
        assert_eq!(orphans, vec!["vd-old.wav".to_string()]);
    }

    #[test]
    fn malformed_history_lines_are_backed_up_privately() {
        let dir = std::env::temp_dir().join(format!(
            "vd-hist-corrupt-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("history.jsonl");
        let good = serde_json::to_string(&entry(1_700_000_000, Some("code"))).unwrap();
        std::fs::write(&path, format!("{good}\n{{broken json\n")).expect("write");
        let entries = read_entries(&path);
        assert_eq!(entries.len(), 1);
        let backup = std::fs::read_dir(&dir)
            .expect("dir")
            .flatten()
            .map(|entry| entry.path())
            .find(|path| path.to_string_lossy().contains(".corrupt-"))
            .expect("backup exists");
        let backup_text = std::fs::read_to_string(&backup).expect("backup text");
        assert!(backup_text.contains("{broken json"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&backup).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "backup must be owner-only");
        }
        // A second read does not create a second copy of the same lines.
        let _ = read_entries(&path);
        let backups = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains(".corrupt-"))
            .count();
        assert_eq!(backups, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_utf8_line_does_not_erase_valid_history_on_next_write() {
        let dir = std::env::temp_dir().join(format!(
            "vd-hist-invalid-utf8-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("history.jsonl");
        let first = entry(1_700_000_000, Some("code"));
        let second = entry(1_700_000_001, None);
        let mut raw = Vec::new();
        raw.extend_from_slice(serde_json::to_string(&first).unwrap().as_bytes());
        raw.push(b'\n');
        let corrupt_line = b"\xff\xfe{bad utf8\n";
        raw.extend_from_slice(corrupt_line);
        raw.extend_from_slice(serde_json::to_string(&second).unwrap().as_bytes());
        raw.push(b'\n');
        std::fs::write(&path, &raw).expect("write");

        let mut entries = read_entries_checked(&path).expect("read");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, first.id);
        assert_eq!(entries[1].id, second.id);
        let backup = std::fs::read_dir(&dir)
            .expect("dir")
            .flatten()
            .map(|item| item.path())
            .find(|candidate| candidate.to_string_lossy().contains(".corrupt-"))
            .expect("backup");
        let backup_bytes = std::fs::read(&backup).expect("backup bytes");
        assert!(backup_bytes
            .windows(corrupt_line.len())
            .any(|window| window == corrupt_line));

        let third = entry(1_700_000_002, None);
        entries.push(third.clone());
        write_entries(&path, &entries).expect("rewrite");
        let reread = read_entries_checked(&path).expect("reread");
        assert_eq!(reread.len(), 3);
        assert!(reread.iter().any(|item| item.id == first.id));
        assert!(reread.iter().any(|item| item.id == second.id));
        assert!(reread.iter().any(|item| item.id == third.id));
        assert_eq!(first.audio_file, "vd-1700000000.wav");
        assert!(backup.is_file(), "quarantine stays after a rewrite");

        assert!(read_entries_checked(&dir.join("missing.jsonl"))
            .expect("missing file is empty")
            .is_empty());
        assert!(
            read_entries_checked(&dir).is_err(),
            "a directory is a read error"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod clip_tests {
    use super::clip_wav;
    use std::io::Cursor;

    fn test_wav(frames: usize, channels: u16, rate: u32) -> Vec<u8> {
        let mut pcm = Vec::new();
        for i in 0..frames {
            for ch in 0..channels as i16 {
                pcm.extend_from_slice(&(i as i16 + ch).to_le_bytes());
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&((36 + pcm.len()) as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
        out.extend_from_slice(&(channels * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        out.extend_from_slice(&pcm);
        out
    }

    #[test]
    fn clip_reads_padded_slice_and_writes_a_valid_wav() {
        let wav = test_wav(48_000, 1, 16_000);
        let mut cursor = Cursor::new(wav);
        let clip = clip_wav(&mut cursor, 1_000, 2_000).unwrap();
        assert_eq!(&clip[0..4], b"RIFF");
        assert_eq!(&clip[8..12], b"WAVE");
        let data_len = u32::from_le_bytes([clip[40], clip[41], clip[42], clip[43]]) as usize;
        assert_eq!(clip.len(), 44 + data_len);
        // 850 ms .. 2300 ms at 16 kHz → 23,200 frames.
        assert_eq!(data_len, 23_200 * 2);
        let first = i16::from_le_bytes([clip[44], clip[45]]);
        assert_eq!(first, (850 * 16) as i16);
    }

    #[test]
    fn clip_handles_stereo_and_rejects_bad_input() {
        let wav = test_wav(8_000, 2, 16_000);
        let mut cursor = Cursor::new(wav);
        let clip = clip_wav(&mut cursor, 100, 200).unwrap();
        let data_len = u32::from_le_bytes([clip[40], clip[41], clip[42], clip[43]]) as usize;
        assert_eq!(data_len % 4, 0);
        let mut bad = Cursor::new(b"not a wav".to_vec());
        assert!(clip_wav(&mut bad, 0, 100).is_err());
    }
}

#[cfg(test)]
mod recent_entries_tests {
    use super::{entries_for_stats, read_recent_entries};

    #[test]
    fn a_broken_tail_line_does_not_hide_the_valid_entries() {
        // #720: the vocabulary suggestions read the history tail; a malformed
        // line or invalid UTF-8 in it must skip only itself.
        let dir = std::env::temp_dir().join(format!("vd-history-tail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("history.jsonl");
        let good = |id: &str, text: &str| {
            format!(
                r#"{{"id":"{id}","created_at":"2027-01-01T10:00:00","duration_ms":1,"text":"{text}","model":"m","source":"mic","audio_file":""}}"#
            )
        };
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(good("a", "первая запись").as_bytes());
        bytes.push(b'\n');
        bytes.extend_from_slice(b"{\"id\":\"broken\",");
        bytes.push(b'\n');
        bytes.extend_from_slice(&[0xff, 0xfe, b'\n']);
        bytes.extend_from_slice(good("b", "вторая запись").as_bytes());
        bytes.push(b'\n');
        std::fs::write(&path, &bytes).expect("write history");

        let all = read_recent_entries(&path, 1024 * 1024);
        assert_eq!(all.len(), 2, "two valid entries survive the broken lines");
        assert_eq!(all[0].text, "первая запись");
        assert_eq!(all[1].text, "вторая запись");

        // A window that starts mid-line drops the cut-off first line.
        let tail = read_recent_entries(&path, 40);
        assert!(tail.iter().all(|entry| entry.id == "b" || entry.id == "a"));
        assert!(!tail.iter().any(|entry| entry.id == "broken"));

        // The stats view reads the same file: the broken lines must not
        // zero its numbers (#720).
        let stats = entries_for_stats(&path);
        assert_eq!(stats.len(), 2, "stats survive the broken lines");
        assert_eq!(stats[1].text, "вторая запись");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
