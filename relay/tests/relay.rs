use std::{
    net::SocketAddr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use flowdeck_relay::{
    CLOSE_REPLACED, Config, MAC_LABEL, MAX_MESSAGE, MAX_PHONES_PER_MAC, Relay, TUNNEL_LABEL,
};
use futures_util::{SinkExt, StreamExt};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Bytes, Message},
};

type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(5);
const PREVIEW_DOMAIN: &str = "preview.test";
const PREVIEW_ID: &str = "abcdefghijklmnopqrstuvwxyz";
const TURN_SECRET: &[u8] = b"turn-secret";

fn config() -> Config {
    let any = Some("127.0.0.1:0".parse().unwrap());
    Config {
        web: any,
        signal: any,
        preview: any,
        public_web: Some("https://m.example.com".into()),
        public_signal: Some("wss://signal.example.com".into()),
        preview_domain: Some(PREVIEW_DOMAIN.into()),
        stun_urls: vec!["stun:stun.example.com:3478".into()],
        ..Config::default()
    }
}

async fn relay() -> Relay {
    flowdeck_relay::start(config()).await.unwrap()
}

struct MacKey {
    key: SigningKey,
}

impl MacKey {
    fn new(seed: u8) -> Self {
        Self {
            key: SigningKey::from_slice(&[seed; 32]).unwrap(),
        }
    }

    fn raw(&self) -> Vec<u8> {
        let raw = self.key.verifying_key().to_sec1_bytes().to_vec();
        assert_eq!(raw.len(), 65);
        raw
    }

    fn public(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.raw())
    }

    fn id(&self) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(self.raw()))
    }

    fn sign(&self, message: &str) -> String {
        let signature: Signature = self.key.sign(message.as_bytes());
        URL_SAFE_NO_PAD.encode(signature.to_bytes())
    }
}

async fn connect(addr: SocketAddr, path: &str) -> Client {
    connect_async(format!("ws://{addr}{path}")).await.unwrap().0
}

async fn send(client: &mut Client, value: Value) {
    client.send(Message::text(value.to_string())).await.unwrap();
}

async fn next_message(client: &mut Client) -> Option<Message> {
    loop {
        match timeout(WAIT, client.next()).await.expect("message in time") {
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(message)) => return Some(message),
            _ => return None,
        }
    }
}

async fn recv(client: &mut Client) -> Value {
    match next_message(client).await {
        Some(Message::Text(text)) => serde_json::from_str(&text).unwrap(),
        other => panic!("expected text, got {other:?}"),
    }
}

async fn recv_text(client: &mut Client) -> String {
    match next_message(client).await {
        Some(Message::Text(text)) => text.to_string(),
        other => panic!("expected text, got {other:?}"),
    }
}

async fn recv_binary(client: &mut Client) -> (u8, u32, Vec<u8>) {
    match next_message(client).await {
        Some(Message::Binary(bytes)) => (
            bytes[0],
            u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]),
            bytes[5..].to_vec(),
        ),
        other => panic!("expected binary, got {other:?}"),
    }
}

async fn expect_close(client: &mut Client) -> Option<u16> {
    loop {
        match timeout(WAIT, client.next()).await.expect("close in time") {
            Some(Ok(Message::Close(frame))) => return frame.map(|frame| u16::from(frame.code)),
            Some(Ok(_)) => continue,
            _ => return None,
        }
    }
}

async fn mac_auth(addr: SocketAddr, path: &str, key: &MacKey, label: &str) -> Client {
    let mut client = connect(addr, path).await;
    send(&mut client, json!({"t": "mac-hello", "mac": key.public()})).await;
    let challenge = recv(&mut client).await;
    assert_eq!(challenge["t"], "challenge");
    let nonce = challenge["nonce"].as_str().unwrap();
    assert_eq!(URL_SAFE_NO_PAD.decode(nonce).unwrap().len(), 32);
    let sig = key.sign(&format!("{label}\n{nonce}"));
    send(&mut client, json!({"t": "mac-auth", "sig": sig})).await;
    client
}

async fn mac(addr: SocketAddr, key: &MacKey) -> Client {
    let mut client = mac_auth(addr, "/signal", key, MAC_LABEL).await;
    let ready = recv(&mut client).await;
    assert_eq!(
        ready,
        json!({"t": "ready", "macId": key.id(), "turn": false})
    );
    client
}

