//! Capture pipeline: channel selection -> resample to 16 kHz mono ->
//! level metering + energy VAD -> capture store.

pub mod levels;
pub mod resample;
pub mod ringbuf;
pub mod utterance;
pub mod vad;

pub const TARGET_SAMPLE_RATE: u32 = 16_000;

/// Normal (non-streaming) dictation is capped at 30 minutes so one session
/// cannot grow the in-memory PCM buffer without bound.
pub const MAX_CAPTURE_SECONDS: u32 = 1_800;

/// Which input channel(s) to keep from an interleaved device stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Mic,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ChannelSelection {
    /// Average all channels to mono.
    Mix,
    Left,
    Right,
    /// Pick one interleaved channel index.
    Index(u16),
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct DeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub max_channels: u16,
    pub default_rate: u32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CaptureConfig {
    pub source: Source,
    /// `None` = system default input device.
    pub device: Option<String>,
    pub channel: ChannelSelection,
    /// Keep the input stream open between recordings (zero start latency).
    pub always_on: bool,
    /// Close the idle stream after this many seconds when not `always_on`.
    pub lazy_close_secs: u64,
    /// Extra audio captured after stop before finalizing (ms).
    pub tail_ms: u32,
    /// Linear input gain (1.0 = unchanged).
    pub input_gain: f32,
    /// VAD margin above the noise floor, dB (lower = more sensitive).
    pub vad_margin_db: f32,
    /// Stop a recording after this much silence, ms (0 = off).
    pub auto_stop_silence_ms: u32,
    /// Audio from just before the start that is prepended to the recording
    /// when the input stream was already open, ms (0 = off).
    pub pre_roll_ms: u32,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            source: Source::Mic,
            device: None,
            channel: ChannelSelection::Mix,
            always_on: false,
            lazy_close_secs: 30,
            tail_ms: 500,
            input_gain: 1.0,
            vad_margin_db: 8.0,
            auto_stop_silence_ms: 0,
            // Opt-in: the dictation path asks for it, other captures do not.
            pre_roll_ms: 0,
        }
    }
}

/// Live metrics emitted for the overlay waveform.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct LevelFrame {
    pub rms: f32,
    pub peak: f32,
    pub speech: bool,
}

/// Full capture pipeline for one input stream.
pub struct AudioPipeline {
    resampler: resample::Resampler,
    mono: Vec<f32>,
    pending: Vec<f32>,
    levels: levels::LevelMeter,
    vad: vad::EnergyVad,
    store: ringbuf::CaptureStore,
    channels: u16,
    input_rate: u32,
    selection: ChannelSelection,
    last_level: LevelFrame,
    recording: bool,
    gain: f32,
    /// Hold-Space mute: input is zeroed while set.
    muted: bool,
    /// Sticky truncation flag: survives take_store within one session.
    truncated: bool,
    /// Rolling window of the most recent idle audio, prepended when a
    /// recording starts so the first word is not clipped.
    pre_roll: std::collections::VecDeque<f32>,
    pre_roll_cap: usize,
}

/// Pre-roll window in samples (0 = off), capped at three seconds (#465).
fn pre_roll_capacity(cfg: &CaptureConfig) -> usize {
    (TARGET_SAMPLE_RATE / 1000) as usize * cfg.pre_roll_ms.min(3_000) as usize
}

