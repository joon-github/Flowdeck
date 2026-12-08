use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::json;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{Bytes, Message};

use crate::{
    Shared, next_conn_id,
    ws::{
        CLOSE_REPLACED, Conn, Envelope, FIRST_MESSAGE, IDLE, Inbound, Outbox, authenticate, log_mac,
    },
};

pub const TUNNEL_LABEL: &str = "flowdeck/relay/tunnel/v1";
pub const MAX_EXPOSED: usize = 8;
pub const MAX_DATA: usize = 16 * 1024;
pub const STREAM_BUFFER: usize = 256 * 1024;
pub const OPEN: u8 = 1;
pub const DATA: u8 = 2;
pub const CLOSE: u8 = 3;
const RETIRED_TTL: Duration = Duration::from_secs(3600);
const RETIRED_MAX: usize = 4096;

pub const STATUS_UNKNOWN: u16 = 404;
pub const STATUS_UNEXPOSED: u16 = 410;
pub const STATUS_TUNNEL_DOWN: u16 = 502;

pub fn frame(kind: u8, stream: u32, payload: &[u8]) -> Message {
    let mut bytes = Vec::with_capacity(5 + payload.len());
    bytes.push(kind);
    bytes.extend_from_slice(&stream.to_be_bytes());
    bytes.extend_from_slice(payload);
    Message::Binary(Bytes::from(bytes))
}

pub fn is_preview_id(id: &str) -> bool {
    id.len() == 26
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

struct StreamSlot {
    preview: String,
    tx: mpsc::UnboundedSender<Bytes>,
    buffered: Arc<AtomicUsize>,
}

pub struct StreamHandle {
    pub id: u32,
    pub rx: mpsc::UnboundedReceiver<Bytes>,
    pub buffered: Arc<AtomicUsize>,
}

pub struct Tunnel {
    conn: u64,
    mac_id: String,
    outbox: Outbox,
    streams: Mutex<HashMap<u32, StreamSlot>>,
    next_stream: AtomicU32,
}

impl Tunnel {
    pub fn mac_id(&self) -> &str {
        &self.mac_id
    }

    pub async fn open(&self, preview: &str) -> Option<StreamHandle> {
        let id = self.next_stream.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        let buffered = Arc::new(AtomicUsize::new(0));
        self.streams.lock().expect("stream lock").insert(
            id,
            StreamSlot {
                preview: preview.to_owned(),
                tx,
                buffered: Arc::clone(&buffered),
            },
        );
        if !self.outbox.send(frame(OPEN, id, preview.as_bytes())).await {
            self.streams.lock().expect("stream lock").remove(&id);
            return None;
        }
        Some(StreamHandle { id, rx, buffered })
    }

    pub async fn send_data(&self, id: u32, bytes: &[u8]) -> bool {
        for chunk in bytes.chunks(MAX_DATA) {
            if !self.outbox.send(frame(DATA, id, chunk)).await {
                return false;
            }
        }
        true
    }

    /// Closes the stream from the browser side and tells the Mac, unless it is already gone.
    pub async fn close_stream(&self, id: u32) {
        let removed = self
            .streams
            .lock()
            .expect("stream lock")
            .remove(&id)
            .is_some();
        if removed {
            self.outbox.send(frame(CLOSE, id, &[])).await;
        }
    }

    fn take_streams(&self, preview: &str) -> Vec<u32> {
        let mut streams = self.streams.lock().expect("stream lock");
        let ids: Vec<u32> = streams
            .iter()
            .filter(|(_, slot)| slot.preview == preview)
            .map(|(id, _)| *id)
            .collect();
        for id in &ids {
            streams.remove(id);
        }
        ids
    }

    /// Returns false when the stream overflowed its receive buffer and was dropped.
    fn deliver(&self, id: u32, payload: Bytes) -> bool {
        let mut streams = self.streams.lock().expect("stream lock");
        let Some(slot) = streams.get(&id) else {
            return true;
        };
        let len = payload.len();
        let buffered = slot.buffered.fetch_add(len, Ordering::AcqRel) + len;
        if len > MAX_DATA || buffered > STREAM_BUFFER || slot.tx.send(payload).is_err() {
            streams.remove(&id);
            return false;
        }
        true
    }
}

pub enum Route {
    Open(Arc<Tunnel>),
    Status(u16),
}

#[derive(Default)]
pub struct Registry {
    tunnels: HashMap<String, Arc<Tunnel>>,
    exposed: HashMap<String, Arc<Tunnel>>,
    retired: HashMap<String, (u16, Instant)>,
}

impl Registry {
    pub fn route(&self, preview: &str) -> Route {
        if let Some(tunnel) = self.exposed.get(preview) {
            return Route::Open(Arc::clone(tunnel));
        }
        match self.retired.get(preview) {
            Some((status, at)) if at.elapsed() < RETIRED_TTL => Route::Status(*status),
            _ => Route::Status(STATUS_UNKNOWN),
        }
    }

    fn retire(&mut self, preview: String, status: u16) {
        if self.retired.len() >= RETIRED_MAX {
            self.retired.retain(|_, (_, at)| at.elapsed() < RETIRED_TTL);
        }
        if self.retired.len() < RETIRED_MAX {
            self.retired.insert(preview, (status, Instant::now()));
        }
    }

    fn expose(&mut self, tunnel: &Arc<Tunnel>, preview: &str) -> Result<(), &'static str> {
        match self.exposed.get(preview) {
            Some(owner) if owner.mac_id != tunnel.mac_id => return Err("preview-taken"),
            Some(owner) if owner.conn == tunnel.conn => return Ok(()),
            _ => {}
        }
        let count = self
            .exposed
            .values()
            .filter(|owner| owner.conn == tunnel.conn)
            .count();
        if count >= MAX_EXPOSED {
            return Err("expose-limit");
        }
        self.exposed.insert(preview.to_owned(), Arc::clone(tunnel));
        self.retired.remove(preview);
        Ok(())
    }

    fn unexpose(&mut self, tunnel: &Tunnel, preview: &str) {
        if self
            .exposed
            .get(preview)
            .is_some_and(|owner| owner.conn == tunnel.conn)
        {
            self.exposed.remove(preview);
            self.retire(preview.to_owned(), STATUS_UNEXPOSED);
        }
    }

    fn detach(&mut self, tunnel: &Tunnel) {
        if self
            .tunnels
            .get(&tunnel.mac_id)
            .is_some_and(|current| current.conn == tunnel.conn)
        {
            self.tunnels.remove(&tunnel.mac_id);
        }
        let owned: Vec<String> = self
            .exposed
            .iter()
            .filter(|(_, owner)| owner.conn == tunnel.conn)
            .map(|(id, _)| id.clone())
            .collect();
        for id in owned {
            self.exposed.remove(&id);
            self.retire(id, STATUS_TUNNEL_DOWN);
        }
    }
}

