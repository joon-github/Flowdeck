mod command;
mod process;

#[cfg(test)]
mod tests;

pub(crate) use command::agent_executable;
pub use command::{AgentDetection, CommandConfiguration, TerminalKind, detect_agents};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use portable_pty::{PtySize, native_pty_system};
#[cfg(unix)]
pub(crate) use process::session_members;
use process::{Process, open_reader};
use serde::Serialize;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use tauri::ipc::Channel;
use uuid::Uuid;

const CHUNK_BYTES: usize = 8192;
const BATCH_BYTES: usize = CHUNK_BYTES * 4;
const BATCH_TIME: Duration = Duration::from_millis(12);
const EXIT_DRAIN_TIME: Duration = Duration::from_millis(150);
const TITLE_REFRESH_TIME: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionStatus {
    Running,
    Exited,
    Error,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSession {
    pub id: String,
    pub repository_id: String,
    pub title: String,
    pub cwd: String,
    pub command: String,
    #[serde(rename = "type")]
    pub kind: TerminalKind,
    pub status: SessionStatus,
}

#[derive(Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TerminalEvent {
    Output { session_id: String, data: String },
    Title { session_id: String, title: String },
    Exit { session_id: String, code: u32 },
    Error { session_id: String, message: String },
}

struct SessionEntry {
    info: TerminalSession,
    process: Option<Arc<Process>>,
    #[cfg(unix)]
    leader: Option<libc::pid_t>,
}

type Sessions = Mutex<HashMap<String, SessionEntry>>;

#[derive(Default)]
pub struct TerminalManager {
    sessions: Arc<Sessions>,
    #[cfg(unix)]
    retiring_agents: Mutex<Vec<(PathBuf, libc::pid_t)>>,
}

