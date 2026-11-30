use crate::{
    git::management::worktree_list,
    state::Workspace,
    terminal::{
        self, AgentDetection, CommandConfiguration, TerminalEvent, TerminalKind, TerminalSession,
    },
};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State, ipc::Channel};
use tauri_plugin_opener::OpenerExt;

async fn allowed_cwd(root: &Path, path_env: &OsStr, cwd: Option<String>) -> Result<PathBuf, String> {
    let root = tokio::fs::canonicalize(root).await.map_err(|error| error.to_string())?;
    let Some(cwd) = cwd.filter(|value| !value.trim().is_empty()) else { return Ok(root) };
    let cwd = tokio::fs::canonicalize(cwd).await.map_err(|error| error.to_string())?;
    if cwd == root { return Ok(cwd) }
    let listed = worktree_list(&root, path_env).await?;
    for entry in listed {
        if tokio::fs::canonicalize(&entry.path).await.ok().as_ref() == Some(&cwd) { return Ok(cwd) }
    }
    Err("터미널 작업 디렉터리가 이 저장소의 worktree가 아닙니다.".into())
}

#[tauri::command]
pub async fn terminal_create(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    kind: TerminalKind,
    configuration: Option<CommandConfiguration>,
    cols: u16,
    rows: u16,
    cwd: Option<String>,
    stream: Channel<TerminalEvent>,
) -> Result<TerminalSession, String> {
    let _registration = state.registration.lock().await;
    let repo = state.repository(&repository_id)?.snapshot();
    let cwd = allowed_cwd(&repo.root_path, state.path_env(), cwd).await?;
    if kind.is_agent() {
        if let Some(manager) = app.try_state::<crate::orchestration::Manager>() {
            if manager.reserves(&cwd) {
                return Err("같은 Worktree에서 실행 중인 Auto Agent 작업을 먼저 일시 중지하세요.".into());
            }
        } else if app.path().app_data_dir().is_ok_and(|path| crate::orchestration::journal_in_use(&path.join("auto-agent"))) {
            return Err("다른 GitWorkspace 창에서 Auto Agent 작업 저장소를 사용 중입니다.".into());
        }
    }
    state.terminals.create(
        &repo.id,
        &cwd,
        state.path_env(),
        kind,
        configuration,
        cols,
        rows,
        stream,
    )
}

#[tauri::command]
pub async fn terminal_write(
    state: State<'_, Workspace>,
    repository_id: String,
    session_id: String,
    bytes: Vec<u8>,
) -> Result<(), String> {
    state.terminals.write(&repository_id, &session_id, &bytes)
}

#[tauri::command]
pub async fn terminal_resize(
    state: State<'_, Workspace>,
    repository_id: String,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state
        .terminals
        .resize(&repository_id, &session_id, cols, rows)
}

#[tauri::command]
pub async fn terminal_close(
    state: State<'_, Workspace>,
    repository_id: String,
    session_id: String,
) -> Result<(), String> {
    state.terminals.close(&repository_id, &session_id)
}

#[tauri::command]
pub fn terminal_list(state: State<'_, Workspace>, repository_id: String) -> Vec<TerminalSession> {
    state.terminals.list(&repository_id)
}

#[tauri::command]
pub fn terminal_detect_agents(
    state: State<'_, Workspace>,
    configurations: HashMap<TerminalKind, CommandConfiguration>,
) -> Vec<AgentDetection> {
    terminal::detect_agents(state.path_env(), &configurations)
}

#[tauri::command]
pub fn terminal_install_docs(app: AppHandle, kind: TerminalKind) -> Result<(), String> {
    let url = match kind {
        TerminalKind::Cursor => "https://cursor.com/docs/cli/installation",
        TerminalKind::Codex => "https://developers.openai.com/codex/cli",
        TerminalKind::Claude => "https://code.claude.com/docs/en/setup",
        TerminalKind::Opencode => "https://opencode.ai/docs/",
        _ => return Err("공식 설치 문서가 없는 터미널 유형입니다.".into()),
    };
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}
