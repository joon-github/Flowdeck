mod cron;
mod dispatch;
mod engine;
mod model;
mod store;
mod timing;

use crate::{
    git,
    orchestration::{Manager, Stop, Task, TaskStatus, notify},
    repository::timestamp,
    state::Workspace,
};
use dispatch::Launched;
use engine::{Finished, Gate, GateOutcome, ManagedView};
use model::{Book, ExecutionStatus};
pub use model::{Execution, Schedule, ScheduleInput, ScheduleList, ScheduledTask};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager as _};
use tokio::sync::Notify;

const MIN_WAIT_MS: u64 = 1_000;
const MAX_WAIT_MS: u64 = 300_000;
const PREVIEW_COUNT: usize = 3;
const FAILED_TITLE: &str = "예약 실행 실패";

pub struct Scheduler {
    directory: PathBuf,
    workspace: PathBuf,
    book: Mutex<Book>,
    wake: Notify,
    finished: Mutex<Vec<Finished>>,
    saved: Mutex<Option<Vec<u8>>>,
}

impl Scheduler {
    pub fn open(directory: PathBuf) -> Result<Self, String> {
        let book = store::open(&directory)?;
        let saved = serde_json::to_vec(&book).ok();
        let workspace = directory
            .parent()
            .map_or_else(|| directory.join("scheduled-workspace"), |parent| parent.join("scheduled-workspace"));
        Ok(Self {
            directory,
            workspace,
            book: Mutex::new(book),
            wake: Notify::new(),
            finished: Mutex::new(Vec::new()),
            saved: Mutex::new(saved),
        })
    }

    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    pub fn spawn(app: AppHandle) {
        tauri::async_runtime::spawn(async move {
            let scheduler = app.state::<Scheduler>();
            loop {
                tick(&app).await;
                let now = timestamp();
                let wait = {
                    let book = scheduler.book.lock().unwrap();
                    let open = !book.open_managed().is_empty();
                    book.wake_at(now)
                        .or(open.then_some(now + MAX_WAIT_MS))
                        .map(|at| at.saturating_sub(now).clamp(MIN_WAIT_MS, MAX_WAIT_MS))
                };
                match wait {
                    Some(ms) => {
                        tokio::select! {
                            _ = tokio::time::sleep(Duration::from_millis(ms)) => {}
                            _ = scheduler.wake.notified() => {}
                        }
                    }
                    None => scheduler.wake.notified().await,
                }
            }
        });
    }

    pub fn list(&self) -> ScheduleList {
        self.book.lock().unwrap().list()
    }

    pub fn executions(&self, id: &str) -> Result<Vec<Execution>, String> {
        self.book.lock().unwrap().executions(id)
    }

    pub fn mutate<T>(
        &self,
        app: &AppHandle,
        f: impl FnOnce(&mut Book) -> Result<T, String>,
    ) -> Result<T, String> {
        let (result, list) = {
            let mut book = self.book.lock().unwrap();
            let mut next = book.clone();
            let result = f(&mut next)?;
            store::save(&self.directory, &next)?;
            *self.saved.lock().unwrap() = serde_json::to_vec(&next).ok();
            *book = next;
            (result, book.list())
        };
        let _ = app.emit("schedule:updated", &list);
        self.wake.notify_one();
        Ok(result)
    }

    // Runs inside Manager::emit_task: it only records the transition and leaves
    // persistence, Git inspection and dispatch to the loop.
    pub fn observe(&self, _app: &AppHandle, task: &Task) {
        let finished = self
            .book
            .lock()
            .unwrap()
            .observe(&task.id, view(task), timestamp());
        if let Some(finished) = finished {
            self.finished.lock().unwrap().push(finished);
        }
        self.wake.notify_one();
    }

