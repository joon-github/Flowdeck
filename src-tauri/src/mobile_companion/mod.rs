mod access;
mod git;
mod projects;
mod push;
mod http;
mod preview;
mod rtc;
mod tailscale;
mod tasks;
mod terminal;

use access::{Access, PairingView, https_origin};
use rtc::{Rtc, RtcStatus, settings::{Settings, SettingsStore, web_origin}};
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
    rtc: Option<Rtc>,
    rtc_error: Option<String>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.rtc.take();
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
    settings: Settings,
    rtc: Option<RtcStatus>,
    rtc_error: Option<String>,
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

    fn status(&self, app: &AppHandle) -> MobileStatus {
        status(self.0.lock().unwrap().as_ref(), settings(app).get().clone())
    }

    fn update(&self, app: &AppHandle, edit: impl FnOnce(&mut Access)) -> Result<MobileStatus, String> {
        let running = self.0.lock().unwrap();
        let current = running
            .as_ref()
            .filter(|current| !current.task.is_finished())
            .ok_or("먼저 모바일 연결 서버를 시작하세요.")?;
        edit(&mut current.access.lock().unwrap());
        if let Some(rtc) = &current.rtc {
            rtc.permissions_changed();
            rtc.close_removed();
        }
        Ok(status(Some(current), settings(app).get().clone()))
    }

    fn rtc<T>(&self, use_rtc: impl FnOnce(&Rtc) -> Result<T, String>) -> Result<T, String> {
        let running = self.0.lock().unwrap();
        let rtc = running
            .as_ref()
            .and_then(|current| current.rtc.as_ref())
            .ok_or("먼저 모바일 연결을 시작하세요.")?;
        use_rtc(rtc)
    }
}

fn settings(app: &AppHandle) -> SettingsStore {
    SettingsStore::load(store_folder(app).map(|folder| folder.join("settings.json")))
}

// A development build keeps its own key, phones and settings, so restarting it while coding never
// disturbs the installed app's connection, and the phone sees it as a separate Mac.
#[cfg(debug_assertions)]
const STORE: &str = "mobile-companion-dev";
#[cfg(not(debug_assertions))]
const STORE: &str = "mobile-companion";

fn store_folder(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_data_dir().ok().map(|dir| dir.join(STORE))
}

fn mac_name() -> String {
    let name = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|name| name.trim().chars().take(40).collect::<String>())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Mac".to_owned());
    if cfg!(debug_assertions) { format!("{name} (개발)") } else { name }
}

