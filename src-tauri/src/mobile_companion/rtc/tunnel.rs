//! The outbound tunnel that lets the relay serve a preview at its own HTTPS address. Each browser
//! connection becomes a stream to the preview's local proxy, which checks the entry cookie and
//! rewrites headers exactly as it does for Tailscale.

use super::{identity::Identity, signal::authenticate};
use bytes::{BufMut, Bytes, BytesMut};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::{mpsc, oneshot},
    task::JoinHandle,
};
use tokio_tungstenite::tungstenite::Message;

const OPEN: u8 = 1;
const DATA: u8 = 2;
const CLOSE: u8 = 3;
const CHUNK: usize = 16 * 1024;
// 16 chunks of 16 KiB: the per-stream buffer the relay protocol allows.
const STREAM_BUFFER: usize = 16;
const MAX_STREAMS: usize = 256;

#[derive(Default)]
struct Shared {
    exposed: HashMap<String, u16>,
    waiting: HashMap<String, oneshot::Sender<Result<String, String>>>,
    outgoing: Option<mpsc::Sender<Message>>,
}

pub struct Tunnel {
    domain: String,
    shared: Mutex<Shared>,
}

impl Tunnel {
    pub fn start(url: String, domain: String, identity: Arc<Identity>) -> (Arc<Self>, JoinHandle<()>) {
        let tunnel = Arc::new(Self { domain, shared: Mutex::default() });
        let task = tokio::spawn(run(Arc::downgrade(&tunnel), url, identity));
        (tunnel, task)
    }

    pub fn url(&self, id: &str) -> String {
        format!("https://{id}.{}", self.domain)
    }

    /// Publishes the local proxy on `port` as `https://<id>.<domain>`.
    pub async fn expose(&self, id: &str, port: u16) -> Result<String, String> {
        let offline = "연결 서버의 미리보기 중계에 연결할 수 없습니다. 잠시 뒤 다시 시도하세요.";
        let (sender, receiver) = oneshot::channel();
        let outgoing = {
            let mut shared = self.shared.lock().unwrap();
            shared.exposed.insert(id.to_owned(), port);
            shared.waiting.insert(id.to_owned(), sender);
            shared.outgoing.clone()
        };
        let sent = match outgoing {
            Some(outgoing) => outgoing.send(Message::text(json!({"t": "expose", "id": id}).to_string())).await.is_ok(),
            None => false,
        };
        let result = if sent {
            tokio::time::timeout(Duration::from_secs(8), receiver).await.ok().and_then(Result::ok).unwrap_or(Err(offline.into()))
        } else {
            Err(offline.into())
        };
        if result.is_err() {
            self.unexpose(id);
        }
        result
    }

    pub fn unexpose(&self, id: &str) {
        let outgoing = {
            let mut shared = self.shared.lock().unwrap();
            shared.waiting.remove(id);
            shared.exposed.remove(id).and(shared.outgoing.clone())
        };
        if let Some(outgoing) = outgoing {
            let _ = outgoing.try_send(Message::text(json!({"t": "unexpose", "id": id}).to_string()));
        }
    }
}

pub fn preview_id() -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    super::protocol::random_bytes::<26>()
        .iter()
        .map(|byte| ALPHABET[*byte as usize % ALPHABET.len()] as char)
        .collect()
}

