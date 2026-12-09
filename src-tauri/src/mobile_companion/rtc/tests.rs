//! End to end: a real relay, this Mac service, and a phone played by webrtc-rs with its own key.

use super::*;
use crate::mobile_companion::{
    http::Backend,
    rtc::protocol::{b64u, fingerprint, proof, transcript, verify},
    tasks::{DeleteTaskRequest, OutputQuery, PromptRequest, ResponseRequest, StopTaskRequest},
};
use futures_util::{SinkExt, StreamExt};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message};
use webrtc::{
    data_channel::{DataChannel, DataChannelEvent},
    peer_connection::{
        PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCConfigurationBuilder,
        RTCIceCandidateInit, RTCPeerConnectionIceEvent, RTCSessionDescription,
    },
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
const WAIT: Duration = Duration::from_secs(15);

struct Fixture {
    answers: AtomicUsize,
    terminals: crate::mobile_companion::MobileTerminals,
}

impl Default for Fixture {
    fn default() -> Self {
        Self {
            answers: AtomicUsize::new(0),
            terminals: crate::mobile_companion::MobileTerminals::with_program(crate::terminal::CommandConfiguration {
                command: "/bin/sh".into(),
                args: vec!["-i".into()],
            }),
        }
    }
}

impl Backend for Fixture {
    fn overview(&self) -> Result<Value, String> {
        Ok(json!({"tasks": [{
            "id": "task", "repositoryId": "repo", "repositoryName": "Flowdeck", "title": "WebRTC",
            "status": "running", "provider": "codex", "updatedAt": 1_765_000_000_000u64,
        }], "requests": []}))
    }
    fn output(&self, _query: &OutputQuery) -> Result<Value, String> {
        Ok(json!({"entries": []}))
    }
    fn respond(&self, _request: ResponseRequest) -> Result<(), String> {
        self.answers.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn submit_prompt(&self, _request: PromptRequest) -> Result<String, String> {
        Err("unused".into())
    }
    fn delete_task(&self, _request: DeleteTaskRequest) -> Result<(), String> {
        Ok(())
    }
    fn stop_task(&self, _request: StopTaskRequest) -> Result<(), String> {
        Ok(())
    }
    fn terminals(&self) -> Option<&crate::mobile_companion::MobileTerminals> {
        Some(&self.terminals)
    }
    fn terminal_place(&self, id: &str) -> Result<crate::mobile_companion::terminal::Place, String> {
        Ok(crate::mobile_companion::terminal::Place {
            id: id.into(),
            name: "홈".into(),
            cwd: std::env::temp_dir().canonicalize().unwrap(),
            path_env: "/usr/bin:/bin".into(),
        })
    }
}

struct Mac {
    signal: String,
    rtc: Rtc,
    access: Arc<Mutex<Access>>,
    backend: Arc<Fixture>,
}

async fn mac(direct_only: bool) -> Mac {
    mac_with(direct_only, None).await
}

async fn mac_with(direct_only: bool, on_pending: Option<OnPending>) -> Mac {
    let relay = flowdeck_relay::start(flowdeck_relay::Config {
        signal: Some("127.0.0.1:0".parse().unwrap()),
        stun_urls: vec!["stun:stun.invalid:3478".into()],
        turn_urls: vec!["turn:turn.invalid:3478".into()],
        turn_secret: Some(b"secret".to_vec()),
        ..Default::default()
    })
    .await
    .unwrap();
    let signal = format!("ws://{}/signal", relay.signal.unwrap());
    let access = Arc::new(Mutex::new(Access::new(0)));
    let backend = Arc::new(Fixture::default());
    let rtc = Rtc::start(Start {
        identity: Arc::new(Identity::ephemeral()),
        web: "https://m.example.com".into(),
        config: RelayConfig { signal: signal.clone(), tunnel: None, preview_domain: None },
        direct_only,
        access: access.clone(),
        push: None,
        previews: Arc::new(Previews::new(Default::default(), access.clone(), 0)),
        backend: backend.clone(),
        log_file: None,
        mac_name: "Test Mac".into(),
        on_pending,
    });
    let deadline = Instant::now() + WAIT;
    while rtc.status().relay != RelayState::Online {
        assert!(Instant::now() < deadline, "Mac never registered: {:?}", rtc.status().relay);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Mac { signal, rtc, access, backend }
}

struct Phone {
    socket: Socket,
    key: Identity,
}

impl Phone {
    async fn connect(mac: &Mac) -> Self {
        let (mut socket, _) = tokio_tungstenite::connect_async(&mac.signal).await.unwrap();
        socket
            .send(Message::text(json!({"t": "phone-hello", "mac": mac.rtc.inner.identity.id()}).to_string()))
            .await
            .unwrap();
        let mut phone = Self { socket, key: Identity::ephemeral() };
        let ready = phone.next().await;
        assert_eq!(ready["t"], "ready");
        assert_eq!(ready["online"], true);
        phone
    }

    async fn send(&mut self, data: Value) {
        self.socket.send(Message::text(json!({"t": "send", "data": data}).to_string())).await.unwrap();
    }

    async fn next(&mut self) -> Value {
        loop {
            let message = tokio::time::timeout(WAIT, self.socket.next()).await.expect("relay message").unwrap().unwrap();
            if let Message::Text(text) = message {
                return serde_json::from_str(&text).unwrap();
            }
        }
    }

    async fn received(&mut self) -> Value {
        let message = self.next().await;
        assert_eq!(message["t"], "from", "{message}");
        message["data"].clone()
    }

    async fn pair(&mut self, mac: &Mac) -> String {
        mac.rtc.invite();
        let (invite, secret) = {
            let state = mac.rtc.inner.state.lock().unwrap();
            let invite = state.invite.as_ref().unwrap();
            (invite.id.clone(), invite.secret())
        };
        let nonce = protocol::nonce();
        self.send(json!({"t": "pair-hello", "v": 1, "invite": invite, "device": self.key.public(), "nonce": nonce})).await;
        let challenge = self.received().await;
        assert_eq!(challenge["t"], "pair-challenge", "{challenge}");
        let mac_key = challenge["mac"].as_str().unwrap();
        assert_eq!(protocol::key_id(mac_key).unwrap(), mac.rtc.inner.identity.id());
        let nonce_m = challenge["nonce"].as_str().unwrap();
        let signed = transcript("flowdeck/pair/mac/v1", &[&invite, mac_key, self.key.public(), &nonce, nonce_m]);
        assert!(verify(mac_key, &signed, challenge["sig"].as_str().unwrap()));
        let device = transcript("flowdeck/pair/device/v1", &[&invite, mac_key, self.key.public(), &nonce, nonce_m]);
        self.send(json!({"t": "pair-proof", "invite": invite, "proof": proof(&secret, &device), "sig": self.key.sign(&device), "name": "Test Phone"}))
            .await;
        let pending = self.received().await;
        assert_eq!(pending["t"], "pair-pending");
        assert_eq!(mac.rtc.status().pending.unwrap().code, pending["code"].as_str().unwrap());
        mac.rtc.decide(true).unwrap();
        let done = self.received().await;
        assert_eq!(done["t"], "pair-done", "{done}");
        let id = done["deviceId"].as_str().unwrap().to_owned();
        let signed = transcript("flowdeck/pair/done/v1", &[&invite, &id, self.key.public(), nonce_m]);
        assert!(verify(mac_key, &signed, done["sig"].as_str().unwrap()));
        id
    }
}


struct Candidates(mpsc::UnboundedSender<Value>);

#[async_trait::async_trait]
impl PeerConnectionEventHandler for Candidates {
    async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
        if let Ok(candidate) = event.candidate.to_json() {
            let _ = self.0.send(serde_json::to_value(candidate).unwrap());
        }
    }
}

struct Channel {
    channel: Arc<dyn DataChannel>,
}

impl Channel {
    async fn send(&self, frame: Value) {
        self.channel.send_text(&frame.to_string()).await.unwrap();
    }

    async fn next(&self) -> Value {
        loop {
            match tokio::time::timeout(WAIT, self.channel.poll()).await.expect("channel message") {
                Some(DataChannelEvent::OnMessage(message)) => return serde_json::from_slice(&message.data).unwrap(),
                Some(DataChannelEvent::OnClose) | None => return json!({"t": "closed"}),
                _ => {}
            }
        }
    }

    async fn request(&self, id: &str, method: &str, path: &str, body: Value) -> Value {
        self.send(json!({"t": "req", "id": id, "method": method, "path": path, "body": body})).await;
        loop {
            let frame = self.next().await;
            if frame["t"] == "res" && frame["id"] == id {
                return frame;
            }
        }
    }
}

struct Connected {
    _connection: Box<dyn PeerConnection>,
    control: Channel,
    terminal: Channel,
}

/// Runs the signed session handshake. `tamper` changes the offer signature to prove the Mac refuses it.
async fn session(phone: &mut Phone, mac: &Mac, device: &str, tamper: bool) -> Result<Connected, Value> {
    let nonce = protocol::nonce();
    phone.send(json!({"t": "hello", "v": 1, "device": device, "nonce": nonce})).await;
    let challenge = phone.received().await;
    if challenge["t"] != "challenge" {
        return Err(challenge);
    }
    let sid = challenge["session"].as_str().unwrap().to_owned();
    let (found, mut candidates) = mpsc::unbounded_channel();
    let connection = PeerConnectionBuilder::new()
        .with_configuration(RTCConfigurationBuilder::new().build())
        .with_handler(Arc::new(Candidates(found)))
        .with_runtime(webrtc::runtime::default_runtime().unwrap())
        .with_udp_addrs(vec!["127.0.0.1:0".to_owned()])
        .build()
        .await
        .unwrap();
    let control = connection.create_data_channel("control", None).await.unwrap();
    let terminal = Channel { channel: connection.create_data_channel("terminal", None).await.unwrap() };
    let offer = connection.create_offer(None).await.unwrap();
    connection.set_local_description(offer).await.unwrap();
    let offer = connection.local_description().await.unwrap().sdp;
    let offered = fingerprint(&offer).unwrap();
    let mac_id = mac.rtc.inner.identity.id().to_owned();
    let expires = challenge["expires"].as_u64().unwrap().to_string();
    let nonce_m = challenge["nonce"].as_str().unwrap();
    let base = [mac_id.as_str(), device, &sid, &expires, &nonce, nonce_m, "1"];
    let mut fields = base.to_vec();
    fields.push(&offered);
    let mut signature = phone.key.sign(&transcript("flowdeck/session/offer/v1", &fields));
    if tamper {
        signature = phone.key.sign("something else");
    }
    phone.send(json!({"t": "offer", "session": sid, "sdp": offer, "sig": signature})).await;
    let answer = phone.received().await;
    match answer["t"].as_str() {
        Some("answer") => {}
        Some("ice") => panic!("candidate before the answer"),
        _ => return Err(answer),
    }
    let sdp = answer["sdp"].as_str().unwrap();
    let answered = fingerprint(sdp).unwrap();
    let mut fields = base.to_vec();
    fields.extend([offered.as_str(), answered.as_str()]);
    assert!(verify(mac.rtc.inner.identity.public(), &transcript("flowdeck/session/answer/v1", &fields), answer["sig"].as_str().unwrap()));
    connection.set_remote_description(RTCSessionDescription::answer(sdp.to_owned()).unwrap()).await.unwrap();
    let control = Channel { channel: control };
    let opened = async {
        loop {
            tokio::select! {
                candidate = candidates.recv() => {
                    phone.send(json!({"t": "ice", "session": sid, "candidate": candidate.unwrap()})).await;
                }
                message = phone.next() => {
                    if message["t"] == "from" && message["data"]["t"] == "ice" {
                        let candidate: RTCIceCandidateInit = serde_json::from_value(message["data"]["candidate"].clone()).unwrap();
                        let _ = connection.add_ice_candidate(candidate).await;
                    }
                }
                event = control.channel.poll() => {
                    if matches!(event, Some(DataChannelEvent::OnOpen)) {
                        return;
                    }
                }
            }
        }
    };
    tokio::time::timeout(WAIT, opened).await.expect("DataChannel open");
    Ok(Connected { _connection: Box::new(connection), control, terminal })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paired_phone_reaches_the_api_over_a_verified_data_channel() {
    let mac = mac(false).await;
    let mut phone = Phone::connect(&mac).await;
    let device = phone.pair(&mac).await;
    assert_eq!(mac.access.lock().unwrap().devices().list().len(), 1);

    let connected = session(&mut phone, &mac, &device, false).await.unwrap();
    let control = &connected.control;
    control.send(json!({"t": "resume", "run": null, "seq": 0})).await;
    let welcome = control.next().await;
    assert_eq!(welcome["t"], "welcome");
    assert_eq!(welcome["resumed"], false);
    assert_eq!(welcome["device"], device.as_str());
    assert_eq!(welcome["permissions"], json!({"terminal": false, "preview": false}));

    let overview = control.request("r1", "GET", "/api/overview", Value::Null).await;
    assert_eq!(overview["status"], 200);
    assert_eq!(overview["body"]["tasks"][0]["title"], "WebRTC");

    let answer = json!({"kind": "approval", "repositoryId": "repo", "taskId": "task", "requestId": "request", "allow": true});
    let first = control.request("change-1", "POST", "/api/respond", answer.clone()).await;
    let again = control.request("change-1", "POST", "/api/respond", answer).await;
    assert_eq!(first, again, "a repeated request id returns the first result");
    assert_eq!(first["status"], 200, "{first}");
    assert_eq!(mac.backend.answers.load(Ordering::SeqCst), 1, "the change ran once");

    let terminal = control.request("t1", "GET", "/api/terminal", Value::Null).await;
    assert_eq!(terminal["body"]["allowed"], false, "terminal writes start off");
    let pairing = control.request("p1", "POST", "/api/pair", json!({"code": "x"})).await;
    assert_eq!(pairing["status"], 404);

    let status = mac.rtc.status();
    assert!(status.devices[0].connected);

    // Removing the device on the Mac closes the channel after telling the phone.
    mac.access.lock().unwrap().devices_mut().remove(&device).unwrap();
    mac.rtc.close_removed();
    let revoked = control.next().await;
    assert_eq!(revoked["kind"], "revoked");
    assert_eq!(control.next().await["t"], "closed");
    let refused = session(&mut phone, &mac, &device, false).await.err().unwrap();
    assert_eq!(refused["code"], "unknown-device");
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_a_forged_offer_and_an_unknown_device() {
    let mac = mac(false).await;
    let mut phone = Phone::connect(&mac).await;
    let device = phone.pair(&mac).await;
    let refused = session(&mut phone, &mac, &device, true).await.err().unwrap();
    assert_eq!(refused["code"], "session");
    let refused = session(&mut phone, &mac, "unknown", false).await.err().unwrap();
    assert_eq!(refused["code"], "unknown-device");
    assert!(mac.rtc.status().log.iter().any(|entry| entry.result == "인증 실패"));
}

#[tokio::test(flavor = "multi_thread")]
async fn invites_are_single_use_and_need_approval() {
    let mac = mac(false).await;
    let mut phone = Phone::connect(&mac).await;
    mac.rtc.invite();
    let invite = mac.rtc.inner.state.lock().unwrap().invite.as_ref().unwrap().id.clone();
    let nonce = protocol::nonce();
    phone.send(json!({"t": "pair-hello", "v": 1, "invite": invite, "device": phone.key.public(), "nonce": nonce})).await;
    let challenge = phone.received().await;
    let device = transcript(
        "flowdeck/pair/device/v1",
        &[&invite, challenge["mac"].as_str().unwrap(), phone.key.public(), &nonce, challenge["nonce"].as_str().unwrap()],
    );
    let secret = mac.rtc.inner.state.lock().unwrap().invite.as_ref().unwrap().secret();
    phone.send(json!({"t": "pair-proof", "invite": invite, "proof": proof(&secret, &device), "sig": phone.key.sign(&device), "name": "x"})).await;
    assert_eq!(phone.received().await["t"], "pair-pending");
    mac.rtc.decide(false).unwrap();
    assert_eq!(phone.received().await["code"], "pair-rejected");
    assert!(mac.access.lock().unwrap().devices().is_empty());
    phone.send(json!({"t": "pair-hello", "v": 1, "invite": invite, "device": phone.key.public(), "nonce": nonce})).await;
    assert_eq!(phone.received().await["code"], "invite-used");
}

#[tokio::test(flavor = "multi_thread")]
async fn direct_only_leaves_turn_out_of_the_ice_servers() {
    for direct_only in [false, true] {
        let mac = mac(direct_only).await;
        let mut phone = Phone::connect(&mac).await;
        let device = phone.pair(&mac).await;
        phone.send(json!({"t": "hello", "v": 1, "device": device, "nonce": protocol::nonce()})).await;
        let challenge = phone.received().await;
        assert_eq!(challenge["directOnly"], direct_only);
        let urls = challenge["iceServers"].to_string();
        assert!(urls.contains("stun:"), "{urls}");
        assert_eq!(urls.contains("turn:"), !direct_only, "{urls}");
    }
}

#[test]
fn b64u_is_unpadded() {
    assert_eq!(b64u(&[0xff]), "_w");
}

#[tokio::test(flavor = "multi_thread")]
async fn previews_reach_the_local_proxy_through_the_relay_tunnel() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let relay = flowdeck_relay::start(flowdeck_relay::Config {
        signal: Some("127.0.0.1:0".parse().unwrap()),
        preview: Some("127.0.0.1:0".parse().unwrap()),
        preview_domain: Some("preview.test".into()),
        ..Default::default()
    })
    .await
    .unwrap();
    let base = format!("ws://{}", relay.signal.unwrap());
    let access = Arc::new(Mutex::new(Access::new(0)));
    let previews = Arc::new(Previews::new(Default::default(), access.clone(), 0));
    let _rtc = Rtc::start(Start {
        identity: Arc::new(Identity::ephemeral()),
        web: "https://m.example.com".into(),
        config: RelayConfig {
            signal: format!("{base}/signal"),
            tunnel: Some(format!("{base}/tunnel")),
            preview_domain: Some("preview.test".into()),
        },
        direct_only: false,
        access: access.clone(),
        push: None,
        previews: previews.clone(),
        backend: Arc::new(Fixture::default()),
        log_file: None,
        mac_name: "Test Mac".into(),
        on_pending: None,
    });
    let local = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = local.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut socket, _) = local.accept().await.unwrap();
        let mut head = vec![0; 1024];
        let read = socket.read(&mut head).await.unwrap();
        assert!(String::from_utf8_lossy(&head[..read]).contains("Host: "));
        socket.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok").await.unwrap();
    });
    let tunnel = previews.relay_for_test().unwrap();
    let id = tunnel::preview_id();
    let deadline = Instant::now() + WAIT;
    let url = loop {
        match tunnel.expose(&id, port).await {
            Ok(url) => break url,
            Err(_) if Instant::now() < deadline => tokio::time::sleep(Duration::from_millis(50)).await,
            Err(error) => panic!("{error}"),
        }
    };
    assert_eq!(url, format!("https://{id}.preview.test"));
    let mut browser = TcpStream::connect(relay.preview.unwrap()).await.unwrap();
    browser.write_all(format!("GET / HTTP/1.1\r\nHost: {id}.preview.test\r\n\r\n").as_bytes()).await.unwrap();
    let mut response = Vec::new();
    tokio::time::timeout(WAIT, browser.read_to_end(&mut response)).await.unwrap().unwrap();
    let response = String::from_utf8_lossy(&response);
    assert!(response.starts_with("HTTP/1.1 200") && response.ends_with("ok"), "{response}");

    tunnel.unexpose(&id);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut browser = TcpStream::connect(relay.preview.unwrap()).await.unwrap();
    browser.write_all(format!("GET / HTTP/1.1\r\nHost: {id}.preview.test\r\n\r\n").as_bytes()).await.unwrap();
    let mut response = Vec::new();
    let _ = tokio::time::timeout(WAIT, browser.read_to_end(&mut response)).await;
    assert!(!String::from_utf8_lossy(&response).starts_with("HTTP/1.1 200"));
}

