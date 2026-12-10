//! Running RMS/peak meter over a sliding window (~20 ms at 16 kHz).

pub struct LevelMeter {
    buf: Vec<f32>,
    pos: usize,
    filled: usize,
}

impl LevelMeter {
    pub fn new(window_samples: usize) -> Self {
        let n = window_samples.max(1);
        Self {
            buf: vec![0.0; n],
            pos: 0,
            filled: 0,
        }
    }

    pub fn push(&mut self, s: f32) {
        self.buf[self.pos] = s;
        self.pos = (self.pos + 1) % self.buf.len();
        self.filled = (self.filled + 1).min(self.buf.len());
    }

    /// (rms, peak) over the current window.
    pub fn level(&self) -> (f32, f32) {
        if self.filled == 0 {
            return (0.0, 0.0);
        }
        let mut sum = 0.0f64;
        let mut peak = 0.0f32;
        for &s in &self.buf[..self.filled] {
            sum += (s as f64) * (s as f64);
            peak = peak.max(s.abs());
        }
        ((sum / self.filled as f64).sqrt() as f32, peak)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_signal_gives_exact_rms() {
        let mut m = LevelMeter::new(320);
        for _ in 0..320 {
            m.push(0.5);
        }
        let (rms, peak) = m.level();
        assert!((rms - 0.5).abs() < 1e-4, "rms={rms}");
        assert!((peak - 0.5).abs() < 1e-6);
    }

    #[test]
    fn silence_is_zero() {
        let mut m = LevelMeter::new(320);
        for _ in 0..320 {
            m.push(0.0);
        }
        let (rms, peak) = m.level();
        assert_eq!(rms, 0.0);
        assert_eq!(peak, 0.0);
    }

    #[test]
    fn window_slides() {
        let mut m = LevelMeter::new(4);
        for _ in 0..4 {
            m.push(1.0);
        }
        m.push(0.0);
        let (rms, _) = m.level();
        // Three 1.0 + one 0.0 -> rms = sqrt(3/4).
        assert!((rms - (0.75f32).sqrt()).abs() < 1e-4);
    }
}
