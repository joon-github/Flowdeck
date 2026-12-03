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
    access.revoke();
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
