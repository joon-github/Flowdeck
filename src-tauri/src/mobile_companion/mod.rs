mod access;
mod git;
mod projects;
mod push;
mod http;
mod preview;
mod tailscale;
mod tasks;
mod terminal;

use access::{Access, PairingView, https_origin};
use preview::Previews;
use push::{Delivery, Message, Sender, Subscription};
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
    push: Option<Arc<Sender>>,
    previews: Arc<Previews>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.previews.close_all();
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
    preview: bool,
    push: bool,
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

    fn close_previews(&self) {
        if let Some(current) = self.0.lock().unwrap().as_ref() {
            current.previews.close_all();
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
                preview: access.preview(),
                push: access.push().is_some(),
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
            preview: false,
            push: false,
            pairing: None,
            network: None,
            retry_available: false,
        },
    }
}

/// Sends an alert to the paired phone, if it asked for notifications. Never blocks the caller.
pub fn alert(app: &AppHandle, title: &str, body: &str) {
    let Some(companion) = app.try_state::<MobileCompanion>() else {
        return;
    };
    let target = {
        let running = companion.0.lock().unwrap();
        running
            .as_ref()
            .filter(|current| !current.task.is_finished())
            .and_then(|current| {
                let sender = current.push.clone()?;
                let access = current.access.lock().unwrap();
                let subscription = access.push()?.clone();
                let subject = access.origin()?.to_owned();
                Some((sender, current.access.clone(), subscription, subject))
            })
    };
    let Some((sender, access, subscription, subject)) = target else {
        return;
    };
    let (title, body) = (title.to_owned(), body.to_owned());
    tauri::async_runtime::spawn(async move {
        let message = Message {
            title: &title,
            body: &body,
        };
        if let Err(error) = deliver(&sender, &access, &subscription, &message, &subject).await {
            tracing::warn!(%error, "mobile push");
        }
    });
}

async fn deliver(
    sender: &Sender,
    access: &Mutex<Access>,
    subscription: &Subscription,
    message: &Message<'_>,
    subject: &str,
) -> Result<(), String> {
    match sender.send(subscription, message, subject).await? {
        Delivery::Sent => Ok(()),
        Delivery::Gone => {
            access.lock().unwrap().drop_push(&subscription.endpoint);
            Err("휴대폰 알림 구독이 만료되었습니다. 휴대폰에서 알림을 다시 켜세요.".into())
        }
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
    let store = app.path().app_data_dir().ok().map(|dir| dir.join("mobile-companion"));
    let access = match &store {
        Some(store) => Access::with_store(port, store.join("session.json")),
        None => Access::new(port),
    };
    let push = store.and_then(|store| {
        Sender::load(&store.join("push-key"))
            .inspect_err(|error| tracing::warn!(%error, "mobile push key"))
            .ok()
            .map(Arc::new)
    });
    let access = Arc::new(Mutex::new(access));
    let path = app.state::<crate::state::Workspace>().path_env().to_owned();
    let previews = Arc::new(Previews::new(path, access.clone(), port));
    let task = tokio::spawn(http::serve(
        listener,
        access.clone(),
        push.clone(),
        Some(previews.clone()),
        app.clone(),
    ));
    Ok(Running {
        port,
        access,
        task,
        network: Arc::new(Mutex::new(Network::Connecting)),
        serve: None,
        push,
        previews,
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
    companion.close_previews();
    status
}

#[tauri::command]
pub fn mobile_companion_set_preview(
    companion: State<'_, MobileCompanion>,
    allowed: bool,
) -> Result<MobileStatus, String> {
    let mut outcome = Ok(());
    let status = companion.update(|access| outcome = access.set_preview(allowed))?;
    if !allowed {
        companion.close_previews();
    }
    outcome.map(|()| status).map_err(str::to_owned)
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
