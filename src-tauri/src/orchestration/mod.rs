mod approval;
mod model;
mod process;
mod protocol;
mod runner;
mod store;
mod usage;

#[cfg(test)]
mod tests;

use crate::{
    context::{self, AgentProvider as Provider},
    git,
    repository::timestamp,
    state::Workspace,
};
pub use approval::ApprovalList;
use model::*;
pub use model::{Launch, Settings, Stop, Task, Usage};
use std::{
    collections::HashMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Emitter, Manager as _};
use tokio::sync::watch;
use uuid::Uuid;

const MAX_ATTEMPTS: usize = 6;
const MAX_SWITCHES: usize = 2;

pub struct Manager {
    directory: PathBuf,
    journal_lock: std::fs::File,
    inner: Mutex<Inner>,
}

struct Inner {
    journal: store::Journal,
    jobs: HashMap<String, watch::Sender<Stop>>,
    approvals: Vec<approval::Pending>,
    approval_revision: u64,
    probes_at: u64,
    shutting_down: bool,
}

impl Manager {
    pub fn open(directory: PathBuf) -> Result<Self, String> {
        let lock = store::lock(&directory)?;
        let mut journal = store::open(&directory)?;
        let mut changed = false;
        for task in &mut journal.tasks {
            if in_progress(task.status) {
                checkpoint_interruption(task);
                changed = true;
            }
            if task
                .process_group
                .is_some_and(|group| !process::group_alive(group))
            {
                task.process_group = None;
                changed = true;
            }
        }
        if changed {
            store::save(&directory, &journal)?;
        }
        let manager = Self {
            directory,
            journal_lock: lock,
            inner: Mutex::new(Inner {
                journal,
                jobs: HashMap::new(),
                approvals: Vec::new(),
                approval_revision: 0,
                probes_at: 0,
                shutting_down: false,
            }),
        };
        manager.sweep()?;
        Ok(manager)
    }

    pub fn settings(&self) -> Settings {
        self.inner.lock().unwrap().journal.settings.clone()
    }

    pub fn update_settings(&self, settings: Settings, confirmed: bool) -> Result<(), String> {
        settings.validate()?;
        self.update(|data| {
            let previous = &data.settings;
            let consent_required = settings.enabled
                && (!previous.enabled
                    || (settings.mode == Mode::Automatic && previous.mode != Mode::Automatic)
                    || settings
                        .transfers
                        .iter()
                        .any(|rule| rule.allowed && !previous.allows(rule.source, rule.target)));
            if consent_required && !confirmed {
                return Err("Agent 간 컨텍스트 전달에 동의한 후 설정을 저장하세요.".into());
            }
            data.settings = settings;
            Ok(())
        })
    }

    pub fn tasks(&self, repository: &str) -> Vec<Task> {
        self.inner
            .lock()
            .unwrap()
            .journal
            .tasks
            .iter()
            .filter(|task| task.repository_id == repository)
            .cloned()
            .collect()
    }

    pub fn status(&self) -> Vec<Usage> {
        self.inner.lock().unwrap().journal.usage.clone()
    }

    pub fn pending_approvals(&self, repository: &str) -> ApprovalList {
        self.inner.lock().unwrap().approval_list(repository)
    }

    fn approval_event(
        &self,
        app: &AppHandle,
        task: &Task,
        attempt: &str,
        event: process::ApprovalEvent,
    ) {
        let mut inner = self.inner.lock().unwrap();
        match event {
            process::ApprovalEvent::Requested(request, sink) => {
                let valid = inner
                    .jobs
                    .get(&task.id)
                    .is_some_and(|job| *job.borrow() == Stop::KeepRunning)
                    && find(&inner.journal.tasks, &task.repository_id, &task.id)
                        .ok()
                        .and_then(|task| task.attempts.last())
                        .is_some_and(|entry| entry.id == attempt);
                let count = inner
                    .approvals
                    .iter()
                    .filter(|pending| pending.view.task_id == task.id)
                    .count();
                if !valid || count >= 16 {
                    let _ = sink.send(request.denied);
                    return;
                }
                let view = approval::Approval {
                    id: Uuid::new_v4().to_string(),
                    task_id: task.id.clone(),
                    repository_id: task.repository_id.clone(),
                    provider: request.provider,
                    action: request.action.into(),
                    detail: request.detail.clone(),
                    can_allow: request.allowed.is_some(),
                };
                inner.approvals.push(approval::Pending {
                    view,
                    attempt: attempt.into(),
                    request,
                    sink,
                });
            }
            process::ApprovalEvent::Revoked(id) => {
                let count = inner.approvals.len();
                inner.approvals.retain(|item| {
                    item.view.task_id != task.id
                        || item.attempt != attempt
                        || item.request.wire_id != id
                });
                if count == inner.approvals.len() {
                    return;
                }
            }
        }
        inner.emit_approvals(app, &task.repository_id);
    }

