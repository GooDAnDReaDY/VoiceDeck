//! Shared LLM client for post-processing, translation and assistant actions.
//!
//! The primary provider is the configured post-processing endpoint. An optional
//! fallback provider is used only for transient failures (connection, timeout,
//! 429/5xx, malformed response). Authentication and request errors are not
//! retried to avoid silently sending text to another provider.

use std::fmt;
use std::io::{BufRead, Read};
use std::sync::atomic::{AtomicU64, Ordering};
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

/// Upper bound of one assistant response, streamed or plain (#723).
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug)]
pub(crate) enum LlmError {
    /// Transient: connection, 429/5xx, malformed or empty response.
    Transient(String),
    /// The call exceeded its operation budget.
    Timeout(String),
    /// The endpoint rejected the request; retrying elsewhere would not help.
    Rejected(String),
}

impl LlmError {
    fn transient(&self) -> bool {
        matches!(self, Self::Transient(_) | Self::Timeout(_))
    }

    pub(crate) fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout(_))
    }
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transient(msg) | Self::Timeout(msg) | Self::Rejected(msg) => f.write_str(msg),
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

static SESSION_CLOUD_CONSENT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_session_cloud_consent(allowed: bool) {
    SESSION_CLOUD_CONSENT.store(allowed, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn cloud_consent_allows_settings(s: &Settings) -> bool {
    let target = primary(s);
    cloud_consent_allows(s, &target.url)
}

fn cloud_consent_allows(s: &Settings, url: &str) -> bool {
    if !crate::postprocess::is_remote_url(url) {
        return true;
    }
    match s.cloud_consent.as_deref().unwrap_or("never") {
        "always" => true,
        "session" => SESSION_CLOUD_CONSENT.load(std::sync::atomic::Ordering::Relaxed),
        _ => false,
    }
}

fn audit_cloud(provider: &str, url: &str, chars: usize, allowed: bool) {
    if !crate::postprocess::is_remote_url(url) {
        return;
    }
    let Some(dir) = crate::paths::app_data_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let _ = crate::paths::ensure_private_dir(&dir);
    let host = url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = serde_json::json!({
        "timestamp": stamp,
        "provider": provider,
        "host": host,
        "chars": chars,
        "decision": if allowed { "allowed" } else { "blocked" },
    });
    let audit_path = dir.join("cloud-audit.jsonl");
    if std::fs::metadata(&audit_path)
        .map(|meta| meta.len() > 1_000_000)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&audit_path, dir.join("cloud-audit.jsonl.1"));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&audit_path)
    {
        use std::io::Write;
        let _ = writeln!(file, "{line}");
    }
}

fn primary(s: &Settings) -> Target {
    let provider = s
        .postprocess_provider
        .clone()
        .unwrap_or_else(|| "custom".into());
    if provider == "voicedeck-local" {
        // The built-in llama.cpp server binds an ephemeral port with an
        // in-memory bearer key; resolve both from the live manager.
        if let Some((endpoint, key)) = crate::local_llm::live_server() {
            let model = s
                .postprocess_model
                .clone()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| "auto".into());
            return target(provider, endpoint, model, Some(key));
        }
    }
    // The built-in llama.cpp server can be switched in as the "custom"
    // provider (its loopback endpoint is persisted in settings). Use the
    // in-memory bearer key; the stored custom-provider key is never read
    // or overwritten by the local server.
    if let Some((endpoint, key)) = crate::local_llm::live_server() {
        if s.postprocess_url.as_deref() == Some(endpoint.as_str()) {
            let model = s
                .postprocess_model
                .clone()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| "auto".into());
            return target(provider, endpoint, model, Some(key));
        }
    }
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
    if provider == "voicedeck-local" {
        if let Some((endpoint, key)) = crate::local_llm::live_server() {
            let model = s
                .llm_fallback_model
                .clone()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| "auto".into());
            return Some(target(provider, endpoint, model, Some(key)));
        }
        return None;
    }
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