impl AudioPipeline {
    pub fn new(cfg: &CaptureConfig, input_rate: u32, input_channels: u16) -> Self {
        Self {
            resampler: resample::Resampler::new(input_rate, TARGET_SAMPLE_RATE),
            mono: Vec::new(),
            pending: Vec::new(),
            levels: levels::LevelMeter::new((TARGET_SAMPLE_RATE / 50) as usize), // 20 ms
            vad: vad::EnergyVad::new(
                TARGET_SAMPLE_RATE,
                30,
                100,
                cfg.vad_margin_db.max(1.0),
                12,
                2,
            ),
            store: ringbuf::CaptureStore::with_limit(
                (TARGET_SAMPLE_RATE / 1000) as usize * cfg.tail_ms.min(2_000) as usize,
                Some(TARGET_SAMPLE_RATE as usize * MAX_CAPTURE_SECONDS as usize),
            ),
            channels: input_channels.max(1),
            input_rate,
            selection: cfg.channel,
            last_level: LevelFrame::default(),
            recording: false,
            muted: false,
            truncated: false,
            pre_roll: std::collections::VecDeque::new(),
            pre_roll_cap: pre_roll_capacity(cfg),
            gain: if cfg.input_gain.is_finite() {
                cfg.input_gain.clamp(0.1, 8.0)
            } else {
                1.0
            },
        }
    }

    /// Apply settings that can change between sessions while the device
    /// stream stays open (gain, channel selection, VAD margin).
    pub fn apply_config(&mut self, cfg: &CaptureConfig) {
        self.gain = if cfg.input_gain.is_finite() {
            cfg.input_gain.clamp(0.1, 8.0)
        } else {
            1.0
        };
        self.selection = cfg.channel;
        self.pre_roll_cap = pre_roll_capacity(cfg);
        while self.pre_roll.len() > self.pre_roll_cap {
            self.pre_roll.pop_front();
        }
        if cfg.vad_margin_db.is_finite() {
            self.vad.set_margin_db(cfg.vad_margin_db.clamp(1.0, 30.0));
        }
    }

    pub fn set_recording(&mut self, on: bool) {
        if on && !self.recording {
            // A new session starts with a clean store. The truncation flag is
            // only sticky across drains *within* a session (so streaming
            // notices the limit); a reused stream must not start the next
            // session already "at the limit".
            self.truncated = false;
            // Pre-roll: the audio captured just before the start.
            if !self.pre_roll.is_empty() {
                let head: Vec<f32> = self.pre_roll.drain(..).collect();
                self.store.extend(&head);
            }
        }
        if !on {
            self.pre_roll.clear();
        }
        self.recording = on;
    }

    pub fn is_recording(&self) -> bool {
        self.recording
    }

