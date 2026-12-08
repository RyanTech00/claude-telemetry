//! Release signatures.
//!
//! `SHA256SUMS` only proves a download matches what the release lists. To
//! prove the release itself is ours, the release workflow signs `SHA256SUMS`
//! with an Ed25519 key kept in a GitHub environment, and uploads the
//! signature as `SHA256SUMS.sig` (128 hex characters). This program carries
//! the public keys (`data/release-keys.txt`) and installs nothing whose
//! `SHA256SUMS` isn't signed by one of them.

use ring::signature::{UnparsedPublicKey, ED25519};

pub const SIG_ASSET: &str = "SHA256SUMS.sig";

const KEYS: &str = include_str!("../../data/release-keys.txt");

/// The public keys built into this program.
pub fn release_keys() -> Vec<[u8; 32]> {
    parse_keys(KEYS)
}

/// One 64-hex-character key per line; `#` starts a comment.
pub fn parse_keys(text: &str) -> Vec<[u8; 32]> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .filter_map(from_hex::<32>)
        .collect()
}

fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let text = text.trim();
    if text.len() != N * 2 || !text.is_ascii() {
        return None;
    }
    let mut out = [0u8; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Checks `sig_text` (the contents of `SHA256SUMS.sig`) against `sums`.
pub fn verify(sums: &[u8], sig_text: &[u8], keys: &[[u8; 32]]) -> Result<(), String> {
    if keys.is_empty() {
        return Err("This build has no release key, so it can't check a release.".into());
    }
    let sig = std::str::from_utf8(sig_text)
        .ok()
        .and_then(from_hex::<64>)
        .ok_or("SHA256SUMS.sig is not a signature.")?;
    if keys.iter().any(|k| {
        UnparsedPublicKey::new(&ED25519, k)
            .verify(sums, &sig)
            .is_ok()
    }) {
        Ok(())
    } else {
        Err("SHA256SUMS is not signed by the cc-telemetry release key.".into())
    }
}

#[cfg(test)]
pub mod test_key {
    use ring::signature::{Ed25519KeyPair, KeyPair};

    /// A fixed key for tests (never a real one).
    pub fn pair() -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[7u8; 32]).unwrap()
    }

    pub fn public() -> [u8; 32] {
        pair().public_key().as_ref().try_into().unwrap()
    }

    pub fn sign_hex(msg: &[u8]) -> String {
        crate::util::hex(pair().sign(msg).as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_sums_pass_and_anything_else_fails() {
        let key = test_key::public();
        let sums = b"abc  cc-telemetry-x\n";
        let sig = test_key::sign_hex(sums);
        assert!(verify(sums, sig.as_bytes(), &[key]).is_ok());
        assert!(verify(sums, format!("{sig}\n").as_bytes(), &[key]).is_ok());
        assert!(verify(b"abd  cc-telemetry-x\n", sig.as_bytes(), &[key]).is_err());
        assert!(verify(sums, b"not hex", &[key]).is_err());
        assert!(verify(sums, sig.as_bytes(), &[[1u8; 32]]).is_err());
        assert!(verify(sums, sig.as_bytes(), &[]).is_err());
    }

    /// What release/sign-sums.mjs (Node's crypto) writes for the test seed
    /// [7; 32] and the message below, so both sides agree on the format.
    #[test]
    fn signatures_from_the_release_script_verify() {
        let msg = b"cc-telemetry signing test\n";
        let from_node = include_str!("../../tests/fixtures/node-signature.txt");
        assert!(verify(msg, from_node.as_bytes(), &[test_key::public()]).is_ok());
    }

    #[test]
    fn key_file_format() {
        let k = "ab".repeat(32);
        let keys = parse_keys(&format!("# comment\n\n{k}  # current\nnot-a-key\n"));
        assert_eq!(keys, vec![[0xab; 32]]);
    }

    /// A release build must be able to check the next release.
    #[test]
    fn this_build_has_a_release_key() {
        assert!(
            !release_keys().is_empty(),
            "data/release-keys.txt has no key: run release/release-key.mjs"
        );
    }
}
