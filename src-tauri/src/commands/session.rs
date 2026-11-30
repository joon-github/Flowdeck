use crate::{session, state::Workspace};
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub fn session_fork_capabilities() -> Vec<session::ForkCapability> {
    session::capabilities()
}

#[tauri::command]
pub async fn session_plan_fork(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    request: session::ForkRequest,
) -> Result<session::ForkPlan, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    let path_env = state.path_env().to_os_string();
    let store = app.path().app_data_dir().map_err(|error| error.to_string())?;
    session::plan(&store, &repository_id, &repo.root_path, &path_env, request).await
}

#[tauri::command]
pub fn session_attach_fork(app: AppHandle, fork_id: String, terminal_id: String) -> Result<session::ForkRecord, String> {
    let store = app.path().app_data_dir().map_err(|error| error.to_string())?;
    session::attach(&store, &fork_id, &terminal_id)
}

#[tauri::command]
pub fn session_note_fork_session(app: AppHandle, fork_id: String, session_id: String) -> Result<session::ForkRecord, String> {
    let store = app.path().app_data_dir().map_err(|error| error.to_string())?;
    session::note_session(&store, &fork_id, &session_id, "inferred")
}

#[tauri::command]
pub fn session_fork_lineage(app: AppHandle, repository_id: String) -> Result<Vec<session::ForkRecord>, String> {
    let store = app.path().app_data_dir().map_err(|error| error.to_string())?;
    session::lineage(&store, &repository_id)
}
