use crate::{
    commands::failover::create_registered_task,
    context::{AgentProvider, redact},
    orchestration::{
        ActivityPhase, Approval, Launch, Manager, OutputKind, StoredOutput, Task, TaskStatus,
        Usage, UsageState,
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
    },
    Followup {
        repository_id: String,
        task_id: String,
        prompt: String,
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
pub struct DeleteTaskRequest {
    pub repository_id: String,
    pub task_id: String,
    pub confirmed: bool,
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
}

#[derive(Serialize)]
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
        if enabled {
            projects.push(ProjectSummary {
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
        let can_use_worktree = enabled
            && !manager.reserves(&repository.root_path)
            && !workspace.terminals.has_agent_in(&repository.root_path);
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
                can_use_worktree,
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
        && !task.context_requires_review
        && task.worktree_review.is_none()
}

fn summarize_task(
    task: &Task,
    repository: &Repository,
    can_use_worktree: bool,
    can_delete: bool,
) -> TaskSummary {
    let paths = private_paths(repository, &task.worktree_path);
    TaskSummary {
        id: task.id.clone(),
        repository_id: repository.id.clone(),
        repository_name: visible_text(&repository.name, &paths)
            .chars()
            .take(100)
            .collect(),
        title: visible_text(&task.title, &paths).chars().take(80).collect(),
        status: task.status,
        provider: task
            .active_agent
            .or_else(|| task.attempts.last().map(|attempt| attempt.provider))
            .or(task.initial_provider),
        updated_at: task.updated_at,
        can_followup: can_use_worktree && permits_followup(task, repository),
        can_delete,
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
        } => create_registered_task(
            app,
            &workspace,
            &manager,
            &repository_id,
            Some(&prompt),
            provider,
            true,
        )?,
        PromptRequest::Followup {
            repository_id,
            task_id,
            prompt,
        } => {
            let repository = workspace.repository(&repository_id)?.snapshot();
            let task = find_task(&manager, &repository_id, &task_id)?;
            if !permits_followup(&task, &repository)
                || workspace.terminals.has_agent_in(&repository.root_path)
            {
                return Err("지금은 이어서 요청할 수 없습니다. 작업이 끝난 뒤 다시 시도하거나 PC에서 확인하세요.".into());
            }
            if prompt.trim().is_empty() {
                return Err("프롬프트를 입력하세요.".into());
            }
            manager.start(
                app,
                &repository_id,
                &task_id,
                Launch {
                    manual: true,
                    mobile_prompt: true,
                    ..Launch::default()
                },
                Some(prompt),
                Vec::new(),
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
    let available = settings.enabled_for(&repository.id)
        && !settings.enabled_providers.is_empty()
        && !manager.reserves(&repository.root_path)
        && !workspace.terminals.has_agent_in(&repository.root_path);
    output.task = Some(summarize_task(
        &task,
        &repository,
        available,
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
        let mut text = visible_text(&entry.block.text, paths);
        let limit = remaining.min(MAX_OUTPUT_ENTRY_BYTES);
        if text.len() > limit {
            text.truncate(text.floor_char_boundary(limit - '…'.len_utf8()));
            text.push('…');
        }
        remaining -= text.len();
        entries.push(OutputEntry { kind, text });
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

fn private_paths<'a>(repository: &'a Repository, worktree: &'a Path) -> [&'a Path; 5] {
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

fn visible_text(text: &str, paths: &[&Path]) -> String {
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