    fn clear_approvals(&self, app: &AppHandle, task: &Task) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let count = inner.approvals.len();
        inner.approvals.retain(|item| item.view.task_id != task.id);
        let unresolved = count != inner.approvals.len();
        if unresolved {
            inner.emit_approvals(app, &task.repository_id);
        }
        unresolved
    }

    pub fn answer_approval(
        &self,
        app: &AppHandle,
        repository: &str,
        task_id: &str,
        id: &str,
        allow: bool,
    ) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let task = find(&inner.journal.tasks, repository, task_id)?;
        if !inner
            .jobs
            .get(task_id)
            .is_some_and(|job| *job.borrow() == Stop::KeepRunning)
        {
            return Err("이미 종료된 승인 요청입니다.".into());
        }
        let attempt = task
            .attempts
            .last()
            .ok_or("승인 요청을 보낸 실행이 없습니다.")?;
        let index = inner
            .approvals
            .iter()
            .position(|pending| {
                pending.view.id == id
                    && pending.view.repository_id == repository
                    && pending.view.task_id == task_id
                    && pending.attempt == attempt.id
            })
            .ok_or("이미 처리되었거나 취소된 승인 요청입니다.")?;
        if allow && inner.approvals[index].request.allowed.is_none() {
            return Err("실행 정보를 충분히 확인할 수 없어 이 요청을 승인할 수 없습니다.".into());
        }
        let pending = inner.approvals.remove(index);
        let reply = if allow {
            pending.request.allowed.expect("validated approval")
        } else {
            pending.request.denied
        };
        let result = pending
            .sink
            .send(reply)
            .map_err(|_| "CLI가 승인 요청을 이미 닫았습니다.".to_owned());
        inner.emit_approvals(app, repository);
        result
    }

    pub fn context(&self, repository: &str, id: &str, handoff: &str) -> Result<String, String> {
        store::context(&self.directory, &self.get(repository, id)?, handoff)
    }

    pub fn create(
        &self,
        app: &AppHandle,
        repository: String,
        path: PathBuf,
        prompt: Option<&str>,
    ) -> Result<Task, String> {
        self.sweep()?;
        let id = Uuid::new_v4().to_string();
        let task = self.update(|data| {
            if !data.settings.enabled_for(&repository) {
                return Err("설정에서 이 프로젝트의 Auto Agent 사용을 허용하세요.".into());
            }
            if data.tasks.len() >= 128 {
                return Err("Auto Agent 작업을 최대 128개까지 저장할 수 있습니다.".into());
            }
            if let Some(prompt) = prompt {
                store::requirements(&self.directory, &id, 0, prompt, false)?;
            }
            let now = timestamp();
            let title = prompt.map_or_else(|| "Auto Agent".into(), prompt_title);
            let task = Task {
                id,
                repository_id: repository,
                worktree_path: path,
                title,
                status: TaskStatus::Idle,
                active_agent: None,
                attempts: Vec::new(),
                turn: 0,
                has_prompt: prompt.is_some(),
                failover_count: 0,
                auto_failover_enabled: true,
                message: None,
                created_at: now,
                updated_at: now,
                revision: 1,
                anchor: None,
                worktree_review: None,
                process_group: None,
                context_requires_review: false,
            };
            data.tasks.push(task.clone());
            Ok(task)
        })?;
        emit_task(app, &task);
        Ok(task)
    }

    pub fn delete(&self, repository: &str, id: &str) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let task = find(&inner.journal.tasks, repository, id)?;
        if inner.jobs.contains_key(id) || task.process_group.is_some_and(process::group_alive) {
            return Err("실행 중인 작업의 기록은 제거할 수 없습니다.".into());
        }
        let dir = store::task_dir(&self.directory, id)?;
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|error| error.to_string())?;
        }
        let mut next = inner.journal.clone();
        next.tasks.retain(|task| task.id != id);
        store::save(&self.directory, &next)?;
        inner.journal = next;
        Ok(())
    }

    pub async fn refresh(
        &self,
        app: &AppHandle,
        root: &Path,
        path: &OsStr,
        explicit: bool,
    ) -> Result<Vec<Usage>, String> {
        if explicit {
            let mut inner = self.inner.lock().unwrap();
            let now = timestamp();
            if now.saturating_sub(inner.probes_at) < 3_000 {
                return Ok(inner.journal.usage.clone());
            }
            inner.probes_at = now;
        }
        let (claude, codex, cursor) = tokio::join!(
            usage::probe(Provider::Claude, root, path),
            usage::probe(Provider::Codex, root, path),
            usage::probe(Provider::Cursor, root, path),
        );
        let mut latest = vec![claude, codex, cursor];
        self.update(|data| {
            for status in &mut latest {
                if status.provider == Provider::Codex
                    && status.state == UsageState::Unknown
                    && status.account_scope_id.is_some()
                {
                    if let Some(prior) = data.usage.iter().find(|prior| {
                        prior.provider == status.provider
                            && prior.account_scope_id == status.account_scope_id
                            && prior.state == UsageState::Exhausted
                    }) {
                        *status = prior.clone();
                    }
                }
            }
            data.usage = latest.clone();
            Ok(())
        })?;
        let _ = app.emit("agent:usage-updated", &latest);
        Ok(latest)
    }

    pub fn start(
        &self,
        app: &AppHandle,
        repository: &str,
        id: &str,
        launch: Launch,
        followup: Option<String>,
    ) -> Result<Task, String> {
        let mut inner = self.inner.lock().unwrap();
        let mut next = inner.journal.clone();
        if inner.shutting_down || !next.settings.enabled_for(repository) {
            return Err("이 프로젝트에서 Auto Agent를 실행할 수 없습니다.".into());
        }
        let task = find_mut(&mut next.tasks, repository, id)?;
        if task.status == TaskStatus::Cancelled
            || inner.jobs.contains_key(id)
            || inner.journal.tasks.iter().any(|other| {
                other.worktree_path == task.worktree_path
                    && (inner.jobs.contains_key(&other.id)
                        || other.process_group.is_some_and(process::group_alive))
            })
        {
            return Err(
                "이 Worktree에 실행 중인 작업이 있거나 이 작업이 이미 종료되었습니다.".into(),
            );
        }
        let input = followup
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        let next_turn = task.status == TaskStatus::Completed;
        if next_turn && input.is_none() {
            return Err("이어갈 프롬프트를 입력하세요.".into());
        }
        if !next_turn && task.attempts_toward_limit().count() >= MAX_ATTEMPTS {
            return Err("이 요청에서 허용된 실행 횟수를 모두 사용했습니다.".into());
        }
        if task.context_requires_review && !launch.confirm_context {
            return Err("민감정보를 가린 컨텍스트를 확인하고 전송을 승인하세요.".into());
        }
        let directory = store::task_dir(&self.directory, id)?;
        if next_turn {
            task.turn = task
                .turn
                .checked_add(1)
                .ok_or("이 작업에 프롬프트를 더 저장할 수 없습니다.")?;
            task.failover_count = 0;
        }
        let has_request =
            task.has_prompt && !next_turn && store::request_path(&directory, task.turn).is_file();
        if let Some(input) = input {
            store::requirements(&self.directory, id, task.turn, input, has_request)?;
            if task.turn == 0 && !has_request {
                task.title = prompt_title(input);
            }
        } else if !has_request {
            return Err("작업 프롬프트를 입력하세요.".into());
        }
        task.has_prompt = true;
        task.process_group = None;
        task.status = TaskStatus::SwitchingAgent;
        task.message = None;
        bump(task);
        let task = task.clone();
        let (control, receiver) = watch::channel(Stop::KeepRunning);
        store::save(&self.directory, &next)?;
        inner.journal = next;
        inner.jobs.insert(id.to_owned(), control);
        drop(inner);
        emit_task(app, &task);
        if let Some(input) = input {
            let _ = app.emit(
                "task:output",
                OutputEvent {
                    repository_id: task.repository_id.clone(),
                    task_id: task.id.clone(),
                    attempt_id: task.id.clone(),
                    block: OutputBlock {
                        kind: OutputKind::User,
                        text: input.into(),
                    },
                },
            );
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let manager = app.state::<Self>();
            let result = manager.drive(&app, &task, launch, receiver.clone()).await;
            manager.clear_approvals(&app, &task);
            manager.finish_job(&app, &task, result, &receiver);
        });
        Ok(self.get(repository, id)?)
    }

    fn finish_job(
        &self,
        app: &AppHandle,
        task: &Task,
        result: Result<(), String>,
        receiver: &watch::Receiver<Stop>,
    ) {
        let mut inner = self.inner.lock().unwrap();
        if inner.shutting_down && *receiver.borrow() == Stop::Pause {
            inner.jobs.remove(&task.id);
            return;
        }
        let mut next = inner.journal.clone();
        if let Ok(entry) = find_mut(&mut next.tasks, &task.repository_id, &task.id) {
            if finalize_job_state(entry, stopped_status(*receiver.borrow()), result) {
                bump(entry);
                match store::save(&self.directory, &next) {
                    Ok(()) => inner.journal = next,
                    Err(error) => tracing::error!(%error, "auto agent journal"),
                }
            }
        }
        inner.jobs.remove(&task.id);
        let current = find(&inner.journal.tasks, &task.repository_id, &task.id).cloned();
        drop(inner);
        if let Ok(current) = current {
            emit_task(app, &current);
        }
    }

    pub fn stop(
        &self,
        app: &AppHandle,
        repository: &str,
        id: &str,
        requested: Stop,
    ) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let task = find(&inner.journal.tasks, repository, id)?.clone();
        if matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled) {
            return Err("이미 종료된 Auto Agent 작업입니다.".into());
        }
        if let Some(job) = inner.jobs.get(id) {
            if let Stop::Switch(provider) = requested {
                let settings = &inner.journal.settings;
                if task.status != TaskStatus::Running
                    || *job.borrow() != Stop::KeepRunning
                    || task.active_agent == Some(provider)
                    || task.failover_count >= MAX_SWITCHES
                    || !settings.enabled_for(repository)
                    || !settings.enabled_providers.contains(&provider)
                    || task
                        .attempts
                        .iter()
                        .any(|attempt| !settings.allows(attempt.provider, provider))
                {
                    return Err(
                        "현재 상태 또는 전달 정책에서 선택한 Agent로 전환할 수 없습니다.".into(),
                    );
                }
            }
            if *job.borrow() != Stop::Cancel {
                job.send_replace(requested);
            }
            return Ok(());
        }
        if requested == Stop::Cancel && !task.process_group.is_some_and(process::group_alive) {
            let mut next = inner.journal.clone();
            let entry = find_mut(&mut next.tasks, repository, id)?;
            entry.status = TaskStatus::Cancelled;
            entry.message = None;
            entry.process_group = None;
            bump(entry);
            let current = entry.clone();
            store::save(&self.directory, &next)?;
            inner.journal = next;
            drop(inner);
            emit_task(app, &current);
            return Ok(());
        }
        Err("제어할 실행 중인 Auto Agent가 없습니다.".into())
    }

    pub fn set_task_automation(
        &self,
        app: &AppHandle,
        repository: &str,
        id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        let task = self.get(repository, id)?;
        self.change(app, &task, |entry| entry.auto_failover_enabled = enabled)?;
        Ok(())
    }

    pub fn reserves(&self, cwd: &Path) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.journal.tasks.iter().any(|task| {
            task.worktree_path == cwd
                && (inner.jobs.contains_key(&task.id)
                    || task.process_group.is_some_and(process::group_alive))
        })
    }

    pub fn has_running(&self) -> bool {
        !self.inner.lock().unwrap().jobs.is_empty()
    }

    pub fn cancel_repository(&self, repository: &str) {
        let inner = self.inner.lock().unwrap();
        for task in inner
            .journal
            .tasks
            .iter()
            .filter(|task| task.repository_id == repository)
        {
            if let Some(job) = inner.jobs.get(&task.id) {
                job.send_replace(Stop::Cancel);
            }
        }
    }

    pub fn shutdown(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.shutting_down = true;
        let mut next = inner.journal.clone();
        let mut changed = false;
        for task in &mut next.tasks {
            let Some(job) = inner.jobs.get(&task.id) else {
                continue;
            };
            if *job.borrow() == Stop::Cancel {
                if finalize_job_state(task, Some(TaskStatus::Cancelled), Ok(())) {
                    bump(task);
                    changed = true;
                }
            } else if in_progress(task.status) {
                checkpoint_interruption(task);
                changed = true;
            }
        }
        if changed {
            match store::save(&self.directory, &next) {
                Ok(()) => inner.journal = next,
                Err(error) => tracing::error!(%error, "auto agent shutdown checkpoint"),
            }
        }
        for task in &inner.journal.tasks {
            if let Some(job) = inner.jobs.get(&task.id) {
                if *job.borrow() != Stop::Cancel {
                    job.send_replace(Stop::Pause);
                }
                if let Some(group) = task.process_group {
                    process::signal(group, true);
                }
            }
        }
    }

    fn update<R>(
        &self,
        update: impl FnOnce(&mut store::Journal) -> Result<R, String>,
    ) -> Result<R, String> {
        let mut inner = self.inner.lock().unwrap();
        if inner.shutting_down {
            return Err("앱을 종료하는 중입니다.".into());
        }
        let mut next = inner.journal.clone();
        let result = update(&mut next)?;
        store::save(&self.directory, &next)?;
        inner.journal = next;
        Ok(result)
    }

    fn get(&self, repository: &str, id: &str) -> Result<Task, String> {
        Ok(find(&self.inner.lock().unwrap().journal.tasks, repository, id)?.clone())
    }

    fn change(
        &self,
        app: &AppHandle,
        task: &Task,
        change: impl FnOnce(&mut Task),
    ) -> Result<Task, String> {
        let current = self.update(|data| {
            let entry = find_mut(&mut data.tasks, &task.repository_id, &task.id)?;
            change(entry);
            bump(entry);
            Ok(entry.clone())
        })?;
        emit_task(app, &current);
        Ok(current)
    }

    fn sweep(&self) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let days = u64::from(inner.journal.settings.retention_days);
        let cutoff = timestamp().saturating_sub(days * 86_400_000);
        let expired: Vec<_> = inner
            .journal
            .tasks
            .iter()
            .filter(|task| {
                matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled)
                    && task.updated_at < cutoff
                    && task.process_group.is_none()
                    && !inner.jobs.contains_key(&task.id)
            })
            .map(|task| task.id.clone())
            .collect();
        if expired.is_empty() {
            return Ok(());
        }
        let mut next = inner.journal.clone();
        next.tasks.retain(|task| !expired.contains(&task.id));
        store::save(&self.directory, &next)?;
        inner.journal = next;
        for id in expired {
            let _ = std::fs::remove_dir_all(store::task_dir(&self.directory, &id)?);
        }
        Ok(())
    }
}

