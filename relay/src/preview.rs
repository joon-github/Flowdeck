use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tracing::info;

use crate::{
    Shared,
    crypto::short,
    tunnel::{
        MAX_DATA, Route, STATUS_TUNNEL_DOWN, STATUS_UNKNOWN, StreamHandle, Tunnel, is_preview_id,
    },
};

const MAX_HEAD: usize = 16 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn serve(listener: TcpListener, shared: Arc<Shared>) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        tokio::spawn(handle(stream, Arc::clone(&shared)));
    }
}

enum Head {
    Complete(Vec<u8>),
    TooLarge,
}

async fn read_head(stream: &mut TcpStream) -> Option<Head> {
    let mut head = Vec::with_capacity(2048);
    let mut chunk = [0; 4096];
    loop {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        let scan_from = head.len().saturating_sub(3);
        head.extend_from_slice(&chunk[..n]);
        if head[scan_from..].windows(4).any(|w| w == b"\r\n\r\n") {
            return Some(Head::Complete(head));
        }
        if head.len() >= MAX_HEAD {
            return Some(Head::TooLarge);
        }
    }
}

fn host(head: &[u8]) -> Option<String> {
    let end = head.windows(4).position(|w| w == b"\r\n\r\n")?;
    let text = std::str::from_utf8(&head[..end]).ok()?;
    let value = text.split("\r\n").skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("host")
            .then_some(value.trim())
    })?;
    let name = value.split(':').next()?.trim_end_matches('.');
    Some(name.to_ascii_lowercase())
}

pub fn preview_id<'a>(host: &'a str, domain: &str) -> Option<&'a str> {
    let id = host.strip_suffix(domain)?.strip_suffix('.')?;
    is_preview_id(id).then_some(id)
}

async fn respond(mut stream: TcpStream, status: u16) {
    let reason = match status {
        404 => "Not Found",
        410 => "Gone",
        431 => "Request Header Fields Too Large",
        _ => "Bad Gateway",
    };
    let body = format!("{status} {reason}\n");
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

async fn handle(mut stream: TcpStream, shared: Arc<Shared>) {
    let Some(domain) = shared.config.preview_domain.as_deref() else {
        return;
    };
    let head = match timeout(HEAD_TIMEOUT, read_head(&mut stream)).await {
        Ok(Some(Head::Complete(head))) => head,
        Ok(Some(Head::TooLarge)) => return respond(stream, 431).await,
        _ => return,
    };
    let host = host(&head);
    let Some(id) = host.as_deref().and_then(|host| preview_id(host, domain)) else {
        return respond(stream, STATUS_UNKNOWN).await;
    };
    let route = shared.previews.lock().expect("preview lock").route(id);
    let tunnel = match route {
        Route::Open(tunnel) => tunnel,
        Route::Status(status) => return respond(stream, status).await,
    };
    let Some(handle) = tunnel.open(id).await else {
        return respond(stream, STATUS_TUNNEL_DOWN).await;
    };
    info!(
        role = "preview",
        result = "open",
        mac = short(tunnel.mac_id())
    );
    pipe(&tunnel, handle, stream, &head).await;
}

async fn pipe(tunnel: &Tunnel, mut handle: StreamHandle, stream: TcpStream, head: &[u8]) {
    let id = handle.id;
    let (mut read, mut write) = stream.into_split();
    if tunnel.send_data(id, head).await {
        let mut buffer = vec![0; MAX_DATA];
        loop {
            tokio::select! {
                read = read.read(&mut buffer) => match read {
                    Ok(n) if n > 0 => if !tunnel.send_data(id, &buffer[..n]).await { break },
                    _ => {
                        tunnel.close_stream(id).await;
                        break;
                    }
                },
                chunk = handle.rx.recv() => match chunk {
                    Some(chunk) => {
                        let len = chunk.len();
                        if write.write_all(&chunk).await.is_err() {
                            tunnel.close_stream(id).await;
                            break;
                        }
                        handle.buffered.fetch_sub(len, Ordering::AcqRel);
                    }
                    None => break,
                },
            }
        }
    } else {
        tunnel.close_stream(id).await;
    }
    let _ = write.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_host_without_port() {
        let head =
            b"GET / HTTP/1.1\r\nhOsT: ABCDEFGHIJKLMNOPQRSTUVWXYZ.Preview.example.com:443\r\n\r\n";
        let host = host(head).unwrap();
        assert_eq!(host, "abcdefghijklmnopqrstuvwxyz.preview.example.com");
        assert_eq!(
            preview_id(&host, "preview.example.com"),
            Some("abcdefghijklmnopqrstuvwxyz")
        );
    }

    #[test]
    fn rejects_foreign_or_malformed_hosts() {
        let domain = "preview.example.com";
        assert_eq!(preview_id("preview.example.com", domain), None);
        assert_eq!(preview_id("short.preview.example.com", domain), None);
        assert_eq!(
            preview_id("abcdefghijklmnopqrstuvwxyzevil.example.com", domain),
            None
        );
        assert_eq!(
            preview_id("a.abcdefghijklmnopqrstuvwxyz.preview.example.com", domain),
            None
        );
        assert_eq!(
            preview_id("abcdefghijklmnopqrstuvwxy_.preview.example.com", domain),
            None
        );
    }
}
