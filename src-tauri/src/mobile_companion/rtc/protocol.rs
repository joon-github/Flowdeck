//! Encodings and signed transcripts shared with the phone and the relay; see
//! `docs/mobile-companion/webrtc.md`.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use sha2::{Digest, Sha256};

pub const PROTO: u32 = 1;

pub fn b64u(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64u(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("system randomness");
    bytes
}

/// 16 random bytes; session, invite and device ids.
pub fn random_id() -> String {
    b64u(&random_bytes::<16>())
}

/// 32 random bytes; handshake nonces.
pub fn nonce() -> String {
    b64u(&random_bytes::<32>())
}

pub fn transcript(label: &str, fields: &[&str]) -> String {
    let mut text = String::from(label);
    for field in fields {
        text.push('\n');
        text.push_str(field);
    }
    text
}

#[cfg(test)]
pub fn key_id(public_key: &str) -> Option<String> {
    let raw = unb64u(public_key)?;
    Some(b64u(&Sha256::digest(raw)))
}

/// Accepts only an uncompressed P-256 point, the form WebCrypto exports as `raw`.
pub fn public_key(encoded: &str) -> Option<VerifyingKey> {
    let raw = unb64u(encoded).filter(|raw| raw.len() == 65 && raw[0] == 4)?;
    VerifyingKey::from_sec1_bytes(&raw).ok()
}

pub fn verify(public: &str, message: &str, signature: &str) -> bool {
    let Some(key) = public_key(public) else {
        return false;
    };
    let Some(signature) = unb64u(signature).and_then(|raw| Signature::from_slice(&raw).ok()) else {
        return false;
    };
    key.verify(message.as_bytes(), &signature).is_ok()
}

#[cfg(test)]
pub fn proof(secret: &[u8], message: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(message.as_bytes());
    b64u(&mac.finalize().into_bytes())
}

pub fn proof_matches(secret: &[u8], message: &str, presented: &str) -> bool {
    let Some(presented) = unb64u(presented) else {
        return false;
    };
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(message.as_bytes());
    mac.verify_slice(&presented).is_ok()
}

/// The six digits both screens show so the person can match the phone with the Mac's request.
pub fn confirm_code(transcript: &str) -> String {
    let hash = Sha256::digest(transcript.as_bytes());
    let value = u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]) % 1_000_000;
    format!("{value:06}")
}

/// The first `a=fingerprint:sha-256` of the SDP, as uppercase hex with colons.
pub fn fingerprint(sdp: &str) -> Option<String> {
    sdp.lines().find_map(|line| {
        let value = line.trim().strip_prefix("a=fingerprint:")?;
        let (algorithm, hex) = value.split_once(' ')?;
        if !algorithm.eq_ignore_ascii_case("sha-256") {
            return None;
        }
        let hex = hex.trim().to_ascii_uppercase();
        let valid = hex.len() == 95
            && hex.split(':').all(|pair| pair.len() == 2 && pair.bytes().all(|byte| byte.is_ascii_hexdigit()));
        valid.then_some(hex)
    })
}

/// Compares secrets without stopping at the first difference.
pub fn same(left: &str, right: &str) -> bool {
    left.len() == right.len() && left.bytes().zip(right.bytes()).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{SigningKey, signature::Signer};

    fn signer() -> (SigningKey, String) {
        let key = SigningKey::from_slice(&random_bytes::<32>()).unwrap();
        let public = b64u(&key.verifying_key().to_sec1_point(false).to_bytes());
        (key, public)
    }

    #[test]
    fn verifies_p1363_signatures_from_the_matching_key_only() {
        let (key, public) = signer();
        let (_, other) = signer();
        let message = transcript("flowdeck/test/v1", &["a", "b"]);
        let signature: Signature = key.sign(message.as_bytes());
        let signature = b64u(&signature.to_bytes());
        assert!(verify(&public, &message, &signature));
        assert!(!verify(&other, &message, &signature));
        assert!(!verify(&public, &format!("{message}x"), &signature));
        assert!(!verify(&public, &message, "not-a-signature"));
    }

    #[test]
    fn rejects_compressed_or_malformed_public_keys() {
        let (key, _) = signer();
        let compressed = b64u(&key.verifying_key().to_sec1_point(true).to_bytes());
        assert!(public_key(&compressed).is_none());
        assert!(public_key("AAAA").is_none());
    }

    #[test]
    fn transcript_joins_fields_with_newlines() {
        assert_eq!(transcript("label", &["1", "two"]), "label\n1\ntwo");
    }

    #[test]
    fn reads_the_first_sha256_fingerprint() {
        let hex = (0..32).map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().join(":");
        let sdp = format!("v=0\r\na=fingerprint:sha-1 00:11\r\na=fingerprint:SHA-256 {hex}\r\nm=application 9\r\n");
        assert_eq!(fingerprint(&sdp), Some(hex.to_ascii_uppercase()));
        assert_eq!(fingerprint("v=0\r\na=fingerprint:sha-256 zz\r\n"), None);
        assert_eq!(fingerprint("v=0\r\n"), None);
    }

    #[test]
    fn proof_and_confirm_code_are_stable() {
        let secret = [7u8; 32];
        let presented = proof(&secret, "message");
        assert!(proof_matches(&secret, "message", &presented));
        assert!(!proof_matches(&[8u8; 32], "message", &presented));
        let code = confirm_code("message");
        assert_eq!(code.len(), 6);
        assert_eq!(code, confirm_code("message"));
    }

    #[test]
    fn key_id_hashes_the_raw_public_key() {
        let (_, public) = signer();
        let id = key_id(&public).unwrap();
        assert_eq!(id.len(), 43);
        assert_eq!(id, b64u(&Sha256::digest(unb64u(&public).unwrap())));
    }
}
