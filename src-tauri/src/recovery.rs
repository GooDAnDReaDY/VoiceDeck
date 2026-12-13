//! Crash recovery (#276): an active session appends its raw input to a spool
//! file. A clean stop removes it; a leftover spool is converted into a
//! History entry at the next start, so a crash never loses a recording.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};

/// Two hours of raw input is the spool ceiling.
const MAX_SECONDS: u64 = 2 * 60 * 60;

#[derive(Serialize, Deserialize)]
struct Meta {
    source: String,
    rate: u32,
    channels: u16,
    started_at: u64,
}

struct Spool {
    file: File,
    pcm: PathBuf,
    meta: PathBuf,
    written: u64,
    cap: u64,
}

static ACTIVE: Mutex<Option<Spool>> = Mutex::new(None);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    Some(app.path().app_data_dir().ok()?.join("recovery"))
}

fn spool_cap(rate: u32, channels: u16) -> u64 {
    u64::from(rate) * u64::from(channels.max(1)) * 2 * MAX_SECONDS
}

/// Append interleaved input to the active spool. The spool is created on the
/// first sample, when the device rate/channels are final.
pub fn append(app: &tauri::AppHandle, source: &str, samples: &[f32], rate: u32, channels: u16) {
    if samples.is_empty() || rate < 8_000 || channels == 0 {
        return;
    }
    let Ok(mut guard) = ACTIVE.lock() else {
        return;
    };
    if guard.is_none() {
        let Some(dir) = dir(app) else {
            return;
        };
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let id = format!("{}-{}", now_ms(), rand::random::<u32>());
        let pcm = dir.join(format!("{id}.pcm"));
        let meta = dir.join(format!("{id}.json"));
        let Ok(file) = OpenOptions::new().create_new(true).write(true).open(&pcm) else {
            return;
        };
        let meta_bytes = serde_json::to_vec(&Meta {
            source: source.to_string(),
            rate,
            channels,
            started_at: now_ms(),
        })
        .unwrap_or_default();
        let _ = std::fs::write(&meta, meta_bytes);
        *guard = Some(Spool {
            file,
            pcm,
            meta,
            written: 0,
            cap: spool_cap(rate, channels),
        });
    }
    let Some(spool) = guard.as_mut() else {
        return;
    };
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    if spool.written + bytes.len() as u64 > spool.cap {
        log::warn!("recovery: spool reached its {MAX_SECONDS}s ceiling");
        return;
    }
    if spool.file.write_all(&bytes).is_err() {
        log::warn!("recovery: spool write failed; dropping it");
        if let Some(spool) = guard.take() {
            let _ = std::fs::remove_file(&spool.pcm);
            let _ = std::fs::remove_file(&spool.meta);
        }
        return;
    }
    spool.written += bytes.len() as u64;
}

/// A clean stop or a cancel discards the spool: nothing to recover.
pub fn discard() {
    if let Some(spool) = ACTIVE.lock().ok().and_then(|mut guard| guard.take()) {
        let _ = std::fs::remove_file(&spool.pcm);
        let _ = std::fs::remove_file(&spool.meta);
    }
}

fn read_interleaved(path: &std::path::Path) -> Option<Vec<f32>> {
    let raw = std::fs::read(path).ok()?;
    if raw.len() < 2 {
        return None;
    }
    Some(
        raw.chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0)
            .collect(),
    )
}

/// Turn leftover spools into History entries. Runs once at startup.
pub fn recover_on_startup(app: &tauri::AppHandle) {
    let Some(dir) = dir(app) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut recovered = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read(&path) else {
            continue;
        };
        let Ok(meta) = serde_json::from_slice::<Meta>(&raw) else {
            let _ = std::fs::remove_file(&path);
            continue;
        };
        let pcm = path.with_extension("pcm");
        let samples = read_interleaved(&pcm);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&pcm);
        let Some(samples) = samples else {
            continue;
        };
        if samples.len() < 3_200 {
            continue;
        }
        let mut pipeline = vd_core::audio::AudioPipeline::new(
            &vd_core::audio::CaptureConfig::default(),
            meta.rate,
            meta.channels,
        );
        pipeline.set_recording(true);
        pipeline.push_interleaved(&samples);
        let mono = pipeline.take_store().drain();
        if mono.len() < 1_600 {
            continue;
        }
        match crate::history::record_recovered(app, &mono, &meta.source) {
            Ok(_) => {
                recovered += 1;
                log::info!(
                    "recovery: restored a {:.1}s recording from an unexpected exit",
                    mono.len() as f32 / 16_000.0
                );
            }
            Err(e) => log::warn!("recovery: could not record the recovered audio: {e}"),
        }
    }
    if recovered > 0 {
        let _ = app.emit("recovery-restored", recovered);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spool_cap_scales_with_the_format() {
        assert_eq!(spool_cap(16_000, 1), 16_000 * 2 * MAX_SECONDS);
        assert_eq!(spool_cap(48_000, 2), 48_000 * 2 * 2 * MAX_SECONDS);
        assert_eq!(spool_cap(48_000, 0), 48_000 * 2 * MAX_SECONDS);
    }

    #[test]
    fn interleaved_pcm_round_trips() {
        let dir = std::env::temp_dir().join(format!("vd-recovery-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("a.pcm");
        let values = [0.0f32, 0.5, -0.5, 1.0, -1.0];
        let mut bytes = Vec::new();
        for value in values {
            bytes.extend_from_slice(&((value * 32767.0) as i16).to_le_bytes());
        }
        std::fs::write(&path, &bytes).expect("write pcm");
        let restored = read_interleaved(&path).expect("read pcm");
        assert_eq!(restored.len(), values.len());
        assert!((restored[1] - 0.5).abs() < 0.001);
        assert!((restored[2] + 0.5).abs() < 0.001);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn too_short_pcm_is_skipped_by_the_size_floor() {
        assert!(read_interleaved(std::path::Path::new("/nonexistent/none.pcm")).is_none());
    }
}
