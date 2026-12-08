use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use futures_util::{
    SinkExt, StreamExt,
    stream::{SplitSink, SplitStream},
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, watch},
    task::JoinHandle,
    time::{Instant, interval_at, timeout},
};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async_with_config,
    tungstenite::{
        Bytes, Error as WsError, Message, Utf8Bytes,
        handshake::server::{ErrorResponse, Request, Response},
        http::{HeaderMap, StatusCode},
        protocol::{CloseFrame, WebSocketConfig},
    },
};
use tracing::info;

use crate::{
    Shared,
    crypto::{MacKey, random_b64u, short},
    limits::TokenBucket,
    signal, tunnel,
};

pub const MAX_MESSAGE: usize = 64 * 1024;
pub const FIRST_MESSAGE: Duration = Duration::from_secs(5);
pub const PING_EVERY: Duration = Duration::from_secs(20);
pub const IDLE: Duration = Duration::from_secs(60);
const HANDSHAKE: Duration = Duration::from_secs(10);
const OUTBOX: usize = 256;

pub const CLOSE_POLICY: u16 = 1008;
pub const CLOSE_TOO_BIG: u16 = 1009;
pub const CLOSE_REPLACED: u16 = 4001;

type Ws = WebSocketStream<TcpStream>;

/// Every inbound message shape in one flat struct so `data` stays an unparsed raw value.
#[derive(Deserialize)]
pub struct Envelope<'a> {
    pub t: String,
    pub mac: Option<String>,
    pub sig: Option<String>,
    pub peer: Option<String>,
    pub id: Option<String>,
    #[serde(borrow)]
    pub data: Option<&'a RawValue>,
}

impl<'a> Envelope<'a> {
    pub fn parse(text: &'a str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }
}

#[derive(Clone)]
pub struct Outbox {
    tx: mpsc::Sender<Message>,
    close: Arc<watch::Sender<Option<u16>>>,
}

impl Outbox {
    /// A peer that cannot keep up with queued messages is disconnected rather than buffered.
    pub fn json(&self, value: &impl Serialize) {
        let text = serde_json::to_string(value).expect("relay messages serialize");
        if self.tx.try_send(Message::text(text)).is_err() {
            self.close(CLOSE_POLICY);
        }
    }

    pub fn error(&self, code: &str) {
        self.json(&serde_json::json!({"t": "error", "code": code}));
    }

    pub async fn send(&self, message: Message) -> bool {
        self.tx.send(message).await.is_ok()
    }

    pub fn close(&self, code: u16) {
        self.close.send_if_modified(|current| {
            if current.is_some() {
                return false;
            }
            *current = Some(code);
            true
        });
    }
}

pub enum Inbound {
    Text(Utf8Bytes),
    Binary(Bytes),
}

pub struct Conn {
    stream: SplitStream<Ws>,
    writer: JoinHandle<()>,
    writer_done: bool,
    pub outbox: Outbox,
    bucket: TokenBucket,
    limit_binary: bool,
}

impl Conn {
    fn new(ws: Ws, limit_binary: bool) -> Self {
        let (sink, stream) = ws.split();
        let (tx, rx) = mpsc::channel(OUTBOX);
        let (close, close_rx) = watch::channel(None);
        Self {
            stream,
            writer: tokio::spawn(write_loop(sink, rx, close_rx)),
            writer_done: false,
            outbox: Outbox {
                tx,
                close: Arc::new(close),
            },
            bucket: TokenBucket::new(),
            limit_binary,
        }
    }

    pub async fn recv(&mut self, wait: Duration) -> Option<Inbound> {
        loop {
            if self.writer_done {
                return None;
            }
            let next = tokio::select! {
                biased;
                _ = &mut self.writer => {
                    self.writer_done = true;
                    return None;
                }
                next = timeout(wait, self.stream.next()) => next,
            };
            let message = match next {
                Ok(Some(Ok(message))) => message,
                Ok(Some(Err(WsError::Capacity(_)))) => {
                    self.outbox.close(CLOSE_TOO_BIG);
                    return None;
                }
                Err(_) => {
                    self.outbox.close(CLOSE_POLICY);
                    return None;
                }
                Ok(None | Some(Err(_))) => return None,
            };
            let inbound = match message {
                Message::Text(text) => Inbound::Text(text),
                Message::Binary(bytes) => Inbound::Binary(bytes),
                Message::Close(_) => return None,
                _ => continue,
            };
            let limited = matches!(inbound, Inbound::Text(_)) || self.limit_binary;
            if limited && !self.bucket.take() {
                self.outbox.error("rate-limited");
                self.outbox.close(CLOSE_POLICY);
                return None;
            }
            return Some(inbound);
        }
    }

