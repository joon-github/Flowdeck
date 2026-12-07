use super::access::{Access, https_origin};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::Url;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::{Instant, interval, timeout},
};

const PORTS: [u16; 3] = [8443, 9443, 10443];
const COMMAND_TIMEOUT: Duration = Duration::from_secs(4);
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);
const LOST_ROUTE: &str = "Tailscale 연결이 끊겼습니다. 다시 연결하세요.";

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(super) enum Network {
    Connecting,
    Approval {
        #[serde(skip_serializing)]
        url: String,
    },
    Connected,
    Manual,
    Error {
        message: &'static str,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NodeStatus {
    backend_state: String,
    #[serde(rename = "Self")]
    node: Option<Node>,
}

#[derive(Deserialize)]
struct Node {
    #[serde(rename = "DNSName")]
    dns_name: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Config {
    #[serde(rename = "TCP")]
    tcp: HashMap<u16, Listener>,
    #[serde(rename = "Web")]
    web: HashMap<String, WebConfig>,
    #[serde(rename = "AllowFunnel")]
    funnel: HashMap<String, bool>,
    #[serde(rename = "Foreground")]
    foreground: HashMap<String, Config>,
}

#[derive(Deserialize)]
struct Listener {
    #[serde(default, rename = "HTTPS")]
    https: bool,
}

#[derive(Deserialize)]
struct WebConfig {
    #[serde(rename = "Handlers")]
    handlers: HashMap<String, Handler>,
}

#[derive(Deserialize)]
struct Handler {
    #[serde(rename = "Proxy")]
    proxy: Option<String>,
}

impl Config {
    fn scopes(&self) -> impl Iterator<Item = &Self> {
        std::iter::once(self).chain(self.foreground.values())
    }

    fn has_private_route(&self, host: &str, port: u16, target: &str) -> bool {
        let key = format!("{host}:{port}");
        let mut serving = self.scopes().filter(|scope| scope.tcp.contains_key(&port));
        if self
            .scopes()
            .any(|scope| scope.funnel.get(&key) == Some(&true))
        {
            return false;
        }
        serving.next().is_some_and(|scope| {
            scope.tcp[&port].https
                && scope
                    .web
                    .get(&key)
                    .filter(|web| web.handlers.len() == 1)
                    .and_then(|web| web.handlers.get("/"))
                    .and_then(|handler| handler.proxy.as_deref())
                    .is_some_and(|proxy| proxy == target || proxy.strip_suffix('/') == Some(target))
        }) && serving.next().is_none()
    }

    fn free_port(&self, host: &str) -> Option<u16> {
        self.first_free(host, PORTS)
    }

    fn first_free(&self, host: &str, ports: impl IntoIterator<Item = u16>) -> Option<u16> {
        ports.into_iter().find(|port| {
            let key = format!("{host}:{port}");
            self.scopes().all(|scope| {
                !scope.tcp.contains_key(port)
                    && !scope.web.contains_key(&key)
                    && scope.funnel.get(&key) != Some(&true)
            })
        })
    }
}

fn program(path: OsString) -> Option<PathBuf> {
    [
        PathBuf::from("/Applications/Tailscale.app/Contents/MacOS/Tailscale"),
        PathBuf::from("/usr/local/bin/tailscale"),
        PathBuf::from("/opt/homebrew/bin/tailscale"),
    ]
    .into_iter()
    .chain(
        std::env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("tailscale")),
    )
    .find(|candidate| candidate.is_file())
}

// An app opened from Finder has no terminal environment, so the Tailscale.app binary would
// try to start its GUI instead of answering as the CLI unless asked to.
fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env("TAILSCALE_BE_CLI", "1").stdin(Stdio::null()).kill_on_drop(true);
    command
}

async fn query<T: for<'de> Deserialize<'de>>(
    program: &Path,
    args: &[&str],
) -> Result<T, &'static str> {
    let error = "Tailscale 상태를 읽을 수 없습니다. Mac에서 Tailscale을 열고 연결을 확인하세요.";
    let output = timeout(COMMAND_TIMEOUT, command(program).args(args).output())
        .await
        .map_err(|_| error)?
        .map_err(|_| error)?;
    if !output.status.success() {
        return Err(error);
    }
    serde_json::from_slice(&output.stdout).map_err(|_| error)
}

async fn config(program: &Path) -> Result<Config, &'static str> {
    let config: Option<Config> = query(program, &["serve", "status", "--json"]).await?;
    Ok(config.unwrap_or_default())
}

fn approval_url(line: &str) -> Option<String> {
    let url = Url::parse(line.trim()).ok()?;
    if url.scheme() != "https"
        || url.host_str()? != "login.tailscale.com"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/f/serve"
        || url.fragment().is_some()
    {
        return None;
    }
    Some(url.into())
}

