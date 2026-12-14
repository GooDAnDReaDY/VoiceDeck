//! Session-local ASR throughput statistics (#285).
//!
//! RTF is inference time divided by processed audio duration, measured inside
//! the worker (not wall-clock around the queue or the UI). The buffer stays in
//! memory, is bounded, and is exposed through diagnostics and the loopback API.

use std::sync::Mutex;

#[derive(Clone, Debug)]
struct Sample {
    audio_ms: u64,
    infer_ms: u64,
    model: String,
}

static SAMPLES: Mutex<Vec<Sample>> = Mutex::new(Vec::new());
const MAX_SAMPLES: usize = 500;

#[derive(Clone, Debug, serde::Serialize)]
pub struct AsrStats {
    pub count: usize,
    pub audio_secs: f64,
    pub inference_secs: f64,
    pub rtf_p50: f64,
    pub rtf_p95: f64,
    pub rtf_max: f64,
    pub rtf_ok: bool,
    pub last_model: String,
}

/// Record one inference: audio duration and worker-side inference time in ms.
pub fn record(audio_ms: u64, infer_ms: u64, model: &str) {
    if audio_ms == 0 {
        return;
    }
    if let Ok(mut samples) = SAMPLES.lock() {
        if samples.len() >= MAX_SAMPLES {
            samples.remove(0);
        }
        let model = std::path::Path::new(model)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| model.to_string());
        samples.push(Sample {
            audio_ms,
            infer_ms,
            model,
        });
    }
}

/// Aggregate the current in-memory session.
pub fn snapshot() -> AsrStats {
    let samples = SAMPLES.lock().map(|s| s.clone()).unwrap_or_default();
    aggregate(&samples)
}

fn aggregate(samples: &[Sample]) -> AsrStats {
    let mut rtf: Vec<f64> = samples
        .iter()
        .filter(|s| s.audio_ms > 0)
        .map(|s| s.infer_ms as f64 / s.audio_ms as f64)
        .collect();
    if rtf.is_empty() {
        return AsrStats {
            count: 0,
            audio_secs: 0.0,
            inference_secs: 0.0,
            rtf_p50: 0.0,
            rtf_p95: 0.0,
            rtf_max: 0.0,
            rtf_ok: true,
            last_model: String::new(),
        };
    }
    rtf.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let audio_ms: u64 = samples.iter().map(|s| s.audio_ms).sum();
    let infer_ms: u64 = samples.iter().map(|s| s.infer_ms).sum();
    let last_model = samples.last().map(|s| s.model.clone()).unwrap_or_default();
    let p50 = percentile(&rtf, 50.0);
    let p95 = percentile(&rtf, 95.0);
    AsrStats {
        count: rtf.len(),
        audio_secs: audio_ms as f64 / 1000.0,
        inference_secs: infer_ms as f64 / 1000.0,
        rtf_p50: p50,
        rtf_p95: p95,
        rtf_max: *rtf.last().unwrap_or(&0.0),
        // The flag is conservative: p95 under 1.0 means the model keeps up
        // with real time for almost every request.
        rtf_ok: p95 < 1.0,
        last_model,
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    let index = rank.saturating_sub(1).min(sorted.len() - 1);
    sorted[index]
}

#[cfg(test)]
mod tests {
    use super::{aggregate, Sample};

    fn sample(audio: u64, infer: u64) -> Sample {
        Sample {
            audio_ms: audio,
            infer_ms: infer,
            model: "test".into(),
        }
    }

    #[test]
    fn empty_session_is_ok() {
        let stats = aggregate(&[]);
        assert_eq!(stats.count, 0);
        assert!(stats.rtf_ok);
    }

    #[test]
    fn aggregates_p50_p95_and_max() {
        let samples: Vec<Sample> = (1..=20).map(|i| sample(1000, i * 100)).collect();
        let stats = aggregate(&samples);
        assert_eq!(stats.count, 20);
        assert_eq!(stats.audio_secs, 20.0);
        assert!((stats.rtf_p50 - 1.0).abs() < 0.06);
        assert!((stats.rtf_p95 - 1.9).abs() < 0.06);
        assert!((stats.rtf_max - 2.0).abs() < 0.06);
        assert!(!stats.rtf_ok);
    }

    #[test]
    fn single_sample_is_both_percentiles() {
        let stats = aggregate(&[sample(2000, 500)]);
        assert_eq!(stats.count, 1);
        assert!((stats.rtf_p50 - 0.25).abs() < 1e-9);
        assert!((stats.rtf_p95 - 0.25).abs() < 1e-9);
        assert!(stats.rtf_ok);
    }

    #[test]
    fn zero_audio_samples_are_ignored() {
        assert_eq!(aggregate(&[sample(0, 100)]).count, 0);
    }
}