async fn phone(addr: SocketAddr, mac_id: &str) -> (Client, String, bool) {
    let mut client = connect(addr, "/signal").await;
    send(&mut client, json!({"t": "phone-hello", "mac": mac_id})).await;
    let ready = recv(&mut client).await;
    assert_eq!(ready["t"], "ready");
    let peer = ready["peer"].as_str().unwrap().to_owned();
    assert_eq!(peer.len(), 22);
    (client, peer, ready["online"].as_bool().unwrap())
}

#[tokio::test]
async fn mac_authenticates_with_signed_nonce() {
    let relay = relay().await;
    let key = MacKey::new(1);
    let _mac = mac(relay.signal.unwrap(), &key).await;
}

#[tokio::test]
async fn mac_auth_rejects_bad_signature_and_wrong_label() {
    let relay = relay().await;
    let addr = relay.signal.unwrap();
    let key = MacKey::new(1);

    let mut wrong_label = mac_auth(addr, "/signal", &key, TUNNEL_LABEL).await;
    assert_eq!(
        recv(&mut wrong_label).await,
        json!({"t": "error", "code": "auth"})
    );
    assert_eq!(expect_close(&mut wrong_label).await, Some(1008));

    let mut forged = connect(addr, "/signal").await;
    send(&mut forged, json!({"t": "mac-hello", "mac": key.public()})).await;
    recv(&mut forged).await;
    let sig = MacKey::new(2).sign("flowdeck/relay/mac/v1\nwhatever");
    send(&mut forged, json!({"t": "mac-auth", "sig": sig})).await;
    assert_eq!(
        recv(&mut forged).await,
        json!({"t": "error", "code": "auth"})
    );
    assert_eq!(expect_close(&mut forged).await, Some(1008));

    let mut bad_key = connect(addr, "/signal").await;
    send(&mut bad_key, json!({"t": "mac-hello", "mac": "AAAA"})).await;
    assert_eq!(
        recv(&mut bad_key).await,
        json!({"t": "error", "code": "auth"})
    );
}

