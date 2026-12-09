//! One phone's WebRTC connection: the signed offer/answer, ICE, and the DataChannels that carry
//! `/api` requests into the same routes and permission checks as HTTP.

use super::{
    Inner,
    frames::{self, Reassembler, Seen},
    identity::Identity,
    protocol::{self, transcript},
};
use crate::mobile_companion::{access::Caller, http};
use base64::{Engine, engine::general_purpose::STANDARD};
use http_body_util::BodyExt;
use hyper::{Method, header};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use tokio::{sync::mpsc, task::JoinHandle};
use webrtc::{
    data_channel::{DataChannel, DataChannelEvent},
    peer_connection::{
        PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCConfigurationBuilder,
        RTCIceCandidateInit, RTCIceServer, RTCPeerConnectionIceEvent, RTCPeerConnectionState,
        RTCSessionDescription,
    },
};

const MAX_IN_FLIGHT: usize = 32;
const SEND_BUFFER: usize = 4 * 1024 * 1024;

pub struct Session {
    pub id: String,
    pub device_id: String,
    pub nonce_m: String,
    pub expires: u64,
    nonce_p: String,
    ice_servers: Value,
    inner: Weak<Inner>,
    peer: Mutex<String>,
    fingerprint: Mutex<Option<String>>,
    counter: Mutex<u64>,
    connection: Mutex<Option<Arc<dyn PeerConnection>>>,
    control: Mutex<Option<mpsc::UnboundedSender<String>>>,
    // Candidates found before the phone has the answer would be rejected there, so they wait.
    held: Mutex<Option<Vec<Value>>>,
    path: Mutex<Option<String>>,
    connected: AtomicBool,
    was_connected: AtomicBool,
    closed: AtomicBool,
    in_flight: AtomicUsize,
    watches: Mutex<HashMap<String, (String, JoinHandle<()>)>>,
}

impl Session {
    pub fn new(inner: Weak<Inner>, peer: String, device_id: String, nonce_p: String, expires: u64, ice_servers: Value) -> Self {
        Self {
            id: protocol::random_id(),
            device_id,
            nonce_m: protocol::nonce(),
            expires,
            nonce_p,
            ice_servers,
            inner,
            peer: Mutex::new(peer),
            fingerprint: Mutex::new(None),
            counter: Mutex::new(0),
            connection: Mutex::new(None),
            control: Mutex::new(None),
            held: Mutex::new(Some(Vec::new())),
            path: Mutex::new(None),
            connected: AtomicBool::new(false),
            was_connected: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            in_flight: AtomicUsize::new(0),
            watches: Mutex::default(),
        }
    }

    pub fn peer(&self) -> String {
        self.peer.lock().unwrap().clone()
    }

    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    pub fn was_connected(&self) -> bool {
        self.was_connected.load(Ordering::SeqCst)
    }

    pub fn path(&self) -> Option<String> {
        self.path.lock().unwrap().clone()
    }

    fn base_fields(&self, mac_id: &str) -> Vec<String> {
        vec![
            mac_id.to_owned(),
            self.device_id.clone(),
            self.id.clone(),
            self.expires.to_string(),
            self.nonce_p.clone(),
            self.nonce_m.clone(),
            protocol::PROTO.to_string(),
        ]
    }

    pub fn verify_offer(&self, identity: &Identity, device_key: &str, sdp: &str, signature: &str) -> bool {
        if self.fingerprint.lock().unwrap().is_some() {
            return false;
        }
        let Some(fingerprint) = protocol::fingerprint(sdp) else {
            return false;
        };
        let mut fields = self.base_fields(identity.id());
        fields.push(fingerprint.clone());
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        if !protocol::verify(device_key, &transcript("flowdeck/session/offer/v1", &fields), signature) {
            return false;
        }
        *self.fingerprint.lock().unwrap() = Some(fingerprint);
        true
    }

    pub async fn answer(self: &Arc<Self>, identity: &Identity, sdp: &str) -> Result<Value, String> {
        let connection = self.connect().await?;
        let answer = negotiate(&*connection, sdp).await?;
        let offered = self.fingerprint.lock().unwrap().clone().ok_or("offer not verified")?;
        let answered = protocol::fingerprint(&answer).ok_or("answer without a fingerprint")?;
        let mut fields = self.base_fields(identity.id());
        fields.extend([offered, answered]);
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        let signature = identity.sign(&transcript("flowdeck/session/answer/v1", &fields));
        Ok(json!({"t": "answer", "session": self.id, "sdp": answer, "sig": signature}))
    }

