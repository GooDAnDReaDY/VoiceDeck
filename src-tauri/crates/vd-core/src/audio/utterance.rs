//! Short-utterance policy: distinguish silence/noise from a valid one-word
//! reply so the ASR path does not throw away "да", "ок" or "старт".

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UtteranceClass {
    /// No frame reached the speech threshold: safe to report "no speech".
    Silence,
    /// Audible speech shorter than the configured minimum: keep it as text
    /// and attach a `short_utterance` warning.
    ShortSpeech,
    /// Regular speech.
    Speech,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UtterancePolicy {
    /// Active-speech duration below this value is classified as short.
    pub min_speech_ms: u32,
    /// Per-frame RMS threshold (linear, 0..1) that counts as speech.
    pub speech_rms: f32,
}

impl Default for UtterancePolicy {
    fn default() -> Self {
        Self {
            min_speech_ms: 300,
            speech_rms: 0.01,
        }
    }
}

impl UtterancePolicy {
    pub fn normalized(self) -> Self {
        Self {
            min_speech_ms: self.min_speech_ms.clamp(50, 2_000),
            speech_rms: if self.speech_rms.is_finite() {
                self.speech_rms.clamp(0.001, 0.2)
            } else {
                0.01
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UtteranceAnalysis {
    pub class: UtteranceClass,
    /// Number of 10 ms frames above the speech threshold, in milliseconds.
    pub active_ms: u32,
    pub rms: f32,
    pub peak: f32,
}

/// A few milliseconds of a click or a single frame must not count as speech.
const MIN_ACTIVE_MS: u32 = 80;
const FRAME_SAMPLES_16K: usize = 160; // 10 ms at 16 kHz

pub fn analyze_utterance(samples: &[f32], policy: UtterancePolicy) -> UtteranceAnalysis {
    let policy = policy.normalized();
    if samples.is_empty() {
        return UtteranceAnalysis {
            class: UtteranceClass::Silence,
            active_ms: 0,
            rms: 0.0,
            peak: 0.0,
        };
    }
    let mut active_frames = 0u32;
    let mut total_energy = 0.0f64;
    let mut peak = 0.0f32;
    for chunk in samples.chunks(FRAME_SAMPLES_16K) {
        let mut frame_energy = 0.0f64;
        for &sample in chunk {
            total_energy += (sample as f64) * (sample as f64);
            frame_energy += (sample as f64) * (sample as f64);
            peak = peak.max(sample.abs());
        }
        let frame_rms = (frame_energy / chunk.len().max(1) as f64).sqrt() as f32;
        if frame_rms >= policy.speech_rms {
            active_frames += 1;
        }
    }
    let rms = (total_energy / samples.len() as f64).sqrt() as f32;
    let active_ms = active_frames.saturating_mul(10);
    let class = if active_ms < MIN_ACTIVE_MS {
        UtteranceClass::Silence
    } else if active_ms < policy.min_speech_ms {
        UtteranceClass::ShortSpeech
    } else {
        UtteranceClass::Speech
    };
    UtteranceAnalysis {
        class,
        active_ms,
        rms,
        peak,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(ms: u32, amp: f32) -> Vec<f32> {
        let n = 16 * ms as usize;
        (0..n)
            .map(|i| amp * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16_000.0).sin())
            .collect()
    }

    #[test]
    fn silence_and_low_noise_are_silence() {
        let policy = UtterancePolicy::default();
        let zero = vec![0.0f32; 16_000];
        assert_eq!(
            analyze_utterance(&zero, policy).class,
            UtteranceClass::Silence
        );
        let noise = vec![0.002f32; 16_000];
        assert_eq!(
            analyze_utterance(&noise, policy).class,
            UtteranceClass::Silence
        );
        let empty: Vec<f32> = Vec::new();
        assert_eq!(
            analyze_utterance(&empty, policy).class,
            UtteranceClass::Silence
        );
    }

    #[test]
    fn a_brief_click_is_still_silence() {
        let mut clip = vec![0.0f32; 1_600];
        clip.extend(tone(40, 0.3));
        clip.extend(vec![0.0f32; 1_600]);
        assert_eq!(
            analyze_utterance(&clip, UtterancePolicy::default()).class,
            UtteranceClass::Silence
        );
    }

    #[test]
    fn one_word_reply_is_short_speech_not_silence() {
        let policy = UtterancePolicy {
            min_speech_ms: 300,
            speech_rms: 0.01,
        };
        // 220 ms of a voiced pulse between two 300 ms silent margins.
        let mut clip = vec![0.0f32; 4_800];
        clip.extend(tone(220, 0.2));
        clip.extend(vec![0.0f32; 4_800]);
        let analysis = analyze_utterance(&clip, policy);
        assert_eq!(analysis.class, UtteranceClass::ShortSpeech, "{analysis:?}");
        assert!(analysis.active_ms >= 200 && analysis.active_ms < 300);
    }

    #[test]
    fn long_speech_is_regular_speech() {
        let analysis = analyze_utterance(&tone(600, 0.2), UtterancePolicy::default());
        assert_eq!(analysis.class, UtteranceClass::Speech, "{analysis:?}");
    }

    #[test]
    fn policy_is_clamped_and_non_finite_energy_falls_back() {
        let policy = UtterancePolicy {
            min_speech_ms: 1,
            speech_rms: f32::NAN,
        }
        .normalized();
        assert_eq!(policy.min_speech_ms, 50);
        assert_eq!(policy.speech_rms, 0.01);
        let policy = UtterancePolicy {
            min_speech_ms: u32::MAX,
            speech_rms: 99.0,
        }
        .normalized();
        assert_eq!(policy.min_speech_ms, 2_000);
        assert_eq!(policy.speech_rms, 0.2);
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::*;

    #[test]
    fn active_frame_boundaries_are_exact() {
        let frames = |n: usize| vec![0.2f32; FRAME_SAMPLES_16K * n];
        let policy = UtterancePolicy::default();
        let silent = analyze_utterance(&frames(7), policy);
        assert_eq!(silent.class, UtteranceClass::Silence);
        assert_eq!(silent.active_ms, 70);
        let short = analyze_utterance(&frames(8), policy);
        assert_eq!(short.class, UtteranceClass::ShortSpeech);
        assert_eq!(short.active_ms, 80);
        let almost = analyze_utterance(&frames(29), policy);
        assert_eq!(almost.class, UtteranceClass::ShortSpeech);
        let speech = analyze_utterance(&frames(30), policy);
        assert_eq!(speech.class, UtteranceClass::Speech);
        assert_eq!(speech.active_ms, 300);
        assert!((speech.rms - 0.2).abs() < 1e-5);
        assert!((speech.peak - 0.2).abs() < 1e-5);
        let custom = UtterancePolicy {
            min_speech_ms: 100,
            speech_rms: 0.01,
        };
        assert_eq!(
            analyze_utterance(&frames(9), custom).class,
            UtteranceClass::ShortSpeech
        );
        assert_eq!(
            analyze_utterance(&frames(10), custom).class,
            UtteranceClass::Speech
        );
    }

    #[test]
    fn speech_threshold_is_inclusive_and_low_energy_is_silence() {
        let policy = UtterancePolicy {
            min_speech_ms: 80,
            speech_rms: 0.2,
        };
        assert_eq!(
            analyze_utterance(&vec![0.199f32; FRAME_SAMPLES_16K * 10], policy).class,
            UtteranceClass::Silence
        );
        assert_eq!(
            analyze_utterance(&vec![0.2f32; FRAME_SAMPLES_16K * 10], policy).class,
            UtteranceClass::Speech
        );
    }
}
