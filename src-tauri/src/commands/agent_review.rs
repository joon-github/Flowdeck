use crate::{
    git::{self, review_renames::review_renames},
    repository::Repository,
    state::Workspace,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Manager, State};
use uuid::Uuid;

#[cfg(test)]
mod tests;

const MAX_COMMENTS: usize = 1_000;
const MAX_STORE_BYTES: usize = 4 * 1_024 * 1_024;
const MAX_PATH_BYTES: usize = 4_096;
const STORE_SIZE_ERROR: &str = "검토 코멘트가 저장 한도를 초과했습니다.";
static STORE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReviewComment {
    id: String,
    repository_id: String,
    worktree_path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<String>,
    file_path: String,
    source: ReviewSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff_side: Option<DiffSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff_type: Option<DiffType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    original_path: Option<String>,
    start_line: u32,
    end_line: u32,
    selected_code: String,
    surrounding_context: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    before_context: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after_context: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_content_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    comment: String,
    status: ReviewStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_session_id: Option<String>,
    created_at: u64,
    updated_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    location_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    current_start_line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    current_end_line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stale: Option<bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum ReviewSource {
    Diff,
    Editor,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum DiffSide {
    Original,
    Modified,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum DiffType {
    Staged,
    Unstaged,
    Untracked,
    Commit,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum ReviewStatus {
    Draft,
    Dispatched,
    Resolved,
    Outdated,
}

#[tauri::command]
pub async fn agent_review_load(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
) -> Result<Vec<AgentReviewComment>, String> {
    let repository = state.repository(&repository_id)?.snapshot();
    let directory = storage_directory(&app)?;
    tokio::task::spawn_blocking(move || load_comments(&directory, &repository))
        .await
        .map_err(|error| format!("검토 코멘트를 불러올 수 없습니다. {error}"))?
}

#[tauri::command]
pub async fn agent_review_save(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    comments: Vec<AgentReviewComment>,
) -> Result<(), String> {
    let repository = state.repository(&repository_id)?.snapshot();
    let directory = storage_directory(&app)?;
    tokio::task::spawn_blocking(move || save_comments(&directory, &repository, &comments))
        .await
        .map_err(|error| format!("검토 코멘트를 저장할 수 없습니다. {error}"))?
}

#[tauri::command]
pub async fn agent_review_renames(
    state: State<'_, Workspace>,
    repository_id: String,
    base_commit: String,
    head: String,
) -> Result<Vec<(String, String)>, String> {
    let repository = state.repository(&repository_id)?.snapshot();
    review_renames(&repository.root_path, state.path_env(), &base_commit, &head).await
}

fn storage_directory(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|path| path.join("agent-review"))
        .map_err(|error| format!("검토 코멘트 저장 경로를 찾을 수 없습니다. {error}"))
}

fn repository_file(directory: &Path, repository: &Repository) -> Result<PathBuf, String> {
    let id =
        Uuid::parse_str(&repository.id).map_err(|_| "등록된 프로젝트 ID가 올바르지 않습니다.")?;
    Ok(directory.join(format!("{id}.json")))
}

fn load_comments(
    directory: &Path,
    repository: &Repository,
) -> Result<Vec<AgentReviewComment>, String> {
    let _lock = STORE_LOCK
        .lock()
        .map_err(|_| "검토 코멘트 저장소에 접근할 수 없습니다.")?;
    let path = repository_file(directory, repository)?;
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("검토 코멘트를 불러올 수 없습니다. {error}")),
    };
    let mut bytes = Vec::new();
    file.take((MAX_STORE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("검토 코멘트를 불러올 수 없습니다. {error}"))?;
    if bytes.len() > MAX_STORE_BYTES {
        return Err(STORE_SIZE_ERROR.into());
    }
    let comments: Vec<AgentReviewComment> = serde_json::from_slice(&bytes)
        .map_err(|error| format!("검토 코멘트 저장 형식이 올바르지 않습니다. {error}"))?;
    validate_comments(repository, &comments)?;
    Ok(comments)
}

fn save_comments(
    directory: &Path,
    repository: &Repository,
    comments: &[AgentReviewComment],
) -> Result<(), String> {
    validate_comments(repository, comments)?;
    let mut bytes = ReviewBuffer(Vec::new());
    serde_json::to_writer(&mut bytes, comments).map_err(|_| STORE_SIZE_ERROR)?;
    let _lock = STORE_LOCK
        .lock()
        .map_err(|_| "검토 코멘트 저장소에 접근할 수 없습니다.")?;
    let path = repository_file(directory, repository)?;
    write_comments(directory, &path, &bytes.0)
        .map_err(|error| format!("검토 코멘트를 저장할 수 없습니다. {error}"))
}

struct ReviewBuffer(Vec<u8>);

impl Write for ReviewBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_STORE_BYTES - self.0.len() {
            return Err(io::Error::other(STORE_SIZE_ERROR));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn validate_comments(
    repository: &Repository,
    comments: &[AgentReviewComment],
) -> Result<(), String> {
    if comments.len() > MAX_COMMENTS {
        return Err(STORE_SIZE_ERROR.into());
    }
    let mut ids = HashSet::with_capacity(comments.len());
    for entry in comments {
        if entry.repository_id != repository.id
            || !repository.root_path.is_absolute()
            || entry.worktree_path != repository.root_path
        {
            return Err("검토 코멘트의 프로젝트 경로가 올바르지 않습니다.".into());
        }
        if entry.id.trim().is_empty() || entry.id.len() > 256 || !ids.insert(&entry.id) {
            return Err("검토 코멘트 ID가 올바르지 않습니다.".into());
        }
        for path in [
            Some(entry.file_path.as_str()),
            entry.original_path.as_deref(),
            entry.location_path.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            validate_path(path)?;
        }
        if entry.start_line == 0
            || entry.end_line < entry.start_line
            || entry.current_start_line == Some(0)
            || entry.current_end_line == Some(0)
            || entry
                .current_start_line
                .zip(entry.current_end_line)
                .is_some_and(|(start, end)| end < start)
        {
            return Err("검토 코멘트의 줄 범위가 올바르지 않습니다.".into());
        }
    }
    Ok(())
}

fn validate_path(path: &str) -> Result<(), String> {
    if path.len() > MAX_PATH_BYTES
        || cfg!(windows) && path.contains(':')
        || git::validate_path(path).is_err()
    {
        return Err("검토 코멘트에는 프로젝트 안의 상대 파일 경로를 사용하세요.".into());
    }
    Ok(())
}

fn write_comments(directory: &Path, destination: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        builder.mode(0o700);
        options.mode(0o600);
    }
    builder.create(directory)?;
    let temporary = destination.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let mut file = options.open(&temporary)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&temporary, destination));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