fn status(current: Option<&Running>, settings: Settings) -> MobileStatus {
    match current.filter(|current| !current.task.is_finished()) {
        Some(current) => {
            let access = current.access.lock().unwrap();
            MobileStatus {
                running: true,
                local_url: Some(format!("http://127.0.0.1:{}", current.port)),
                origin: access.origin().map(str::to_owned),
                paired: if current.rtc.is_some() { access.paired() } else { access.session_paired() },
                terminal: access.terminal(),
                preview: access.preview(),
                push: access.push().is_some() || access.devices().list().iter().any(|device| device.push.is_some()),
                pairing: access.pairing().cloned(),
                network: Some(current.network.lock().unwrap().clone()),
                retry_available: current.serve.as_ref().is_none_or(JoinHandle::is_finished),
                settings,
                rtc: current.rtc.as_ref().map(Rtc::status),
                rtc_error: current.rtc_error.clone(),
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
            settings,
            rtc: None,
            rtc_error: None,
        },
    }
}

/// Sends an alert to the paired phone, if it asked for notifications. Never blocks the caller.
pub fn alert(app: &AppHandle, title: &str, body: &str) {
    let Some(companion) = app.try_state::<MobileCompanion>() else {
        return;
    };
    let targets = {
        let running = companion.0.lock().unwrap();
        running
            .as_ref()
            .filter(|current| !current.task.is_finished())
            .and_then(|current| {
                let sender = current.push.clone()?;
                let access = current.access.lock().unwrap();
                let mut targets = Vec::new();
                if let (Some(subscription), Some(origin)) = (access.push(), access.origin()) {
                    targets.push((subscription.clone(), origin.to_owned()));
                }
                if let Some(subject) = access.push_subject().filter(|_| current.rtc.is_some()) {
                    let devices = access.devices().list().iter().filter_map(|device| device.push.clone());
                    targets.extend(devices.map(|subscription| (subscription, subject.to_owned())));
                }
                Some((sender, current.access.clone(), targets))
            })
    };
    let Some((sender, access, targets)) = targets else {
        return;
    };
    let (title, body) = (title.to_owned(), body.to_owned());
    tauri::async_runtime::spawn(async move {
        let message = Message {
            title: &title,
            body: &body,
        };
        for (subscription, subject) in targets {
            if let Err(error) = deliver(&sender, &access, &subscription, &message, &subject).await {
                tracing::warn!(%error, "mobile push");
            }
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
pub fn mobile_companion_status(app: AppHandle, companion: State<'_, MobileCompanion>) -> MobileStatus {
    companion.status(&app)
}

#[tauri::command]
pub async fn mobile_companion_start(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
) -> Result<MobileStatus, String> {
    let settings = settings(&app).update(|settings| settings.enabled = true)?;
    start(&app, &companion, settings).await
}

/// Brings the connection back after the app restarts, unless the person stopped it.
pub fn resume(app: &AppHandle) {
    let settings = settings(app).get().clone();
    if !settings.enabled {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let companion = app.state::<MobileCompanion>();
        if let Err(error) = start(&app, &companion, settings).await {
            tracing::warn!(%error, "mobile companion resume");
        }
    });
}

async fn start(app: &AppHandle, companion: &MobileCompanion, settings: Settings) -> Result<MobileStatus, String> {
    app.try_state::<crate::orchestration::Manager>()
        .ok_or("Auto Agent 작업 저장소를 열 수 없습니다.")?;
    let needs_rtc = {
        let mut current = companion.0.lock().unwrap();
        if current
            .as_ref()
            .is_none_or(|service| service.task.is_finished())
        {
            *current = Some(start_listener(app)?);
        }
        let service = current.as_mut().unwrap();
        service.access.lock().unwrap().set_web(settings.web.clone());
        if settings.web.is_none()
            && service.access.lock().unwrap().origin().is_none()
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
        settings.web.clone().filter(|_| service.rtc.is_none())
    };
    if let Some(web) = needs_rtc {
        let started = start_rtc(app, companion, web, settings.direct_only).await;
        if let Some(service) = companion.0.lock().unwrap().as_mut() {
            match started {
                Ok(rtc) if service.rtc.is_none() => {
                    service.rtc = Some(rtc);
                    service.rtc_error = None;
                }
                Ok(_) => {}
                Err(error) => service.rtc_error = Some(error),
            }
        }
    }
    Ok(companion.status(app))
}

async fn start_rtc(app: &AppHandle, companion: &MobileCompanion, web: String, direct_only: bool) -> Result<Rtc, String> {
    let config = rtc::relay_config(&web).await?;
    let folder = store_folder(app).ok_or("앱 데이터 폴더를 찾을 수 없습니다.")?;
    let identity = Arc::new(rtc::Identity::load(&folder)?);
    let running = companion.0.lock().unwrap();
    let service = running.as_ref().ok_or("모바일 연결이 중지되었습니다.")?;
    Ok(Rtc::start(rtc::Start {
        identity,
        web,
        config,
        direct_only,
        access: service.access.clone(),
        push: service.push.clone(),
        previews: service.previews.clone(),
        backend: Arc::new(app.clone()),
        log_file: Some(folder.join("connections.json")),
        mac_name: mac_name(),
        on_pending: Some(pending_notice(app.clone())),
    }))
}

/// Opens the connection window and, when Flowdeck is in the background, notifies the person
/// that a phone waits for approval.
fn pending_notice(app: AppHandle) -> rtc::OnPending {
    Arc::new(move |pending| {
        use tauri::Emitter;
        let _ = app.emit("mobile-companion:pending", pending);
        let focused = app.webview_windows().values().any(|window| window.is_focused().unwrap_or(false));
        if !focused {
            let body = format!("{}의 연결을 승인하려면 확인 코드 {}를 확인하세요.", pending.name, pending.code);
            if let Err(error) = crate::orchestration::show_notification(&app, "새 휴대폰 연결 요청", &body) {
                tracing::warn!(%error, "mobile pending notification");
            }
        }
    })
}

/// Restarts the WebRTC side with new settings; registered phones stay registered.
async fn restart_rtc(app: &AppHandle, companion: &MobileCompanion, settings: Settings) -> Result<MobileStatus, String> {
    let running = {
        let mut current = companion.0.lock().unwrap();
        match current.as_mut() {
            Some(service) => {
                service.rtc.take();
                service.rtc_error = None;
                true
            }
            None => false,
        }
    };
    if running && settings.enabled {
        return start(app, companion, settings).await;
    }
    Ok(companion.status(app))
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
    // The Tailscale session and push key stay where earlier versions kept them for every build;
    // only the WebRTC data is split between development and installed builds.
    let store = app.path().app_data_dir().ok().map(|dir| dir.join("mobile-companion"));
    let access = match (&store, store_folder(app)) {
        (Some(store), Some(rtc)) => Access::with_store(port, store.join("session.json")).with_devices(rtc.join("devices.json")),
        _ => Access::new(port),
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
        rtc: None,
        rtc_error: None,
    })
}

#[tauri::command]
pub async fn mobile_companion_set_web(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
    web: Option<String>,
) -> Result<MobileStatus, String> {
    let web = web.filter(|web| !web.trim().is_empty()).map(|web| web_origin(&web)).transpose()?;
    if web.is_some() {
        rtc::relay_config(web.as_deref().unwrap_or_default()).await?;
    }
    let settings = settings(&app).update(|settings| settings.web = web)?;
    restart_rtc(&app, &companion, settings).await
}

#[tauri::command]
pub async fn mobile_companion_set_direct_only(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
    direct_only: bool,
) -> Result<MobileStatus, String> {
    let settings = settings(&app).update(|settings| settings.direct_only = direct_only)?;
    restart_rtc(&app, &companion, settings).await
}

#[tauri::command]
pub fn mobile_companion_invite(app: AppHandle, companion: State<'_, MobileCompanion>) -> Result<MobileStatus, String> {
    companion.rtc(|rtc| {
        rtc.invite();
        Ok(())
    })?;
    Ok(companion.status(&app))
}

#[tauri::command]
pub fn mobile_companion_decide(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
    approve: bool,
) -> Result<MobileStatus, String> {
    companion.rtc(|rtc| rtc.decide(approve).map(drop))?;
    Ok(companion.status(&app))
}

#[tauri::command]
pub fn mobile_companion_rename_device(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
    id: String,
    name: String,
) -> Result<MobileStatus, String> {
    let mut outcome = Ok(());
    let status = companion.update(&app, |access| outcome = access.devices_mut().rename(&id, &name))?;
    outcome.map(|()| status)
}

#[tauri::command]
pub fn mobile_companion_remove_device(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
    terminals: State<'_, MobileTerminals>,
    id: String,
) -> Result<MobileStatus, String> {
    let mut outcome = Ok(());
    let status = companion.update(&app, |access| {
        outcome = access.devices_mut().remove(&id).map(drop);
        if !access.paired() {
            access.forget_permissions();
        }
    })?;
    terminals.close_all();
    companion.close_previews();
    outcome.map(|()| status)
}

#[tauri::command]
pub fn mobile_companion_set_origin(
    app: AppHandle,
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
    Ok(status(Some(current), settings(&app).get().clone()))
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
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
) -> Result<MobileStatus, String> {
    companion.update(&app, |access| {
        access.rotate();
    })
}

#[tauri::command]
pub fn mobile_companion_revoke(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
    terminals: State<'_, MobileTerminals>,
) -> Result<MobileStatus, String> {
    let mut outcome = Ok(());
    let status = companion.update(&app, |access| outcome = access.revoke());
    terminals.close_all();
    companion.close_previews();
    outcome.and(status)
}

#[tauri::command]
pub fn mobile_companion_set_preview(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
    allowed: bool,
) -> Result<MobileStatus, String> {
    let mut outcome = Ok(());
    let status = companion.update(&app, |access| outcome = access.set_preview(allowed))?;
    if !allowed {
        companion.close_previews();
    }
    outcome.map(|()| status).map_err(str::to_owned)
}

#[tauri::command]
pub fn mobile_companion_set_terminal(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
    terminals: State<'_, MobileTerminals>,
    allowed: bool,
) -> Result<MobileStatus, String> {
    let mut outcome = Ok(());
    let status = companion.update(&app, |access| outcome = access.set_terminal(allowed))?;
    if !allowed {
        terminals.close_all();
    }
    outcome.map(|()| status).map_err(str::to_owned)
}

/// Stopping on purpose is saved first, so the next start of the app keeps it off.
#[tauri::command]
pub async fn mobile_companion_stop(
    app: AppHandle,
    companion: State<'_, MobileCompanion>,
    terminals: State<'_, MobileTerminals>,
) -> Result<MobileStatus, String> {
    let saved = settings(&app).update(|settings| settings.enabled = false);
    companion.close().await;
    terminals.close_all();
    saved?;
    Ok(companion.status(&app))
}
