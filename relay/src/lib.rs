pub mod config;
mod crypto;
mod limits;
mod preview;
mod signal;
mod tunnel;
mod turn;
mod web;
mod ws;

use std::{
    io,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use tokio::net::TcpListener;

pub use config::Config;
pub use signal::{MAC_LABEL, MAX_PHONES_PER_MAC};
pub use tunnel::TUNNEL_LABEL;
pub use turn::credential as turn_credential;
pub use ws::{CLOSE_REPLACED, MAX_MESSAGE};

const MAX_SOCKETS_PER_IP: usize = 32;

struct Shared {
    config: Arc<Config>,
    hub: Mutex<signal::Hub>,
    previews: Mutex<tunnel::Registry>,
    ips: Arc<limits::IpLimiter>,
}

fn next_conn_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Bound addresses of the enabled listeners.
#[derive(Debug, Clone, Copy)]
pub struct Relay {
    pub web: Option<SocketAddr>,
    pub signal: Option<SocketAddr>,
    pub preview: Option<SocketAddr>,
}

async fn bind(addr: Option<SocketAddr>) -> io::Result<Option<(TcpListener, SocketAddr)>> {
    let Some(addr) = addr else {
        return Ok(None);
    };
    let listener = TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    Ok(Some((listener, local)))
}

/// Binds every enabled listener and serves them on the current runtime.
pub async fn start(config: Config) -> io::Result<Relay> {
    let config = Arc::new(config);
    let web = bind(config.web).await?;
    let signal = bind(config.signal).await?;
    let preview = bind(config.preview).await?;
    let shared = Arc::new(Shared {
        config: Arc::clone(&config),
        hub: signal::Hub::new(),
        previews: Mutex::new(tunnel::Registry::default()),
        ips: limits::IpLimiter::new(MAX_SOCKETS_PER_IP),
    });
    let relay = Relay {
        web: web.as_ref().map(|(_, addr)| *addr),
        signal: signal.as_ref().map(|(_, addr)| *addr),
        preview: preview.as_ref().map(|(_, addr)| *addr),
    };
    if let Some((listener, _)) = web {
        tokio::spawn(web::serve(listener, Arc::clone(&config)));
    }
    if let Some((listener, _)) = signal {
        tokio::spawn(ws::serve(listener, Arc::clone(&shared)));
    }
    if let Some((listener, _)) = preview {
        tokio::spawn(preview::serve(listener, shared));
    }
    Ok(relay)
}
