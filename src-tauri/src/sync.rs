//! LAN sync (#51): a high-entropy pairing code maps an encrypted settings
//! payload on the relay. The relay sees a one-way lookup id and the AEAD
//! container, not the code. Only user preferences travel; API keys, model
//! paths, post-processing endpoints and audio stay local.

use std::time::Duration;

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit};
use argon2::password_hash::{phc::PasswordHash, PasswordHasher};
use argon2::Argon2;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::Emitter;

use crate::app_modes::AppMode;
use crate::settings::{self, Settings};
use crate::snippets::Snippet;

const DEFAULT_RELAY: &str = "";
const SYNC_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const SYNC_CODE_LEN: usize = 12;

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct SyncPayload {
    pub custom_words: Vec<String>,
    pub snippets: Vec<Snippet>,
    pub app_modes: Vec<AppMode>,
    pub remove_fillers: bool,
    #[serde(default)]
    pub custom_filler_words: Vec<String>,
    #[serde(default)]
    pub word_correction_threshold: Option<f32>,
    pub trailing_space: bool,
    pub voice_commands: bool,
    pub assistant_voice_commands: bool,
    pub auto_route: bool,
    pub island_position: String,
    pub translate_to_english: bool,
    pub translate_to: String,
    pub translate_from: String,
    pub translate_style: String,
    pub postprocess_model: String,
    pub postprocess_style: String,
    pub theme: String,
}

fn relay(s: &Settings) -> String {
    s.sync_relay_url
        .clone()
        .unwrap_or_else(|| DEFAULT_RELAY.into())
        .trim()
        .trim_end_matches('/')
        .to_string()
}

fn normalize_code(raw: &str) -> Option<String> {
    let normalized: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if normalized.len() == SYNC_CODE_LEN && normalized.bytes().all(|b| SYNC_ALPHABET.contains(&b)) {
        return Some(normalized);
    }
    // The legacy 9-digit numeric code (about 2^30 variants) is no longer
    // accepted: it is brute-forceable offline against a captured relay
    // envelope. Devices paired before 0.2.3 simply generate a new code.
    None
}

fn format_code(code: &str) -> String {
    if code.len() == SYNC_CODE_LEN {
        format!("{}-{}-{}", &code[0..4], &code[4..8], &code[8..12])
    } else {
        code.to_string()
    }
}

fn generate_code() -> String {
    let mut rng = rand::thread_rng();
    (0..SYNC_CODE_LEN)
        .map(|_| {
            let idx = rng.gen_range(0..SYNC_ALPHABET.len());
            SYNC_ALPHABET[idx] as char
        })
        .collect()
}

