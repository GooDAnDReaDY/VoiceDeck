//! Start/stop cue playback (#136).
//!
//! The cue honours three audio preferences: theme (`soft` chime or the OS
//! system beep), volume (0..100) and the selected output device. A generated
//! chime is played through cpal on a background thread so the hotkey handler
//! never blocks; if playback fails we fall back to the system beep.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub(crate) fn play(app: &tauri::AppHandle, start: bool) {
    let settings = crate::settings::load(app);
    // The master switch and zero volume both silence every cue, including the
    // system-beep fallback (#401: full audio feedback off).
    if !settings.audio_feedback.unwrap_or(false) {
        return;
    }
    let volume = settings.audio_feedback_volume.unwrap_or(60).min(100);
    if volume == 0 {
        return;
    }
    let theme = settings.audio_feedback_theme.as_deref().unwrap_or("soft");
    if theme == "system" && system_beep(start) {
        return;
    }
    let device = settings.output_device.clone();
    std::thread::spawn(move || {
        if let Err(e) = play_chime(device.as_deref(), start, volume) {
            log::warn!("audio cue unavailable: {e}");
            let _ = system_beep(start);
        }
    });
}

/// Two short notes: rising for start, falling for stop.
fn notes(start: bool, rate: u32, volume: u8) -> Vec<f32> {
    let seq: &[(f32, f32)] = if start {
        &[(880.0, 0.055), (1318.5, 0.085)]
    } else {
        &[(659.3, 0.065), (440.0, 0.085)]
    };
    let amp = volume as f32 / 100.0 * 0.35;
    let mut out = Vec::new();
    for (freq, secs) in seq {
        let total = (*secs * rate as f32) as usize;
        let attack = (0.004 * rate as f32) as usize;
        let release = (0.02 * rate as f32) as usize;
        for i in 0..total {
            let env = if i < attack {
                i as f32 / attack.max(1) as f32
            } else if i + release > total {
                (total - i) as f32 / release.max(1) as f32
            } else {
                1.0
            };
            let t = i as f32 / rate as f32;
            out.push((t * std::f32::consts::TAU * freq).sin() * env * amp);
        }
        // Short gap between notes so they read as two distinct beats.
        out.extend(std::iter::repeat_n(0.0, (0.015 * rate as f32) as usize));
    }
    out
}

fn play_chime(device_name: Option<&str>, start: bool, volume: u8) -> Result<(), String> {
    let host = cpal::default_host();
    let device = match device_name.filter(|n| !n.is_empty()) {
        Some(name) => host
            .output_devices()
            .map_err(|e| e.to_string())?
            .find(|d| d.name().ok().as_deref() == Some(name))
            .ok_or_else(|| format!("output device not found: {name}"))?,
        None => host.default_output_device().ok_or("no output device")?,
    };
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let rate = config.sample_rate.0;
    let frames = notes(start, rate, volume);
    run_stream(&device, &config, sample_format, frames)
}

fn run_stream(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    format: cpal::SampleFormat,
    frames: Vec<f32>,
) -> Result<(), String> {
    match format {
        cpal::SampleFormat::F32 => build::<f32>(device, config, frames),
        cpal::SampleFormat::I16 => build::<i16>(device, config, frames),
        cpal::SampleFormat::U16 => build::<u16>(device, config, frames),
        other => Err(format!("unsupported output sample format: {other:?}")),
    }
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    frames: Vec<f32>,
) -> Result<(), String>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let channels = config.channels as usize;
    let total = frames.len();
    let pos = Arc::new(AtomicUsize::new(0));
    let cursor = Arc::clone(&pos);
    let stream = device
        .build_output_stream(
            config,
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                let mut p = cursor.load(Ordering::Relaxed);
                for frame in out.chunks_mut(channels) {
                    let v = if p < total { frames[p] } else { 0.0 };
                    p += 1;
                    for slot in frame.iter_mut() {
                        *slot = T::from_sample(v);
                    }
                }
                cursor.store(p, Ordering::Relaxed);
            },
            |e| log::warn!("audio cue stream error: {e}"),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    let ms = total as u64 * 1000 / config.sample_rate.0 as u64 + 50;
    std::thread::sleep(std::time::Duration::from_millis(ms));
    drop(stream);
    Ok(())
}

#[cfg(windows)]
fn system_beep(start: bool) -> bool {
    use windows::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONASTERISK, MB_OK};
    unsafe { MessageBeep(if start { MB_OK } else { MB_ICONASTERISK }).is_ok() }
}

#[cfg(target_os = "macos")]
fn system_beep(_start: bool) -> bool {
    crate::macos::beep();
    true
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_beep(_start: bool) -> bool {
    false
}