async fn wait_for_route(
    child: &mut Child,
    program: &Path,
    host: &str,
    port: u16,
    target: &str,
    network: &Mutex<Network>,
) -> Result<bool, &'static str> {
    let mut output = BufReader::new(child.stdout.take().expect("Serve stdout is piped")).lines();
    let mut checks = interval(Duration::from_millis(750));
    let mut deadline = Instant::now() + Duration::from_secs(15);
    let mut approval = false;
    loop {
        tokio::select! {
            line = output.next_line() => match line {
                Ok(Some(line)) => {
                    if let Some(url) = approval_url(&line) {
                        approval = true;
                        *network.lock().unwrap() = Network::Approval { url };
                        deadline = Instant::now() + APPROVAL_TIMEOUT;
                    }
                }
                _ if approval => return Ok(false),
                _ => return Err("Tailscale Serve를 시작할 수 없습니다. Tailscale 연결과 HTTPS 설정을 확인하세요."),
            },
            _ = checks.tick() => {
                if config(program).await.is_ok_and(|current| current.has_private_route(host, port, target))
                    && child.try_wait().is_ok_and(|status| status.is_none())
                {
                    child.stdout = Some(output.into_inner().into_inner());
                    return Ok(true);
                }
            }
            _ = tokio::time::sleep_until(deadline) => {
                return if approval { Ok(false) } else { Err("Tailscale Serve 응답을 기다리는 중 시간이 초과되었습니다.") };
            },
        }
    }
}

async fn connect(
    local_port: u16,
    program: &Path,
    access: &Mutex<Access>,
    network: &Mutex<Network>,
) -> Result<(), &'static str> {
    let status: NodeStatus = query(program, &["status", "--json", "--peers=false"]).await?;
    if status.backend_state != "Running" {
        return Err("Mac에서 Tailscale을 연결한 뒤 다시 시도하세요.");
    }
    let node = status
        .node
        .ok_or("Tailscale 기기 정보를 찾을 수 없습니다.")?;
    let host = node.dns_name.trim_end_matches('.');
    https_origin(&format!("https://{host}"))
        .map_err(|_| "Tailscale 기기의 DNS 주소를 확인하세요.")?;
    let target = format!("http://127.0.0.1:{local_port}");
    let current = config(program).await?;
    let existing = current
        .scopes()
        .flat_map(|scope| scope.tcp.keys().copied())
        .filter(|port| current.has_private_route(host, *port, &target))
        .min_by_key(|port| (*port != PORTS[0], *port));
    let (port, mut child) = if let Some(port) = existing {
        (port, None)
    } else {
        let port = current
            .free_port(host)
            .ok_or("모바일 연결에 사용할 Tailscale HTTPS 포트가 없습니다.")?;
        // A foreground Serve configuration is scoped to the lifetime of this child.
        let mut child = command(program)
            .args(["serve", &format!("--https={port}"), &target])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Tailscale Serve 명령을 실행할 수 없습니다.")?;
        if !wait_for_route(&mut child, program, host, port, &target, network).await? {
            return Ok(());
        }
        (port, Some(child))
    };
    let origin = https_origin(&format!("https://{host}:{port}"))
        .map_err(|_| "Tailscale 기기의 DNS 주소를 확인하세요.")?;
    {
        let mut access = access.lock().unwrap();
        access.set_origin(Some(origin));
        access.rotate();
    }
    *network.lock().unwrap() = Network::Connected;
    loop {
        tokio::time::sleep(Duration::from_secs(10)).await;
        if child
            .as_mut()
            .is_some_and(|process| !matches!(process.try_wait(), Ok(None)))
            || !config(program)
                .await
                .is_ok_and(|current| current.has_private_route(host, port, &target))
        {
            access.lock().unwrap().set_origin(None);
            return Err(LOST_ROUTE);
        }
    }
}

/// The Mac's Tailscale client and its tailnet name, for serving more private routes.
pub(super) struct Tailnet {
    program: PathBuf,
    pub host: String,
}

pub(super) async fn tailnet(path: OsString) -> Result<Tailnet, &'static str> {
    let program = program(path).ok_or("Tailscale을 설치하고 Mac에서 로그인한 뒤 다시 시도하세요.")?;
    let status: NodeStatus = query(&program, &["status", "--json", "--peers=false"]).await?;
    if status.backend_state != "Running" {
        return Err("Mac에서 Tailscale을 연결한 뒤 다시 시도하세요.");
    }
    let host = status
        .node
        .ok_or("Tailscale 기기 정보를 찾을 수 없습니다.")?
        .dns_name
        .trim_end_matches('.')
        .to_owned();
    https_origin(&format!("https://{host}")).map_err(|_| "Tailscale 기기의 DNS 주소를 확인하세요.")?;
    Ok(Tailnet { program, host })
}

