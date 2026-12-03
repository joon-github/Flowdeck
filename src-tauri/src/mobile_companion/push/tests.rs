use super::*;
use p256::ecdsa::{VerifyingKey, signature::Verifier};

// RFC 8291 Appendix A.
const PLAINTEXT: &str = "When I grow up, I want to be a watermelon";
const SENDER_PRIVATE: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
const RECEIVER_PUBLIC: &str =
    "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
const SALT: &str = "DGv6ra1nlYgDCS1FRnbzlw";
const EXPECTED: &str = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";

fn subscription(endpoint: &str) -> Subscription {
    Subscription {
        endpoint: endpoint.into(),
        p256dh: RECEIVER_PUBLIC.into(),
        auth: AUTH.into(),
    }
}

#[test]
fn encrypts_the_rfc_8291_example_exactly() {
    let receiver = PublicKey::from_sec1_bytes(&decode(RECEIVER_PUBLIC).unwrap()).unwrap();
    let sender = SecretKey::from_slice(&decode(SENDER_PRIVATE).unwrap()).unwrap();
    let auth: [u8; 16] = decode(AUTH).unwrap().try_into().unwrap();
    let salt: [u8; 16] = decode(SALT).unwrap().try_into().unwrap();
    let body = encrypt(PLAINTEXT.as_bytes(), &receiver, &auth, &sender, salt).unwrap();
    assert_eq!(URL_SAFE_NO_PAD.encode(body), EXPECTED);
}

#[test]
fn refuses_a_payload_larger_than_one_record() {
    let receiver = PublicKey::from_sec1_bytes(&decode(RECEIVER_PUBLIC).unwrap()).unwrap();
    let sender = random_secret().unwrap();
    let error = encrypt(&[b'a'; 4080], &receiver, &[0; 16], &sender, [0; 16]).unwrap_err();
    assert_eq!(error, "휴대폰 알림 내용이 너무 깁니다.");
}

#[test]
fn accepts_only_https_endpoints_on_known_push_services() {
    for endpoint in [
        "https://web.push.apple.com/QGuQ",
        "https://fcm.googleapis.com/fcm/send/abc",
        "https://updates.push.services.mozilla.com/wpush/v2/abc",
        "https://wns2-par02p.notify.windows.com/w/?token=abc",
    ] {
        assert!(subscription(endpoint).validate().is_ok(), "{endpoint}");
    }
    for endpoint in [
        "http://web.push.apple.com/QGuQ",
        "https://evilpush.apple.com.example.com/x",
        "https://notpush.apple.com/x",
        "https://127.0.0.1/x",
        "https://web.push.apple.com:8443/x",
        "https://user@web.push.apple.com/x",
        "not a url",
    ] {
        assert!(subscription(endpoint).validate().is_err(), "{endpoint}");
    }
    let mut short_auth = subscription("https://web.push.apple.com/QGuQ");
    short_auth.auth = "AAAA".into();
    assert!(short_auth.validate().is_err());
    let mut bad_key = subscription("https://web.push.apple.com/QGuQ");
    bad_key.p256dh = URL_SAFE_NO_PAD.encode([4; 65]);
    assert!(bad_key.validate().is_err());
}

#[test]
fn signs_a_vapid_token_for_the_push_service_origin() {
    let sender = Sender::new(random_secret().unwrap()).unwrap();
    let endpoint = Url::parse("https://web.push.apple.com/QGuQ?x=1").unwrap();
    let header = sender.authorization(&endpoint, "https://flowdeck.example.ts.net");
    let (token, key) = header
        .strip_prefix("vapid t=")
        .and_then(|rest| rest.split_once(", k="))
        .unwrap();
    assert_eq!(key, sender.public_key());
    assert_eq!(decode(key).unwrap().len(), 65);

    let (unsigned, signature) = token.rsplit_once('.').unwrap();
    let verifying = VerifyingKey::from_sec1_bytes(&decode(key).unwrap()).unwrap();
    let signature = Signature::from_slice(&decode(signature).unwrap()).unwrap();
    verifying.verify(unsigned.as_bytes(), &signature).unwrap();

    let claims: serde_json::Value =
        serde_json::from_slice(&decode(unsigned.split('.').nth(1).unwrap()).unwrap()).unwrap();
    assert_eq!(claims["aud"], "https://web.push.apple.com");
    assert_eq!(claims["sub"], "https://flowdeck.example.ts.net");
    let now = crate::repository::timestamp() / 1000;
    let expires = claims["exp"].as_u64().unwrap();
    assert!(expires > now && expires <= now + 24 * 60 * 60);
}

#[test]
fn keeps_the_signing_key_across_loads() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("keys").join("vapid");
    let first = Sender::load(&file).unwrap();
    let second = Sender::load(&file).unwrap();
    assert_eq!(first.public_key(), second.public_key());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    std::fs::write(&file, "broken").unwrap();
    assert!(Sender::load(&file).is_err());
}
