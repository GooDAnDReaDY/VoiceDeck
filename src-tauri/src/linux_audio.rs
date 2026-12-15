//! Linux ALSA capture backend.
//!
//! CPAL's ALSA device enumerator opens every PCM hint in both directions
//! before filtering, which prints ALSA dmix/dsnoop errors for unrelated
//! devices (issue #113) and repeatedly probes every PCM during startup and
//! capture fallback. This module lists PCM hints without opening them, opens
//! only the selected capture device directly through ALSA, and installs a
//! quiet ALSA error handler for genuine open failures.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use alsa::device_name::HintIter;
use alsa::pcm::{Access, Format, HwParams, PCM};
use alsa::{Direction, ValueOr};
use vd_core::audio::DeviceInfo;

extern "C" {
    fn vd_install_alsa_error_handler();
}

/// ALSA prints dmix/dsnoop and channel-map warnings directly to stderr.
/// Install our no-op handler once so library probing noise never pollutes
/// the user's console; real failures are reported through `Result`/logs.
pub(crate) fn silence_errors() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe { vd_install_alsa_error_handler() });
}

fn is_playback_only_name(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "dmix",
        "dsnoop",
        "surround",
        "front",
        "rear",
        "center",
        "lfe",
        "side",
        "iec958",
        "spdif",
        "hdmi",
        "modem",
        "phoneline",
    ];
    let lower = name.to_ascii_lowercase();
    PREFIXES.iter().any(|prefix| lower.starts_with(prefix))
}

fn hint_names(want_input: bool) -> Vec<String> {
    silence_errors();
    let mut out: Vec<String> = Vec::new();
    if let Ok(hints) = HintIter::new_str(None, "pcm") {
        for hint in hints {
            let Some(name) = hint.name else {
                continue;
            };
            if name == "null" {
                continue;
            }
            // A hint marked for the opposite direction cannot be opened for
            // capture/playback; skip it without calling snd_pcm_open.
            let wrong_direction = if want_input {
                matches!(hint.direction, Some(Direction::Playback))
            } else {
                matches!(hint.direction, Some(Direction::Capture))
            };
            if wrong_direction {
                continue;
            }
            if want_input && is_playback_only_name(&name) {
                continue;
            }
            if !out.iter().any(|existing| existing == &name) {
                out.push(name);
            }
        }
    }
    // "default" is ALSA's canonical default PCM; keep it first so the UI and
    // the setup check show the same device the rest of the app prefers.
    if let Some(pos) = out.iter().position(|name| name == "default") {
        let default = out.remove(pos);
        out.insert(0, default);
    } else {
        out.insert(0, "default".to_string());
    }
    out
}

pub(crate) fn input_names() -> Vec<String> {
    hint_names(true)
}

fn devices_for(want_input: bool) -> Vec<DeviceInfo> {
    hint_names(want_input)
        .into_iter()
        .map(|name| DeviceInfo {
            is_default: name == "default",
            name,
            max_channels: 0,
            default_rate: 0,
        })
        .collect()
}

pub(crate) fn input_devices() -> Vec<DeviceInfo> {
    devices_for(true)
}

pub(crate) fn output_devices() -> Vec<DeviceInfo> {
    devices_for(false)
}

#[derive(Clone, Copy, Debug)]
enum CaptureFormat {
    F32,
    I16,
}

/// An opened and configured capture device, ready to start its reader thread.
pub(crate) struct PreparedCapture {
    pcm: PCM,
    format: CaptureFormat,
    rate: u32,
    channels: u16,
    name: String,
}

impl PreparedCapture {
    pub(crate) fn rate(&self) -> u32 {
        self.rate
    }

    pub(crate) fn channels(&self) -> u16 {
        self.channels
    }