#[tokio::test]
async fn forwards_between_phone_and_mac() {
    let relay = relay().await;
    let addr = relay.signal.unwrap();
    let key = MacKey::new(3);
    let mut mac = mac(addr, &key).await;
    let (mut phone, peer, online) = phone(addr, &key.id()).await;
    assert!(online);

    phone
        .send(Message::text(
            r#"{"t":"send","data":{"t":"hello","n":1.50}}"#,
        ))
        .await
        .unwrap();
    assert_eq!(
        recv_text(&mut mac).await,
        format!(r#"{{"t":"from","peer":"{peer}","data":{{"t":"hello","n":1.50}}}}"#)
    );

    send(
        &mut mac,
        json!({"t": "send", "peer": peer, "data": {"t": "challenge"}}),
    )
    .await;
    assert_eq!(
        recv(&mut phone).await,
        json!({"t": "from", "data": {"t": "challenge"}})
    );

    send(
        &mut mac,
        json!({"t": "send", "peer": "unknown-peer", "data": {}}),
    )
    .await;
    assert_eq!(
        recv(&mut mac).await,
        json!({"t": "peer-closed", "peer": "unknown-peer"})
    );

    phone.close(None).await.unwrap();
    assert_eq!(
        recv(&mut mac).await,
        json!({"t": "peer-closed", "peer": peer})
    );
}

#[tokio::test]
async fn waiting_phones_hear_mac_online_and_offline() {
    let relay = relay().await;
    let addr = relay.signal.unwrap();
    let key = MacKey::new(4);
    let (mut phone, _, online) = phone(addr, &key.id()).await;
    assert!(!online);

    send(&mut phone, json!({"t": "send", "data": {}})).await;
    assert_eq!(
        recv(&mut phone).await,
        json!({"t": "error", "code": "mac-offline"})
    );

    let mut mac = mac(addr, &key).await;
    assert_eq!(recv(&mut phone).await, json!({"t": "mac-online"}));

    mac.close(None).await.unwrap();
    assert_eq!(recv(&mut phone).await, json!({"t": "mac-offline"}));

    send(&mut phone, json!({"t": "send", "data": {}})).await;
    assert_eq!(
        recv(&mut phone).await,
        json!({"t": "error", "code": "mac-offline"})
    );
}

#[tokio::test]
async fn new_mac_connection_replaces_the_old_one() {
    let relay = relay().await;
    let addr = relay.signal.unwrap();
    let key = MacKey::new(5);
    let mut old = mac(addr, &key).await;
    let (mut phone, peer, _) = phone(addr, &key.id()).await;

    let mut new = mac(addr, &key).await;
    assert_eq!(expect_close(&mut old).await, Some(CLOSE_REPLACED));
    assert_eq!(recv(&mut phone).await, json!({"t": "mac-online"}));

    send(&mut phone, json!({"t": "send", "data": {"x": 1}})).await;
    assert_eq!(
        recv(&mut new).await,
        json!({"t": "from", "peer": peer, "data": {"x": 1}})
    );
    // The replaced connection going away must not mark the Mac offline.
    send(
        &mut new,
        json!({"t": "send", "peer": peer, "data": {"y": 2}}),
    )
    .await;
    assert_eq!(
        recv(&mut phone).await,
        json!({"t": "from", "data": {"y": 2}})
    );
}

#[tokio::test]
async fn closes_oversized_messages() {
    let relay = relay().await;
    let (mut phone, _, _) = phone(relay.signal.unwrap(), &MacKey::new(6).id()).await;
    let big = format!(r#"{{"t":"send","data":"{}"}}"#, "x".repeat(MAX_MESSAGE));
    let _ = phone.send(Message::text(big)).await;
    assert_eq!(expect_close(&mut phone).await, Some(1009));
}

#[tokio::test]
async fn rate_limits_each_connection() {
    let relay = relay().await;
    let (mut phone, _, _) = phone(relay.signal.unwrap(), &MacKey::new(7).id()).await;
    for _ in 0..70 {
        let _ = phone.send(Message::text(r#"{"t":"send","data":{}}"#)).await;
    }
    let mut offline = 0;
    loop {
        let message = recv(&mut phone).await;
        if message["code"] == "rate-limited" {
            break;
        }
        assert_eq!(message["code"], "mac-offline");
        offline += 1;
    }
    // The hello consumed one token from the bucket of 60.
    assert_eq!(offline, 59);
    assert_eq!(expect_close(&mut phone).await, Some(1008));
}

#[tokio::test]
async fn caps_phones_per_mac_and_sockets_per_ip() {
    let relay = relay().await;
    let addr = relay.signal.unwrap();
    let mac_id = MacKey::new(8).id();
    let mut phones = Vec::new();
    for _ in 0..MAX_PHONES_PER_MAC {
        phones.push(phone(addr, &mac_id).await.0);
    }
    let mut extra = connect(addr, "/signal").await;
    send(&mut extra, json!({"t": "phone-hello", "mac": mac_id})).await;
    assert_eq!(
        recv(&mut extra).await,
        json!({"t": "error", "code": "too-many-phones"})
    );
    drop(extra);

    let mut idle = Vec::new();
    while phones.len() + idle.len() < 32 {
        idle.push(connect(addr, "/signal").await);
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(connect_async(format!("ws://{addr}/signal")).await.is_err());
}

#[tokio::test]
async fn issues_turn_credentials_with_a_cap() {
    let mut config = config();
    config.turn_urls = vec!["turn:turn.example.com:3478?transport=udp".into()];
    config.turn_secret = Some(TURN_SECRET.to_vec());
    let relay = flowdeck_relay::start(config).await.unwrap();
    let key = MacKey::new(9);
    let mut mac = mac_auth(relay.signal.unwrap(), "/signal", &key, MAC_LABEL).await;
    assert_eq!(recv(&mut mac).await["turn"], true);

    send(&mut mac, json!({"t": "turn", "peer": "p1"})).await;
    let reply = recv(&mut mac).await;
    assert_eq!(reply["t"], "turn");
    assert_eq!(reply["peer"], "p1");
    let servers = reply["iceServers"].as_array().unwrap();
    assert_eq!(servers[0], json!({"urls": ["stun:stun.example.com:3478"]}));
    let turn = &servers[1];
    assert_eq!(
        turn["urls"],
        json!(["turn:turn.example.com:3478?transport=udp"])
    );
    let username = turn["username"].as_str().unwrap();
    let (expiry, who) = username.split_once(':').unwrap();
    assert_eq!(who, &key.id()[..16]);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let expiry: u64 = expiry.parse().unwrap();
    assert!((now + 590..=now + 610).contains(&expiry));
    assert_eq!(
        turn["credential"],
        flowdeck_relay::turn_credential(TURN_SECRET, username)
    );

    for _ in 1..30 {
        send(&mut mac, json!({"t": "turn", "peer": "p1"})).await;
        assert_eq!(recv(&mut mac).await["t"], "turn");
    }
    send(&mut mac, json!({"t": "turn", "peer": "p1"})).await;
    assert_eq!(
        recv(&mut mac).await,
        json!({"t": "error", "code": "turn-limited", "peer": "p1"})
    );
}

#[tokio::test]
async fn turn_disabled_returns_stun_only() {
    let relay = relay().await;
    let mut mac = mac(relay.signal.unwrap(), &MacKey::new(10)).await;
    send(&mut mac, json!({"t": "turn", "peer": "p"})).await;
    assert_eq!(
        recv(&mut mac).await["iceServers"],
        json!([{"urls": ["stun:stun.example.com:3478"]}])
    );
}

async fn http(addr: SocketAddr, host: &str, path: &str) -> (String, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    timeout(WAIT, stream.read_to_end(&mut response))
        .await
        .unwrap()
        .unwrap();
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("response head");
    let head = String::from_utf8(response[..split].to_vec())
        .unwrap()
        .to_ascii_lowercase();
    (head, response[split + 4..].to_vec())
}

#[tokio::test]
async fn web_serves_config_and_assets_with_policy() {
    let relay = relay().await;
    let addr = relay.web.unwrap();

    let (head, body) = http(addr, "m.example.com", "/config.json").await;
    assert!(head.starts_with("http/1.1 200"));
    assert!(head.contains("content-type: application/json"));
    assert!(head.contains("cache-control: no-store"));
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({
            "v": 1,
            "signal": "wss://signal.example.com/signal",
            "tunnel": "wss://signal.example.com/tunnel",
            "previewDomain": PREVIEW_DOMAIN,
        })
    );

    let (head, body) = http(addr, "m.example.com", "/rtc.js").await;
    assert!(head.starts_with("http/1.1 200"));
    assert!(head.contains("content-type: text/javascript"));
    assert!(head.contains("connect-src 'self' wss://signal.example.com;"));
    assert!(head.contains("default-src 'none'"));
    assert!(head.contains("frame-ancestors 'none'"));
    assert!(head.contains("x-content-type-options: nosniff"));
    assert!(head.contains("referrer-policy: no-referrer"));
    assert!(head.contains("x-frame-options: deny"));
    assert!(head.contains("cache-control: no-store"));
    assert!(!body.is_empty());

    for path in [
        "/",
        "/app.js",
        "/chat.js",
        "/terminal.js",
        "/push.js",
        "/preview.js",
        "/git.js",
        "/app.css",
        "/sw.js",
        "/manifest.webmanifest",
        "/xterm.js",
        "/xterm-fit.js",
        "/xterm.css",
    ] {
        let (head, _) = http(addr, "m.example.com", path).await;
        assert!(head.starts_with("http/1.1 200"), "{path}");
    }

    let (head, _) = http(addr, "m.example.com", "/icon.png").await;
    assert!(head.contains("content-type: image/png"));
    assert!(!head.contains("no-store"));

    let (head, _) = http(addr, "m.example.com", "/missing").await;
    assert!(head.starts_with("http/1.1 404"));
}

async fn tunnel(addr: SocketAddr, key: &MacKey) -> Client {
    let mut client = mac_auth(addr, "/tunnel", key, TUNNEL_LABEL).await;
    assert_eq!(recv(&mut client).await["t"], "ready");
    client
}

async fn expose(tunnel: &mut Client, id: &str) {
    send(tunnel, json!({"t": "expose", "id": id})).await;
    assert_eq!(
        recv(tunnel).await,
        json!({"t": "exposed", "id": id, "url": format!("https://{id}.{PREVIEW_DOMAIN}")})
    );
}

fn frame(kind: u8, stream: u32, payload: &[u8]) -> Message {
    let mut bytes = vec![kind];
    bytes.extend_from_slice(&stream.to_be_bytes());
    bytes.extend_from_slice(payload);
    Message::Binary(Bytes::from(bytes))
}

async fn open_browser(addr: SocketAddr, id: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!("GET /index.html HTTP/1.1\r\nHost: {id}.{PREVIEW_DOMAIN}:443\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    stream
}

#[tokio::test]
async fn tunnel_carries_preview_requests() {
    let relay = relay().await;
    let key = MacKey::new(11);
    let mut tunnel = tunnel(relay.signal.unwrap(), &key).await;
    expose(&mut tunnel, PREVIEW_ID).await;

    let mut browser = open_browser(relay.preview.unwrap(), PREVIEW_ID).await;
    let (kind, stream, payload) = recv_binary(&mut tunnel).await;
    assert_eq!((kind, payload.as_slice()), (1, PREVIEW_ID.as_bytes()));
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        let (kind, id, payload) = recv_binary(&mut tunnel).await;
        assert_eq!((kind, id), (2, stream));
        request.extend_from_slice(&payload);
    }
    assert!(request.starts_with(b"GET /index.html HTTP/1.1\r\nHost: "));

    let response = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
    tunnel.send(frame(2, stream, response)).await.unwrap();
    tunnel.send(frame(3, stream, &[])).await.unwrap();
    let mut received = Vec::new();
    timeout(WAIT, browser.read_to_end(&mut received))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(received, response);

    let mut late = open_browser(relay.preview.unwrap(), PREVIEW_ID).await;
    let (_, second, _) = recv_binary(&mut tunnel).await;
    late.shutdown().await.unwrap();
    loop {
        let (kind, id, _) = recv_binary(&mut tunnel).await;
        if kind == 3 {
            assert_eq!(id, second);
            break;
        }
    }
}

async fn status(addr: SocketAddr, host: &str) -> String {
    let (head, _) = http(addr, host, "/").await;
    head.lines().next().unwrap().to_owned()
}

#[tokio::test]
async fn preview_answers_unknown_unexposed_and_offline_hosts() {
    let relay = relay().await;
    let preview = relay.preview.unwrap();
    let key = MacKey::new(12);

    assert_eq!(
        status(preview, &format!("{PREVIEW_ID}.{PREVIEW_DOMAIN}")).await,
        "http/1.1 404 not found"
    );
    assert_eq!(
        status(preview, "example.com").await,
        "http/1.1 404 not found"
    );

    let mut tunnel = tunnel(relay.signal.unwrap(), &key).await;
    let other = "zyxwvutsrqponmlkjihgfedcba";
    expose(&mut tunnel, PREVIEW_ID).await;
    expose(&mut tunnel, other).await;

    let mut open = open_browser(preview, PREVIEW_ID).await;
    let (_, stream, _) = recv_binary(&mut tunnel).await;
    send(&mut tunnel, json!({"t": "unexpose", "id": PREVIEW_ID})).await;
    loop {
        let (kind, id, _) = recv_binary(&mut tunnel).await;
        if kind == 3 {
            assert_eq!(id, stream);
            break;
        }
    }
    let mut rest = Vec::new();
    timeout(WAIT, open.read_to_end(&mut rest))
        .await
        .unwrap()
        .unwrap();
    assert!(rest.is_empty());
    assert_eq!(
        status(preview, &format!("{PREVIEW_ID}.{PREVIEW_DOMAIN}")).await,
        "http/1.1 410 gone"
    );

    tunnel.close(None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        status(preview, &format!("{other}.{PREVIEW_DOMAIN}")).await,
        "http/1.1 502 bad gateway"
    );
}

#[tokio::test]
async fn tunnel_caps_exposes_and_protects_other_macs_previews() {
    let relay = relay().await;
    let addr = relay.signal.unwrap();
    let mut first = tunnel(addr, &MacKey::new(13)).await;
    let ids: Vec<String> = (0..9).map(|n| format!("{n}{}", &PREVIEW_ID[1..])).collect();
    for id in &ids[..8] {
        expose(&mut first, id).await;
    }
    send(&mut first, json!({"t": "expose", "id": ids[8]})).await;
    assert_eq!(
        recv(&mut first).await,
        json!({"t": "error", "code": "expose-limit", "id": ids[8]})
    );

    let mut second = tunnel(addr, &MacKey::new(14)).await;
    send(&mut second, json!({"t": "expose", "id": ids[0]})).await;
    assert_eq!(recv(&mut second).await["code"], "preview-taken");

    send(
        &mut second,
        json!({"t": "expose", "id": "UPPERCASE-not-valid-id-xxx"}),
    )
    .await;
    assert_eq!(
        recv(&mut second).await,
        json!({"t": "error", "code": "bad-request"})
    );
}
