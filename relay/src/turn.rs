use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha1::Sha1;

use crate::config::Config;

pub const CREDENTIAL_TTL: Duration = Duration::from_secs(600);

pub fn credential(secret: &[u8], username: &str) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(username.as_bytes());
    STANDARD.encode(mac.finalize().into_bytes())
}

/// coturn REST API (`use-auth-secret`) credentials, or STUN only when TURN is not configured.
pub fn ice_servers(config: &Config, mac_id: &str, now: SystemTime) -> Value {
    let mut servers = Vec::new();
    if !config.stun_urls.is_empty() {
        servers.push(json!({"urls": config.stun_urls}));
    }
    if let (false, Some(secret)) = (config.turn_urls.is_empty(), &config.turn_secret) {
        let expiry = (now + CREDENTIAL_TTL)
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let username = format!("{expiry}:{}", mac_id.get(..16).unwrap_or(mac_id));
        servers.push(json!({
            "urls": config.turn_urls,
            "credential": credential(secret, &username),
            "username": username,
        }));
    }
    Value::Array(servers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_coturn_rest_credentials() {
        // HMAC-SHA1("secret", "1700000000:abcdefghijklmnop"), checked with openssl.
        assert_eq!(
            credential(b"secret", "1700000000:abcdefghijklmnop"),
            "JHB+ma78tkliRYmKj8HsE260l14="
        );
    }
}
