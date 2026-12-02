use super::model::{
    Book, Execution, ExecutionStatus, MissedRunPolicy, OverlapPolicy, ScheduleInput, ScheduleList,
    ScheduledTask, Trigger, validate_input,
};
use super::timing;
use crate::context::AgentProvider as Provider;
use crate::orchestration::TaskStatus;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use uuid::Uuid;

const MAX_SCHEDULES: usize = 64;
const MAX_HISTORY: usize = 50;
const KEEP_TASKS: usize = 10;
const MAX_CHANGED_FILES: usize = 200;
const MISSED_AFTER_MS: u64 = 120_000;
const WAIT_LIMIT_MS: u64 = 1_800_000;
const RECHECK_MS: u64 = 300_000;
const OVERLAP: &str = "이전 실행이 아직 끝나지 않음";
const CONFIRM_TITLE: &str = "예약 실행 확인 필요";
const OVERLAP_TITLE: &str = "이전 예약 실행 확인 필요";
const REPOSITORY_MISSING: &str = "등록된 저장소를 찾을 수 없어 예약을 비활성화했습니다.";
const TASK_REMOVED: &str = "연결된 작업 기록이 삭제됨";
const OVERDUE: &str = "실행 시간 제한 초과, 작업은 일시 중지되어 재개 가능";
const NOT_FOUND: &str = "예약을 찾을 수 없습니다.";
const MANUAL_BLOCKED: &str = "이전 실행이 아직 끝나지 않아 지금 실행할 수 없습니다.";

#[derive(Debug, Default)]
pub struct Due {
    pub notifications: Vec<(String, String)>,
}

#[derive(Debug)]
pub enum Gate {
    Ready,
    Busy(String),
    Blocked(String),
    RepositoryMissing,
}

#[derive(Debug, PartialEq, Eq)]
pub enum GateOutcome {
    Dispatch,
    Wait,
    Failed,
}

#[derive(Debug)]
pub struct ManagedView {
    pub status: TaskStatus,
    pub providers: Vec<Provider>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finished {
    pub execution_id: String,
    pub schedule_id: String,
    pub repository_id: String,
    pub base_head: Option<String>,
}

fn mapped(status: TaskStatus) -> Option<ExecutionStatus> {
    match status {
        TaskStatus::Running
        | TaskStatus::SwitchingAgent
        | TaskStatus::PreparingContext
        | TaskStatus::StoppingAgent
        | TaskStatus::LimitDetected => Some(ExecutionStatus::Running),
        TaskStatus::AwaitingUser | TaskStatus::Paused | TaskStatus::WaitingForQuota => {
            Some(ExecutionStatus::AwaitingUser)
        }
        TaskStatus::Completed => Some(ExecutionStatus::Completed),
        TaskStatus::Failed => Some(ExecutionStatus::Failed),
        TaskStatus::Cancelled => Some(ExecutionStatus::Cancelled),
        TaskStatus::Idle => None,
    }
}

fn next_run(task: &ScheduledTask, now: u64) -> Option<u64> {
    timing::next_after(&task.schedule, now.max(task.last_scheduled_at.unwrap_or(0)))
}

fn record(task: &ScheduledTask, at: u64, trigger: Trigger) -> Execution {
    Execution {
        id: Uuid::new_v4().to_string(),
        scheduled_task_id: task.id.clone(),
        managed_task_id: None,
        repository_id: task.repository_id.clone(),
        scheduled_at: at,
        started_at: None,
        completed_at: None,
        status: ExecutionStatus::Pending,
        trigger,
        providers: Vec::new(),
        changed_files: Vec::new(),
        base_head: None,
        waiting_since: None,
        task_removed: false,
        limit_waived: false,
        error: None,
        outcome_recorded: false,
    }
}

fn finish(execution: &mut Execution, status: ExecutionStatus, error: Option<String>, now: u64) {
    execution.status = status;
    execution.error = error;
    execution.completed_at = Some(now);
}

impl Book {
    pub fn create(
        &mut self,
        mut input: ScheduleInput,
        worktree: PathBuf,
        now: u64,
    ) -> Result<ScheduledTask, String> {
        if self.schedules.len() >= MAX_SCHEDULES {
            return Err(format!(
                "예약은 최대 {MAX_SCHEDULES}개까지 만들 수 있습니다."
            ));
        }
        validate_input(&mut input)?;
        let mut task = ScheduledTask {
            id: Uuid::new_v4().to_string(),
            title: input.title.unwrap_or_default(),
            prompt: input.prompt,
            repository_id: input.repository_id,
            worktree_path: worktree,
            agent: input.agent,
            schedule: input.schedule,
            enabled: true,
            missed_run_policy: input.missed_run_policy,
            overlap_policy: input.overlap_policy,
            max_runtime_minutes: input.max_runtime_minutes,
            next_run_at: None,
            last_run_at: None,
            last_scheduled_at: None,
            missed_count: 0,
            created_at: now,
            updated_at: now,
        };
        task.next_run_at = next_run(&task, now);
        self.schedules.push(task.clone());
        Ok(task)
    }

