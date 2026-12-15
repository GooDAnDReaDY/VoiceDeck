//! Outgoing request policy (#289): one pure endpoint classifier used by
//! LLM providers, model downloads, runtime packages and update manifests.
//!
//! Rules:
//! - only http/https are allowed; credentials in the URL are always rejected;
//! - path traversal segments are rejected;
//! - AI providers: https to any host (explicitly configured) or loopback http;
//! - model downloads: https to any host or loopback http;
//! - update manifests: https to the allowlist (voicedeck.dev / GitHub) or
//!   loopback http for local tests.

use url::Host;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    AiProvider,
    ModelDownload,
    Update,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub allow: bool,
    pub reason: &'static str,
    pub host: String,
}

const UPDATE_HOSTS: &[&str] = &[
    "voicedeck.dev",
    "www.voicedeck.dev",
    "github.com",
    "api.github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "raw.githubusercontent.com",
];

fn is_loopback(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    }
}

fn deny(reason: &'static str, host: String) -> Decision {
    Decision {
        allow: false,
        reason,
        host,
    }
}

fn allow(host: String) -> Decision {
    Decision {
        allow: true,
        reason: "allowed",
        host,
    }
}

pub fn classify_endpoint(raw: &str, mode: Mode) -> Decision {
    let trimmed = raw.trim();
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return deny("invalid-url", String::new());
    };
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return deny("credentials-not-allowed", host);
    }
    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return deny("scheme-not-allowed", host);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("..") || lower.contains("%2e%2e") || lower.contains("%2e.") {
        return deny("path-traversal", host);
    }
    let Some(url_host) = parsed.host() else {
        return deny("missing-host", host);
    };
    let loopback = is_loopback(&url_host);
    match mode {
        Mode::AiProvider => {
            if scheme == "https" || loopback {
                allow(host)
            } else {
                deny("plaintext-remote", host)
            }
        }
        Mode::ModelDownload => {
            if scheme == "https" || loopback {
                allow(host)
            } else {
                deny("plaintext-remote", host)
            }
        }
        Mode::Update => {
            if loopback {
                return allow(host);
            }
            if scheme != "https" {
                return deny("plaintext-remote", host);
            }
            if UPDATE_HOSTS.iter().any(|allowed| *allowed == host) {
                allow(host)
            } else {
                deny("host-not-allowed", host)
            }
        }
    }
}

pub fn check_endpoint(raw: &str, mode: Mode) -> Result<(), String> {
    let decision = classify_endpoint(raw, mode);
    if decision.allow {
        Ok(())
    } else {
        Err(format!(
            "endpoint rejected: {} ({})",
            decision.reason, decision.host
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{check_endpoint, classify_endpoint, Mode};

    #[test]
    fn endpoint_policy_table() {
        assert!(classify_endpoint("https://api.openai.com/v1/chat", Mode::AiProvider).allow);
        assert!(classify_endpoint("http://127.0.0.1:11434/v1/chat", Mode::AiProvider).allow);
        assert!(classify_endpoint("http://[::1]:1234/v1", Mode::AiProvider).allow);
        assert!(!classify_endpoint("http://api.openai.com/v1/chat", Mode::AiProvider).allow);
        assert!(!classify_endpoint("http://127.0.0.1@evil.com/v1", Mode::AiProvider).allow);
        assert!(!classify_endpoint("ftp://127.0.0.1/file", Mode::AiProvider).allow);
        assert!(!classify_endpoint("https://example.com/a/../b", Mode::AiProvider).allow);

        assert!(classify_endpoint("https://huggingface.co/model.gguf", Mode::ModelDownload).allow);
        assert!(!classify_endpoint("http://huggingface.co/model.gguf", Mode::ModelDownload).allow);
        assert!(classify_endpoint("http://localhost:8080/model.gguf", Mode::ModelDownload).allow);

        assert!(classify_endpoint("https://voicedeck.dev/latest.json", Mode::Update).allow);
        assert!(classify_endpoint("https://github.com/releases/latest.json", Mode::Update).allow);
        assert!(!classify_endpoint("https://evil.example/latest.json", Mode::Update).allow);
        assert!(classify_endpoint("http://127.0.0.1:8000/latest.json", Mode::Update).allow);
        assert!(check_endpoint("https://api.openai.com/v1", Mode::AiProvider).is_ok());
        assert!(check_endpoint("http://example.com", Mode::AiProvider).is_err());
    }
}