/// Cap a cleanup generation: polish never needs more than roughly three
/// times the input length plus a margin. Without a cap a CPU model could
/// wander for minutes on a short dictation.
fn max_output_tokens(user: &str) -> u32 {
    let words = user.split_whitespace().count() as u32;
    words.saturating_mul(3).saturating_add(256)
}

fn request(
    target: &Target,
    system: &str,
    user: &str,
    timeout: Duration,
    temperature: f64,
    extra: Option<&serde_json::Value>,
) -> Result<String, LlmError> {
    if let Err(reason) = crate::egress::check_endpoint(&target.url, crate::egress::Mode::AiProvider)
    {
        return Err(LlmError::Rejected(reason));
    }
    let is_anthropic = target.format == "anthropic";
    let max_tokens = max_output_tokens(user);
    let body = if is_anthropic {
        serde_json::json!({
            "model": target.model,
            "max_tokens": max_tokens,
            "temperature": temperature,
            "system": [{
                "type": "text",
                "text": system,
                "cache_control": {"type": "ephemeral"}
            }],
            "messages": [{"role": "user", "content": user}]
        })
    } else {
        serde_json::json!({
            "model": target.model,
            "max_tokens": max_tokens,
            "temperature": temperature,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user}
            ]
        })
    };
    let mut body = body;
    if let (Some(extra), Some(obj)) = (extra, body.as_object_mut()) {
        if let Some(extra_obj) = extra.as_object() {
            for (key, value) in extra_obj {
                obj.insert(key.clone(), value.clone());
            }
        }
    }

    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_per_call(Some(timeout))
            .http_status_as_error(false)
            .build(),
    );
    let mut req = agent.post(&target.url);
    req = req.header("Content-Type", "application/json");
    if is_anthropic {
        req = req.header("anthropic-version", "2023-06-01");
        if let Some(key) = target.key.as_deref() {
            req = req.header("x-api-key", key);
        }
    } else if let Some(key) = target.key.as_deref() {
        req = req.header("Authorization", &format!("Bearer {key}"));
    }

    let started = std::time::Instant::now();
    let mut resp = match req.send(&body.to_string()) {
        Ok(resp) => resp,
        Err(e) => {
            let msg = format!("{} недоступен: {e}", target.provider);
            let lower = e.to_string().to_lowercase();
            let elapsed = started.elapsed();
            if elapsed + Duration::from_millis(150) >= timeout
                || lower.contains("timed out")
                || lower.contains("timeout")
            {
                return Err(LlmError::Timeout(msg));
            }
            return Err(LlmError::Transient(msg));
        }
    };

    let status = resp.status().as_u16();
    if (300..400).contains(&status) {
        return Err(LlmError::Transient(
            "LLM endpoint redirects are not allowed".into(),
        ));
    }

    let raw = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_string()
        .map_err(|e| {
            let msg = format!("{}: ответ: {e}", target.provider);
            let lower = e.to_string().to_lowercase();
            if started.elapsed() + Duration::from_millis(150) >= timeout
                || lower.contains("timed out")
                || lower.contains("timeout")
            {
                LlmError::Timeout(msg)
            } else {
                LlmError::Transient(msg)
            }
        })?;
    if !(200..300).contains(&status) {
        // The provider error body may contain the dictated text:
        // never log it (audit M14).
        let msg = format!("{} ответил HTTP {status}", target.provider);
        return if status == 429 || status >= 500 {
            Err(LlmError::Transient(msg))
        } else {
            Err(LlmError::Rejected(msg))
        };
    }
    let v: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| LlmError::Transient(format!("{}: некорректный JSON: {e}", target.provider)))?;
    let cached = parse_cached_tokens(&v, is_anthropic);
    if cached > 0 {
        SESSION_CACHED_TOKENS.fetch_add(cached, Ordering::Relaxed);
        log::info!(
            "llm: cached prompt tokens={cached} provider={}",
            target.provider
        );
    }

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

