//! Shared LLM client for post-processing, translation and assistant actions.
//!
//! The primary provider is the configured post-processing endpoint. An optional
//! fallback provider is used only for transient failures (connection, timeout,
//! 429/5xx, malformed response). Authentication and request errors are not
//! retried to avoid silently sending text to another provider.

use std::fmt;
use std::time::Duration;

use crate::settings::Settings;

#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub provider: String,
    pub url: String,
    pub model: String,
    pub format: &'static str,
    pub key: Option<String>,
}

#[derive(Debug)]
pub(crate) enum LlmError {
    /// Transient: connection, timeout, 429/5xx, malformed or empty response.
    Transient(String),
    /// The endpoint rejected the request; retrying elsewhere would not help.
    Rejected(String),
}

impl LlmError {
    fn transient(&self) -> bool {
        matches!(self, Self::Transient(_))
    }
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transient(msg) | Self::Rejected(msg) => f.write_str(msg),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Reply {
    pub text: String,
    pub provider: String,
    pub used_fallback: bool,
}

fn target(provider: String, url: String, model: String, key: Option<String>) -> Target {
    let format = crate::postprocess::preset(&provider).format;
    Target {
        provider,
        url,
        model,
        format,
        key,
    }
}

fn primary(s: &Settings) -> Target {
    let provider = s
        .postprocess_provider
        .clone()
        .unwrap_or_else(|| "custom".into());
    let p = crate::postprocess::preset(&provider);
    let url = s
        .postprocess_url
        .clone()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| p.url.to_string());
    let model = s
        .postprocess_model
        .clone()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| p.model.to_string());
    let key = crate::secrets::get_llm_key_for(&provider);
    target(provider, url, model, key)
}

fn fallback(s: &Settings, primary: &Target) -> Option<Target> {
    if !s.llm_fallback_enabled.unwrap_or(false) {
        return None;
    }
    let provider = s
        .llm_fallback_provider
        .clone()
        .filter(|p| !p.trim().is_empty())?;
    let p = crate::postprocess::preset(&provider);
    let url = s
        .llm_fallback_url
        .clone()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| p.url.to_string());
    let model = s
        .llm_fallback_model
        .clone()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| p.model.to_string());
    if provider == primary.provider && url == primary.url && model == primary.model {
        return None;
    }
    let key = crate::secrets::get_llm_key_for(&provider);
    Some(target(provider, url, model, key))
}

fn request(
    target: &Target,
    system: &str,
    user: &str,
    timeout: Duration,
    temperature: f64,
) -> Result<String, LlmError> {
    if !crate::postprocess::endpoint_allows_key(&target.url) {
        return Err(LlmError::Transient(
            "LLM endpoint must use HTTPS (or loopback HTTP)".into(),
        ));
    }
    let is_anthropic = target.format == "anthropic";
    let body = if is_anthropic {
        serde_json::json!({
            "model": target.model,
            "max_tokens": 4096,
            "temperature": temperature,
            "system": system,
            "messages": [{"role": "user", "content": user}]
        })
    } else {
        serde_json::json!({
            "model": target.model,
            "temperature": temperature,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user}
            ]
        })
    };

    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(timeout)
        .build();
    let mut req = agent.post(&target.url);
    req = req.set("Content-Type", "application/json");
    if is_anthropic {
        req = req.set("anthropic-version", "2023-06-01");
        if let Some(key) = target.key.as_deref() {
            req = req.set("x-api-key", key);
        }
    } else if let Some(key) = target.key.as_deref() {
        req = req.set("Authorization", &format!("Bearer {key}"));
    }

    let resp = match req.send_string(&body.to_string()) {
        Ok(resp) if (300..400).contains(&resp.status()) => {
            return Err(LlmError::Transient(
                "LLM endpoint redirects are not allowed".into(),
            ));
        }
        Ok(resp) => resp,
        Err(ureq::Error::Status(code, resp)) => {
            let detail = resp.into_string().unwrap_or_default();
            let detail = detail.trim();
            let detail = detail.chars().take(300).collect::<String>();
            let msg = format!(
                "{} ответил HTTP {code}{}",
                target.provider,
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            );
            return if code == 429 || code >= 500 {
                Err(LlmError::Transient(msg))
            } else {
                Err(LlmError::Rejected(msg))
            };
        }
        Err(ureq::Error::Transport(e)) => {
            return Err(LlmError::Transient(format!(
                "{} недоступен: {e}",
                target.provider
            )));
        }
    };

    let raw = resp
        .into_string()
        .map_err(|e| LlmError::Transient(format!("{}: ответ: {e}", target.provider)))?;
    let v: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| LlmError::Transient(format!("{}: некорректный JSON: {e}", target.provider)))?;

    let out = if is_anthropic {
        v["content"]
            .as_array()
            .and_then(|parts| {
                parts
                    .iter()
                    .find(|p| p["type"].as_str() == Some("text"))
                    .and_then(|p| p["text"].as_str())
            })
            .unwrap_or("")
            .trim()
            .to_string()
    } else {
        v["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string()
    };
    if out.is_empty() {
        return Err(LlmError::Transient(format!(
            "{} вернул пустой ответ",
            target.provider
        )));
    }
    Ok(out)
}