    pub fn update(
        &mut self,
        id: &str,
        mut input: ScheduleInput,
        worktree: PathBuf,
        now: u64,
    ) -> Result<ScheduledTask, String> {
        validate_input(&mut input)?;
        let task = self.schedule_mut(id)?;
        task.title = input.title.unwrap_or_default();
        task.prompt = input.prompt;
        task.repository_id = input.repository_id;
        task.worktree_path = worktree;
        task.agent = input.agent;
        task.schedule = input.schedule;
        task.missed_run_policy = input.missed_run_policy;
        task.overlap_policy = input.overlap_policy;
        task.max_runtime_minutes = input.max_runtime_minutes;
        task.updated_at = now;
        task.next_run_at = next_run(task, now);
        let task = task.clone();
        self.cancel_waiting(id, now);
        Ok(task)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool, now: u64) -> Result<(), String> {
        let task = self.schedule_mut(id)?;
        if task.enabled == enabled {
            return Ok(());
        }
        task.enabled = enabled;
        task.updated_at = now;
        if enabled {
            task.next_run_at = next_run(task, now);
        } else {
            self.cancel_waiting(id, now);
        }
        Ok(())
    }

    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        let before = self.schedules.len();
        self.schedules.retain(|task| task.id != id);
        if self.schedules.len() == before {
            return Err(NOT_FOUND.into());
        }
        self.executions.retain(|e| e.scheduled_task_id != id);
        Ok(())
    }

    pub fn list(&self) -> ScheduleList {
        let mut latest = Vec::new();
        let mut overlapped = Vec::new();
        for task in &self.schedules {
            let mine = || {
                self.executions
                    .iter()
                    .rev()
                    .filter(|e| e.scheduled_task_id == task.id)
            };
            let representative = mine()
                .find(|e| e.status == ExecutionStatus::AwaitingConfirmation)
                .or_else(|| mine().find(|e| e.status.is_open()))
                .or_else(|| mine().find(|e| e.status == ExecutionStatus::Pending))
                .or_else(|| mine().next());
            latest.extend(representative.cloned());
            if mine().next().is_some_and(|e| {
                e.status == ExecutionStatus::Skipped && e.error.as_deref() == Some(OVERLAP)
            }) {
                overlapped.push(task.id.clone());
            }
        }
        ScheduleList {
            schedules: self.schedules.clone(),
            latest,
            overlapped,
        }
    }

    pub fn executions(&self, id: &str) -> Result<Vec<Execution>, String> {
        self.schedule(id).ok_or(NOT_FOUND)?;
        let mut list: Vec<Execution> = self
            .executions
            .iter()
            .rev()
            .filter(|e| e.scheduled_task_id == id)
            .cloned()
            .collect();
        list.sort_by_key(|e| std::cmp::Reverse(e.scheduled_at));
        Ok(list)
    }

    pub fn collect_due(&mut self, now: u64) -> Due {
        let mut due = Due::default();
        let ids: Vec<String> = self
            .schedules
            .iter()
            .filter(|task| task.enabled && task.next_run_at.is_some_and(|next| next <= now))
            .map(|task| task.id.clone())
            .collect();
        for id in ids {
            self.fire(&id, now, &mut due.notifications);
        }
        due
    }

