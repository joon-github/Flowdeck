//! Lets the paired phone open web servers running on the Mac, such as a frontend dev
//! server. Each preview is a local proxy served privately over Tailscale on its own
//! HTTPS port, so the app keeps its absolute paths and its HMR websocket.

use super::{
    access::{Access, Caller},
    rtc::tunnel::{self, Tunnel},
    tailscale,
};
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::{
    HeaderMap, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header::{self, HeaderValue},
    server::conn::http1,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Serialize;
use std::{
    collections::HashMap,
    convert::Infallible,
    ffi::OsString,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::Child,
    task::{JoinHandle, JoinSet},
    time::timeout,
};
use uuid::Uuid;

#[cfg(test)]
mod tests;

pub const COOKIE: &str = "flowdeck_preview";
pub const ENTER_PATH: &str = "/__flowdeck/enter";
const MAX_OPEN: usize = 4;
const MAX_SERVERS: usize = 24;
const CODE_TTL: Duration = Duration::from_secs(120);
const PROBE_TIMEOUT: Duration = Duration::from_millis(600);
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CONNECTIONS: usize = 256;
const MAX_CODES: usize = 32;
const STOP_WAIT: Duration = Duration::from_secs(3);

/// A web server listening on the Mac's loopback interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listening {
    pub port: u16,
    pub address: IpAddr,
    pub pid: u32,
    pub command: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerView {
    pub port: u16,
    /// The project or folder the server runs in, never its full path.
    pub name: String,
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Signs the phone in to the preview; single use and short-lived.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// Relayed previews only: what the phone hands the entry tab by `postMessage`, never in a URL,
    /// so the link alone does not admit another browser.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

struct Code {
    port: u16,
    issued: Instant,
    secret: Option<String>,
}

struct Open {
    url: String,
    address: IpAddr,
    command: String,
    name: String,
    _serve: Option<Child>,
    relay: Option<(Arc<Tunnel>, String)>,
    proxy: JoinHandle<()>,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.proxy.abort();
        if let Some((tunnel, id)) = &self.relay {
            tunnel.unexpose(id);
        }
    }
}

pub struct Previews {
    path: OsString,
    access: Arc<Mutex<Access>>,
    /// Ports of Flowdeck's own servers, which are never offered as previews.
    own: Mutex<Vec<u16>>,
    open: Mutex<HashMap<u16, Open>>,
    codes: Mutex<HashMap<String, Code>>,
    opening: tokio::sync::Mutex<()>,
    /// While set, previews are published through the relay for WebRTC phones instead of Tailscale.
    relay: Mutex<Option<Arc<Tunnel>>>,
}

impl Previews {
    pub fn new(path: OsString, access: Arc<Mutex<Access>>, companion_port: u16) -> Self {
        Self {
            path,
            access,
            own: Mutex::new(vec![companion_port]),
            open: Mutex::default(),
            codes: Mutex::default(),
            opening: tokio::sync::Mutex::new(()),
            relay: Mutex::default(),
        }
    }

    pub fn set_relay(&self, relay: Option<Arc<Tunnel>>) {
        let mut current = self.relay.lock().unwrap();
        let changed = match (&*current, &relay) {
            (Some(old), Some(new)) => !Arc::ptr_eq(old, new),
            (None, None) => false,
            _ => true,
        };
        *current = relay;
        drop(current);
        if changed {
            self.close_all();
        }
    }

    #[cfg(test)]
    pub fn relay_for_test(&self) -> Option<Arc<Tunnel>> {
        self.relay.lock().unwrap().clone()
    }

    fn relayed(&self) -> bool {
        self.relay.lock().unwrap().is_some()
    }

    /// Tailscale browsers use Tailscale previews; WebRTC phones need the relay's preview tunnel.
    pub fn serves(&self, caller: &Caller) -> bool {
        match caller {
            Caller::Web { .. } => caller.secure() && !self.relayed(),
            Caller::Device { .. } => self.relayed(),
        }
    }

    pub fn allowed(&self) -> bool {
        self.access.lock().unwrap().preview()
    }

    pub fn close_all(&self) {
        self.open.lock().unwrap().clear();
        self.codes.lock().unwrap().clear();
    }

    pub fn close(&self, port: u16) {
        self.open.lock().unwrap().remove(&port);
        self.codes.lock().unwrap().retain(|_, code| code.port != port);
    }

    /// The servers the phone may open, with the ones already open first.
    pub async fn list(self: &Arc<Self>, name_of: impl Fn(Option<&PathBuf>) -> Option<String>) -> Vec<ServerView> {
        let own = self.own.lock().unwrap().clone();
        let found = tokio::task::spawn_blocking(move || {
            let listening = listening(&own);
            let folders = folders(&listening.iter().map(|server| server.pid).collect::<Vec<_>>());
            (listening, folders)
        })
        .await
        .unwrap_or_default();
        let (listening, folders) = found;
        let mut probes = JoinSet::new();
        for server in listening {
            probes.spawn(async move { responds(server.address, server.port).await.then_some(server) });
        }
        let mut servers = Vec::new();
        while let Some(result) = probes.join_next().await {
            if let Ok(Some(server)) = result {
                servers.push(server);
            }
        }
        servers.sort_by_key(|server| server.port);
        let open = self.open.lock().unwrap();
        let mut views: Vec<ServerView> = open
            .iter()
            .map(|(port, preview)| {
                let (entry, secret) = self.entry(*port, &preview.url, preview.relay.is_some());
                ServerView {
                    port: *port,
                    name: preview.name.clone(),
                    command: preview.command.clone(),
                    url: Some(preview.url.clone()),
                    entry: Some(entry),
                    secret,
                }
            })
            .collect();
        views.sort_by_key(|view| view.port);
        views.extend(
            servers
                .into_iter()
                .filter(|server| !open.contains_key(&server.port))
                .take(MAX_SERVERS)
                .map(|server| ServerView {
                    port: server.port,
                    name: name_of(folders.get(&server.pid))
                        .unwrap_or_else(|| format!("localhost:{}", server.port)),
                    command: server.command,
                    url: None,
                    entry: None,
                    secret: None,
                }),
        );
        views
    }

    // Codes stay valid for their whole lifetime even after the list issues newer ones:
    // the phone may still be opening the window for an earlier link.
    fn entry(&self, port: u16, url: &str, relayed: bool) -> (String, Option<String>) {
        let code = Uuid::new_v4().simple().to_string();
        let secret = relayed.then(|| super::rtc::protocol::b64u(&super::rtc::protocol::random_bytes::<32>()));
        let mut codes = self.codes.lock().unwrap();
        let now = Instant::now();
        codes.retain(|_, code| now.duration_since(code.issued) < CODE_TTL);
        while codes.len() >= MAX_CODES {
            let oldest = codes.iter().min_by_key(|(_, code)| code.issued).map(|(code, _)| code.clone());
            codes.remove(&oldest.expect("codes is not empty"));
        }
        codes.insert(code.clone(), Code { port, issued: now, secret: secret.clone() });
        (format!("{url}{ENTER_PATH}?code={code}"), secret)
    }

    /// A relayed code also needs the secret the phone passed to the entry tab.
    fn redeem(&self, port: u16, code: &str, secret: Option<&str>) -> bool {
        let mut codes = self.codes.lock().unwrap();
        let valid = codes.get(code).is_some_and(|known| {
            known.port == port
                && known.issued.elapsed() < CODE_TTL
                && match (&known.secret, secret) {
                    (None, _) => true,
                    (Some(expected), Some(given)) => super::rtc::protocol::same(expected, given),
                    (Some(_), None) => false,
                }
        });
        if valid {
            codes.remove(code);
        }
        valid
    }

    /// Starts the proxy and its private route, or returns the one already running.
    pub async fn open(self: &Arc<Self>, port: u16, name: String) -> Result<ServerView, String> {
        let _opening = self.opening.lock().await;
        if !self.allowed() {
            return Err("Mac에서 휴대폰 미리보기를 허용하세요.".into());
        }
        if let Some(preview) = self.open.lock().unwrap().get(&port) {
            let (entry, secret) = self.entry(port, &preview.url, preview.relay.is_some());
            return Ok(ServerView {
                port,
                name: preview.name.clone(),
                command: preview.command.clone(),
                url: Some(preview.url.clone()),
                entry: Some(entry),
                secret,
            });
        }
        if self.open.lock().unwrap().len() >= MAX_OPEN {
            return Err(format!("미리보기는 {MAX_OPEN}개까지 열 수 있습니다. 쓰지 않는 미리보기를 닫으세요."));
        }
        let own = self.own.lock().unwrap().clone();
        let server = tokio::task::spawn_blocking(move || listening(&own))
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|server| server.port == port)
            .ok_or("이 포트에서 실행 중인 서버를 찾을 수 없습니다. 목록을 새로고침하세요.")?;
        if !responds(server.address, port).await {
            return Err("이 포트의 서버가 웹 요청에 응답하지 않습니다.".into());
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|error| format!("미리보기를 시작할 수 없습니다. {error}"))?;
        let proxy_port = listener.local_addr().map_err(|error| error.to_string())?.port();
        let relay = self.relay.lock().unwrap().clone();
        let (url, serve, relay) = match relay {
            Some(tunnel) => {
                let id = tunnel::preview_id();
                let url = tunnel.expose(&id, proxy_port).await?;
                self.own.lock().unwrap().push(proxy_port);
                (url, None, Some((tunnel, id)))
            }
            None => {
                let tailnet = tailscale::tailnet(self.path.clone()).await?;
                let candidates = port
                    .checked_add(10_000)
                    .into_iter()
                    .chain(18_000..18_100)
                    .filter(|candidate| !self.own.lock().unwrap().contains(candidate));
                let (public, serve) =
                    tailscale::expose(&tailnet, candidates, &format!("http://127.0.0.1:{proxy_port}")).await?;
                self.own.lock().unwrap().extend([proxy_port, public]);
                (format!("https://{}:{public}", tailnet.host), Some(serve), None)
            }
        };
        let proxy = tokio::spawn(proxy(listener, Arc::downgrade(self), port, server.address));
        let preview = Open {
            url: url.clone(),
            address: server.address,
            command: server.command.clone(),
            name: name.clone(),
            _serve: serve,
            relay,
            proxy,
        };
        let (entry, secret) = self.entry(port, &url, preview.relay.is_some());
        self.open.lock().unwrap().insert(port, preview);
        Ok(ServerView { port, name, command: server.command, url: Some(url), entry: Some(entry), secret })
    }

    /// Ends the web server the phone's list shows on `port`, closing its preview. Only the
    /// current user's HTTP servers other than Flowdeck qualify, and they get SIGTERM so they
    /// can clean up. Returns whether the port was released before the wait ran out.
    pub async fn stop(self: &Arc<Self>, port: u16) -> Result<bool, String> {
        if !self.allowed() {
            return Err("Mac에서 휴대폰 미리보기를 허용하세요.".into());
        }
        let own = self.own.lock().unwrap().clone();
        let server = tokio::task::spawn_blocking(move || listening(&own))
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|server| server.port == port)
            .ok_or("이 포트에서 실행 중인 서버를 찾을 수 없습니다. 목록을 새로고침하세요.")?;
        if server.pid == std::process::id() {
            return Err("Flowdeck이 사용하는 포트는 종료할 수 없습니다.".into());
        }
        if !responds(server.address, port).await {
            return Err("웹 요청에 응답하는 서버만 종료할 수 있습니다.".into());
        }
        terminate(server.pid)?;
        self.close(port);
        let deadline = Instant::now() + STOP_WAIT;
        while Instant::now() < deadline {
            if TcpStream::connect(SocketAddr::new(server.address, port)).await.is_err() {
                return Ok(true);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(false)
    }

    fn target(&self, port: u16) -> Option<IpAddr> {
        self.open.lock().unwrap().get(&port).map(|preview| preview.address)
    }
}

/// Parses `lsof -F pcn` output for TCP listeners reachable through loopback.
fn parse_listeners(output: &str, own: &[u16]) -> Vec<Listening> {
    let mut found: Vec<Listening> = Vec::new();
    let (mut pid, mut command) = (0, String::new());
    for line in output.lines() {
        let (kind, value) = line.split_at(line.len().min(1));
        match kind {
            "p" => pid = value.parse().unwrap_or(0),
            "c" => command = value.chars().take(40).collect(),
            "n" => {
                let Some((host, port)) = value.rsplit_once(':') else { continue };
                let Ok(port) = port.parse::<u16>() else { continue };
                let address = match host.trim_start_matches('[').trim_end_matches(']') {
                    "*" | "127.0.0.1" | "localhost" | "0.0.0.0" => IpAddr::V4(Ipv4Addr::LOCALHOST),
                    "::1" | "::" => IpAddr::V6(Ipv6Addr::LOCALHOST),
                    _ => continue,
                };
                if port < 1024 || pid == 0 || own.contains(&port) {
                    continue;
                }
                match found.iter_mut().find(|server| server.port == port) {
                    // IPv4 loopback is the most widely reachable address for the proxy.
                    Some(server) if address.is_ipv4() => server.address = address,
                    Some(_) => {}
                    None => found.push(Listening { port, address, pid, command: command.clone() }),
                }
            }
            _ => {}
        }
    }
    found
}

fn lsof(args: &[&str]) -> String {
    std::process::Command::new("/usr/sbin/lsof")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default()
}

fn terminate(pid: u32) -> Result<(), String> {
    let pid = libc::pid_t::try_from(pid).ok().filter(|pid| *pid > 1).ok_or("서버 프로세스를 확인할 수 없습니다.")?;
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        return Err("서버를 종료할 수 없습니다.".into());
    }
    Ok(())
}