/// Drives the real phone web app in a browser: `FLOWDECK_HARNESS=<dir> cargo test browser_harness -- --ignored`.
/// Writes `<dir>/link` with the pairing link, approves the phone, and restarts the Mac service when
/// `<dir>/restart` appears, keeping the same key and registered devices as a real restart would.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn browser_harness() {
    let dir = std::path::PathBuf::from(std::env::var("FLOWDECK_HARNESS").unwrap());
    let free = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let (web, signal) = (free(), free());
    flowdeck_relay::start(flowdeck_relay::Config {
        web: Some(web),
        signal: Some(signal),
        public_web: Some(format!("http://{web}")),
        public_signal: Some(format!("ws://{signal}")),
        ..Default::default()
    })
    .await
    .unwrap();
    let identity = Arc::new(Identity::load_file(&dir.join("mac-key")).unwrap());
    let launch = || {
        let access = Arc::new(Mutex::new(Access::with_store(0, dir.join("session.json")).with_devices(dir.join("devices.json"))));
        Rtc::start(Start {
            identity: identity.clone(),
            web: format!("http://{web}"),
            config: RelayConfig { signal: format!("ws://{signal}/signal"), tunnel: None, preview_domain: None },
            direct_only: false,
            access: access.clone(),
            push: None,
            previews: Arc::new(Previews::new(Default::default(), access, 0)),
            backend: Arc::new(Fixture::default()),
            log_file: None,
            mac_name: "Test Mac".into(),
            on_pending: None,
        })
    };
    let mut rtc = launch();
    while rtc.status().relay != RelayState::Online {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    rtc.invite();
    std::fs::write(dir.join("link"), rtc.status().invite.unwrap().link).unwrap();
    let deadline = Instant::now() + Duration::from_secs(240);
    while Instant::now() < deadline {
        if rtc.status().pending.is_some() {
            rtc.decide(true).unwrap();
        }
        if dir.join("restart").exists() {
            std::fs::remove_file(dir.join("restart")).unwrap();
            drop(rtc);
            tokio::time::sleep(Duration::from_secs(3)).await;
            rtc = launch();
        }
        let status = serde_json::to_string(&rtc.status()).unwrap();
        std::fs::write(dir.join("status.json"), status).unwrap();
        if dir.join("stop").exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_output_is_pushed_until_the_permission_is_turned_off() {
    let mac = mac(false).await;
    let mut phone = Phone::connect(&mac).await;
    let device = phone.pair(&mac).await;
    let connected = session(&mut phone, &mac, &device, false).await.unwrap();
    connected.control.send(json!({"t": "resume", "run": null, "seq": 0})).await;
    let welcome = connected.control.next().await;
    assert_eq!(welcome["macName"], "Test Mac");
    mac.access.lock().unwrap().set_terminal(true).unwrap();
    let terminal = &connected.terminal;
    let opened = terminal.request("o1", "POST", "/api/terminal/open", json!({"place": "home", "cols": 80, "rows": 24})).await;
    assert_eq!(opened["status"], 200, "{opened}");
    let id = opened["body"]["id"].as_str().unwrap().to_owned();
    terminal.send(json!({"t": "watch", "id": "w1", "terminal": id, "offset": 0})).await;
    let typed = terminal.request("i1", "POST", "/api/terminal/input", json!({"id": id, "data": "echo flow$((1+1))deck\n"})).await;
    assert_eq!(typed["status"], 200);
    let mut seen = String::new();
    let deadline = Instant::now() + WAIT;
    while !seen.contains("flow2deck") {
        assert!(Instant::now() < deadline, "no pushed output: {seen}");
        let frame = terminal.next().await;
        if frame["t"] == "output" {
            assert_eq!(frame["id"], "w1");
            let data = frame["chunk"]["data"].as_str().unwrap_or_default();
            let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data).unwrap_or_else(|_| data.as_bytes().to_vec());
            seen.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    mac.access.lock().unwrap().set_terminal(false).unwrap();
    loop {
        let frame = terminal.next().await;
        if frame["t"] == "output" && frame.get("error").is_some() {
            assert_eq!(frame["error"]["status"], 403);
            break;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tells_the_mac_when_a_phone_waits_for_approval() {
    let pending = Arc::new(Mutex::new(None));
    let seen = pending.clone();
    let mac = mac_with(false, Some(Arc::new(move |view: &PendingView| *seen.lock().unwrap() = Some(view.clone())))).await;
    let mut phone = Phone::connect(&mac).await;
    phone.pair(&mac).await;
    let view = pending.lock().unwrap().clone().expect("the Mac was told about the waiting phone");
    assert_eq!(view.name, "Test Phone");
    assert_eq!(view.code.len(), 6);
}
