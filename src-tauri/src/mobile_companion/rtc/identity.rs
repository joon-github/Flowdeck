use super::protocol::{b64u, random_bytes, unb64u};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use sha2::{Digest, Sha256};
use std::path::Path;

/// The Mac's long-lived signing key. Phones pin its public key when they pair.
pub struct Identity {
    key: SigningKey,
    public: String,
    id: String,
}

impl Identity {
    /// Release builds keep the key in the login keychain. Development builds and tests keep it in
    /// a private file in the app data folder, because every rebuild is a different binary to the
    /// keychain and would ask for access on each start.
    pub fn load(folder: &Path) -> Result<Self, String> {
        #[cfg(all(target_os = "macos", not(debug_assertions)))]
        {
            keychain::load(folder)
        }
        #[cfg(not(all(target_os = "macos", not(debug_assertions))))]
        {
            Self::load_file(&folder.join("mac-key"))
        }
    }

    pub fn load_file(file: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(file) {
            Ok(saved) => Self::from_secret(saved.trim()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let (identity, secret) = Self::generate();
                if let Some(parent) = file.parent() {
                    crate::orchestration::private_dir(parent)?;
                }
                crate::orchestration::atomic_write(file, secret.as_bytes())?;
                Ok(identity)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    fn generate() -> (Self, String) {
        loop {
            let secret = random_bytes::<32>();
            if let Ok(key) = SigningKey::from_slice(&secret) {
                return (Self::from_key(key), b64u(&secret));
            }
        }
    }

    fn from_secret(encoded: &str) -> Result<Self, String> {
        unb64u(encoded)
            .and_then(|bytes| SigningKey::from_slice(&bytes).ok())
            .map(Self::from_key)
            .ok_or_else(|| "저장된 Mac 연결 키를 읽을 수 없습니다.".to_owned())
    }

    fn from_key(key: SigningKey) -> Self {
        let raw = key.verifying_key().to_sec1_point(false).to_bytes();
        let id = b64u(&Sha256::digest(&raw));
        Self { public: b64u(&raw), id, key }
    }

    pub fn public(&self) -> &str {
        &self.public
    }

    /// The `macId`: the relay mailbox and the fingerprint in the pairing QR.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn sign(&self, message: &str) -> String {
        let signature: Signature = self.key.sign(message.as_bytes());
        b64u(&signature.to_bytes())
    }

    #[cfg(test)]
    pub fn ephemeral() -> Self {
        Self::generate().0
    }
}

#[cfg(all(target_os = "macos", not(debug_assertions)))]
mod keychain {
    use super::*;
    use security_framework::passwords::{get_generic_password, set_generic_password};

    const SERVICE: &str = "Flowdeck Mobile";
    const NOT_FOUND: i32 = -25300;

    // Separate app data folders (a development and an installed copy) get separate keys.
    fn account(folder: &Path) -> String {
        let hash = Sha256::digest(folder.to_string_lossy().as_bytes());
        format!("mac-identity:{}", &b64u(&hash)[..16])
    }

    pub fn load(folder: &Path) -> Result<Identity, String> {
        let account = account(folder);
        match get_generic_password(SERVICE, &account) {
            Ok(secret) => Identity::from_secret(std::str::from_utf8(&secret).unwrap_or_default()),
            Err(error) if error.code() == NOT_FOUND => {
                let (identity, secret) = Identity::generate();
                set_generic_password(SERVICE, &account, secret.as_bytes())
                    .map_err(|error| format!("키체인에 Mac 연결 키를 저장할 수 없습니다. {error}"))?;
                Ok(identity)
            }
            Err(error) => Err(format!("키체인에서 Mac 연결 키를 읽을 수 없습니다. {error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mobile_companion::rtc::protocol::verify;

    #[test]
    fn persists_the_key_and_signs_verifiably() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("keys/mac-key");
        let first = Identity::load_file(&file).unwrap();
        let second = Identity::load_file(&file).unwrap();
        assert_eq!(first.public(), second.public());
        assert_eq!(first.id().len(), 43);
        let signature = first.sign("hello");
        assert!(verify(second.public(), "hello", &signature));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}