impl Inner {
    fn approval_list(&self, repository: &str) -> ApprovalList {
        ApprovalList {
            revision: self.approval_revision,
            requests: self
                .approvals
                .iter()
                .filter(|item| item.view.repository_id == repository)
                .map(|item| item.view.clone())
                .collect(),
        }
    }

    fn emit_approvals(&mut self, app: &AppHandle, repository: &str) {
        self.approval_revision += 1;
        let _ = app.emit(
            "task:approvals",
            (repository, self.approval_list(repository)),
        );
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        // A concurrent fork can briefly retain a copy of the descriptor before exec.
        if let Err(error) = self.journal_lock.unlock() {
            tracing::error!(%error, "auto agent journal unlock");
        }
    }
}

pub fn journal_in_use(directory: &Path) -> bool {
    let Ok(lock) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(directory.join("journal.lock"))
    else {
        return false;
    };
    matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock))
}

fn prompt_title(prompt: &str) -> String {
    prompt
        .trim()
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(80)
        .collect()
}

fn checkpoint_interruption(task: &mut Task) {
    task.active_agent = None;
    if task.status == TaskStatus::PreparingContext
        && task.attempts.last().is_some_and(|attempt| {
            attempt.turn == task.turn && attempt.outcome == Some(TaskStatus::Completed)
        })
    {
        task.status = TaskStatus::Completed;
        task.message = None;
    } else {
        task.status = TaskStatus::Paused;
        task.message = Some(
            "앱 종료로 일시 중지된 작업입니다. 이전 작업을 이어서 진행할 수 있습니다.".into(),
        );
        if let Some(attempt) = task
            .attempts
            .last_mut()
            .filter(|attempt| attempt.ended_at.is_none())
        {
            attempt.ended_at = Some(timestamp());
            attempt.outcome = Some(TaskStatus::Paused);
        }
    }
    bump(task);
}

