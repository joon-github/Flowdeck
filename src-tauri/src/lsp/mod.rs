use crate::{repository, state::Workspace};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    io::{self, ErrorKind},
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::Duration,
};
use tauri::{AppHandle, State, Url, ipc::Channel};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};
use uuid::Uuid;

pub mod catalog;
#[cfg(test)]
mod tests;

const MAX_MESSAGE: usize = 8 * 1024 * 1024;
const MAX_HEADER: u64 = 1024;

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ServerEvent {
    Message { message: String },
    Stopped,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    id: String,
    root_uri: String,
}

/// Running servers by repository and server id from the catalog.
#[derive(Default)]
pub struct LanguageServers(Mutex<HashMap<(String, String), Server>>);

struct Server {
    id: String,
    root: PathBuf,
    options: Value,
    messages: mpsc::Sender<String>,
    _stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl LanguageServers {
    pub fn close_repository(&self, repository_id: &str) {
        self.0
            .lock()
            .unwrap()
            .retain(|(repository, _), _| repository != repository_id);
    }

    pub fn close_all(&self) {
        let tasks: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .drain()
            .map(|(_, server)| server.task)
            .collect();
        tauri::async_runtime::block_on(async {
            for task in tasks {
                let _ = task.await;
            }
        });
    }
}

#[tauri::command]
pub fn editor_lsp_server(
    app: AppHandle,
    state: State<'_, Workspace>,
    server: String,
) -> Result<catalog::ServerInfo, String> {
    catalog::server_info(&app, &server, state.path_env())
}

/// Installs a catalog server that ships through npm, reporting npm's output lines.
#[tauri::command]
pub async fn editor_lsp_install(
    app: AppHandle,
    state: State<'_, Workspace>,
    installs: State<'_, catalog::Installs>,
    server: String,
    output: Channel<String>,
) -> Result<(), String> {
    catalog::install(&app, &installs, &server, state.path_env(), |line| {
        let _ = output.send(line);
    })
    .await
}

#[tauri::command]
pub async fn editor_lsp_start(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    server: String,
    stream: Channel<ServerEvent>,
) -> Result<Connection, String> {
    let _registration = state.registration.lock().await;
    let root = state.repository(&repository_id)?.snapshot().root_path;
    if !root.is_dir() {
        return Err("프로젝트 폴더를 찾을 수 없습니다.".into());
    }
    let root_uri =
        Url::from_directory_path(&root).map_err(|_| "프로젝트 경로를 URI로 변환할 수 없습니다.")?;
    let launch = catalog::launch(&app, &server, &root, state.path_env())?;
    let child = spawn_server(&launch.program, &launch.args, &launch.cwd, state.path_env())
        .map_err(|error| error.to_string())?;
    let id = Uuid::new_v4().to_string();
    let (messages, incoming) = mpsc::channel(32);
    let (stop, stopped) = oneshot::channel();
    let task = tokio::spawn(serve(child, stream, incoming, stopped));
    state.language_servers.0.lock().unwrap().insert(
        (repository_id, server),
        Server {
            id: id.clone(),
            root,
            options: launch.options,
            messages,
            _stop: stop,
            task,
        },
    );
    Ok(Connection {
        id,
        root_uri: root_uri.into(),
    })
}

#[tauri::command]
pub fn editor_lsp_send(
    state: State<'_, Workspace>,
    repository_id: String,
    server: String,
    id: String,
    message: String,
) -> Result<(), String> {
    let servers = state.language_servers.0.lock().unwrap();
    let server = servers
        .get(&(repository_id, server))
        .filter(|server| server.id == id)
        .ok_or("언어 서버 연결이 종료되었습니다.")?;
    let message = client_message(&server.root, &server.options, &message)?;
    server
        .messages
        .try_send(message)
        .map_err(|_| "언어 서버에 메시지를 보낼 수 없습니다.".into())
}

#[tauri::command]
pub fn editor_lsp_stop(
    state: State<'_, Workspace>,
    repository_id: String,
    server: String,
    id: String,
) {
    let mut servers = state.language_servers.0.lock().unwrap();
    let key = (repository_id, server);
    if servers.get(&key).is_some_and(|server| server.id == id) {
        servers.remove(&key);
    }
}

#[tauri::command]
pub fn editor_lsp_resolve_file(
    state: State<'_, Workspace>,
    repository_id: String,
    uri: String,
) -> Result<String, String> {
    let root = state.repository(&repository_id)?.snapshot().root_path;
    repository_file(&root, &uri)
}

fn spawn_server(program: &Path, args: &[OsString], cwd: &Path, path: &OsStr) -> io::Result<Child> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .env("PATH", path)
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    command.spawn()
}

