use crate::{
    state::Workspace,
    terminal::{
        self, AgentDetection, CommandConfiguration, TerminalEvent, TerminalKind, TerminalSession,
    },
};
use std::collections::HashMap;
use tauri::{AppHandle, State, ipc::Channel};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub async fn terminal_create(
    state: State<'_, Workspace>,
    repository_id: String,
    kind: TerminalKind,
    configuration: Option<CommandConfiguration>,
    cols: u16,
    rows: u16,
    stream: Channel<TerminalEvent>,
) -> Result<TerminalSession, String> {
    let _registration = state.registration.lock().await;
    let repo = state.repository(&repository_id)?.snapshot();
    state.terminals.create(
        &repo.id,
        &repo.root_path,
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