    pub(crate) fn start(
        self,
        on_frames: impl Fn(&[f32]) + Send + 'static,
        on_error: impl Fn(String) + Send + 'static,
    ) -> Result<LinuxCapture, String> {
        self.pcm
            .start()
            .map_err(|e| format!("start capture device {}: {e}", self.name))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let name = self.name;
        let channels = self.channels as usize;
        let format = self.format;
        let pcm = self.pcm;
        let thread = std::thread::spawn(move || {
            let stop = stop_thread;
            match format {
                CaptureFormat::F32 => {
                    let io = match pcm.io_f32() {
                        Ok(io) => io,
                        Err(e) => {
                            on_error(format!("{name}: {e}"));
                            return;
                        }
                    };
                    let mut buf = vec![0f32; 1024 * channels.max(1)];
                    capture_loop(
                        &pcm, io, &mut buf, channels, &stop, &name, &on_frames, &on_error,
                    );
                }
                CaptureFormat::I16 => {
                    let io = match pcm.io_i16() {
                        Ok(io) => io,
                        Err(e) => {
                            on_error(format!("{name}: {e}"));
                            return;
                        }
                    };
                    let mut raw = vec![0i16; 1024 * channels.max(1)];
                    let mut converted = vec![0f32; 1024 * channels.max(1)];
                    loop {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        match io.readi(&mut raw) {
                            Ok(0) => std::thread::sleep(Duration::from_millis(2)),
                            Ok(frames) => {
                                let n = (frames * channels.max(1)).min(converted.len());
                                for (dst, src) in converted[..n].iter_mut().zip(raw[..n].iter()) {
                                    *dst = *src as f32 / 32768.0;
                                }
                                on_frames(&converted[..n]);
                            }
                            Err(e) => {
                                if !handle_capture_error(&pcm, &e, &name, &on_error) {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        });
        Ok(LinuxCapture {
            stop,
            thread: Some(thread),
        })
    }
}

/// Reads f32 frames from an opened ALSA capture device.
fn capture_loop(
    pcm: &PCM,
    io: alsa::pcm::IO<'_, f32>,
    buf: &mut [f32],
    channels: usize,
    stop: &Arc<AtomicBool>,
    name: &str,
    on_frames: &impl Fn(&[f32]),
    on_error: &impl Fn(String),
) {
    while !stop.load(Ordering::Relaxed) {
        match io.readi(buf) {
            Ok(0) => std::thread::sleep(Duration::from_millis(2)),
            Ok(frames) => on_frames(&buf[..(frames * channels).min(buf.len())]),
            Err(e) => {
                if !handle_capture_error(pcm, &e, name, on_error) {
                    break;
                }
            }
        }
    }
}

/// Returns true when the reader should keep running after this error.
fn handle_capture_error(
    pcm: &PCM,
    error: &alsa::Error,
    name: &str,
    on_error: &impl Fn(String),
) -> bool {
    match error.errno() {
        libc::EAGAIN => {
            std::thread::sleep(Duration::from_millis(3));
            true
        }
        libc::EPIPE | libc::ESTRPIPE => {
            log::debug!("ALSA input xrun on {name}: {error}; recovering");
            if pcm.prepare().is_err() || pcm.start().is_err() {
                on_error(format!("{name}: audio recovery failed"));
                false
            } else {
                true
            }
        }
        _ => {
            on_error(format!("{name}: {error}"));
            false
        }
    }
}

pub(crate) struct LinuxCapture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for LinuxCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) fn prepare_capture(name: &str) -> Result<PreparedCapture, String> {
    silence_errors();
    let pcm = PCM::new(name, Direction::Capture, true)
        .map_err(|e| format!("open capture device {name}: {e}"))?;
    let (format, rate, channels) = configure_capture(&pcm, name)?;
    pcm.prepare()
        .map_err(|e| format!("prepare capture device {name}: {e}"))?;
    Ok(PreparedCapture {
        pcm,
        format,
        rate,
        channels,
        name: name.to_string(),
    })
}

fn configure_capture(pcm: &PCM, name: &str) -> Result<(CaptureFormat, u32, u16), String> {
    let mut last = String::new();
    for (format, kind) in [
        (Format::float(), CaptureFormat::F32),
        (Format::s16(), CaptureFormat::I16),
    ] {
        for rate in [48_000u32, 44_100, 16_000, 32_000] {
            for channels in [1u32, 2] {
                let attempt = (|| -> alsa::Result<(u32, u32)> {
                    let hwp = HwParams::any(pcm)?;
                    hwp.set_access(Access::RWInterleaved)?;
                    hwp.set_format(format)?;
                    hwp.set_rate(rate, ValueOr::Nearest)?;
                    hwp.set_channels(channels)?;
                    pcm.hw_params(&hwp)?;
                    Ok((
                        hwp.get_rate().unwrap_or(rate),
                        hwp.get_channels().unwrap_or(channels),
                    ))
                })();
                match attempt {
                    Ok((actual_rate, actual_channels)) => {
                        return Ok((kind, actual_rate, actual_channels as u16));
                    }
                    Err(error) => {
                        last = format!("{kind:?} {rate}Hz {channels}ch: {error}");
                    }
                }
            }
        }
    }
    Err(format!("cannot configure capture device {name}: {last}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_only_hint_names_are_filtered() {
        assert!(is_playback_only_name("dmix:CARD=Generic,DEV=0"));
        assert!(is_playback_only_name("surround51:CARD=Generic,DEV=0"));
        assert!(!is_playback_only_name("default"));
        assert!(!is_playback_only_name("pulse"));
    }

    #[test]
    fn device_list_has_default_first() {
        let devices = input_devices();
        assert!(!devices.is_empty());
        assert_eq!(devices[0].name, "default");
        assert!(devices[0].is_default);
        assert!(devices.iter().filter(|d| d.is_default).count() == 1);
    }

    #[test]
    fn null_capture_delivers_frames_and_stops() {
        let prepared = match prepare_capture("null") {
            Ok(prepared) => prepared,
            Err(_) => return,
        };
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = Arc::clone(&count);
        let errors = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let failed = Arc::clone(&errors);
        let capture = prepared
            .start(
                move |samples| {
                    seen.fetch_add(samples.len(), Ordering::Relaxed);
                },
                move |_| {
                    failed.fetch_add(1, Ordering::Relaxed);
                },
            )
            .expect("null capture should start");
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while count.load(Ordering::Relaxed) < 1024 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(capture);
        assert!(count.load(Ordering::Relaxed) >= 1024);
        assert_eq!(errors.load(Ordering::Relaxed), 0);
    }
}