/// Only the current user's servers are listed.
fn listening(own: &[u16]) -> Vec<Listening> {
    let user = unsafe { libc::getuid() }.to_string();
    parse_listeners(&lsof(&["-nP", "-iTCP", "-sTCP:LISTEN", "-a", "-u", &user, "-F", "pcn"]), own)
}

fn folders(pids: &[u32]) -> HashMap<u32, PathBuf> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let list = pids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    let mut folders = HashMap::new();
    let mut pid = 0;
    for line in lsof(&["-a", "-p", &list, "-d", "cwd", "-F", "pn"]).lines() {
        if let Some(value) = line.strip_prefix('p') {
            pid = value.parse().unwrap_or(0);
        } else if let Some(path) = line.strip_prefix('n') {
            folders.insert(pid, PathBuf::from(path));
        }
    }
    folders
}

/// Database and other non-HTTP listeners are left out of the list.
async fn responds(address: IpAddr, port: u16) -> bool {
    let probe = async {
        let mut stream = TcpStream::connect(SocketAddr::new(address, port)).await.ok()?;
        stream
            .write_all(format!("HEAD / HTTP/1.0\r\nHost: localhost:{port}\r\n\r\n").as_bytes())
            .await
            .ok()?;
        let mut start = [0; 5];
        stream.read_exact(&mut start).await.ok()?;
        (&start == b"HTTP/").then_some(())
    };
    timeout(PROBE_TIMEOUT, probe).await.ok().flatten().is_some()
}

