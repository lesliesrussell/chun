// chun-6gw
//! OpenPGP verification of the Akku index, as Akku itself does it: the
//! detached signature file may hold several signatures, and one good
//! signature from a trusted key (primary or a properly bound subkey) is enough.

use pgp::composed::{Deserializable, SignedPublicKey, StandaloneSignature};
use pgp::types::PublicKeyTrait;

/// Akku's archive signing key (from Akku 1.2.0's keys.d), pinned in chun.
pub const AKKU_ARCHIVE_KEY: &[u8] = include_bytes!("../../third_party/akku/akku-archive-2026.gpg");
pub const AKKU_ARCHIVE_FPR: &str = "8C52254751D42D9FE0529C296DDF761DFE42A1C3";

fn fpr(k: &impl PublicKeyTrait) -> String {
    k.fingerprint()
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

fn parse_keys(bytes: &[u8]) -> Result<Vec<SignedPublicKey>, String> {
    let keys: Vec<SignedPublicKey> = if bytes.starts_with(b"-----BEGIN") {
        let (it, _) =
            SignedPublicKey::from_armor_many(bytes).map_err(|e| format!("cannot read key: {e}"))?;
        it.collect::<Result<_, _>>()
            .map_err(|e| format!("cannot read key: {e}"))?
    } else {
        SignedPublicKey::from_bytes_many(bytes)
            .map_err(|e| format!("cannot read key: {e}"))?
            .collect::<Result<_, _>>()
            .map_err(|e| format!("cannot read key: {e}"))?
    };
    if keys.is_empty() {
        return Err("no OpenPGP public key found".into());
    }
    Ok(keys)
}

fn parse_sigs(bytes: &[u8]) -> Result<Vec<StandaloneSignature>, String> {
    let r: Result<Vec<StandaloneSignature>, _> = if bytes.starts_with(b"-----BEGIN") {
        StandaloneSignature::from_armor_many(bytes)
            .map_err(|e| e.to_string())
            .and_then(|(it, _)| it.collect::<Result<_, _>>().map_err(|e| e.to_string()))
    } else {
        StandaloneSignature::from_bytes_many(bytes)
            .map_err(|e| e.to_string())
            .and_then(|it| it.collect::<Result<_, _>>().map_err(|e| e.to_string()))
    };
    let sigs = r.map_err(|e| format!("cannot read the signature file: {e}"))?;
    if sigs.is_empty() {
        return Err("the signature file contains no signatures".into());
    }
    Ok(sigs)
}

// chun-3ie
fn can_sign(sk: &pgp::composed::SignedPublicSubKey) -> bool {
    sk.signatures.iter().any(|b| b.key_flags().sign())
}

/// Verifies `data` against the detached `sig`. Returns the fingerprint of the
/// (sub)key that made the good signature.
pub fn verify(data: &[u8], sig: &[u8], keyring: &[u8]) -> Result<String, String> {
    let keys = parse_keys(keyring)?;
    let sigs = parse_sigs(sig)?;
    let mut trusted = Vec::new();
    for k in &keys {
        // Self-signatures and subkey bindings must be valid, or a forged
        // subkey could be attached to a trusted primary key.
        k.verify()
            .map_err(|e| format!("trusted key {} is not valid: {e}", fpr(&k.primary_key)))?;
        trusted.push(fpr(&k.primary_key));
        for sk in k.public_subkeys.iter().filter(|sk| can_sign(sk)) {
            trusted.push(fpr(&sk.key));
        }
    }
    for s in &sigs {
        if s.signature.typ() != Some(pgp::packet::SignatureType::Binary) {
            continue;
        }
        for k in &keys {
            if s.verify(&k.primary_key, data).is_ok() {
                return Ok(fpr(&k.primary_key));
            }
            // chun-3ie: only subkeys bound for signing count (not e.g. an
            // authentication- or encryption-only subkey).
            for sk in k.public_subkeys.iter().filter(|sk| can_sign(sk)) {
                if s.verify(&sk.key, data).is_ok() {
                    return Ok(fpr(&sk.key));
                }
            }
        }
    }
    let issuers: Vec<String> = sigs
        .iter()
        .flat_map(|s| {
            s.signature.issuer_fingerprint().into_iter().map(|f| {
                f.as_bytes()
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<String>()
            })
        })
        .collect();
    Err(format!(
        "no valid signature from a trusted key\n    signed by: {}\n    trusted:   {}",
        if issuers.is_empty() {
            "(unknown)".into()
        } else {
            issuers.join(", ")
        },
        trusted.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_key_parses_and_has_expected_fingerprint() {
        let keys = parse_keys(AKKU_ARCHIVE_KEY).unwrap();
        assert_eq!(fpr(&keys[0].primary_key), AKKU_ARCHIVE_FPR);
        keys[0].verify().unwrap();
    }
}