fn extract_message_text(value: &serde_json::Value, anthropic: bool) -> String {
    if anthropic {
        value["content"]
            .as_array()
            .and_then(|parts| {
                parts
                    .iter()
                    .find(|p| p["type"].as_str() == Some("text"))
                    .and_then(|p| p["text"].as_str())
            })
            .unwrap_or("")
            .to_string()
    } else {
        value["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }
}

fn stream_delta(value: &serde_json::Value, anthropic: bool) -> Option<&str> {
    if anthropic {
        value["delta"]["text"]
            .as_str()
            .or_else(|| value["content_block"]["text"].as_str())
    } else {
        value["choices"][0]["delta"]["content"]
            .as_str()
            .or_else(|| value["choices"][0]["message"]["content"].as_str())
    }
}

/// Streaming call used by the assistant result panel (#375). Emits provider
/// chunks as they arrive; non-streaming JSON responses are emitted as one
/// chunk so the final accumulated text is always identical.
fn request_stream(
    target: &Target,
    system: &str,
    user: &str,
    timeout: Duration,
    temperature: f64,
    on_chunk: &mut dyn FnMut(&str),
    extra: Option<&serde_json::Value>,
) -> Result<String, LlmError> {
    if let Err(reason) = crate::egress::check_endpoint(&target.url, crate::egress::Mode::AiProvider)
    {
        return Err(LlmError::Rejected(reason));
    }
    let is_anthropic = target.format == "anthropic";
    let max_tokens = max_output_tokens(user);
    let body = if is_anthropic {
        serde_json::json!({
            "model": target.model,
            "max_tokens": max_tokens,
            "temperature": temperature,
            "stream": true,
            "system": [{
                "type": "text",
                "text": system,
                "cache_control": {"type": "ephemeral"}
            }],
            "messages": [{"role": "user", "content": user}]
        })
    } else {
        serde_json::json!({
            "model": target.model,
            "max_tokens": max_tokens,
            "temperature": temperature,
            "stream": true,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user}
            ]
        })
    };
    let mut body = body;
    if let (Some(extra), Some(obj)) = (extra, body.as_object_mut()) {
        if let Some(extra_obj) = extra.as_object() {
            for (key, value) in extra_obj {
                obj.insert(key.clone(), value.clone());
            }
        }
    }
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_per_call(Some(timeout))
            .http_status_as_error(false)
            .build(),
    );
    let mut req = agent.post(&target.url);
    req = req.header("Content-Type", "application/json");
    if is_anthropic {
        req = req.header("anthropic-version", "2023-06-01");
        if let Some(key) = target.key.as_deref() {
            req = req.header("x-api-key", key);
        }
    } else if let Some(key) = target.key.as_deref() {
        req = req.header("Authorization", &format!("Bearer {key}"));
    }
    let started = std::time::Instant::now();
    let resp = match req.send(&body.to_string()) {
        Ok(resp) => resp,
        Err(e) => {
            let msg = format!("{} недоступен: {e}", target.provider);
            let lower = e.to_string().to_lowercase();
            if started.elapsed() + Duration::from_millis(150) >= timeout
                || lower.contains("timed out")
                || lower.contains("timeout")
            {
                return Err(LlmError::Timeout(msg));
            }
            return Err(LlmError::Transient(msg));
        }
    };
    let status = resp.status().as_u16();
    if (300..400).contains(&status) {
        return Err(LlmError::Transient(
            "LLM endpoint redirects are not allowed".into(),
        ));
    }
    if !(200..300).contains(&status) {
        let msg = format!("{} ответил HTTP {status}", target.provider);
        return if status == 429 || status >= 500 {
            Err(LlmError::Transient(msg))
        } else {
            Err(LlmError::Rejected(msg))
        };
    }
    // The reader itself is capped (#755): read_line must never buffer more
    // than the response limit before the size check below can run.
    let mut reader = std::io::BufReader::new(
        resp.into_body()
            .into_reader()
            .take(MAX_RESPONSE_BYTES as u64 + 1),
    );
    let mut consumed = 0usize;
    let mut out = String::new();
    let mut raw_json = String::new();
    let mut saw_data = false;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).map_err(|e| {
            let msg = format!("{}: ответ: {e}", target.provider);
            let lower = e.to_string().to_lowercase();
            if started.elapsed() + Duration::from_millis(150) >= timeout
                || lower.contains("timed out")
                || lower.contains("timeout")
            {
                LlmError::Timeout(msg)
            } else {
                LlmError::Transient(msg)
            }
        })?;
        if n == 0 {
            break;
        }
        consumed += n;
        // A looping model or a hostile provider must not fill memory (#723,
        // #755): the cap counts every byte read, including a single line
        // without any newline.
        if consumed > MAX_RESPONSE_BYTES
            || out.len() + raw_json.len() + line.len() > MAX_RESPONSE_BYTES
        {
            return Err(LlmError::Rejected(format!(
                "{}: ответ превысил лимит {} КБ",
                target.provider,
                MAX_RESPONSE_BYTES / 1024
            )));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            continue;
        }
        if let Some(data) = trimmed.strip_prefix("data:") {
            let data = data.trim();
            if data == "[DONE]" {
                break;
            }
            if data.is_empty() {
                continue;
            }
            saw_data = true;
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(data) {
                if let Some(chunk) = stream_delta(&value, is_anthropic) {
                    if !chunk.is_empty() {
                        out.push_str(chunk);
                        on_chunk(chunk);
                    }
                }
            }
        } else if !saw_data {
            raw_json.push_str(&line);
        }
    }
    if !saw_data {
        let value: serde_json::Value = serde_json::from_str(raw_json.trim()).map_err(|e| {
            LlmError::Transient(format!("{}: некорректный JSON: {e}", target.provider))
        })?;
        let cached = parse_cached_tokens(&value, is_anthropic);
        if cached > 0 {
            SESSION_CACHED_TOKENS.fetch_add(cached, Ordering::Relaxed);
        }
        let text = extract_message_text(&value, is_anthropic);
        if text.trim().is_empty() {
            return Err(LlmError::Transient(format!(
                "{} вернул пустой ответ",
                target.provider
            )));
        }
        on_chunk(&text);
        return Ok(text);
    }
    if out.trim().is_empty() {
        return Err(LlmError::Transient(format!(
            "{} вернул пустой ответ",
            target.provider
        )));
    }
    Ok(out)
}