/// Serves `target` privately on the first free HTTPS port among `ports`. The route
/// lasts as long as the returned process, like the companion's own route.
pub(super) async fn expose(
    tailnet: &Tailnet,
    ports: impl IntoIterator<Item = u16>,
    target: &str,
) -> Result<(u16, Child), &'static str> {
    let port = config(&tailnet.program)
        .await?
        .first_free(&tailnet.host, ports)
        .ok_or("미리보기에 사용할 Tailscale HTTPS 포트가 없습니다.")?;
    let mut child = command(&tailnet.program)
        .args(["serve", &format!("--https={port}"), target])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Tailscale Serve 명령을 실행할 수 없습니다.")?;
    let network = Mutex::new(Network::Connecting);
    if wait_for_route(&mut child, &tailnet.program, &tailnet.host, port, target, &network).await? {
        Ok((port, child))
    } else {
        Err("Tailscale에서 HTTPS 사용을 승인한 뒤 다시 시도하세요.")
    }
}

pub(super) async fn run(
    local_port: u16,
    path: OsString,
    access: Arc<Mutex<Access>>,
    network: Arc<Mutex<Network>>,
) {
    let result = match program(path) {
        Some(program) => connect(local_port, &program, &access, &network).await,
        None => Err("Tailscale을 설치하고 Mac에서 로그인한 뒤 다시 시도하세요."),
    };
    if let Err(message) = result {
        *network.lock().unwrap() = Network::Error { message };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "mac.example.ts.net";
    const TARGET: &str = "http://127.0.0.1:37645";
    const ROUTE: &str = r#"{"TCP":{"8443":{"HTTPS":true}},"Web":{"mac.example.ts.net:8443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:37645"}}}}}"#;

    #[test]
    fn reuses_only_a_private_https_proxy_for_the_exact_server() {
        let foreground = format!(r#"{{"Foreground":{{"session":{ROUTE}}}}}"#);
        let config: Config = serde_json::from_str(&foreground).unwrap();
        assert!(config.has_private_route(HOST, 8443, TARGET));
        assert!(!config.has_private_route(HOST, 8443, "http://127.0.0.1:37646"));
        assert_eq!(config.free_port(HOST), Some(9443));

        let mut public = config;
        public.funnel.insert(format!("{HOST}:8443"), true);
        public.tcp.insert(9443, Listener { https: false });
        assert!(!public.has_private_route(HOST, 8443, TARGET));
        assert_eq!(public.free_port(HOST), Some(10443));

        let mut conflicting: serde_json::Value = serde_json::from_str(ROUTE).unwrap();
        conflicting["Foreground"]["session"] = serde_json::from_str(ROUTE).unwrap();
        let duplicate: Config = serde_json::from_value(conflicting).unwrap();
        assert!(!duplicate.has_private_route(HOST, 8443, TARGET));

        let mut shared: serde_json::Value = serde_json::from_str(ROUTE).unwrap();
        shared["Web"]["mac.example.ts.net:8443"]["Handlers"]["/api"] =
            serde_json::json!({"Proxy":"http://127.0.0.1:3000"});
        let shared: Config = serde_json::from_value(shared).unwrap();
        assert!(!shared.has_private_route(HOST, 8443, TARGET));
    }

    #[test]
    fn accepts_only_tailscales_serve_approval_url() {
        let approval = "https://login.tailscale.com/f/serve?node=test";
        assert_eq!(approval_url(approval).as_deref(), Some(approval));
        for other in [
            "https://login.tailscale.com.example.com/f/serve?node=test",
            "https://someone@login.tailscale.com/f/serve?node=test",
            "https://login.tailscale.com/f/funnel?node=test",
            "http://login.tailscale.com/f/serve?node=test",
        ] {
            assert!(approval_url(other).is_none(), "{other}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn starts_a_foreground_proxy_and_creates_an_origin_and_pairing_code() {
        use std::{fs, os::unix::fs::PermissionsExt};

        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("tailscale");
        let script = format!(
            r#"#!/bin/sh
[ "$TAILSCALE_BE_CLI" = 1 ] || exit 1
case "$*" in
    "status --json --peers=false") printf '%s\n' '{{"BackendState":"Running","Self":{{"DNSName":"{HOST}."}}}}' ;;
    "serve status --json")
        if [ -f "$0.ready" ]; then
          printf '%s\n' '{{"Foreground":{{"test":{ROUTE}}}}}'
        else
          printf '%s\n' '{{}}'
        fi ;;
    "serve --https=8443 {TARGET}") touch "$0.ready"; exec /bin/sleep 60 ;;
    *) exit 1 ;;
esac
"#
        );
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        let access = Arc::new(Mutex::new(Access::new(37645)));
        let network = Arc::new(Mutex::new(Network::Connecting));
        let service = tokio::spawn({
            let access = access.clone();
            let network = network.clone();
            async move { connect(37645, &program, &access, &network).await }
        });
        timeout(Duration::from_secs(5), async {
            while !matches!(*network.lock().unwrap(), Network::Connected) {
                assert!(!service.is_finished());
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        {
            let access = access.lock().unwrap();
            assert_eq!(access.origin(), Some("https://mac.example.ts.net:8443"));
            assert!(access.pairing().is_some());
        }
        service.abort();
        assert!(service.await.unwrap_err().is_cancelled());
    }
}
