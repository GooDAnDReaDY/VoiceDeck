//! Streaming resampler. Integer ratios (48 kHz / 96 kHz -> 16 kHz) use a
//! windowed-sinc decimation filter so voice-band energy is preserved and
//! everything above the output Nyquist is rejected instead of aliasing
//! into the ASR band (audit M7). Non-integer ratios keep linear
//! interpolation with continuous phase across chunk boundaries.

use std::f64::consts::PI;

pub struct Resampler {
    step: f64,
    phase: f64,
    prev: Option<f32>,
    fir: Option<FirDecimator>,
}

/// State for the integer-ratio decimation path.
struct FirDecimator {
    taps: Vec<f32>,
    ratio: usize,
    /// Unconsumed input; `pending[0]` corresponds to absolute index `base`.
    pending: Vec<f32>,
    base: u64,
    /// Absolute input index of the center tap for the next output sample.
    next_center: u64,
}

impl FirDecimator {
    fn new(ratio: usize) -> Self {
        let taps = design_lowpass(ratio);
        let mid = (taps.len() / 2) as u64;
        Self {
            taps,
            ratio,
            pending: Vec::new(),
            base: 0,
            next_center: mid,
        }
    }

    fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.pending.extend_from_slice(input);
        let k = self.taps.len();
        let mid = (k / 2) as u64;
        let r = self.ratio as u64;
        loop {
            let center = self.next_center;
            let start_abs = center.saturating_sub(mid);
            if start_abs < self.base {
                self.next_center += r;
                continue;
            }
            let start = (start_abs - self.base) as usize;
            if start + k > self.pending.len() {
                break;
            }
            let mut acc = 0f32;
            for (i, &t) in self.taps.iter().enumerate() {
                acc += t * self.pending[start + i];
            }
            out.push(acc);
            self.next_center += r;
        }
        // Trim fully consumed input; keep the tail the next window needs.
        let keep_abs = self.next_center.saturating_sub(mid);
        let drop = keep_abs.saturating_sub(self.base) as usize;
        let drop = drop.min(self.pending.len());
        self.pending.drain(..drop);
        self.base += drop as u64;
    }
}

/// Windowed-sinc low-pass at `0.45 * output_rate`, Hamming window,
/// `8 * ratio + 1` taps, unity DC gain.
fn design_lowpass(ratio: usize) -> Vec<f32> {
    let k = 8 * ratio + 1;
    // Cutoff as a fraction of the input sample rate (Nyquist = 0.5).
    let fc = 0.45 / ratio as f64;
    let mid = (k - 1) as f64 / 2.0;
    let mut taps = Vec::with_capacity(k);
    for i in 0..k {
        let x = i as f64 - mid;
        let sinc = if x.abs() < 1e-12 {
            2.0 * fc
        } else {
            (2.0 * PI * fc * x).sin() / (PI * x)
        };
        let w = 0.54 - 0.46 * (2.0 * PI * i as f64 / (k - 1) as f64).cos();
        taps.push((sinc * w) as f32);
    }
    let sum: f32 = taps.iter().sum();
    if sum.abs() > 1e-9 {
        for t in &mut taps {
            *t /= sum;
        }
    }
    taps
}

impl Resampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Self {
        // A malformed file or a transient device error must not turn a
        // zero/absurd rate into an unbounded output expansion.
        let input_rate = input_rate.clamp(4_000, 384_000);
        let output_rate = output_rate.clamp(4_000, 384_000);
        let fir = if output_rate <= input_rate
            && input_rate.is_multiple_of(output_rate)
            && input_rate / output_rate >= 2
        {
            Some(FirDecimator::new((input_rate / output_rate) as usize))
        } else {
            None
        };
        let step = f64::from(input_rate) / f64::from(output_rate);
        Self {
            step,
            phase: 0.0,
            prev: None,
            fir,
        }
    }

    /// Append resampled samples for `input` (mono) to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if let Some(fir) = &mut self.fir {
            fir.process(input, out);
            return;
        }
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

    fn rms(samples: &[f32]) -> f32 {
        let sum: f32 = samples.iter().map(|s| s * s).sum();
        (sum / samples.len().max(1) as f32).sqrt()
    }

    #[test]
    fn downsamples_48k_to_16k() {
        let input = tone(440.0, 48_000, 1.0, 0.5);
        let mut r = Resampler::new(48_000, 16_000);
        let mut out = Vec::new();
        r.process(&input, &mut out);
        // The FIR keeps a half-window tail (~0.8 ms) as streaming latency.
        assert!((out.len() as i64 - 16_000).abs() <= 32, "len={}", out.len());
        // Peak amplitude preserved for a slow sine.
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.45 && peak < 0.55, "peak={peak}");
    }

    #[test]
    fn high_frequencies_no_longer_alias() {
        // 12 kHz at 48 kHz used to fold into the 4 kHz ASR band with the
        // unfiltered decimation; the FIR must reject it (audit M7).
        let input = tone(12_000.0, 48_000, 1.0, 0.5);
        let mut r = Resampler::new(48_000, 16_000);
        let mut out = Vec::new();
        r.process(&input, &mut out);
        assert!(rms(&out) < 0.05, "rms={}", rms(&out));
    }

    #[test]
    fn passband_stays_close_to_unity() {
        let input = tone(1_000.0, 48_000, 1.0, 0.5);
        let mut r = Resampler::new(48_000, 16_000);
        let mut out = Vec::new();
        r.process(&input, &mut out);
        let value = rms(&out);
        assert!(value > 0.30 && value < 0.40, "rms={value}");
    }

    #[test]
    fn fir_chunked_matches_whole_input() {
        let input = tone(440.0, 48_000, 0.5, 0.5);
        let mut whole = Vec::new();
        Resampler::new(48_000, 16_000).process(&input, &mut whole);

        let mut chunked = Vec::new();
        let mut r = Resampler::new(48_000, 16_000);
        for chunk in input.chunks(997) {
            r.process(chunk, &mut chunked);
        }
        assert_eq!(whole.len(), chunked.len());
        for (a, b) in whole.iter().zip(chunked.iter()) {
            assert!((a - b).abs() < 1e-4);
        }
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
    fn a_minute_at_44k_keeps_its_length_without_drift() {
        // #726: the fractional phase is carried across chunks, so a long
        // 44.1 kHz stream must not accumulate timing error.
        let input = vec![0.0f32; 44_100 * 60];
        let mut out = Vec::new();
        let mut r = Resampler::new(44_100, 16_000);
        for chunk in input.chunks(4096) {
            r.process(chunk, &mut out);
        }
        let expected = 16_000 * 60i64;
        let diff = out.len() as i64 - expected;
        assert!(
            diff.abs() <= 2,
            "len={} expected={expected} diff={diff}",
            out.len()
        );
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
