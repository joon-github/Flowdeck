//! Phones reach the Mac over a WebRTC DataChannel negotiated through the relay's signaling
//! socket. See `docs/mobile-companion/webrtc.md` for the protocol.

pub mod devices;
mod frames;
mod identity;
mod log;
mod pairing;
mod peer;
pub mod protocol;
pub mod settings;
mod signal;
#[cfg(test)]
mod tests;
pub mod tunnel;

use super::{
    access::Access,
    http::Backend,
    preview::Previews,
    push::Sender,
};
use devices::Device;
use frames::{Events, Requests};
pub use identity::Identity;
use log::{ConnectionLog, LogEntry};
use pairing::{Invite, PairError, PendingView};
use peer::Session;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{sync::mpsc, task::JoinHandle};

const HELLO_LIMIT: usize = 20;
const HELLO_WINDOW: Duration = Duration::from_secs(60);
const HANDSHAKE_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayConfig {
    pub signal: String,
    pub tunnel: Option<String>,
    pub preview_domain: Option<String>,
}

/// Reads where the signaling and preview tunnel live from the web app's own `config.json`.
pub async fn relay_config(web: &str) -> Result<RelayConfig, String> {
    let unreachable = "모바일 웹 주소에서 연결 설정을 읽을 수 없습니다. 주소를 확인하세요.";
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| error.to_string())?;
    let response = client.get(format!("{web}/config.json")).send().await.map_err(|_| unreachable)?;
    if !response.status().is_success() {
        return Err(unreachable.into());
    }
    let bytes = response.bytes().await.map_err(|_| unreachable)?;
    let mut config: RelayConfig = serde_json::from_slice(&bytes).map_err(|_| unreachable)?;
    config.signal = settings::socket_url(&config.signal).ok_or(unreachable)?;
    config.tunnel = config.tunnel.as_deref().and_then(settings::socket_url);
    config.preview_domain = config.preview_domain.filter(|domain| {
        domain.len() <= 200 && domain.split('.').count() >= 2 && domain.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
    });
    Ok(config)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum RelayState {
    Connecting,
    Online,
    Error { message: String },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteView {
    link: String,
    expires_at: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    id: String,
    name: String,
    push: bool,
    added_at: u64,
    last_seen_at: Option<u64>,
    connected: bool,
    path: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RtcStatus {
    relay: RelayState,
    web: String,
    direct_only: bool,
    preview_relay: bool,
    invite: Option<InviteView>,
    pending: Option<PendingView>,
    devices: Vec<DeviceView>,
    log: Vec<LogEntry>,
}

struct State {
    relay: RelayState,
    outgoing: Option<mpsc::UnboundedSender<String>>,
    invite: Option<Invite>,
    used_invites: VecDeque<String>,
    sessions: HashMap<String, Arc<Session>>,
    hellos: HashMap<String, VecDeque<Instant>>,
    turn: HashMap<String, tokio::sync::oneshot::Sender<Value>>,
    workers: HashMap<String, mpsc::UnboundedSender<Value>>,
    events: Events,
    requests: Requests,
    log: ConnectionLog,
}

pub type OnPending = Arc<dyn Fn(&PendingView) + Send + Sync>;

pub struct Inner {
    identity: Arc<Identity>,
    mac_name: String,
    on_pending: Option<OnPending>,
    web: String,
    direct_only: bool,
    preview_relay: bool,
    access: Arc<Mutex<Access>>,
    push: Option<Arc<Sender>>,
    previews: Arc<Previews>,
    backend: Arc<dyn Backend>,
    state: Mutex<State>,
}

pub struct Rtc {
    inner: Arc<Inner>,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Rtc {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
        let sessions: Vec<_> = self.inner.state.lock().unwrap().sessions.drain().map(|(_, session)| session).collect();
        for session in sessions {
            session.close();
        }
    }
}

pub struct Start {
    pub identity: Arc<Identity>,
    pub web: String,
    pub config: RelayConfig,
    pub direct_only: bool,
    pub access: Arc<Mutex<Access>>,
    pub push: Option<Arc<Sender>>,
    pub previews: Arc<Previews>,
    pub backend: Arc<dyn Backend>,
    pub log_file: Option<PathBuf>,
    pub mac_name: String,
    /// Called when a phone proved it scanned the QR and waits for the person to approve it.
    pub on_pending: Option<OnPending>,
}

impl Rtc {
    pub fn start(start: Start) -> Self {
        let preview_relay = !start.direct_only && start.config.tunnel.is_some() && start.config.preview_domain.is_some();
        let inner = Arc::new(Inner {
            identity: start.identity,
            mac_name: start.mac_name,
            on_pending: start.on_pending,
            web: start.web,
            direct_only: start.direct_only,
            preview_relay,
            access: start.access,
            push: start.push,
            previews: start.previews,
            backend: start.backend,
            state: Mutex::new(State {
                relay: RelayState::Connecting,
                outgoing: None,
                invite: None,
                used_invites: VecDeque::new(),
                sessions: HashMap::new(),
                hellos: HashMap::new(),
                turn: HashMap::new(),
                workers: HashMap::new(),
                events: Events::new(protocol::random_id()),
                requests: Requests::default(),
                log: ConnectionLog::load(start.log_file),
            }),
        });
        let mut tasks = vec![tokio::spawn(signal::run(inner.clone(), start.config.signal.clone()))];
        if let Some(updates) = inner.backend.chat_updates() {
            tasks.push(tokio::spawn(watch_chat(Arc::downgrade(&inner), updates)));
        }
        if preview_relay && let (Some(tunnel), Some(domain)) = (start.config.tunnel, start.config.preview_domain) {
            let (client, task) = tunnel::Tunnel::start(tunnel, domain, inner.identity.clone());
            inner.previews.set_relay(Some(client));
            tasks.push(task);
        }
        Self { inner, tasks }
    }

    pub fn status(&self) -> RtcStatus {
        self.inner.status()
    }

    pub fn invite(&self) -> RtcStatus {
        self.inner.state.lock().unwrap().invite = Some(Invite::new());
        self.status()
    }

    pub fn decide(&self, approve: bool) -> Result<RtcStatus, String> {
        self.inner.decide(approve)?;
        Ok(self.status())
    }

    pub fn permissions_changed(&self) {
        let permissions = self.inner.permissions();
        self.inner.broadcast("permissions", Some(permissions));
    }

    /// Ends the sessions of devices that are no longer registered, telling them why first.
    pub fn close_removed(&self) {
        self.inner.close_removed();
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.previews.set_relay(None);
    }
}

impl Inner {
    fn status(&self) -> RtcStatus {
        let devices = self.access.lock().unwrap().devices().list().to_vec();
        let state = self.state.lock().unwrap();
        let invite = state.invite.as_ref().filter(|invite| invite.live());
        RtcStatus {
            relay: state.relay.clone(),
            web: self.web.clone(),
            direct_only: self.direct_only,
            preview_relay: self.preview_relay,
            invite: invite.filter(|invite| invite.claim().is_none()).map(|invite| InviteView {
                link: invite.link(&self.web, self.identity.id()),
                expires_at: invite.expires_at,
            }),
            pending: invite.and_then(Invite::claim).map(|claim| claim.view.clone()),
            devices: devices
                .into_iter()
                .map(|device| {
                    let session = state.sessions.values().find(|session| session.device_id == device.id && session.connected());
                    DeviceView {
                        connected: session.is_some(),
                        path: session.and_then(|session| session.path()),
                        push: device.push.is_some(),
                        id: device.id,
                        name: device.name,
                        added_at: device.added_at,
                        last_seen_at: device.last_seen_at,
                    }
                })
                .collect(),
            log: state.log.entries(),
        }
    }

    fn permissions(&self) -> Value {
        let access = self.access.lock().unwrap();
        json!({"terminal": access.terminal(), "preview": access.preview()})
    }

    fn send(&self, peer: &str, data: Value) {
        let state = self.state.lock().unwrap();
        if let Some(outgoing) = &state.outgoing {
            let _ = outgoing.send(json!({"t": "send", "peer": peer, "data": data}).to_string());
        }
    }

    fn record(&self, device: &str, path: Option<&str>, result: &str) {
        let name = self.access.lock().unwrap().devices().get(device).map(|device| device.name.clone());
        let name = name.unwrap_or_else(|| "알 수 없는 기기".to_owned());
        self.state.lock().unwrap().log.push(&name, path, result);
    }

    fn broadcast(&self, kind: &str, data: Option<Value>) {
        let mut state = self.state.lock().unwrap();
        let frame = state.events.push(kind, data);
        for session in state.sessions.values() {
            session.send_control(frame.clone());
        }
    }

    fn close_removed(&self) {
        let removed: Vec<Arc<Session>> = {
            let access = self.access.lock().unwrap();
            let mut state = self.state.lock().unwrap();
            let ids: Vec<String> = state
                .sessions
                .iter()
                .filter(|(_, session)| access.devices().get(&session.device_id).is_none())
                .map(|(id, _)| id.clone())
                .collect();
            ids.into_iter().filter_map(|id| state.sessions.remove(&id)).collect()
        };
        for session in removed {
            let frame = json!({"t": "event", "kind": "revoked"}).to_string();
            session.send_control(frame);
            self.record(&session.device_id, session.path().as_deref(), "철회됨");
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(300)).await;
                session.close();
            });
        }
    }

    fn decide(&self, approve: bool) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        let invite = state
            .invite
            .take()
            .filter(|invite| invite.live() && invite.claim().is_some())
            .ok_or("승인할 휴대폰 연결 요청이 없습니다. Mac에서 새 QR을 표시하세요.")?;
        let claim = invite.claim().expect("checked above");
        let peer = claim.peer.clone();
        let remember = |state: &mut State| {
            if state.used_invites.len() >= 16 {
                state.used_invites.pop_front();
            }
            state.used_invites.push_back(invite.id.clone());
        };
        remember(&mut state);
        drop(state);
        if !approve {
            self.send(&peer, json!({"t": "error", "code": "pair-rejected", "message": "Mac에서 연결을 거절했습니다."}));
            return Ok(());
        }
        let device = Device {
            id: protocol::random_id(),
            name: claim.view.name.clone(),
            public_key: claim.device_key.clone(),
            added_at: crate::repository::timestamp(),
            last_seen_at: None,
            push: None,
        };
        let id = device.id.clone();
        if let Err(error) = self.access.lock().unwrap().devices_mut().add(device) {
            self.send(&peer, json!({"t": "error", "code": "pair-rejected", "message": error}));
            return Err(error);
        }
        if let Some(done) = invite.done(&self.identity, &id) {
            self.send(&peer, done);
        }
        self.record(&id, None, "등록됨");
        Ok(())
    }

    /// Messages of one phone are handled in order, so its ICE candidates never overtake its offer.
    fn handle_relay(self: &Arc<Self>, mut message: Value) {
        match message["t"].as_str() {
            Some("from") => {
                let Some(peer) = message["peer"].as_str().filter(|peer| peer.len() <= 64).map(str::to_owned) else {
                    return;
                };
                let data = message["data"].take();
                let mut state = self.state.lock().unwrap();
                if let Some(worker) = state.workers.get(&peer)
                    && worker.send(data.clone()).is_ok()
                {
                    return;
                }
                if state.workers.len() >= 64 {
                    return;
                }
                let (worker, queue) = mpsc::unbounded_channel();
                let _ = worker.send(data);
                state.workers.insert(peer.clone(), worker);
                tokio::spawn(self.clone().work(peer, queue));
            }
            Some("peer-closed") => {
                let peer = message["peer"].as_str().unwrap_or_default();
                let stale: Vec<Arc<Session>> = {
                    let mut state = self.state.lock().unwrap();
                    let ids: Vec<String> = state
                        .sessions
                        .iter()
                        .filter(|(_, session)| session.peer() == peer && !session.connected())
                        .map(|(id, _)| id.clone())
                        .collect();
                    ids.into_iter().filter_map(|id| state.sessions.remove(&id)).collect()
                };
                for session in stale {
                    session.close();
                }
            }
            Some("turn") => {
                let peer = message["peer"].as_str().unwrap_or_default();
                if let Some(waiting) = self.state.lock().unwrap().turn.remove(peer) {
                    let _ = waiting.send(message["iceServers"].clone());
                }
            }
            _ => {}
        }
    }

    async fn work(self: Arc<Self>, peer: String, mut queue: mpsc::UnboundedReceiver<Value>) {
        loop {
            match tokio::time::timeout(Duration::from_secs(60), queue.recv()).await {
                Ok(Some(data)) => self.handle_phone(&peer, &data).await,
                Ok(None) => return,
                Err(_) => {
                    let mut state = self.state.lock().unwrap();
                    if queue.is_empty() {
                        state.workers.remove(&peer);
                        return;
                    }
                }
            }
        }
    }

    async fn handle_phone(self: &Arc<Self>, peer: &str, data: &Value) {
        let reply = match data["t"].as_str() {
            Some("pair-hello") => self.pair_hello(peer, data),
            Some("pair-proof") => self.pair_proof(peer, data),
            Some("hello") => self.hello(peer, data).await,
            Some("offer") => self.offer(peer, data).await,
            Some("restart") => self.restart(peer, data).await,
            Some("ice") => {
                if let Some(session) = self.session_for(peer, data) {
                    session.add_candidate(&data["candidate"]).await;
                }
                None
            }
            Some("bye") => {
                if let Some(session) = self.session_for(peer, data) {
                    self.state.lock().unwrap().sessions.remove(&session.id);
                    session.close();
                }
                None
            }
            _ => None,
        };
        if let Some(reply) = reply {
            self.send(peer, reply);
        }
    }

    fn session_for(&self, peer: &str, data: &Value) -> Option<Arc<Session>> {
        let id = data["session"].as_str()?;
        let state = self.state.lock().unwrap();
        state.sessions.get(id).filter(|session| session.peer() == peer).cloned()
    }

    fn pair_hello(&self, peer: &str, data: &Value) -> Option<Value> {
        let invite_id = data["invite"].as_str().unwrap_or_default();
        let mut state = self.state.lock().unwrap();
        if state.used_invites.iter().any(|used| used == invite_id) {
            return Some(PairError::Used.message());
        }
        let Some(invite) = state.invite.as_mut().filter(|invite| invite.id == invite_id) else {
            return Some(PairError::Expired.message());
        };
        let result = invite.hello(
            &self.identity,
            peer,
            data["device"].as_str().unwrap_or_default(),
            data["nonce"].as_str().unwrap_or_default(),
        );
        Some(result.unwrap_or_else(PairError::message))
    }

    fn pair_proof(&self, peer: &str, data: &Value) -> Option<Value> {
        let invite_id = data["invite"].as_str().unwrap_or_default();
        let mut state = self.state.lock().unwrap();
        let Some(invite) = state.invite.as_mut().filter(|invite| invite.id == invite_id) else {
            return Some(PairError::Expired.message());
        };
        let result = invite.proof(
            &self.identity,
            peer,
            data["proof"].as_str().unwrap_or_default(),
            data["sig"].as_str().unwrap_or_default(),
            data["name"].as_str().unwrap_or_default(),
        );
        let pending = invite.claim().filter(|_| result.is_ok()).map(|claim| claim.view.clone());
        drop(state);
        if let (Some(pending), Some(on_pending)) = (pending, &self.on_pending) {
            on_pending(&pending);
        }
        Some(result.unwrap_or_else(PairError::message))
    }

    async fn hello(self: &Arc<Self>, peer: &str, data: &Value) -> Option<Value> {
        let device_id = data["device"].as_str().unwrap_or_default();
        let nonce_p = data["nonce"].as_str().unwrap_or_default();
        let device = self.access.lock().unwrap().devices().get(device_id).cloned();
        let Some(device) = device else {
            return Some(json!({"t": "error", "code": "unknown-device", "message": "이 휴대폰은 Mac에 등록되어 있지 않습니다. Mac에서 QR로 다시 연결하세요."}));
        };
        if protocol::unb64u(nonce_p).is_none_or(|nonce| nonce.len() != 32) {
            return Some(session_error());
        }
        {
            let mut state = self.state.lock().unwrap();
            let times = state.hellos.entry(device.id.clone()).or_default();
            let now = Instant::now();
            times.retain(|time| now.duration_since(*time) < HELLO_WINDOW);
            if times.len() >= HELLO_LIMIT {
                return Some(json!({"t": "error", "code": "rate-limited", "message": "연결 시도가 너무 많습니다. 잠시 뒤 다시 시도하세요."}));
            }
            times.push_back(now);
            let stale: Vec<String> = state
                .sessions
                .iter()
                .filter(|(_, session)| session.device_id == device.id && !session.connected())
                .map(|(id, _)| id.clone())
                .collect();
            for id in stale {
                if let Some(session) = state.sessions.remove(&id) {
                    session.close();
                }
            }
        }
        let ice_servers = self.ice_servers(peer).await;
        let session = Arc::new(Session::new(
            Arc::downgrade(self),
            peer.to_owned(),
            device.id.clone(),
            nonce_p.to_owned(),
            crate::repository::timestamp() + HANDSHAKE_TTL.as_millis() as u64,
            ice_servers.clone(),
        ));
        let reply = json!({
            "t": "challenge",
            "session": session.id,
            "nonce": session.nonce_m,
            "expires": session.expires,
            "proto": protocol::PROTO,
            "iceServers": ice_servers,
            "directOnly": self.direct_only,
        });
        self.state.lock().unwrap().sessions.insert(session.id.clone(), session);
        Some(reply)
    }

    async fn ice_servers(&self, peer: &str) -> Value {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        {
            let mut state = self.state.lock().unwrap();
            let Some(outgoing) = state.outgoing.clone() else {
                return json!([]);
            };
            state.turn.insert(peer.to_owned(), sender);
            let _ = outgoing.send(json!({"t": "turn", "peer": peer}).to_string());
        }
        let servers = tokio::time::timeout(Duration::from_secs(3), receiver).await.ok().and_then(Result::ok);
        self.state.lock().unwrap().turn.remove(peer);
        let servers = servers.and_then(|servers| servers.as_array().cloned()).unwrap_or_default();
        Value::Array(
            servers
                .into_iter()
                .filter_map(|server| {
                    let urls: Vec<String> = match &server["urls"] {
                        Value::String(url) => vec![url.clone()],
                        Value::Array(urls) => urls.iter().filter_map(|url| url.as_str().map(str::to_owned)).collect(),
                        _ => Vec::new(),
                    };
                    let urls: Vec<String> = urls
                        .into_iter()
                        .filter(|url| url.len() <= 256 && (url.starts_with("stun:") || !self.direct_only && (url.starts_with("turn:") || url.starts_with("turns:"))))
                        .take(4)
                        .collect();
                    if urls.is_empty() {
                        return None;
                    }
                    let mut entry = json!({"urls": urls});
                    if let (Some(username), Some(credential)) = (server["username"].as_str(), server["credential"].as_str()) {
                        entry["username"] = json!(username);
                        entry["credential"] = json!(credential);
                    }
                    Some(entry)
                })
                .take(4)
                .collect(),
        )
    }

    async fn offer(self: &Arc<Self>, peer: &str, data: &Value) -> Option<Value> {
        let session = self.session_for(peer, data)?;
        let sdp = data["sdp"].as_str().filter(|sdp| sdp.len() <= 32 * 1024)?;
        let signature = data["sig"].as_str().unwrap_or_default();
        let public_key = self.access.lock().unwrap().devices().get(&session.device_id).map(|device| device.public_key.clone());
        let verified = public_key.is_some_and(|key| session.verify_offer(&self.identity, &key, sdp, signature));
        if !verified || crate::repository::timestamp() > session.expires {
            self.state.lock().unwrap().sessions.remove(&session.id);
            session.close();
            self.record(&session.device_id, None, "인증 실패");
            return Some(session_error());
        }
        match session.answer(&self.identity, sdp).await {
            Ok(reply) => {
                self.send(peer, reply);
                session.release_candidates();
                None
            }
            Err(error) => {
                tracing::warn!(%error, "mobile webrtc answer");
                self.state.lock().unwrap().sessions.remove(&session.id);
                session.close();
                Some(session_error())
            }
        }
    }

    async fn restart(self: &Arc<Self>, peer: &str, data: &Value) -> Option<Value> {
        let session = self.session_for(peer, data)?;
        let sdp = data["sdp"].as_str().filter(|sdp| sdp.len() <= 32 * 1024)?;
        let counter = data["counter"].as_u64()?;
        let public_key = self.access.lock().unwrap().devices().get(&session.device_id).map(|device| device.public_key.clone())?;
        match session.restart(&self.identity, &public_key, counter, sdp, data["sig"].as_str().unwrap_or_default()).await {
            Ok(reply) => {
                self.send(peer, reply);
                session.release_candidates();
                None
            }
            Err(error) => {
                tracing::warn!(%error, "mobile webrtc restart");
                Some(session_error())
            }
        }
    }

    /// The phone's DataChannel is open and verified: it replaces any older session of the device.
    fn connected(&self, session: &Arc<Session>) {
        let older: Vec<Arc<Session>> = {
            let mut state = self.state.lock().unwrap();
            let ids: Vec<String> = state
                .sessions
                .iter()
                .filter(|(id, other)| other.device_id == session.device_id && **id != session.id)
                .map(|(id, _)| id.clone())
                .collect();
            ids.into_iter().filter_map(|id| state.sessions.remove(&id)).collect()
        };
        for older in older {
            older.close();
        }
        self.access.lock().unwrap().devices_mut().seen(&session.device_id, crate::repository::timestamp());
    }

    fn disconnected(&self, session: &Session) {
        let removed = {
            let mut state = self.state.lock().unwrap();
            let current = state.sessions.get(&session.id).is_some_and(|known| std::ptr::eq(&**known, session));
            current.then(|| state.sessions.remove(&session.id)).flatten()
        };
        if removed.is_some() && session.was_connected() {
            self.record(&session.device_id, session.path().as_deref(), "연결 종료");
        }
    }

    fn welcome(&self, session: &Session, run: Option<&str>, seq: u64) -> Vec<String> {
        let permissions = self.permissions();
        let state = self.state.lock().unwrap();
        let missed = state.events.since(run, seq);
        let mut frames = vec![
            json!({
                "t": "welcome",
                "run": state.events.run(),
                "seq": state.events.seq(),
                "resumed": missed.is_some(),
                "device": session.device_id,
                "permissions": permissions,
                "previewRelay": self.preview_relay,
                "macName": self.mac_name,
            })
            .to_string(),
        ];
        frames.extend(missed.unwrap_or_default());
        frames
    }

    /// The terminal permission generation for this device, or the HTTP status and message to stop with.
    fn terminal_epoch(&self, device: &str) -> Result<u64, (u16, &'static str)> {
        let access = self.access.lock().unwrap();
        if !access.allows(&super::access::Caller::Device { id: device.to_owned() }) {
            return Err((401, "Flowdeck에 표시한 QR로 기기를 연결하세요."));
        }
        access.terminal_epoch().ok_or((403, "PC의 모바일 연결 창에서 휴대폰 터미널 사용을 허용하세요."))
    }

    fn begin_request(&self, id: &str) -> frames::Seen {
        self.state.lock().unwrap().requests.begin(id)
    }

    fn finish_request(&self, id: &str, response: String) {
        self.state.lock().unwrap().requests.finish(id, response);
    }

    fn path_reported(&self, session: &Session) {
        self.record(&session.device_id, session.path().as_deref(), "연결됨");
    }
}

fn session_error() -> Value {
    json!({"t": "error", "code": "session", "message": "연결을 확인하지 못했습니다. 다시 연결합니다."})
}

async fn watch_chat(inner: std::sync::Weak<Inner>, mut updates: tokio::sync::watch::Receiver<u64>) {
    while updates.changed().await.is_ok() {
        let Some(inner) = inner.upgrade() else {
            return;
        };
        inner.broadcast("chat", None);
        drop(inner);
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}
