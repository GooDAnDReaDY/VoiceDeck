//! WASAPI loopback capture of the default render endpoint (system audio).
//! Runs on its own thread with multithreaded COM; feeds interleaved f32
//! frames to a callback until it returns false.

/// Container layout of the mix format. The subtype (not the raw bit count)
/// decides how bytes are interpreted: 32-bit PCM and 32-bit IEEE float are
/// both common mix formats.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PcmKind {
    F32,
    I16,
    I24,
    I32,
    U8,
}

/// Decode interleaved little-endian samples into f32. The caller passes
/// exactly the bytes reported by WASAPI (`frames * block_align`).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn decode_pcm(bytes: &[u8], kind: PcmKind) -> Vec<f32> {
    match kind {
        PcmKind::F32 => bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect(),
        PcmKind::I16 => bytes
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
            .collect(),
        PcmKind::I24 => bytes
            .chunks_exact(3)
            .map(|b| {
                let v = (b[0] as i32) | ((b[1] as i32) << 8) | ((b[2] as i32) << 16);
                ((v << 8) >> 8) as f32 / 8_388_608.0
            })
            .collect(),
        PcmKind::I32 => bytes
            .chunks_exact(4)
            .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0)
            .collect(),
        PcmKind::U8 => bytes.iter().map(|b| (*b as f32 - 128.0) / 128.0).collect(),
    }
}

#[cfg(windows)]
mod imp {
    use std::time::Duration;
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::Media::KernelStreaming::{
        KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE,
    };
    use windows::Win32::Media::Multimedia::{
        KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    use super::{decode_pcm, PcmKind};

    pub struct LoopbackInfo {
        pub rate: u32,
        pub channels: u16,
    }

    fn pcm_kind(
        format: &windows::Win32::Media::Audio::WAVEFORMATEX,
        mix: *const windows::Win32::Media::Audio::WAVEFORMATEX,
    ) -> Result<PcmKind, String> {
        let tag = format.wFormatTag as u32;
        let bits = format.wBitsPerSample;
        if tag == WAVE_FORMAT_EXTENSIBLE {
            // GetMixFormat may return WAVEFORMATEXTENSIBLE; the subtype GUID is
            // authoritative for float vs PCM.
            let ext = unsafe { &*(mix as *const WAVEFORMATEXTENSIBLE) };
            let subformat = unsafe { std::ptr::addr_of!(ext.SubFormat).read_unaligned() };
            if subformat == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
                return Ok(PcmKind::F32);
            }
            if subformat != KSDATAFORMAT_SUBTYPE_PCM {
                return Err(format!("unsupported mix subtype {subformat:?}"));
            }
        } else if tag == WAVE_FORMAT_IEEE_FLOAT {
            return Ok(PcmKind::F32);
        } else if tag != 1 {
            return Err(format!("unsupported mix format tag {tag}"));
        }
        match bits {
            8 => Ok(PcmKind::U8),
            16 => Ok(PcmKind::I16),
            24 => Ok(PcmKind::I24),
            32 => Ok(PcmKind::I32),
            other => Err(format!("unsupported PCM width {other}")),
        }
    }

