//! Keeps the Mac registered on the relay's signaling socket, reconnecting with backoff.

use super::{Inner, RelayState, protocol::transcript};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

const MAX_BACKOFF: Duration = Duration::from_secs(30);
const HANDSHAKE: Duration = Duration::from_secs(10);
const PING: Duration = Duration::from_secs(20);

pub async fn run(inner: Arc<Inner>, url: String) {
    let mut backoff = Duration::from_secs(1);
    loop {
        set_state(&inner, RelayState::Connecting);
        let result = connect(&inner, &url).await;
        inner.state.lock().unwrap().outgoing = None;
        match result {
            Ok(()) => backoff = Duration::from_secs(1),
            Err(message) => {
                tracing::warn!(%message, "mobile signaling");
                set_state(&inner, RelayState::Error { message });
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

fn set_state(inner: &Inner, relay: RelayState) {
    inner.state.lock().unwrap().relay = relay;
}

/// Registers with the relay by signing its challenge, as the signaling socket and the preview
/// tunnel both require.
pub async fn authenticate<S>(socket: &mut S, identity: &super::Identity, label: &str) -> Result<Value, String>
where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let refused = "연결 서버가 Mac 등록을 거절했습니다.";
    socket
        .send(Message::text(json!({"t": "mac-hello", "mac": identity.public()}).to_string()))
        .await
        .map_err(|_| refused)?;
    let challenge = next_json(socket).await.ok_or(refused)?;
    let nonce = challenge["nonce"].as_str().filter(|_| challenge["t"] == "challenge").ok_or(refused)?;
    let signature = identity.sign(&transcript(label, &[nonce]));
    socket
        .send(Message::text(json!({"t": "mac-auth", "sig": signature}).to_string()))
        .await
        .map_err(|_| refused)?;
    let ready = next_json(socket).await.ok_or(refused)?;
    if ready["t"] != "ready" || ready["macId"].as_str() != Some(identity.id()) {
        return Err(refused.into());
    }
    Ok(ready)
}

async fn next_json<S>(socket: &mut S) -> Option<Value>
where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let message = tokio::time::timeout(HANDSHAKE, async {
        loop {
            match socket.next().await? {
                Ok(Message::Text(text)) => return Some(text),
                Ok(Message::Ping(_) | Message::Pong(_)) => continue,
                _ => return None,
            }
        }
    })
    .await
    .ok()??;
    serde_json::from_str(&message).ok()
}

async fn connect(inner: &Arc<Inner>, url: &str) -> Result<(), String> {
    let (mut socket, _) = tokio::time::timeout(HANDSHAKE, tokio_tungstenite::connect_async(url))
        .await
        .map_err(|_| "연결 서버에 접속할 수 없습니다.")?
        .map_err(|_| "연결 서버에 접속할 수 없습니다.")?;
    authenticate(&mut socket, &inner.identity, "flowdeck/relay/mac/v1").await?;
    let (sender, mut outgoing) = mpsc::unbounded_channel();
    {
        let mut state = inner.state.lock().unwrap();
        state.outgoing = Some(sender);
        state.relay = RelayState::Online;
    }
    let mut ping = tokio::time::interval(PING);
    ping.tick().await;
    loop {
        tokio::select! {
            incoming = socket.next() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    if text.len() > 64 * 1024 {
                        continue;
                    }
                    if let Ok(message) = serde_json::from_str::<Value>(&text) {
                        if message["t"] == "error" {
                            tracing::warn!(code = %message["code"], "mobile signaling");
                        }
                        inner.handle_relay(message);
                    }
                }
                Some(Ok(Message::Close(_))) | None => return Err("연결 서버와의 연결이 끊겼습니다. 다시 연결합니다.".into()),
                Some(Err(_)) => return Err("연결 서버와의 연결이 끊겼습니다. 다시 연결합니다.".into()),
                Some(Ok(_)) => {}
            },
            Some(frame) = outgoing.recv() => {
                if socket.send(Message::text(frame)).await.is_err() {
                    return Err("연결 서버와의 연결이 끊겼습니다. 다시 연결합니다.".into());
                }
            }
            _ = ping.tick() => {
                if socket.send(Message::Ping(Default::default())).await.is_err() {
                    return Err("연결 서버와의 연결이 끊겼습니다. 다시 연결합니다.".into());
                }
            }
        }
    }
}
