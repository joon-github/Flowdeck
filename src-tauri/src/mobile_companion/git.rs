//! Source control for the paired phone. Reads go straight to Git; every change runs
//! through the desktop's own operation path, and only the operations listed here are
//! reachable, so nothing like a force push or hard reset can be sent from the phone.

use super::tasks::{private_paths, visible_text};
use crate::{
    ai::{self, GenerateRequest},
    commands::git::mutate,
    git::{
        self, DiffKind, GitDiff, GitOperation, GitStatus, PullStrategy, Resolution,
        management::{self, StashAction},
    },
    orchestration::Manager,
    repository::Repository,
    settings::STORE,
    state::Workspace,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path};
use tauri::{AppHandle, Manager as _};
use tauri_plugin_store::StoreExt;
use tokio::task::JoinSet;

#[cfg(test)]
mod tests;

const HISTORY_LIMIT: usize = 60;
const COMMIT_PROVIDERS: [&str; 3] = ["cursor", "claude", "codex"];

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Request {
    Repositories,
    Status { repository_id: String },
    Diff { repository_id: String, path: String, original_path: Option<String>, change: Change },
    Branches { repository_id: String },
    History { repository_id: String },
    Commit { repository_id: String, hash: String },
    CommitDiff { repository_id: String, hash: String, path: String, original_path: Option<String> },
    Stashes { repository_id: String },
    Operate { repository_id: String, operation: Operation },
    Stash { repository_id: String, action: Stash },
    Message { repository_id: String, scope: Scope, consent: bool },
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Change {
    Staged,
    Unstaged,
    Untracked,
    Conflict,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    Staged,
    All,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pull {
    FfOnly,
    Merge,
    Rebase,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    Continue,
    Skip,
    Abort,
}

/// What the phone may change. Destructive choices carry the confirmation the phone asked for.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Operation {
    Stage { path: String, original_path: Option<String> },
    Unstage { path: String, original_path: Option<String> },
    StageAll,
    UnstageAll,
    Discard { path: String, confirmed: bool },
    Commit { message: String, #[serde(default)] push: bool, #[serde(default)] all: bool },
    Push,
    Publish { remote: String, branch: String },
    Pull { strategy: Pull },
    Fetch,
    SwitchBranch { name: String, remote: bool },
    CreateBranch { name: String },
    DeleteBranch { name: String, confirmed: bool },
    Merge { reference: String, confirmed: bool },
    Resolve { resolution: Step, #[serde(default)] confirmed: bool },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Stash {
    Create { message: Option<String>, include_untracked: bool },
    Apply { selector: String, hash: String },
    Pop { selector: String, hash: String },
    Drop { selector: String, hash: String, confirmed: bool },
}

fn confirm(confirmed: bool, what: &str) -> Result<(), String> {
    if confirmed { Ok(()) } else { Err(format!("{what}을(를) 확인하세요.")) }
}

impl Operation {
    fn into_git(self) -> Result<GitOperation, String> {
        Ok(match self {
            Self::Stage { path, original_path } => GitOperation::Stage { path, original_path },
            Self::Unstage { path, original_path } => GitOperation::Unstage { path, original_path },
            Self::StageAll => GitOperation::StageAll,
            Self::UnstageAll => GitOperation::UnstageAll,
            Self::Discard { path, confirmed } => {
                confirm(confirmed, "변경 취소")?;
                GitOperation::Discard { path }
            }
            Self::Commit { message, push, all } => {
                if message.trim().is_empty() {
                    return Err("커밋 메시지를 입력하세요.".into());
                }
                GitOperation::Commit { message, amend: false, push, all }
            }
            Self::Push => GitOperation::Push,
            Self::Publish { remote, branch } => GitOperation::Publish { remote, branch },
            Self::Pull { strategy } => GitOperation::Pull {
                strategy: match strategy {
                    Pull::FfOnly => PullStrategy::FfOnly,
                    Pull::Merge => PullStrategy::Merge,
                    Pull::Rebase => PullStrategy::Rebase,
                },
            },
            Self::Fetch => GitOperation::Fetch { remote: None },
            Self::SwitchBranch { name, remote } => GitOperation::SwitchBranch { name, remote },
            Self::CreateBranch { name } => GitOperation::CreateBranch { name },
            Self::DeleteBranch { name, confirmed } => {
                confirm(confirmed, "브랜치 삭제")?;
                GitOperation::DeleteBranch { name }
            }
            Self::Merge { reference, confirmed } => {
                confirm(confirmed, "병합")?;
                GitOperation::Merge { reference, no_ff: false }
            }
            Self::Resolve { resolution, confirmed } => GitOperation::Resolve {
                resolution: match resolution {
                    Step::Continue => Resolution::Continue,
                    Step::Skip => Resolution::Skip,
                    Step::Abort => {
                        confirm(confirmed, "진행 중인 작업 중단")?;
                        Resolution::Abort
                    }
                },
            },
        })
    }
}

impl Stash {
    fn into_action(self) -> Result<StashAction, String> {
        Ok(match self {
            Self::Create { message, include_untracked } => StashAction::Create {
                message: message.filter(|message| !message.trim().is_empty()),
                include_untracked,
            },
            Self::Apply { selector, hash } => StashAction::Apply { selector, hash, restore_index: false },
            Self::Pop { selector, hash } => StashAction::Pop { selector, hash, restore_index: false },
            Self::Drop { selector, hash, confirmed } => {
                confirm(confirmed, "스태시 삭제")?;
                StashAction::Drop { selector, hash }
            }
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RepositorySummary {
    id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ahead: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    behind: Option<u64>,
    changes: usize,
    conflicts: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    busy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DiffView {
    patch: String,
    binary: bool,
    too_large: bool,
}

impl DiffView {
    fn new(diff: GitDiff) -> Self {
        Self { patch: diff.patch, binary: diff.binary, too_large: diff.too_large }
    }
}

/// Git reports absolute paths in some errors; the phone sees them as the project's own.
fn masked(repository: &Repository, message: String) -> String {
    visible_text(&message, &private_paths(repository, &repository.root_path))
}

fn display_name(repository: &Repository) -> String {
    masked(repository, repository.name.clone()).chars().take(100).collect()
}

fn busy(app: &AppHandle, root: &Path) -> bool {
    app.try_state::<Manager>().is_some_and(|manager| manager.reserves(root))
        || app.state::<Workspace>().terminals.has_agent_in(root)
}

fn to_value(data: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(data).map_err(|error| error.to_string())
}

pub async fn handle(app: &AppHandle, request: Request) -> Result<Value, String> {
    let workspace = app.state::<Workspace>();
    let path_env = workspace.path_env().to_owned();
    let id = match &request {
        Request::Repositories => return repositories(app).await,
        Request::Status { repository_id }
        | Request::Diff { repository_id, .. }
        | Request::Branches { repository_id }
        | Request::History { repository_id }
        | Request::Commit { repository_id, .. }
        | Request::CommitDiff { repository_id, .. }
        | Request::Stashes { repository_id }
        | Request::Operate { repository_id, .. }
        | Request::Stash { repository_id, .. }
        | Request::Message { repository_id, .. } => repository_id.clone(),
    };
    let entry = workspace.repository(&id)?;
    let repository = entry.snapshot();
    let root = repository.root_path.clone();
    let result = match request {
        Request::Repositories => unreachable!("answered above"),
        Request::Status { .. } => {
            let status = workspace.refresh(&entry, app).await?;
            let remotes = git::remotes(&root, &path_env).await.unwrap_or_default();
            Ok(json!({
                "name": display_name(&repository),
                "status": status,
                "remotes": remotes,
                "busy": busy(app, &root),
            }))
        }
        Request::Diff { path, original_path, change, .. } => {
            let kind = match change {
                Change::Staged => DiffKind::Staged,
                Change::Unstaged => DiffKind::Unstaged,
                Change::Untracked => DiffKind::Untracked,
                Change::Conflict => DiffKind::Conflict,
            };
            git::diff(&root, &path_env, &path, original_path.as_deref(), kind)
                .await
                .and_then(|diff| to_value(DiffView::new(diff)))
        }
        Request::Branches { .. } => git::branches(&root, &path_env).await.and_then(to_value),
        Request::History { .. } => git::history(&root, &path_env, HISTORY_LIMIT, false).await.and_then(to_value),
        Request::Commit { hash, .. } => git::history_files(&root, &path_env, &hash).await.and_then(to_value),
        Request::CommitDiff { hash, path, original_path, .. } => {
            git::history_diff(&root, &path_env, &hash, &path, original_path.as_deref())
                .await
                .and_then(|diff| to_value(DiffView::new(diff)))
        }
        Request::Stashes { .. } => management::stash_list(&root, &path_env).await.and_then(to_value),
        Request::Operate { operation, .. } => {
            let operation = operation.into_git()?;
            mutate(app, &workspace, &id, false, |repo| async move {
                git::operate(&repo.root_path, &path_env, operation).await
            })
            .await
            .and_then(to_value)
        }
        Request::Stash { action, .. } => {
            let action = action.into_action()?;
            mutate(app, &workspace, &id, true, |repo| async move {
                management::stash_change(&repo.root_path, &path_env, action).await
            })
            .await
            .map(|()| json!({"ok": true}))
        }
        Request::Message { scope, consent, .. } => {
            let request = commit_request(&ui_preferences(app), &root, scope, consent)?;
            ai::generate(&root, &path_env, &id, request).await.and_then(to_value)
        }
    };
    result.map_err(|message| masked(&repository, message))
}

async fn repositories(app: &AppHandle) -> Result<Value, String> {
    let workspace = app.state::<Workspace>();
    let mut entries: Vec<_> = workspace.repositories.read().unwrap().values().cloned().collect();
    entries.sort_by_key(|entry| {
        let repository = entry.snapshot();
        (repository.name.to_lowercase(), repository.id)
    });
    let mut statuses = JoinSet::new();
    for (index, entry) in entries.iter().cloned().enumerate() {
        let app = app.clone();
        statuses.spawn(async move { (index, app.state::<Workspace>().refresh(&entry, &app).await) });
    }
    let mut found: HashMap<usize, Result<GitStatus, String>> = HashMap::new();
    while let Some(result) = statuses.join_next().await {
        if let Ok((index, status)) = result {
            found.insert(index, status);
        }
    }
    let summaries: Vec<_> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let repository = entry.snapshot();
            let status = found.remove(&index).unwrap_or_else(|| Err("Git 상태를 읽지 못했습니다.".into()));
            summarize(&repository, status, busy(app, &repository.root_path))
        })
        .collect();
    to_value(summaries)
}

fn summarize(repository: &Repository, status: Result<GitStatus, String>, busy: bool) -> RepositorySummary {
    let name = display_name(repository);
    match status {
        Ok(status) => RepositorySummary {
            id: repository.id.clone(),
            name,
            branch: status.branch.clone().or_else(|| status.head.as_ref().map(|head| head.chars().take(8).collect())),
            ahead: status.ahead,
            behind: status.behind,
            changes: status.staged.len() + status.unstaged.len() + status.untracked.len() + status.conflicts.len(),
            conflicts: status.conflicts.len(),
            busy,
            error: None,
        },
        Err(error) => RepositorySummary {
            id: repository.id.clone(),
            name,
            branch: None,
            ahead: None,
            behind: None,
            changes: 0,
            conflicts: 0,
            busy,
            error: Some(masked(repository, error).chars().take(200).collect()),
        },
    }
}

fn ui_preferences(app: &AppHandle) -> Value {
    app.store(STORE).ok().and_then(|store| store.get("ui")).unwrap_or(Value::Null)
}

fn merge_settings(base: &mut serde_json::Map<String, Value>, patch: Option<&Value>) {
    let Some(patch) = patch.and_then(Value::as_object) else { return };
    for (key, value) in patch {
        if key == "models" {
            let models = base.entry("models").or_insert_with(|| json!({}));
            if let (Some(models), Some(extra)) = (models.as_object_mut(), value.as_object()) {
                models.extend(extra.clone());
            }
        } else {
            base.insert(key.clone(), value.clone());
        }
    }
}

fn providers(value: Option<&Value>) -> Option<Vec<String>> {
    let list: Vec<String> = value?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .filter(|provider| COMMIT_PROVIDERS.contains(provider))
        .map(str::to_owned)
        .collect();
    Some(list)
}

/// Builds the same request the desktop's commit message button sends, from its saved settings.
fn commit_request(preferences: &Value, root: &Path, scope: Scope, consent: bool) -> Result<GenerateRequest, String> {
    let mut settings = serde_json::Map::new();
    merge_settings(&mut settings, preferences.get("commitAi"));
    let project = preferences
        .get("projectCommitAi")
        .and_then(|projects| projects.get(root.to_string_lossy().as_ref()));
    merge_settings(&mut settings, project);
    let flag = |key: &str, default: bool| settings.get(key).and_then(Value::as_bool).unwrap_or(default);
    let text = |key: &str, default: &str| settings.get(key).and_then(Value::as_str).unwrap_or(default).to_owned();
    if !flag("enabled", true) {
        return Err("PC 설정에서 AI 커밋 메시지가 꺼져 있습니다.".into());
    }
    if !flag("accepted", false) && !consent {
        return Err("커밋할 변경 내용을 AI 서비스로 보내는 데 동의하세요.".into());
    }
    let defaults = || COMMIT_PROVIDERS.map(str::to_owned).to_vec();
    let order = providers(settings.get("order")).filter(|order| !order.is_empty()).unwrap_or_else(defaults);
    let allowed = providers(settings.get("allowed")).unwrap_or_else(defaults);
    let language = match text("language", "history").as_str() {
        "custom" => Some(text("customLanguage", "")).filter(|custom| !custom.trim().is_empty()).unwrap_or_else(|| "history".into()),
        other => other.to_owned(),
    };
    let models = settings
        .get("models")
        .and_then(Value::as_object)
        .map(|models| {
            models
                .iter()
                .filter_map(|(provider, model)| Some((provider.clone(), model.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    Ok(GenerateRequest {
        scope: match scope {
            Scope::Staged => "staged",
            Scope::All => "all",
        }
        .into(),
        provider: text("provider", "auto"),
        order,
        allowed,
        fallback: flag("fallback", false),
        language,
        style: text("style", "history"),
        custom_instructions: text("customInstructions", ""),
        models,
        executables: HashMap::new(),
        timeout_ms: 60_000,
    })
}