    pub fn run_loopback(
        mut on_samples: impl FnMut(&[f32]) -> bool,
        info: std::sync::mpsc::Sender<Result<LoopbackInfo, String>>,
    ) {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let com_ok = hr == S_OK;

            let result = (|| -> Result<(), String> {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                        .map_err(|e| format!("enumerator: {}", e.message()))?;
                let device = enumerator
                    .GetDefaultAudioEndpoint(eRender, eConsole)
                    .map_err(|e| format!("default render endpoint: {}", e.message()))?;
                let client: IAudioClient = device
                    .Activate(CLSCTX_ALL, None)
                    .map_err(|e| format!("activate: {}", e.message()))?;
                let mix = client
                    .GetMixFormat()
                    .map_err(|e| format!("mix format: {}", e.message()))?;
                let fmt = *mix;
                let channels = fmt.nChannels;
                let rate = fmt.nSamplesPerSec;
                let kind = pcm_kind(&fmt, mix)?;
                let block = fmt.nBlockAlign as usize;
                if block == 0 || channels == 0 {
                    return Err("mix format has an empty block".into());
                }

                client
                    .Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        AUDCLNT_STREAMFLAGS_LOOPBACK,
                        200_000, // 20ms buffer
                        0,
                        mix,
                        None,
                    )
                    .map_err(|e| format!("init: {}", e.message()))?;
                let capture: IAudioCaptureClient = client
                    .GetService()
                    .map_err(|e| format!("capture service: {}", e.message()))?;
                // Let the pipeline reconfigure to the negotiated format before
                // the first callback delivers samples.
                let _ = info.send(Ok(LoopbackInfo { rate, channels }));
                std::thread::sleep(std::time::Duration::from_millis(30));
                client
                    .Start()
                    .map_err(|e| format!("start: {}", e.message()))?;
                // The manager waits for this confirmation: readiness must mean
                // the stream actually runs, not just that Initialize passed
                // (audit 0.1.112).
                let _ = info.send(Ok(LoopbackInfo { rate, channels }));

                loop {
                    std::thread::sleep(Duration::from_millis(10));
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames: u32 = 0;
                    let mut flags: u32 = 0;
                    if capture
                        .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                        .is_err()
                    {
                        break;
                    }
                    if frames > 0 {
                        let n = frames as usize * channels as usize;
                        let bytes = frames as usize * block;
                        let keep_going = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                            let zeros = vec![0.0f32; n];
                            on_samples(&zeros)
                        } else {
                            let slice = std::slice::from_raw_parts(data, bytes);
                            let decoded = decode_pcm(slice, kind);
                            on_samples(&decoded)
                        };
                        let _ = capture.ReleaseBuffer(frames);
                        if !keep_going {
                            break;
                        }
                    } else {
                        // Nothing is being played: the render endpoint stops
                        // producing packets, so data never arrives and the
                        // callback would never see the stop flag. Poll the
                        // callback with an empty slice so a stop in silence
                        // still ends the stream (#662).
                        if !on_samples(&[]) {
                            break;
                        }
                    }
                }
                let _ = client.Stop();
                Ok(())
            })();

            if let Err(e) = result {
                let _ = info.send(Err(e));
            }
            if com_ok {
                CoUninitialize();
            }
        }
    }
}

/// PulseAudio/PipeWire monitor capture through `parec` (#85). The default
/// sink's monitor source carries exactly what the speakers play.
#[cfg(target_os = "linux")]
mod linux_imp {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    pub struct LoopbackInfo {
        pub rate: u32,
        pub channels: u16,
    }

    fn default_monitor() -> String {
        if let Ok(output) = Command::new("pactl").args(["get-default-sink"]).output() {
            if output.status.success() {
                let sink = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !sink.is_empty() {
                    return format!("{sink}.monitor");
                }
            }
        }
        "@DEFAULT_MONITOR@".into()
    }

