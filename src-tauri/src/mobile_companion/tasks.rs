use crate::{
    commands::failover::{TaskStart, create_registered_task},
    context::{AgentProvider, redact},
    orchestration::{
        ActivityPhase, Approval, Attachment, ImageInput, Launch, Manager, ModelOption, OutputKind, Settings, Stop, StoredOutput,
        Task, TaskStatus, Usage, UsageState, in_progress,
    },
    repository::Repository,
    state::Workspace,
};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};
use tauri::{AppHandle, Manager as _};

const MAX_TASKS: usize = 128;
const IMAGE_PROMPT: &str = "첨부한 이미지를 확인해 주세요.";
const MAX_RECENT_TASKS: usize = 15;
const MAX_REQUESTS: usize = MAX_TASKS * 16;
const MAX_OUTPUT_ENTRIES: usize = 120;
const MAX_OUTPUT_ENTRY_BYTES: usize = 20_000;
const MAX_OUTPUT_TEXT_BYTES: usize = 128_000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    tasks: Vec<TaskSummary>,
    requests: Vec<MobileRequest>,
    projects: Vec<ProjectSummary>,
    enabled_providers: Vec<AgentProvider>,
    usage: Vec<UsageSummary>,
}

// Only the quota figures leave the Mac, not account identifiers or CLI messages.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UsageSummary {
    provider: AgentProvider,
    state: UsageState,
    authenticated: Option<bool>,
    updated_at: u64,
    windows: Vec<WindowSummary>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WindowSummary {
    label: String,
    model_id: Option<String>,
    used_percent: Option<f64>,
    reset_at: Option<u64>,
    exhausted: bool,
}

const MAX_USAGE_WINDOWS: usize = 12;

fn usage_summary(usage: Vec<Usage>) -> Vec<UsageSummary> {
    let short = |text: &str| redact(text).chars().take(80).collect::<String>();
    usage
        .into_iter()
        .map(|status| UsageSummary {
            provider: status.provider,
            state: status.state,
            authenticated: status.authenticated,
            updated_at: status.updated_at,
            windows: status
                .windows
                .iter()
                .take(MAX_USAGE_WINDOWS)
                .map(|window| WindowSummary {
                    label: short(&window.label),
                    model_id: window.model_id.as_deref().map(short),
                    used_percent: window
                        .used_percent
                        .filter(|used| used.is_finite())
                        .map(|used| used.clamp(0.0, 100.0)),
                    reset_at: window.reset_at,
                    exhausted: window.exhausted,
                })
                .collect(),
        })
        .collect()
}

#[derive(Serialize)]
struct ProjectSummary {
    id: String,
    name: String,
    /// Found in a shared folder but not yet added to Flowdeck; starting a task adds it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    folder: bool,
    /// Another Agent works in the checkout; a new task can start in its own worktree instead.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    busy: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskSummary {
    id: String,
    repository_id: String,
    repository_name: String,
    title: String,
    status: TaskStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<AgentProvider>,
    updated_at: u64,
    can_followup: bool,
    can_delete: bool,
    /// Why the task stopped and what to do next, masked like the chat output.
    #[serde(skip_serializing_if = "Option::is_none")]
    notice: Option<String>,
    /// The task stopped for the user and can be continued from the phone.
    can_resume: bool,
    /// The running Agent can be paused from the phone, as the desktop's pause button does.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    can_stop: bool,
    /// The masked handoff must be confirmed before the next run, as on the desktop.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    context_review: bool,
    /// Why the phone cannot continue the task now, when it is not running.
    #[serde(skip_serializing_if = "Option::is_none")]
    blocked: Option<String>,
    /// The branch and HEAD the task started on and the ones it found, to confirm before resuming.
    #[serde(skip_serializing_if = "Option::is_none")]
    worktree_change: Option<WorktreeChange>,
    /// The model chosen for the task's Agent; absent means the CLI's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    /// Agents the next message may run on, in the desktop's priority order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    agents: Vec<AgentProvider>,
}

