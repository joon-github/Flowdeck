//! One QR invitation: proves the phone scanned it and binds both keys before the person approves.

use super::{
    identity::Identity,
    protocol::{self, b64u, transcript},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub const INVITE_TTL: Duration = Duration::from_secs(300);
const ATTEMPTS: u8 = 6;
const MAX_CHALLENGES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairError {
    Expired,
    Used,
    Busy,
    RateLimited,
    Invalid,
}

impl PairError {
    pub fn message(self) -> Value {
        let (code, message) = match self {
            Self::Expired => ("invite-expired", "QR이 만료되었습니다. Mac에서 새 QR을 표시하세요."),
            Self::Used => ("invite-used", "이미 사용한 QR입니다. Mac에서 새 QR을 표시하세요."),
            Self::Busy => ("invite-busy", "다른 기기가 이 QR로 연결 중입니다. Mac에서 새 QR을 표시하세요."),
            Self::RateLimited => ("rate-limited", "시도 횟수를 초과했습니다. Mac에서 새 QR을 표시하세요."),
            Self::Invalid => ("pair-invalid", "QR 정보를 확인할 수 없습니다. Mac에서 새 QR을 표시하세요."),
        };
        json!({"t": "error", "code": code, "message": message})
    }
}

struct Challenge {
    peer: String,
    device_key: String,
    nonce_p: String,
    nonce_m: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingView {
    pub name: String,
    pub code: String,
}

pub struct Claim {
    pub peer: String,
    pub device_key: String,
    pub view: PendingView,
    nonce_m: String,
}

pub struct Invite {
    pub id: String,
    secret: [u8; 32],
    pub expires_at: u64,
    deadline: Instant,
    attempts: u8,
    challenges: Vec<Challenge>,
    claim: Option<Claim>,
}

impl Invite {
    pub fn new() -> Self {
        Self {
            id: protocol::random_id(),
            secret: protocol::random_bytes(),
            expires_at: crate::repository::timestamp() + INVITE_TTL.as_millis() as u64,
            deadline: Instant::now() + INVITE_TTL,
            attempts: 0,
            challenges: Vec::new(),
            claim: None,
        }
    }

    #[cfg(test)]
    pub fn secret(&self) -> [u8; 32] {
        self.secret
    }

    pub fn live(&self) -> bool {
        Instant::now() < self.deadline
    }

    /// The QR content. The secret travels in the fragment, which browsers never send to a server.
    pub fn link(&self, web: &str, mac_id: &str) -> String {
        let payload = json!({"v": 1, "mac": mac_id, "invite": self.id, "secret": b64u(&self.secret)});
        format!("{}/#pair={}", web.trim_end_matches('/'), b64u(payload.to_string().as_bytes()))
    }

    pub fn claim(&self) -> Option<&Claim> {
        self.claim.as_ref()
    }

    fn check(&self) -> Result<(), PairError> {
        if !self.live() {
            return Err(PairError::Expired);
        }
        if self.attempts >= ATTEMPTS {
            return Err(PairError::RateLimited);
        }
        Ok(())
    }

    pub fn hello(&mut self, identity: &Identity, peer: &str, device_key: &str, nonce_p: &str) -> Result<Value, PairError> {
        self.check()?;
        if self.claim.is_some() {
            return Err(PairError::Busy);
        }
        if protocol::public_key(device_key).is_none() || !is_nonce(nonce_p) {
            self.attempts += 1;
            return Err(PairError::Invalid);
        }
        self.challenges.retain(|challenge| challenge.peer != peer);
        if self.challenges.len() >= MAX_CHALLENGES {
            self.challenges.remove(0);
        }
        let nonce_m = protocol::nonce();
        let signed = transcript(
            "flowdeck/pair/mac/v1",
            &[&self.id, identity.public(), device_key, nonce_p, &nonce_m],
        );
        let reply = json!({"t": "pair-challenge", "mac": identity.public(), "nonce": nonce_m, "sig": identity.sign(&signed)});
        self.challenges.push(Challenge {
            peer: peer.to_owned(),
            device_key: device_key.to_owned(),
            nonce_p: nonce_p.to_owned(),
            nonce_m,
        });
        Ok(reply)
    }

    pub fn proof(
        &mut self,
        identity: &Identity,
        peer: &str,
        proof: &str,
        signature: &str,
        name: &str,
    ) -> Result<Value, PairError> {
        self.check()?;
        if self.claim.is_some() {
            return Err(PairError::Busy);
        }
        let index = self.challenges.iter().position(|challenge| challenge.peer == peer).ok_or(PairError::Invalid)?;
        let challenge = &self.challenges[index];
        let signed = transcript(
            "flowdeck/pair/device/v1",
            &[&self.id, identity.public(), &challenge.device_key, &challenge.nonce_p, &challenge.nonce_m],
        );
        if !protocol::proof_matches(&self.secret, &signed, proof)
            || !protocol::verify(&challenge.device_key, &signed, signature)
        {
            self.attempts += 1;
            self.challenges.remove(index);
            return Err(if self.attempts >= ATTEMPTS { PairError::RateLimited } else { PairError::Invalid });
        }
        let challenge = self.challenges.remove(index);
        self.challenges.clear();
        let view = PendingView { name: device_name(name), code: protocol::confirm_code(&signed) };
        let reply = json!({"t": "pair-pending", "code": view.code});
        self.claim = Some(Claim {
            peer: challenge.peer,
            device_key: challenge.device_key,
            view,
            nonce_m: challenge.nonce_m,
        });
        Ok(reply)
    }

    /// The phone's confirmation that the Mac approved it, signed so a relay cannot forge one.
    pub fn done(&self, identity: &Identity, device_id: &str) -> Option<Value> {
        let claim = self.claim.as_ref()?;
        let signed = transcript("flowdeck/pair/done/v1", &[&self.id, device_id, &claim.device_key, &claim.nonce_m]);
        Some(json!({"t": "pair-done", "deviceId": device_id, "sig": identity.sign(&signed)}))
    }
}

fn is_nonce(value: &str) -> bool {
    protocol::unb64u(value).is_some_and(|bytes| bytes.len() == 32)
}

fn device_name(name: &str) -> String {
    let name: String = name.chars().filter(|char| !char.is_control()).take(40).collect();
    let name = name.trim();
    if name.is_empty() { "휴대폰".to_owned() } else { name.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mobile_companion::rtc::protocol::{proof as hmac, verify};

    struct Phone {
        key: Identity,
        nonce: String,
    }

    impl Phone {
        fn new() -> Self {
            Self { key: Identity::ephemeral(), nonce: protocol::nonce() }
        }

        fn answer(&self, invite: &Invite, challenge: &Value, secret: &[u8]) -> (String, String) {
            let mac = challenge["mac"].as_str().unwrap();
            let signed = transcript(
                "flowdeck/pair/device/v1",
                &[&invite.id, mac, self.key.public(), &self.nonce, challenge["nonce"].as_str().unwrap()],
            );
            (hmac(secret, &signed), self.key.sign(&signed))
        }
    }

    #[test]
    fn pairs_a_phone_that_holds_the_secret_and_its_key() {
        let mac = Identity::ephemeral();
        let mut invite = Invite::new();
        let secret = invite.secret;
        let phone = Phone::new();
        let challenge = invite.hello(&mac, "p1", phone.key.public(), &phone.nonce).unwrap();
        let signed = transcript(
            "flowdeck/pair/mac/v1",
            &[&invite.id, mac.public(), phone.key.public(), &phone.nonce, challenge["nonce"].as_str().unwrap()],
        );
        assert!(verify(challenge["mac"].as_str().unwrap(), &signed, challenge["sig"].as_str().unwrap()));
        let (proof, signature) = phone.answer(&invite, &challenge, &secret);
        let pending = invite.proof(&mac, "p1", &proof, &signature, " iPhone\n Safari ").unwrap();
        assert_eq!(pending["code"].as_str().unwrap().len(), 6);
        let claim = invite.claim().unwrap();
        assert_eq!(claim.view.name, "iPhone Safari");
        assert_eq!(claim.device_key, phone.key.public());
        let done = invite.done(&mac, "device-1").unwrap();
        let signed = transcript(
            "flowdeck/pair/done/v1",
            &[&invite.id, "device-1", phone.key.public(), challenge["nonce"].as_str().unwrap()],
        );
        assert!(verify(mac.public(), &signed, done["sig"].as_str().unwrap()));
    }

    #[test]
    fn refuses_a_wrong_secret_a_swapped_key_and_a_second_phone() {
        let mac = Identity::ephemeral();
        let mut invite = Invite::new();
        let secret = invite.secret;
        let phone = Phone::new();
        let challenge = invite.hello(&mac, "p1", phone.key.public(), &phone.nonce).unwrap();
        let (_, signature) = phone.answer(&invite, &challenge, &secret);
        let (wrong, _) = phone.answer(&invite, &challenge, &[0; 32]);
        assert_eq!(invite.proof(&mac, "p1", &wrong, &signature, "x"), Err(PairError::Invalid));

        // A relay that swaps in its own key cannot sign for the phone's key.
        let attacker = Phone::new();
        let challenge = invite.hello(&mac, "p1", phone.key.public(), &phone.nonce).unwrap();
        let (proof, _) = phone.answer(&invite, &challenge, &secret);
        let forged = attacker.key.sign("anything");
        assert_eq!(invite.proof(&mac, "p1", &proof, &forged, "x"), Err(PairError::Invalid));

        let challenge = invite.hello(&mac, "p1", phone.key.public(), &phone.nonce).unwrap();
        let (proof, signature) = phone.answer(&invite, &challenge, &secret);
        invite.proof(&mac, "p1", &proof, &signature, "x").unwrap();
        let other = Phone::new();
        assert_eq!(invite.hello(&mac, "p2", other.key.public(), &other.nonce), Err(PairError::Busy));
    }

    #[test]
    fn stops_after_repeated_failures() {
        let mac = Identity::ephemeral();
        let mut invite = Invite::new();
        let phone = Phone::new();
        for _ in 0..ATTEMPTS {
            let challenge = invite.hello(&mac, "p", phone.key.public(), &phone.nonce).unwrap();
            let (proof, signature) = phone.answer(&invite, &challenge, &[1; 32]);
            let _ = invite.proof(&mac, "p", &proof, &signature, "x");
        }
        assert_eq!(invite.hello(&mac, "p", phone.key.public(), &phone.nonce), Err(PairError::RateLimited));
    }

    #[test]
    fn link_carries_the_secret_only_in_the_fragment() {
        let invite = Invite::new();
        let link = invite.link("https://m.example.com/", "MAC");
        let (base, fragment) = link.split_once("#pair=").unwrap();
        assert_eq!(base, "https://m.example.com/");
        let payload: Value = serde_json::from_slice(&protocol::unb64u(fragment).unwrap()).unwrap();
        assert_eq!(payload["mac"], "MAC");
        assert_eq!(payload["secret"], b64u(&invite.secret));
    }
}