async fn serve(
    mut child: Child,
    stream: Channel<ServerEvent>,
    mut incoming: mpsc::Receiver<String>,
    stopped: oneshot::Receiver<()>,
) {
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let read = async {
        while let Some(message) = read_message(&mut stdout).await? {
            stream
                .send(ServerEvent::Message { message })
                .map_err(io::Error::other)?;
        }
        Ok::<_, io::Error>(())
    };
    let write = async {
        while let Some(message) = incoming.recv().await {
            write_message(&mut stdin, &message).await?;
        }
        Ok::<_, io::Error>(())
    };
    tokio::select! {
        _ = stopped => {},
        _ = read => {},
        _ = write => {},
    }

    let exited = timeout(Duration::from_millis(400), async {
        let _ = write_message(&mut stdin, r#"{"jsonrpc":"2.0","method":"exit"}"#).await;
        drop(stdin);
        child.wait().await
    })
    .await;
    if !matches!(exited, Ok(Ok(_))) {
        #[cfg(unix)]
        if let Some(pid) = child.id() {
            // Terminate server children such as tsserver together with the LSP process if it stopped responding.
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
            }
        }
        let _ = child.kill().await;
    }
    let _ = stream.send(ServerEvent::Stopped);
}

fn uri_relative(root: &Path, uri: &str) -> Result<String, String> {
    let invalid = "저장소 안의 파일 URI가 필요합니다.";
    let url = Url::parse(uri).map_err(|_| invalid)?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid.into());
    }
    let path = url.to_file_path().map_err(|_| invalid)?;
    #[cfg(windows)]
    let drive_path = Url::from_directory_path(root)
        .map_err(|_| invalid)?
        .to_file_path()
        .map_err(|_| invalid)?;
    #[cfg(windows)]
    let root = drive_path.as_path();
    let relative = path.strip_prefix(root).map_err(|_| invalid)?;
    if relative.as_os_str().is_empty() {
        return Err(invalid.into());
    }
    relative
        .components()
        .map(|part| match part {
            Component::Normal(name) if !name.eq_ignore_ascii_case(".git") => {
                name.to_str().ok_or(invalid)
            }
            _ => Err(invalid),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|parts| parts.join("/"))
        .map_err(String::from)
}

fn repository_file(root: &Path, uri: &str) -> Result<String, String> {
    let file = uri_relative(root, uri)?;
    if !repository::file_for_open(root, &file)?.is_file() {
        return Err("편집기에서 열 수 있는 파일이 아닙니다.".into());
    }
    Ok(file)
}

fn client_message(root: &Path, options: &Value, message: &str) -> Result<String, String> {
    let invalid = "지원하지 않는 언어 서버 메시지입니다.";
    if message.len() > MAX_MESSAGE {
        return Err(invalid.into());
    }
    let mut value: Value = serde_json::from_str(message).map_err(|_| invalid)?;
    if value["jsonrpc"] != "2.0" {
        return Err(invalid.into());
    }
    let document = || {
        value
            .pointer("/params/textDocument/uri")
            .and_then(Value::as_str)
            .ok_or(invalid)
    };
    match value.get("method").and_then(Value::as_str) {
        Some("initialize") => {
            let root_uri = Url::from_directory_path(root).map_err(|_| invalid)?;
            value["params"] = json!({
                "processId": std::process::id(),
                "rootUri": root_uri.as_str(),
                "capabilities": value["params"]["capabilities"],
                "initializationOptions": options
            });
            return Ok(value.to_string());
        }
        Some("textDocument/didOpen") => {
            repository_file(root, document()?)?;
        }
        Some(
            "textDocument/didChange"
            | "textDocument/didClose"
            | "textDocument/didSave"
            | "textDocument/completion"
            | "textDocument/hover"
            | "textDocument/definition",
        ) => {
            uri_relative(root, document()?)?;
        }
        Some("initialized" | "$/cancelRequest" | "completionItem/resolve") => {}
        None if value.get("id").is_some() && value.get("error").is_some() => {}
        _ => return Err(invalid.into()),
    }
    Ok(message.into())
}

async fn read_message(reader: &mut (impl AsyncBufRead + Unpin)) -> io::Result<Option<String>> {
    let invalid = || io::Error::new(ErrorKind::InvalidData, "Invalid LSP frame");
    let length = {
        let mut header = reader.take(MAX_HEADER);
        let mut line = String::new();
        let mut length = None;
        loop {
            let count = header.read_line(&mut line).await?;
            if count == 0 && header.limit() == MAX_HEADER {
                return Ok(None);
            }
            if !line.ends_with("\r\n") {
                return Err(invalid());
            }
            if line == "\r\n" {
                break length.ok_or_else(invalid)?;
            }
            if let Some((key, value)) = line.split_once(':') {
                if key.eq_ignore_ascii_case("content-length") {
                    if length.is_some() {
                        return Err(invalid());
                    }
                    length = Some(
                        value
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .filter(|&bytes| bytes > 0 && bytes <= MAX_MESSAGE)
                            .ok_or_else(invalid)?,
                    );
                }
            }
            line.clear();
        }
    };
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes).await?;
    String::from_utf8(bytes).map(Some).map_err(|_| invalid())
}

async fn write_message(writer: &mut (impl AsyncWrite + Unpin), message: &str) -> io::Result<()> {
    let header = format!("Content-Length: {}\r\n\r\n", message.len());
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(message.as_bytes()).await?;
    writer.flush().await
}