impl TerminalManager {
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        &self,
        repository_id: &str,
        cwd: &Path,
        path_env: &OsStr,
        kind: TerminalKind,
        configuration: Option<CommandConfiguration>,
        cols: u16,
        rows: u16,
        stream: Channel<TerminalEvent>,
    ) -> Result<TerminalSession, String> {
        self.start(
            repository_id,
            cwd,
            path_env,
            kind,
            configuration,
            cols,
            rows,
            move |event| stream.send(event).is_ok(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start(
        &self,
        repository_id: &str,
        cwd: &Path,
        path_env: &OsStr,
        kind: TerminalKind,
        configuration: Option<CommandConfiguration>,
        cols: u16,
        rows: u16,
        emit: impl Fn(TerminalEvent) -> bool + Send + 'static,
    ) -> Result<TerminalSession, String> {
        let mut sessions = self.sessions.lock().map_err(fault)?;
        if sessions
            .values()
            .filter(|entry| entry.info.repository_id == repository_id)
            .count()
            >= 24
        {
            return Err("이 프로젝트의 터미널을 닫고 다시 시도하세요. 프로젝트당 최대 24개를 열 수 있습니다.".into());
        }
        if sessions
            .values()
            .filter(|entry| entry.process.is_some())
            .count()
            >= 64
        {
            return Err(
                "실행 중인 터미널을 닫고 다시 시도하세요. 최대 64개를 동시에 실행할 수 있습니다."
                    .into(),
            );
        }

        let (command, display, title) = command::prepare(cwd, path_env, kind, configuration)?;
        let pair = native_pty_system()
            .openpty(size(cols, rows)?)
            .map_err(fault)?;
        let (reader, stop_reader) = open_reader(pair.master.as_ref()).map_err(fault)?;
        let writer = pair.master.take_writer().map_err(fault)?;
        let mut child = pair.slave.spawn_command(command).map_err(fault)?;
        drop(pair.slave);
        let process = Arc::new(Process {
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            killer: Mutex::new(child.clone_killer()),
            stop_reader,
            #[cfg(unix)]
            pid: child.process_id(),
        });
        let info = TerminalSession {
            id: Uuid::new_v4().to_string(),
            repository_id: repository_id.to_owned(),
            title,
            cwd: cwd.to_string_lossy().into_owned(),
            command: display,
            kind,
            status: SessionStatus::Running,
        };
        sessions.insert(
            info.id.clone(),
            SessionEntry {
                info: info.clone(),
                #[cfg(unix)]
                leader: process.pid.and_then(|pid| libc::pid_t::try_from(pid).ok()),
                process: Some(process),
            },
        );
        drop(sessions);

        let (sender, receiver) = mpsc::sync_channel(8);
        let waiter = sender.clone();
        std::thread::spawn(move || {
            let outcome = child.wait().map(|status| status.exit_code()).map_err(fault);
            let _ = waiter.send(PtyMessage::Exited(outcome));
        });
        std::thread::spawn(move || read_output(reader, sender));
        let id = info.id.clone();
        let follow_process =
            kind == TerminalKind::Shell && cfg!(any(target_os = "macos", target_os = "linux"));
        let sessions = Arc::clone(&self.sessions);
        std::thread::spawn(move || stream_output(&id, &sessions, receiver, emit, follow_process));
        Ok(info)
    }

    pub fn write(&self, repository_id: &str, session_id: &str, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() > 32 * 1024 {
            return Err("터미널 입력 한 번에 최대 32KB를 전달할 수 있습니다.".into());
        }
        let process = self.running_process(repository_id, session_id)?;
        let mut writer = process.writer.lock().map_err(fault)?;
        writer
            .write_all(bytes)
            .and_then(|_| writer.flush())
            .map_err(fault)
    }

    pub fn resize(
        &self,
        repository_id: &str,
        session_id: &str,
        cols: u16,
        rows: u16,
    ) -> Result<(), String> {
        let process = self.running_process(repository_id, session_id)?;
        let master = process.master.lock().map_err(fault)?;
        master.resize(size(cols, rows)?).map_err(fault)
    }

    pub fn close(&self, repository_id: &str, session_id: &str) -> Result<(), String> {
        let mut sessions = self.sessions.lock().map_err(fault)?;
        if !sessions
            .get(session_id)
            .is_some_and(|entry| entry.info.repository_id == repository_id)
        {
            return Err("이 프로젝트에서 해당 터미널을 찾을 수 없습니다.".into());
        }
        let entry = sessions
            .remove(session_id)
            .expect("validated terminal session");
        self.remember_retiring_agent(&entry);
        let process = entry.process;
        drop(sessions);
        if let Some(process) = process {
            process.terminate();
        }
        Ok(())
    }

    pub fn list(&self, repository_id: &str) -> Vec<TerminalSession> {
        let sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        sessions
            .values()
            .filter(|entry| entry.info.repository_id == repository_id)
            .map(|entry| entry.info.clone())
            .collect()
    }

    pub fn has_agent_in(&self, cwd: &Path) -> bool {
        let sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if sessions.values().any(|entry| {
            if !entry.info.kind.is_agent() || Path::new(&entry.info.cwd) != cwd {
                return false;
            }
            if entry.process.is_some() {
                return true;
            }
            #[cfg(unix)]
            if entry.leader.is_some_and(agent_session_alive) {
                return true;
            }
            false
        }) {
            return true;
        }
        #[cfg(unix)]
        {
            let mut retiring = self
                .retiring_agents
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            retiring.retain(|(_, leader)| agent_session_alive(*leader));
            retiring.iter().any(|(root, _)| root == cwd)
        }
        #[cfg(not(unix))]
        false
    }

    fn remember_retiring_agent(&self, _entry: &SessionEntry) {
        #[cfg(unix)]
        if let Some(leader) = _entry.leader.filter(|_| _entry.info.kind.is_agent()) {
            let mut retiring = self
                .retiring_agents
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            retiring.retain(|(_, leader)| agent_session_alive(*leader));
            if agent_session_alive(leader) {
                retiring.push((PathBuf::from(&_entry.info.cwd), leader));
            }
        }
    }

    pub fn has_running(&self) -> bool {
        self.sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .values()
            .any(|entry| entry.process.is_some())
    }

    pub fn close_repository(&self, repository_id: &str) {
        self.close_matching(|entry| entry.info.repository_id == repository_id);
    }

    pub fn close_all(&self) {
        self.close_matching(|_| true);
    }

    fn close_matching(&self, matches: impl Fn(&SessionEntry) -> bool) {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut processes = Vec::new();
        sessions.retain(|_, entry| {
            if !matches(entry) {
                return true;
            }
            self.remember_retiring_agent(entry);
            processes.extend(entry.process.take());
            false
        });
        drop(sessions);
        for process in processes {
            process.terminate();
        }
    }

    fn running_process(
        &self,
        repository_id: &str,
        session_id: &str,
    ) -> Result<Arc<Process>, String> {
        self.sessions
            .lock()
            .map_err(fault)?
            .get(session_id)
            .filter(|entry| entry.info.repository_id == repository_id)
            .and_then(|entry| entry.process.clone())
            .ok_or_else(|| "실행 중인 터미널을 찾을 수 없습니다.".into())
    }
}

#[cfg(unix)]
fn agent_session_alive(leader: libc::pid_t) -> bool {
    session_members(leader).is_none_or(|members| !members.is_empty())
}

impl Drop for TerminalManager {
    fn drop(&mut self) {
        self.close_all();
    }
}

fn size(cols: u16, rows: u16) -> Result<PtySize, String> {
    if !(2..=1000).contains(&cols) || !(1..=1000).contains(&rows) {
        return Err("터미널 창 크기가 범위를 벗어났습니다.".into());
    }
    Ok(PtySize {
        cols,
        rows,
        pixel_width: 0,
        pixel_height: 0,
    })
}

fn fault(error: impl std::fmt::Display) -> String {
    format!("터미널 처리 중 오류가 발생했습니다. {error}")
}

enum PtyMessage {
    Bytes(Vec<u8>),
    Closed,
    Failed(String),
    Exited(Result<u32, String>),
}

fn read_output(mut reader: impl Read, sender: mpsc::SyncSender<PtyMessage>) {
    let mut buffer = [0; CHUNK_BYTES];
    loop {
        let data = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => PtyMessage::Bytes(buffer[..count].to_vec()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                let _ = sender.send(PtyMessage::Failed(fault(error)));
                return;
            }
        };
        if sender.send(data).is_err() {
            return;
        }
    }
    let _ = sender.send(PtyMessage::Closed);
}

fn stream_output(
    id: &str,
    sessions: &Sessions,
    receiver: mpsc::Receiver<PtyMessage>,
    emit: impl Fn(TerminalEvent) -> bool,
    follow_process: bool,
) {
    let mut batch = Vec::with_capacity(BATCH_BYTES);
    let mut batch_deadline: Option<Instant> = None;
    let mut exit_deadline: Option<Instant> = None;
    let mut exit: Option<Result<u32, String>> = None;
    let mut reader_closed = false;
    let mut terminate = false;
    let mut title_deadline = follow_process.then(Instant::now);

    loop {
        let deadline = [batch_deadline, exit_deadline, title_deadline]
            .into_iter()
            .flatten()
            .min();
        let message = match deadline {
            Some(deadline) => {
                receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            }
            None => receiver
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        match message {
            Ok(PtyMessage::Bytes(bytes)) => {
                batch.extend(bytes);
                batch_deadline.get_or_insert_with(|| Instant::now() + BATCH_TIME);
            }
            Ok(PtyMessage::Closed) => reader_closed = true,
            Ok(PtyMessage::Failed(error)) => {
                exit = Some(Err(error));
                reader_closed = true;
                terminate = true;
            }
            Ok(PtyMessage::Exited(result)) => {
                exit = Some(result);
                exit_deadline = Some(Instant::now() + EXIT_DRAIN_TIME);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                exit.get_or_insert_with(|| Err("터미널 연결이 끊겼습니다.".into()));
                reader_closed = true;
            }
        }
        let now = Instant::now();
        let finished =
            exit.is_some() && (reader_closed || exit_deadline.is_some_and(|end| end <= now));
        if !batch.is_empty()
            && (finished
                || batch.len() >= BATCH_BYTES
                || batch_deadline.is_some_and(|end| end <= now))
        {
            let delivered = emit(TerminalEvent::Output {
                session_id: id.into(),
                data: BASE64.encode(&batch),
            });
            batch.clear();
            batch_deadline = None;
            if !delivered {
                terminate = true;
                exit = Some(Err("터미널 출력 연결이 끊겼습니다.".into()));
                break;
            }
        }
        if finished {
            break;
        }
        if exit.is_none() && title_deadline.is_some_and(|end| end <= now) {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            if let Some(title) = refresh_title(id, sessions) {
                emit(TerminalEvent::Title {
                    session_id: id.into(),
                    title,
                });
            }
            title_deadline = Some(Instant::now() + TITLE_REFRESH_TIME);
        } else if exit.is_some() {
            title_deadline = None;
        }
    }

    let result = exit.unwrap_or_else(|| Err("터미널 세션이 종료되었습니다.".into()));
    let process = {
        let mut sessions = sessions.lock().unwrap_or_else(|error| error.into_inner());
        let Some(entry) = sessions.get_mut(id) else {
            return;
        };
        entry.info.status = if result.is_ok() {
            SessionStatus::Exited
        } else {
            SessionStatus::Error
        };
        entry.process.take()
    };
    if let Some(process) = process {
        if terminate {
            process.terminate();
        }
        process.stop_reader.stop();
    }

    let event = match result {
        Ok(code) => TerminalEvent::Exit {
            session_id: id.into(),
            code,
        },
        Err(message) => TerminalEvent::Error {
            session_id: id.into(),
            message,
        },
    };
    emit(event);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn refresh_title(id: &str, sessions: &Sessions) -> Option<String> {
    let process = sessions.lock().ok()?.get(id)?.process.clone()?;
    let title = process.foreground_name()?;
    let mut sessions = sessions.lock().ok()?;
    let entry = sessions.get_mut(id)?;
    if entry.info.title == title
        || !entry
            .process
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, &process))
    {
        return None;
    }
    entry.info.title = title.clone();
    Some(title)
}
