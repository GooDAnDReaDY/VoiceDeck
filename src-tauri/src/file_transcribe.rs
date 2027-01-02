//! Audio-file transcription (#29): decode with symphonia, mix to mono,
//! resample to 16 kHz and transcribe in VAD-aware chunks while the long-form
//! file is still being decoded (#142). Only one chunk (plus overlap) is kept
//! in RAM; the history WAV is streamed to disk.

use std::io::{Cursor, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use tauri::{Emitter, Manager};

const SR: usize = 16_000;
/// Process once the buffer exceeds the chunk target plus the forward window.
const MAX_BUFFER: usize = 21 * SR;
/// Keep one file from exhausting disk or memory in the first release.
pub(crate) const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// File transcription accepts lectures up to three hours (#483); the PCM is
/// streamed in chunks, so this is a time cap, not a memory cap.
const MAX_DURATION_MS: u64 = 3 * 60 * 60 * 1000;

/// Whether a file of `duration_ms` fits the three-hour transcription cap.
fn within_duration_limit(duration_ms: u64) -> bool {
    duration_ms <= MAX_DURATION_MS
}

/// Files shorter than this are treated as empty (#485).
const MIN_AUDIO_MS: u64 = 200;

/// Stable error codes exposed by file transcription and the OpenAI-compatible
/// endpoint (#485). They are also stored in the failed History entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileErrorCode {
    NoAudioStream,
    DecodeFailed,
    EmptyAudio,
    UnsupportedContainer,
}

impl FileErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoAudioStream => "no_audio_stream",
            Self::DecodeFailed => "decode_failed",
            Self::EmptyAudio => "empty_audio",
            Self::UnsupportedContainer => "unsupported_container",
        }
    }

    /// HTTP status used by the OpenAI-compatible transcription endpoint.
    pub fn http_status(self) -> u16 {
        400
    }
}

/// File transcription error: `code` is present for input/decode failures;
/// uncoded errors are engine or storage failures and keep the old mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileError {
    pub code: Option<FileErrorCode>,
    pub message: String,
}

impl FileError {
    pub fn coded(code: FileErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: Some(code),
            message: message.into(),
        }
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self {
            code: None,
            message: message.into(),
        }
    }

    pub fn code_str(&self) -> Option<&'static str> {
        self.code.map(FileErrorCode::as_str)
    }
}

impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.code {
            Some(code) => write!(f, "{}: {}", code.as_str(), self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for FileError {}

impl From<String> for FileError {
    fn from(message: String) -> Self {
        Self::other(message)
    }
}

impl From<&str> for FileError {
    fn from(message: &str) -> Self {
        Self::other(message.to_string())
    }
}

impl From<FileError> for String {
    fn from(error: FileError) -> Self {
        error.to_string()
    }
}

/// A probed container with its first audio track and decoder ready (#485).
/// The seekable `MediaSourceStream` behind `format` lets MP4/M4A/MOV readers
/// resolve a moov atom stored at the end of the file.
pub(crate) struct ProbedStream<'a> {
    pub(crate) format: Box<dyn FormatReader + 'a>,
    pub(crate) decoder: Box<dyn AudioDecoder>,
    pub(crate) track_id: u32,
    pub(crate) sample_rate: u32,
    pub(crate) total_ms: u64,
}

fn probe_stream<'a>(
    mss: MediaSourceStream<'a>,
    ext: Option<&str>,
) -> Result<ProbedStream<'a>, FileError> {
    let mut hint = Hint::new();
    if let Some(ext) = ext {
        hint.with_extension(ext);
    }
    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| match e {
            symphonia::core::errors::Error::Unsupported(msg) => FileError::coded(
                FileErrorCode::UnsupportedContainer,
                format!("unsupported audio container: {msg}"),
            ),
            other => FileError::coded(
                FileErrorCode::DecodeFailed,
                format!("audio container could not be read: {other}"),
            ),
        })?;
    let track = format
        .default_track(symphonia::core::formats::TrackType::Audio)
        .ok_or_else(|| {
            FileError::coded(
                FileErrorCode::NoAudioStream,
                "no audio stream found in the file",
            )
        })?;
    let track_id = track.id;
    let codec_params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| {
            FileError::coded(
                FileErrorCode::DecodeFailed,
                "no codec parameters for the audio track",
            )
        })?;
    let initial_rate = codec_params.sample_rate.unwrap_or(16_000);
    if !(4_000..=192_000).contains(&initial_rate) {
        return Err(FileError::coded(
            FileErrorCode::UnsupportedContainer,
            format!("unsupported sample rate {initial_rate} Hz (expected 4000..192000)"),
        ));
    }
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(codec_params, &AudioDecoderOptions::default())
        .map_err(|e| match e {
            symphonia::core::errors::Error::Unsupported(_) => FileError::coded(
                FileErrorCode::UnsupportedContainer,
                format!("unsupported audio codec: {e}"),
            ),
            other => FileError::coded(
                FileErrorCode::DecodeFailed,
                format!("could not create audio decoder: {other}"),
            ),
        })?;
    let (media_time_base, media_duration) = {
        let info = format.media_info();
        (info.time_base, info.duration)
    };
    if media_duration.is_some_and(|duration| duration.is_zero()) {
        return Err(FileError::coded(
            FileErrorCode::EmptyAudio,
            "audio stream has zero duration",
        ));
    }
    let total_ms = media_time_base
        .and_then(|tb| media_duration.and_then(|duration| tb.calc_duration(duration)))
        .map(|time| time.as_millis().max(0) as u64)
        .unwrap_or(0);
    if !within_duration_limit(total_ms) {
        return Err(FileError::other("audio file exceeds the 3 hour limit"));
    }
    Ok(ProbedStream {
        format,
        decoder,
        track_id,
        sample_rate: initial_rate,
        total_ms,
    })
}

/// Decide whether decoded audio is too short or produced no transcript (#485).
fn validate_decoded_audio(decoded_ms: u64, text: &str, cancelled: bool) -> Result<(), FileError> {
    if cancelled {
        return Ok(());
    }
    if decoded_ms < MIN_AUDIO_MS {
        return Err(FileError::coded(
            FileErrorCode::EmptyAudio,
            format!("audio is too short or empty ({decoded_ms} ms)"),
        ));
    }
    if text.trim().is_empty() {
        return Err(FileError::coded(
            FileErrorCode::EmptyAudio,
            "no speech was recognized in the audio file",
        ));
    }
    Ok(())
}

pub(crate) const SUPPORTED_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "m4a", "flac", "ogg", "opus", "webm", "mp4", "mov", "aac", "wma", "aiff", "aif",
    "caf", "mkv",
];

pub(crate) fn is_supported_extension(ext: &str) -> bool {
    SUPPORTED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
}

pub(crate) fn validate_audio_path(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err("file not found".into());
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !is_supported_extension(&ext) {
        return Err("unsupported audio file extension".into());
    }
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size == 0 || size > MAX_FILE_BYTES {
        return Err("audio file is empty or too large".into());
    }
    Ok(())
}