type ProxyBody = BoxBody<Bytes, hyper::Error>;

fn page(status: StatusCode, message: &str) -> Response<ProxyBody> {
    let html = format!(
        "<!doctype html><html lang=ko><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\">\
         <meta name=color-scheme content=\"dark light\"><title>Flowdeck 미리보기</title>\
         <body style=\"margin:0;min-height:100vh;display:grid;place-items:center;background:#11171c;color:#e1e9ed;\
         font:16px/1.6 -apple-system,BlinkMacSystemFont,'Apple SD Gothic Neo',sans-serif\">\
         <main style=\"max-width:420px;padding:28px;border:1px solid #2b3942;border-radius:14px;margin:24px\">\
         <p style=\"margin:0 0 6px;color:#79e5d0;font-size:13px;font-weight:700\">Flowdeck 미리보기 · {}</p>\
         <h1 style=\"margin:0 0 10px;font-size:19px\">{message}</h1>\
         <p style=\"margin:0;color:#9aaeb8;font-size:14px\">휴대폰의 Flowdeck 앱에서 <b>미리보기</b> 탭을 열고 <b>열기</b>를 다시 누르세요.</p>\
         </main>",
        status.as_u16()
    );
    let mut response = Response::new(Full::new(Bytes::from(html)).map_err(|never| match never {}).boxed());
    *response.status_mut() = status;
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(key, value)| (key == COOKIE).then_some(value))
}