fn finalize_job_state(
    entry: &mut Task,
    stopped: Option<TaskStatus>,
    result: Result<(), String>,
) -> bool {
    if entry.status == TaskStatus::PreparingContext
        && entry
            .attempts
            .last()
            .is_some_and(|attempt| attempt.outcome == Some(TaskStatus::Completed))
    {
        entry.status = TaskStatus::Completed;
        if result.is_err() {
            entry.message = Some("응답은 완료됐지만 인계 기록을 저장하지 못했습니다.".into());
        }
        return true;
    }
    if entry.status == TaskStatus::Failed && entry.process_group.is_some() {
        return false;
    }
    if stopped.is_none() && result.is_ok() {
        return false;
    }
    if matches!(entry.status, TaskStatus::Completed | TaskStatus::Cancelled) {
        if result.is_err() {
            entry.message = Some("실행 결과는 저장했지만 인계 기록을 추가하지 못했습니다.".into());
            return true;
        }
        return false;
    }
    let status = stopped.unwrap_or(TaskStatus::Failed);
    entry.status = status;
    entry.active_agent = None;
    entry.message = result.err().map(|message| context::redact(&message));
    if let Some(attempt) = entry
        .attempts
        .last_mut()
        .filter(|attempt| attempt.ended_at.is_none())
    {
        attempt.ended_at = Some(timestamp());
        attempt.outcome = Some(status);
    }
    true
}