    pub async fn restart(&self, identity: &Identity, device_key: &str, counter: u64, sdp: &str, signature: &str) -> Result<Value, String> {
        let offered = self.fingerprint.lock().unwrap().clone().ok_or("no session")?;
        if protocol::fingerprint(sdp).as_deref() != Some(offered.as_str()) {
            return Err("fingerprint changed".into());
        }
        if counter <= *self.counter.lock().unwrap() {
            return Err("stale restart".into());
        }
        let counter_text = counter.to_string();
        let signed = transcript(
            "flowdeck/session/restart/v1",
            &[identity.id(), &self.device_id, &self.id, &counter_text, &offered],
        );
        if !protocol::verify(device_key, &signed, signature) {
            return Err("restart signature".into());
        }
        *self.counter.lock().unwrap() = counter;
        let connection = self.connection.lock().unwrap().clone().ok_or("no connection")?;
        *self.held.lock().unwrap() = Some(Vec::new());
        let answer = negotiate(&*connection, sdp).await?;
        let answered = protocol::fingerprint(&answer).ok_or("answer without a fingerprint")?;
        let signed = transcript(
            "flowdeck/session/restart-answer/v1",
            &[identity.id(), &self.device_id, &self.id, &counter_text, &offered, &answered],
        );
        Ok(json!({"t": "restart-answer", "session": self.id, "counter": counter, "sdp": answer, "sig": identity.sign(&signed)}))
    }

    /// Sends the candidates held back until the phone received the answer.
    pub fn release_candidates(&self) {
        let held = self.held.lock().unwrap().take().unwrap_or_default();
        for candidate in held {
            self.send_candidate(candidate);
        }
    }

    fn found_candidate(&self, candidate: Value) {
        let mut held = self.held.lock().unwrap();
        match held.as_mut() {
            Some(held) => held.push(candidate),
            None => {
                drop(held);
                self.send_candidate(candidate);
            }
        }
    }

    fn send_candidate(&self, candidate: Value) {
        if let Some(inner) = self.inner.upgrade() {
            inner.send(&self.peer(), json!({"t": "ice", "session": self.id, "candidate": candidate}));
        }
    }

    pub async fn add_candidate(&self, candidate: &Value) {
        let Ok(candidate) = serde_json::from_value::<RTCIceCandidateInit>(candidate.clone()) else {
            return;
        };
        if candidate.candidate.is_empty() || candidate.candidate.len() > 1024 {
            return;
        }
        let connection = self.connection.lock().unwrap().clone();
        if let Some(connection) = connection
            && let Err(error) = connection.add_ice_candidate(candidate).await
        {
            tracing::debug!(%error, "mobile webrtc candidate");
        }
    }

