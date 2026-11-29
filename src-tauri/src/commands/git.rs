use crate::{
    git::{self, Branch, DiffKind, GitDiff, GitOperation, GitStatus, OperationResult},
    state::Workspace,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OperationEvent<'a> {
    repository_id: &'a str,
}

#[tauri::command]
pub async fn git_status(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
) -> Result<GitStatus, String> {
    let repo = state.repository(&repository_id)?;
    state.refresh(&repo, &app).await
}

#[tauri::command]
pub async fn git_diff(
    state: State<'_, Workspace>,
    repository_id: String,
    path: String,
    original_path: Option<String>,
    kind: DiffKind,
) -> Result<GitDiff, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    git::diff(
        &repo.root_path,
        state.path_env(),
        &path,
        original_path.as_deref(),
        kind,
    )
    .await
}

#[tauri::command]
pub async fn git_branches(
    state: State<'_, Workspace>,
    repository_id: String,
) -> Result<Vec<Branch>, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    git::branches(&repo.root_path, state.path_env()).await
}

#[tauri::command]
pub async fn git_remotes(
    state: State<'_, Workspace>,
    repository_id: String,
) -> Result<Vec<String>, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    git::remotes(&repo.root_path, state.path_env()).await
}

#[tauri::command]
pub async fn git_operate(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    operation: GitOperation,
) -> Result<OperationResult, String> {
    let entry = state.repository(&repository_id)?;
    let lock = entry.operation.lock().await;
    let repo = entry.snapshot();
    let discovered = git::discover(&repo.root_path, state.path_env()).await?;
    if (discovered.0, discovered.1, discovered.2)
        != (repo.root_path.clone(), repo.git_dir, repo.common_git_dir)
    {
        return Err("저장소 위치가 바뀌었습니다. 프로젝트를 다시 등록하세요.".into());
    }
    let event = OperationEvent {
        repository_id: &repository_id,
    };
    let _ = app.emit("git:operation-started", event.clone());
    let result = git::operate(&repo.root_path, state.path_env(), operation).await;
    drop(lock);
    let _ = state.refresh(&entry, &app).await;
    let _ = app.emit("git:operation-finished", event);
    result
}

#[tauri::command]
pub async fn git_history(
    state: State<'_, Workspace>,
    repository_id: String,
) -> Result<Vec<git::Commit>, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    git::history(&repo.root_path, state.path_env(), 80).await
}

#[tauri::command]
pub async fn git_history_files(
    state: State<'_, Workspace>,
    repository_id: String,
    hash: String,
) -> Result<Vec<git::HistoryFile>, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    git::history_files(&repo.root_path, state.path_env(), &hash).await
}

#[tauri::command]
pub async fn git_history_diff(
    state: State<'_, Workspace>,
    repository_id: String,
    hash: String,
    path: String,
    original_path: Option<String>,
) -> Result<GitDiff, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    git::history_diff(
        &repo.root_path,
        state.path_env(),
        &hash,
        &path,
        original_path.as_deref(),
    )
    .await
}
