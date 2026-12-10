//! Energy VAD with percentile noise-floor tracking and hysteresis
//! (voice-drop pattern: 30 ms frames, hangover, minimum speech run).
//!
//! Silero VAD arrives with the transcribe.cpp engine milestone (#7);
//! this detector gates levels and future chunking until then.

pub struct EnergyVad {
    frame: Vec<f32>,
    pos: usize,
    hist: Vec<f32>,
    hist_pos: usize,
    hist_filled: usize,
    margin: f32,
    hangover_max: u32,
    hangover: u32,
    min_speech_frames: u32,
    speech_run: u32,
    /// Current latched speech state.
    pub speech: bool,
}

impl Default for EnergyVad {
    fn default() -> Self {
        Self::new(16_000, 30, 100, 8.0, 12, 2)
    }
}

impl EnergyVad {
    pub fn new(
        sample_rate: u32,
        frame_ms: u32,
        hist_frames: usize,
        margin_db: f32,
        hangover_frames: u32,
        min_speech_frames: u32,
    ) -> Self {
        let n = ((sample_rate / 1000) as usize).max(1) * frame_ms.max(1) as usize;
        Self {
            frame: vec![0.0; n],
            pos: 0,
            hist: vec![0.0; hist_frames.max(1)],
            hist_pos: 0,
            hist_filled: 0,
            margin: margin_db.max(1.0),
            hangover_max: hangover_frames,
            hangover: 0,
            min_speech_frames: min_speech_frames.max(1),
            speech_run: 0,
            speech: false,
        }
    }

    pub fn set_margin_db(&mut self, margin_db: f32) {
        self.margin = margin_db.max(1.0);
    }

    pub fn margin_db(&self) -> f32 {
        self.margin
    }

    /// Push samples; returns `Some(state)` whenever a frame boundary updated it.
    pub fn push(&mut self, samples: &[f32]) -> Option<bool> {
        let mut out = None;
        for &s in samples {
            self.frame[self.pos] = s;
            self.pos += 1;
            if self.pos == self.frame.len() {
                self.pos = 0;
                if let Some(state) = self.finish_frame() {
                    out = Some(state);
                }
            }
        }
        out
    }

    fn finish_frame(&mut self) -> Option<bool> {
        let sum: f64 = self.frame.iter().map(|s| (*s as f64) * (*s as f64)).sum();
        let rms = (sum / self.frame.len() as f64).sqrt() as f32;
        self.hist[self.hist_pos] = rms;
        self.hist_pos = (self.hist_pos + 1) % self.hist.len();
        self.hist_filled = (self.hist_filled + 1).min(self.hist.len());

        let floor = percentile(&self.hist[..self.hist_filled], 0.10);
        let threshold = (floor * db_to_linear(self.margin)).max(1e-4);
        let is_speech = rms > threshold;

        let mut state = self.speech;
        if is_speech {
            self.speech_run += 1;
            self.hangover = self.hangover_max;
            if self.speech_run >= self.min_speech_frames {
                state = true;
            }
        } else {
            self.speech_run = 0;
            self.hangover = self.hangover.saturating_sub(1);
            if self.hangover == 0 {
                state = false;
            }
        }
        if state != self.speech {
            self.speech = state;
            Some(state)
        } else {
            None
        }
    }
}

fn db_to_linear(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

fn percentile(v: &[f32], p: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mut sorted = v.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((sorted.len() as f32 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, rate: u32, secs: f32, amp: f32) -> Vec<f32> {
        let n = (rate as f32 * secs) as usize;
        (0..n)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin())
            .collect()
    }

    #[test]
    fn silence_stays_silent_then_tone_triggers_speech() {
        let mut vad = EnergyVad::default();
        let mut saw_speech = false;
        // 1.5 s near-silence warms up the noise floor.
        for chunk in vec![0.0005f32; 24_000].chunks(480) {
            if let Some(state) = vad.push(chunk) {
                if state {
                    saw_speech = true;
                }
            }
        }
        assert!(!saw_speech);
        assert!(!vad.speech);
        // Loud tone must flip to speech within a few frames.
        let mut flipped = false;
        for chunk in tone(440.0, 16_000, 0.4, 0.3).chunks(480) {
            if let Some(state) = vad.push(chunk) {
                if state {
                    flipped = true;
                }
            }
        }
        assert!(flipped, "tone did not trigger speech");
        assert!(vad.speech);
    }

    #[test]
    fn hangover_holds_state_through_short_gap() {
        let mut vad = EnergyVad::default();
        let silence = vec![0.0005f32; 24_000];
        let loud = tone(300.0, 16_000, 0.3, 0.3);
        for chunk in silence.chunks(480) {
            vad.push(chunk);
        }
        for chunk in loud.chunks(480) {
            vad.push(chunk);
        }
        assert!(vad.speech);
        // 150 ms gap (< 360 ms hangover) must not drop the state.
        for chunk in vec![0.0005f32; 2_400].chunks(480) {
            vad.push(chunk);
        }
        assert!(vad.speech, "hangover lost too early");
        // Long silence eventually clears it.
        for chunk in vec![0.0005f32; 24_000].chunks(480) {
            vad.push(chunk);
        }
        assert!(!vad.speech);
    }
}