static SESSION_CACHED_TOKENS: AtomicU64 = AtomicU64::new(0);

/// Provider-specific prompt-cache usage in the current process/session (#294).
fn parse_cached_tokens(value: &serde_json::Value, anthropic: bool) -> u64 {
    if anthropic {
        value["usage"]["cache_read_input_tokens"]
            .as_u64()
            .unwrap_or(0)
            + value["usage"]["cache_creation_input_tokens"]
                .as_u64()
                .unwrap_or(0)
    } else {
        value["usage"]["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .unwrap_or(0)
    }
}

pub(crate) fn session_cached_tokens() -> u64 {
    SESSION_CACHED_TOKENS.load(Ordering::Relaxed)
}

/// Call the primary provider, then the optional fallback for transient errors.
/// True when the configured post-processing target is the built-in local
/// llama.cpp server (#748).
fn uses_local_provider(s: &Settings) -> bool {
    s.postprocess_provider.as_deref() == Some("voicedeck-local")
        || crate::local_llm::is_live_endpoint(s)
}

/// Translation-only local models must not silently answer polish or assistant
/// requests (#748).
fn reject_translator_for_general_use(s: &Settings) -> Result<(), LlmError> {
    if !uses_local_provider(s) {
        return Ok(());
    }
    if let Some(id) = s.local_llm_model.as_deref() {
        if crate::local_llm::is_translator_model(id) {
            return Err(LlmError::Rejected(
                "выбрана модель только для перевода — для очистки и ассистента выберите обычную модель в Studio → Модели SLM".into(),
            ));
        }
    }
    Ok(())
}

pub(crate) fn complete(
    system: &str,
    user: &str,
    s: &Settings,
    timeout: Duration,
    temperature: f64,
) -> Result<Reply, LlmError> {
    reject_translator_for_general_use(s)?;
    let primary = primary(s);
    if !cloud_consent_allows(s, &primary.url) {
        audit_cloud(&primary.provider, &primary.url, user.chars().count(), false);
        return Err(LlmError::Rejected(
            "cloud-consent-required: разрешите облачную обработку в Studio → Эксперт → Правила или выберите локальную модель".into(),
        ));
    }
    audit_cloud(&primary.provider, &primary.url, user.chars().count(), true);
    match request(&primary, system, user, timeout, temperature, None) {
        Ok(text) => Ok(Reply {
            text,
            provider: primary.provider,
            used_fallback: false,
        }),
        Err(err) if err.transient() => {
            let Some(fb) = fallback(s, &primary) else {
                return Err(err);
            };
            if !cloud_consent_allows(s, &fb.url) {
                audit_cloud(&fb.provider, &fb.url, user.chars().count(), false);
                return Err(err);
            }
            audit_cloud(&fb.provider, &fb.url, user.chars().count(), true);
            log::warn!(
                "llm: {} failed ({}); trying fallback {}",
                primary.provider,
                err,
                fb.provider
            );
            match request(&fb, system, user, timeout, temperature, None) {
                Ok(text) => Ok(Reply {
                    text,
                    provider: fb.provider,
                    used_fallback: true,
                }),
                Err(fb_err) => {
                    let msg = format!(
                        "{}: {err}; fallback {}: {fb_err}",
                        primary.provider, fb.provider
                    );
                    if err.is_timeout() || fb_err.is_timeout() {
                        Err(LlmError::Timeout(msg))
                    } else {
                        Err(LlmError::Transient(msg))
                    }
                }
            }
        }
        Err(err) => Err(err),
    }
}

/// Streaming variant of `complete`: emits chunks through `on_chunk` and
/// falls back only when the primary failed before emitting anything.
pub(crate) fn complete_stream(
    system: &str,
    user: &str,
    s: &Settings,
    timeout: Duration,
    temperature: f64,
    on_chunk: &mut dyn FnMut(&str),
) -> Result<Reply, LlmError> {
    reject_translator_for_general_use(s)?;
    let primary = primary(s);
    if !cloud_consent_allows(s, &primary.url) {
        audit_cloud(&primary.provider, &primary.url, user.chars().count(), false);
        return Err(LlmError::Rejected(
            "cloud-consent-required: разрешите облачную обработку в Studio → Эксперт → Правила или выберите локальную модель".into(),
        ));
    }
    audit_cloud(&primary.provider, &primary.url, user.chars().count(), true);
    let mut emitted = false;
    let first = {
        let mut cb = |chunk: &str| {
            emitted = true;
            on_chunk(chunk);
        };
        request_stream(&primary, system, user, timeout, temperature, &mut cb, None)
    };
    match first {
        Ok(text) => Ok(Reply {
            text,
            provider: primary.provider,
            used_fallback: false,
        }),
        Err(err) if err.transient() && !emitted => {
            let Some(fb) = fallback(s, &primary) else {
                return Err(err);
            };
            if !cloud_consent_allows(s, &fb.url) {
                audit_cloud(&fb.provider, &fb.url, user.chars().count(), false);
                return Err(err);
            }
            audit_cloud(&fb.provider, &fb.url, user.chars().count(), true);
            log::warn!(
                "llm: {} failed ({}); trying fallback {}",
                primary.provider,
                err,
                fb.provider
            );
            let second = {
                let mut cb = |chunk: &str| {
                    emitted = true;
                    on_chunk(chunk);
                };
                request_stream(&fb, system, user, timeout, temperature, &mut cb, None)
            };
            match second {
                Ok(text) => Ok(Reply {
                    text,
                    provider: fb.provider,
                    used_fallback: true,
                }),
                Err(fb_err) => {
                    let msg = format!(
                        "{}: {err}; fallback {}: {fb_err}",
                        primary.provider, fb.provider
                    );
                    if err.is_timeout() || fb_err.is_timeout() {
                        Err(LlmError::Timeout(msg))
                    } else {
                        Err(LlmError::Transient(msg))
                    }
                }
            }
        }
        Err(err) => Err(err),
    }
}

/// Translation with a local translation-only model (#748): greedy decoding
/// and `chat_template_kwargs.enable_thinking = false`, because hybrid-thinking
/// models (MiniTranslator, Index-Translate) otherwise spend part of the answer
/// budget on a reasoning block. Only used when the active local model is a
/// translator.
pub(crate) fn complete_translator(
    user: &str,
    s: &Settings,
    timeout: Duration,
) -> Result<Reply, LlmError> {
    let extra = serde_json::json!({"chat_template_kwargs": {"enable_thinking": false}});
    let primary = primary(s);
    if !cloud_consent_allows(s, &primary.url) {
        return Err(LlmError::Rejected("cloud-consent-required".into()));
    }
    request(&primary, "", user, timeout, 0.0, Some(&extra)).map(|text| Reply {
        text,
        provider: primary.provider,
        used_fallback: false,
    })
}

/// Streaming variant of [`complete_translator`].
pub(crate) fn complete_translator_stream(
    user: &str,
    s: &Settings,
    timeout: Duration,
    on_chunk: &mut dyn FnMut(&str),
) -> Result<Reply, LlmError> {
    let extra = serde_json::json!({"chat_template_kwargs": {"enable_thinking": false}});
    let primary = primary(s);
    if !cloud_consent_allows(s, &primary.url) {
        return Err(LlmError::Rejected("cloud-consent-required".into()));
    }
    let text = request_stream(&primary, "", user, timeout, 0.0, on_chunk, Some(&extra))?;
    Ok(Reply {
        text,
        provider: primary.provider,
        used_fallback: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    #[test]
    fn translator_models_are_rejected_for_general_llm_requests() {
        let mut s = Settings::default();
        s.postprocess_provider = Some("voicedeck-local".into());
        s.local_llm_model = Some("hy-mt3-1.8b".into());
        let err = complete("sys", "hello", &s, Duration::from_millis(50), 0.0)
            .expect_err("blocked before any request");
        assert!(matches!(
            err,
            LlmError::Rejected(ref msg) if msg.contains("только для перевода")
        ));
    }

    #[test]
    fn local_endpoint_uses_the_in_memory_key() {
        crate::local_llm::set_live_server(Some((
            "http://127.0.0.1:59999/".into(),
            "test-token".into(),
        )));
        let mut s = Settings::default();
        s.postprocess_provider = Some("custom".into());
        s.postprocess_url = Some("http://127.0.0.1:59999/".into());
        let t = primary(&s);
        assert_eq!(t.key.as_deref(), Some("test-token"));
        crate::local_llm::set_live_server(None);
    }

    #[test]
    fn cloud_consent_gate_blocks_remote_without_permission() {
        let mut s = Settings::default();
        s.postprocess_provider = Some("openai".into());
        s.postprocess_api_key = Some("sk-test".into());
        s.cloud_consent = Some("never".into());
        let err = complete("sys", "hello", &s, Duration::from_millis(50), 0.0)
            .expect_err("blocked before any request");
        assert!(matches!(
            err,
            LlmError::Rejected(ref msg) if msg.contains("cloud-consent-required")
        ));
        assert!(cloud_consent_allows(&s, "http://127.0.0.1:11434/v1"));
    }

    #[test]
    fn cloud_consent_session_scope_is_explicit() {
        let mut s = Settings::default();
        s.postprocess_provider = Some("openai".into());
        s.cloud_consent = Some("session".into());
        assert!(!cloud_consent_allows(&s, "https://api.openai.com/v1/chat"));
        set_session_cloud_consent(true);
        assert!(cloud_consent_allows(&s, "https://api.openai.com/v1/chat"));
        set_session_cloud_consent(false);
        s.cloud_consent = Some("always".into());
        assert!(cloud_consent_allows(&s, "https://api.openai.com/v1/chat"));
    }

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
    fn a_single_line_without_newlines_over_the_limit_is_rejected() {
        // #755: one unterminated line must not grow memory past the limit
        // before the size check runs.
        let body = "x".repeat(2 * 1024 * 1024 + 4096);
        let (url, _rx) = serve_once("200 OK", &body);
        let mut s = Settings::default();
        s.postprocess_provider = Some("custom".into());
        s.postprocess_url = Some(url);
        s.postprocess_model = Some("local".into());
        let error = complete_stream("sys", "user", &s, Duration::from_secs(5), 0.2, &mut |_c| {})
            .expect_err("oversized single line must fail");
        assert!(
            error.to_string().contains("лимит"),
            "unexpected error: {error}"
        );
    }

    /// A response whose body is one endless line with no newline: the server
    /// keeps sending until `total` bytes are gone or the client hangs up,
    /// and reports how much it managed to send.
    fn serve_endless(status: &str, total: usize, written: Arc<AtomicUsize>) -> String {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let status = status.to_string();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut data = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let Ok(n) = stream.read(&mut buf) else { break };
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
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if data.len() >= header_end + 4 + content_len {
                        break;
                    }
                }
            }
            // No Content-Length: the body lasts until the connection closes.
            if stream
                .write_all(
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .is_err()
            {
                return;
            }
            let chunk = vec![b'x'; 64 * 1024];
            let mut sent = 0usize;
            while sent < total {
                let n = chunk.len().min(total - sent);
                if stream.write_all(&chunk[..n]).is_err() {
                    break;
                }
                sent += n;
                written.store(sent, std::sync::atomic::Ordering::SeqCst);
            }
        });
        format!("http://{addr}/v1/chat/completions")
    }

    #[test]
    fn the_response_reader_stops_consuming_right_after_the_limit() {
        // #755, #761: the cap has to sit on the reader itself. A body that is
        // one endless line is abandoned right after the limit, so the client
        // never drains the rest of it into memory. Without the reader cap the
        // same request ends with the same "лимит" error, but only after the
        // whole 64 MB body has been consumed.
        use std::sync::atomic::Ordering;
        let written = Arc::new(AtomicUsize::new(0));
        let url = serve_endless("200 OK", 64 * 1024 * 1024, Arc::clone(&written));
        let mut s = Settings::default();
        s.postprocess_provider = Some("custom".into());
        s.postprocess_url = Some(url);
        s.postprocess_model = Some("local".into());
        let started = std::time::Instant::now();
        let error = complete_stream(
            "sys",
            "user",
            &s,
            Duration::from_secs(30),
            0.2,
            &mut |_c| {},
        )
        .expect_err("endless body must fail");
        assert!(
            error.to_string().contains("лимит"),
            "unexpected error: {error}"
        );
        let sent = written.load(Ordering::SeqCst);
        assert!(
            sent < MAX_RESPONSE_BYTES * 8,
            "client consumed {sent} bytes of an endless body in {:?}: the reader cap is gone",
            started.elapsed()
        );
    }

    #[test]
    fn a_stream_over_the_size_limit_is_rejected() {
        // #723: a looping model or hostile provider cannot fill memory.
        let chunk = "data: {\"choices\":[{\"delta\":{\"content\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}}]}

";
        let body = chunk.repeat(45_000);
        assert!(body.len() > 2 * 1024 * 1024);
        let (url, _rx) = serve_once("200 OK", &body);
        let mut s = Settings::default();
        s.postprocess_provider = Some("custom".into());
        s.postprocess_url = Some(url);
        s.postprocess_model = Some("local".into());
        let mut chunks = 0usize;
        let error = complete_stream("sys", "user", &s, Duration::from_secs(5), 0.2, &mut |_c| {
            chunks += 1;
        })
        .expect_err("oversized stream must fail");
        assert!(
            error.to_string().contains("лимит"),
            "unexpected error: {error}"
        );
        assert!(chunks > 0, "chunks before the limit were still delivered");
    }

    #[test]
    fn streaming_emits_sse_chunks_byte_for_byte() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}

