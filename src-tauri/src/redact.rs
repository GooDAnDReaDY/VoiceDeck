//! Secret redaction at the logging boundary (#403).
//!
//! Every log record, structured payload and error string can pass through
//! [`redact_text`] before leaving the process. Matching covers secret-named
//! keys in JSON, query parameters, Authorization/API-key headers, bearer
//! tokens and explicitly registered credential values. Non-secret fields and
//! audio/base64 payload fields are left untouched.

#![cfg_attr(not(test), allow(dead_code))]

use regex::Regex;
use serde_json::Value;
use std::sync::{Mutex, OnceLock};

/// Field names whose contents are opaque audio/base64 data and must not be
/// scanned as log text (false-positive protection).
const ALLOWED_FIELDS: &[&str] = &[
    "audio",
    "audio_bytes",
    "payload",
    "pcm",
    "base64",
    "bytes",
    "image",
];

const SECRET_EXACT: &[&str] = &[
    "token",
    "access_token",
    "refresh_token",
    "id_token",
    "auth_token",
    "api_key",
    "apikey",
    "api-key",
    "x-api-key",
    "x_api_key",
    "x-auth-token",
    "authorization",
    "proxy-authorization",
    "password",
    "passwd",
    "secret",
    "client_secret",
    "hf_token",
    "openai_api_key",
    "llm_api_key",
    "cookie",
    "set-cookie",
    "credential",
    "credentials",
];

const SECRET_FRAGMENTS: &[&str] = &[
    "api_key",
    "apikey",
    "api-key",
    "access_token",
    "refresh_token",
    "id_token",
    "auth_token",
    "hf_token",
    "password",
    "passwd",
    "secret",
    "authorization",
    "credential",
];

static KNOWN_SECRETS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

/// Remember a live credential so even an unlabeled log line cannot leak it.
pub fn register_secret(value: &str) {
    let value = value.trim();
    if value.len() < 8 {
        return;
    }
    let mutex = KNOWN_SECRETS.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut list) = mutex.lock() {
        if list.iter().any(|known| known == value) {
            return;
        }
        if list.len() >= 128 {
            list.remove(0);
        }
        list.push(value.to_string());
    }
}

fn replace_known_secrets(text: &str) -> String {
    let known = KNOWN_SECRETS.get_or_init(|| Mutex::new(Vec::new()));
    let Ok(list) = known.lock() else {
        return text.to_string();
    };
    let mut out = text.to_string();
    for secret in list.iter() {
        if !secret.is_empty() && out.contains(secret) {
            out = out.replace(secret, "***");
        }
    }
    out
}

/// Whether a structured field name holds a secret value.
pub fn is_secret_key(key: &str) -> bool {
    let lowered = key.trim().to_ascii_lowercase();
    if lowered.is_empty() || ALLOWED_FIELDS.contains(&lowered.as_str()) {
        return false;
    }
    if SECRET_EXACT.contains(&lowered.as_str()) {
        return true;
    }
    // max_tokens / prompt_tokens are counters, not credentials.
    if lowered == "max_tokens" || lowered.ends_with("_tokens") || lowered.ends_with("_token_count")
    {
        return false;
    }
    SECRET_FRAGMENTS
        .iter()
        .any(|fragment| lowered.contains(fragment))
        || lowered.ends_with("_token")
        || lowered == "token"
}

fn query_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)(^|[?&])((?:access[_-]?token|refresh[_-]?token|id[_-]?token|token|api[_-]?key|apikey|key|secret|client[_-]?secret|password|passwd|auth|authorization|hf[_-]?token|openai[_-]?api[_-]?key|llm[_-]?api[_-]?key)=)[^&#\s"']+"#).expect("valid query regex")
    })
}

fn bearer_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(bearer\s+)[A-Za-z0-9._~+/=-]{6,}").expect("valid bearer regex")
    })
}

fn header_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)((?:proxy-)?authorization|x-api-key|x-auth-token|api-key|cookie|set-cookie)(\s*:\s*)[^\r\n]+")
            .expect("valid header regex")
    })
}

fn keyvalue_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)("?(?:api[_-]?key|apikey|access[_-]?token|refresh[_-]?token|id[_-]?token|token|auth[_-]?token|secret|client[_-]?secret|password|passwd|hf[_-]?token|openai[_-]?api[_-]?key|llm[_-]?api[_-]?key|authorization|x[_-]?api[_-]?key|x[_-]?auth[_-]?token|proxy[_-]?authorization)"?\s*[:=]\s*)("(?:[^"\\]|\\.)*"|[^"',}\s&]+)"#).expect("valid key-value regex")
    })
}

/// Redact secrets from an arbitrary log/message string.
pub fn redact_text(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = replace_known_secrets(text);
    // Use closures for exact preservation of the matched key spelling.
    let header = header_regex();
    out = header
        .replace_all(&out, |caps: &regex::Captures| {
            format!("{}{}***", &caps[1], &caps[2])
        })
        .into_owned();
    out = bearer_regex().replace_all(&out, "${1}***").into_owned();
    out = query_regex()
        .replace_all(&out, |caps: &regex::Captures| {
            format!("{}{}***", &caps[1], &caps[2])
        })
        .into_owned();
    out = keyvalue_regex()
        .replace_all(&out, |caps: &regex::Captures| {
            let value = if caps[2].starts_with('"') {
                "\"***\""
            } else {
                "***"
            };
            format!("{}{}", &caps[1], value)
        })
        .into_owned();
    out
}