fn lookup_id(code: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"voicedeck-sync-id-v1:");
    hasher.update(code.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn sync_path(code: &str) -> String {
    // The raw pairing code must never appear in a relay URL
    // (audit 0.1.113).
    format!("/sync/{}", lookup_id(code))
}

const SYNC_MAX_WORDS: usize = 2000;
const SYNC_MAX_WORD_LEN: usize = crate::dictionary::MAX_ENTRY_CHARS;
const SYNC_MAX_WORDS_CHARS: usize = 256_000;
const SYNC_MAX_SNIPPETS: usize = 200;
const SYNC_MAX_FILLERS: usize = 500;
const SYNC_MAX_MODES: usize = 200;
const SYNC_MAX_TEXT: usize = 4096;
/// Wire limit for one sealed envelope, shared by push and pull (#584).
const SYNC_MAX_ENVELOPE_BYTES: usize = 2 * 1024 * 1024;

fn cap_text(mut value: String, max: usize) -> String {
    if value.chars().count() > max {
        value = value.chars().take(max).collect();
    }
    value
}

fn payload_from(s: &Settings) -> SyncPayload {
    SyncPayload {
        custom_words: s.custom_words.clone().unwrap_or_default(),
        snippets: s.snippets.clone().unwrap_or_default(),
        // Site profiles are local by contract: never send their fields on the
        // wire (including a device's own snapshot) (#597).
        app_modes: s
            .app_modes
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter(|mode| !mode.is_domain())
            .collect(),
        remove_fillers: s.remove_fillers.unwrap_or(true),
        custom_filler_words: s.custom_filler_words.clone().unwrap_or_default(),
        word_correction_threshold: Some(
            s.word_correction_threshold
                .unwrap_or(crate::engine_manager::DEFAULT_WORD_CORRECTION_THRESHOLD),
        ),
        trailing_space: s.trailing_space.unwrap_or(false),
        voice_commands: s.voice_commands.unwrap_or(true),
        assistant_voice_commands: s
            .ai_commands
            .unwrap_or_else(|| s.assistant_voice_commands.unwrap_or(true)),
        auto_route: s.auto_route.unwrap_or(false),
        island_position: s.island_position.clone().unwrap_or_else(|| "bottom".into()),
        translate_to_english: s.translate_to_english.unwrap_or(false),
        translate_to: s.translate_to.clone().unwrap_or_else(|| "en".into()),
        translate_from: s.translate_from.clone().unwrap_or_else(|| "auto".into()),
        translate_style: s
            .translate_style
            .clone()
            .unwrap_or_else(|| "neutral".into()),
        postprocess_model: s.postprocess_model.clone().unwrap_or_default(),
        postprocess_style: s
            .postprocess_style
            .clone()
            .unwrap_or_else(|| "clean".into()),
        theme: s.theme.clone().unwrap_or_else(|| "dark".into()),
    }
}

fn merge(s: &mut Settings, p: SyncPayload) {
    // A pulled payload is untrusted input: cap counts and string lengths so a
    // crafted envelope cannot balloon settings or the per-dictation scans
    // (audit 0.1.113).
    let mut words = s.custom_words.clone().unwrap_or_default();
    let mut total_chars: usize = words.iter().map(|w| w.chars().count()).sum();
    for w in p.custom_words {
        if words.len() >= SYNC_MAX_WORDS {
            break;
        }
        let w = cap_text(w, SYNC_MAX_WORD_LEN);
        let chars = w.chars().count();
        if total_chars.saturating_add(chars) > SYNC_MAX_WORDS_CHARS {
            break;
        }
        if !w.is_empty() && !words.iter().any(|x| x.eq_ignore_ascii_case(&w)) {
            total_chars += chars;
            words.push(w);
        }
    }
    s.custom_words = Some(words);

    let mut snippets = s.snippets.clone().unwrap_or_default();
    for mut inc in p.snippets.into_iter().take(SYNC_MAX_SNIPPETS) {
        inc.trigger = cap_text(inc.trigger, SYNC_MAX_WORD_LEN);
        inc.replacement = cap_text(inc.replacement, SYNC_MAX_TEXT);
        if inc.trigger.is_empty() {
            continue;
        }
        if let Some(existing) = snippets
            .iter_mut()
            .find(|x| x.trigger.eq_ignore_ascii_case(&inc.trigger))
        {
            *existing = inc;
        } else {
            snippets.push(inc);
        }
    }
    s.snippets = Some(snippets);

    // Keep pre-existing local site profiles unchanged; only ordinary app
    // rules are replaced by the synced set (so removed peer rules are still
    // pruned) and incoming domain profiles are ignored (#597).
    let mut synced_modes: Vec<AppMode> = s
        .app_modes
        .clone()
        .unwrap_or_default()
        .into_iter()
        .filter(|mode| mode.is_domain())
        .collect();
    for mode in p.app_modes.into_iter().take(SYNC_MAX_MODES) {
        // Site profiles are local for now (sync of site rules is out of scope).
        if mode.is_domain() {
            continue;
        }
        let mut mode = mode;
        // Synced rules may change formatting text, but must never
        // enable LLM egress, direct paste or automatic Enter.
        mode.formatting_enabled = Some(false);
        mode.paste_method = None;
        mode.auto_submit = None;
        mode.auto_submit_key = None;
        mode.post_insert = None;
        mode.match_type = None;
        mode.bundle_ids.clear();
        mode.host_patterns.clear();
        mode.path_prefix = None;
        mode.match_ = cap_text(mode.match_, 256);
        if let Some(style) = mode.style.take() {
            mode.style = Some(cap_text(style, SYNC_MAX_WORD_LEN));
        }
        if let Some(prompt_id) = mode.prompt_id.take() {
            mode.prompt_id = Some(cap_text(prompt_id, SYNC_MAX_WORD_LEN));
        }
        synced_modes.push(mode);
    }
    s.app_modes = Some(synced_modes);
    s.remove_fillers = Some(p.remove_fillers);
    s.custom_filler_words = Some(
        p.custom_filler_words
            .into_iter()
            .take(SYNC_MAX_FILLERS)
            .map(|w| cap_text(w, SYNC_MAX_WORD_LEN))
            .filter(|w| !w.is_empty())
            .collect(),
    );
    if let Some(threshold) = p.word_correction_threshold {
        s.word_correction_threshold = Some(threshold.clamp(0.05, 0.5));
    }
    s.trailing_space = Some(p.trailing_space);
    s.voice_commands = Some(p.voice_commands);
    s.assistant_voice_commands = Some(p.assistant_voice_commands);
    s.ai_commands = Some(p.assistant_voice_commands);
    s.auto_route = Some(p.auto_route);
    s.island_position = Some(if p.island_position.eq_ignore_ascii_case("top") {
        "top".to_string()
    } else {
        "bottom".to_string()
    });
    s.translate_to_english = Some(p.translate_to_english);
    s.translate_to = Some(cap_text(p.translate_to, SYNC_MAX_WORD_LEN));
    s.translate_from = Some(cap_text(p.translate_from, SYNC_MAX_WORD_LEN));
    s.translate_style = Some(cap_text(p.translate_style, SYNC_MAX_TEXT));
    s.postprocess_model = Some(cap_text(p.postprocess_model, SYNC_MAX_WORD_LEN));
    s.postprocess_style = Some(cap_text(p.postprocess_style, SYNC_MAX_TEXT));
    s.theme = Some(cap_text(p.theme, 16));
}

#[derive(Serialize, Deserialize)]
struct SyncEnvelope {
    v: u8,
    salt: String,
    nonce: String,
    data: String,
    /// Unix seconds when the envelope was sealed; older envelopes are
    /// rejected so a captured payload cannot roll settings back.
    #[serde(default)]
    ts: u64,
}

/// Derive the AEAD key from the pairing code. The output is pinned by
/// `derive_key_matches_the_pinned_vector`: changing parameters or the
/// derivation call would silently break sync with older builds.
fn derive_key(code: &str, salt: &[u8]) -> Result<[u8; 32], String> {
    let hash: PasswordHash = Argon2::default()
        .hash_password_with_salt(code.as_bytes(), salt)
        .map_err(|e| format!("derive key: {e}"))?;
    let out = hash
        .hash
        .ok_or_else(|| "derive key: no output".to_string())?;
    out.as_bytes()
        .try_into()
        .map_err(|_| "derive key: unexpected output length".to_string())
}

/// Current envelope version. Version 2 authenticates the header (version
/// and timestamp) as AEAD associated data, so a tampered `ts` no longer
/// decrypts (#696).
const ENVELOPE_VERSION: u8 = 2;

fn envelope_aad(v: u8, ts: u64) -> [u8; 17] {
    let mut aad = [0u8; 17];
    aad[..8].copy_from_slice(b"vdsync-v");
    aad[8] = v;
    aad[9..].copy_from_slice(&ts.to_be_bytes());
    aad
}

fn seal(code: &str, plaintext: &[u8]) -> Result<SyncEnvelope, String> {
    let salt: [u8; 16] = rand::random();
    let nonce: [u8; 12] = rand::random();
    let key = derive_key(code, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?;
    let ts = now_secs();
    let aad = envelope_aad(ENVELOPE_VERSION, ts);
    let ciphertext = cipher
        .encrypt(
            aes_gcm::Nonce::from_slice(&nonce),
            aes_gcm::aead::Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|e| format!("encrypt: {e}"))?;
    Ok(SyncEnvelope {
        v: ENVELOPE_VERSION,
        salt: B64.encode(salt),
        nonce: B64.encode(nonce),
        data: B64.encode(ciphertext),
        ts,
    })
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn open(code: &str, envelope: &SyncEnvelope) -> Result<Vec<u8>, String> {
    if envelope.v != ENVELOPE_VERSION {
        // Version 1 did not authenticate its timestamp (#696): it is no
        // longer accepted; both devices need the updated build.
        return Err("sync: envelope version is not supported; update both devices".into());
    }
    if envelope.ts == 0 {
        return Err("sync: envelope without a timestamp; update both devices".into());
    }
    // Allow generous clock skew, but never accept months-old replays.
    if now_secs().abs_diff(envelope.ts) > 48 * 3600 {
        return Err("sync: envelope expired; check the device clocks".into());
    }
    let salt = B64
        .decode(&envelope.salt)
        .map_err(|e| format!("salt: {e}"))?;
    let nonce = B64
        .decode(&envelope.nonce)
        .map_err(|e| format!("nonce: {e}"))?;
    let data = B64
        .decode(&envelope.data)
        .map_err(|e| format!("data: {e}"))?;
    if nonce.len() != 12 {
        return Err("sync: bad nonce".into());
    }
    let key = derive_key(code, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?;
    let aad = envelope_aad(envelope.v, envelope.ts);
    cipher
        .decrypt(
            aes_gcm::Nonce::from_slice(&nonce),
            aes_gcm::aead::Payload {
                msg: data.as_ref(),
                aad: &aad,
            },
        )
        .map_err(|_| "sync: authentication failed (wrong code or corrupted payload)".to_string())
}

fn validate_sync_envelope_size(len: usize) -> Result<(), String> {
    if len > SYNC_MAX_ENVELOPE_BYTES {
        Err(format!(
            "sync payload is too large: {len} bytes (limit {SYNC_MAX_ENVELOPE_BYTES} bytes)"
        ))
    } else {
        Ok(())
    }
}

fn build_envelope_body(payload: &SyncPayload, code: &str) -> Result<String, String> {
    let plaintext = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    let envelope = seal(code, &plaintext)?;
    let body = serde_json::to_string(&envelope).map_err(|e| e.to_string())?;
    validate_sync_envelope_size(body.len())?;
    Ok(body)
}

fn push(s: &Settings, code: &str) -> Result<(), String> {
    let code = normalize_code(code).ok_or("sync: invalid pairing code")?;
    let relay = relay(s);
    if relay.is_empty() {
        return Err("relay не настроен: укажите адрес sync-сервера".into());
    }
    let body = build_envelope_body(&payload_from(s), &code)?;
    let url = format!("{relay}{}", sync_path(&code));
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .build(),
    );
    let resp = agent
        .put(&url)
        .header("Content-Type", "application/json")
        .send(&body)
        .map_err(|e| format!("relay недоступен: {e}"))?;
    if resp.status().as_u16() >= 300 {
        return Err(format!("relay ответил {}", resp.status()));
    }
    Ok(())
}

fn pull(s: &Settings, code: &str) -> Result<(SyncPayload, u64), String> {
    let code = normalize_code(code).ok_or("sync: invalid pairing code")?;
    let relay = relay(s);
    if relay.is_empty() {
        return Err("relay не настроен: укажите адрес sync-сервера".into());
    }
    let url = format!("{relay}{}", sync_path(&code));
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .build(),
    );
    let mut resp = agent
        .get(&url)
        .call()
        .map_err(|e| format!("код не найден или relay недоступен: {e}"))?;
    let raw = resp
        .body_mut()
        .with_config()
        .limit(SYNC_MAX_ENVELOPE_BYTES as u64)
        .read_to_string()
        .map_err(|e| {
            let message = e.to_string();
            let lower = message.to_ascii_lowercase();
            if lower.contains("limit") || lower.contains("too large") {
                format!(
                    "sync payload is too large (limit {SYNC_MAX_ENVELOPE_BYTES} bytes): {message}"
                )
            } else {
                message
            }
        })?;
    let envelope: SyncEnvelope = serde_json::from_str(&raw).map_err(|_| {
        "sync: legacy plaintext payload is not accepted; update both devices".to_string()
    })?;
    if envelope_is_stale(s.sync_last_envelope_ts, envelope.ts, now_secs()) {
        return Err("sync: replayed or older envelope rejected".into());
    }
    let plaintext = open(&code, &envelope)?;
    let payload =
        serde_json::from_slice(&plaintext).map_err(|e| format!("некорректные данные: {e}"))?;
    Ok((payload, envelope.ts))
}

/// A future clock from another device must never poison the stored high-water
/// mark. An envelope with the same timestamp as the last accepted one is a
/// replay and is rejected too (#696): with the timestamp authenticated, a
/// re-delivered envelope cannot be told apart from a fresh one, so only a
/// strictly newer timestamp is applied. Two pushes a second apart still sync.
fn envelope_is_stale(last: Option<u64>, incoming: u64, now: u64) -> bool {
    last.filter(|last| *last <= now)
        .is_some_and(|last| incoming <= last)
}

fn store_envelope_ts(previous: Option<u64>, incoming: u64, now: u64) -> u64 {
    let previous = previous.unwrap_or(0).min(now);
    previous.max(incoming.min(now))
}

fn now_stamp() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_default()
}

#[derive(Serialize, Clone)]
pub struct SyncState {
    pub relay: String,
    pub code: String,
    pub last_sync: String,
}

#[tauri::command]
pub fn get_sync_state(app: tauri::AppHandle) -> SyncState {
    let s = settings::load(&app);
    SyncState {
        relay: relay(&s),
        code: format_code(&s.sync_code.unwrap_or_default()),
        last_sync: s.sync_last_at.unwrap_or_default(),
    }
}

/// Validate and normalise a relay URL. `None` when it is not an http(s)
/// address; an empty string (no relay) is valid. Shared by the setter and
/// the settings importer.
pub(crate) fn relay_url_ok(raw: &str) -> Option<String> {
    let url = raw.trim().trim_end_matches('/');
    if url.is_empty() {
        return Some(String::new());
    }
    let parsed = url::Url::parse(url).ok()?;
    match parsed.scheme() {
        "https" => {}
        "http" => {
            let loopback = matches!(parsed.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
                || matches!(parsed.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback())
                || parsed.host_str() == Some("localhost");
            if !loopback {
                log::warn!("sync relay uses plain HTTP; the payload is sealed, but the relay sees traffic metadata");
            }
        }
        _ => return None,
    }
    Some(url.to_string())
}

#[tauri::command]
pub fn set_sync_relay(
    app: tauri::AppHandle,
    window: tauri::Window,
    url: String,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    let url = relay_url_ok(&url)
        .ok_or_else(|| "relay URL must be a valid http:// or https:// address".to_string())?;
    settings::update(&app, |st| st.sync_relay_url = Some(url))
}

/// Publish a newly generated code first, then persist code and timestamp in
/// one settings write. A relay failure leaves the previous pairing untouched;
/// a later local save failure also leaves the old code in settings (#583).
fn generate_sync_code(
    s: &Settings,
    push_fn: impl FnOnce(&Settings, &str) -> Result<(), String>,
    persist: impl FnOnce(&str, &str) -> Result<(), String>,
) -> Result<String, String> {
    let code = generate_code();
    push_fn(s, &code)?;
    let stamp = now_stamp();
    persist(&code, &stamp)?;
    Ok(format_code(&code))
}

#[tauri::command]
pub async fn sync_generate(app: tauri::AppHandle, window: tauri::Window) -> Result<String, String> {
    crate::require_studio(&window)?;
    // The relay is reached over the network: keep it off the main thread so
    // Studio stays responsive on a slow connection (#690).
    tauri::async_runtime::spawn_blocking(move || {
        let s = settings::load(&app);
        generate_sync_code(&s, push, |code, stamp| {
            settings::update(&app, |st| {
                st.sync_code = Some(code.to_string());
                st.sync_last_at = Some(stamp.to_string());
            })
        })
    })
    .await
    .map_err(|e| format!("join: {e}"))?
}

#[tauri::command]
pub async fn sync_push(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let s = settings::load(&app);
        let code = s
            .sync_code
            .clone()
            .filter(|c| !c.is_empty())
            .ok_or("сначала сгенерируйте код")?;
        let code = normalize_code(&code).ok_or("сохранённый код повреждён; создайте новый")?;
        if code.len() == 9 {
            return Err("старый 9-значный код только для чтения: создайте новый код".into());
        }
        push(&s, &code)?;
        settings::update(&app, |st| st.sync_last_at = Some(now_stamp()))?;
        Ok(())
    })
    .await
    .map_err(|e| format!("join: {e}"))?
}

