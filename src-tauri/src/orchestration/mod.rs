mod approval;
mod images;
mod model;
mod monitor;
mod webhook;
mod process;
mod protocol;
mod question;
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
pub use approval::{Approval, ApprovalList};
pub use images::ImageInput;
use model::*;
pub use model::{
    ActivityPhase, Attachment, Launch, ModelOption, OutputKind, Settings, Stop, Task, TaskStatus, Usage, UsageState,
};
pub use store::StoredOutput;
pub(crate) use monitor::{notify, show as show_notification};
pub use webhook::{Target as WebhookTarget, send as send_webhook};
pub(crate) use store::{atomic_write, private_dir};
use std::{
    collections::HashMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Emitter, Manager as _};
use tokio::sync::{Mutex as AsyncMutex, Notify, watch};
use uuid::Uuid;

const MAX_ATTEMPTS: usize = 6;
const MAX_SWITCHES: usize = 2;
const MODEL_LIST_TTL: u64 = 10 * 60 * 1000;

pub struct Manager {
    directory: PathBuf,
    journal_lock: std::fs::File,
    inner: Mutex<Inner>,
    usage_probe: AsyncMutex<()>,
    usage_refresh_due: Notify,
    chat_updates: watch::Sender<u64>,
    live_previews: Mutex<HashMap<String, (String, String)>>,
    model_lists: Mutex<HashMap<Provider, (u64, Vec<ModelOption>)>>,
}

