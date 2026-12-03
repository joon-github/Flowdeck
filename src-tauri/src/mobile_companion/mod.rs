mod access;
mod http;
mod tailscale;
mod tasks;
mod terminal;

use access::{Access, PairingView, https_origin};
use serde::Serialize;
use std::{
    io::ErrorKind,
    net::{Ipv4Addr, TcpListener as LocalListener},
    sync::{Arc, Mutex},
    time::Duration,
};
use tailscale::Network;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;
use tokio::{net::TcpListener, task::JoinHandle};

pub use terminal::MobileTerminals;

const DEFAULT_PORT: u16 = 37645;

#[derive(Default)]
pub struct MobileCompanion(Mutex<Option<Running>>);

struct Running {
    port: u16,
    access: Arc<Mutex<Access>>,
    task: JoinHandle<()>,
    network: Arc<Mutex<Network>>,
    serve: Option<JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.access.lock().unwrap().shutdown();
        self.task.abort();
        if let Some(serve) = &self.serve {
            serve.abort();
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileStatus {
    running: bool,
    local_url: Option<String>,
    origin: Option<String>,
    paired: bool,
    terminal: bool,
    pairing: Option<PairingView>,
    network: Option<Network>,
    retry_available: bool,
}

impl MobileCompanion {
    pub async fn close(&self) {
        let running = self.0.lock().unwrap().take();
        if let Some(mut running) = running {
            let serve = running.serve.take();
            drop(running);
            if let Some(serve) = serve {
                serve.abort();
                let _ = tokio::time::timeout(Duration::from_secs(2), serve).await;
            }
        }
    }

    fn status(&self) -> MobileStatus {
        status(self.0.lock().unwrap().as_ref())
    }

    fn update(&self, edit: impl FnOnce(&mut Access)) -> Result<MobileStatus, String> {
        let running = self.0.lock().unwrap();
        let current = running
            .as_ref()
            .filter(|current| !current.task.is_finished())
            .ok_or("먼저 모바일 연결 서버를 시작하세요.")?;
        edit(&mut current.access.lock().unwrap());
        Ok(status(Some(current)))
    }
}

fn status(current: Option<&Running>) -> MobileStatus {
    match current.filter(|current| !current.task.is_finished()) {
        Some(current) => {
            let access = current.access.lock().unwrap();
            MobileStatus {
                running: true,
                local_url: Some(format!("http://127.0.0.1:{}", current.port)),
                origin: access.origin().map(str::to_owned),
                paired: access.paired(),
                terminal: access.terminal(),
                pairing: access.pairing().cloned(),
                network: Some(current.network.lock().unwrap().clone()),
                retry_available: current.serve.as_ref().is_none_or(JoinHandle::is_finished),
            }
        }
        None => MobileStatus {
            running: false,
            local_url: None,
            origin: None,
            paired: false,
            terminal: false,
            pairing: None,
            network: None,
            retry_available: false,
        },
    }
}

#[tauri::command]
pub fn mobile_companion_status(companion: State<'_, MobileCompanion>) -> MobileStatus {
    companion.status()
}

#[tauri::command]
pub async fn mobile_companion_start(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
) -> Result<MobileStatus, String> {
    app.try_state::<crate::orchestration::Manager>()
        .ok_or("Auto Agent 작업 저장소를 열 수 없습니다.")?;
    let mut current = companion.0.lock().unwrap();
    if current
        .as_ref()
        .is_none_or(|service| service.task.is_finished())
    {
        *current = Some(start_listener(&app)?);
    }
    let service = current.as_mut().unwrap();
    if service.access.lock().unwrap().origin().is_none()
        && service.serve.as_ref().is_none_or(JoinHandle::is_finished)
    {
        *service.network.lock().unwrap() = Network::Connecting;
        let path = app.state::<crate::state::Workspace>().path_env().to_owned();
        service.serve = Some(tokio::spawn(tailscale::run(
            service.port,
            path,
            service.access.clone(),
            service.network.clone(),
        )));
    }
    Ok(status(current.as_ref()))
}

fn start_listener(app: &AppHandle) -> Result<Running, String> {
    let address = Ipv4Addr::LOCALHOST;
    let listener = LocalListener::bind((address, DEFAULT_PORT))
        .or_else(|error| {
            if error.kind() == ErrorKind::AddrInUse {
                LocalListener::bind((address, 0))
            } else {
                Err(error)
            }
        })
        .map_err(|error| format!("모바일 연결을 시작할 수 없습니다. {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let listener = TcpListener::from_std(listener).map_err(|error| error.to_string())?;
    let access = match app.path().app_data_dir() {
        Ok(directory) => Access::with_store(
            port,
            directory.join("mobile-companion").join("session.json"),
        ),
        Err(_) => Access::new(port),
    };
    let access = Arc::new(Mutex::new(access));
    let task = tokio::spawn(http::serve(listener, access.clone(), app.clone()));
    Ok(Running {
        port,
        access,
        task,
        network: Arc::new(Mutex::new(Network::Connecting)),
        serve: None,
    })
}

#[tauri::command]
pub fn mobile_companion_set_origin(
    companion: State<'_, MobileCompanion>,
    origin: String,
) -> Result<MobileStatus, String> {
    let origin = https_origin(&origin)?;
    let running = companion.0.lock().unwrap();
    let current = running
        .as_ref()
        .filter(|current| !current.task.is_finished())
        .ok_or("먼저 모바일 연결 서버를 시작하세요.")?;
    if current
        .serve
        .as_ref()
        .is_some_and(|serve| !serve.is_finished())
    {
        return Err("Tailscale 자동 연결이 끝난 뒤 수동 주소를 설정하세요.".into());
    }
    {
        let mut access = current.access.lock().unwrap();
        access.set_origin(Some(origin));
        if !access.paired() && access.pairing().is_none() {
            access.rotate();
        }
    }
    *current.network.lock().unwrap() = Network::Manual;
    Ok(status(Some(current)))
}

#[tauri::command]
pub fn mobile_companion_open_approval(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
) -> Result<(), String> {
    let url = {
        let running = companion.0.lock().unwrap();
        let current = running
            .as_ref()
            .ok_or("먼저 모바일 연결 서버를 시작하세요.")?;
        let network = current.network.lock().unwrap();
        match &*network {
            Network::Approval { url } => url.clone(),
            _ => return Err("현재 승인할 Tailscale 요청이 없습니다.".into()),
        }
    };
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn mobile_companion_open_tailscale(app: AppHandle) -> Result<(), String> {
    let client = std::path::Path::new("/Applications/Tailscale.app");
    let opener = app.opener();
    if client.is_dir() {
        opener.open_path(client.to_string_lossy(), None::<&str>)
    } else {
        opener.open_url("https://tailscale.com/download", None::<&str>)
    }
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn mobile_companion_pair(
    companion: State<'_, MobileCompanion>,
) -> Result<MobileStatus, String> {
    companion.update(|access| {
        access.rotate();
    })
}

#[tauri::command]
pub fn mobile_companion_revoke(
    companion: State<'_, MobileCompanion>,
    terminals: State<'_, MobileTerminals>,
) -> Result<MobileStatus, String> {
    let status = companion.update(Access::revoke);
    terminals.close_all();
    status
}

#[tauri::command]
pub fn mobile_companion_set_terminal(
    companion: State<'_, MobileCompanion>,
    terminals: State<'_, MobileTerminals>,
    allowed: bool,
) -> Result<MobileStatus, String> {
    let mut outcome = Ok(());
    let status = companion.update(|access| outcome = access.set_terminal(allowed))?;
    if !allowed {
        terminals.close_all();
    }
    outcome.map(|()| status).map_err(str::to_owned)
}

#[tauri::command]
pub async fn mobile_companion_stop(
    companion: State<'_, MobileCompanion>,
    terminals: State<'_, MobileTerminals>,
) -> Result<MobileStatus, String> {
    companion.close().await;
    terminals.close_all();
    Ok(companion.status())
}