fn login(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all("tailscale-user-login").iter();
    let value = values.next()?;
    values.next().is_none().then(|| value.to_str().ok()).flatten()
}

/// Drops what belongs to Flowdeck and Tailscale before the request reaches the app,
/// and addresses it as `localhost` so dev servers that check the host accept it.
fn forward_headers(headers: &mut HeaderMap, port: u16) {
    let kept: Vec<String> = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .map(str::trim)
        .filter(|pair| !pair.is_empty() && pair.split_once('=').is_none_or(|(key, _)| key != COOKIE))
        .map(str::to_owned)
        .collect();
    headers.remove(header::COOKIE);
    if !kept.is_empty()
        && let Ok(value) = HeaderValue::from_str(&kept.join("; "))
    {
        headers.insert(header::COOKIE, value);
    }
    let names: Vec<_> = headers
        .keys()
        .filter(|name| name.as_str().starts_with("tailscale-"))
        .cloned()
        .collect();
    for name in names {
        headers.remove(name);
    }
    // The app sees the phone as a visit to its local address, so a request from the preview's own
    // page names that address as its origin. Dev servers such as Next.js refuse their HMR socket
    // and server actions to any other origin, which leaves the page blank. Other origins pass as is.
    let local = format!("http://localhost:{port}");
    let preview = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .map(|host| format!("https://{host}"));
    if let Some(preview) = preview {
        if headers.get(header::ORIGIN).is_some_and(|origin| origin.as_bytes() == preview.as_bytes()) {
            headers.insert(header::ORIGIN, HeaderValue::from_str(&local).expect("valid origin"));
        }
        let referer = headers
            .get(header::REFERER)
            .and_then(|referer| referer.to_str().ok())
            .and_then(|referer| referer.strip_prefix(preview.as_str()))
            .filter(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']))
            .and_then(|rest| HeaderValue::from_str(&format!("{local}{rest}")).ok());
        if let Some(referer) = referer {
            headers.insert(header::REFERER, referer);
        }
    }
    let local_host = HeaderValue::from_str(&format!("localhost:{port}")).expect("valid host");
    headers.insert(header::HOST, local_host.clone());
    // Next.js checks X-Forwarded-Host before Host when validating a Server Action's origin.
    headers.insert("x-forwarded-host", local_host);
}

/// The page the phone asked to land on; only paths of the previewed app, never another site.
fn landing_path(path: &str) -> bool {
    path.len() <= 2048
        && path.starts_with('/')
        && !path.starts_with("//")
        && path.bytes().all(|byte| byte.is_ascii_graphic() && byte != b'\\')
}

/// Redirects the app makes to its own local address are kept on the preview.
fn rewrite_location(headers: &mut HeaderMap, port: u16) {
    let Some(location) = headers.get(header::LOCATION).and_then(|value| value.to_str().ok()) else {
        return;
    };
    for local in [format!("http://localhost:{port}"), format!("http://127.0.0.1:{port}")] {
        if let Some(rest) = location.strip_prefix(&local) {
            let path = if rest.is_empty() { "/" } else { rest };
            if let Ok(value) = HeaderValue::from_str(path) {
                headers.insert(header::LOCATION, value);
            }
            return;
        }
    }
}

async fn proxy(listener: TcpListener, previews: std::sync::Weak<Previews>, port: u16, address: IpAddr) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = connections.join_next(), if !connections.is_empty() => {}
            incoming = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                let Ok((socket, peer)) = incoming else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                if !peer.ip().is_loopback() {
                    continue;
                }
                let previews = previews.clone();
                connections.spawn(async move {
                    let service = hyper::service::service_fn(move |request| {
                        let previews = previews.clone();
                        async move { Ok::<_, Infallible>(handle(request, previews, port, address).await) }
                    });
                    let _ = http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(60))
                        .serve_connection(TokioIo::new(socket), service)
                        .with_upgrades()
                        .await;
                });
            }
        }
    }
}

