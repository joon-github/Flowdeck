use super::{Scheduler, engine::Gate, model::ScheduledTask};
use crate::{
    git,
    orchestration::{Launch, Manager, UsageState},
    state::Workspace,
};
use tauri::{AppHandle, Manager as _};

const MAX_RUNNING: usize = 2;
pub const BUSY_WORKTREE: &str = "같은 Worktree에서 Agent가 실행 중";

pub enum Launched {
    Started(String, Option<String>),
    // The execution was cancelled or deleted while waiting for registration.
    Withdrawn,
    Busy,
}

pub async fn gate(app: &AppHandle, schedule: &ScheduledTask) -> Gate {
    let state = app.state::<Workspace>();
    let manager = app.state::<Manager>();
    let Ok(repository) = state.repository(&schedule.repository_id) else {
        return Gate::RepositoryMissing;
    };
    let repository = repository.snapshot();
    let path = &schedule.worktree_path;
    if repository.root_path != *path || !path.is_dir() {
        return Gate::Blocked("작업 경로가 저장소 루트와 다르거나 존재하지 않음".into());
    }
    match git::status(path, state.path_env(), &repository.id, 0).await {
        Ok(status) if status.in_progress.is_some() => {
            return Gate::Blocked("Git 병합·리베이스·체리픽이 진행 중".into());
        }
        Ok(status) if status.head.is_some() => {}
        _ => return Gate::Blocked("Git HEAD를 확인할 수 없음".into()),
    }
    if state.terminals.has_agent_in(path) || manager.reserves(path) {
        return Gate::Busy(BUSY_WORKTREE.into());
    }
    let running = app
        .state::<Scheduler>()
        .book
        .lock()
        .unwrap()
        .running_count();
    if running >= MAX_RUNNING {
        return Gate::Busy("동시 실행 한도".into());
    }
    let settings = manager.settings();
    if !settings.enabled_for(&schedule.repository_id) {
        return Gate::Blocked("이 프로젝트에서 Auto Agent 사용이 허용되지 않음".into());
    }
    let Some(provider) = schedule.agent.provider() else {
        return Gate::Ready;
    };
    let label = provider.label();
    if !settings.enabled_providers.contains(&provider) {
        return Gate::Blocked(format!("설정에서 {label}을(를) 사용하지 않음"));
    }
    let latest = manager
        .status()
        .into_iter()
        .filter(|usage| usage.provider == provider)
        .max_by_key(|usage| usage.updated_at);
    match latest.map(|usage| usage.state) {
        Some(UsageState::AuthenticationRequired) => Gate::Blocked(format!("{label} 인증이 필요함")),
        Some(UsageState::Unavailable) => Gate::Blocked(format!("{label}을(를) 사용할 수 없음")),
        Some(UsageState::Exhausted) => Gate::Blocked(format!("{label} 사용량이 소진됨")),
        _ => Gate::Ready,
    }
}

pub async fn launch(
    app: &AppHandle,
    schedule: &ScheduledTask,
    execution: &str,
) -> Result<Launched, String> {
    let state = app.state::<Workspace>();
    let manager = app.state::<Manager>();
    let path = &schedule.worktree_path;
    let head = git::status(path, state.path_env(), &schedule.repository_id, 0)
        .await
        .ok()
        .and_then(|status| status.head);
    let _registration = state.registration.lock().await;
    let scheduler = app.state::<Scheduler>();
    if !scheduler.book.lock().unwrap().dispatchable(execution) {
        return Ok(Launched::Withdrawn);
    }
    if state.terminals.has_agent_in(path) || manager.reserves(path) {
        return Ok(Launched::Busy);
    }
    let task = manager.create_with_provider(
        app,
        schedule.repository_id.clone(),
        path.clone(),
        Some(&schedule.prompt),
        schedule.agent.provider(),
    )?;
    match manager.start(
        app,
        &task.repository_id,
        &task.id,
        Launch::default(),
        None,
        Vec::new(),
    ) {
        Ok(task) => Ok(Launched::Started(task.id, head)),
        Err(error) => {
            if let Err(error) = manager.delete(&task.repository_id, &task.id) {
                tracing::warn!(%error, "scheduled run cleanup");
            }
            Err(error)
        }
    }
}