/// Redact a query string (with or without the leading `?`).
pub fn redact_query(query: &str) -> String {
    query_regex()
        .replace_all(&redact_text(query), |caps: &regex::Captures| {
            format!("{}{}***", &caps[1], &caps[2])
        })
        .into_owned()
}

/// Redact multi-line HTTP header text.
pub fn redact_headers(headers: &str) -> String {
    redact_text(headers)
}

/// Recursively redact a JSON value. Values under [`ALLOWED_FIELDS`] are kept
/// verbatim so large audio/base64 blobs are neither altered nor scanned.
pub fn redact_value(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if is_secret_key(key) {
                    *item = Value::String("***".into());
                } else if ALLOWED_FIELDS.contains(&key.to_ascii_lowercase().as_str()) {
                    continue;
                } else {
                    redact_value(item);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_value(item);
            }
        }
        Value::String(text) => {
            *text = redact_text(text);
        }
        _ => {}
    }
}

/// Convenience for loggers that receive a JSON value.
pub fn redact_json(value: &Value) -> Value {
    let mut copy = value.clone();
    redact_value(&mut copy);
    copy
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn masks_query_parameters_and_preserves_other_fields() {
        let redacted = redact_query(
            "https://api.example.com/v1?token=abc123&api_key=sk-live-999&limit=5&secret=s",
        );
        assert!(redacted.contains("token=***"));
        assert!(redacted.contains("api_key=***"));
        assert!(redacted.contains("secret=***"));
        assert!(redacted.contains("limit=5"));
        assert!(!redacted.contains("abc123"));
        assert!(!redacted.contains("sk-live-999"));
    }

    #[test]
    fn masks_headers_bearer_and_key_values() {
        let text = "Authorization: Bearer abcdef123456\nX-API-Key: key-999\nContent-Type: application/json\ntoken=xyz&ok=1 password: hunter2";
        let redacted = redact_headers(text);
        assert!(redacted.contains("Authorization: ***"), "{redacted}");
        assert!(redacted.contains("X-API-Key: ***"));
        assert!(redacted.contains("Content-Type: application/json"));
        assert!(redacted.contains("token=***"));
        assert!(redacted.contains("ok=1"));
        assert!(redacted.contains("password: ***"));
        for secret in ["abcdef123456", "key-999", "xyz", "hunter2"] {
            assert!(!redacted.contains(secret), "leaked {secret}: {redacted}");
        }
        assert!(redacted.contains("***"));

        let json_line = r#"{"Authorization": "Bearer json-bearer-secret", "X-API-Key": "json-key-secret", "note": "ok"}"#;
        let redacted_json = redact_text(json_line);
        assert!(
            !redacted_json.contains("json-bearer-secret"),
            "{redacted_json}"
        );
        assert!(
            !redacted_json.contains("json-key-secret"),
            "{redacted_json}"
        );
        assert!(redacted_json.contains("\"***\""), "{redacted_json}");
        assert!(redacted_json.contains("\"ok\""), "{redacted_json}");
    }

    #[test]
    fn masks_nested_json_fields_and_keeps_audio_allowlist() {
        let value = json!({
            "headers": {"Authorization": "Bearer foo-secret", "X-API-Key": "bar-secret"},
            "nested": [{"password": "p-secret"}, {"ok": "visible"}],
            "max_tokens": 128,
            "audio": "token=keep-this-audio-payload",
            "payload": "base64 AAAA",
            "note": "token=inline-secret"
        });
        let out = redact_json(&value);
        assert_eq!(out["headers"]["Authorization"], "***");
        assert_eq!(out["headers"]["X-API-Key"], "***");
        assert_eq!(out["nested"][0]["password"], "***");
        assert_eq!(out["nested"][1]["ok"], "visible");
        assert_eq!(out["max_tokens"], 128);
        assert_eq!(out["audio"], "token=keep-this-audio-payload");
        assert_eq!(out["payload"], "base64 AAAA");
        assert_eq!(out["note"], "token=***");
    }

    #[test]
    fn registered_live_secret_is_redacted_even_unlabeled() {
        let secret = "registered-live-secret-403-xyz";
        register_secret(secret);
        let redacted = redact_text(&format!("provider replied with {secret} unexpectedly"));
        assert!(!redacted.contains(secret));
        assert!(redacted.contains("***"));
    }

    #[test]
    fn secret_key_detection_ignores_counters_and_allowlist() {
        for key in [
            "token",
            "access_token",
            "api_key",
            "X-API-Key",
            "Authorization",
            "password",
            "client_secret",
            "hf_token",
            "openai_api_key",
            "headers",
        ] {
            if key == "headers" {
                assert!(!is_secret_key(key));
            } else {
                assert!(is_secret_key(key), "{key}");
            }
        }
        for key in [
            "max_tokens",
            "prompt_tokens",
            "tokens",
            "token_count",
            "audio",
            "payload",
            "Content-Type",
        ] {
            assert!(!is_secret_key(key), "{key}");
        }
    }

    #[test]
    fn plain_non_secret_text_is_unchanged() {
        let text = "dictation finished in 120 ms; audio=AAAA and limit=5";
        assert_eq!(redact_text(text), text);
    }
}