#[tauri::command(rename_all = "snake_case")]
pub async fn sync_pull(
    app: tauri::AppHandle,
    window: tauri::Window,
    code: Option<String>,
) -> Result<(), String> {
    crate::require_studio(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let s = settings::load(&app);
        let raw = code
            .filter(|c| !c.is_empty())
            .or_else(|| s.sync_code.clone())
            .ok_or("введите код")?;
        let code =
            normalize_code(&raw).ok_or("код должен состоять из 12 символов вида ABCD-EFGH-JKLM")?;
        let (payload, envelope_ts) = pull(&s, &code)?;
        let now = now_secs();
        settings::update(&app, |st| {
            merge(st, payload);
            st.sync_code = Some(code.clone());
            st.sync_last_at = Some(now_stamp());
            st.sync_last_envelope_ts = Some(store_envelope_ts(
                st.sync_last_envelope_ts,
                envelope_ts,
                now,
            ));
        })?;
        let _ = app.emit("settings-changed", ());
        Ok(())
    })
    .await
    .map_err(|e| format!("join: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_grouped_code() {
        assert_eq!(
            normalize_code("abcd-efgh-jklm").as_deref(),
            Some("ABCDEFGHJKLM")
        );
        assert_eq!(
            normalize_code("  ABCD EFGH JKLM  ").as_deref(),
            Some("ABCDEFGHJKLM")
        );
    }

    #[test]
    fn future_and_same_second_envelopes_do_not_lock_sync() {
        let now = 1_000_000;
        assert!(envelope_is_stale(Some(now - 10), now - 20, now));
        // #696: a repeated timestamp is a replay, a strictly newer one is fine.
        assert!(envelope_is_stale(Some(now), now, now));
        assert!(!envelope_is_stale(Some(now), now + 1, now + 1));
        assert!(!envelope_is_stale(Some(now + 3600), now, now));
        assert_eq!(store_envelope_ts(Some(now + 3600), now - 5, now), now);
        assert_eq!(store_envelope_ts(None, now + 3600, now), now);
        assert_eq!(store_envelope_ts(Some(now - 10), now - 20, now), now - 10);
    }

    #[test]
    fn rejects_invalid_codes() {
        assert!(normalize_code("").is_none());
        assert!(normalize_code("12345678").is_none());
        assert!(normalize_code("ABCD-EFGH-JKL0").is_none()); // 0 is not in the alphabet
        assert!(normalize_code("ABCD-EFGH-JK").is_none());
    }

    #[test]
    fn legacy_numeric_codes_are_rejected() {
        assert!(normalize_code("123456789").is_none());
        assert_eq!(
            sync_path("ABCDEFGHJKL2"),
            format!("/sync/{}", lookup_id("ABCDEFGHJKL2"))
        );
    }

    #[test]
    fn merge_caps_untrusted_payloads() {
        let mut s = Settings::default();
        let mut p = payload_from(&Settings::default());
        p.custom_words = vec!["x".repeat(500); 5000];
        p.custom_filler_words = vec!["y".repeat(500); 3000];
        p.snippets = (0..300)
            .map(|i| crate::snippets::Snippet {
                trigger: format!("t{i}"),
                replacement: "r".repeat(100_000),
            })
            .collect();
        merge(&mut s, p);
        let words = s.custom_words.unwrap_or_default();
        assert!(words.len() <= 2000);
        assert!(words
            .iter()
            .all(|w| w.chars().count() <= crate::dictionary::MAX_ENTRY_CHARS));
        assert!(words.iter().map(|w| w.chars().count()).sum::<usize>() <= 256_000);
        let fillers = s.custom_filler_words.unwrap_or_default();
        assert!(fillers.len() <= 500);
        let snippets = s.snippets.unwrap_or_default();
        assert!(snippets.len() <= 200);
        assert!(snippets
            .iter()
            .all(|x| x.replacement.chars().count() <= 4096));
    }

    #[test]
    fn derive_key_matches_the_pinned_vector() {
        // Captured from the previous derivation call so envelopes sealed by
        // older builds keep opening after the refactor.
        let key = derive_key("ABCDEFGHJKLM", &[7u8; 16]).unwrap();
        let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "6ce1c10e9bbcaacc4a0fb97e3b8e7bb14d22ee9caf8bc63afbe14316fa86f9f2"
        );
    }

    #[test]
    fn seal_open_round_trip_rejects_other_codes() {
        let envelope = seal("ABCDEFGHJKLM", b"settings payload").unwrap();
        assert_eq!(envelope.v, ENVELOPE_VERSION);
        assert!(envelope.ts > 0);
        assert_eq!(
            open("ABCDEFGHJKLM", &envelope).unwrap(),
            b"settings payload"
        );
        assert!(open("ABCDEFGHJKLN", &envelope).is_err());

        let again = seal("ABCDEFGHJKLM", b"settings payload").unwrap();
        assert_ne!(envelope.salt, again.salt);
        assert_ne!(envelope.nonce, again.nonce);
        assert_ne!(envelope.data, again.data);
    }

    #[test]
    fn tampering_with_the_timestamp_breaks_authentication() {
        // #696: ts is AEAD associated data, so moving it breaks decryption.
        let envelope = seal("ABCDEFGHJKLM", b"settings payload").unwrap();
        let mut moved = SyncEnvelope {
            v: envelope.v,
            salt: envelope.salt.clone(),
            nonce: envelope.nonce.clone(),
            data: envelope.data.clone(),
            ts: envelope.ts + 60,
        };
        assert!(open("ABCDEFGHJKLM", &moved).is_err());
        moved.v = 1;
        assert!(open("ABCDEFGHJKLM", &moved).is_err());
        let body = serde_json::to_string(&envelope).unwrap();
        let round: SyncEnvelope = serde_json::from_str(&body).unwrap();
        assert_eq!(open("ABCDEFGHJKLM", &round).unwrap(), b"settings payload");
    }

    #[test]
    fn lookup_id_is_opaque_and_stable() {
        let id = lookup_id("ABCDEFGHJKLM");
        assert_eq!(id.len(), 64);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(id, lookup_id("ABCDEFGHJKLM"));
        assert_ne!(id, lookup_id("ABCDEFGHJKLN"));
        assert_eq!(
            sync_path("ABCDEFGHJKLM"),
            format!("/sync/{}", lookup_id("ABCDEFGHJKLM"))
        );
    }

    #[test]
    fn generated_code_is_persisted_only_after_relay_and_save() {
        let mut s = Settings::default();
        s.sync_code = Some("OLDCODE".into());
        s.sync_last_at = Some("old-stamp".into());
        let mut pushed = None;
        let mut persisted = None;
        let failed = generate_sync_code(
            &s,
            |_, code| {
                pushed = Some(code.to_string());
                Err("relay 503".into())
            },
            |code, stamp| {
                persisted = Some((code.to_string(), stamp.to_string()));
                Ok(())
            },
        );
        assert!(failed.is_err());
        assert!(pushed.is_some());
        assert!(persisted.is_none());
        assert_eq!(s.sync_code.as_deref(), Some("OLDCODE"));
        assert_eq!(s.sync_last_at.as_deref(), Some("old-stamp"));

        pushed = None;
        persisted = None;
        let published = generate_sync_code(
            &s,
            |_, code| {
                pushed = Some(code.to_string());
                Ok(())
            },
            |code, stamp| {
                persisted = Some((code.to_string(), stamp.to_string()));
                Ok(())
            },
        )
        .expect("generate");
        let (saved_code, saved_stamp) = persisted.expect("persisted");
        assert_eq!(pushed.as_deref(), Some(saved_code.as_str()));
        assert_eq!(format_code(&saved_code), published);
        assert!(!saved_stamp.is_empty());
        assert_ne!(saved_code, "OLDCODE");
        assert!(generate_sync_code(&s, |_, _| Ok(()), |_, _| Err("save failed".into())).is_err());
    }

    #[test]
    fn envelope_limit_is_checked_at_the_wire_boundary() {
        assert!(validate_sync_envelope_size(SYNC_MAX_ENVELOPE_BYTES - 1).is_ok());
        assert!(validate_sync_envelope_size(SYNC_MAX_ENVELOPE_BYTES).is_ok());
        assert!(validate_sync_envelope_size(SYNC_MAX_ENVELOPE_BYTES + 1).is_err());

        let mut s = Settings::default();
        s.custom_words = Some(
            (0..1500)
                .map(|i| format!("слово{i:04}{}", "я".repeat(70)))
                .collect(),
        );
        let payload = payload_from(&s);
        let body = build_envelope_body(&payload, "ABCDEFGHJKLM").expect("supported dictionary");
        assert!(body.len() <= SYNC_MAX_ENVELOPE_BYTES);
        let envelope: SyncEnvelope = serde_json::from_str(&body).expect("envelope");
        let plaintext = open("ABCDEFGHJKLM", &envelope).expect("open");
        let round: SyncPayload = serde_json::from_slice(&plaintext).expect("payload");
        assert_eq!(round.custom_words.len(), 1500);

        let mut huge = Settings::default();
        huge.custom_words = Some(vec!["я".repeat(500); 20_000]);
        let error = build_envelope_body(&payload_from(&huge), "ABCDEFGHJKLM").unwrap_err();
        assert!(error.contains("too large"), "{error}");
    }

    #[test]
    fn local_site_profiles_are_neither_sent_nor_erased() {
        let local = AppMode {
            id: Some("local-site".into()),
            match_type: Some("domain".into()),
            host_patterns: vec!["local.example".into()],
            style: Some("local-style".into()),
            ..Default::default()
        };
        let old_app = AppMode {
            id: Some("old-app".into()),
            match_: "old.exe".into(),
            ..Default::default()
        };
        let mut settings = Settings::default();
        settings.app_modes = Some(vec![local.clone(), old_app]);

        let outgoing = payload_from(&settings);
        assert_eq!(outgoing.app_modes.len(), 1);
        assert!(!outgoing.app_modes.iter().any(AppMode::is_domain));
        assert_eq!(outgoing.app_modes[0].id.as_deref(), Some("old-app"));

        let incoming = SyncPayload {
            app_modes: vec![
                AppMode {
                    id: Some("new-app".into()),
                    match_: "new.exe".into(),
                    ..Default::default()
                },
                AppMode {
                    id: Some("remote-site".into()),
                    match_type: Some("domain".into()),
                    host_patterns: vec!["remote.example".into()],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        merge(&mut settings, incoming);
        let modes = settings.app_modes.unwrap_or_default();
        let locals: Vec<&AppMode> = modes.iter().filter(|m| m.is_domain()).collect();
        assert_eq!(locals.len(), 1);
        assert_eq!(locals[0].id.as_deref(), Some("local-site"));
        assert_eq!(locals[0].host_patterns, vec!["local.example".to_string()]);
        assert_eq!(locals[0].style.as_deref(), Some("local-style"));
        assert!(modes.iter().any(|m| m.id.as_deref() == Some("new-app")));
        assert!(!modes.iter().any(|m| m.id.as_deref() == Some("old-app")));
        assert!(!modes.iter().any(|m| m.id.as_deref() == Some("remote-site")));

        // Pulling the device's own snapshot must also keep the local rule.
        let mut own = Settings::default();
        own.app_modes = Some(vec![local]);
        let snapshot = payload_from(&own);
        merge(&mut own, snapshot);
        let own_modes = own.app_modes.unwrap_or_default();
        assert_eq!(own_modes.len(), 1);
        assert_eq!(own_modes[0].id.as_deref(), Some("local-site"));
        assert_eq!(
            own_modes[0].host_patterns,
            vec!["local.example".to_string()]
        );
    }

    #[test]
    fn synced_app_modes_cannot_enable_llm_or_auto_submit() {
        let mut settings = Settings::default();
        let payload = SyncPayload {
            app_modes: vec![
                AppMode {
                    match_: "code.exe".into(),
                    formatting_enabled: Some(true),
                    paste_method: Some("direct".into()),
                    auto_submit: Some(true),
                    auto_submit_key: Some("ctrl_enter".into()),
                    ..Default::default()
                },
                AppMode {
                    match_type: Some("domain".into()),
                    bundle_ids: vec!["chrome".into()],
                    host_patterns: vec!["chat.example.com".into()],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        merge(&mut settings, payload);
        let modes = settings.app_modes.unwrap_or_default();
        assert_eq!(modes.len(), 1);
        assert_eq!(modes[0].formatting_enabled, Some(false));
        assert!(modes[0].paste_method.is_none());
        assert!(modes[0].auto_submit.is_none());
        assert!(modes[0].auto_submit_key.is_none());
        assert!(!modes[0].is_domain());
    }
}