/// Call the primary provider, then the optional fallback for transient errors.
pub(crate) fn complete(
    system: &str,
    user: &str,
    s: &Settings,
    timeout: Duration,
    temperature: f64,
) -> Result<Reply, LlmError> {
    let primary = primary(s);
    match request(&primary, system, user, timeout, temperature) {
        Ok(text) => Ok(Reply {
            text,
            provider: primary.provider,
            used_fallback: false,
        }),
        Err(err) if err.transient() => {
            let Some(fb) = fallback(s, &primary) else {
                return Err(err);
            };
            log::warn!(
                "llm: {} failed ({}); trying fallback {}",
                primary.provider,
                err,
                fb.provider
            );
            match request(&fb, system, user, timeout, temperature) {
                Ok(text) => Ok(Reply {
                    text,
                    provider: fb.provider,
                    used_fallback: true,
                }),
                Err(fb_err) => Err(LlmError::Transient(format!(
                    "{}: {err}; fallback {}: {fb_err}",
                    primary.provider, fb.provider
                ))),
            }
        }
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_is_disabled_by_default() {
        let s = Settings::default();
        let primary = primary(&s);
        assert!(fallback(&s, &primary).is_none());
    }

    #[test]
    fn fallback_uses_provider_preset_defaults() {
        let mut s = Settings::default();
        s.llm_fallback_enabled = Some(true);
        s.llm_fallback_provider = Some("openai".into());
        let primary = primary(&s);
        let fb = fallback(&s, &primary).expect("fallback");
        assert_eq!(fb.provider, "openai");
        assert_eq!(fb.format, "openai");
        assert!(fb.url.starts_with("https://api.openai.com/"));
        assert_eq!(fb.model, "gpt-4o-mini");
    }

    #[test]
    fn fallback_skips_identical_endpoint() {
        let mut s = Settings::default();
        s.llm_fallback_enabled = Some(true);
        s.llm_fallback_provider = Some("custom".into());
        let primary = primary(&s);
        s.llm_fallback_url = Some(primary.url.clone());
        s.llm_fallback_model = Some(primary.model.clone());
        assert!(fallback(&s, &primary).is_none());
    }
    fn serve_once(status: &str, body: &str) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (tx, rx) = std::sync::mpsc::channel();
        let status = status.to_string();
        let body = body.to_string();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut data = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = stream.read(&mut buf).expect("read");
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                if let Some(header_end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&data[..header_end]);
                    let content_len = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            if name.eq_ignore_ascii_case("content-length") {
                                value.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    if data.len() >= header_end + 4 + content_len {
                        break;
                    }
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&data).to_string());
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        });
        (format!("http://{addr}/v1/chat/completions"), rx)
    }

    #[test]
    fn anthropic_request_uses_messages_format() {
        let (url, rx) = serve_once(
            "200 OK",
            r#"{"content":[{"type":"text","text":"anthropic-ok"}]}"#,
        );
        let target = Target {
            provider: "anthropic".into(),
            url,
            model: "claude-test".into(),
            format: "anthropic",
            key: Some("test-key".into()),
        };
        let text = request(&target, "system", "user", Duration::from_secs(5), 0.2).expect("text");
        assert_eq!(text, "anthropic-ok");
        let raw = rx.recv().expect("request");
        assert!(raw.contains("x-api-key: test-key"));
        assert!(raw.contains("anthropic-version: 2023-06-01"));
        assert!(raw.contains("\"system\""));
    }

    #[test]
    fn transient_primary_uses_fallback() {
        let (primary_url, _primary_rx) =
            serve_once("500 Internal Server Error", r#"{"error":"down"}"#);
        let (fallback_url, _fallback_rx) = serve_once(
            "200 OK",
            r#"{"choices":[{"message":{"content":"fallback-ok"}}]}"#,
        );
        let mut s = Settings::default();
        s.postprocess_provider = Some("custom".into());
        s.postprocess_url = Some(primary_url);
        s.postprocess_model = Some("primary".into());
        s.llm_fallback_enabled = Some(true);
        s.llm_fallback_provider = Some("openai".into());
        s.llm_fallback_url = Some(fallback_url);
        s.llm_fallback_model = Some("fallback".into());
        let reply = complete("sys", "user", &s, Duration::from_secs(5), 0.2).expect("reply");
        assert_eq!(reply.text, "fallback-ok");
        assert!(reply.used_fallback);
        assert_eq!(reply.provider, "openai");
    }
}