const ENTER_SCRIPT: &str = "/__flowdeck/enter.js";

fn set_cookie(response: &mut Response<ProxyBody>, token: &str) {
    let value = format!("{COOKIE}={token}; Path=/; Max-Age=604800; HttpOnly; Secure; SameSite=Lax");
    if let Ok(value) = HeaderValue::from_str(&value) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

fn with_policy(mut response: Response<ProxyBody>, policy: &'static str) -> Response<ProxyBody> {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(policy));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    response
}

/// Waits for the Flowdeck tab that opened it to hand over the entry secret; a copied link opened
/// anywhere else has no such tab and stops here.
fn entry_page(web: &str, code: &str, next: &str) -> Response<ProxyBody> {
    let html = format!(
        "<!doctype html><html lang=ko data-web=\"{}\" data-code=\"{}\" data-next=\"{}\"><meta charset=utf-8>\
         <meta name=viewport content=\"width=device-width,initial-scale=1\"><meta name=color-scheme content=\"dark light\">\
         <title>Flowdeck 미리보기</title><body style=\"margin:0;min-height:100vh;display:grid;place-items:center;\
         font:16px/1.6 -apple-system,BlinkMacSystemFont,'Apple SD Gothic Neo',sans-serif\">\
         <p id=status style=\"max-width:420px;padding:28px\">미리보기를 여는 중입니다…</p>\
         <script src=\"{ENTER_SCRIPT}\"></script>",
        escape(web),
        escape(code),
        escape(next)
    );
    let mut response = Response::new(Full::new(Bytes::from(html)).map_err(|never| match never {}).boxed());
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    with_policy(response, "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'")
}

fn script() -> Response<ProxyBody> {
    const SCRIPT: &str = r#"(() => {
  'use strict'
  const { web, code, next } = document.documentElement.dataset
  const status = document.getElementById('status')
  const opener = window.opener
  if (!opener) {
    status.textContent = 'Flowdeck 앱의 미리보기에서 다시 여세요.'
    return
  }
  const timer = setTimeout(() => { status.textContent = '미리보기 링크가 만료되었습니다. Flowdeck 앱의 미리보기에서 다시 여세요.' }, 30000)
  window.addEventListener('message', async (event) => {
    if (event.origin !== web || event.source !== opener || event.data?.type !== 'flowdeck-preview-secret') return
    clearTimeout(timer)
    const response = await fetch('/__flowdeck/enter', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ code, secret: String(event.data.secret), next }),
    }).catch(() => null)
    const data = await response?.json().catch(() => null)
    if (!response?.ok || typeof data?.next !== 'string') {
      status.textContent = data?.error || '미리보기 링크가 만료되었습니다. Flowdeck 앱의 미리보기에서 다시 여세요.'
      return
    }
    window.opener = null
    location.replace(data.next)
  })
  opener.postMessage({ type: 'flowdeck-preview-ready' }, web)
})()
"#;
    let mut response = Response::new(Full::new(Bytes::from_static(SCRIPT.as_bytes())).map_err(|never| match never {}).boxed());
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/javascript; charset=utf-8"));
    with_policy(response, "default-src 'none'")
}