    fn reconcile(&self, manager: &Manager) -> Vec<Finished> {
        let open = self.book.lock().unwrap().open_managed();
        let views: HashMap<String, Option<ManagedView>> = open
            .into_iter()
            .map(|(repository, managed)| {
                let current = manager.task(&repository, &managed).map(|task| view(&task));
                (managed, current)
            })
            .collect();
        let linked = self.book.lock().unwrap().linked_final();
        let gone: HashSet<String> = linked
            .into_iter()
            .filter(|(repository, managed)| !manager.has_task(repository, managed))
            .map(|(_, managed)| managed)
            .collect();
        let mut book = self.book.lock().unwrap();
        if !gone.is_empty() {
            book.mark_removed(&gone);
        }
        book.reconcile(views, timestamp())
    }

    fn failure(&self, execution: &str) -> Option<(String, String)> {
        let book = self.book.lock().unwrap();
        let record = book
            .executions
            .iter()
            .find(|e| e.id == execution && e.status == ExecutionStatus::Failed)?;
        let title = book
            .schedules
            .iter()
            .find(|task| task.id == record.scheduled_task_id)
            .map_or("", |task| task.title.as_str());
        let reason = record.error.as_deref().unwrap_or_default();
        Some((FAILED_TITLE.into(), format!("{title}\n{reason}")))
    }
}

pub fn preview(mut schedule: Schedule) -> Result<Vec<u64>, String> {
    timing::resolve(&mut schedule)?;
    Ok(timing::preview(&schedule, timestamp(), PREVIEW_COUNT))
}

fn view(task: &Task) -> ManagedView {
    ManagedView {
        status: task.status,
        providers: task
            .attempts
            .iter()
            .map(|attempt| attempt.provider)
            .collect(),
    }
}

async fn tick(app: &AppHandle) {
    let scheduler = app.state::<Scheduler>();
    let manager = app.state::<Manager>();
    let mut alerts = Vec::new();
    let mut finished = std::mem::take(&mut *scheduler.finished.lock().unwrap());

    finished.extend(scheduler.reconcile(&manager));

    let due = scheduler.book.lock().unwrap().collect_due(timestamp());
    alerts.extend(due.notifications);

    let running: Vec<String> = {
        let book = scheduler.book.lock().unwrap();
        book.executions
            .iter()
            .filter(|e| e.status == ExecutionStatus::Running)
            .filter_map(|e| e.managed_task_id.clone())
            .collect()
    };
    let alive: HashSet<String> = running
        .into_iter()
        .filter(|managed| manager.job_alive(managed))
        .collect();
    let overdue = scheduler
        .book
        .lock()
        .unwrap()
        .overdue(timestamp(), |managed| alive.contains(managed));
    for (managed, outcome) in overdue {
        if let Err(error) = manager.stop(app, &outcome.repository_id, &managed, Stop::Pause) {
            tracing::warn!(%error, "scheduled run pause");
        }
        finished.push(outcome);
    }

    let candidates = scheduler.book.lock().unwrap().ready();
    for execution in candidates {
        let schedule = {
            let book = scheduler.book.lock().unwrap();
            if !book.dispatchable(&execution) {
                continue;
            }
            book.executions
                .iter()
                .find(|e| e.id == execution)
                .and_then(|e| book.schedules.iter().find(|t| t.id == e.scheduled_task_id))
                .cloned()
        };
        let Some(schedule) = schedule else {
            continue;
        };
        let gate = dispatch::gate(app, &schedule).await;
        if !apply_gate(&scheduler, &execution, gate, &mut alerts) {
            continue;
        }
        match dispatch::launch(app, &schedule, &execution).await {
            Ok(Launched::Withdrawn) => {}
            Ok(Launched::Busy) => {
                let busy = Gate::Busy(dispatch::BUSY_WORKTREE.into());
                apply_gate(&scheduler, &execution, busy, &mut alerts);
            }
            Ok(Launched::Started(managed, head)) => {
                let tracked = scheduler.book.lock().unwrap().started(
                    &execution,
                    managed.clone(),
                    head,
                    timestamp(),
                );
                if !tracked {
                    // Cancelled between the registration check and now; nothing
                    // would enforce its limit or history, so stop it.
                    tracing::warn!(execution, "scheduled run cancelled during launch");
                    if let Err(error) =
                        manager.stop(app, &schedule.repository_id, &managed, Stop::Pause)
                    {
                        tracing::warn!(%error, "scheduled run pause");
                    }
                    continue;
                }
                // Manager::start emits before the managed id is recorded, so an
                // early terminal update could not be matched by observe.
                finished.extend(scheduler.reconcile(&manager));
            }
            Err(error) => {
                scheduler
                    .book
                    .lock()
                    .unwrap()
                    .start_failed(&execution, error, timestamp());
                alerts.extend(scheduler.failure(&execution));
            }
        }
    }

    finished.extend(std::mem::take(&mut *scheduler.finished.lock().unwrap()));
    for outcome in finished {
        settle(app, &scheduler, &manager, &outcome).await;
    }

    let updated = {
        let book = scheduler.book.lock().unwrap();
        let bytes = serde_json::to_vec(&*book).ok();
        let mut saved = scheduler.saved.lock().unwrap();
        if bytes.is_none() || bytes == *saved {
            None
        } else {
            match store::save(&scheduler.directory, &book) {
                Ok(()) => {
                    *saved = bytes;
                    Some(book.list())
                }
                Err(error) => {
                    tracing::error!(%error, "schedule save");
                    None
                }
            }
        }
    };
    if let Some(list) = updated {
        let _ = app.emit("schedule:updated", list);
    }

    if manager.settings().notifications.completion {
        for (title, body) in alerts {
            notify(app, &title, &body);
        }
    }
}

