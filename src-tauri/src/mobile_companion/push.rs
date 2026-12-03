//! Web Push (RFC 8030) with message encryption (RFC 8291) and VAPID (RFC 8292),
//! so the paired phone receives Flowdeck alerts while its browser is closed.

use aes_gcm::{Aes128Gcm, KeyInit, aead::Aead};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hkdf::Hkdf;
use p256::{
    PublicKey, SecretKey,
    ecdh::diffie_hellman,
    ecdsa::{Signature, SigningKey, signature::Signer},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Sha256;
use std::{path::Path, time::Duration};
use tauri::Url;

#[cfg(test)]
mod tests;

const RECORD_SIZE: u32 = 4096;
const TIME_TO_LIVE: Duration = Duration::from_secs(24 * 60 * 60);
const TOKEN_LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
// Browsers hand out endpoints on these push services only. Sending nowhere else
// keeps a paired phone from making the Mac post to an arbitrary address.
const PUSH_HOSTS: [&str; 5] = [
    "push.apple.com",
    "fcm.googleapis.com",
    "android.googleapis.com",
    "push.services.mozilla.com",
    "notify.windows.com",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Subscription {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

impl Subscription {
    pub fn validate(self) -> Result<Self, &'static str> {
        let error = "휴대폰 알림 구독 정보를 확인하세요.";
        if self.endpoint.len() > 1024 {
            return Err(error);
        }
        let endpoint = Url::parse(&self.endpoint).map_err(|_| error)?;
        let host = endpoint.host_str().ok_or(error)?;
        let known = PUSH_HOSTS
            .iter()
            .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")));
        if endpoint.scheme() != "https"
            || !known
            || endpoint.port().is_some()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
        {
            return Err(error);
        }
        self.keys().ok_or(error)?;
        Ok(self)
    }

    fn keys(&self) -> Option<(PublicKey, [u8; 16])> {
        let public = PublicKey::from_sec1_bytes(&decode(&self.p256dh)?).ok()?;
        let auth = decode(&self.auth)?.try_into().ok()?;
        Some((public, auth))
    }
}

#[derive(Serialize)]
pub struct Message<'a> {
    pub title: &'a str,
    pub body: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Delivery {
    Sent,
    // The push service no longer knows this subscription; it must be dropped.
    Gone,
}

pub struct Sender {
    key: SigningKey,
    client: reqwest::Client,
}

impl Sender {
    pub fn load(file: &Path) -> Result<Self, String> {
        let secret = match std::fs::read_to_string(file) {
            Ok(saved) => decode(saved.trim())
                .and_then(|bytes| SecretKey::from_slice(&bytes).ok())
                .ok_or("저장된 휴대폰 알림 키를 읽을 수 없습니다.")?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let secret = random_secret()?;
                if let Some(parent) = file.parent() {
                    crate::orchestration::private_dir(parent)?;
                }
                crate::orchestration::atomic_write(
                    file,
                    URL_SAFE_NO_PAD.encode(secret.to_bytes()).as_bytes(),
                )?;
                secret
            }
            Err(error) => return Err(error.to_string()),
        };
        Self::new(secret)
    }

    fn new(secret: SecretKey) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .timeout(SEND_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            key: SigningKey::from(secret),
            client,
        })
    }

    pub fn public_key(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.key.verifying_key().to_sec1_bytes())
    }

    /// `subject` names who runs this sender, as VAPID requires; the companion's own origin.
    pub async fn send(
        &self,
        subscription: &Subscription,
        message: &Message<'_>,
        subject: &str,
    ) -> Result<Delivery, String> {
        let (public, auth) = subscription
            .keys()
            .ok_or("휴대폰 알림 구독 정보를 확인하세요.")?;
        let plaintext = serde_json::to_vec(message).map_err(|error| error.to_string())?;
        let body = encrypt(
            &plaintext,
            &public,
            &auth,
            &random_secret()?,
            random_salt()?,
        )?;
        let endpoint = Url::parse(&subscription.endpoint).map_err(|error| error.to_string())?;
        let response = self
            .client
            .post(endpoint.as_str())
            .header("authorization", self.authorization(&endpoint, subject))
            .header("content-encoding", "aes128gcm")
            .header("content-type", "application/octet-stream")
            .header("ttl", TIME_TO_LIVE.as_secs().to_string())
            .header("urgency", "high")
            .body(body)
            .send()
            .await
            .map_err(|error| format!("휴대폰 알림을 보내지 못했습니다. {error}"))?;
        match response.status().as_u16() {
            200..=299 => Ok(Delivery::Sent),
            404 | 410 => Ok(Delivery::Gone),
            status => Err(format!(
                "휴대폰 알림 서버가 요청을 거절했습니다. (HTTP {status})"
            )),
        }
    }

    fn authorization(&self, endpoint: &Url, subject: &str) -> String {
        let expires = crate::repository::timestamp() / 1000 + TOKEN_LIFETIME.as_secs();
        let header = URL_SAFE_NO_PAD.encode(r#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = URL_SAFE_NO_PAD.encode(
            json!({
                "aud": endpoint.origin().ascii_serialization(),
                "exp": expires,
                "sub": subject,
            })
            .to_string(),
        );
        let unsigned = format!("{header}.{claims}");
        let signature: Signature = self.key.sign(unsigned.as_bytes());
        format!(
            "vapid t={unsigned}.{}, k={}",
            URL_SAFE_NO_PAD.encode(signature.to_bytes()),
            self.public_key()
        )
    }
}