fn json_reply(status: StatusCode, body: serde_json::Value) -> Response<ProxyBody> {
    let mut response = Response::new(Full::new(Bytes::from(body.to_string())).map_err(|never| match never {}).boxed());
    *response.status_mut() = status;
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    with_policy(response, "default-src 'none'")
}

async fn enter(request: Request<Incoming>, previews: &Previews, port: u16) -> Response<ProxyBody> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Entry {
        code: String,
        secret: String,
        next: Option<String>,
    }
    let expired = || json_reply(StatusCode::FORBIDDEN, serde_json::json!({"error": "미리보기 링크가 만료되었습니다. Flowdeck 앱의 미리보기에서 다시 여세요."}));
    let json = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if !json {
        return expired();
    }
    let body = timeout(Duration::from_secs(5), http_body_util::Limited::new(request.into_body(), 4096).collect()).await;
    let Some(entry) = body
        .ok()
        .and_then(Result::ok)
        .and_then(|body| serde_json::from_slice::<Entry>(&body.to_bytes()).ok())
    else {
        return expired();
    };
    let next = entry.next.filter(|next| landing_path(next)).unwrap_or_else(|| "/".into());
    let token = {
        let mut access = previews.access.lock().unwrap();
        if !previews.redeem(port, &entry.code, Some(&entry.secret)) {
            return expired();
        }
        access.issue_preview_cookie()
    };
    let Some(token) = token else {
        return expired();
    };
    let mut response = json_reply(StatusCode::OK, serde_json::json!({"next": next}));
    set_cookie(&mut response, &token);
    response
}