    pub fn send_control(&self, frame: String) {
        if let Some(control) = self.control.lock().unwrap().as_ref() {
            let _ = control.send(frame);
        }
    }

    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.connected.store(false, Ordering::SeqCst);
        self.control.lock().unwrap().take();
        for (_, (_, watch)) in self.watches.lock().unwrap().drain() {
            watch.abort();
        }
        if let Some(connection) = self.connection.lock().unwrap().take() {
            tokio::spawn(async move {
                let _ = connection.close().await;
            });
        }
    }

    fn ended(&self) {
        self.close();
        if let Some(inner) = self.inner.upgrade() {
            inner.disconnected(self);
        }
    }

    async fn connect(self: &Arc<Self>) -> Result<Arc<dyn PeerConnection>, String> {
        let servers = self
            .ice_servers
            .as_array()
            .into_iter()
            .flatten()
            .map(|server| RTCIceServer {
                urls: server["urls"].as_array().into_iter().flatten().filter_map(|url| url.as_str().map(str::to_owned)).collect(),
                username: server["username"].as_str().unwrap_or_default().to_owned(),
                credential: server["credential"].as_str().unwrap_or_default().to_owned(),
            })
            .collect();
        let runtime = webrtc::runtime::default_runtime().ok_or("no WebRTC runtime")?;
        let connection = PeerConnectionBuilder::new()
            .with_configuration(RTCConfigurationBuilder::new().with_ice_servers(servers).build())
            .with_handler(Arc::new(Events { session: Arc::downgrade(self) }))
            .with_runtime(runtime)
            .with_udp_addrs(vec!["0.0.0.0:0".to_owned()])
            .with_data_channel_send_buffer_limit(SEND_BUFFER)
            .build()
            .await
            .map_err(|error| error.to_string())?;
        let connection: Arc<dyn PeerConnection> = Arc::new(connection);
        if self.closed.load(Ordering::SeqCst) {
            let _ = connection.close().await;
            return Err("session closed".into());
        }
        *self.connection.lock().unwrap() = Some(connection.clone());
        Ok(connection)
    }

    fn opened(self: &Arc<Self>, control: mpsc::UnboundedSender<String>) {
        *self.control.lock().unwrap() = Some(control);
        self.connected.store(true, Ordering::SeqCst);
        self.was_connected.store(true, Ordering::SeqCst);
        if let Some(inner) = self.inner.upgrade() {
            inner.connected(self);
        }
    }

    fn frame(self: &Arc<Self>, label: &str, text: String, reply: &mpsc::UnboundedSender<String>) {
        let Ok(frame) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        match (label, frame["t"].as_str()) {
            ("control", Some("resume")) => {
                let run = frame["run"].as_str();
                let seq = frame["seq"].as_u64().unwrap_or(0);
                for welcome in inner.welcome(self, run, seq) {
                    let _ = reply.send(welcome);
                }
            }
            ("control", Some("path")) => {
                let kind = match frame["kind"].as_str() {
                    Some("direct") => "direct",
                    Some("relay") => "relay",
                    _ => return,
                };
                let changed = self.path.lock().unwrap().replace(kind.to_owned()).as_deref() != Some(kind);
                if changed {
                    inner.path_reported(self);
                }
            }
            ("terminal", Some("watch")) => {
                let valid = |value: &str| !value.is_empty() && value.len() <= 64 && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
                let (Some(id), Some(terminal), Some(offset)) = (
                    frame["id"].as_str().filter(|id| valid(id)),
                    frame["terminal"].as_str().filter(|terminal| valid(terminal)),
                    frame["offset"].as_u64(),
                ) else {
                    return;
                };
                let task = tokio::spawn(watch(inner, self.device_id.clone(), id.to_owned(), terminal.to_owned(), offset, reply.clone()));
                if let Some((_, previous)) = self.watches.lock().unwrap().insert(terminal.to_owned(), (id.to_owned(), task)) {
                    previous.abort();
                }
            }
            ("terminal", Some("unwatch")) => {
                let id = frame["id"].as_str().unwrap_or_default();
                self.watches.lock().unwrap().retain(|_, (watching, task)| {
                    let keep = watching != id;
                    if !keep {
                        task.abort();
                    }
                    keep
                });
            }
            (_, Some("req")) => {
                if self.in_flight.fetch_add(1, Ordering::SeqCst) >= MAX_IN_FLIGHT {
                    self.in_flight.fetch_sub(1, Ordering::SeqCst);
                    let id = frame["id"].as_str().unwrap_or_default();
                    let _ = reply.send(error_frame(id, 429, "요청이 너무 많습니다. 잠시 뒤 다시 시도하세요."));
                    return;
                }
                let session = self.clone();
                let reply = reply.clone();
                tokio::spawn(async move {
                    let response = session.request(&inner, frame).await;
                    session.in_flight.fetch_sub(1, Ordering::SeqCst);
                    if let Some((response, disconnected)) = response {
                        let _ = reply.send(response);
                        if disconnected {
                            inner.close_removed();
                        }
                    }
                });
            }
            _ => {}
        }
    }

    async fn request(&self, inner: &Inner, frame: Value) -> Option<(String, bool)> {
        let id = frame["id"].as_str().filter(|id| !id.is_empty() && id.len() <= 64)?.to_owned();
        let method = match frame["method"].as_str() {
            Some("GET") => Method::GET,
            Some("POST") => Method::POST,
            _ => return Some((error_frame(&id, 400, "요청 내용을 확인하세요."), false)),
        };
        let Some(path) = frame["path"].as_str().filter(|path| path.len() <= 4096 && path.starts_with("/api/")) else {
            return Some((error_frame(&id, 404, "요청한 페이지를 찾을 수 없습니다."), false));
        };
        let changing = method == Method::POST;
        let key = format!("{}:{id}", self.device_id);
        if changing {
            match inner.begin_request(&key) {
                Seen::Done(response) => return Some((response, false)),
                Seen::Pending => return Some((error_frame(&id, 409, "같은 요청을 처리 중입니다."), false)),
                Seen::New => {}
            }
        }
        let body = match &frame["body"] {
            Value::Null => changing.then(|| json!({})),
            body => Some(body.clone()),
        };
        let caller = Caller::Device { id: self.device_id.clone() };
        let response = http::call(
            method,
            path,
            body,
            &inner.access,
            &caller,
            inner.push.as_deref(),
            Some(&inner.previews),
            &*inner.backend,
        )
        .await;
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let bytes = response.into_body().collect().await.map(|body| body.to_bytes()).unwrap_or_default();
        let reply = if content_type.starts_with("application/json") {
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            json!({"t": "res", "id": id, "status": status, "body": body})
        } else {
            let kind = content_type.split(';').next().unwrap_or_default().trim();
            json!({"t": "res", "id": id, "status": status, "type": kind, "base64": STANDARD.encode(&bytes)})
        }
        .to_string();
        if changing {
            inner.finish_request(&key, reply.clone());
        }
        Some((reply, path == "/api/disconnect" && status == 200))
    }
}