    pub fn run_loopback(
        mut on_samples: impl FnMut(&[f32]) -> bool,
        info: std::sync::mpsc::Sender<Result<LoopbackInfo, String>>,
    ) {
        let device = default_monitor();
        let device_arg = format!("--device={device}");
        let mut child = match Command::new("parec")
            .args([
                "--format=float32le",
                "--rate=48000",
                "--channels=2",
                "--latency-msec=20",
                device_arg.as_str(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(e) => {
                let _ = info.send(Err(format!(
                    "parec is unavailable ({e}); install pulseaudio-utils"
                )));
                return;
            }
        };

        // Catch an immediate failure (no PulseAudio server, bad device) before
        // reporting a ready stream to the manager.
        std::thread::sleep(Duration::from_millis(120));
        if let Ok(Some(status)) = child.try_wait() {
            let mut stderr = String::new();
            if let Some(mut pipe) = child.stderr.take() {
                let _ = pipe.read_to_string(&mut stderr);
            }
            let _ = info.send(Err(format!("parec exited ({status}): {}", stderr.trim())));
            return;
        }
        if info
            .send(Ok(LoopbackInfo {
                rate: 48_000,
                channels: 2,
            }))
            .is_err()
        {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        // The manager reconfigures the pipeline after the first message and
        // waits for a second one confirming that capture actually runs (same
        // contract as Windows). Without it system-audio capture always failed
        // after the startup timeout on Linux.
        std::thread::sleep(Duration::from_millis(30));
        if let Ok(Some(status)) = child.try_wait() {
            let mut stderr = String::new();
            if let Some(mut pipe) = child.stderr.take() {
                let _ = pipe.read_to_string(&mut stderr);
            }
            let _ = info.send(Err(format!("parec exited ({status}): {}", stderr.trim())));
            return;
        }
        if info
            .send(Ok(LoopbackInfo {
                rate: 48_000,
                channels: 2,
            }))
            .is_err()
        {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }

        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return;
        };
        // Drain stderr for the whole session: a chatty parec must not block
        // on a full pipe and stall the capture (audit 0.1.112).
        if let Some(mut pipe) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut sink = [0u8; 4096];
                loop {
                    match pipe.read(&mut sink) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
            });
        }
        let mut carry = Vec::new();
        let mut buf = [0u8; 16 * 1024];
        loop {
            match stdout.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    carry.extend_from_slice(&buf[..n]);
                    let complete = carry.len() / 4 * 4;
                    if complete == 0 {
                        continue;
                    }
                    let samples: Vec<f32> = carry[..complete]
                        .chunks_exact(4)
                        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                        .collect();
                    carry.drain(..complete);
                    if !on_samples(&samples) {
                        break;
                    }
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// System-audio capture on macOS through ScreenCaptureKit (macOS 13+), fed
/// by macos_audio.m. Emits interleaved stereo 48 kHz float frames and the
/// same two-stage ready protocol as WASAPI and parec.
#[cfg(target_os = "macos")]
mod macos_imp {
    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    pub struct LoopbackInfo {
        pub rate: u32,
        pub channels: u16,
    }

    fn info() -> LoopbackInfo {
        LoopbackInfo {
            rate: 48_000,
            channels: 2,
        }
    }

    type SamplesCb = extern "C" fn(*const f32, usize, c_int, *mut c_void);
    type StatusCb = extern "C" fn(c_int, *const c_char, *mut c_void);

    extern "C" {
        fn vd_system_audio_start(
            on_samples: SamplesCb,
            samples_ctx: *mut c_void,
            on_status: StatusCb,
            status_ctx: *mut c_void,
            out_generation: *mut c_int,
        ) -> c_int;
        fn vd_system_audio_stop(generation: c_int);
    }

    struct Shared {
        on_samples: Option<Box<dyn FnMut(&[f32]) -> bool + Send>>,
        info: Option<Sender<Result<LoopbackInfo, String>>>,
        ready_sent: bool,
        failed: bool,
        stopped: bool,
        last_delivery: Instant,
        /// Start of the current silent stretch and how many stereo frames of
        /// synthetic silence were already emitted for it. Keeps the silence
        /// clock aligned with real time instead of drifting on each tick.
        silence_since: Option<Instant>,
        silence_frames_emitted: u64,
    }

    fn with_shared(ctx: *mut c_void) -> Option<Arc<Mutex<Shared>>> {
        if ctx.is_null() {
            return None;
        }
        // The owner keeps its Arc alive until after vd_system_audio_stop()
        // drained the queue, so the pointer is valid for the whole callback.
        let shared = unsafe {
            Arc::increment_strong_count(ctx as *const Mutex<Shared>);
            Arc::from_raw(ctx as *const Mutex<Shared>)
        };
        Some(shared)
    }

    extern "C" fn samples_trampoline(
        samples: *const f32,
        frames: usize,
        channels: c_int,
        ctx: *mut c_void,
    ) {
        if samples.is_null() || frames == 0 {
            return;
        }
        let Some(shared) = with_shared(ctx) else {
            return;
        };
        let mut guard = match shared.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard.stopped || guard.failed {
            return;
        }
        let channels = channels.max(1) as usize;
        let len = frames.saturating_mul(channels);
        let slice = unsafe { std::slice::from_raw_parts(samples, len) };
        guard.last_delivery = Instant::now();
        guard.silence_since = None;
        guard.silence_frames_emitted = 0;
        let keep_going = match guard.on_samples.as_mut() {
            Some(callback) if channels == 1 => {
                let mut stereo = Vec::with_capacity(frames.saturating_mul(2));
                for &sample in slice {
                    stereo.push(sample);
                    stereo.push(sample);
                }
                callback(&stereo)
            }
            Some(callback) => callback(slice),
            None => false,
        };
        if !keep_going {
            // Never call vd_system_audio_stop() from this queue: stop drains
            // the queue with dispatch_sync and would wait on itself.
            guard.stopped = true;
        }
    }

    extern "C" fn status_trampoline(ok: c_int, message: *const c_char, ctx: *mut c_void) {
        let Some(shared) = with_shared(ctx) else {
            return;
        };
        let mut guard = match shared.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if ok != 0 {
            if !guard.ready_sent {
                if let Some(sender) = &guard.info {
                    let _ = sender.send(Ok(info()));
                    let _ = sender.send(Ok(info()));
                }
                guard.ready_sent = true;
            }
            return;
        }
        let text = if message.is_null() {
            "system audio capture failed".to_string()
        } else {
            unsafe { CStr::from_ptr(message) }
                .to_string_lossy()
                .into_owned()
        };
        guard.failed = true;
        if !guard.ready_sent {
            if let Some(info) = &guard.info {
                let _ = info.send(Err(text));
            }
        } else {
            log::warn!("system audio capture error: {text}");
        }
        guard.stopped = true;
    }

    pub fn run_loopback(
        on_samples: impl FnMut(&[f32]) -> bool + Send + 'static,
        info: Sender<Result<LoopbackInfo, String>>,
    ) {
        let shared = Arc::new(Mutex::new(Shared {
            on_samples: Some(Box::new(on_samples)),
            info: Some(info),
            ready_sent: false,
            failed: false,
            stopped: false,
            last_delivery: Instant::now(),
            silence_since: None,
            silence_frames_emitted: 0,
        }));
        let ctx = Arc::as_ptr(&shared) as *mut c_void;
        let mut generation: c_int = 0;
        let started = unsafe {
            vd_system_audio_start(
                samples_trampoline,
                ctx,
                status_trampoline,
                ctx,
                &mut generation,
            )
        };
        if started != 0 {
            // The status callback already reported the error; no stream was
            // assigned when start failed before a generation was issued.
            if generation > 0 {
                unsafe { vd_system_audio_stop(generation) };
            }
            return;
        }
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let mut guard = match shared.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            if guard.stopped || guard.failed {
                break;
            }
            // ScreenCaptureKit sends no buffers while the system is silent:
            // feed silence paced by the real elapsed time so tracks stay in
            // sync and a stop request is noticed promptly.
            if guard.last_delivery.elapsed() > Duration::from_millis(120) {
                let now = Instant::now();
                let last_delivery = guard.last_delivery;
                let since = *guard.silence_since.get_or_insert(last_delivery);
                let target_frames =
                    (now.duration_since(since).as_nanos() * 48_000 / 1_000_000_000) as u64;
                if target_frames > guard.silence_frames_emitted {
                    // Cap one chunk at 10 s so a stalled wakeup cannot
                    // allocate an unbounded buffer.
                    let frames = (target_frames - guard.silence_frames_emitted).min(480_000);
                    guard.silence_frames_emitted += frames;
                    let silence = vec![0.0f32; frames as usize * 2];
                    let keep_going = match guard.on_samples.as_mut() {
                        Some(callback) => callback(&silence),
                        None => false,
                    };
                    if !keep_going {
                        guard.stopped = true;
                        break;
                    }
                }
            }
        }
        unsafe { vd_system_audio_stop(generation) };
        if let Ok(mut guard) = shared.lock() {
            guard.on_samples = None;
            guard.info = None;
        };
    }
}

#[cfg(windows)]
pub use imp::{run_loopback, LoopbackInfo};

#[cfg(target_os = "linux")]
pub use linux_imp::{run_loopback, LoopbackInfo};

#[cfg(target_os = "macos")]
pub use macos_imp::{run_loopback, LoopbackInfo};

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub struct LoopbackInfo {
    pub rate: u32,
    pub channels: u16,
}

/// System-audio capture is not implemented on this platform yet (#85).
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn run_loopback(
    _on_samples: impl FnMut(&[f32]) -> bool,
    info: std::sync::mpsc::Sender<Result<LoopbackInfo, String>>,
) {
    let _ = info.send(Err(
        "system audio capture is not available on this platform".into(),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_pcm16() {
        let bytes = [0x00, 0x80, 0xff, 0x7f];
        let out = decode_pcm(&bytes, PcmKind::I16);
        assert_eq!(out, vec![-1.0, 32767.0 / 32768.0]);
    }

    #[test]
    fn decodes_pcm24_with_sign_extension() {
        let min = [0x00, 0x00, 0x80];
        let max = [0xff, 0xff, 0x7f];
        let out = decode_pcm(&[min, max].concat(), PcmKind::I24);
        assert_eq!(out[0], -1.0);
        assert!((out[1] - 8_388_607.0 / 8_388_608.0).abs() < 1e-6);
    }

    #[test]
    fn decodes_pcm32_and_float() {
        let pcm = i32::MIN.to_le_bytes();
        assert_eq!(decode_pcm(&pcm, PcmKind::I32)[0], -1.0);
        let float = 0.5f32.to_le_bytes();
        assert_eq!(decode_pcm(&float, PcmKind::F32)[0], 0.5);
    }

    #[test]
    fn decodes_unsigned8() {
        let out = decode_pcm(&[0, 128, 255], PcmKind::U8);
        assert_eq!(out[0], -1.0);
        assert_eq!(out[1], 0.0);
        assert!((out[2] - 127.0 / 128.0).abs() < 1e-6);
    }
}