fn find<'a>(tasks: &'a [Task], repository: &str, id: &str) -> Result<&'a Task, String> {
    tasks
        .iter()
        .find(|task| task.id == id && task.repository_id == repository)
        .ok_or_else(|| "이 프로젝트에서 해당 작업을 찾을 수 없습니다.".into())
}

fn find_mut<'a>(tasks: &'a mut [Task], repository: &str, id: &str) -> Result<&'a mut Task, String> {
    tasks
        .iter_mut()
        .find(|task| task.id == id && task.repository_id == repository)
        .ok_or_else(|| "이 프로젝트에서 해당 작업을 찾을 수 없습니다.".into())
}

fn bump(task: &mut Task) {
    task.updated_at = timestamp();
    task.revision += 1;
}

fn emit_task(app: &AppHandle, task: &Task) {
    let _ = app.emit("task:updated", task);
}

fn in_progress(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Running
            | TaskStatus::LimitDetected
            | TaskStatus::StoppingAgent
            | TaskStatus::PreparingContext
            | TaskStatus::SwitchingAgent
    )
}

fn stopped_status(stop: Stop) -> Option<TaskStatus> {
    match stop {
        Stop::Pause => Some(TaskStatus::Paused),
        Stop::Cancel => Some(TaskStatus::Cancelled),
        Stop::KeepRunning | Stop::Switch(_) => None,
    }
}
