use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use sha2::{Digest, Sha256};

pub fn b64u(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn random_b64u(len: usize) -> String {
    let mut bytes = vec![0; len];
    getrandom::fill(&mut bytes).expect("system randomness is available");
    b64u(&bytes)
}

pub fn is_mac_id(value: &str) -> bool {
    value.len() == 43
        && URL_SAFE_NO_PAD
            .decode(value)
            .is_ok_and(|bytes| bytes.len() == 32)
}

pub fn mac_id(raw_public_key: &[u8]) -> String {
    b64u(&Sha256::digest(raw_public_key))
}

/// Log-safe macId prefix.
pub fn short(mac_id: &str) -> &str {
    mac_id.get(..8).unwrap_or(mac_id)
}

pub struct MacKey {
    key: VerifyingKey,
    id: String,
}

impl MacKey {
    pub fn parse(encoded: &str) -> Option<Self> {
        let raw = URL_SAFE_NO_PAD.decode(encoded).ok()?;
        if raw.len() != 65 || raw[0] != 0x04 {
            return None;
        }
        let key = VerifyingKey::from_sec1_bytes(&raw).ok()?;
        Some(Self {
            key,
            id: mac_id(&raw),
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn verify(&self, message: &str, signature: &str) -> bool {
        let Ok(raw) = URL_SAFE_NO_PAD.decode(signature) else {
            return false;
        };
        let Ok(signature) = Signature::from_slice(&raw) else {
            return false;
        };
        self.key.verify(message.as_bytes(), &signature).is_ok()
    }
}
