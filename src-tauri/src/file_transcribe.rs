//! Audio-file transcription (#29): decode with symphonia, mix to mono,
//! resample to 16 kHz and transcribe in VAD-aware chunks while the long-form
//! file is still being decoded (#142). Only one chunk (plus overlap) is kept
//! in RAM; the history WAV is streamed to disk.

use std::io::{Cursor, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use tauri::{Emitter, Manager};

const SR: usize = 16_000;
/// Process once the buffer exceeds the chunk target plus the forward window.
const MAX_BUFFER: usize = 21 * SR;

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
fn drain_chunks(
    app: &tauri::AppHandle,
    pending: &mut Vec<f32>,
    text: &mut String,
    overlap: u32,
    vad: &mut Option<transcribe_cpp::VadSession>,
    eof: bool,
) -> Result<(), String> {
    let mgr = app.state::<crate::engine_manager::EngineManager>();
    while eof || pending.len() > MAX_BUFFER {
        if pending.is_empty() {
            break;
        }
        let ranges = vad_ranges(vad, pending);
        let plan = crate::chunking::split_chunks(pending, overlap, ranges.as_deref());
        let Some((a, b)) = plan.first().copied() else {
            break;
        };
        let part = crate::engine_manager::transcribe_chunk_only(&mgr, &pending[a..b])?;
        if !part.trim().is_empty() {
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
        if plan.len() <= 1 {
            break;
        }
    }
    Ok(())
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
fn transcribe_stream(
    app: &tauri::AppHandle,
    ext: Option<&str>,
    mss: MediaSourceStream,
) -> Result<crate::history::HistoryEntry, String> {
    let mut hint = Hint::new();
    if let Some(ext) = ext {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| e.to_string())?;
    let track = format
        .default_track(symphonia::core::formats::TrackType::Audio)
        .ok_or("no audio track")?;
    let track_id = track.id;
    let codec_params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or("no codec parameters for the audio track")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(codec_params, &AudioDecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let initial_rate = codec_params.sample_rate.unwrap_or(16_000);
    if !(4_000..=192_000).contains(&initial_rate) {
        return Err(format!(
            "unsupported sample rate {initial_rate} Hz (expected 4000..192000)"
        ));
    }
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
    let mut decode_errors = 0u32;
    loop {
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
                return Err("decoder reset required; unsupported stream".into());
            }
            Err(e) => return Err(format!("format read: {e}")),
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(symphonia::core::errors::Error::DecodeError(msg)) => {
                decode_errors += 1;
                if decode_errors > 8 {
                    return Err(format!("too many decode errors: {msg}"));
                }
                continue;
            }
            Err(e) => return Err(format!("decode: {e}")),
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
        drain_chunks(app, &mut pending, &mut text, overlap, &mut vad, false)?;
    }
    drain_chunks(app, &mut pending, &mut text, overlap, &mut vad, true)?;
    if text.trim().is_empty() {
        return Err("empty transcript".into());
    }
    let (path, samples) = wav.finish()?;
    let duration_ms = samples * 1000 / SR as u64;
    let mut tags = Vec::new();
    if decode_errors > 0 {
        // Do not present a transcript with skipped audio as complete.
        log::warn!("file transcription: skipped {decode_errors} undecodable packets");
        tags.push("decode-warning".to_string());
        let _ = app.emit("file-transcribe-warning", decode_errors);
    }
    crate::history::record_from_wav(
        app,
        &path,
        duration_ms,
        &text,
        "file",
        &model_name(app),
        &tags,
    )
}

fn media_source(path: &Path) -> Result<MediaSourceStream<'_>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    Ok(MediaSourceStream::new(Box::new(file), Default::default()))
}

#[tauri::command]
pub async fn transcribe_file(
    app: tauri::AppHandle,
    window: tauri::Window,
    path: String,
) -> Result<crate::history::HistoryEntry, String> {
    crate::require_desktop(&window)?;
    let p = std::path::PathBuf::from(path);
    if !p.is_file() {
        return Err("file not found".into());
    }
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "wav"
            | "mp3"
            | "m4a"
            | "flac"
            | "ogg"
            | "opus"
            | "webm"
            | "mp4"
            | "aac"
            | "wma"
            | "aiff"
            | "aif"
            | "caf"
            | "mkv"
    ) {
        return Err("unsupported audio file extension".into());
    }
    let size = std::fs::metadata(&p).map_err(|e| e.to_string())?.len();
    if size == 0 || size > 2 * 1024 * 1024 * 1024 {
        return Err("audio file is empty or too large".into());
    }
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mss = media_source(&p)?;
        transcribe_stream(&handle, p.extension().and_then(|e| e.to_str()), mss)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command(rename_all = "snake_case")]
pub async fn transcribe_file_bytes(
    app: tauri::AppHandle,
    window: tauri::Window,
    filename: String,
    bytes: Vec<u8>,
) -> Result<crate::history::HistoryEntry, String> {
    crate::require_studio(&window)?;
    if bytes.is_empty() || bytes.len() > 512 * 1024 * 1024 {
        return Err("audio payload is empty or too large".into());
    }
    let ext = Path::new(&filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    if !matches!(
        ext.as_deref().unwrap_or_default(),
        "wav"
            | "mp3"
            | "m4a"
            | "flac"
            | "ogg"
            | "opus"
            | "webm"
            | "mp4"
            | "aac"
            | "wma"
            | "aiff"
            | "aif"
            | "caf"
            | "mkv"
    ) {
        return Err("unsupported audio file extension".into());
    }
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
        transcribe_stream(&handle, ext.as_deref(), mss)
    })
    .await
    .map_err(|e| e.to_string())?
}