data: {\"choices\":[{\"delta\":{\"content\":\"lo \\\"world\\\"\"}}]}

data: [DONE]

";
        let (url, rx) = serve_once("200 OK", body);
        let mut s = Settings::default();
        s.postprocess_provider = Some("custom".into());
        s.postprocess_url = Some(url);
        s.postprocess_model = Some("local".into());
        let mut chunks = Vec::new();
        let reply = complete_stream("sys", "user", &s, Duration::from_secs(5), 0.2, &mut |c| {
            chunks.push(c.to_string());
        })
        .expect("stream reply");
        assert_eq!(chunks, vec!["Hel", "lo \"world\""]);
        assert_eq!(reply.text, chunks.concat());
        let raw = rx.recv().expect("request");
        assert!(raw.contains("\"stream\":true"));
    }

    #[test]
    fn streaming_non_sse_json_emits_single_chunk() {
        let (url, _rx) = serve_once(
            "200 OK",
            r#"{"choices":[{"message":{"content":"plain answer"}}]}"#,
        );
        let mut s = Settings::default();
        s.postprocess_provider = Some("custom".into());
        s.postprocess_url = Some(url);
        s.postprocess_model = Some("local".into());
        let mut chunks = Vec::new();
        let reply = complete_stream("sys", "user", &s, Duration::from_secs(5), 0.2, &mut |c| {
            chunks.push(c.to_string());
        })
        .expect("reply");
        assert_eq!(chunks, vec!["plain answer"]);
        assert_eq!(reply.text, "plain answer");
    }

    #[test]
    fn prompt_cache_usage_is_parsed_per_provider() {
        let openai = serde_json::json!({"usage":{"prompt_tokens_details":{"cached_tokens":123}}});
        assert_eq!(parse_cached_tokens(&openai, false), 123);
        let anthropic = serde_json::json!({"usage":{"cache_read_input_tokens":400,"cache_creation_input_tokens":56}});
        assert_eq!(parse_cached_tokens(&anthropic, true), 456);
        assert_eq!(parse_cached_tokens(&serde_json::json!({}), false), 0);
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
        let text =
            request(&target, "system", "user", Duration::from_secs(5), 0.2, None).expect("text");
        assert_eq!(text, "anthropic-ok");
        let raw = rx.recv().expect("request");
        assert!(raw.contains("x-api-key: test-key"));
        assert!(raw.contains("anthropic-version: 2023-06-01"));
        assert!(raw.contains("\"system\""));
        assert!(raw.contains("cache_control"));
        assert!(raw.contains("ephemeral"));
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

#[cfg(test)]
mod cap_tests {
    use super::max_output_tokens;

    #[test]
    fn the_cap_scales_with_the_input_and_stays_bounded() {
        assert_eq!(max_output_tokens(""), 256);
        let long = "word ".repeat(1000);
        assert_eq!(max_output_tokens(&long), 3256);
        assert_eq!(max_output_tokens("привет мир как дела"), 268);
    }
}