/// Pushes a terminal's output as it arrives, rechecking the permission at least every second.
async fn watch(inner: Arc<Inner>, device: String, id: String, terminal: String, mut offset: u64, reply: mpsc::UnboundedSender<String>) {
    loop {
        let epoch = match inner.terminal_epoch(&device) {
            Ok(epoch) => epoch,
            Err((status, message)) => {
                let _ = reply.send(json!({"t": "output", "id": id, "error": {"status": status, "message": message}}).to_string());
                return;
            }
        };
        let Some(terminals) = inner.backend.terminals() else {
            return;
        };
        let (chunk, mut updates) = match terminals.read(epoch, &terminal, offset) {
            Ok(read) => read,
            Err(message) => {
                let _ = reply.send(json!({"t": "output", "id": id, "error": {"status": 409, "message": message}}).to_string());
                return;
            }
        };
        if !chunk.is_empty() {
            offset = chunk.offset();
            let running = chunk.running();
            if reply.send(json!({"t": "output", "id": id, "chunk": chunk}).to_string()).is_err() || !running {
                return;
            }
            continue;
        }
        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), updates.changed()).await;
        if reply.is_closed() {
            return;
        }
    }
}

fn error_frame(id: &str, status: u16, message: &str) -> String {
    json!({"t": "res", "id": id, "status": status, "body": {"error": message}}).to_string()
}

async fn negotiate(connection: &dyn PeerConnection, offer: &str) -> Result<String, String> {
    let offer = RTCSessionDescription::offer(offer.to_owned()).map_err(|error| error.to_string())?;
    connection.set_remote_description(offer).await.map_err(|error| error.to_string())?;
    let answer = connection.create_answer(None).await.map_err(|error| error.to_string())?;
    connection.set_local_description(answer).await.map_err(|error| error.to_string())?;
    let local = connection.local_description().await.ok_or("no local description")?;
    Ok(local.sdp)
}

struct Events {
    session: Weak<Session>,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for Events {
    async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
        let Some(session) = self.session.upgrade() else {
            return;
        };
        if let Ok(candidate) = event.candidate.to_json()
            && let Ok(candidate) = serde_json::to_value(candidate)
        {
            session.found_candidate(candidate);
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        if matches!(state, RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed)
            && let Some(session) = self.session.upgrade()
        {
            session.ended();
        }
    }

    async fn on_data_channel(&self, channel: Arc<dyn DataChannel>) {
        tokio::spawn(serve_channel(self.session.clone(), channel));
    }
}

async fn serve_channel(session: Weak<Session>, channel: Arc<dyn DataChannel>) {
    let label = channel.label().await.unwrap_or_default();
    if label != "control" && label != "terminal" {
        let _ = channel.close().await;
        return;
    }
    let (sender, mut outgoing) = mpsc::unbounded_channel::<String>();
    let writer = channel.clone();
    let writing = tokio::spawn(async move {
        while let Some(frame) = outgoing.recv().await {
            for part in frames::split(frame) {
                if writer.send_text(&part).await.is_err() {
                    return;
                }
            }
        }
    });
    let mut parts = Reassembler::new(frames::PHONE_FRAME_LIMIT);
    let mut opened = false;
    while let Some(event) = channel.poll().await {
        let Some(current) = session.upgrade() else {
            break;
        };
        match event {
            DataChannelEvent::OnOpen => {}
            DataChannelEvent::OnMessage(message) => {
                if !opened {
                    opened = true;
                    if label == "control" {
                        current.opened(sender.clone());
                    }
                }
                let Ok(text) = String::from_utf8(message.data.to_vec()) else {
                    break;
                };
                match parts.push(text) {
                    Ok(Some(frame)) => current.frame(&label, frame, &sender),
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
            DataChannelEvent::OnClose => break,
            _ => {}
        }
    }
    writing.abort();
    let _ = channel.close().await;
    if label == "control"
        && let Some(session) = session.upgrade()
    {
        session.ended();
    }
}
