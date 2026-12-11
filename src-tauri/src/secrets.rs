//! Secret storage. Provider API keys live in Windows Credential Manager,
//! never in settings.json or IPC responses.

use crate::settings::Settings;

const SERVICE: &str = "com.goodandready.voicedeck";
const LLM_ACCOUNT: &str = "llm-api-key";

fn entry_for(account: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, account).map_err(|e| format!("credential entry: {e}"))
}

fn provider_account(provider: &str) -> String {
    format!("llm-api-key:{provider}")
}

pub fn set_llm_key_for(provider: &str, key: Option<&str>) -> Result<(), String> {
    let entry = entry_for(&provider_account(provider))?;
    match key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(key) => entry
            .set_password(key)
            .map_err(|e| format!("store credential: {e}")),
        None => {
            if let Err(e) = entry.delete_credential() {
                log::warn!("credential delete: {e}");
            }
            Ok(())
        }
    }
}

pub fn get_llm_key_for(provider: &str) -> Option<String> {
    entry_for(&provider_account(provider))
        .ok()?
        .get_password()
        .ok()
        .filter(|k| !k.trim().is_empty())
}

/// Pre-#135 single-key account; kept as a migration fallback.
fn get_legacy_key() -> Option<String> {
    entry_for(LLM_ACCOUNT)
        .ok()?
        .get_password()
        .ok()
        .filter(|k| !k.trim().is_empty())
}

/// The credential store is authoritative and keys are scoped per provider.
pub fn llm_key(settings: &Settings) -> Option<String> {
    let provider = settings.postprocess_provider.as_deref().unwrap_or("custom");
    get_llm_key_for(provider)
}

/// Move legacy plaintext and pre-#135 single-account keys into the
/// provider-scoped credential entry once.
pub fn migrate_legacy_key(app: &tauri::AppHandle) {
    let mut settings = crate::settings::load(app);
    let provider = settings
        .postprocess_provider
        .clone()
        .unwrap_or_else(|| "custom".into());
    let mut clear_plaintext = false;

    if let Some(key) = settings
        .postprocess_api_key
        .clone()
        .filter(|k| !k.trim().is_empty())
    {
        match set_llm_key_for(&provider, Some(&key)) {
            Ok(()) => {
                clear_plaintext = true;
                log::info!("secrets: legacy API key migrated to Credential Manager");
            }
            Err(e) => log::error!("secrets: legacy API key migration failed: {e}"),
        }
    }

    // The old single-account entry has no provider scope. Copy it once so a
    // provider can never receive another provider's key by accident.
    if get_llm_key_for(&provider).is_none() {
        if let Some(key) = get_legacy_key() {
            match set_llm_key_for(&provider, Some(&key)) {
                Ok(()) => {
                    log::info!("secrets: pre-#135 credential migrated to provider scope");
                    clear_plaintext = true;
                }
                Err(e) => log::error!("secrets: pre-#135 credential migration failed: {e}"),
            }
        }
    }

    if clear_plaintext {
        settings.postprocess_api_key = None;
        if let Err(e) = crate::settings::try_save(app, &settings) {
            log::error!("settings: could not clear legacy API key: {e}");
        }
    }
}
