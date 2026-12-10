//! Minimal linear-interpolation resampler with continuous phase across
//! chunk boundaries. Good enough for speech-to-text input; can be swapped
//! for rubato later if ASR accuracy demands it.

pub struct Resampler {
    step: f64,
    phase: f64,
    prev: Option<f32>,
}

impl Resampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Self {
        // A malformed file or a transient device error must not turn a
        // zero/absurd rate into an unbounded output expansion.
        let input_rate = input_rate.clamp(4_000, 384_000);
        let output_rate = output_rate.clamp(4_000, 384_000);
        let step = f64::from(input_rate) / f64::from(output_rate);
        Self {
            step,
            phase: 0.0,
            prev: None,
        }
    }

    /// Append resampled samples for `input` (mono) to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        let mut prev = match self.prev {
            Some(p) => p,
            None => {
                self.phase = 0.0;
                input[0]
            }
        };
        let start = if self.prev.is_some() { 0 } else { 1 };
        let mut phase = self.phase;
        for &cur in &input[start..] {
            while phase < 1.0 {
                out.push(prev + (cur - prev) * phase as f32);
                phase += self.step;
            }
            phase -= 1.0;
            prev = cur;
        }
        self.prev = Some(prev);
        self.phase = phase;
    }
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
    fn downsamples_48k_to_16k() {
        let input = tone(440.0, 48_000, 1.0, 0.5);
        let mut r = Resampler::new(48_000, 16_000);
        let mut out = Vec::new();
        r.process(&input, &mut out);
        assert!((out.len() as i64 - 16_000).abs() <= 2, "len={}", out.len());
        // Peak amplitude preserved for a slow sine.
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.45 && peak < 0.55, "peak={peak}");
    }

    #[test]
    fn chunked_input_matches_whole_input() {
        let input = tone(220.0, 44_100, 0.5, 0.5);
        let mut whole = Vec::new();
        Resampler::new(44_100, 16_000).process(&input, &mut whole);

        let mut chunked = Vec::new();
        let mut r = Resampler::new(44_100, 16_000);
        for chunk in input.chunks(311) {
            r.process(chunk, &mut chunked);
        }
        assert_eq!(whole.len(), chunked.len());
        for (a, b) in whole.iter().zip(chunked.iter()) {
            assert!((a - b).abs() < 1e-4);
        }
    }

    #[test]
    fn identity_rate_passes_samples_through() {
        let input: Vec<f32> = (0..100).map(|i| i as f32 * 0.01).collect();
        let mut r = Resampler::new(16_000, 16_000);
        let mut out = Vec::new();
        r.process(&input, &mut out);
        // Identity emits N-1 samples (single-sample pipeline delay).
        assert_eq!(out.len(), 99);
        assert!((out[10] - input[10]).abs() < 0.05);
    }

    #[test]
    fn zero_input_rate_is_bounded() {
        let input = vec![0.0f32; 1_000];
        let mut out = Vec::new();
        Resampler::new(0, 16_000).process(&input, &mut out);
        assert!(out.len() <= 4_100, "len={}", out.len());
    }
}
