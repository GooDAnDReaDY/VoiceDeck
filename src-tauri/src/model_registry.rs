//! Signed ASR model catalog registry (#278).
//!
//! The embedded catalog is verified with a minisign signature against the
//! trusted registry key before any entry is exposed. A compatibility floor
//! prevents clients older than the registry schema from accepting an
//! incompatible catalog.

use minisign_verify::{PublicKey, Signature};

pub const REGISTRY_SCHEMA_VERSION: u32 = 1;
pub const REGISTRY_MIN_CLIENT_VERSION: &str = "0.2.0";
const TRUSTED_KEYS: &[&str] = &[include_str!("catalog.pub")];

pub fn verify_signed_bytes(
    payload: &[u8],
    signature: &str,
    trusted_keys: &[&str],
) -> Result<(), String> {
    let signature =
        Signature::decode(signature).map_err(|e| format!("registry signature: {e:?}"))?;
    let mut last_error = "no trusted keys".to_string();
    for key in trusted_keys {
        let public_key = match PublicKey::decode(key) {
            Ok(public_key) => public_key,
            Err(e) => {
                last_error = format!("{e:?}");
                continue;
            }
        };
        match public_key.verify(payload, &signature, true) {
            Ok(()) => return Ok(()),
            Err(e) => last_error = format!("{e:?}"),
        }
    }
    Err(format!("untrusted model registry signature ({last_error})"))
}

fn parse_version(raw: &str) -> Option<Vec<u64>> {
    let core = raw
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()?;
    let parts: Option<Vec<u64>> = core.split('.').map(|part| part.parse().ok()).collect();
    let mut parts = parts?;
    if parts.len() < 3 {
        return None;
    }
    parts.truncate(3);
    Some(parts)
}

pub fn check_compatibility(client_version: &str, min_client_version: &str) -> Result<(), String> {
    let client = parse_version(client_version)
        .ok_or_else(|| format!("invalid client version: {client_version}"))?;
    let minimum = parse_version(min_client_version)
        .ok_or_else(|| format!("invalid registry floor: {min_client_version}"))?;
    if client < minimum {
        Err(format!(
            "client {client_version} is below registry floor {min_client_version}"
        ))
    } else {
        Ok(())
    }
}

/// Verify the embedded catalog and enforce the compatibility floor.
pub fn verify_embedded() -> Result<(), String> {
    if REGISTRY_SCHEMA_VERSION == 0 {
        return Err("unsupported registry schema".into());
    }
    verify_signed_bytes(
        include_str!("catalog.json").as_bytes(),
        include_str!("catalog.json.sig"),
        TRUSTED_KEYS,
    )?;
    check_compatibility(env!("CARGO_PKG_VERSION"), REGISTRY_MIN_CLIENT_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalog_signature_and_floor_are_valid() {
        assert_eq!(REGISTRY_SCHEMA_VERSION, 1);
        verify_embedded().expect("embedded registry must verify");
    }

    #[test]
    fn tampered_payload_or_key_is_rejected() {
        let payload = include_str!("catalog.json").as_bytes();
        let signature = include_str!("catalog.json.sig");
        assert!(verify_signed_bytes(payload, signature, TRUSTED_KEYS).is_ok());
        let mut tampered = payload.to_vec();
        tampered[0] ^= 1;
        assert!(verify_signed_bytes(&tampered, signature, TRUSTED_KEYS).is_err());
        assert!(verify_signed_bytes(payload, "not a signature", TRUSTED_KEYS).is_err());
        assert!(verify_signed_bytes(payload, signature, &[]).is_err());
    }

    #[test]
    fn compatibility_floor_compares_semver_triples() {
        assert!(check_compatibility("0.2.6", "0.2.0").is_ok());
        assert!(check_compatibility("0.2.0", "0.2.0").is_ok());
        assert!(check_compatibility("0.1.116", "0.2.0").is_err());
        assert!(check_compatibility("v0.3.0-beta.1", "0.2.0").is_ok());
        assert!(check_compatibility("bad", "0.2.0").is_err());
    }
}