    fn fire(&mut self, id: &str, now: u64, notifications: &mut Vec<(String, String)>) {
        let Ok(task) = self.schedule_mut(id) else {
            return;
        };
        let floor = task
            .last_scheduled_at
            .unwrap_or(task.schedule.start_at.saturating_sub(1));
        // next_run_at already excludes occurrences before creation, editing or re-enabling,
        // so those must not be counted as missed.
        let after = task
            .next_run_at
            .map_or(floor, |next| floor.max(next.saturating_sub(1)));
        let (count, latest) = timing::due(&task.schedule, after, now);
        let latest = match latest {
            Some(latest) if task.last_scheduled_at.is_none_or(|last| latest > last) => latest,
            _ => {
                task.next_run_at = next_run(task, now);
                return;
            }
        };
        task.last_scheduled_at = Some(latest);
        task.next_run_at = next_run(task, now);
        let missed = now.saturating_sub(latest) > MISSED_AFTER_MS;
        if missed {
            task.missed_count = task.missed_count.saturating_add(count);
        } else if count > 1 {
            task.missed_count = task.missed_count.saturating_add(count - 1);
        }
        let task = task.clone();
        for execution in &mut self.executions {
            if execution.scheduled_task_id == id
                && execution.status == ExecutionStatus::AwaitingConfirmation
            {
                finish(execution, ExecutionStatus::Skipped, None, now);
            }
        }
        if !missed {
            self.enqueue(&task, latest, Trigger::Schedule, now, notifications);
        } else {
            match task.missed_run_policy {
                MissedRunPolicy::Skip => {
                    let mut execution = record(&task, latest, Trigger::Missed);
                    let error = format!("앱이 실행 중이 아니어서 건너뜀 ({count}회 누락)");
                    finish(&mut execution, ExecutionStatus::Skipped, Some(error), now);
                    self.push(execution);
                }
                MissedRunPolicy::RunOnStartup => {
                    self.enqueue(&task, latest, Trigger::Missed, now, notifications);
                }
                MissedRunPolicy::Confirm => {
                    let mut execution = record(&task, latest, Trigger::Missed);
                    execution.status = ExecutionStatus::AwaitingConfirmation;
                    self.push(execution);
                    notifications.push((CONFIRM_TITLE.into(), task.title.clone()));
                }
            }
        }
    }

    pub fn enqueue_manual(&mut self, id: &str, now: u64) -> Result<String, String> {
        let task = self.schedule(id).ok_or(NOT_FOUND)?.clone();
        if self.blocker(&task).is_some() {
            return Err(MANUAL_BLOCKED.into());
        }
        Ok(self.enqueue(&task, now, Trigger::Manual, now, &mut Vec::new()))
    }

    pub fn resolve_missed(&mut self, execution: &str, run: bool, now: u64) -> Result<(), String> {
        let index = self
            .executions
            .iter()
            .position(|e| e.id == execution && e.status == ExecutionStatus::AwaitingConfirmation)
            .ok_or("확인 대기 중인 실행을 찾을 수 없습니다.")?;
        if !run {
            finish(
                &mut self.executions[index],
                ExecutionStatus::Skipped,
                None,
                now,
            );
            return Ok(());
        }
        let task = self
            .schedule(&self.executions[index].scheduled_task_id)
            .ok_or(NOT_FOUND)?
            .clone();
        let blocked = self.blocker(&task).is_some();
        let execution = &mut self.executions[index];
        if blocked {
            finish(
                execution,
                ExecutionStatus::Skipped,
                Some(OVERLAP.into()),
                now,
            );
        } else {
            execution.status = ExecutionStatus::Pending;
        }
        Ok(())
    }

