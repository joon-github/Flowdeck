use crate::{
    ai::{self, GenerateRequest, GenerateResponse, PullTask},
    git::{
        self,
        pull_requests::{
            self, CreateRequest, GitHub, LocalBranch, MergeMethod, Patch, PullList, Remote,
            ReviewEvent,
        },
    },
    repository::Repository,
    state::Workspace,
};
use serde::Deserialize;
use serde_json::Value;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

async fn repository(state: &Workspace, id: &str) -> Result<Repository, String> {
    let repo = state.repository(id)?.snapshot();
    let (root, git_dir, common) = git::discover(&repo.root_path, state.path_env()).await?;
    if root != repo.root_path || git_dir != repo.git_dir || common != repo.common_git_dir {
        return Err("저장소 위치가 바뀌었습니다. 프로젝트를 다시 등록하세요.".into());
    }
    Ok(repo)
}

#[tauri::command]
pub async fn pr_remotes(
    state: State<'_, Workspace>,
    repository_id: String,
) -> Result<Vec<Remote>, String> {
    let repo = repository(&state, &repository_id).await?;
    pull_requests::remotes(&repo.root_path, state.path_env()).await
}

#[tauri::command]
pub async fn pr_list(
    state: State<'_, Workspace>,
    repository_id: String,
    remote: String,
    filter: String,
) -> Result<PullList, String> {
    let repo = repository(&state, &repository_id).await?;
    GitHub::resolve(&repo.root_path, state.path_env(), &remote)
        .await?
        .list(&filter)
        .await
}

#[tauri::command]
pub async fn pr_local(
    state: State<'_, Workspace>,
    repository_id: String,
    remote: String,
) -> Result<LocalBranch, String> {
    let repo = repository(&state, &repository_id).await?;
    GitHub::resolve(&repo.root_path, state.path_env(), &remote)
        .await?
        .local()
        .await
}

#[tauri::command]
pub async fn pr_detail(
    state: State<'_, Workspace>,
    repository_id: String,
    remote: String,
    number: u32,
) -> Result<Value, String> {
    let repo = repository(&state, &repository_id).await?;
    GitHub::resolve(&repo.root_path, state.path_env(), &remote)
        .await?
        .detail(number)
        .await
}

#[tauri::command]
pub async fn pr_diff(
    state: State<'_, Workspace>,
    repository_id: String,
    remote: String,
    number: u32,
    oid: String,
) -> Result<Patch, String> {
    let repo = repository(&state, &repository_id).await?;
    GitHub::resolve(&repo.root_path, state.path_env(), &remote)
        .await?
        .diff(number, &oid)
        .await
}

#[tauri::command]
pub async fn pr_open(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    remote: String,
    number: u32,
) -> Result<(), String> {
    let repo = repository(&state, &repository_id).await?;
    let url = GitHub::resolve(&repo.root_path, state.path_env(), &remote)
        .await?
        .url(number)?;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn pr_create(
    state: State<'_, Workspace>,
    repository_id: String,
    remote: String,
    request: CreateRequest,
) -> Result<u32, String> {
    let repo = repository(&state, &repository_id).await?;
    GitHub::resolve(&repo.root_path, state.path_env(), &remote)
        .await?
        .create(request)
        .await
}

#[tauri::command]
pub async fn pr_publish(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    remote: String,
    head: String,
    oid: String,
) -> Result<(), String> {
    let path = state.path_env();
    super::git::mutate(&app, &state, &repository_id, true, |repo| async move {
        GitHub::resolve(&repo.root_path, path, &remote)
            .await?
            .publish_source(&head, &oid)
            .await
    })
    .await
}

#[tauri::command]
pub async fn pr_post_review(
    state: State<'_, Workspace>,
    repository_id: String,
    remote: String,
    number: u32,
    oid: String,
    event: ReviewEvent,
    body: String,
) -> Result<(), String> {
    let repo = repository(&state, &repository_id).await?;
    GitHub::resolve(&repo.root_path, state.path_env(), &remote)
        .await?
        .review(number, &oid, event, &body)
        .await
}

#[tauri::command]
pub async fn pr_merge(
    state: State<'_, Workspace>,
    repository_id: String,
    remote: String,
    number: u32,
    oid: String,
    method: MergeMethod,
) -> Result<(), String> {
    let repo = repository(&state, &repository_id).await?;
    GitHub::resolve(&repo.root_path, state.path_env(), &remote)
        .await?
        .merge(number, &oid, method)
        .await
}

#[derive(Deserialize)]
pub struct DraftSource {
    base: String,
    head: String,
    oid: String,
}

#[tauri::command]
pub async fn pr_ai_draft(
    state: State<'_, Workspace>,
    repository_id: String,
    remote: String,
    source: DraftSource,
    request: GenerateRequest,
) -> Result<GenerateResponse, String> {
    let repo = repository(&state, &repository_id).await?;
    let path = state.path_env();
    let target = GitHub::resolve(&repo.root_path, path, &remote).await?;
    let patch = target
        .local_patch(&source.base, &source.head, &source.oid)
        .await?;
    ai::generate_pull_request(path, &repository_id, request, PullTask::Draft, patch).await
}

#[tauri::command]
pub async fn pr_ai_review(
    state: State<'_, Workspace>,
    repository_id: String,
    remote: String,
    number: u32,
    oid: String,
    request: GenerateRequest,
) -> Result<GenerateResponse, String> {
    let repo = repository(&state, &repository_id).await?;
    let path = state.path_env();
    let target = GitHub::resolve(&repo.root_path, path, &remote).await?;
    let patch = target.diff(number, &oid).await?;
    let result =
        ai::generate_pull_request(path, &repository_id, request, PullTask::Review, patch).await?;
    if result.status == "completed" {
        target.check_remote_head(number, &oid).await?;
    }
    Ok(result)
}