    /// Only a text frame is accepted while the peer is still introducing itself.
    pub async fn recv_text(&mut self, wait: Duration) -> Option<Utf8Bytes> {
        match self.recv(wait).await? {
            Inbound::Text(text) => Some(text),
            Inbound::Binary(_) => None,
        }
    }

    pub fn reject(&self, code: &str) {
        self.outbox.error(code);
        self.outbox.close(CLOSE_POLICY);
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.outbox.close(1000);
    }
}

async fn write_loop(
    mut sink: SplitSink<Ws, Message>,
    mut rx: mpsc::Receiver<Message>,
    mut close: watch::Receiver<Option<u16>>,
) {
    let mut ping = interval_at(Instant::now() + PING_EVERY, PING_EVERY);
    loop {
        tokio::select! {
            biased;
            _ = close.changed() => {
                let code = close.borrow().unwrap_or(1000);
                while let Ok(message) = rx.try_recv() {
                    if sink.feed(message).await.is_err() {
                        return;
                    }
                }
                let frame = CloseFrame { code: code.into(), reason: Utf8Bytes::default() };
                let _ = sink.send(Message::Close(Some(frame))).await;
                return;
            }
            message = rx.recv() => match message {
                Some(message) => if sink.send(message).await.is_err() { return },
                None => {
                    let _ = sink.close().await;
                    return;
                }
            },
            _ = ping.tick() => if sink.send(Message::Ping(Bytes::new())).await.is_err() { return },
        }
    }
}

/// Runs the mac-hello / challenge / mac-auth exchange after `mac-hello` was read.
pub async fn authenticate(
    conn: &mut Conn,
    public_key: Option<&str>,
    label: &str,
) -> Option<String> {
    let Some(key) = public_key.and_then(MacKey::parse) else {
        conn.reject("auth");
        return None;
    };
    let nonce = random_b64u(32);
    conn.outbox
        .json(&serde_json::json!({"t": "challenge", "nonce": nonce}));
    let text = conn.recv_text(FIRST_MESSAGE).await;
    let verified = text
        .as_deref()
        .and_then(Envelope::parse)
        .filter(|message| message.t == "mac-auth")
        .and_then(|message| message.sig)
        .is_some_and(|sig| key.verify(&format!("{label}\n{nonce}"), &sig));
    if !verified {
        conn.reject("auth");
        return None;
    }
    Some(key.id().to_owned())
}

pub fn log_mac(role: &str, result: &str, mac_id: &str) {
    info!(role, result, mac = short(mac_id));
}

#[derive(Clone, Copy)]
enum Route {
    Signal,
    Tunnel,
}

pub async fn serve(listener: TcpListener, shared: Arc<Shared>) {
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            continue;
        };
        tokio::spawn(handle(stream, peer, Arc::clone(&shared)));
    }
}

fn client_ip(headers: &HeaderMap, peer: SocketAddr, trust_proxy: bool) -> IpAddr {
    trust_proxy
        .then(|| headers.get_all("x-forwarded-for").iter().next_back())
        .flatten()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.rsplit(',').next())
        .and_then(|hop| hop.trim().parse().ok())
        .unwrap_or_else(|| peer.ip())
}

fn refuse(status: StatusCode) -> ErrorResponse {
    let mut response = ErrorResponse::new(None);
    *response.status_mut() = status;
    response
}

async fn handle(stream: TcpStream, peer: SocketAddr, shared: Arc<Shared>) {
    let mut route = None;
    let mut guard = None;
    let callback = |request: &Request, response: Response| {
        let chosen = match request.uri().path() {
            "/signal" => Route::Signal,
            "/tunnel" if shared.config.preview_domain.is_some() => Route::Tunnel,
            _ => return Err(refuse(StatusCode::NOT_FOUND)),
        };
        let ip = client_ip(request.headers(), peer, shared.config.trust_proxy);
        guard = Some(
            shared
                .ips
                .acquire(ip)
                .ok_or_else(|| refuse(StatusCode::TOO_MANY_REQUESTS))?,
        );
        route = Some(chosen);
        Ok(response)
    };
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    let accepted = timeout(
        HANDSHAKE,
        accept_hdr_async_with_config(stream, callback, Some(config)),
    )
    .await;
    let (Ok(Ok(ws)), Some(route)) = (accepted, route) else {
        return;
    };
    let _guard = guard;
    match route {
        Route::Signal => signal::run(Conn::new(ws, true), shared).await,
        Route::Tunnel => tunnel::run(Conn::new(ws, false), shared).await,
    }
}