    fn enqueue(
        &mut self,
        task: &ScheduledTask,
        at: u64,
        trigger: Trigger,
        now: u64,
        notifications: &mut Vec<(String, String)>,
    ) -> String {
        let mut execution = record(task, at, trigger);
        if let Some(since) = self.blocker(task) {
            if task.overlap_policy == OverlapPolicy::Skip
                && since.is_some_and(|since| self.first_overlap(&task.id, since))
            {
                notifications.push((
                    OVERLAP_TITLE.into(),
                    format!(
                        "{}: 이전 실행이 아직 끝나지 않아 건너뛰었습니다.",
                        task.title
                    ),
                ));
            }
            finish(
                &mut execution,
                ExecutionStatus::Skipped,
                Some(OVERLAP.into()),
                now,
            );
        }
        let id = execution.id.clone();
        self.push(execution);
        id
    }

    // Some(Some(t)): an open execution started at t blocks; Some(None): a queued Pending blocks.
    fn blocker(&self, task: &ScheduledTask) -> Option<Option<u64>> {
        let mine = || {
            self.executions
                .iter()
                .filter(|e| e.scheduled_task_id == task.id)
        };
        let pending = mine().any(|e| e.status == ExecutionStatus::Pending);
        match mine().find(|e| e.status.is_open()) {
            Some(open) if task.overlap_policy == OverlapPolicy::Skip || pending => {
                Some(Some(open.started_at.unwrap_or(open.scheduled_at)))
            }
            Some(_) => None,
            None => pending.then_some(None),
        }
    }

    fn first_overlap(&self, id: &str, since: u64) -> bool {
        !self.executions.iter().any(|e| {
            e.scheduled_task_id == id
                && e.status == ExecutionStatus::Skipped
                && e.error.as_deref() == Some(OVERLAP)
                && e.scheduled_at >= since
        })
    }

    fn push(&mut self, execution: Execution) {
        let id = execution.scheduled_task_id.clone();
        self.executions.push(execution);
        let mut excess = self
            .executions
            .iter()
            .filter(|e| e.scheduled_task_id == id)
            .count()
            .saturating_sub(MAX_HISTORY);
        self.executions.retain(|e| {
            if excess > 0 && e.scheduled_task_id == id && e.status.is_final() {
                excess -= 1;
                false
            } else {
                true
            }
        });
    }

    pub fn ready(&self) -> Vec<String> {
        self.executions
            .iter()
            .filter(|e| e.status == ExecutionStatus::Pending)
            .filter(|e| {
                self.schedule(&e.scheduled_task_id)
                    .is_some_and(|task| task.enabled || e.trigger == Trigger::Manual)
            })
            .filter(|e| {
                !self
                    .executions
                    .iter()
                    .any(|o| o.scheduled_task_id == e.scheduled_task_id && o.status.is_open())
            })
            .map(|e| e.id.clone())
            .collect()
    }

    pub fn dispatchable(&self, execution: &str) -> bool {
        self.ready().iter().any(|id| id == execution)
    }

    pub fn apply_gate(&mut self, execution: &str, gate: Gate, now: u64) -> GateOutcome {
        let Some(record) = self
            .executions
            .iter_mut()
            .find(|e| e.id == execution && e.status == ExecutionStatus::Pending)
        else {
            return GateOutcome::Failed;
        };
        match gate {
            Gate::Ready => GateOutcome::Dispatch,
            Gate::Busy(reason) => {
                let since = *record.waiting_since.get_or_insert(now);
                if now.saturating_sub(since) > WAIT_LIMIT_MS {
                    let error = format!("실행 조건이 충족되지 않음: {reason}");
                    finish(record, ExecutionStatus::Failed, Some(error), now);
                    GateOutcome::Failed
                } else {
                    GateOutcome::Wait
                }
            }
            Gate::Blocked(reason) => {
                finish(record, ExecutionStatus::Failed, Some(reason), now);
                GateOutcome::Failed
            }
            Gate::RepositoryMissing => {
                finish(
                    record,
                    ExecutionStatus::Failed,
                    Some(REPOSITORY_MISSING.into()),
                    now,
                );
                let id = record.scheduled_task_id.clone();
                if let Ok(task) = self.schedule_mut(&id) {
                    task.enabled = false;
                    task.updated_at = now;
                }
                self.cancel_waiting(&id, now);
                GateOutcome::Failed
            }
        }
    }