struct Inner {
    journal: store::Journal,
    jobs: HashMap<String, watch::Sender<Stop>>,
    approvals: Vec<approval::Pending>,
    session_approvals: approval::SessionApprovals,
    approval_revision: u64,
    probes_at: u64,
    shutting_down: bool,
    chat_activity: HashMap<String, (String, ActivityPhase)>,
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
            usage_probe: AsyncMutex::new(()),
            usage_refresh_due: Notify::new(),
            chat_updates: watch::channel(0).0,
            live_previews: Mutex::default(),
            model_lists: Mutex::default(),
            inner: Mutex::new(Inner {
                journal,
                jobs: HashMap::new(),
                approvals: Vec::new(),
                session_approvals: approval::SessionApprovals::default(),
                approval_revision: 0,
                probes_at: 0,
                shutting_down: false,
                chat_activity: HashMap::new(),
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

    fn emit_usage(&self, app: &AppHandle) -> Vec<Usage> {
        let inner = self.inner.lock().unwrap();
        let latest = inner.journal.usage.clone();
        let _ = app.emit("agent:usage-updated", &latest);
        latest
    }

    pub fn monitor_usage(app: AppHandle) {
        monitor::start(app);
    }

    pub async fn refresh_account_usage(
        &self,
        app: &AppHandle,
        path: &OsStr,
    ) -> Result<Vec<Usage>, String> {
        self.refresh(app, &self.directory, path, true).await
    }

    /// The models an Agent CLI offers, kept for a while since listing starts the CLI.
    pub async fn models(&self, provider: Provider, path: &OsStr) -> Result<Vec<ModelOption>, String> {
        if let Some((listed_at, models)) = self.model_lists.lock().unwrap().get(&provider)
            && timestamp().saturating_sub(*listed_at) < MODEL_LIST_TTL
        {
            return Ok(models.clone());
        }
        let models = usage::models(provider, &self.directory, path)
            .await
            .ok_or("Agent CLI에서 모델 목록을 가져오지 못했습니다. 설치와 로그인을 확인하세요.")?;
        self.model_lists
            .lock()
            .unwrap()
            .insert(provider, (timestamp(), models.clone()));
        Ok(models)
    }

    fn cache_windows(
        &self,
        app: &AppHandle,
        provider: Provider,
        windows: &[QuotaWindow],
    ) -> Result<(), String> {
        self.update(|data| {
            if let Some(status) = data
                .usage
                .iter_mut()
                .find(|usage| usage.provider == provider)
            {
                for window in windows {
                    if let Some(prior) = status
                        .windows
                        .iter_mut()
                        .find(|prior| prior.id == window.id)
                    {
                        let used = prior
                            .used_percent
                            .filter(|_| prior.reset_at == window.reset_at);
                        *prior = window.clone();
                        prior.used_percent =
                            prior.used_percent.or(used.filter(|used| *used < 100.0));
                    } else {
                        status.windows.push(window.clone());
                    }
                }
                status.updated_at = timestamp();
            }
            Ok(())
        })?;
        self.emit_usage(app);
        Ok(())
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
        let mut alert = None;
        match event {
            process::ApprovalEvent::Requested {
                mut request,
                session_id,
                sink,
            } => {
                let running = inner
                    .jobs
                    .get(&task.id)
                    .is_some_and(|job| *job.borrow() == Stop::KeepRunning);
                let Some(entry) = find(&inner.journal.tasks, &task.repository_id, &task.id)
                    .ok()
                    .and_then(|task| task.attempts.last())
                    .filter(|entry| {
                        running && entry.id == attempt && entry.provider == request.provider
                    })
                else {
                    let _ = sink.send(request.denied);
                    return;
                };
                let permission = session_id
                    // The journal may not have recorded the session yet when its first request arrives.
                    .filter(|id| entry.session_id.as_ref().is_none_or(|known| known == id))
                    .zip(request.session_key.take())
                    .map(|(session_id, key)| approval::SessionPermission {
                        repository_id: task.repository_id.clone(),
                        task_id: task.id.clone(),
                        provider: request.provider,
                        session_id,
                        key,
                    });
                if permission
                    .as_ref()
                    .is_some_and(|permission| inner.session_approvals.contains(permission))
                {
                    if let Some(reply) = request.allowed.take() {
                        let _ = sink.send(reply);
                        return;
                    }
                }
                let count = inner
                    .approvals
                    .iter()
                    .filter(|pending| pending.view.task_id == task.id)
                    .count();
                if count >= 16 {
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
                    can_allow_for_session: permission.is_some(),
                    session_scope: if permission.is_some() { request.session_scope.clone() } else { Vec::new() },
                    questions: request.questions.as_ref().map(|questions| questions.prompts.clone()),
                };
                let notifications = inner.journal.settings.notifications;
                alert = match view.questions.as_ref().and_then(|questions| questions.first()) {
                    Some(question) if notifications.question => {
                        Some((format!("{} 질문", view.provider.label()), format!("{}\n{}", task.title, question.prompt())))
                    }
                    None if notifications.approval => Some((
                        format!("{} 권한 요청", view.provider.label()),
                        format!("{}\n{}: {}", task.title, view.action, view.detail),
                    )),
                    _ => None,
                };
                inner.approvals.push(approval::Pending {
                    view,
                    attempt: attempt.into(),
                    request,
                    sink,
                    permission,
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
        drop(inner);
        if let Some((title, body)) = alert {
            monitor::notify(app, &title, &body);
        }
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
        for_session: bool,
    ) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let (index, attempt) = inner.pending_request(repository, task_id, id)?;
        if allow && inner.approvals[index].request.allowed.is_none() {
            return Err("실행 정보를 충분히 확인할 수 없어 이 요청을 승인할 수 없습니다.".into());
        }
        let permission = if for_session {
            Some(
                inner.approvals[index]
                    .permission
                    .as_ref()
                    .filter(|permission| {
                        allow
                            && attempt.session_id.as_deref().is_none_or(|known| known == permission.session_id)
                    })
                    .cloned()
                    .ok_or("현재 Agent 세션을 확인할 수 없어 세션 권한을 저장할 수 없습니다.")?,
            )
        } else {
            None
        };
        let pending = inner.approvals.remove(index);
        let reply = if allow {
            permission
                .as_ref()
                .and(pending.request.session_allowed)
                .or(pending.request.allowed)
                .expect("validated approval")
        } else {
            pending.request.denied
        };
        let result = pending
            .sink
            .send(reply)
            .map_err(|_| "CLI가 승인 요청을 이미 닫았습니다.".to_owned());
        if let Some(permission) = permission.filter(|_| result.is_ok()) {
            inner.approvals.retain_mut(|pending| {
                if pending.permission.as_ref() != Some(&permission) {
                    return true;
                }
                if let Some(reply) = pending.request.allowed.take() {
                    let _ = pending.sink.send(reply);
                }
                false
            });
            inner.session_approvals.remember(permission);
        }
        inner.emit_approvals(app, repository);
        result
    }

    pub fn answer_question(
        &self,
        app: &AppHandle,
        repository: &str,
        task_id: &str,
        id: &str,
        answers: std::collections::BTreeMap<String, Vec<String>>,
    ) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let (index, _) = inner.pending_request(repository, task_id, id)?;
        let request = &inner.approvals[index].request;
        let reply = request.questions.as_ref().ok_or("답변이 필요한 요청이 아닙니다.")?
            .reply(&request.wire_id, answers)?;
        let pending = inner.approvals.remove(index);
        let result = pending.sink.send(reply).map_err(|_| "CLI가 질문을 이미 닫았습니다.".to_owned());
        inner.emit_approvals(app, repository);
        result
    }

    pub fn context(&self, repository: &str, id: &str, handoff: &str) -> Result<String, String> {
        store::context(&self.directory, &self.get(repository, id)?, handoff)
    }

    /// A file sent with one of the task's messages, as its type and bytes.
    pub fn upload(&self, repository: &str, id: &str, upload: &str) -> Result<(String, Vec<u8>), String> {
        self.get(repository, id)?;
        images::read_upload(&store::task_dir(&self.directory, id)?, upload)
    }

    pub fn output(&self, repository: &str, id: &str) -> Result<Vec<StoredOutput>, String> {
        self.get(repository, id)?;
        store::output(&self.directory, id)
    }

    pub(crate) fn chat_updates(&self) -> watch::Receiver<u64> {
        self.chat_updates.subscribe()
    }

    pub(crate) fn chat_output(&self, task: &Task) -> Result<(Vec<StoredOutput>, Option<String>), String> {
        let live = self.live_previews.lock().unwrap();
        let preview = task.attempts.last().and_then(|attempt| {
            let (id, text) = live.get(&task.id)?;
            (task.status == TaskStatus::Running && *id == attempt.id).then(|| text.clone())
        });
        Ok((store::output(&self.directory, &task.id)?, preview))
    }

    fn update_live_preview(&self, task_id: &str, attempt_id: &str, text: &str) {
        let mut live = self.live_previews.lock().unwrap();
        let changed = if text.is_empty() {
            live.remove(task_id).is_some()
        } else if live.get(task_id).is_some_and(|(id, previous)| id == attempt_id && previous == text) {
            false
        } else {
            live.insert(task_id.to_owned(), (attempt_id.to_owned(), text.to_owned()));
            true
        };
        if changed {
            self.chat_updates.send_modify(|version| *version = version.wrapping_add(1));
        }
    }

    pub(crate) fn chat_phase(&self, task: &Task) -> Option<ActivityPhase> {
        if task.status != TaskStatus::Running {
            return None;
        }
        let attempt = task.attempts.last()?;
        let inner = self.inner.lock().unwrap();
        let (id, phase) = inner.chat_activity.get(&task.id)?;
        (*id == attempt.id).then_some(*phase)
    }

    fn observe_chat_activity(&self, task_id: &str, attempt_id: &str, phase: ActivityPhase) {
        let mut inner = self.inner.lock().unwrap();
        if inner.chat_activity.get(task_id).is_some_and(|(id, previous)| id == attempt_id && *previous == phase) {
            return;
        }
        inner.chat_activity.insert(task_id.to_owned(), (attempt_id.to_owned(), phase));
        self.chat_updates.send_modify(|version| *version = version.wrapping_add(1));
    }

    fn emit_output(&self, app: &AppHandle, event: OutputEvent) {
        let mut live = self.live_previews.lock().unwrap();
        if event.block.kind == OutputKind::Assistant
            && live.get(&event.task_id).is_some_and(|(id, _)| *id == event.attempt_id)
        {
            live.remove(&event.task_id);
        }
        let saved = store::append_output(
            &self.directory,
            &event.task_id,
            &event.attempt_id,
            &event.block,
            event.mobile_prompt,
            &event.attachments,
        );
        drop(live);
        if let Err(error) = saved {
            tracing::warn!(%error, "auto agent output");
        } else {
            self.chat_updates.send_modify(|version| *version = version.wrapping_add(1));
        }
        let _ = app.emit("task:output", event);
    }

    pub(crate) fn create_with_provider(
        &self,
        app: &AppHandle,
        repository: String,
        path: PathBuf,
        prompt: Option<&str>,
        provider: Option<Provider>,
    ) -> Result<Task, String> {
        self.sweep()?;
        let id = Uuid::new_v4().to_string();
        let task = self.update(|data| {
            if !data.settings.enabled_for(&repository) {
                return Err("설정에서 이 프로젝트의 Auto Agent 사용을 허용하세요.".into());
            }
            if provider.is_some_and(|provider| !data.settings.enabled_providers.contains(&provider)) {
                return Err("설정에서 선택한 Agent를 사용하도록 설정하세요.".into());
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
                initial_provider: provider,
                attempts: Vec::new(),
                turn: 0,
                has_prompt: prompt.is_some(),
                attachment_set: None,
                failover_count: 0,
                auto_failover_enabled: provider.is_none(),
                message: None,
                created_at: now,
                updated_at: now,
                revision: 1,
                anchor: None,
                worktree_review: None,
                process_group: None,
                context_requires_review: false,
                models: HashMap::new(),
            };
            data.tasks.push(task.clone());
            Ok(task)
        })?;
        emit_task(app, &task);
        Ok(task)
    }

    pub(crate) fn can_delete(&self, task: &Task) -> bool {
        !in_progress(task.status) && !Self::has_running_task(&self.inner.lock().unwrap(), task)
    }

    fn has_running_task(inner: &Inner, task: &Task) -> bool {
        inner.jobs.contains_key(&task.id) || task.process_group.is_some_and(process::group_alive)
    }

    pub(crate) fn delete_confirmed(
        &self,
        app: &AppHandle,
        repository: &str,
        id: &str,
        confirmed: bool,
    ) -> Result<(), String> {
        if !confirmed {
            return Err("작업 기록 삭제를 확인하세요.".into());
        }
        self.delete(repository, id)?;
        self.chat_updates.send_modify(|version| *version = version.wrapping_add(1));
        let _ = app.emit("task:deleted", serde_json::json!({
            "repositoryId": repository,
            "taskId": id
        }));
        Ok(())
    }

    pub fn delete(&self, repository: &str, id: &str) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        let task = find(&inner.journal.tasks, repository, id)?;
        if Self::has_running_task(&inner, task) {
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
        inner.session_approvals.retain_task_session(id, None);
        Ok(())
    }

    pub async fn refresh(
        &self,
        app: &AppHandle,
        root: &Path,
        path: &OsStr,
        explicit: bool,
    ) -> Result<Vec<Usage>, String> {
        let _probe = self.usage_probe.lock().await;
        if explicit {
            let inner = self.inner.lock().unwrap();
            if timestamp().saturating_sub(inner.probes_at) < 3_000 {
                return Ok(inner.journal.usage.clone());
            }
        }
        let queried_at = timestamp();
        let (claude, codex, cursor) = tokio::join!(
            usage::probe(Provider::Claude, root, path),
            usage::probe(Provider::Codex, root, path),
            usage::probe(Provider::Cursor, root, path),
        );
        let mut latest = vec![claude, codex, cursor];
        self.update(|data| {
            for status in &mut latest {
                let prior = data.usage.iter().find(|prior| {
                    prior.provider == status.provider
                        && prior.account_scope_id == status.account_scope_id
                });
                if status.provider == Provider::Codex
                    && status.state == UsageState::Unknown
                    && status.account_scope_id.is_some()
                {
                    if let Some(prior) = prior.filter(|prior| prior.state == UsageState::Exhausted)
                    {
                        *status = prior.clone();
                    }
                }
                if let Some(prior) = prior.filter(|prior| {
                    !prior.windows.is_empty()
                        && status.authenticated != Some(false)
                        && !matches!(
                            status.state,
                            UsageState::AuthenticationRequired | UsageState::Unavailable
                        )
                        && (status.windows.is_empty() || prior.updated_at >= queried_at)
                }) {
                    status.windows.clone_from(&prior.windows);
                    status.updated_at = prior.updated_at;
                }
            }
            data.usage = latest;
            Ok(())
        })?;
        self.inner.lock().unwrap().probes_at = timestamp();
        Ok(self.emit_usage(app))
    }

    pub fn start(
        &self,
        app: &AppHandle,
        repository: &str,
        id: &str,
        launch: Launch,
        followup: Option<String>,
        new_images: Vec<ImageInput>,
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
        let added_images = new_images.len();
        let next_turn = task.status == TaskStatus::Completed;
        let directory = store::task_dir(&self.directory, id)?;
        let has_request =
            task.has_prompt && !next_turn && store::request_path(&directory, task.turn).is_file();
        let input = run_input(followup.as_deref(), added_images, has_request);
        if next_turn && input.is_none() {
            return Err("이어갈 프롬프트를 입력하세요.".into());
        }
        if !next_turn && task.attempts_toward_limit().count() >= MAX_ATTEMPTS {
            return Err("이 요청에서 허용된 실행 횟수를 모두 사용했습니다.".into());
        }
        if task.context_requires_review && !launch.confirm_context {
            return Err("민감정보를 가린 컨텍스트를 확인하고 전송을 승인하세요.".into());
        }
        if let Some(model) = launch.model.as_deref() {
            choose_model(task, launch.provider, model)?;
        }
        let previous_attachments = task.attachment_set;
        if next_turn || launch.omit_saved_images {
            task.attachment_set = None;
        }
        let mut uploads = Vec::new();
        let staged = if added_images > 0 {
            let mut combined = images::load(&directory, task.attachment_set)?;
            uploads = images::keep(&directory, &new_images)?;
            combined.extend(new_images);
            let staged = images::Staged::save(&directory, &combined)?;
            task.attachment_set = Some(staged.id);
            Some(staged)
        } else {
            None
        };
        if next_turn {
            task.turn = task
                .turn
                .checked_add(1)
                .ok_or("이 작업에 프롬프트를 더 저장할 수 없습니다.")?;
            task.failover_count = 0;
        }
        let mobile_initial = if launch.mobile_prompt && input.is_none() && has_request {
            Some(std::fs::read_to_string(store::request_path(&directory, task.turn))
                .map_err(|_| "저장한 모바일 프롬프트를 읽을 수 없습니다.")?)
        } else {
            None
        };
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
        if let Some(staged) = staged {
            staged.commit();
        }
        if let Some(previous) = previous_attachments.filter(|id| task.attachment_set != Some(*id)) {
            images::remove(&directory, previous);
        }
        inner.journal = next;
        inner.jobs.insert(id.to_owned(), control);
        drop(inner);
        emit_task(app, &task);
        if let Some(input) = input.or_else(|| mobile_initial.as_deref().map(|text| {
            text.strip_prefix("# 사용자 요구사항\n").unwrap_or(text).trim()
        })) {
            self.emit_output(
                app,
                OutputEvent {
                    repository_id: task.repository_id.clone(),
                    task_id: task.id.clone(),
                    attempt_id: task.id.clone(),
                    mobile_prompt: launch.mobile_prompt,
                    block: OutputBlock {
                        kind: OutputKind::User,
                        text: if added_images == 0 {
                            input.into()
                        } else {
                            format!("{input}\n\n이미지 {added_images}개 첨부")
                        },
                    },
                    attachments: uploads,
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

    pub(crate) fn resume_review(
        &self,
        app: &AppHandle,
        repository: &str,
        worktree: &Path,
        id: &str,
        provider: Provider,
        prompt: String,
    ) -> Result<Task, String> {
        let task = self.get(repository, id)?;
        let current_provider = task
            .active_agent
            .or_else(|| task.attempts.last().map(|attempt| attempt.provider))
            .or(task.initial_provider);
        if task.worktree_path != worktree || current_provider != Some(provider) {
            return Err("리뷰를 전달할 Agent 세션 또는 Worktree가 변경되었습니다.".into());
        }
        if !matches!(
            task.status,
            TaskStatus::Idle | TaskStatus::AwaitingUser | TaskStatus::Paused | TaskStatus::Completed | TaskStatus::Failed
        ) || task.context_requires_review
            || task.worktree_review.is_some()
        {
            return Err("Agent 세션에서 사용자 확인을 마치고 입력할 수 있을 때 다시 시도하세요.".into());
        }
        if !self.settings().enabled_providers.contains(&provider) {
            return Err("설정에서 선택한 Agent를 사용하도록 설정하세요.".into());
        }
        self.start(
            app,
            repository,
            id,
            Launch {
                provider: Some(provider),
                disable_automatic_failover: true,
                ..Launch::default()
            },
            Some(prompt),
            Vec::new(),
        )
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
        inner.chat_activity.remove(&task.id);
        self.live_previews.lock().unwrap().remove(&task.id);
        let current = find(&inner.journal.tasks, &task.repository_id, &task.id).cloned();
        let notify = inner.journal.settings.notifications.completion && !inner.shutting_down;
        drop(inner);
        if let Ok(current) = current {
            emit_task(app, &current);
            if let Some(title) = notify.then(|| completion_title(current.status)).flatten() {
                let body = current.message.as_deref().map_or_else(|| current.title.clone(), |message| format!("{}\n{message}", current.title));
                monitor::notify(app, title, &body);
            }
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

    pub fn task(&self, repository: &str, id: &str) -> Option<Task> {
        self.get(repository, id).ok()
    }

    pub fn has_task(&self, repository: &str, id: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        inner
            .journal
            .tasks
            .iter()
            .any(|task| task.id == id && task.repository_id == repository)
    }

    pub fn job_alive(&self, id: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.jobs.contains_key(id)
            || inner
                .journal
                .tasks
                .iter()
                .any(|task| task.id == id && task.process_group.is_some_and(process::group_alive))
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
            inner.session_approvals.retain_task_session(&id, None);
            let _ = std::fs::remove_dir_all(store::task_dir(&self.directory, &id)?);
        }
        Ok(())
    }
}

impl Inner {
    fn pending_request(&self, repository: &str, task_id: &str, id: &str) -> Result<(usize, &Attempt), String> {
        let task = find(&self.journal.tasks, repository, task_id)?;
        if !self.jobs.get(task_id).is_some_and(|job| *job.borrow() == Stop::KeepRunning) {
            return Err("이미 종료된 Agent 요청입니다.".into());
        }
        let attempt = task.attempts.last().ok_or("요청을 보낸 Agent 실행이 없습니다.")?;
        let index = self.approvals.iter().position(|pending| {
            pending.view.id == id && pending.view.repository_id == repository
                && pending.view.task_id == task_id && pending.attempt == attempt.id
        }).ok_or("이미 처리되었거나 취소된 Agent 요청입니다.")?;
        Ok((index, attempt))
    }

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

pub(crate) fn prompt_title(prompt: &str) -> String {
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

/// The text this run adds to the request. A new task's first run already has its prompt saved,
/// so the stand-in text is only for images sent without one.
fn run_input(followup: Option<&str>, added_images: usize, has_request: bool) -> Option<&str> {
    followup
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .or_else(|| (added_images > 0 && !has_request).then_some("첨부한 이미지를 확인해 주세요."))
}

fn choose_model(task: &mut Task, provider: Option<Provider>, model: &str) -> Result<(), String> {
    let provider = provider
        .or_else(|| task.attempts.last().map(|attempt| attempt.provider))
        .or(task.initial_provider)
        .ok_or("모델을 고르려면 먼저 Agent를 선택하세요.")?;
    if model.is_empty() {
        task.models.remove(&provider);
    } else if valid_model(model) {
        task.models.insert(provider, model.to_owned());
    } else {
        return Err("모델 이름을 확인하세요.".into());
    }
    Ok(())
}

fn bump(task: &mut Task) {
    task.updated_at = timestamp();
    task.revision += 1;
}

fn completion_title(status: TaskStatus) -> Option<&'static str> {
    match status {
        TaskStatus::Completed => Some("Agent 작업 완료"),
        TaskStatus::Failed => Some("Agent 작업 실패"),
        TaskStatus::AwaitingUser | TaskStatus::WaitingForQuota | TaskStatus::LimitDetected => Some("Agent 작업 확인 필요"),
        _ => None,
    }
}

fn emit_task(app: &AppHandle, task: &Task) {
    let _ = app.emit("task:updated", task);
    if let Some(manager) = app.try_state::<Manager>() {
        manager.chat_updates.send_modify(|version| *version = version.wrapping_add(1));
    }
    if let Some(scheduler) = app.try_state::<crate::scheduler::Scheduler>() {
        scheduler.observe(app, task);
    }
}

pub(crate) fn in_progress(status: TaskStatus) -> bool {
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
