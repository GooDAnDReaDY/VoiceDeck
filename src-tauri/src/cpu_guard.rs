//! CPU capability gate for the neural post-processing runtimes.
//!
//! The built-in Polish model runs on ONNX Runtime and the local assistant on
//! llama.cpp; both ship runtime-dispatched kernels and were verified on a
//! CPU without AVX2 (QEMU Nehalem and a plain SSE2 model). AVX2 is never
//! required. As a safety net the app checks the minimum x86-64 instruction
//! set before loading a neural runtime and falls back to the rule-based
//! Polish on CPUs below it, instead of risking an illegal-instruction crash.

/// Result of the CPU instruction-set check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NeuralSupport {
    Supported,
    /// x86/x86_64 CPU without SSE4.2 (pre-2008 class): rule-based Polish only.
    MissingSse42,
}

impl NeuralSupport {
    pub fn supported(self) -> bool {
        !matches!(self, Self::MissingSse42)
    }
}

fn policy(sse42: bool) -> NeuralSupport {
    if sse42 {
        NeuralSupport::Supported
    } else {
        NeuralSupport::MissingSse42
    }
}

/// Whether this CPU can load the neural post-processing runtimes.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub(crate) fn neural_support() -> NeuralSupport {
    policy(std::arch::is_x86_feature_detected!("sse4.2"))
}

/// Non-x86 builds (Apple silicon) carry the neural runtime natively.
#[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
pub(crate) fn neural_support() -> NeuralSupport {
    NeuralSupport::Supported
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_sse42_selects_the_rule_fallback_mode() {
        assert_eq!(policy(true), NeuralSupport::Supported);
        assert_eq!(policy(false), NeuralSupport::MissingSse42);
        assert!(policy(true).supported());
        assert!(!policy(false).supported());
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[test]
    fn x86_hosts_report_the_detected_sse42_policy() {
        let detected = std::arch::is_x86_feature_detected!("sse4.2");
        assert_eq!(neural_support(), policy(detected));
    }
}
