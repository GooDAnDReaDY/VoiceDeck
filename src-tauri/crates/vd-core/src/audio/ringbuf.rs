//! Accumulating capture store with a rolling tail buffer (extra audio
//! captured past the stop signal, Handy-style `extra_recording_buffer_ms`).

use std::collections::VecDeque;

pub struct CaptureStore {
    all: Vec<f32>,
    tail: VecDeque<f32>,
    tail_cap: usize,
    max_samples: Option<usize>,
    truncated: bool,
}

impl CaptureStore {
    pub fn with_tail(tail_samples: usize) -> Self {
        Self::with_limit(tail_samples, None)
    }

    pub fn with_limit(tail_samples: usize, max_samples: Option<usize>) -> Self {
        Self {
            all: Vec::new(),
            tail: VecDeque::with_capacity(tail_samples.max(1)),
            tail_cap: tail_samples.max(1),
            max_samples,
            truncated: false,
        }
    }

    pub fn tail_capacity(&self) -> usize {
        self.tail_cap
    }

    pub fn max_samples(&self) -> Option<usize> {
        self.max_samples
    }

    pub fn extend(&mut self, samples: &[f32]) {
        if self.truncated {
            return;
        }
        let accepted = if let Some(max) = self.max_samples {
            let remaining = max.saturating_sub(self.all.len());
            if samples.len() > remaining {
                self.truncated = true;
                remaining
            } else {
                samples.len()
            }
        } else {
            samples.len()
        };
        self.all.extend_from_slice(&samples[..accepted]);
        for &s in &samples[..accepted] {
            if self.tail.len() == self.tail_cap {
                self.tail.pop_front();
            }
            self.tail.push_back(s);
        }
    }

    pub fn limit_reached(&self) -> bool {
        self.truncated
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// The last `tail_capacity()` samples (for post-stop padding).
    pub fn tail_snapshot(&self) -> Vec<f32> {
        self.tail.iter().copied().collect()
    }

    pub fn drain(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_stops_growth_and_reports_truncation() {
        let mut s = CaptureStore::with_limit(2, Some(5));
        s.extend(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
        assert_eq!(s.len(), 5);
        assert!(s.limit_reached());
        s.extend(&[8.0]);
        assert_eq!(s.len(), 5);
        assert_eq!(s.drain(), vec![1.0, 2.0, 3.0, 4.0, 5.0]);
    }

    #[test]
    fn tail_keeps_only_capacity() {
        let mut s = CaptureStore::with_tail(8);
        let data: Vec<f32> = (0..20).map(|i| i as f32).collect();
        s.extend(&data);
        assert_eq!(s.len(), 20);
        let tail = s.tail_snapshot();
        assert_eq!(tail, (12..20).map(|i| i as f32).collect::<Vec<f32>>());
        let drained = s.drain();
        assert_eq!(drained.len(), 20);
        assert!(s.is_empty());
    }
}
