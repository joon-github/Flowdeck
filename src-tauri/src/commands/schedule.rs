use crate::{
    repository::timestamp,
    scheduler::{self, Execution, Schedule, ScheduleInput, ScheduleList, ScheduledTask, Scheduler},
    state::Workspace,
};
use tauri::{AppHandle, State};

#[tauri::command]
pub fn schedule_workspace_path(scheduler: State<'_, Scheduler>) -> String {
    scheduler.workspace().to_string_lossy().into_owned()
}

#[tauri::command]
pub async fn schedule_workspace_prepare(
    state: State<'_, Workspace>,
    scheduler: State<'_, Scheduler>,
) -> Result<String, String> {
    let root = scheduler.workspace().to_path_buf();
    crate::orchestration::private_dir(&root)?;
    crate::git::init_workspace(&root, state.path_env()).await?;
    root.into_os_string()
        .into_string()
        .map_err(|_| "예약 작업 공간 경로를 읽을 수 없습니다.".into())
}

#[tauri::command]
pub fn schedule_list(scheduler: State<'_, Scheduler>) -> ScheduleList {
    scheduler.list()
}

#[tauri::command]
pub fn schedule_create(
    app: AppHandle,
    state: State<'_, Workspace>,
    scheduler: State<'_, Scheduler>,
    input: ScheduleInput,
) -> Result<ScheduledTask, String> {
    let worktree = state.repository(&input.repository_id)?.snapshot().root_path;
    scheduler.mutate(&app, |book| book.create(input, worktree, timestamp()))
}

#[tauri::command]
pub fn schedule_update(
    app: AppHandle,
    state: State<'_, Workspace>,
    scheduler: State<'_, Scheduler>,
    id: String,
    input: ScheduleInput,
) -> Result<ScheduledTask, String> {
    let worktree = state.repository(&input.repository_id)?.snapshot().root_path;
    scheduler.mutate(&app, |book| book.update(&id, input, worktree, timestamp()))
}

#[tauri::command]
pub fn schedule_set_enabled(
    app: AppHandle,
    scheduler: State<'_, Scheduler>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    scheduler.mutate(&app, |book| book.set_enabled(&id, enabled, timestamp()))
}

#[tauri::command]
pub fn schedule_delete(
    app: AppHandle,
    scheduler: State<'_, Scheduler>,
    id: String,
) -> Result<(), String> {
    scheduler.mutate(&app, |book| book.delete(&id))
}

#[tauri::command]
pub fn schedule_run_now(
    app: AppHandle,
    scheduler: State<'_, Scheduler>,
    id: String,
) -> Result<String, String> {
    scheduler.mutate(&app, |book| book.enqueue_manual(&id, timestamp()))
}

#[tauri::command]
pub fn schedule_resolve_missed(
    app: AppHandle,
    scheduler: State<'_, Scheduler>,
    execution_id: String,
    run: bool,
) -> Result<(), String> {
    scheduler.mutate(&app, |book| {
        book.resolve_missed(&execution_id, run, timestamp())
    })
}

#[tauri::command]
pub fn schedule_executions(
    scheduler: State<'_, Scheduler>,
    id: String,
) -> Result<Vec<Execution>, String> {
    scheduler.executions(&id)
}

#[tauri::command]
pub fn schedule_preview(
    _scheduler: State<'_, Scheduler>,
    schedule: Schedule,
) -> Result<Vec<u64>, String> {
    scheduler::preview(schedule)
}
