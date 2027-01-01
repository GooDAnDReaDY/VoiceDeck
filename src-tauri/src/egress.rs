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

/// RFC 6761: `localhost`, `localhost.` and any name under `.localhost`
/// (with or without the trailing dot) always mean the local machine (#691).
fn is_localhost_name(domain: &str) -> bool {
    let trimmed = domain.strip_suffix('.').unwrap_or(domain);
    trimmed.eq_ignore_ascii_case("localhost")
        || trimmed.to_ascii_lowercase().ends_with(".localhost")
}

/// IPv4-mapped IPv6 (`::ffff:127.0.0.1`) reaches the IPv4 address, so it must
/// be judged by the IPv4 rules (#691).
fn ipv4_mapped(ip: &std::net::Ipv6Addr) -> Option<std::net::Ipv4Addr> {
    ip.to_ipv4_mapped()
}

fn is_loopback(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => is_localhost_name(domain),
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => match ipv4_mapped(ip) {
            Some(v4) => v4.is_loopback(),
            None => ip.is_loopback(),
        },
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

fn is_non_public_v4(ip: &std::net::Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
}

fn is_non_public(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => is_localhost_name(domain),
        Host::Ipv4(ip) => is_non_public_v4(ip),
        Host::Ipv6(ip) => match ipv4_mapped(ip) {
            Some(v4) => is_non_public_v4(&v4),
            None => {
                let segments = ip.segments();
                ip.is_loopback()
                    || ip.is_unspecified()
                    || (segments[0] & 0xfe00) == 0xfc00
                    || (segments[0] & 0xffc0) == 0xfe80
            }
        },
    }
}

/// Validate one HTTP redirect target before the next request is made.
///
/// Checking only the original URL is not enough: ureq follows redirects
/// internally, so a public HTTPS URL could bounce a download to localhost or
/// a LAN service before any post-response check runs. A public HTTPS origin
/// must stay HTTPS and must not redirect into a loopback/private address.
pub fn check_redirect(from: &str, to: &str, mode: Mode) -> Result<(), String> {
    let from_url = url::Url::parse(from).map_err(|e| format!("invalid redirect base: {e}"))?;
    let to_url = url::Url::parse(to).map_err(|e| format!("invalid redirect target: {e}"))?;
    check_endpoint(to, mode)?;
    if from_url.scheme() == "https" && to_url.scheme() != "https" {
        return Err("redirect from HTTPS to a non-HTTPS URL rejected".into());
    }
    let from_local = from_url.host().is_some_and(|host| is_loopback(&host));
    if !from_local && to_url.host().is_some_and(|host| is_non_public(&host)) {
        return Err("redirect into a local/private network rejected".into());
    }
    Ok(())
}

/// Resolve a Location header relative to the current request URL.
pub fn redirect_target(current: &str, location: &str) -> Result<String, String> {
    let base = url::Url::parse(current).map_err(|e| format!("invalid redirect base: {e}"))?;
    base.join(location.trim())
        .map(|url| url.to_string())
        .map_err(|e| format!("invalid redirect target: {e}"))
}

/// Perform a GET/HEAD request while checking every redirect hop against the
/// egress policy. The agent passed in must have redirects disabled
/// (`max_redirects(0)`) and should return 3xx as a normal response.
pub(crate) fn request_with_safe_redirects(
    agent: &ureq::Agent,
    start_url: &str,
    mode: Mode,
    head: bool,
    range_start: Option<u64>,
) -> Result<(ureq::http::Response<ureq::Body>, String), String> {
    let mut current = start_url.to_string();
    for hop in 0..=5 {
        check_endpoint(&current, mode)?;
        let mut req = if head {
            agent.head(&current)
        } else {
            agent.get(&current)
        };
        if let Some(start) = range_start.filter(|start| *start > 0) {
            if !head {
                req = req.header("Range", &format!("bytes={start}-"));
            }
        }
        let resp = req.call().map_err(|e| format!("request: {e}"))?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = resp
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| "redirect without a Location header".to_string())?;
            let next = redirect_target(&current, location)?;
            check_redirect(&current, &next, mode)?;
            current = next;
            if hop == 5 {
                return Err("too many redirects".into());
            }
            continue;
        }
        return Ok((resp, current));
    }
    Err("too many redirects".into())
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

    #[test]
    fn redirects_cannot_bounce_to_local_or_plaintext() {
        use super::{check_redirect, redirect_target};
        assert!(check_redirect(
            "https://huggingface.co/a/model.gguf",
            "https://cdn-lfs.huggingface.co/model.gguf",
            Mode::ModelDownload
        )
        .is_ok());
        assert!(check_redirect(
            "https://huggingface.co/a/model.gguf",
            "http://127.0.0.1:11434/secret",
            Mode::ModelDownload
        )
        .is_err());
        assert!(check_redirect(
            "https://huggingface.co/a/model.gguf",
            "https://10.0.0.5/secret",
            Mode::ModelDownload
        )
        .is_err());
        assert!(check_redirect(
            "http://127.0.0.1:8000/a",
            "http://127.0.0.1:8000/b",
            Mode::ModelDownload
        )
        .is_ok());
        assert_eq!(
            redirect_target("https://example.com/a/b", "/c/d.gguf").unwrap(),
            "https://example.com/c/d.gguf"
        );
    }

    #[test]
    fn mapped_ipv6_and_localhost_names_are_local() {
        // #691: an IPv4-mapped IPv6 address or a trailing-dot / subdomain
        // localhost name must not slip past the redirect guard.
        use super::{check_endpoint, check_redirect, classify_endpoint, Mode};
        for target in [
            "https://[::ffff:127.0.0.1]/secret",
            "https://[::ffff:10.0.0.5]/secret",
            "https://[::ffff:192.168.1.1]/secret",
            "https://localhost./secret",
            "https://a.localhost/secret",
            "https://a.b.localhost./secret",
        ] {
            let err = check_redirect(
                "https://huggingface.co/a/model.gguf",
                target,
                Mode::ModelDownload,
            )
            .expect_err(target);
            assert!(
                err.contains("local/private"),
                "{target}: unexpected error {err}"
            );
        }
        // Plain HTTP to a mapped loopback is rejected as non-HTTPS anyway, but
        // it still has to be recognised as loopback for local providers.
        assert!(check_redirect(
            "https://huggingface.co/a/model.gguf",
            "http://[::ffff:127.0.0.1]:11434/secret",
            Mode::ModelDownload
        )
        .is_err());
        // Local endpoints stay usable for local providers and downloads.
        assert!(classify_endpoint("http://[::ffff:127.0.0.1]:8080/v1", Mode::AiProvider).allow);
        assert!(classify_endpoint("http://localhost.:8080/v1", Mode::AiProvider).allow);
        assert!(classify_endpoint("http://a.localhost:8080/v1", Mode::AiProvider).allow);
        // A localhost name counts as loopback for the update manifest too, so
        // local update servers keep working; public hosts stay allowlisted.
        assert!(check_endpoint("https://a.localhost/latest.json", Mode::Update).is_ok());
        assert!(check_endpoint("https://evil.example/latest.json", Mode::Update).is_err());
    }
}
