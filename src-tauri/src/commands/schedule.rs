use crate::{
    repository::timestamp,
    scheduler::{self, Execution, Schedule, ScheduleInput, ScheduleList, ScheduledTask, Scheduler},
    state::Workspace,
};
use tauri::{AppHandle, State};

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
