use crate::terminal::{CommandConfiguration, TerminalEvent, TerminalKind, TerminalManager};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    ffi::OsString,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

#[cfg(test)]
mod tests;

const OWNER: &str = "mobile";
pub const MAX_SESSIONS: usize = 8;
const BUFFER_BYTES: usize = 256 * 1024;
const READ_BYTES: usize = 48 * 1024;
const INPUT_BYTES: usize = 8 * 1024;
pub const HOME_PLACE: &str = "home";

pub struct Place {
    pub id: String,
    pub name: String,
    pub cwd: PathBuf,
    pub path_env: OsString,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceSummary {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Running,
    Exited,
    Error,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    id: String,
    place_id: String,
    place_name: String,
    title: String,
    status: Status,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Chunk {
    data: String,
    offset: u64,
    reset: bool,
    status: Status,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

impl Chunk {
    pub fn is_empty(&self) -> bool {
        self.data.is_empty() && !self.reset && self.status == Status::Running
    }

    pub fn offset(&self) -> u64 {
        self.offset
    }

    pub fn running(&self) -> bool {
        self.status == Status::Running
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenRequest {
    pub place: String,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InputRequest {
    pub id: String,
    pub data: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResizeRequest {
    pub id: String,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloseRequest {
    pub id: String,
}

struct Output {
    view: SessionView,
    start: u64,
    data: VecDeque<u8>,
    code: Option<u32>,
    message: Option<String>,
}

struct Feed {
    output: Mutex<Output>,
    changed: watch::Sender<u64>,
}

impl Feed {
    fn record(&self, event: TerminalEvent) {
        {
            let mut output = self.output.lock().unwrap();
            match event {
                TerminalEvent::Output { data, .. } => {
                    let Ok(bytes) = BASE64.decode(data) else {
                        return;
                    };
                    output.data.extend(bytes);
                    let excess = output.data.len().saturating_sub(BUFFER_BYTES);
                    output.data.drain(..excess);
                    output.start += excess as u64;
                }
                TerminalEvent::Title { title, .. } => output.view.title = title,
                TerminalEvent::Exit { code, .. } => {
                    output.view.status = Status::Exited;
                    output.code = Some(code);
                }
                TerminalEvent::Error { message, .. } => {
                    output.view.status = Status::Error;
                    output.message = Some(message);
                }
            }
        }
        self.changed.send_modify(|revision| *revision += 1);
    }

    fn read(&self, offset: u64) -> Chunk {
        let output = self.output.lock().unwrap();
        let end = output.start + output.data.len() as u64;
        let reset = offset < output.start || offset > end;
        let from = if reset { output.start } else { offset };
        let skip = (from - output.start) as usize;
        let bytes: Vec<u8> = output
            .data
            .iter()
            .skip(skip)
            .take(READ_BYTES)
            .copied()
            .collect();
        Chunk {
            offset: from + bytes.len() as u64,
            data: BASE64.encode(&bytes),
            reset,
            status: output.view.status,
            title: output.view.title.clone(),
            code: output.code,
            message: output.message.clone(),
        }
    }
}

#[derive(Default)]
struct Sessions {
    epoch: u64,
    feeds: Vec<(String, Arc<Feed>)>,
}

#[derive(Default)]
pub struct MobileTerminals {
    manager: TerminalManager,
    sessions: Mutex<Sessions>,
    program: Option<CommandConfiguration>,
}

impl MobileTerminals {
    #[cfg(test)]
    pub(super) fn with_program(program: CommandConfiguration) -> Self {
        Self {
            program: Some(program),
            ..Self::default()
        }
    }

    pub fn close_all(&self) {
        self.sessions.lock().unwrap().feeds.clear();
        self.manager.close_all();
    }

    // Sessions belong to one paired phone and its terminal permission. A new
    // epoch means either changed, so nothing from before may stay reachable.
    fn current(&self, epoch: u64) -> std::sync::MutexGuard<'_, Sessions> {
        let mut sessions = self.sessions.lock().unwrap();
        if sessions.epoch != epoch {
            sessions.epoch = epoch;
            if !sessions.feeds.is_empty() {
                sessions.feeds.clear();
                self.manager.close_all();
            }
        }
        sessions
    }

    fn feed(&self, epoch: u64, id: &str) -> Result<Arc<Feed>, String> {
        self.current(epoch)
            .feeds
            .iter()
            .find(|(feed, _)| feed == id)
            .map(|(_, feed)| feed.clone())
            .ok_or_else(|| "터미널을 찾을 수 없습니다. 새 터미널을 여세요.".into())
    }

    pub fn list(&self, epoch: u64) -> Vec<SessionView> {
        self.current(epoch)
            .feeds
            .iter()
            .map(|(_, feed)| feed.output.lock().unwrap().view.clone())
            .collect()
    }

    pub fn open(
        &self,
        epoch: u64,
        place: Place,
        cols: u16,
        rows: u16,
    ) -> Result<SessionView, String> {
        let mut sessions = self.current(epoch);
        // Shells that already ended only keep their last output, so they make room for a new one.
        if sessions.feeds.len() >= MAX_SESSIONS {
            let ended: Vec<String> = sessions
                .feeds
                .iter()
                .filter(|(_, feed)| feed.output.lock().unwrap().view.status != Status::Running)
                .map(|(id, _)| id.clone())
                .collect();
            sessions.feeds.retain(|(id, _)| !ended.contains(id));
            for id in &ended {
                let _ = self.manager.close(OWNER, id);
            }
        }
        if sessions.feeds.len() >= MAX_SESSIONS {
            return Err(format!(
                "터미널은 최대 {MAX_SESSIONS}개까지 열 수 있습니다. 사용하지 않는 터미널을 닫으세요."
            ));
        }
        let feed = Arc::new(Feed {
            output: Mutex::new(Output {
                view: SessionView {
                    id: String::new(),
                    place_id: place.id,
                    place_name: place.name,
                    title: String::new(),
                    status: Status::Running,
                },
                start: 0,
                data: VecDeque::new(),
                code: None,
                message: None,
            }),
            changed: watch::channel(0).0,
        });
        let (kind, program) = match &self.program {
            Some(program) => (TerminalKind::Custom, Some(program.clone())),
            None => (TerminalKind::Shell, None),
        };
        let recorder = feed.clone();
        let session = self.manager.start(
            OWNER,
            &place.cwd,
            &place.path_env,
            kind,
            program,
            cols,
            rows,
            move |event| {
                recorder.record(event);
                true
            },
        )?;
        let view = {
            let mut output = feed.output.lock().unwrap();
            output.view.id = session.id.clone();
            if output.view.title.is_empty() {
                output.view.title = session.title;
            }
            output.view.clone()
        };
        sessions.feeds.push((session.id, feed));
        Ok(view)
    }

    pub fn write(&self, epoch: u64, request: &InputRequest) -> Result<(), String> {
        if request.data.is_empty() || request.data.len() > INPUT_BYTES {
            return Err("터미널 입력은 한 번에 8KB까지 보낼 수 있습니다.".into());
        }
        self.feed(epoch, &request.id)?;
        self.manager
            .write(OWNER, &request.id, request.data.as_bytes())
    }

    pub fn resize(&self, epoch: u64, request: &ResizeRequest) -> Result<(), String> {
        self.feed(epoch, &request.id)?;
        self.manager
            .resize(OWNER, &request.id, request.cols, request.rows)
    }

    pub fn close(&self, epoch: u64, request: &CloseRequest) -> Result<(), String> {
        let mut sessions = self.current(epoch);
        let index = sessions
            .feeds
            .iter()
            .position(|(id, _)| *id == request.id)
            .ok_or("터미널을 찾을 수 없습니다.")?;
        sessions.feeds.remove(index);
        drop(sessions);
        self.manager.close(OWNER, &request.id)
    }

    pub fn read(
        &self,
        epoch: u64,
        id: &str,
        offset: u64,
    ) -> Result<(Chunk, watch::Receiver<u64>), String> {
        let feed = self.feed(epoch, id)?;
        // Subscribe before reading so output that lands in between still wakes the poll.
        let updates = feed.changed.subscribe();
        Ok((feed.read(offset), updates))
    }
}
