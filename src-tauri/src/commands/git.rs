use crate::{
    git::{self, Branch, DiffKind, GitDiff, GitOperation, GitStatus, OperationResult},
    git::{
        conflict::{self, ConflictData, ConflictResolution},
        management::{self, StashAction, StashEntry, WorktreeEntry},
        partial,
    },
    repository::Repository,
    state::Workspace,
};
use serde::Serialize;
use std::{future::Future, path::{Path, PathBuf}};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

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
    let path_env = state.path_env();
    mutate(&app, &state, &repository_id, false, |repo| async move {
        git::operate(&repo.root_path, path_env, operation).await
    }).await
}

pub(super) async fn mutate<T, F, Task>(
    app: &AppHandle,
    state: &Workspace,
    repository_id: &str,
    shared: bool,
    operation: F,
) -> Result<T, String>
where
    F: FnOnce(Repository) -> Task,
    Task: Future<Output = Result<T, String>>,
{
    let entry = state.repository(repository_id)?;
    let repo = entry.snapshot();
    let shared_lock = shared.then(|| state.shared_operation(&repo.common_git_dir));
    let shared_guard = match &shared_lock {
        Some(lock) => Some(lock.lock().await),
        None => None,
    };
    let lock = entry.operation.lock().await;
    let (root, git_dir, common_git_dir) = git::discover(&repo.root_path, state.path_env()).await?;
    if root != repo.root_path || git_dir != repo.git_dir || common_git_dir != repo.common_git_dir {
        return Err("저장소 위치가 바뀌었습니다. 프로젝트를 다시 등록하세요.".into());
    }
    let event = OperationEvent { repository_id };
    let _ = app.emit("git:operation-started", event.clone());
    let result = operation(repo).await;
    drop(lock);
    drop(shared_guard);
    let _ = state.refresh(&entry, app).await;
    let _ = app.emit("git:operation-finished", event);
    result
}

#[tauri::command]
pub async fn git_history(
    state: State<'_, Workspace>,
    repository_id: String,
    graph: Option<bool>,
) -> Result<Vec<git::Commit>, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    git::history(&repo.root_path, state.path_env(), 80, graph.unwrap_or_default()).await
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

#[tauri::command]
pub async fn git_apply_partial(
    app: AppHandle, state: State<'_, Workspace>, repository_id: String, path: String,
    original_path: Option<String>, kind: DiffKind, snapshot: String, hunk: usize,
    lines: Option<Vec<usize>>,
) -> Result<(), String> {
    let path_env = state.path_env();
    mutate(&app, &state, &repository_id, false, |repo| async move {
        partial::apply(&repo.root_path, path_env, &path, original_path.as_deref(), kind, &snapshot, hunk, lines.as_deref()).await
    }).await
}

#[tauri::command]
pub async fn git_conflict(state: State<'_, Workspace>, repository_id: String, path: String) -> Result<ConflictData, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    conflict::inspect(&repo.root_path, state.path_env(), &path).await
}

#[tauri::command]
pub async fn git_conflict_resolve(
    app: AppHandle, state: State<'_, Workspace>, repository_id: String, path: String,
    snapshot: String, resolution: ConflictResolution,
) -> Result<(), String> {
    let path_env = state.path_env();
    mutate(&app, &state, &repository_id, false, |repo| async move {
        conflict::resolve(&repo.root_path, path_env, &path, &snapshot, resolution).await
    }).await
}

#[tauri::command]
pub async fn git_stashes(state: State<'_, Workspace>, repository_id: String) -> Result<Vec<StashEntry>, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    management::stash_list(&repo.root_path, state.path_env()).await
}

#[tauri::command]
pub async fn git_stash_change(
    app: AppHandle, state: State<'_, Workspace>, repository_id: String, action: StashAction,
) -> Result<(), String> {
    let path_env = state.path_env();
    mutate(&app, &state, &repository_id, true, |repo| async move {
        management::stash_change(&repo.root_path, path_env, action).await
    }).await
}

#[tauri::command]
pub async fn git_worktrees(state: State<'_, Workspace>, repository_id: String) -> Result<Vec<WorktreeEntry>, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    management::worktree_list(&repo.root_path, state.path_env()).await
}

#[tauri::command]
pub async fn git_worktree_create(
    app: AppHandle, state: State<'_, Workspace>, repository_id: String,
    parent: String, folder: String, branch: Option<String>, create_branch: bool,
) -> Result<PathBuf, String> {
    let path_env = state.path_env();
    mutate(&app, &state, &repository_id, true, |repo| async move {
        management::worktree_create(&repo.root_path, path_env, Path::new(&parent), &folder, branch.as_deref(), create_branch).await
    }).await
}

#[tauri::command]
pub async fn git_worktree_open(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    path: String,
) -> Result<(), String> {
    let repo = state.repository(&repository_id)?.snapshot();
    let target =
        management::worktree_directory(&repo.root_path, state.path_env(), Path::new(&path)).await?;
    app.opener()
        .open_path(target.to_string_lossy(), None::<&str>)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn git_worktree_remove(
    app: AppHandle, state: State<'_, Workspace>, repository_id: String, path: String,
) -> Result<(), String> {
    let _registration = state.registration.lock().await;
    let target = tokio::fs::canonicalize(path).await.map_err(|error| error.to_string())?;
    if state.repositories.read().unwrap().values().any(|entry| entry.snapshot().root_path == target) {
        return Err("열려 있는 Worktree 프로젝트를 닫은 뒤 삭제하세요.".into());
    }
    let path_env = state.path_env();
    mutate(&app, &state, &repository_id, true, |repo| async move {
        management::worktree_remove(&repo.root_path, path_env, &target).await
    }).await
}