pub async fn run(mut conn: Conn, shared: Arc<Shared>) {
    let hello = conn.recv_text(FIRST_MESSAGE).await;
    let key = hello
        .as_deref()
        .and_then(Envelope::parse)
        .filter(|hello| hello.t == "mac-hello")
        .and_then(|hello| hello.mac);
    let Some(mac_id) = authenticate(&mut conn, key.as_deref(), TUNNEL_LABEL).await else {
        log_mac("tunnel", "auth-failed", "");
        return;
    };
    let Some(domain) = shared.config.preview_domain.clone() else {
        return;
    };
    let tunnel = Arc::new(Tunnel {
        conn: next_conn_id(),
        mac_id: mac_id.clone(),
        outbox: conn.outbox.clone(),
        streams: Mutex::new(HashMap::new()),
        next_stream: AtomicU32::new(1),
    });
    {
        let mut registry = shared.previews.lock().expect("preview lock");
        conn.outbox.json(&json!({
            "t": "ready",
            "macId": mac_id,
            "turn": shared.config.turn_enabled(),
        }));
        if let Some(old) = registry.tunnels.insert(mac_id.clone(), Arc::clone(&tunnel)) {
            old.outbox.close(CLOSE_REPLACED);
        }
    }
    log_mac("tunnel", "ready", &mac_id);

    while let Some(inbound) = conn.recv(IDLE).await {
        match inbound {
            Inbound::Text(text) => control(&conn, &shared, &tunnel, &domain, &text).await,
            Inbound::Binary(bytes) => data(&tunnel, bytes).await,
        }
    }

    shared
        .previews
        .lock()
        .expect("preview lock")
        .detach(&tunnel);
    tunnel.streams.lock().expect("stream lock").clear();
    log_mac("tunnel", "closed", &mac_id);
}

async fn control(conn: &Conn, shared: &Shared, tunnel: &Arc<Tunnel>, domain: &str, text: &str) {
    let Some(message) = Envelope::parse(text) else {
        conn.outbox.error("bad-request");
        return;
    };
    let Some(id) = message.id.filter(|id| is_preview_id(id)) else {
        conn.outbox.error("bad-request");
        return;
    };
    match message.t.as_str() {
        "expose" => {
            let result = shared
                .previews
                .lock()
                .expect("preview lock")
                .expose(tunnel, &id);
            match result {
                Ok(()) => conn.outbox.json(&json!({
                    "t": "exposed",
                    "id": id,
                    "url": format!("https://{id}.{domain}"),
                })),
                Err(code) => conn
                    .outbox
                    .json(&json!({"t": "error", "code": code, "id": id})),
            }
        }
        "unexpose" => {
            shared
                .previews
                .lock()
                .expect("preview lock")
                .unexpose(tunnel, &id);
            for stream in tunnel.take_streams(&id) {
                tunnel.outbox.send(frame(CLOSE, stream, &[])).await;
            }
        }
        _ => conn.outbox.error("bad-request"),
    }
}

async fn data(tunnel: &Tunnel, bytes: Bytes) {
    if bytes.len() < 5 {
        return;
    }
    let stream = u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
    match bytes[0] {
        DATA => {
            if !tunnel.deliver(stream, bytes.slice(5..)) {
                tunnel.outbox.send(frame(CLOSE, stream, &[])).await;
            }
        }
        CLOSE => {
            tunnel.streams.lock().expect("stream lock").remove(&stream);
        }
        _ => {}
    }
}