/// Remove `.stream-*.wav` files left by a crash/quit during file or API
/// transcription. Called once at startup, before any new job can start.
pub(crate) fn cleanup_stale_stream_files(app: &tauri::AppHandle) {
    let Ok(dir) = app.path().app_data_dir().map(|dir| dir.join("recordings")) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(".stream-") && name.ends_with(".wav") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// A completed file job. On cancellation with a non-empty prefix the history
/// entry is kept with `status = cancelled`; an empty prefix has no entry.
pub struct FileJobOutcome {
    pub history: Option<crate::history::HistoryEntry>,
    pub cancelled: bool,
    pub duration_ms: u64,
    pub text: String,
    /// Word timings aligned to `text` (#392).
    pub words: Vec<crate::timestamps::WordStamp>,
    /// Sidecar transcript written next to the source (#399), when enabled.
    pub txt_path: Option<String>,
}

/// WAV writer that patches the header on finish and streams PCM as it arrives.
struct StreamingWav {
    file: std::fs::File,
    path: PathBuf,
    samples: u64,
    finished: bool,
}

impl StreamingWav {
    fn new(app: &tauri::AppHandle) -> Result<Self, String> {
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("recordings");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let path = dir.join(format!(".stream-{stamp}.wav"));
        let mut file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
        file.write_all(&[0u8; 44]).map_err(|e| e.to_string())?;
        Ok(Self {
            file,
            path,
            samples: 0,
            finished: false,
        })
    }

    fn write(&mut self, samples: &[f32]) -> Result<(), String> {
        // Disk space guard (#383): stop before the drive fills up.
        if self.samples % (SR as u64 * 5) < samples.len() as u64 {
            if let Some(free) = crate::paths::disk_free_bytes(&self.path) {
                if free < 50 * 1024 * 1024 {
                    return Err(
                        "disk space is critically low; recording stopped to protect data".into(),
                    );
                }
            }
        }
        // The RIFF data length is u32: refuse to write past the 4 GiB limit
        // instead of emitting a corrupt header (audit 0.1.113).
        let next = self.samples + samples.len() as u64;
        if next.saturating_mul(2) > u32::MAX as u64 - 36 {
            return Err("recording exceeds the 4 GiB WAV limit".into());
        }
        let mut pcm = Vec::with_capacity(samples.len() * 2);
        for s in samples {
            let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
            pcm.extend_from_slice(&v.to_le_bytes());
        }
        self.file.write_all(&pcm).map_err(|e| e.to_string())?;
        self.samples += samples.len() as u64;
        Ok(())
    }

    fn finish(mut self) -> Result<(PathBuf, u64), String> {
        let data_len = (self.samples * 2) as u32;
        let riff_len = 36 + data_len;
        self.file
            .seek(SeekFrom::Start(0))
            .map_err(|e| e.to_string())?;
        let mut hdr = Vec::with_capacity(44);
        hdr.extend_from_slice(b"RIFF");
        hdr.extend_from_slice(&riff_len.to_le_bytes());
        hdr.extend_from_slice(b"WAVEfmt ");
        hdr.extend_from_slice(&16u32.to_le_bytes());
        hdr.extend_from_slice(&1u16.to_le_bytes());
        hdr.extend_from_slice(&1u16.to_le_bytes());
        hdr.extend_from_slice(&(SR as u32).to_le_bytes());
        hdr.extend_from_slice(&((SR as u32) * 2).to_le_bytes());
        hdr.extend_from_slice(&2u16.to_le_bytes());
        hdr.extend_from_slice(&16u16.to_le_bytes());
        hdr.extend_from_slice(b"data");
        hdr.extend_from_slice(&data_len.to_le_bytes());
        self.file.write_all(&hdr).map_err(|e| e.to_string())?;
        self.file.flush().map_err(|e| e.to_string())?;
        self.finished = true;
        Ok((self.path.clone(), self.samples))
    }
}

impl Drop for StreamingWav {
    fn drop(&mut self) {
        if !self.finished {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn load_vad(app: &tauri::AppHandle) -> Option<transcribe_cpp::VadSession> {
    let path = crate::audio_manager::silero_model_path(app)?;
    let model = transcribe_cpp::Model::load(&path).ok()?;
    model
        .vad_session_with(&transcribe_cpp::VadSessionOptions::default())
        .ok()
}

fn vad_ranges(
    vad: &mut Option<transcribe_cpp::VadSession>,
    samples: &[f32],
) -> Option<Vec<(usize, usize)>> {
    let result = vad
        .as_mut()?
        .run(samples, &transcribe_cpp::VadOptions::default())
        .ok()?;
    Some(
        result
            .segments
            .into_iter()
            .map(|s| (s.start_sample.max(0) as usize, s.end_sample.max(0) as usize))
            .collect(),
    )
}

/// Process all complete chunks currently buffered. With `eof` the remaining
/// buffer is flushed too.
fn wait_for_live_idle(app: &tauri::AppHandle, cancel: Option<&AtomicBool>) -> bool {
    let manager = app.state::<crate::hotkey_manager::HotkeyManager>();
    loop {
        let live = manager
            .inner
            .lock()
            .map(|inner| inner.recording || inner.streaming)
            .unwrap_or(false)
            || crate::engine_manager::transcription_in_flight();
        if !live {
            return false;
        }
        if cancel
            .map(|flag| flag.load(Ordering::Relaxed))
            .unwrap_or(false)
        {
            return true;
        }
        // A file chunk is never started while live dictation owns the
        // microphone or the streaming path.
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// One transcribed slice with its position in the original audio (#402).
/// Used to attribute speakers after the file is decoded.
#[derive(Clone, Debug, PartialEq)]
struct RawChunk {
    start_ms: u64,
    end_ms: u64,
    text: String,
    /// Word timings in absolute recording time (#392).
    words: Vec<crate::timestamps::WordStamp>,
}

/// All word timings of the recorded chunks in absolute time.
fn flatten_chunk_words(chunks: &[RawChunk]) -> Vec<crate::timestamps::WordStamp> {
    let mut words = Vec::new();
    for chunk in chunks {
        words.extend(chunk.words.iter().cloned());
    }
    words
}

fn drain_chunks(
    app: &tauri::AppHandle,
    pending: &mut Vec<f32>,
    text: &mut String,
    overlap: u32,
    vad: &mut Option<transcribe_cpp::VadSession>,
    eof: bool,
    cancel: Option<&AtomicBool>,
    language: Option<&str>,
    prompt: Option<&str>,
    temperature: Option<f32>,
    live_priority: bool,
    total_samples: u64,
    chunks: &mut Vec<RawChunk>,
    decoder_loops: &mut u32,
) -> Result<bool, String> {
    let mgr = app.state::<crate::engine_manager::EngineManager>();
    // `pending` is the tail of everything written to the WAV so far.
    let mut base = total_samples.saturating_sub(pending.len() as u64);
    while eof || pending.len() > MAX_BUFFER {
        if cancel
            .map(|flag| flag.load(Ordering::Relaxed))
            .unwrap_or(false)
        {
            return Ok(true);
        }
        if live_priority && wait_for_live_idle(app, cancel) {
            return Ok(true);
        }
        if pending.is_empty() {
            break;
        }
        let ranges = vad_ranges(vad, pending);
        let plan = crate::chunking::split_chunks(pending, overlap, ranges.as_deref());
        let Some((a, b)) = plan.first().copied() else {
            break;
        };
        // A request of another session can kill the worker between two
        // chunks; the next one needs the model back first (#668).
        crate::engine_manager::reload_last_model(app, &mgr)?;
        let part = crate::engine_manager::transcribe_chunk_with_options(
            &mgr,
            &pending[a..b],
            language,
            prompt,
            temperature,
        )?;
        if part.decoder_loop {
            // The chunk is gone (#430); the transcript is flagged below.
            *decoder_loops = decoder_loops.saturating_add(1);
        }
        let start_sample = base.saturating_add(a as u64);
        let end_sample = base.saturating_add(b as u64);
        let start_ms = start_sample * 1000 / SR as u64;
        let word_floor_ms = chunks.last().map(|chunk| chunk.end_ms).unwrap_or(0);
        let words: Vec<crate::timestamps::WordStamp> = part
            .words
            .iter()
            .filter_map(|word| {
                let start = word.start_ms.saturating_add(start_ms);
                if start < word_floor_ms {
                    return None;
                }
                Some(crate::timestamps::WordStamp {
                    start_ms: start,
                    end_ms: word.end_ms.saturating_add(start_ms),
                    text: word.text.clone(),
                })
            })
            .collect();
        let part = part.text;
        if !part.trim().is_empty() {
            chunks.push(RawChunk {
                start_ms,
                end_ms: end_sample * 1000 / SR as u64,
                text: part.trim().to_string(),
                words,
            });
            crate::chunking::append_part(text, part.trim(), overlap > 0);
        }
        let next_start = plan
            .get(1)
            .map(|(start, _)| *start)
            .unwrap_or(pending.len());
        if next_start == 0 || next_start >= pending.len() {
            pending.clear();
            break;
        }
        pending.drain(..next_start);
        base = base.saturating_add(next_start as u64);
        if plan.len() <= 1 {
            break;
        }
    }
    Ok(false)
}

/// Maximum file length that is sent through the diarizer (#402): the whole
/// mono f32 PCM stays in RAM during a run (about 230 MB per hour).
const MAX_DIARIZE_SECS: u64 = 3600;

/// Whether a mono 16 kHz recording of `sample_count` samples fits the
/// diarizer's 60-minute window (about 230 MB of f32 per hour in RAM).
fn within_diarize_limit(sample_count: u64) -> bool {
    sample_count > 0 && sample_count <= MAX_DIARIZE_SECS.saturating_mul(SR as u64)
}

/// Attribute chunks to speakers returned by the local diarizer: the
/// speaker with the largest time overlap wins (nearest turn on a miss), then
/// adjacent chunks of one speaker merge into one transcript segment.
fn attribute_speakers(
    chunks: &[RawChunk],
    turns: &[transcribe_cpp::SpeakerSegment],
) -> Option<Vec<crate::history::TranscriptSegment>> {
    let turns: Vec<(i64, i64, i32)> = turns
        .iter()
        .filter(|turn| turn.speaker_id > 0 && turn.t1_ms > turn.t0_ms)
        .map(|turn| (turn.t0_ms, turn.t1_ms, turn.speaker_id))
        .collect();
    if turns.is_empty() {
        return None;
    }
    let mut out: Vec<crate::history::TranscriptSegment> = Vec::new();
    for chunk in chunks {
        let text = chunk.text.trim();
        if text.is_empty() {
            continue;
        }
        let start = chunk.start_ms as i64;
        let end = chunk.end_ms.max(chunk.start_ms + 1) as i64;
        let mut best: Option<(i64, i32)> = None;
        for &(t0, t1, speaker) in &turns {
            let overlap = (end.min(t1) - start.max(t0)).max(0);
            if overlap > 0 && best.is_none_or(|(current, _)| overlap > current) {
                best = Some((overlap, speaker));
            }
        }
        let speaker = match best {
            Some((_, speaker)) => speaker,
            None => {
                let mid = (start + end) / 2;
                turns
                    .iter()
                    .min_by_key(|&&(t0, t1, _)| {
                        if mid < t0 {
                            t0 - mid
                        } else if mid > t1 {
                            mid - t1
                        } else {
                            0
                        }
                    })
                    .map(|&(_, _, speaker)| speaker)?
            }
        };
        let name = format!("speaker_{speaker}");
        match out.last_mut() {
            Some(last) if last.speaker == name => {
                crate::chunking::append_part(&mut last.text, text, true);
                last.end_ms = last.end_ms.max(chunk.end_ms);
            }
            _ => out.push(crate::history::TranscriptSegment {
                start_ms: chunk.start_ms,
                end_ms: chunk.end_ms,
                speaker: name,
                text: text.to_string(),
            }),
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Pick the diarizer to run: Nemotron-3 (up to 8 voices) when its component
/// is installed and verified, Sortformer otherwise (#748).
fn pick_diarizer(
    nemotron: Option<PathBuf>,
    sortformer: Option<PathBuf>,
) -> Option<(PathBuf, transcribe_cpp::DiarizeExtension)> {
    if let Some(path) = nemotron {
        return Some((
            path,
            transcribe_cpp::DiarizeExtension::Nemotron3Diar(
                transcribe_cpp::Nemotron3DiarDiarizeOptions {
                    preset: Some(transcribe_cpp::Nemotron3DiarPreset::VeryHighLatency),
                },
            ),
        ));
    }
    sortformer.map(|path| {
        (
            path,
            transcribe_cpp::DiarizeExtension::Sortformer(
                transcribe_cpp::SortformerDiarizeOptions {
                    preset: Some(transcribe_cpp::SortformerPreset::VeryHighLatency),
                },
            ),
        )
    })
}

/// Run the local diarizer (Nemotron-3 when installed, Sortformer otherwise)
/// over a finished WAV and label the chunks.
/// Every failure path (missing model, load error, panic, over-long file)
/// returns `None` so the plain transcript survives (#402).
///
/// `sample_count` is the length the WAV writer already reported: the 60-minute
/// limit is checked against it before the PCM is read, so a two-hour file
/// never allocates its ~690 MB in RAM just to be refused.
fn diarize_file(
    path: &std::path::Path,
    chunks: &[RawChunk],
    sample_count: u64,
    cancel: Option<&AtomicBool>,
) -> Option<Vec<crate::history::TranscriptSegment>> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return None;
    }
    if chunks.is_empty() || !within_diarize_limit(sample_count) {
        if !chunks.is_empty() {
            log::info!("diarization: skipped, {sample_count} samples outside the 60-minute limit");
        }
        return None;
    }
    let (model_path, family) = pick_diarizer(
        crate::runtime_packages::nemotron_diarization_model_path(),
        crate::runtime_packages::diarization_model_path(),
    )?;
    let pcm = crate::history::read_wav_samples(path).ok()?;
    if pcm.is_empty() {
        return None;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<_, String> {
        let model = transcribe_cpp::Model::load(&model_path).map_err(|e| e.to_string())?;
        let mut session = model.diarize_session().map_err(|e| e.to_string())?;
        let mut options = transcribe_cpp::DiarizeOptions::default();
        options.family = Some(family);
        session.run(&pcm, &options).map_err(|e| e.to_string())
    }));
    match result {
        Ok(Ok(turns)) => {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                None
            } else {
                attribute_speakers(chunks, &turns)
            }
        }
        Ok(Err(error)) => {
            log::warn!("diarization unavailable: {error}; keeping plain transcript");
            None
        }
        Err(_) => {
            log::warn!("diarization panicked; keeping plain transcript");
            None
        }
    }
}

/// Re-check cancellation after diarization and atomically enter the commit
/// phase before writing History. A cancel accepted before this point wins; a
/// late cancel after the gate is refused by `file_queue::cancel` (#595).
fn finalize_cancellation(
    cancelled: bool,
    cancel: Option<&AtomicBool>,
    commit_gate: Option<&AtomicU8>,
) -> bool {
    let mut cancelled = cancelled || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
    if !cancelled {
        if let Some(gate) = commit_gate {
            if gate
                .compare_exchange(
                    crate::file_queue::GATE_RUNNING,
                    crate::file_queue::GATE_COMMITTING,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_err()
            {
                cancelled = true;
            }
        }
    }
    cancelled
}

fn model_name(app: &tauri::AppHandle) -> String {
    crate::settings::load(app)
        .active_model
        .map(|p| {
            std::path::Path::new(&p)
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or(p)
        })
        .unwrap_or_else(|| "unknown".into())
}

/// Decode and transcribe incrementally. Only `pending` (one chunk plus
/// overlap) is held in memory; the WAV is written directly to a temp file.
/// `cancel` is polled between packets and chunks: inference is never aborted
/// in the middle of a chunk, so the worker/model stays in a clean state.
#[allow(clippy::too_many_arguments)]
fn transcribe_stream(
    app: &tauri::AppHandle,
    ext: Option<&str>,
    mss: MediaSourceStream,
    original_filename: Option<&str>,
    cancel: Option<&AtomicBool>,
    mut progress: Option<&mut dyn FnMut(u64, u64)>,
    live_priority: bool,
    source: &str,
    record_history: bool,
    language: Option<&str>,
    prompt: Option<&str>,
    temperature: Option<f32>,
    model_label: Option<&str>,
    commit_gate: Option<&AtomicU8>,
) -> Result<FileJobOutcome, FileError> {
    let ProbedStream {
        mut format,
        mut decoder,
        track_id,
        sample_rate: initial_rate,
        total_ms,
    } = probe_stream(mss, ext)?;
    let mut resampler = vd_core::audio::resample::Resampler::new(initial_rate, SR as u32);
    let settings = crate::settings::load(app);
    let long_form = settings.long_form_chunking.unwrap_or(true);
    let overlap = if long_form {
        settings.chunk_overlap_secs.unwrap_or(1).min(5)
    } else {
        0
    };
    let mut vad = if long_form { load_vad(app) } else { None };

    let mut wav = StreamingWav::new(app)?;
    let mut pending: Vec<f32> = Vec::new();
    let mut text = String::new();
    let mut chunks: Vec<RawChunk> = Vec::new();
    let mut decode_errors = 0u32;
    let mut decoder_loops = 0u32;
    let mut last_progress_ms = 0u64;
    let mut cancelled = false;
    loop {
        if cancel
            .map(|flag| flag.load(Ordering::Relaxed))
            .unwrap_or(false)
        {
            cancelled = true;
            break;
        }
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => {
                break;
            }
            Err(symphonia::core::errors::Error::IoError(e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(symphonia::core::errors::Error::ResetRequired) => {
                return Err(FileError::coded(
                    FileErrorCode::DecodeFailed,
                    "decoder reset required; unsupported stream",
                ));
            }
            Err(e) => {
                return Err(FileError::coded(
                    FileErrorCode::DecodeFailed,
                    format!("format read: {e}"),
                ))
            }
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(symphonia::core::errors::Error::DecodeError(msg)) => {
                decode_errors += 1;
                if decode_errors > 8 {
                    return Err(FileError::coded(
                        FileErrorCode::DecodeFailed,
                        format!("too many decode errors: {msg}"),
                    ));
                }
                continue;
            }
            Err(e) => {
                return Err(FileError::coded(
                    FileErrorCode::DecodeFailed,
                    format!("decode: {e}"),
                ))
            }
        };
        let spec = decoded.spec();
        let mut interleaved: Vec<f32> = Vec::new();
        decoded.copy_to_vec_interleaved(&mut interleaved);
        let channels = spec.channels().count().max(1);
        let mut mono: Vec<f32> = Vec::with_capacity(interleaved.len() / channels);
        for frame in interleaved.chunks(channels) {
            mono.push(frame.iter().sum::<f32>() / channels as f32);
        }
        let mut resampled = Vec::new();
        resampler.process(&mono, &mut resampled);
        wav.write(&resampled)?;
        pending.extend_from_slice(&resampled);
        let decoded_ms = wav.samples * 1000 / SR as u64;
        if !within_duration_limit(decoded_ms) {
            return Err(FileError::other("audio file exceeds the 3 hour limit"));
        }
        if decoded_ms.saturating_sub(last_progress_ms) >= 500 {
            last_progress_ms = decoded_ms;
            if let Some(report) = progress.as_deref_mut() {
                report(decoded_ms, total_ms);
            }
        }
        if drain_chunks(
            app,
            &mut pending,
            &mut text,
            overlap,
            &mut vad,
            false,
            cancel,
            language,
            prompt,
            temperature,
            live_priority,
            wav.samples,
            &mut chunks,
            &mut decoder_loops,
        )? {
            cancelled = true;
            break;
        }
    }
    if !cancelled {
        cancelled = drain_chunks(
            app,
            &mut pending,
            &mut text,
            overlap,
            &mut vad,
            true,
            cancel,
            language,
            prompt,
            temperature,
            live_priority,
            wav.samples,
            &mut chunks,
            &mut decoder_loops,
        )?;
    }
    let decoded_ms = wav.samples * 1000 / SR as u64;
    if let Some(report) = progress {
        report(decoded_ms, total_ms.max(decoded_ms));
    }
    validate_decoded_audio(decoded_ms, &text, cancelled)?;
    if text.trim().is_empty() {
        return Ok(FileJobOutcome {
            history: None,
            cancelled: true,
            duration_ms: decoded_ms,
            text: String::new(),
            words: Vec::new(),
            txt_path: None,
        });
    }
    let text = text.trim().to_string();
    // Optional sentence shaping (#394) for files and the loopback API; the
    // word wizard needs the raw words the model heard.
    let text = if source == "wizard" {
        text
    } else {
        let options =
            crate::sentence_shape::ShapeOptions::from_settings(&crate::settings::load(app));
        crate::sentence_shape::apply(&text, &options)
    };
    let aligned_words = crate::timestamps::align_words(
        &text,
        &flatten_chunk_words(&chunks),
        wav.samples * 1000 / SR as u64,
    );
    if !record_history {
        let duration_ms = wav.samples * 1000 / SR as u64;
        drop(wav);
        return Ok(FileJobOutcome {
            history: None,
            cancelled: false,
            duration_ms,
            text,
            words: aligned_words,
            txt_path: None,
        });
    }
    let (path, samples) = wav.finish()?;
    let duration_ms = samples * 1000 / SR as u64;
    let aligned_words =
        crate::timestamps::align_words(&text, &flatten_chunk_words(&chunks), duration_ms);
    let mut tags = Vec::new();
    if decode_errors > 0 {
        // Do not present a transcript with skipped audio as complete.
        log::warn!("file transcription: skipped {decode_errors} undecodable packets");
        tags.push("decode-warning".to_string());
        let _ = app.emit("file-transcribe-warning", decode_errors);
    }
    if decoder_loops > 0 {
        // Same rule: a transcript with a dropped chunk is not complete
        // (#430).
        log::warn!("file transcription: dropped {decoder_loops} chunk(s) stuck in a decoder repetition loop");
        tags.push("decode-warning".to_string());
        let _ = app.emit("file-transcribe-warning", decoder_loops);
    }
    let recorded_model = match model_label {
        Some(label) if !label.trim().is_empty() => label.to_string(),
        _ => model_name(app),
    };
    // Experimental file diarization (#402): only when the user enabled it and
    // the model component is installed; failures keep the plain transcript.
    let diarization_enabled =
        source == "file" && crate::settings::load(app).diarize_files.unwrap_or(false);
    let diarization_too_long =
        diarization_enabled && !chunks.is_empty() && !within_diarize_limit(samples);
    let diarized = if diarization_enabled && !cancelled {
        let segments = diarize_file(&path, &chunks, samples, cancel);
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            cancelled = true;
            None
        } else {
            segments
        }
    } else {
        None
    };
    cancelled = finalize_cancellation(cancelled, cancel, commit_gate);
    let status = if cancelled { "cancelled" } else { "done" };
    if diarization_too_long && !cancelled {
        // The History warning alone is a raw code in the row: the user also
        // hears about the skipped speaker labels right away (#429).
        let msg = crate::overlay::localized_message(
            app,
            "Файл длиннее 60 минут — расшифрован без разметки говорящих",
            "The file is longer than 60 minutes — transcribed without speaker labels",
        );
        crate::notices::publish(
            app,
            "file.diarization_skipped_long",
            "info",
            &msg,
            serde_json::json!({ "limit_minutes": 60 }),
            12_000,
        );
    }
    // History off: the user does not want transcripts kept, files included
    // (#689). The temporary WAV has no owner then and is removed.
    let history = if file_transcript_goes_to_history(&crate::settings::load(app)) {
        Some(
            match crate::history::record_from_wav_with(
                app,
                &path,
                duration_ms,
                &text,
                source,
                &recorded_model,
                &tags,
                original_filename,
                if source == "file" { Some(status) } else { None },
            ) {
                Ok(mut entry) => {
                    if !aligned_words.is_empty() {
                        if let Err(error) =
                            crate::history::set_words(app, &entry.id, &aligned_words)
                        {
                            log::warn!("file transcription: word timings not stored: {error}");
                        } else {
                            entry.words = Some(aligned_words.clone());
                        }
                    }
                    if diarization_too_long {
                        let warning = "diarization_skipped_long: files longer than 60 minutes are transcribed without speaker labels".to_string();
                        if let Err(error) = crate::history::add_warning(app, &entry.id, &warning) {
                            log::warn!("diarization: warning not stored: {error}");
                        } else {
                            entry.warnings.push(warning);
                        }
                    }
                    if decoder_loops > 0 {
                        let warning = format!("decoder_loop_discarded: {decoder_loops}");
                        if let Err(error) = crate::history::add_warning(app, &entry.id, &warning) {
                            log::warn!("file transcription: warning not stored: {error}");
                        } else {
                            entry.warnings.push(warning);
                        }
                    }
                    if let Some(segments) = diarized {
                        if let Err(error) =
                            crate::history::set_meeting_data(app, &entry.id, &segments, None)
                        {
                            log::warn!("diarization: could not store segments: {error}");
                        } else {
                            entry.segments = Some(segments);
                            // Let an open History view pick the speaker rows up as
                            // soon as the file job commits.
                            let _ = app.emit("history-updated", ());
                        }
                    }
                    entry
                }
                Err(error) => {
                    let _ = std::fs::remove_file(&path);
                    return Err(FileError::other(error));
                }
            },
        )
    } else {
        log::info!("file transcription: history saving is turned off, not recorded");
        let _ = std::fs::remove_file(&path);
        None
    };
    Ok(FileJobOutcome {
        history,
        cancelled,
        duration_ms,
        text,
        words: aligned_words,
        txt_path: None,
    })
}

/// Whether a finished file transcript is stored in History: the same master
/// switch dictation obeys (#488, #689).
fn file_transcript_goes_to_history(settings: &crate::settings::Settings) -> bool {
    settings.save_history_enabled()
}

#[cfg(test)]
mod history_switch_tests {
    use super::file_transcript_goes_to_history;

    #[test]
    fn file_transcripts_obey_the_history_switch() {
        // #689: with history saving off a transcribed file leaves no record.
        let mut off = crate::settings::Settings::default();
        off.save_history = Some(false);
        assert!(!file_transcript_goes_to_history(&off));
        let mut on = crate::settings::Settings::default();
        on.save_history = Some(true);
        assert!(file_transcript_goes_to_history(&on));
        // Unset means the default: saving on.
        assert!(file_transcript_goes_to_history(
            &crate::settings::Settings::default()
        ));
    }
}

/// Sidecar txt and clipboard delivery for a finished file job (#399). Both
/// steps are optional in the settings; failures warn and never fail the job.
fn deliver_file_text(
    app: &tauri::AppHandle,
    original: &Path,
    original_filename: &str,
    text: &str,
) -> Option<String> {
    let prefs = crate::settings::load(app);
    let mut txt_path = None;
    if prefs.file_save_txt.unwrap_or(true) {
        match crate::file_txt::write_sidecar(original.parent(), original_filename, text) {
            Ok(path) => txt_path = Some(path.display().to_string()),
            Err(error) => {
                // A read-only folder or a moved source must warn the user, not
                // fail the finished transcript (#399).
                log::warn!("file transcription: sidecar write failed: {error}");
                crate::notices::publish(
                    app,
                    "file.sidecar_failed",
                    "warn",
                    "The transcript could not be saved next to the source file.",
                    serde_json::json!({ "reason": error }),
                    0,
                );
            }
        }
    }
    if prefs.file_copy_text.unwrap_or(true) {
        if let Err(error) = crate::paste::copy_to_clipboard(text) {
            log::warn!("file transcription: clipboard copy failed: {error}");
        }
    }
    txt_path
}

/// Run one queued file. The callback reports decoded and total duration in
/// milliseconds; cancellation is only observed between chunks.
pub fn transcribe_job(
    app: &tauri::AppHandle,
    path: &Path,
    original_filename: &str,
    cancel: &AtomicBool,
    commit_gate: &AtomicU8,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<FileJobOutcome, FileError> {
    validate_audio_path(path)?;
    // A file job owns the worker like a live dictation: a History model
    // swap must fail (not race) while chunks are being sent.
    let manager = app.state::<crate::engine_manager::EngineManager>();
    let _worker = manager.hold_worker_shared();
    let mss = media_source(path)?;
    let mut outcome = transcribe_stream(
        app,
        path.extension().and_then(|e| e.to_str()),
        mss,
        Some(original_filename),
        Some(cancel),
        Some(progress),
        true,
        "file",
        true,
        None,
        None,
        None,
        None,
        Some(commit_gate),
    )?;
    if !outcome.cancelled && !outcome.text.is_empty() {
        outcome.txt_path = deliver_file_text(app, path, original_filename, &outcome.text);
    }
    Ok(outcome)
}

/// Open a file as a seekable source. Seekability is required for MP4/M4A/MOV
/// files whose moov atom sits at the end (#485).
fn media_source(path: &Path) -> Result<MediaSourceStream<'_>, FileError> {
    let file = std::fs::File::open(path).map_err(|e| FileError::other(e.to_string()))?;
    Ok(MediaSourceStream::new(Box::new(file), Default::default()))
}

#[tauri::command]
pub async fn transcribe_file(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
) -> Result<crate::history::HistoryEntry, String> {
    crate::require_desktop(&window)?;
    crate::mode_setup::prepare(&app, "file_transcription")?;
    if !crate::settings::load(&app)
        .file_transcription_enabled
        .unwrap_or(true)
    {
        return Err("file transcription is disabled in Labs".into());
    }
    let p = std::path::PathBuf::from(path);
    validate_audio_path(&p)?;
    let original_filename = p
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| p.to_string_lossy().to_string());
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let manager = handle.state::<crate::engine_manager::EngineManager>();
        let _worker = manager.hold_worker_shared();
        let mss = media_source(&p)?;
        let mut outcome = transcribe_stream(
            &handle,
            p.extension().and_then(|e| e.to_str()),
            mss,
            Some(&original_filename),
            None,
            None,
            false,
            "file",
            true,
            None,
            None,
            None,
            None,
            None,
        )?;
        if !outcome.cancelled && !outcome.text.is_empty() {
            outcome.txt_path = deliver_file_text(&handle, &p, &original_filename, &outcome.text);
        }
        outcome
            .history
            .ok_or_else(|| "empty transcript".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Recognise one word-wizard take (#393). Same worker and decoder as file
/// transcription, but nothing is written to history and no cleanup, paste or
/// translation runs: the wizard only needs the raw words the model heard.
#[tauri::command(rename_all = "snake_case")]
pub async fn wizard_transcribe_take(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
) -> Result<String, String> {
    crate::require_studio(&window)?;
    let p = std::path::PathBuf::from(path);
    validate_audio_path(&p)?;
    let original_filename = p
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| p.to_string_lossy().to_string());
    let handle = app.clone();
    let take_path = p.clone();
    let cleanup_handle = app.clone();
    let joined = tauri::async_runtime::spawn_blocking(move || {
        crate::mode_setup::prepare(&handle, "dictation")?;
        let manager = handle.state::<crate::engine_manager::EngineManager>();
        let _worker = manager.hold_worker_shared();
        // The wizard can run long after the last dictation; after an idle
        // unload the worker holds no model and every take would fail.
        crate::engine_manager::ensure_active_model(&handle, &manager)?;
        let mss = media_source(&p)?;
        transcribe_stream(
            &handle,
            p.extension().and_then(|ext| ext.to_str()),
            mss,
            Some(&original_filename),
            None,
            None,
            false,
            "wizard",
            false,
            None,
            None,
            None,
            None,
            None,
        )
        .map(|outcome| outcome.text.trim().to_string())
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string());
    // The take is a private recording of the user: it lives only until the
    // wizard has the recognised words, whether or not recognition succeeded.
    remove_wizard_take(&cleanup_handle, &take_path);
    joined?
}

/// Delete a take only when it really lives in the wizard's own directory:
/// the path comes from the WebView and must not be able to remove anything
/// else (a history recording, a user's audio file).
fn remove_wizard_take(app: &tauri::AppHandle, path: &Path) {
    let Ok(dir) = app
        .path()
        .app_data_dir()
        .map(|dir| dir.join("wizard-takes"))
    else {
        return;
    };
    let (Ok(dir), Ok(target)) = (dir.canonicalize(), path.canonicalize()) else {
        return;
    };
    if target.starts_with(&dir) {
        let _ = std::fs::remove_file(&target);
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn transcribe_file_bytes(
    app: tauri::AppHandle,
    window: tauri::Window,
    filename: String,
    bytes: Vec<u8>,
) -> Result<crate::history::HistoryEntry, String> {
    crate::require_studio(&window)?;
    if !crate::settings::load(&app)
        .file_transcription_enabled
        .unwrap_or(true)
    {
        return Err("file transcription is disabled in Labs".into());
    }
    if bytes.is_empty() || bytes.len() > 512 * 1024 * 1024 {
        return Err("audio payload is empty or too large".into());
    }
    let ext = Path::new(&filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    if !ext.as_deref().map(is_supported_extension).unwrap_or(false) {
        return Err("unsupported audio file extension".into());
    }
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let manager = handle.state::<crate::engine_manager::EngineManager>();
        let _worker = manager.hold_worker_shared();
        let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
        transcribe_stream(
            &handle,
            ext.as_deref(),
            mss,
            Some(&filename),
            None,
            None,
            false,
            "file",
            true,
            None,
            None,
            None,
            None,
            None,
        )?
        .history
        .ok_or_else(|| "empty transcript".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

struct ApiRestoreGuard<'a> {
    app: &'a tauri::AppHandle,
    manager: &'a crate::engine_manager::EngineManager,
    plan: Option<crate::engine_manager::RestorePlan>,
}

impl Drop for ApiRestoreGuard<'_> {
    fn drop(&mut self) {
        if let Some(plan) = self.plan.take() {
            crate::engine_manager::restore_worker(self.app, self.manager, &plan);
        }
    }
}

fn map_api_model_error(error: crate::models::ApiModelError) -> crate::openai_api::ApiError {
    use crate::models::ApiModelError;
    use crate::openai_api::ApiError;
    match error {
        ApiModelError::NoActive => ApiError::model_not_found(
            "No active speech model is selected in VoiceDeck; select or load a model first.",
        ),
        ApiModelError::NotInstalled { requested, detail } => {
            ApiError::model_not_found(format!("Model '{requested}' cannot be used: {detail}."))
        }
        ApiModelError::Unsupported { requested, reason } => {
            ApiError::unsupported_parameter(format!("Model '{requested}' {reason}."))
        }
        ApiModelError::Unknown {
            requested,
            available,
        } => {
            let installed = if available.is_empty() {
                "No local transcription models are installed.".to_string()
            } else {
                format!("Installed models: {}.", available.join(", "))
            };
            ApiError::model_not_found(format!("Unknown model '{requested}'. {installed}"))
        }
    }
}

fn map_api_engine_error(message: String) -> crate::openai_api::ApiError {
    use crate::openai_api::ApiError;
    let lower = message.to_ascii_lowercase();
    if lower.contains("prompt is not supported") || lower.contains("temperature is not supported") {
        ApiError::unsupported_parameter(message)
    } else if lower.contains("temperature must be between") {
        ApiError::bad_request(message)
    } else if lower.contains("no model") || lower.contains("worker") {
        ApiError::internal(message)
    } else {
        ApiError::transcription_failed(message)
    }
}

/// Map an input/decode error to the OpenAI-style 400 envelope (#485); engine
/// and storage errors keep their previous status mapping.
fn map_api_file_error(error: FileError) -> crate::openai_api::ApiError {
    use crate::openai_api::ApiError;
    match error.code {
        Some(code) => ApiError::new(
            code.http_status(),
            "Bad Request",
            "invalid_request_error",
            code.as_str(),
            error.message,
        ),
        None => map_api_engine_error(error.message),
    }
}

/// OpenAI-compatible loopback transcription: decode uploaded bytes through the
/// same streaming ASR path as file transcription. Unlike normal dictation it
/// honors the request model (temporarily, without changing the active model),
/// context prompt and decoding temperature. History is recorded with
/// source="api" only when requested.
pub fn transcribe_api_request(
    app: &tauri::AppHandle,
    request: crate::openai_api::AudioRequest,
    save_history: bool,
) -> Result<crate::openai_api::TranscriptionResult, crate::openai_api::ApiError> {
    let handle = app.clone();
    let manager = app.state::<crate::engine_manager::EngineManager>();
    let engine: &crate::engine_manager::EngineManager = &manager;
    let crate::openai_api::AudioRequest {
        filename,
        extension,
        bytes,
        model,
        language,
        prompt,
        temperature,
        response_format: _,
    } = request;
    let selection = crate::models::resolve_api_model(app, model.as_deref(), language.as_deref())
        .map_err(map_api_model_error)?;
    let actual_name = Path::new(&selection.path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| selection.label.clone());
    log::info!(
        "api transcribe: requested_model={:?} selected={} ({}) active={} language={:?} prompt_chars={} temperature={:?} save_history={save_history}",
        model,
        selection.label,
        actual_name,
        selection.active,
        language,
        prompt
            .as_deref()
            .map(|value| value.chars().count())
            .unwrap_or(0),
        temperature,
    );
    let filename = filename.unwrap_or_else(|| format!("audio.{extension}"));
    let requested_temperature = temperature.unwrap_or(0.0);
    let run = |bytes: Vec<u8>| -> Result<FileJobOutcome, crate::openai_api::ApiError> {
        if prompt.is_some() || requested_temperature > 0.0 {
            let (supports_prompt, supports_temperature) =
                crate::engine_manager::model_features(engine).map_err(map_api_engine_error)?;
            if prompt.is_some() && !supports_prompt {
                return Err(crate::openai_api::ApiError::unsupported_parameter(format!(
                    "prompt is not supported by model '{actual_name}'."
                )));
            }
            if requested_temperature > 0.0 && !supports_temperature {
                return Err(crate::openai_api::ApiError::unsupported_parameter(format!(
                    "temperature is not supported by model '{actual_name}'."
                )));
            }
        }
        let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
        transcribe_stream(
            &handle,
            Some(extension.as_str()),
            mss,
            Some(&filename),
            None,
            None,
            false,
            "api",
            save_history,
            language.as_deref(),
            prompt.as_deref(),
            temperature,
            Some(&actual_name),
            None,
        )
        .map_err(map_api_file_error)
    };
    let outcome = if selection.active {
        let _worker = engine.hold_worker_shared();
        crate::engine_manager::ensure_model(app, engine, selection.path.clone())
            .map_err(map_api_engine_error)?;
        run(bytes)?
    } else {
        let _exclusive = engine.take_worker_exclusive().map_err(|_| {
            crate::openai_api::ApiError::busy(
                "A dictation or model change is in progress; retry shortly.",
            )
        })?;
        let plan = crate::engine_manager::restore_plan(engine);
        let _restore = ApiRestoreGuard {
            app,
            manager: engine,
            plan: Some(plan),
        };
        crate::engine_manager::ensure_model(app, engine, selection.path.clone())
            .map_err(map_api_engine_error)?;
        run(bytes)?
    };
    Ok(crate::openai_api::TranscriptionResult {
        text: outcome.text,
        duration_ms: outcome.duration_ms,
        language,
        model: actual_name,
        temperature: requested_temperature,
        words: outcome.words,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        attribute_speakers, is_supported_extension, map_api_file_error, media_source,
        pick_diarizer, probe_stream, validate_audio_path, validate_decoded_audio, FileError,
        FileErrorCode, ProbedStream, RawChunk, SR,
    };
    use std::io::Cursor;
    use std::path::{Path, PathBuf};
    use symphonia::core::io::MediaSource;
    use symphonia::core::io::MediaSourceStream;

    fn fixture_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/file-audio")
    }

    /// Decode a probed stream the same way file transcription does and
    /// return the resampled 16 kHz duration in milliseconds.
    fn decode_duration_ms(mut stream: ProbedStream<'_>) -> Result<u64, FileError> {
        use symphonia::core::errors::Error;
        let mut resampler = vd_core::audio::resample::Resampler::new(stream.sample_rate, SR as u32);
        let mut samples = 0usize;
        loop {
            let packet = match stream.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => break,
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(FileError::coded(FileErrorCode::DecodeFailed, e.to_string())),
            };
            if packet.track_id != stream.track_id {
                continue;
            }
            let decoded = stream.decoder.decode(&packet).map_err(|e| {
                FileError::coded(FileErrorCode::DecodeFailed, format!("decode: {e}"))
            })?;
            let mut interleaved: Vec<f32> = Vec::new();
            decoded.copy_to_vec_interleaved(&mut interleaved);
            let channels = decoded.spec().channels().count().max(1);
            let mut mono: Vec<f32> = Vec::with_capacity(interleaved.len() / channels);
            for frame in interleaved.chunks(channels) {
                mono.push(frame.iter().sum::<f32>() / channels as f32);
            }
            let mut out = Vec::new();
            resampler.process(&mono, &mut out);
            samples += out.len();
        }
        Ok(samples as u64 * 1000 / SR as u64)
    }

    fn turn(t0_ms: i64, t1_ms: i64, speaker_id: i32) -> transcribe_cpp::SpeakerSegment {
        let mut turn = transcribe_cpp::SpeakerSegment::default();
        turn.t0_ms = t0_ms;
        turn.t1_ms = t1_ms;
        turn.speaker_id = speaker_id;
        turn
    }

    fn chunk(start_ms: u64, end_ms: u64, text: &str) -> RawChunk {
        RawChunk {
            start_ms,
            end_ms,
            text: text.to_string(),
            words: Vec::new(),
        }
    }

    #[test]
    fn attributes_chunks_by_overlap_and_merges_one_speaker_runs() {
        let chunks = vec![
            chunk(0, 2_000, "раз два"),
            chunk(1_800, 3_500, "три"),
            chunk(4_000, 6_000, "четыре"),
            chunk(7_000, 8_000, "пять"),
        ];
        let turns = vec![
            turn(0, 3_800, 1),
            turn(3_900, 6_500, 2),
            turn(6_800, 9_000, 1),
        ];
        let segments = attribute_speakers(&chunks, &turns).expect("segments");
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0].speaker, "speaker_1");
        assert_eq!(segments[0].start_ms, 0);
        assert_eq!(segments[0].end_ms, 3_500);
        assert_eq!(segments[0].text, "раз два три");
        assert_eq!(segments[1].speaker, "speaker_2");
        assert_eq!(segments[1].text, "четыре");
        assert_eq!(segments[2].speaker, "speaker_1");
        assert_eq!(segments[2].text, "пять");
    }

    #[test]
    fn a_chunk_without_overlap_uses_the_nearest_turn() {
        let chunks = vec![chunk(9_000, 9_500, "эхо")];
        let turns = vec![turn(0, 2_000, 1), turn(5_000, 8_000, 2)];
        let segments = attribute_speakers(&chunks, &turns).expect("segments");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].speaker, "speaker_2");
    }

    #[test]
    fn nemotron_diarizer_is_preferred_when_both_components_are_installed() {
        let nemotron = PathBuf::from("nemotron.gguf");
        let sortformer = PathBuf::from("sortformer.gguf");
        let (path, family) =
            pick_diarizer(Some(nemotron.clone()), Some(sortformer.clone())).expect("pick");
        assert_eq!(path, nemotron);
        assert!(matches!(
            family,
            transcribe_cpp::DiarizeExtension::Nemotron3Diar(_)
        ));
        let (path, family) = pick_diarizer(None, Some(sortformer.clone())).expect("fallback");
        assert_eq!(path, sortformer);
        assert!(matches!(
            family,
            transcribe_cpp::DiarizeExtension::Sortformer(_)
        ));
        assert!(pick_diarizer(None, None).is_none());
    }

    #[test]
    fn no_speaker_turns_or_chunks_fall_back_to_none() {
        let chunks = vec![chunk(0, 1_000, "текст")];
        assert!(attribute_speakers(&chunks, &[]).is_none());
        assert!(attribute_speakers(&[], &[turn(0, 2_000, 1)]).is_none());
        // Speaker id 0 means "no attribution" in transcribe.cpp.
        assert!(attribute_speakers(&chunks, &[turn(0, 2_000, 0)]).is_none());
    }

    #[test]
    fn extensions_are_case_insensitive_and_limited() {
        assert!(is_supported_extension("WAV"));
        assert!(is_supported_extension("m4a"));
        assert!(is_supported_extension("MP4"));
        assert!(is_supported_extension("MOV"));
        assert!(!is_supported_extension("txt"));
        assert!(!is_supported_extension(""));
    }

    #[test]
    fn seekable_file_sources_decode_moov_at_end_containers_to_full_length() {
        let dir = fixture_dir();
        let reference_path = dir.join("reference.wav");
        let reference_source = media_source(&reference_path).expect("wav source");
        assert!(reference_source.is_seekable());
        let reference =
            decode_duration_ms(probe_stream(reference_source, Some("wav")).expect("wav probe"))
                .expect("wav decode");
        assert!(
            (1_100..=1_350).contains(&reference),
            "reference WAV decoded to {reference} ms"
        );
        for (name, ext) in [
            ("moov_end.m4a", "m4a"),
            ("moov_end.mp4", "mp4"),
            ("moov_end.mov", "mov"),
        ] {
            let path = dir.join(name);
            let mss = media_source(&path).expect("file source");
            assert!(mss.is_seekable(), "{name} must use a seekable source");
            let probed = probe_stream(mss, Some(ext)).expect(name);
            let decoded_ms = decode_duration_ms(probed).expect(name);
            assert!(
                decoded_ms >= reference.saturating_sub(120) && decoded_ms <= reference + 180,
                "{name} decoded to {decoded_ms} ms vs {reference} ms WAV"
            );
        }
    }

    #[test]
    fn video_only_mp4_reports_no_audio_stream() {
        let path = fixture_dir().join("video_only.mp4");
        let mss = media_source(&path).expect("source");
        let error = probe_stream(mss, Some("mp4"))
            .err()
            .expect("video-only file must fail");
        assert_eq!(error.code, Some(FileErrorCode::NoAudioStream));
        assert_eq!(error.code_str(), Some("no_audio_stream"));
        assert_eq!(
            error.to_string(),
            "no_audio_stream: no audio stream found in the file"
        );
    }

    #[test]
    fn truncated_container_reports_a_stable_error_code() {
        let bytes = std::fs::read(fixture_dir().join("moov_end.m4a")).expect("fixture");
        let cut = bytes[..bytes.len() / 2].to_vec();
        let mss = MediaSourceStream::new(Box::new(Cursor::new(cut)), Default::default());
        let error = probe_stream(mss, Some("m4a"))
            .err()
            .expect("truncated container must fail");
        assert!(
            matches!(
                error.code,
                Some(FileErrorCode::DecodeFailed) | Some(FileErrorCode::UnsupportedContainer)
            ),
            "unexpected code {:?}: {error}",
            error.code
        );
        assert!(!error.message.is_empty());
    }

    #[test]
    fn empty_or_silent_audio_maps_to_empty_audio() {
        let short = validate_decoded_audio(199, "hello", false).unwrap_err();
        assert_eq!(short.code, Some(FileErrorCode::EmptyAudio));
        let silent = validate_decoded_audio(1_000, "   ", false).unwrap_err();
        assert_eq!(silent.code, Some(FileErrorCode::EmptyAudio));
        assert!(validate_decoded_audio(200, "hello", false).is_ok());
        // Cancellation is not an error, even with no decoded audio yet.
        assert!(validate_decoded_audio(0, "", true).is_ok());
    }

    #[test]
    fn decode_error_codes_map_to_openai_400_envelopes() {
        for code in [
            FileErrorCode::NoAudioStream,
            FileErrorCode::DecodeFailed,
            FileErrorCode::EmptyAudio,
            FileErrorCode::UnsupportedContainer,
        ] {
            let api = map_api_file_error(FileError::coded(code, format!("bad {}", code.as_str())));
            assert_eq!(api.status, 400);
            assert_eq!(api.status, code.http_status());
            let envelope: serde_json::Value =
                serde_json::from_str(&api.json()).expect("openai error json");
            assert_eq!(envelope["error"]["type"], "invalid_request_error");
            assert_eq!(envelope["error"]["code"], code.as_str());
            assert!(envelope["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .contains("bad"));
        }
        let engine = map_api_file_error(FileError::other("worker unavailable"));
        assert_eq!(engine.status, 500);
        assert_eq!(engine.code, "internal_error");
    }

    #[test]
    fn validation_rejects_missing_empty_and_unknown_files() {
        let dir = std::env::temp_dir().join(format!(
            "vd-file-validate-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        assert!(validate_audio_path(&dir.join("missing.wav")).is_err());
        let empty = dir.join("empty.wav");
        std::fs::File::create(&empty).expect("empty");
        assert!(validate_audio_path(&empty).is_err());
        let text = dir.join("notes.txt");
        std::fs::write(&text, b"hello").expect("text");
        assert!(validate_audio_path(&text).is_err());
        let valid = dir.join("voice.WAV");
        std::fs::write(&valid, [0u8; 64]).expect("valid");
        assert!(validate_audio_path(&valid).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duration_limit_allows_three_hour_lectures() {
        assert!(super::within_duration_limit(2 * 60 * 60 * 1000));
        assert!(super::within_duration_limit(3 * 60 * 60 * 1000));
        assert!(!super::within_duration_limit(3 * 60 * 60 * 1000 + 1));
        assert!(!super::within_duration_limit(4 * 60 * 60 * 1000));
    }

    #[test]
    fn diarize_limit_is_judged_by_the_reported_sample_count() {
        // 60 minutes of 16 kHz mono fits; one sample more and a two-hour file do not.
        assert!(super::within_diarize_limit(3600 * 16_000));
        assert!(!super::within_diarize_limit(3600 * 16_000 + 1));
        assert!(!super::within_diarize_limit(2 * 3600 * 16_000));
        assert!(!super::within_diarize_limit(0));
    }

    #[test]
    fn an_over_long_file_gets_a_notice_and_a_history_warning() {
        // #429: speaker labels skipped on a >60 min file are visible to the
        // user (notice) and recorded as a History warning.
        let src = include_str!("file_transcribe.rs");
        let notice = src
            .find("\"file.diarization_skipped_long\"")
            .expect("notice code");
        let warning = src
            .find("diarization_skipped_long: files longer than 60 minutes")
            .expect("history warning");
        assert!(
            notice < warning,
            "the notice comes before the History write"
        );
        assert!(src.contains("if diarization_too_long {"));
    }

    #[test]
    fn cancellation_after_diarization_and_commit_gate_are_respected() {
        use crate::file_queue::{GATE_CANCELLING, GATE_COMMITTING, GATE_RUNNING};
        use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

        assert!(super::finalize_cancellation(true, None, None));
        let cancel = AtomicBool::new(true);
        let gate = AtomicU8::new(GATE_RUNNING);
        assert!(super::finalize_cancellation(
            false,
            Some(&cancel),
            Some(&gate)
        ));
        assert_eq!(gate.load(Ordering::Acquire), GATE_RUNNING);

        let cancel = AtomicBool::new(false);
        let gate = AtomicU8::new(GATE_CANCELLING);
        assert!(super::finalize_cancellation(
            false,
            Some(&cancel),
            Some(&gate)
        ));

        let cancel = AtomicBool::new(false);
        let gate = AtomicU8::new(GATE_RUNNING);
        assert!(!super::finalize_cancellation(
            false,
            Some(&cancel),
            Some(&gate)
        ));
        assert_eq!(gate.load(Ordering::Acquire), GATE_COMMITTING);
    }
}