async fn run(tunnel: std::sync::Weak<Tunnel>, url: String, identity: Arc<Identity>) {
    let mut backoff = Duration::from_secs(1);
    loop {
        if tunnel.strong_count() == 0 {
            return;
        }
        if let Err(error) = connect(&tunnel, &url, &identity).await {
            tracing::warn!(%error, "mobile preview tunnel");
        } else {
            backoff = Duration::from_secs(1);
        }
        if let Some(tunnel) = tunnel.upgrade() {
            let mut shared = tunnel.shared.lock().unwrap();
            shared.outgoing = None;
            for (_, waiting) in shared.waiting.drain() {
                let _ = waiting.send(Err("연결 서버의 미리보기 중계와 연결이 끊겼습니다.".into()));
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

fn frame(kind: u8, stream: u32, payload: &[u8]) -> Message {
    let mut bytes = BytesMut::with_capacity(5 + payload.len());
    bytes.put_u8(kind);
    bytes.put_u32(stream);
    bytes.put_slice(payload);
    Message::Binary(bytes.freeze())
}

async fn connect(tunnel: &std::sync::Weak<Tunnel>, url: &str, identity: &Identity) -> Result<(), String> {
    let (mut socket, _) = tokio::time::timeout(Duration::from_secs(10), tokio_tungstenite::connect_async(url))
        .await
        .map_err(|_| "timeout")?
        .map_err(|error| error.to_string())?;
    authenticate(&mut socket, identity, "flowdeck/relay/tunnel/v1").await?;
    let (mut sink, mut source) = socket.split();
    let (outgoing, mut queue) = mpsc::channel::<Message>(256);
    let exposed: Vec<String> = {
        let Some(tunnel) = tunnel.upgrade() else {
            return Ok(());
        };
        let mut shared = tunnel.shared.lock().unwrap();
        shared.outgoing = Some(outgoing.clone());
        shared.exposed.keys().cloned().collect()
    };
    for id in exposed {
        let _ = outgoing.send(Message::text(json!({"t": "expose", "id": id}).to_string())).await;
    }
    let writer = tokio::spawn(async move {
        while let Some(message) = queue.recv().await {
            if sink.send(message).await.is_err() {
                return;
            }
        }
    });
    let mut streams: HashMap<u32, mpsc::Sender<Bytes>> = HashMap::new();
    let mut ping = tokio::time::interval(Duration::from_secs(20));
    let result = loop {
        tokio::select! {
            message = source.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    let Ok(message) = serde_json::from_str::<Value>(&text) else { continue };
                    let Some(tunnel) = tunnel.upgrade() else { break Ok(()) };
                    let id = message["id"].as_str().unwrap_or_default();
                    let reply = match message["t"].as_str() {
                        Some("exposed") => Some(Ok(tunnel.url(id))),
                        Some("error") => Some(Err(message["message"].as_str().unwrap_or("미리보기를 중계할 수 없습니다.").to_owned())),
                        _ => None,
                    };
                    if let Some(reply) = reply
                        && let Some(waiting) = tunnel.shared.lock().unwrap().waiting.remove(id)
                    {
                        let _ = waiting.send(reply);
                    }
                }
                Some(Ok(Message::Binary(bytes))) => {
                    if bytes.len() < 5 {
                        continue;
                    }
                    let stream = u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
                    let payload = bytes.slice(5..);
                    match bytes[0] {
                        OPEN => {
                            let port = tunnel.upgrade().and_then(|tunnel| {
                                let id = std::str::from_utf8(&payload).ok()?;
                                tunnel.shared.lock().unwrap().exposed.get(id).copied()
                            });
                            match port.filter(|_| streams.len() < MAX_STREAMS) {
                                Some(port) => {
                                    let (sender, receiver) = mpsc::channel(STREAM_BUFFER);
                                    streams.insert(stream, sender);
                                    tokio::spawn(pipe(stream, port, receiver, outgoing.clone()));
                                }
                                None => {
                                    let _ = outgoing.send(frame(CLOSE, stream, &[])).await;
                                }
                            }
                        }
                        DATA => {
                            let full = streams.get(&stream).is_some_and(|sender| sender.try_send(payload).is_err());
                            if full {
                                streams.remove(&stream);
                                let _ = outgoing.send(frame(CLOSE, stream, &[])).await;
                            }
                        }
                        CLOSE => {
                            streams.remove(&stream);
                        }
                        _ => {}
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break Err("relay closed the tunnel".to_owned()),
                Some(Ok(_)) => {}
            },
            _ = ping.tick() => {
                if outgoing.send(Message::Ping(Default::default())).await.is_err() {
                    break Err("tunnel writer stopped".to_owned());
                }
            }
        }
    };
    writer.abort();
    result
}

async fn pipe(stream: u32, port: u16, mut incoming: mpsc::Receiver<Bytes>, outgoing: mpsc::Sender<Message>) {
    let Ok(Ok(socket)) = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(("127.0.0.1", port))).await else {
        let _ = outgoing.send(frame(CLOSE, stream, &[])).await;
        return;
    };
    let (mut reader, mut writer) = socket.into_split();
    let upstream = async {
        while let Some(bytes) = incoming.recv().await {
            if writer.write_all(&bytes).await.is_err() {
                break;
            }
        }
        let _ = writer.shutdown().await;
    };
    let downstream = async {
        let mut buffer = vec![0; CHUNK];
        loop {
            match reader.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    if outgoing.send(frame(DATA, stream, &buffer[..read])).await.is_err() {
                        return;
                    }
                }
            }
        }
    };
    tokio::select! {
        () = downstream => {}
        () = upstream => {}
    }
    let _ = outgoing.send(frame(CLOSE, stream, &[])).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_ids_are_26_lowercase_letters_or_digits() {
        let id = preview_id();
        assert_eq!(id.len(), 26);
        assert!(id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit()));
        assert_ne!(id, preview_id());
    }

    #[test]
    fn frames_carry_kind_and_stream() {
        let Message::Binary(bytes) = frame(DATA, 7, b"hi") else { panic!() };
        assert_eq!(&bytes[..], &[DATA, 0, 0, 0, 7, b'h', b'i']);
    }
}
