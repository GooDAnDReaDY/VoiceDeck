//! Crash recovery (#276): an active session appends its raw input to a spool
//! file. A clean stop removes it; a leftover spool is converted into a
//! History entry at the next start, so a crash never loses a recording.
//!
//! The audio callback only converts samples and hands them to a bounded
//! channel: disk I/O happens on a writer thread, never inside the callback.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};

/// Two hours of raw input is the spool ceiling.
const MAX_SECONDS: u64 = 2 * 60 * 60;
/// Backpressure budget: 64 callbacks of a few hundred samples each.
const QUEUE_DEPTH: usize = 64;

#[derive(Serialize, Deserialize)]
struct Meta {
    source: String,
    rate: u32,
    channels: u16,
    started_at: u64,
}

enum Msg {
    Samples(Vec<i16>),
    Discard,
}

struct Active {
    tx: SyncSender<Msg>,
    handle: std::thread::JoinHandle<()>,
    full_logged: std::sync::atomic::AtomicBool,
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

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

fn spawn_writer(
    pcm: PathBuf,
    meta: PathBuf,
    meta_bytes: Vec<u8>,
    cap: u64,
) -> (SyncSender<Msg>, std::thread::JoinHandle<()>) {
    let (tx, rx) = sync_channel::<Msg>(QUEUE_DEPTH);
    let handle = std::thread::spawn(move || {
        // All disk I/O belongs to this thread: the caller runs in the audio
        // callback and must never wait on the filesystem.
        let created = (|| -> std::io::Result<File> {
            if let Some(parent) = pcm.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let file = OpenOptions::new().create_new(true).write(true).open(&pcm)?;
            std::fs::write(&meta, &meta_bytes)?;
            Ok(file)
        })();
        let mut file = match created {
            Ok(file) => file,
            Err(e) => {
                log::warn!("recovery: could not create the spool: {e}");
                let _ = std::fs::remove_file(&pcm);
                let _ = std::fs::remove_file(&meta);
                return;
            }
        };
        let mut written = 0u64;
        let mut capped = false;
        while let Ok(message) = rx.recv() {
            match message {
                Msg::Samples(samples) => {
                    if capped {
                        continue;
                    }
                    let mut bytes = Vec::with_capacity(samples.len() * 2);
                    for sample in samples {
                        bytes.extend_from_slice(&sample.to_le_bytes());
                    }
                    if written + bytes.len() as u64 > cap {
                        capped = true;
                        log::warn!("recovery: spool reached its {MAX_SECONDS}s ceiling");
                        continue;
                    }
                    if file.write_all(&bytes).is_err() {
                        log::warn!("recovery: spool write failed; dropping it");
                        let _ = std::fs::remove_file(&pcm);
                        let _ = std::fs::remove_file(&meta);
                        return;
                    }
                    written += bytes.len() as u64;
                }
                Msg::Discard => {
                    let _ = std::fs::remove_file(&pcm);
                    let _ = std::fs::remove_file(&meta);
                    return;
                }
            }
        }
    });
    (tx, handle)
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
        let id = format!("{}-{}", now_ms(), rand::random::<u32>());
        let pcm = dir.join(format!("{id}.pcm"));
        let meta = dir.join(format!("{id}.json"));
        let meta_bytes = serde_json::to_vec(&Meta {
            source: source.to_string(),
            rate,
            channels,
            started_at: now_ms(),
        })
        .unwrap_or_default();
        let (tx, handle) = spawn_writer(pcm, meta, meta_bytes, spool_cap(rate, channels));
        *guard = Some(Active {
            tx,
            handle,
            full_logged: std::sync::atomic::AtomicBool::new(false),
        });
        log::info!("recovery: spool created for {source} at {rate} Hz, {channels} ch");
    }
    let Some(active) = guard.as_ref() else {
        return;
    };
    let values: Vec<i16> = samples
        .iter()
        .map(|sample| (sample.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect();
    if active.tx.try_send(Msg::Samples(values)).is_err()
        && !active
            .full_logged
            .swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        log::warn!("recovery: writer queue is full; dropping samples");
    }
}

/// A clean stop or a cancel discards the spool: nothing to recover.
pub fn discard() {
    if let Some(active) = ACTIVE.lock().ok().and_then(|mut guard| guard.take()) {
        let _ = active.tx.send(Msg::Discard);
        drop(active.tx);
        let _ = active.handle.join();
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
mod writer_tests {
    use super::{spawn_writer, Msg};

    #[test]
    fn writer_creates_and_discards_the_spool_off_thread() {
        let dir = std::env::temp_dir().join(format!("vd-recovery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pcm = dir.join("a.pcm");
        let meta = dir.join("a.json");
        let (tx, handle) = spawn_writer(pcm.clone(), meta.clone(), b"{}".to_vec(), 1024);
        for _ in 0..200 {
            if meta.is_file() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(pcm.is_file());
        assert!(meta.is_file());
        tx.send(Msg::Samples(vec![1, 2, 3])).unwrap();
        tx.send(Msg::Discard).unwrap();
        drop(tx);
        handle.join().unwrap();
        assert!(!pcm.exists());
        assert!(!meta.exists());
        let _ = std::fs::remove_dir_all(&dir);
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
    fn missing_pcm_is_ignored() {
        assert!(read_interleaved(std::path::Path::new("/nonexistent/none.pcm")).is_none());
    }
}