    /// Silence the captured signal without ending the session.
    pub fn set_muted(&mut self, on: bool) {
        self.muted = on;
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Push one interleaved device callback payload (f32 samples).
    pub fn push_interleaved(&mut self, data: &[f32]) {
        let ch = self.channels as usize;
        if ch == 0 || data.is_empty() {
            return;
        }
        let frames = data.len() / ch;
        self.mono.clear();
        self.mono.reserve(frames);
        match self.selection {
            ChannelSelection::Mix => {
                for f in 0..frames {
                    let mut acc = 0.0f32;
                    for c in 0..ch {
                        acc += data[f * ch + c];
                    }
                    self.mono.push(acc / ch as f32);
                }
            }
            ChannelSelection::Left => {
                for f in 0..frames {
                    self.mono.push(data[f * ch]);
                }
            }
            ChannelSelection::Right if ch > 1 => {
                for f in 0..frames {
                    self.mono.push(data[f * ch + 1]);
                }
            }
            ChannelSelection::Index(i) => {
                let i = (i as usize).min(ch - 1);
                for f in 0..frames {
                    self.mono.push(data[f * ch + i]);
                }
            }
            ChannelSelection::Right => {
                for f in 0..frames {
                    self.mono.push(data[f * ch]);
                }
            }
        }
        if self.gain != 1.0 {
            for s in &mut self.mono {
                *s = (*s * self.gain).clamp(-1.0, 1.0);
            }
        }
        if self.muted {
            self.mono.fill(0.0);
        }
        self.pending.clear();
        self.resampler.process(&self.mono, &mut self.pending);
        if !self.pending.is_empty() {
            for &s in &self.pending {
                self.levels.push(s);
            }
            if self.recording {
                self.store.extend(&self.pending);
                if self.store.limit_reached() {
                    self.truncated = true;
                }
            } else if self.pre_roll_cap > 0 {
                // Not recording: keep only the latest pre-roll window.
                for &s in &self.pending {
                    if self.pre_roll.len() == self.pre_roll_cap {
                        self.pre_roll.pop_front();
                    }
                    self.pre_roll.push_back(s);
                }
            }
            self.vad.push(&self.pending);
        }
        let (rms, peak) = self.levels.level();
        self.last_level = LevelFrame {
            rms,
            peak,
            speech: self.vad.speech,
        };
    }

    pub fn last_level(&self) -> LevelFrame {
        self.last_level
    }

    pub fn limit_reached(&self) -> bool {
        self.store.limit_reached()
    }

    /// Sticky truncation flag: set once the store cap is hit and kept
    /// across take_store, so streaming sessions notice the limit.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// Switch to the negotiated device format before the first callback.
    pub fn reconfigure(&mut self, input_rate: u32, input_channels: u16) {
        self.resampler = resample::Resampler::new(input_rate, TARGET_SAMPLE_RATE);
        self.input_rate = input_rate;
        self.channels = input_channels.max(1);
        self.mono.clear();
        self.pending.clear();
        self.pre_roll.clear();
    }

    /// Input format of the current stream (device rate and channels).
    pub fn input_rate(&self) -> u32 {
        self.input_rate
    }

    pub fn input_channels(&self) -> u16 {
        self.channels
    }

    pub fn store(&self) -> &ringbuf::CaptureStore {
        &self.store
    }

    pub fn take_store(&mut self) -> ringbuf::CaptureStore {
        let cap = self.store.tail_capacity();
        let limit = self.store.max_samples();
        std::mem::replace(
            &mut self.store,
            ringbuf::CaptureStore::with_limit(cap, limit),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muted_pipeline_stores_silence() {
        let cfg = CaptureConfig::default();
        let mut p = AudioPipeline::new(&cfg, 48_000, 1);
        p.set_recording(true);
        p.set_muted(true);
        let mono = tone(440.0, 48_000, 0.2, 0.9);
        for chunk in mono.chunks(480) {
            p.push_interleaved(chunk);
        }
        let stored = p.take_store().drain();
        assert!(!stored.is_empty());
        assert!(stored.iter().all(|s| *s == 0.0));
    }

    fn tone(freq: f32, rate: u32, secs: f32, amp: f32) -> Vec<f32> {
        let n = (rate as f32 * secs) as usize;
        (0..n)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin())
            .collect()
    }

    #[test]
    fn pipeline_mixes_resamples_and_only_stores_while_recording() {
        let cfg = CaptureConfig::default();
        let mut p = AudioPipeline::new(&cfg, 48_000, 2);
        // Not recording: nothing stored.
        let stereo: Vec<f32> = tone(440.0, 48_000, 0.2, 0.5)
            .into_iter()
            .flat_map(|s| [s, s])
            .collect();
        for chunk in stereo.chunks(480) {
            p.push_interleaved(chunk);
        }
        assert_eq!(p.store().len(), 0);
        assert!(p.last_level().rms > 0.3);
        p.set_recording(true);
        let quiet: Vec<f32> = vec![0.0f32; 480 * 20 * 2];
        for chunk in quiet.chunks(480) {
            p.push_interleaved(chunk);
        }
        let stored = p.store().len();
        // ~0.2s at 16 kHz plus resampler edge slack.
        assert!((stored as i64 - (16_000 * 200 / 1000) as i64).abs() < 32);
        let snapshot = p.take_store();
        assert_eq!(snapshot.len(), stored);
    }

    #[test]
    fn capture_limit_survives_a_streaming_drain() {
        let cfg = CaptureConfig::default();
        let mut p = AudioPipeline::new(&cfg, 48_000, 2);
        let store = p.take_store();
        assert!(store.max_samples().is_some());
    }

    #[test]
    fn pre_roll_prepends_the_audio_captured_before_the_start() {
        let cfg = CaptureConfig {
            pre_roll_ms: 100,
            ..Default::default()
        };
        let mut p = AudioPipeline::new(&cfg, 16_000, 1);
        // 300 ms of silence, then the recording starts.
        let idle = vec![0.0f32; 4_800];
        for chunk in idle.chunks(480) {
            p.push_interleaved(chunk);
        }
        assert_eq!(p.store().len(), 0);
        p.set_recording(true);
        let live = vec![0.5f32; 4_800];
        p.push_interleaved(&live);
        let stored = p.take_store().drain();
        // 100 ms of pre-roll + 300 ms of live audio (resampler slack aside).
        assert!((stored.len() as i64 - 6_400).abs() < 64, "{}", stored.len());
        // The oldest 200 ms of idle audio are gone, the latest 100 ms are kept.
        assert!(stored[..1_500].iter().all(|s| s.abs() < 0.01));
        assert!(stored[1_800..].iter().all(|s| *s > 0.4));
    }

    #[test]
    fn pre_roll_capacity_reaches_three_seconds_and_is_capped() {
        let cfg = CaptureConfig {
            pre_roll_ms: 3_000,
            ..Default::default()
        };
        assert_eq!(pre_roll_capacity(&cfg), 48_000);
        let more = CaptureConfig {
            pre_roll_ms: 10_000,
            ..Default::default()
        };
        assert_eq!(pre_roll_capacity(&more), 48_000);
        let none = CaptureConfig {
            pre_roll_ms: 0,
            ..Default::default()
        };
        assert_eq!(pre_roll_capacity(&none), 0);
    }

    #[test]
    fn pre_roll_is_off_when_disabled_and_is_dropped_on_stop() {
        let cfg = CaptureConfig {
            pre_roll_ms: 0,
            ..Default::default()
        };
        let mut p = AudioPipeline::new(&cfg, 16_000, 1);
        p.push_interleaved(&vec![0.2f32; 1_600]);
        p.set_recording(true);
        p.push_interleaved(&vec![0.2f32; 1_600]);
        assert_eq!(p.take_store().drain().len(), 1_600);

        let cfg = CaptureConfig::default();
        let mut p = AudioPipeline::new(&cfg, 16_000, 1);
        p.push_interleaved(&vec![0.2f32; 1_600]);
        p.set_recording(true);
        p.set_recording(false);
        let _ = p.take_store();
        // The idle audio of a finished session never leaks into the next one.
        p.set_recording(true);
        assert_eq!(p.store().len(), 0);
    }

    #[test]
    fn a_new_session_on_the_same_pipeline_is_not_born_truncated() {
        let cfg = CaptureConfig {
            pre_roll_ms: 0,
            ..Default::default()
        };
        let mut p = AudioPipeline::new(&cfg, 16_000, 1);
        p.store = ringbuf::CaptureStore::with_limit(160, Some(320));
        p.set_recording(true);
        p.push_interleaved(&vec![0.2f32; 1_600]);
        assert!(p.truncated());
        let _ = p.take_store();
        assert!(p.truncated(), "sticky while the session is still recording");
        p.set_recording(false);
        p.set_recording(true);
        assert!(!p.truncated());
        p.push_interleaved(&vec![0.2f32; 800]);
        // The store keeps its cap; only the truncation flag started over.
        assert_eq!(p.store().len(), 320);
    }

    #[test]
    fn apply_config_updates_gain_channel_and_vad_margin() {
        let mut cfg = CaptureConfig::default();
        let mut p = AudioPipeline::new(&cfg, 48_000, 2);
        cfg.input_gain = 2.0;
        cfg.channel = ChannelSelection::Right;
        cfg.vad_margin_db = 12.0;
        p.apply_config(&cfg);
        assert_eq!(p.gain, 2.0);
        assert_eq!(p.selection, ChannelSelection::Right);
        assert_eq!(p.vad.margin_db(), 12.0);
    }
}