    pub fn started(
        &mut self,
        execution: &str,
        managed: String,
        base_head: Option<String>,
        now: u64,
    ) -> bool {
        let Some(record) = self
            .executions
            .iter_mut()
            .find(|e| e.id == execution && e.status == ExecutionStatus::Pending)
        else {
            return false;
        };
        record.status = ExecutionStatus::Running;
        record.managed_task_id = Some(managed);
        record.started_at = Some(now);
        record.base_head = base_head;
        record.waiting_since = None;
        true
    }

    pub fn start_failed(&mut self, execution: &str, error: String, now: u64) {
        if let Some(record) = self
            .executions
            .iter_mut()
            .find(|e| e.id == execution && !e.status.is_final())
        {
            finish(record, ExecutionStatus::Failed, Some(error), now);
        }
    }

    pub fn observe(&mut self, managed: &str, view: ManagedView, now: u64) -> Option<Finished> {
        let index = self
            .executions
            .iter()
            .position(|e| e.managed_task_id.as_deref() == Some(managed) && !e.status.is_final())?;
        let status = mapped(view.status)?;
        self.settle(index, status, Some(view.providers), None, now)
    }

    fn settle(
        &mut self,
        index: usize,
        status: ExecutionStatus,
        providers: Option<Vec<Provider>>,
        error: Option<String>,
        now: u64,
    ) -> Option<Finished> {
        let execution = &mut self.executions[index];
        if !status.is_final() {
            execution.status = status;
            if status == ExecutionStatus::AwaitingUser {
                execution.limit_waived = true;
            }
            return None;
        }
        finish(execution, status, error, now);
        if let Some(mut providers) = providers {
            providers.dedup();
            execution.providers = providers;
        }
        let finished = Finished {
            execution_id: execution.id.clone(),
            schedule_id: execution.scheduled_task_id.clone(),
            repository_id: execution.repository_id.clone(),
            base_head: execution.base_head.clone(),
        };
        if let Ok(task) = self.schedule_mut(&finished.schedule_id) {
            task.last_run_at = Some(now);
        }
        Some(finished)
    }

    pub fn open_managed(&self) -> Vec<(String, String)> {
        self.executions
            .iter()
            .filter(|e| e.status.is_open())
            .filter_map(|e| Some((e.repository_id.clone(), e.managed_task_id.clone()?)))
            .collect()
    }

    // Views are taken without the Book lock, so executions missing from `views`
    // opened after the snapshot and are left for the next pass.
    pub fn reconcile(
        &mut self,
        mut views: HashMap<String, Option<ManagedView>>,
        now: u64,
    ) -> Vec<Finished> {
        let mut finished = Vec::new();
        for index in 0..self.executions.len() {
            let execution = &self.executions[index];
            if !execution.status.is_open() {
                continue;
            }
            let Some(view) = execution
                .managed_task_id
                .as_deref()
                .and_then(|managed| views.remove(managed))
            else {
                continue;
            };
            let outcome = match view {
                None => {
                    self.executions[index].task_removed = true;
                    let error = Some(TASK_REMOVED.into());
                    self.settle(index, ExecutionStatus::Cancelled, None, error, now)
                }
                Some(view) => match mapped(view.status) {
                    Some(status) => self.settle(index, status, Some(view.providers), None, now),
                    None => None,
                },
            };
            finished.extend(outcome);
        }
        finished
    }

    pub fn linked_final(&self) -> Vec<(String, String)> {
        self.executions
            .iter()
            .filter(|e| e.status.is_final() && !e.task_removed)
            .filter_map(|e| Some((e.repository_id.clone(), e.managed_task_id.clone()?)))
            .collect()
    }

    pub fn mark_removed(&mut self, gone: &HashSet<String>) {
        for execution in &mut self.executions {
            if execution.status.is_final()
                && execution
                    .managed_task_id
                    .as_ref()
                    .is_some_and(|managed| gone.contains(managed))
            {
                execution.task_removed = true;
            }
        }
    }