async fn handle(
    mut request: Request<Incoming>,
    previews: std::sync::Weak<Previews>,
    port: u16,
    address: IpAddr,
) -> Response<ProxyBody> {
    let Some(previews) = previews.upgrade() else {
        return page(StatusCode::GONE, "이 미리보기는 닫혔습니다.");
    };
    if previews.target(port).is_none() {
        return page(StatusCode::GONE, "이 미리보기는 닫혔습니다.");
    }
    let headers = request.headers();
    // Relayed previews have no Tailscale login; the single-use entry code and cookie admit the phone.
    let relayed = previews.open.lock().unwrap().get(&port).is_some_and(|preview| preview.relay.is_some());
    let identified = |access: &Access| relayed || access.preview_login(login(headers));
    let admitted = |access: &Access| identified(access) && access.preview_cookie(cookie(headers));
    if relayed && request.uri().path() == ENTER_SCRIPT && request.method() == hyper::Method::GET {
        return script();
    }
    if relayed && request.uri().path() == ENTER_PATH && request.method() == hyper::Method::POST {
        return enter(request, &previews, port).await;
    }
    if request.uri().path() == ENTER_PATH {
        let mut url = tauri::Url::parse("http://localhost/").expect("localhost URL");
        url.set_query(request.uri().query());
        let field = |name: &str| url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned());
        let code = field("code").unwrap_or_default();
        let next = field("next").and_then(|next| landing_path(&next).then_some(next));
        let code = code.as_str();
        let issued = {
            let mut access = previews.access.lock().unwrap();
            if admitted(&access) {
                Some(None)
            } else if relayed {
                let web = access.web().map(str::to_owned);
                drop(access);
                return match web {
                    Some(web) => entry_page(&web, code, next.as_deref().unwrap_or("/")),
                    None => page(StatusCode::FORBIDDEN, "미리보기 링크가 만료되었습니다."),
                };
            } else if identified(&access) && previews.redeem(port, code, None) {
                access.issue_preview_cookie().map(Some)
            } else {
                None
            }
        };
        let Some(issued) = issued else {
            return page(StatusCode::FORBIDDEN, "미리보기 링크가 만료되었습니다.");
        };
        let mut response = Response::new(Full::new(Bytes::new()).map_err(|never| match never {}).boxed());
        *response.status_mut() = StatusCode::SEE_OTHER;
        let location = next
            .and_then(|next| HeaderValue::from_str(&next).ok())
            .unwrap_or(HeaderValue::from_static("/"));
        response.headers_mut().insert(header::LOCATION, location);
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if let Some(token) = issued {
            set_cookie(&mut response, &token);
        }
        return response;
    }
    if !admitted(&previews.access.lock().unwrap()) {
        return page(StatusCode::FORBIDDEN, "이 브라우저는 아직 미리보기에 로그인하지 않았습니다.");
    }
    drop(previews);
    forward_headers(request.headers_mut(), port);
    let upgrade = request.headers().contains_key(header::UPGRADE);
    let client_upgrade = upgrade.then(|| hyper::upgrade::on(&mut request));
    let Ok(Ok(stream)) = timeout(UPSTREAM_TIMEOUT, TcpStream::connect(SocketAddr::new(address, port))).await else {
        return page(StatusCode::BAD_GATEWAY, "개발 서버에 연결할 수 없습니다. Mac에서 서버가 실행 중인지 확인하세요.");
    };
    let Ok((mut sender, connection)) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await else {
        return page(StatusCode::BAD_GATEWAY, "개발 서버와 연결하지 못했습니다.");
    };
    tokio::spawn(connection.with_upgrades());
    let mut response = match sender.send_request(request).await {
        Ok(response) => response,
        Err(_) => return page(StatusCode::BAD_GATEWAY, "개발 서버가 응답하지 않습니다."),
    };
    if let Some(client_upgrade) = client_upgrade
        && response.status() == StatusCode::SWITCHING_PROTOCOLS
    {
        let server_upgrade = hyper::upgrade::on(&mut response);
        tokio::spawn(async move {
            if let (Ok(client), Ok(server)) = (client_upgrade.await, server_upgrade.await) {
                let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(client), &mut TokioIo::new(server)).await;
            }
        });
    }
    rewrite_location(response.headers_mut(), port);
    response.map(BodyExt::boxed)
}
