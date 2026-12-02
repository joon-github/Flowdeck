use super::timing::resolve;
use crate::{
    context::{AgentProvider as Provider, redact},
    orchestration::prompt_title,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleKind {
    Once,
    Daily,
    Weekdays,
    Weekly,
    Custom,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub kind: ScheduleKind,
    pub timezone: String,
    pub start_date: String,
    #[serde(default)]
    pub start_at: u64,
    pub time_of_day: Option<String>,
    #[serde(default)]
    pub weekdays: Vec<u8>,
    pub cron: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
    Cursor,
    Auto,
}

impl Agent {
    pub fn provider(self) -> Option<Provider> {
        match self {
            Self::Claude => Some(Provider::Claude),
            Self::Codex => Some(Provider::Codex),
            Self::Cursor => Some(Provider::Cursor),
            Self::Auto => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum MissedRunPolicy {
    Skip,
    RunOnStartup,
    #[default]
    Confirm,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OverlapPolicy {
    #[default]
    Skip,
    Queue,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStatus {
    Pending,
    AwaitingConfirmation,
    Running,
    AwaitingUser,
    Completed,
    Failed,
    Skipped,
    Cancelled,
}

impl ExecutionStatus {
    pub fn is_final(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Skipped | Self::Cancelled
        )
    }

    pub fn is_open(self) -> bool {
        matches!(self, Self::Running | Self::AwaitingUser)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    Schedule,
    Manual,
    Missed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTask {
    pub id: String,
    pub title: String,
    pub prompt: String,
    pub repository_id: String,
    pub worktree_path: PathBuf,
    pub agent: Agent,
    pub schedule: Schedule,
    pub enabled: bool,
    pub missed_run_policy: MissedRunPolicy,
    pub overlap_policy: OverlapPolicy,
    pub max_runtime_minutes: u32,
    pub next_run_at: Option<u64>,
    pub last_run_at: Option<u64>,
    pub last_scheduled_at: Option<u64>,
    pub missed_count: u32,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Execution {
    pub id: String,
    pub scheduled_task_id: String,
    pub managed_task_id: Option<String>,
    pub repository_id: String,
    pub scheduled_at: u64,
    pub started_at: Option<u64>,
    pub completed_at: Option<u64>,
    pub status: ExecutionStatus,
    pub trigger: Trigger,
    pub providers: Vec<Provider>,
    pub changed_files: Vec<String>,
    pub base_head: Option<String>,
    pub waiting_since: Option<u64>,
    pub task_removed: bool,
    #[serde(default)]
    pub limit_waived: bool,
    pub error: Option<String>,
    #[serde(skip)]
    pub outcome_recorded: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleInput {
    pub title: Option<String>,
    pub prompt: String,
    pub repository_id: String,
    pub agent: Agent,
    pub schedule: Schedule,
    #[serde(default)]
    pub missed_run_policy: MissedRunPolicy,
    #[serde(default)]
    pub overlap_policy: OverlapPolicy,
    #[serde(default = "default_runtime")]
    pub max_runtime_minutes: u32,
}

fn default_runtime() -> u32 {
    120
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Book {
    pub schedules: Vec<ScheduledTask>,
    pub executions: Vec<Execution>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ScheduleList {
    pub schedules: Vec<ScheduledTask>,
    pub latest: Vec<Execution>,
    pub overlapped: Vec<String>,
}

const MAX_PROMPT_BYTES: usize = 12_000;
const MAX_TITLE_CHARS: usize = 80;

pub fn validate_input(input: &mut ScheduleInput) -> Result<(), String> {
    let prompt = input.prompt.trim();
    if prompt.is_empty() {
        return Err("프롬프트를 입력하세요.".into());
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err("프롬프트가 너무 깁니다.".into());
    }
    if prompt.contains('\0') {
        return Err("프롬프트에 사용할 수 없는 문자가 있습니다.".into());
    }
    if redact(prompt) != prompt {
        return Err("프롬프트에 비밀 값이 포함되어 있습니다.".into());
    }
    let title = input
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map_or_else(|| prompt_title(prompt), String::from);
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err("제목이 너무 깁니다.".into());
    }
    if !(5..=720).contains(&input.max_runtime_minutes) {
        return Err("최대 실행 시간은 5분에서 720분 사이여야 합니다.".into());
    }
    resolve(&mut input.schedule)?;
    input.prompt = prompt.into();
    input.title = Some(title);
    Ok(())
}