// Returns true when the execution may be dispatched now.
fn apply_gate(
    scheduler: &Scheduler,
    execution: &str,
    gate: Gate,
    alerts: &mut Vec<(String, String)>,
) -> bool {
    let outcome = scheduler
        .book
        .lock()
        .unwrap()
        .apply_gate(execution, gate, timestamp());
    match outcome {
        GateOutcome::Dispatch => true,
        GateOutcome::Wait => false,
        GateOutcome::Failed => {
            alerts.extend(scheduler.failure(execution));
            false
        }
    }
}

async fn settle(app: &AppHandle, scheduler: &Scheduler, manager: &Manager, outcome: &Finished) {
    let state = app.state::<Workspace>();
    if let Ok(repository) = state.repository(&outcome.repository_id) {
        let root = repository.snapshot().root_path;
        match git::changed_files(&root, state.path_env(), outcome.base_head.as_deref()).await {
            Ok(files) => scheduler
                .book
                .lock()
                .unwrap()
                .record_outcome(&outcome.execution_id, files),
            Err(error) => tracing::warn!(%error, "scheduled run changed files"),
        }
    }

    let owned: Vec<(String, String)> = {
        let book = scheduler.book.lock().unwrap();
        book.executions
            .iter()
            .filter(|e| e.scheduled_task_id == outcome.schedule_id && !e.task_removed)
            .filter_map(|e| Some((e.repository_id.clone(), e.managed_task_id.clone()?)))
            .collect()
    };
    let removable: HashSet<String> = owned
        .into_iter()
        .filter(|(repository, managed)| {
            manager.task(repository, managed).is_some_and(|task| {
                matches!(
                    task.status,
                    TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled
                )
            }) && !manager.job_alive(managed)
        })
        .map(|(_, managed)| managed)
        .collect();
    let pruned = scheduler
        .book
        .lock()
        .unwrap()
        .prunable(&outcome.schedule_id, |managed| removable.contains(managed));
    for (repository, managed) in pruned {
        if let Err(error) = manager.delete(&repository, &managed) {
            tracing::warn!(%error, "scheduled run task prune");
        }
    }
}

#[cfg(test)]
mod tests;
