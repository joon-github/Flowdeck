use crate::{context, state::Workspace};
use serde::Deserialize;
use std::path::PathBuf;
use tauri::{AppHandle, Manager, State};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitRequest {
    #[serde(flatten)]
    options: context::HandoffOptions,
    markdown: String,
    preview_edited: bool,
    confirmed: bool,
}

#[tauri::command]
pub async fn context_list_sessions(
    state: State<'_, Workspace>,
    repository_id: String,
    provider: String,
) -> Result<Vec<context::SessionChoice>, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    tokio::task::spawn_blocking(move || context::list_sessions(&repo.root_path, &provider))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn context_preview_handoff(
    state: State<'_, Workspace>,
    repository_id: String,
    options: context::HandoffOptions,
) -> Result<context::HandoffPreview, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    let path_env = state.path_env().to_os_string();
    context::preview(&repo.root_path, &path_env, &options).await
}

#[tauri::command]
pub async fn context_commit_handoff(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    request: CommitRequest,
) -> Result<context::HandoffCommit, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    let path_env = state.path_env().to_os_string();
    let store = handoff_store(&app)?;
    context::commit(
        &store,
        &repo.root_path,
        &path_env,
        &request.options,
        &request.markdown,
        request.preview_edited,
        request.confirmed,
    )
    .await
}

#[tauri::command]
pub async fn context_save_current(
    state: State<'_, Workspace>,
    repository_id: String,
    provider: String,
    path: String,
) -> Result<(), String> {
    let repo = state.repository(&repository_id)?.snapshot();
    let path_env = state.path_env().to_os_string();
    context::save_current(&repo.root_path, &path_env, &provider, std::path::Path::new(&path)).await
}

#[tauri::command]
pub async fn context_delete_handoff(app: AppHandle, handoff_id: String) -> Result<(), String> {
    let store = handoff_store(&app)?;
    tokio::task::spawn_blocking(move || context::delete_handoff(&store, &handoff_id))
        .await
        .map_err(|error| error.to_string())?
}

fn handoff_store(app: &AppHandle) -> Result<PathBuf, String> {
    let directory = app.path().app_data_dir().map_err(|error| error.to_string())?;
    std::fs::create_dir_all(directory.join("handoffs")).map_err(|error| error.to_string())?;
    directory.canonicalize().map_err(|error| error.to_string())
}
