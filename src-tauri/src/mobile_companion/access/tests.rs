use super::*;
use hyper::header::{HOST, ORIGIN};

fn local_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(HOST, "127.0.0.1:37645".parse().unwrap());
    headers.insert(ORIGIN, "http://127.0.0.1:37645".parse().unwrap());
    headers
}

fn remote_headers(login: Option<&str>) -> HeaderMap {
    let mut headers = local_headers();
    headers.insert(
        ORIGIN,
        "https://flowdeck.example.ts.net:8443".parse().unwrap(),
    );
    headers.insert(
        "x-forwarded-host",
        "flowdeck.example.ts.net:8443".parse().unwrap(),
    );
    headers.insert("x-forwarded-proto", "https".parse().unwrap());
    if let Some(login) = login {
        headers.insert("tailscale-user-login", login.parse().unwrap());
    }
    headers
}

#[test]
fn one_time_pairing_issues_revocable_identity_bound_access() {
    let mut access = Access::new(37645);
    access.set_origin(Some("https://flowdeck.example.ts.net:8443".into()));
    let phone = access
        .browser(&remote_headers(Some("owner@example.com")))
        .unwrap();
    let other = access
        .browser(&remote_headers(Some("other@example.com")))
        .unwrap();
    let code = access.rotate().code.clone();
    let token = access.pair(&phone, &code).unwrap();
    assert_eq!(access.pair(&phone, &code), Err(PairError::Expired));
    assert!(access.authenticated(&phone, &token));
    assert!(!access.authenticated(&other, &token));
    assert!(!access.authenticated(&access.browser(&local_headers()).unwrap(), &token));
    access.revoke().unwrap();
    assert!(!access.authenticated(&phone, &token));
}

#[test]
fn rejects_unidentified_proxies_foreign_origins_and_rebound_hosts() {
    let mut access = Access::new(37645);
    access.set_origin(Some("https://flowdeck.example.ts.net:8443".into()));
    assert!(access.browser(&remote_headers(None)).is_none());
    let mut remote = remote_headers(Some("owner@example.com"));
    remote.insert("x-forwarded-proto", "http".parse().unwrap());
    assert!(access.browser(&remote).is_none());
    let mut local = local_headers();
    local.insert(ORIGIN, "https://elsewhere.example".parse().unwrap());
    let identity = access.browser(&local).unwrap();
    assert!(!identity.accepts_api(&local, true));
    local.insert(HOST, "rebound.example:37645".parse().unwrap());
    assert!(access.browser(&local).is_none());
}

#[test]
fn locks_out_guessing_expires_codes_and_revokes_on_origin_change() {
    let mut access = Access::new(37645);
    let browser = access.browser(&local_headers()).unwrap();
    let code = access.rotate().code.clone();
    let wrong = if code == "0000-0000" {
        "FFFF-FFFF"
    } else {
        "0000-0000"
    };
    for _ in 1..PAIR_ATTEMPTS {
        assert_eq!(access.pair(&browser, wrong), Err(PairError::Invalid));
    }
    assert_eq!(access.pair(&browser, wrong), Err(PairError::RateLimited));
    assert_eq!(access.pair(&browser, &code), Err(PairError::Expired));
    access.rotate();
    access.pairing.as_mut().unwrap().deadline = Instant::now();
    let code = access.pairing.as_ref().unwrap().view.code.clone();
    assert_eq!(access.pair(&browser, &code), Err(PairError::Expired));
    let code = access.rotate().code.clone();
    let token = access.pair(&browser, &code).unwrap();
    access.set_origin(Some("https://flowdeck.example.ts.net:8443".into()));
    assert!(!access.authenticated(&browser, &token));
}