    pub fn overdue(&mut self, now: u64, alive: impl Fn(&str) -> bool) -> Vec<(String, Finished)> {
        let mut paused = Vec::new();
        for index in 0..self.executions.len() {
            let execution = &self.executions[index];
            let (Some(managed), Some(started)) =
                (execution.managed_task_id.clone(), execution.started_at)
            else {
                continue;
            };
            let Some(limit) = self.limit_ms(&execution.scheduled_task_id) else {
                continue;
            };
            if execution.status != ExecutionStatus::Running
                || execution.limit_waived
                || now.saturating_sub(started) <= limit
                || !alive(&managed)
            {
                continue;
            }
            let error = Some(OVERDUE.into());
            if let Some(finished) = self.settle(index, ExecutionStatus::Failed, None, error, now) {
                paused.push((managed, finished));
            }
        }
        paused
    }

    pub fn record_outcome(&mut self, execution: &str, mut changed_files: Vec<String>) {
        if let Some(record) = self
            .executions
            .iter_mut()
            .find(|e| e.id == execution && e.status.is_final() && !e.outcome_recorded)
        {
            changed_files.truncate(MAX_CHANGED_FILES);
            record.changed_files = changed_files;
            record.outcome_recorded = true;
        }
    }

    pub fn prunable(
        &mut self,
        schedule: &str,
        removable: impl Fn(&str) -> bool,
    ) -> Vec<(String, String)> {
        let mut candidates: Vec<usize> = (0..self.executions.len())
            .filter(|index| {
                let e = &self.executions[*index];
                e.scheduled_task_id == schedule
                    && !e.task_removed
                    && e.managed_task_id.as_deref().is_some_and(&removable)
            })
            .collect();
        candidates.sort_by_key(|index| std::cmp::Reverse(self.executions[*index].started_at));
        candidates
            .into_iter()
            .skip(KEEP_TASKS)
            .filter_map(|index| {
                let execution = &mut self.executions[index];
                execution.task_removed = true;
                let managed = execution.managed_task_id.clone()?;
                Some((execution.repository_id.clone(), managed))
            })
            .collect()
    }

    pub fn wake_at(&self, now: u64) -> Option<u64> {
        let schedules = self
            .schedules
            .iter()
            .filter(|task| task.enabled)
            .filter_map(|task| task.next_run_at);
        let executions = self.executions.iter().filter_map(|e| match e.status {
            ExecutionStatus::Pending => e.waiting_since.map(|_| now + RECHECK_MS),
            // overdue settles only strictly past the limit; a deadline already passed
            // means the job was not alive, so waiting on it again would spin.
            ExecutionStatus::Running if !e.limit_waived => e
                .started_at
                .zip(self.limit_ms(&e.scheduled_task_id))
                .map(|(started, limit)| started + limit + 1)
                .filter(|deadline| *deadline > now),
            _ => None,
        });
        schedules.chain(executions).min()
    }

    pub fn running_count(&self) -> usize {
        self.executions
            .iter()
            .filter(|e| e.status == ExecutionStatus::Running)
            .count()
    }

    fn schedule(&self, id: &str) -> Option<&ScheduledTask> {
        self.schedules.iter().find(|task| task.id == id)
    }

    fn schedule_mut(&mut self, id: &str) -> Result<&mut ScheduledTask, String> {
        self.schedules
            .iter_mut()
            .find(|task| task.id == id)
            .ok_or_else(|| NOT_FOUND.into())
    }

    fn limit_ms(&self, id: &str) -> Option<u64> {
        self.schedule(id)
            .map(|task| u64::from(task.max_runtime_minutes) * 60_000)
    }

    fn cancel_waiting(&mut self, id: &str, now: u64) {
        for execution in &mut self.executions {
            if execution.scheduled_task_id == id
                && matches!(
                    execution.status,
                    ExecutionStatus::Pending | ExecutionStatus::AwaitingConfirmation
                )
            {
                finish(execution, ExecutionStatus::Cancelled, None, now);
            }
        }
    }
}
