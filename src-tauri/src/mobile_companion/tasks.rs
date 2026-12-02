use crate::{
    context::{AgentProvider, redact},
    orchestration::{Approval, Manager, OutputKind, StoredOutput, Task, TaskStatus},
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
const MAX_OUTPUT_ENTRIES: usize = 60;
const MAX_OUTPUT_ENTRY_BYTES: usize = 4_000;
const MAX_OUTPUT_TEXT_BYTES: usize = 32_000;

#[derive(Serialize)]
pub struct Overview {
    tasks: Vec<TaskSummary>,
    requests: Vec<MobileRequest>,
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
    },
    Question {
        repository_id: String,
        task_id: String,
        request_id: String,
        answers: BTreeMap<String, Vec<String>>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OutputQuery {
    pub repository_id: String,
    pub task_id: String,
}

#[derive(Serialize)]
pub struct Output {
    entries: Vec<OutputEntry>,
}

#[derive(Serialize)]
struct OutputEntry {
    kind: EntryKind,
    text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum EntryKind {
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
    for repository in &repositories {
        let registered_tasks = manager.tasks(&repository.id);
        for approval in manager.pending_approvals(&repository.id).requests {
            if let Some(task) = registered_tasks
                .iter()
                .find(|task| task.id == approval.task_id)
            {
                requests.push(MobileRequest::from_approval(
                    approval,
                    &private_paths(repository, task),
                ));
            }
        }
        for task in registered_tasks {
            let paths = private_paths(repository, &task);
            let repository_name = visible_text(&repository.name, &paths)
                .chars()
                .take(100)
                .collect();
            let title = visible_text(&task.title, &paths).chars().take(80).collect();
            tasks.push(TaskSummary {
                id: task.id,
                repository_id: task.repository_id,
                repository_name,
                title,
                status: task.status,
                provider: task
                    .active_agent
                    .or_else(|| task.attempts.last().map(|attempt| attempt.provider))
                    .or(task.initial_provider),
                updated_at: task.updated_at,
            });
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
    Overview { tasks, requests }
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
        approval.can_allow_for_session = false;
        approval.detail = visible_text(&approval.detail, paths);
        Self {
            approval,
            desktop_only,
        }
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
        } => {
            validate_response(
                &workspace,
                &manager,
                &repository_id,
                &task_id,
                &request_id,
                RequestKind::Approval,
            )?;
            manager.answer_approval(app, &repository_id, &task_id, &request_id, allow, false)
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
) -> Result<(), String> {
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
    if let Some(reason) =
        MobileRequest::desktop_only_reason(&approval, &private_paths(&repository, &task))
    {
        return Err(reason.into());
    }
    Ok(())
}

pub fn output(app: &AppHandle, query: OutputQuery) -> Result<Output, String> {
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
    let entries = manager
        .output(&query.repository_id, &query.task_id)
        .map_err(|_| "Agent 작업의 출력을 읽을 수 없습니다.")?;
    Ok(summarize_output(
        entries,
        &private_paths(&repository, &task),
    ))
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
    Output { entries }
}

fn private_paths<'a>(repository: &'a Repository, task: &'a Task) -> [&'a Path; 5] {
    let mut paths = [
        repository.root_path.as_path(),
        repository.path.as_path(),
        repository.git_dir.as_path(),
        repository.common_git_dir.as_path(),
        task.worktree_path.as_path(),
    ];
    paths.sort_unstable_by_key(|path| Reverse(path.as_os_str().len()));
    paths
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