#[test]
fn only_a_bare_tailscale_https_origin_can_be_configured() {
    assert_eq!(
        https_origin(" https://Desk.Tail.ts.net:8443/ ").unwrap(),
        "https://desk.tail.ts.net:8443"
    );
    for invalid in [
        "https://example.com",
        "http://pc.example.ts.net",
        "https://pc.example.ts.net/login",
        "https://pc.example.ts.net/?key=x",
        "https://a@pc.example.ts.net",
        "https://ts.net",
    ] {
        assert!(https_origin(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn terminal_permission_needs_a_paired_phone_and_ends_with_the_pairing() {
    let mut access = Access::new(37645);
    assert!(access.set_terminal(true).is_err());
    assert_eq!(access.terminal_epoch(), None);

    let phone = access.browser(&local_headers()).unwrap();
    let code = access.rotate().code.clone();
    access.pair(&phone, &code).unwrap();
    assert_eq!(
        access.terminal_epoch(),
        None,
        "pairing alone does not allow a shell"
    );
    access.set_terminal(true).unwrap();
    let allowed = access.terminal_epoch().unwrap();

    access.set_terminal(false).unwrap();
    assert_eq!(access.terminal_epoch(), None);
    access.set_terminal(true).unwrap();
    let again = access.terminal_epoch().unwrap();
    assert_ne!(allowed, again, "re-allowing does not revive earlier shells");

    access.revoke().unwrap();
    assert_eq!(access.terminal_epoch(), None);
    let code = access.rotate().code.clone();
    access.pair(&phone, &code).unwrap();
    assert_eq!(
        access.terminal_epoch(),
        None,
        "a new pairing starts without terminal access"
    );
}

const SERVE_ORIGIN: &str = "https://flowdeck.example.ts.net:8443";

fn paired_store(file: &std::path::Path) -> (Browser, String) {
    let mut access = Access::with_store(37645, file.to_path_buf());
    access.set_origin(Some(SERVE_ORIGIN.into()));
    let phone = access
        .browser(&remote_headers(Some("owner@example.com")))
        .unwrap();
    let code = access.rotate().code.clone();
    let token = access.pair(&phone, &code).unwrap();
    access.shutdown();
    (phone, token)
}

#[test]
fn a_paired_phone_survives_a_server_restart_at_the_same_address() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mobile-companion").join("session.json");
    let (phone, token) = paired_store(&file);
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(
        !saved.contains(&token),
        "only a hash of the cookie is stored"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let mut restarted = Access::with_store(37645, file.clone());
    assert!(
        !restarted.authenticated(&phone, &token),
        "nothing is trusted before the address is known"
    );
    restarted.set_origin(Some(SERVE_ORIGIN.into()));
    assert!(restarted.authenticated(&phone, &token));
    assert!(!restarted.authenticated(&phone, &"0".repeat(32)));
    let other = restarted
        .browser(&remote_headers(Some("other@example.com")))
        .unwrap();
    assert!(!restarted.authenticated(&other, &token));
    assert_eq!(
        restarted.terminal_epoch(),
        None,
        "terminal access is not restored"
    );

    restarted.set_origin(None);
    assert!(!restarted.authenticated(&phone, &token));
    restarted.set_origin(Some(SERVE_ORIGIN.into()));
    assert!(
        restarted.authenticated(&phone, &token),
        "a dropped route keeps the saved phone"
    );

    restarted.revoke().unwrap();
    assert!(!file.exists());
}

#[test]
fn a_changed_address_or_expired_session_forgets_the_saved_phone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("session.json");
    let (phone, token) = paired_store(&file);
    let mut moved = Access::with_store(37645, file.clone());
    moved.set_origin(Some("https://flowdeck.example.ts.net:9443".into()));
    assert!(!moved.paired());
    assert!(!file.exists());

    let (_, _) = paired_store(&file);
    let mut saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    saved["expiresAt"] = serde_json::json!(crate::repository::timestamp() - 1);
    std::fs::write(&file, saved.to_string()).unwrap();
    let mut expired = Access::with_store(37645, file.clone());
    expired.set_origin(Some(SERVE_ORIGIN.into()));
    assert!(!expired.authenticated(&phone, &token));
    assert!(!file.exists());
}

fn subscription(endpoint: &str) -> Subscription {
    Subscription {
        endpoint: endpoint.into(),
        p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(),
        auth: "BTBZMqHH6r4Tts7J_aSIgg".into(),
    }
}

#[test]
fn the_push_subscription_follows_the_paired_phone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mobile-companion").join("session.json");
    let (phone, _) = paired_store(&file);

    let mut access = Access::with_store(37645, file.clone());
    access.set_origin(Some(SERVE_ORIGIN.into()));
    assert_eq!(access.push(), None);
    let first = subscription("https://web.push.apple.com/first");
    access.set_push(Some(first.clone()));
    assert_eq!(access.push(), Some(&first));

    let mut restarted = Access::with_store(37645, file.clone());
    restarted.set_origin(Some(SERVE_ORIGIN.into()));
    assert_eq!(restarted.push(), Some(&first), "the subscription survives a restart");

    let second = subscription("https://web.push.apple.com/second");
    restarted.set_push(Some(second.clone()));
    restarted.drop_push(&first.endpoint);
    assert_eq!(restarted.push(), Some(&second), "a stale rejection keeps the newer subscription");
    restarted.drop_push(&second.endpoint);
    assert_eq!(restarted.push(), None);

    restarted.set_push(Some(second));
    let code = restarted.rotate().code.clone();
    restarted.pair(&phone, &code).unwrap();
    assert_eq!(restarted.push(), None, "pairing again starts without a subscription");

    restarted.set_push(Some(first));
    restarted.revoke().unwrap();
    assert_eq!(restarted.push(), None);
    assert!(!file.exists());
}

#[test]
fn a_saved_subscription_outside_the_push_services_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mobile-companion").join("session.json");
    paired_store(&file);
    let mut saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    saved["push"] = serde_json::to_value(subscription("https://attacker.example/collect")).unwrap();
    std::fs::write(&file, saved.to_string()).unwrap();

    let mut access = Access::with_store(37645, file);
    access.set_origin(Some(SERVE_ORIGIN.into()));
    assert!(access.paired());
    assert_eq!(access.push(), None);
}

#[test]
fn previews_need_permission_the_paired_login_and_their_own_cookie() {
    let mut access = Access::new(37645);
    access.set_origin(Some("https://flowdeck.example.ts.net:8443".into()));
    assert_eq!(access.set_preview(true), Err("휴대폰을 먼저 연결하세요."));
    let phone = access.browser(&remote_headers(Some("owner@example.com"))).unwrap();
    let code = access.rotate().code.clone();
    let session = access.pair(&phone, &code).unwrap();
    assert!(access.issue_preview_cookie().is_none(), "off until the desktop allows it");

    access.set_preview(true).unwrap();
    assert!(access.preview_login(Some("owner@example.com")));
    assert!(!access.preview_login(Some("other@example.com")));
    assert!(!access.preview_allows(Some("owner@example.com"), Some(&session)), "the session cookie is not a preview cookie");
    let first = access.issue_preview_cookie().unwrap();
    assert!(access.preview_allows(Some("owner@example.com"), Some(&first)));
    assert!(!access.preview_allows(Some("other@example.com"), Some(&first)));
    assert!(!access.preview_allows(None, Some(&first)));
    let second = access.issue_preview_cookie().unwrap();
    assert!(!access.preview_allows(Some("owner@example.com"), Some(&first)), "a new cookie replaces the old one");
    assert!(access.preview_allows(Some("owner@example.com"), Some(&second)));

    access.set_preview(false).unwrap();
    assert!(!access.preview_allows(Some("owner@example.com"), Some(&second)));
    access.set_preview(true).unwrap();
    assert!(!access.preview_allows(Some("owner@example.com"), Some(&second)), "allowing again starts over");
    access.revoke().unwrap();
    assert!(!access.preview());
}
