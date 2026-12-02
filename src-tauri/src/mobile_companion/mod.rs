mod access;
mod http;
mod tasks;

use access::{Access, PairingView, https_origin};
use serde::Serialize;
use std::{
    io::ErrorKind,
    net::{Ipv4Addr, TcpListener as LocalListener},
    sync::{Arc, Mutex},
};
use tauri::{AppHandle, Manager, State};
use tokio::{net::TcpListener, task::JoinHandle};

const DEFAULT_PORT: u16 = 37645;

#[derive(Default)]
pub struct MobileCompanion(Mutex<Option<Running>>);

struct Running {
    port: u16,
    access: Arc<Mutex<Access>>,
    task: JoinHandle<()>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileStatus {
    running: bool,
    local_url: Option<String>,
    origin: Option<String>,
    paired: bool,
    pairing: Option<PairingView>,
}

impl MobileCompanion {
    pub fn close(&self) {
        if let Some(running) = self.0.lock().unwrap().take() {
            running.access.lock().unwrap().shutdown();
            running.task.abort();
        }
    }

    fn status(&self) -> MobileStatus {
        status(self.0.lock().unwrap().as_ref())
    }

    fn update(&self, edit: impl FnOnce(&mut Access)) -> Result<MobileStatus, String> {
        let running = self.0.lock().unwrap();
        let current = running.as_ref().filter(|current| !current.task.is_finished())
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
                pairing: access.pairing().cloned(),
            }
        }
        None => MobileStatus { running: false, local_url: None, origin: None, paired: false, pairing: None },
    }
}

#[tauri::command]
pub fn mobile_companion_status(companion: State<'_, MobileCompanion>) -> MobileStatus {
    companion.status()
}

#[tauri::command]
pub async fn mobile_companion_start(app: AppHandle, companion: State<'_, MobileCompanion>) -> Result<MobileStatus, String> {
    app.try_state::<crate::orchestration::Manager>().ok_or("Auto Agent 작업 저장소를 열 수 없습니다.")?;
    let mut current = companion.0.lock().unwrap();
    if current.as_ref().is_some_and(|service| !service.task.is_finished()) {
        return Ok(status(current.as_ref()));
    }
    let address = Ipv4Addr::LOCALHOST;
    let listener = LocalListener::bind((address, DEFAULT_PORT)).or_else(|error| {
        if error.kind() == ErrorKind::AddrInUse { LocalListener::bind((address, 0)) } else { Err(error) }
    }).map_err(|error| format!("모바일 연결을 시작할 수 없습니다. {error}"))?;
    let port = listener.local_addr().map_err(|error| error.to_string())?.port();
    listener.set_nonblocking(true).map_err(|error| error.to_string())?;
    let listener = TcpListener::from_std(listener).map_err(|error| error.to_string())?;
    let access = Arc::new(Mutex::new(Access::new(port)));
    let task = tokio::spawn(http::serve(listener, access.clone(), app));
    *current = Some(Running { port, access, task });
    Ok(status(current.as_ref()))
}

#[tauri::command]
pub fn mobile_companion_set_origin(companion: State<'_, MobileCompanion>, origin: String) -> Result<MobileStatus, String> {
    let origin = https_origin(&origin)?;
    companion.update(|access| access.set_origin(Some(origin)))
}

#[tauri::command]
pub fn mobile_companion_pair(companion: State<'_, MobileCompanion>) -> Result<MobileStatus, String> {
    companion.update(|access| { access.rotate(); })
}

#[tauri::command]
pub fn mobile_companion_revoke(companion: State<'_, MobileCompanion>) -> Result<MobileStatus, String> {
    companion.update(Access::revoke)
}

#[tauri::command]
pub fn mobile_companion_stop(companion: State<'_, MobileCompanion>) -> MobileStatus {
    companion.close();
    companion.status()
}