/// Encrypts one `aes128gcm` record as RFC 8291 describes.
fn encrypt(
    plaintext: &[u8],
    receiver: &PublicKey,
    auth: &[u8; 16],
    sender: &SecretKey,
    salt: [u8; 16],
) -> Result<Vec<u8>, String> {
    // 16 bytes of tag and 1 delimiter byte must fit in the single record.
    if plaintext.len() + 17 > RECORD_SIZE as usize {
        return Err("휴대폰 알림 내용이 너무 깁니다.".into());
    }
    let receiver_bytes = receiver.to_sec1_bytes();
    let sender_bytes = sender.public_key().to_sec1_bytes();
    let shared = diffie_hellman(sender.to_nonzero_scalar(), receiver.as_affine());

    let mut info = b"WebPush: info\0".to_vec();
    info.extend_from_slice(&receiver_bytes);
    info.extend_from_slice(&sender_bytes);
    let mut ikm = [0; 32];
    Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes())
        .expand(&info, &mut ikm)
        .map_err(|error| error.to_string())?;

    let content = Hkdf::<Sha256>::new(Some(&salt), &ikm);
    let mut key = [0; 16];
    let mut nonce = [0; 12];
    content
        .expand(b"Content-Encoding: aes128gcm\0", &mut key)
        .and_then(|()| content.expand(b"Content-Encoding: nonce\0", &mut nonce))
        .map_err(|error| error.to_string())?;

    let mut record = plaintext.to_vec();
    record.push(2);
    let sealed = Aes128Gcm::new(&key.into())
        .encrypt(&nonce.into(), record.as_slice())
        .map_err(|_| "휴대폰 알림을 암호화하지 못했습니다.".to_owned())?;

    let mut body = Vec::with_capacity(21 + sender_bytes.len() + sealed.len());
    body.extend_from_slice(&salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(sender_bytes.len() as u8);
    body.extend_from_slice(&sender_bytes);
    body.extend_from_slice(&sealed);
    Ok(body)
}

fn random_secret() -> Result<SecretKey, String> {
    loop {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
        if let Ok(secret) = SecretKey::from_slice(&bytes) {
            return Ok(secret);
        }
    }
}

fn random_salt() -> Result<[u8; 16], String> {
    let mut salt = [0; 16];
    getrandom::fill(&mut salt).map_err(|error| error.to_string())?;
    Ok(salt)
}

fn decode(value: &str) -> Option<Vec<u8>> {
    if value.len() > 200 {
        return None;
    }
    URL_SAFE_NO_PAD.decode(value.trim_end_matches('=')).ok()
}