#[derive(Serialize)]
struct WorktreeChange {
    before: String,
    after: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MobileRequest {
    #[serde(flatten)]
    approval: Approval,
    #[serde(skip_serializing_if = "Option::is_none")]
    desktop_only: Option<bool>,
}

#[derive(Clone, Copy)]
enum RequestKind {
    Approval,
    Question,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ResponseRequest {
    Approval {
        repository_id: String,
        task_id: String,
        request_id: String,
        allow: bool,
        #[serde(default)]
        for_session: bool,
    },
    Question {
        repository_id: String,
        task_id: String,
        request_id: String,
        answers: BTreeMap<String, Vec<String>>,
    },
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PromptRequest {
    New {
        repository_id: String,
        provider: Option<AgentProvider>,
        prompt: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        images: Vec<ImageInput>,
        /// Starts in a new worktree when another Agent works in the project's checkout.
        #[serde(default)]
        isolate: bool,
    },
    Followup {
        repository_id: String,
        task_id: String,
        prompt: String,
        #[serde(default)]
        provider: Option<AgentProvider>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        images: Vec<ImageInput>,
        #[serde(default)]
        confirm_context: bool,
    },
    /// Continues a task that stopped for the user, as the desktop's resume button does.
    Resume {
        repository_id: String,
        task_id: String,
        #[serde(default)]
        confirm_worktree: bool,
        #[serde(default)]
        confirm_context: bool,
        #[serde(default)]
        prompt: Option<String>,
        #[serde(default)]
        provider: Option<AgentProvider>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        images: Vec<ImageInput>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OutputQuery {
    pub repository_id: String,
    pub task_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContextQuery {
    pub repository_id: String,
    pub task_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteTaskRequest {
    pub repository_id: String,
    pub task_id: String,
    pub confirmed: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StopTaskRequest {
    pub repository_id: String,
    pub task_id: String,
}

#[derive(Serialize)]
pub struct Output {
    entries: Vec<OutputEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task: Option<TaskSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    phase: Option<ActivityPhase>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preview: Option<String>,
}

#[derive(Serialize)]
struct OutputEntry {
    kind: EntryKind,
    text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<Attachment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AttachmentQuery {
    pub repository_id: String,
    pub task_id: String,
    pub id: String,
}

#[derive(Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum EntryKind {
    User,
    Assistant,
    Status,
}

pub fn overview(app: &AppHandle) -> Result<Overview, String> {
    let manager = app
        .try_state::<Manager>()
        .ok_or("Agent 작업을 열 수 없습니다.")?;
    let workspace = app.state::<Workspace>();
    Ok(workspace_overview(&manager, &workspace))
}

/// The registered project containing `folder`, or the folder's own name.
pub fn project_name(app: &AppHandle, folder: &Path) -> Option<String> {
    let workspace = app.state::<Workspace>();
    let repositories = workspace.repositories.read().unwrap();
    let repository = repositories
        .values()
        .map(|registered| registered.snapshot())
        .filter(|repository| folder.starts_with(&repository.root_path))
        .max_by_key(|repository| repository.root_path.as_os_str().len());
    let name = match repository {
        Some(repository) => visible_text(&repository.name, &private_paths(&repository, &repository.root_path)),
        None => redact(&folder.file_name()?.to_string_lossy()),
    };
    Some(name.chars().take(80).collect())
}

pub fn terminal_places(app: &AppHandle) -> Vec<super::terminal::Place> {
    let workspace = app.state::<Workspace>();
    let path_env = workspace.path_env().to_owned();
    let mut repositories: Vec<_> = workspace
        .repositories
        .read()
        .unwrap()
        .values()
        .map(|registered| registered.snapshot())
        .collect();
    repositories.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .filter(|home| home.is_absolute() && home.is_dir())
        .map(|cwd| super::terminal::Place {
            id: super::terminal::HOME_PLACE.into(),
            name: "홈 폴더".into(),
            cwd,
            path_env: path_env.clone(),
        });
    home.into_iter()
        .chain(repositories.into_iter().map(|repository| {
            super::terminal::Place {
                id: repository.id.clone(),
                name: visible_text(
                    &repository.name,
                    &private_paths(&repository, &repository.root_path),
                )
                .chars()
                .take(100)
                .collect(),
                cwd: repository.root_path.clone(),
                path_env: path_env.clone(),
            }
        }))
        .collect()
}

fn workspace_overview(manager: &Manager, workspace: &Workspace) -> Overview {
    let repositories: Vec<_> = workspace
        .repositories
        .read()
        .unwrap()
        .values()
        .map(|registered| registered.snapshot())
        .collect();
    let mut tasks = Vec::new();
    let mut requests = Vec::new();
    let mut projects = Vec::new();
    let settings = manager.settings();
    for repository in &repositories {
        let enabled =
            settings.enabled_for(&repository.id) && !settings.enabled_providers.is_empty();
        let busy = manager.reserves(&repository.root_path)
            || workspace.terminals.has_agent_in(&repository.root_path);
        if enabled {
            projects.push(ProjectSummary {
                folder: false,
                busy,
                id: repository.id.clone(),
                name: visible_text(
                    &repository.name,
                    &private_paths(repository, &repository.root_path),
                )
                .chars()
                .take(100)
                .collect(),
            });
        }
        let registered_tasks = manager.tasks(&repository.id);
        for approval in manager.pending_approvals(&repository.id).requests {
            if let Some(task) = registered_tasks
                .iter()
                .find(|task| task.id == approval.task_id)
            {
                requests.push(MobileRequest::from_approval(
                    approval,
                    &private_paths(repository, &task.worktree_path),
                ));
            }
        }
        for task in registered_tasks {
            tasks.push(summarize_task(
                &task,
                repository,
                &settings,
                enabled,
                busy,
                manager.can_delete(&task),
            ));
        }
    }
    let pending = requests
        .iter()
        .map(|request| request.approval.task_id.as_str())
        .collect();
    let tasks = select_tasks(tasks, &pending);
    let positions: HashMap<_, _> = tasks
        .iter()
        .enumerate()
        .map(|(i, task)| (task.id.as_str(), i))
        .collect();
    requests.retain(|request| positions.contains_key(request.approval.task_id.as_str()));
    requests.sort_by_key(|request| positions[request.approval.task_id.as_str()]);
    requests.truncate(MAX_REQUESTS);
    projects.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    if settings.enabled && !settings.enabled_providers.is_empty() {
        let added: HashSet<_> = repositories
            .iter()
            .map(|repository| {
                repository
                    .root_path
                    .canonicalize()
                    .unwrap_or_else(|_| repository.root_path.clone())
            })
            .collect();
        projects.extend(
            super::projects::cached(&repository_roots(&settings))
                .into_iter()
                .filter(|found| !added.contains(&found.path))
                .map(|found| ProjectSummary {
                    id: found.id,
                    name: redact(&found.name).chars().take(100).collect(),
                    folder: true,
                    busy: false,
                }),
        );
    }
    Overview {
        tasks,
        requests,
        projects,
        enabled_providers: settings.enabled_providers,
        usage: usage_summary(manager.status()),
    }
}

fn permits_followup(task: &Task, repository: &Repository) -> bool {
    matches!(
        task.status,
        TaskStatus::Idle | TaskStatus::Paused | TaskStatus::Completed | TaskStatus::Failed
    ) && task.worktree_path == repository.root_path
        && task.worktree_review.is_none()
}

// Resuming re-runs the saved request in the task's checkout. A handoff that needs the
// sensitive-information review is confirmed with the request, as on the desktop.
fn permits_resume(task: &Task, repository: &Repository) -> bool {
    matches!(task.status, TaskStatus::AwaitingUser | TaskStatus::Paused)
        && task.worktree_path == repository.root_path
}

fn blocked_reason(task: &Task, repository: &Repository, enabled: bool, busy: bool) -> Option<&'static str> {
    if !matches!(
        task.status,
        TaskStatus::Idle
            | TaskStatus::AwaitingUser
            | TaskStatus::Paused
            | TaskStatus::Completed
            | TaskStatus::Failed
            | TaskStatus::Cancelled
    ) {
        return None;
    }
    Some(if task.status == TaskStatus::Cancelled {
        "취소된 작업은 이어갈 수 없습니다. 새 요청으로 시작하세요."
    } else if !enabled {
        "PC 설정에서 이 프로젝트의 Auto Agent 사용이 꺼져 있습니다."
    } else if busy {
        "이 프로젝트에서 다른 Agent가 작업 중입니다. 그 작업이 끝나면 이어갈 수 있습니다."
    } else if task.worktree_path != repository.root_path {
        "작업한 Worktree가 프로젝트와 다릅니다. PC에서 프로젝트를 확인하세요."
    } else if task.worktree_review.is_some() && task.status != TaskStatus::Paused {
        "브랜치 또는 HEAD가 바뀌었습니다. PC에서 Git 상태를 확인하세요."
    } else {
        return None;
    })
}

fn check_resume(
    task: &Task,
    repository: &Repository,
    confirm_worktree: bool,
    terminal_agent: bool,
) -> Result<(), String> {
    if !permits_resume(task, repository) || terminal_agent {
        return Err("지금은 휴대폰에서 재개할 수 없습니다. PC에서 확인하세요.".into());
    }
    if task.worktree_review.is_some() && !confirm_worktree {
        return Err("바뀐 브랜치와 HEAD를 확인한 뒤 재개하세요.".into());
    }
    Ok(())
}

pub async fn models(app: &AppHandle, provider: AgentProvider) -> Result<Vec<ModelOption>, String> {
    let manager = app
        .try_state::<Manager>()
        .ok_or("Agent 작업을 열 수 없습니다.")?;
    let path = app.state::<Workspace>().path_env().to_owned();
    manager.models(provider, &path).await
}

fn check_agent(
    task: &Task,
    settings: &Settings,
    provider: Option<AgentProvider>,
) -> Result<(), String> {
    match provider {
        Some(provider) if !task.can_continue_with(settings, provider) => {
            Err("선택한 Agent로 이어갈 수 없습니다. PC의 Agent 전환 설정을 확인하세요.".into())
        }
        _ => Ok(()),
    }
}

fn worktree_label(branch: Option<&str>, head: Option<&str>) -> String {
    let branch = branch.unwrap_or(if head.is_some() { "분리된 HEAD" } else { "브랜치 없음" });
    let head = head.map_or("커밋 없음".to_owned(), |head| head.chars().take(8).collect());
    format!("{branch} · {head}")
}

fn summarize_task(
    task: &Task,
    repository: &Repository,
    settings: &Settings,
    enabled: bool,
    busy: bool,
    can_delete: bool,
) -> TaskSummary {
    let can_use_worktree = enabled && !busy;
    let paths = private_paths(repository, &task.worktree_path);
    let can_followup = can_use_worktree && permits_followup(task, repository);
    let can_resume = can_use_worktree && permits_resume(task, repository);
    let agents = if can_followup || can_resume {
        settings
            .priority
            .into_iter()
            .filter(|&provider| task.can_continue_with(settings, provider))
            .collect()
    } else {
        Vec::new()
    };
    let provider = task
        .active_agent
        .or_else(|| task.attempts.last().map(|attempt| attempt.provider))
        .or(task.initial_provider);
    TaskSummary {
        id: task.id.clone(),
        repository_id: repository.id.clone(),
        repository_name: visible_text(&repository.name, &paths)
            .chars()
            .take(100)
            .collect(),
        title: visible_text(&task.title, &paths).chars().take(80).collect(),
        status: task.status,
        provider,
        model: provider.and_then(|provider| task.models.get(&provider).cloned()),
        updated_at: task.updated_at,
        can_followup,
        can_delete,
        notice: task
            .message
            .as_deref()
            .filter(|_| {
                matches!(
                    task.status,
                    TaskStatus::AwaitingUser
                        | TaskStatus::Paused
                        | TaskStatus::Failed
                        | TaskStatus::WaitingForQuota
                )
            })
            .map(|message| visible_text(message, &paths).chars().take(300).collect())
            .filter(|message: &String| !message.trim().is_empty()),
        can_resume,
        can_stop: in_progress(task.status),
        context_review: task.context_requires_review && (can_followup || can_resume),
        blocked: (!can_followup && !can_resume)
            .then(|| blocked_reason(task, repository, enabled, busy))
            .flatten()
            .map(str::to_owned),
        worktree_change: task.worktree_review.as_ref().map(|after| {
            let mask = |label: &str| visible_text(label, &paths).chars().take(160).collect();
            let before = task.anchor.as_ref().map_or_else(
                || "알 수 없음".to_owned(),
                |before| worktree_label(before.branch.as_deref(), before.head.as_deref()),
            );
            WorktreeChange {
                before: mask(&before),
                after: mask(&worktree_label(after.branch.as_deref(), after.head.as_deref())),
            }
        }),
        agents,
    }
}

pub fn delete_task(app: &AppHandle, request: DeleteTaskRequest) -> Result<(), String> {
    let manager = app
        .try_state::<Manager>()
        .ok_or("Agent 작업을 열 수 없습니다.")?;
    let workspace = app.state::<Workspace>();
    let _registration = workspace
        .registration
        .try_lock()
        .map_err(|_| "프로젝트 목록을 갱신 중입니다. 잠시 후 다시 시도하세요.")?;
    workspace.repository(&request.repository_id)?;
    manager.delete_confirmed(
        app,
        &request.repository_id,
        &request.task_id,
        request.confirmed,
    )
}

/// Pauses the running Agent so the task can be resumed later, from the phone or the desktop.
pub fn stop_task(app: &AppHandle, request: StopTaskRequest) -> Result<(), String> {
    let manager = app
        .try_state::<Manager>()
        .ok_or("Agent 작업을 열 수 없습니다.")?;
    app.state::<Workspace>().repository(&request.repository_id)?;
    let task = find_task(&manager, &request.repository_id, &request.task_id)?;
    if !in_progress(task.status) {
        return Err("실행 중인 Agent 작업이 아닙니다.".into());
    }
    manager.stop(app, &request.repository_id, &request.task_id, Stop::Pause)
}

fn repository_roots(settings: &crate::orchestration::Settings) -> Vec<std::path::PathBuf> {
    settings.repository_roots.iter().map(std::path::PathBuf::from).collect()
}

pub fn is_folder_project(id: &str) -> bool {
    id.starts_with(super::projects::ID_PREFIX)
}

/// Adds a repository found in a shared folder, as opening it on the desktop would.
pub async fn register_folder_project(app: &AppHandle, id: &str) -> Result<String, String> {
    let settings = app
        .try_state::<Manager>()
        .ok_or("Agent 작업을 열 수 없습니다.")?
        .settings();
    if !settings.enabled || settings.enabled_providers.is_empty() {
        return Err("PC에서 Auto Agent 사용을 허용하세요.".into());
    }
    let roots = repository_roots(&settings);
    let found = super::projects::cached(&roots)
        .into_iter()
        .find(|found| found.id == id)
        .ok_or("저장소를 찾을 수 없습니다. 목록을 새로고침한 뒤 다시 선택하세요.")?;
    let repository = crate::commands::repository::register(app, &found.path).await?;
    if !settings.enabled_for(&repository.id) {
        return Err("이 프로젝트는 PC 설정에서 Auto Agent 사용이 꺼져 있습니다.".into());
    }
    Ok(repository.id)
}

pub fn submit_prompt(app: &AppHandle, request: PromptRequest) -> Result<String, String> {
    let manager = app
        .try_state::<Manager>()
        .ok_or("Agent 작업을 열 수 없습니다.")?;
    let workspace = app.state::<Workspace>();
    let _registration = workspace
        .registration
        .try_lock()
        .map_err(|_| "프로젝트 목록을 갱신 중입니다. 잠시 후 다시 시도하세요.")?;
    let task = match request {
        PromptRequest::New {
            repository_id,
            provider,
            prompt,
            model,
            images,
            isolate: _,
        } => {
            let prompt = if prompt.trim().is_empty() && !images.is_empty() {
                IMAGE_PROMPT.to_owned()
            } else {
                prompt
            };
            create_registered_task(
                app,
                &workspace,
                &manager,
                &repository_id,
                Some(&prompt),
                provider,
                TaskStart {
                    model,
                    images,
                    mobile: true,
                },
            )?
        }
        PromptRequest::Followup {
            repository_id,
            task_id,
            prompt,
            provider,
            model,
            images,
            confirm_context,
        } => {
            let repository = workspace.repository(&repository_id)?.snapshot();
            let task = find_task(&manager, &repository_id, &task_id)?;
            if !permits_followup(&task, &repository)
                || workspace.terminals.has_agent_in(&repository.root_path)
            {
                return Err("지금은 이어서 요청할 수 없습니다. 작업이 끝난 뒤 다시 시도하거나 PC에서 확인하세요.".into());
            }
            if prompt.trim().is_empty() && images.is_empty() {
                return Err("프롬프트를 입력하세요.".into());
            }
            check_agent(&task, &manager.settings(), provider)?;
            manager.start(
                app,
                &repository_id,
                &task_id,
                Launch {
                    provider,
                    model,
                    manual: true,
                    confirm_context,
                    mobile_prompt: true,
                    ..Launch::default()
                },
                Some(prompt),
                images,
            )?
        }
        PromptRequest::Resume {
            repository_id,
            task_id,
            confirm_worktree,
            confirm_context,
            prompt,
            provider,
            model,
            images,
        } => {
            let repository = workspace.repository(&repository_id)?.snapshot();
            let task = find_task(&manager, &repository_id, &task_id)?;
            check_resume(
                &task,
                &repository,
                confirm_worktree,
                workspace.terminals.has_agent_in(&repository.root_path),
            )?;
            check_agent(&task, &manager.settings(), provider)?;
            let prompt = prompt.filter(|prompt| !prompt.trim().is_empty());
            manager.start(
                app,
                &repository_id,
                &task_id,
                Launch {
                    provider,
                    model,
                    manual: true,
                    confirm_worktree,
                    confirm_context,
                    mobile_prompt: prompt.is_some() || !images.is_empty(),
                    ..Launch::default()
                },
                prompt,
                images,
            )?
        }
    };
    Ok(task.id)
}

fn select_tasks(mut tasks: Vec<TaskSummary>, pending: &HashSet<&str>) -> Vec<TaskSummary> {
    let important = |task: &TaskSummary| {
        pending.contains(task.id.as_str())
            || matches!(
                task.status,
                TaskStatus::Running
                    | TaskStatus::AwaitingUser
                    | TaskStatus::LimitDetected
                    | TaskStatus::StoppingAgent
                    | TaskStatus::PreparingContext
                    | TaskStatus::SwitchingAgent
                    | TaskStatus::WaitingForQuota
            )
    };
    tasks.sort_unstable_by(|left, right| {
        (Reverse(important(left)), Reverse(left.updated_at), &left.id).cmp(&(
            Reverse(important(right)),
            Reverse(right.updated_at),
            &right.id,
        ))
    });
    let important_count = tasks.iter().take_while(|task| important(task)).count();
    tasks.truncate((important_count + MAX_RECENT_TASKS).min(MAX_TASKS));
    tasks
}

impl MobileRequest {
    fn from_approval(mut approval: Approval, paths: &[&Path]) -> Self {
        let desktop_only = Self::desktop_only_reason(&approval, paths).map(|reason| {
            approval.detail = reason.into();
            approval.can_allow = false;
            approval.questions = None;
            true
        });
        approval.can_allow_for_session =
            desktop_only.is_none() && Self::session_grantable(&approval);
        approval.detail = visible_text(&approval.detail, paths);
        if approval.can_allow_for_session {
            for scope in &mut approval.session_scope {
                *scope = visible_text(scope, paths);
            }
        } else {
            approval.session_scope.clear();
        }
        Self {
            approval,
            desktop_only,
        }
    }

    // A session grant covers a whole kind of request, named in its scope, rather than the
    // shown command, so a masked path does not hide what is being granted.
    fn session_grantable(approval: &Approval) -> bool {
        approval.can_allow && approval.can_allow_for_session && approval.questions.is_none()
    }

    fn matches_kind(approval: &Approval, kind: RequestKind) -> bool {
        approval.questions.is_some() == matches!(kind, RequestKind::Question)
    }

    fn desktop_only_reason(approval: &Approval, paths: &[&Path]) -> Option<&'static str> {
        let questions = approval.questions.as_ref()?;
        if questions.iter().any(|question| question.is_secret()) {
            return Some("비밀 입력이 포함된 질문은 데스크톱에서 답변하세요.");
        }
        // Question options are also protocol values, so modifying their labels would make the answers invalid.
        let safe_to_display =
            serde_json::to_string(questions).is_ok_and(|json| visible_text(&json, paths) == json);
        (!safe_to_display).then_some("민감한 내용이 포함된 질문은 데스크톱에서 답변하세요.")
    }
}

pub fn respond(app: &AppHandle, request: ResponseRequest) -> Result<(), String> {
    let manager = app
        .try_state::<Manager>()
        .ok_or("Agent 작업을 열 수 없습니다.")?;
    let workspace = app.state::<Workspace>();
    let _registration = workspace
        .registration
        .try_lock()
        .map_err(|_| "프로젝트 목록을 갱신 중입니다. 잠시 후 다시 시도하세요.")?;
    match request {
        ResponseRequest::Approval {
            repository_id,
            task_id,
            request_id,
            allow,
            for_session,
        } => {
            let approval = validate_response(
                &workspace,
                &manager,
                &repository_id,
                &task_id,
                &request_id,
                RequestKind::Approval,
            )?;
            if for_session && !(allow && approval.session_grantable) {
                return Err("이 요청은 휴대폰에서 세션 동안 허용할 수 없습니다.".into());
            }
            manager.answer_approval(app, &repository_id, &task_id, &request_id, allow, for_session)
        }
        ResponseRequest::Question {
            repository_id,
            task_id,
            request_id,
            answers,
        } => {
            validate_response(
                &workspace,
                &manager,
                &repository_id,
                &task_id,
                &request_id,
                RequestKind::Question,
            )?;
            manager.answer_question(app, &repository_id, &task_id, &request_id, answers)
        }
    }
}

fn validate_response(
    workspace: &Workspace,
    manager: &Manager,
    repository_id: &str,
    task_id: &str,
    request_id: &str,
    kind: RequestKind,
) -> Result<Validated, String> {
    let repository = workspace.repository(repository_id)?.snapshot();
    let task = find_task(manager, repository_id, task_id)?;
    let approval = manager
        .pending_approvals(repository_id)
        .requests
        .into_iter()
        .find(|request| {
            request.id == request_id
                && request.task_id == task_id
                && MobileRequest::matches_kind(request, kind)
        })
        .ok_or("이미 처리되었거나 올바르지 않은 Agent 요청입니다.")?;
    let paths = private_paths(&repository, &task.worktree_path);
    if let Some(reason) = MobileRequest::desktop_only_reason(&approval, &paths) {
        return Err(reason.into());
    }
    Ok(Validated {
        session_grantable: MobileRequest::session_grantable(&approval),
    })
}

struct Validated {
    session_grantable: bool,
}

/// The latest masked handoff record, which the desktop shows before the next run.
pub fn context(app: &AppHandle, query: &ContextQuery) -> Result<String, String> {
    let manager = app
        .try_state::<Manager>()
        .ok_or("Agent 작업을 열 수 없습니다.")?;
    let repository = app.state::<Workspace>().repository(&query.repository_id)?.snapshot();
    let task = find_task(&manager, &query.repository_id, &query.task_id)?;
    let handoff = task
        .attempts
        .iter()
        .rev()
        .find_map(|attempt| attempt.handoff_id.as_deref())
        .ok_or("이 작업에는 인계 기록이 없습니다.")?;
    let text = manager.context(&query.repository_id, &query.task_id, handoff)?;
    Ok(visible_text(&text, &private_paths(&repository, &task.worktree_path)))
}

pub fn attachment(app: &AppHandle, query: &AttachmentQuery) -> Result<(String, Vec<u8>), String> {
    let manager = app
        .try_state::<Manager>()
        .ok_or("Agent 작업을 열 수 없습니다.")?;
    let workspace = app.state::<Workspace>();
    workspace.repository(&query.repository_id)?;
    manager.upload(&query.repository_id, &query.task_id, &query.id)
}

pub fn output(app: &AppHandle, query: &OutputQuery) -> Result<Output, String> {
    let manager = app
        .try_state::<Manager>()
        .ok_or("Agent 작업을 열 수 없습니다.")?;
    let workspace = app.state::<Workspace>();
    let _registration = workspace
        .registration
        .try_lock()
        .map_err(|_| "프로젝트 목록을 갱신 중입니다. 잠시 후 다시 시도하세요.")?;
    let repository = workspace.repository(&query.repository_id)?.snapshot();
    let task = find_task(&manager, &query.repository_id, &query.task_id)?;
    let (entries, preview) = manager
        .chat_output(&task)
        .map_err(|_| "Agent 작업의 출력을 읽을 수 없습니다.")?;
    let paths = private_paths(&repository, &task.worktree_path);
    let mut output = summarize_output(entries, &paths);
    let settings = manager.settings();
    let enabled = settings.enabled_for(&repository.id) && !settings.enabled_providers.is_empty();
    let busy = manager.reserves(&repository.root_path)
        || workspace.terminals.has_agent_in(&repository.root_path);
    output.task = Some(summarize_task(
        &task,
        &repository,
        &settings,
        enabled,
        busy,
        manager.can_delete(&task),
    ));
    output.phase = manager.chat_phase(&task);
    output.preview = preview.and_then(|text| visible_preview(&text, &paths));
    Ok(output)
}

fn find_task(manager: &Manager, repository_id: &str, task_id: &str) -> Result<Task, String> {
    manager
        .tasks(repository_id)
        .into_iter()
        .find(|task| task.id == task_id)
        .ok_or_else(|| "Agent 작업을 찾을 수 없습니다.".into())
}

fn summarize_output(history: Vec<StoredOutput>, paths: &[&Path]) -> Output {
    let mut entries = Vec::new();
    let mut remaining = MAX_OUTPUT_TEXT_BYTES;
    for entry in history.into_iter().rev() {
        let kind = match entry.block.kind {
            OutputKind::Assistant => EntryKind::Assistant,
            OutputKind::Status => EntryKind::Status,
            OutputKind::User if entry.mobile_prompt => EntryKind::User,
            OutputKind::User => continue,
        };
        let attachments = if kind == EntryKind::User { entry.attachments } else { Vec::new() };
        let mut text = visible_text(&entry.block.text, paths);
        // The phone shows the files themselves, so the desktop's count line and default prompt go.
        if !attachments.is_empty() {
            let count = format!("\n\n이미지 {}개 첨부", attachments.len());
            if let Some(rest) = text.strip_suffix(&count) {
                text = if rest == IMAGE_PROMPT { String::new() } else { rest.to_owned() };
            }
        }
        let limit = remaining.min(MAX_OUTPUT_ENTRY_BYTES);
        if text.len() > limit {
            text.truncate(text.floor_char_boundary(limit - '…'.len_utf8()));
            text.push('…');
        }
        remaining -= text.len();
        entries.push(OutputEntry {
            kind,
            text,
            attachments,
        });
        if entries.len() == MAX_OUTPUT_ENTRIES || remaining < 4 {
            break;
        }
    }
    entries.reverse();
    Output {
        entries,
        task: None,
        phase: None,
        preview: None,
    }
}

pub(super) fn private_paths<'a>(repository: &'a Repository, worktree: &'a Path) -> [&'a Path; 5] {
    let mut paths = [
        repository.root_path.as_path(),
        repository.path.as_path(),
        repository.git_dir.as_path(),
        repository.common_git_dir.as_path(),
        worktree,
    ];
    paths.sort_unstable_by_key(|path| Reverse(path.as_os_str().len()));
    paths
}

fn visible_preview(text: &str, paths: &[&Path]) -> Option<String> {
    let mut incomplete = 0;
    for path in paths {
        let path = path.to_string_lossy();
        for (end, separator) in path.char_indices() {
            if separator.is_ascii_whitespace() && end > incomplete && text.ends_with(&path[..end]) {
                incomplete = end;
            }
        }
    }
    let mut text = visible_text(&text[..text.len() - incomplete], paths);
    if text.len() > MAX_OUTPUT_ENTRY_BYTES {
        text.truncate(text.floor_char_boundary(MAX_OUTPUT_ENTRY_BYTES - '…'.len_utf8()));
        text.push('…');
    }
    (!text.trim().is_empty()).then_some(text)
}

pub(super) fn visible_text(text: &str, paths: &[&Path]) -> String {
    let mut safe = redact(text);
    for path in paths {
        let path = path.to_string_lossy();
        if path.len() <= 1 {
            continue;
        }
        safe = safe.replace(path.as_ref(), "[작업 경로]");
        if let Ok(json) = serde_json::to_string(path.as_ref()) {
            let escaped = &json[1..json.len() - 1];
            if escaped != path.as_ref() {
                safe = safe.replace(escaped, "[작업 경로]");
            }
        }
    }
    safe
}

#[cfg(test)]
mod tests;
