use crate::{context::AgentProvider as Provider, repository::timestamp};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf};

pub const PROVIDERS: [Provider; 3] = [Provider::Claude, Provider::Codex, Provider::Cursor];

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Automatic,
    #[default]
    Confirm,
    Notify,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    pub source: Provider,
    pub target: Provider,
    pub allowed: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub enabled: bool,
    pub priority: [Provider; 3],
    pub enabled_providers: Vec<Provider>,
    pub mode: Mode,
    pub allow_unknown: bool,
    pub transfers: Vec<Transfer>,
    pub projects: HashMap<String, bool>,
    pub retention_days: u16,
    pub notifications: Notifications,
    /// Chat webhook that also receives every enabled alert.
    pub webhook: Option<String>,
    pub webhook_accept: Option<String>,
    pub webhook_content_type: Option<String>,
    /// Folders whose Git repositories the phone may start tasks in.
    pub repository_roots: Vec<String>,
}

pub const MAX_REPOSITORY_ROOTS: usize = 8;

/// Which events raise an OS notification while Flowdeck is in the background.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Notifications {
    pub question: bool,
    pub approval: bool,
    pub completion: bool,
    pub usage: bool,
    pub schedule: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self { question: true, approval: true, completion: true, usage: true, schedule: true }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            priority: PROVIDERS,
            enabled_providers: PROVIDERS.to_vec(),
            mode: Mode::Confirm,
            allow_unknown: true,
            transfers: PROVIDERS
                .into_iter()
                .flat_map(|source| {
                    PROVIDERS
                        .into_iter()
                        .filter(move |target| source != *target)
                        .map(move |target| Transfer {
                            source,
                            target,
                            allowed: false,
                        })
                })
                .collect(),
            projects: HashMap::new(),
            retention_days: 30,
            notifications: Notifications::default(),
            webhook: None,
            webhook_accept: None,
            webhook_content_type: None,
            repository_roots: Vec::new(),
        }
    }
}

impl Settings {
    pub fn enabled_for(&self, repository_id: &str) -> bool {
        self.enabled && self.projects.get(repository_id).copied().unwrap_or(true)
    }

    pub fn allows(&self, source: Provider, target: Provider) -> bool {
        source == target
            || self
                .transfers
                .iter()
                .any(|rule| rule.source == source && rule.target == target && rule.allowed)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !PROVIDERS.iter().all(|provider| {
            self.priority
                .iter()
                .filter(|entry| *entry == provider)
                .count()
                == 1
        }) || self.enabled_providers.len() > 3
            || self.transfers.len() != 6
            || !Settings::default().transfers.iter().all(|direction| {
                self.transfers
                    .iter()
                    .filter(|rule| {
                        rule.source == direction.source && rule.target == direction.target
                    })
                    .count()
                    == 1
            })
            || self.projects.len() > 512
            || !(1..=365).contains(&self.retention_days)
        {
            return Err("Auto Agent 설정의 범위가 올바르지 않습니다.".into());
        }
        if let Some(target) = super::webhook::Target::from_settings(self) {
            target?;
        }
        let roots = &self.repository_roots;
        if roots.len() > MAX_REPOSITORY_ROOTS
            || roots.iter().enumerate().any(|(index, root)| {
                root.len() > 1000
                    || root.contains('\0')
                    || !std::path::Path::new(root).is_absolute()
                    || std::path::Path::new(root).parent().is_none()
                    || roots[..index].contains(root)
            })
        {
            return Err(format!(
                "저장소 폴더는 루트가 아닌 절대 경로로 {MAX_REPOSITORY_ROOTS}개까지 등록할 수 있습니다."
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UsageState {
    Available,
    Exhausted,
    SuspectedLimit,
    TemporarilyLimited,
    Unknown,
    AuthenticationRequired,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Verified,
    Inferred,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    OfficialApi,
    StructuredEvent,
    TerminalOutput,
    Manual,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LimitScope {
    Account,
    Model,
    Session,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub id: String,
    pub label: String,
    pub model_id: Option<String>,
    pub used_percent: Option<f64>,
    pub reset_at: Option<u64>,
    pub exhausted: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub provider: Provider,
    pub account_scope_id: Option<String>,
    pub authenticated: Option<bool>,
    pub model_id: Option<String>,
    pub limit_scope: LimitScope,
    pub state: UsageState,
    pub confidence: Confidence,
    pub source: Source,
    pub used_percent: Option<f64>,
    pub remaining_percent: Option<f64>,
    pub reset_at: Option<u64>,
    pub reason: Option<String>,
    pub updated_at: u64,
    #[serde(default)]
    pub windows: Vec<QuotaWindow>,
}

impl Usage {
    pub fn new(
        provider: Provider,
        state: UsageState,
        confidence: Confidence,
        source: Source,
    ) -> Self {
        Self {
            provider,
            state,
            confidence,
            source,
            account_scope_id: None,
            authenticated: None,
            model_id: None,
            limit_scope: LimitScope::Unknown,
            used_percent: None,
            remaining_percent: None,
            reset_at: None,
            reason: None,
            updated_at: timestamp(),
            windows: Vec::new(),
        }
    }
}

pub fn choose<'a>(
    settings: &Settings,
    usage: &'a [Usage],
    source: Option<Provider>,
    visited: &[Provider],
    requested: Option<Provider>,
) -> Option<&'a Usage> {
    settings
        .priority
        .iter()
        .filter_map(|provider| {
            if requested.is_some_and(|requested| requested != *provider)
                || !settings.enabled_providers.contains(provider)
                || (requested.is_none()
                    && (source == Some(*provider) || visited.contains(provider)))
                || source.is_some_and(|source| !settings.allows(source, *provider))
                || visited
                    .iter()
                    .any(|previous| !settings.allows(*previous, *provider))
            {
                return None;
            }
            usage.iter().find(|status| {
                status.provider == *provider
                    && match status.state {
                        UsageState::Available => true,
                        UsageState::Unknown => settings.allow_unknown || requested.is_some(),
                        _ => false,
                    }
            })
        })
        .next()
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Idle,
    Running,
    AwaitingUser,
    LimitDetected,
    StoppingAgent,
    PreparingContext,
    SwitchingAgent,
    Paused,
    WaitingForQuota,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Anchor {
    pub git_dir: PathBuf,
    pub branch: Option<String>,
    pub head: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attempt {
    pub id: String,
    #[serde(default)]
    pub turn: u32,
    pub provider: Provider,
    pub session_id: Option<String>,
    pub started_at: u64,
    pub ended_at: Option<u64>,
    pub outcome: Option<TaskStatus>,
    pub handoff_id: Option<String>,
    pub usage: Option<Usage>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub repository_id: String,
    pub worktree_path: PathBuf,
    pub title: String,
    pub status: TaskStatus,
    pub active_agent: Option<Provider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_provider: Option<Provider>,
    pub attempts: Vec<Attempt>,
    #[serde(default)]
    pub turn: u32,
    #[serde(default = "existing_prompt")]
    pub has_prompt: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_set: Option<uuid::Uuid>,
    pub failover_count: usize,
    pub auto_failover_enabled: bool,
    pub message: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
    pub revision: u64,
    pub anchor: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_review: Option<Anchor>,
    pub process_group: Option<u32>,
    #[serde(default)]
    pub context_requires_review: bool,
    /// The model chosen for each Agent; a missing entry runs the CLI's own default.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub models: HashMap<Provider, String>,
}

fn existing_prompt() -> bool {
    true
}

impl Task {
    /// Whether a manual run may continue on `target` under the transfer rules the runner enforces.
    pub fn can_continue_with(&self, settings: &Settings, target: Provider) -> bool {
        let switching = self
            .attempts
            .last()
            .is_some_and(|last| last.provider != target);
        settings.enabled_providers.contains(&target)
            && self
                .attempts
                .iter()
                .all(|attempt| settings.allows(attempt.provider, target))
            && (!switching || self.failover_count < super::MAX_SWITCHES)
    }

    pub fn needs_worktree_review(&self, current: &Anchor, confirmed: bool) -> bool {
        self.anchor.as_ref().is_some_and(|previous| previous != current)
            && (!confirmed || self.worktree_review.as_ref() != Some(current))
    }

    pub fn current_attempts(&self) -> impl Iterator<Item = &Attempt> {
        self.attempts
            .iter()
            .rev()
            .take_while(|attempt| attempt.turn == self.turn)
    }

    pub fn attempts_toward_limit(&self) -> impl Iterator<Item = &Attempt> {
        self.current_attempts()
            .filter(|attempt| attempt.outcome != Some(TaskStatus::Paused))
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Launch {
    pub provider: Option<Provider>,
    /// Sets the task's model for `provider`, or for the current Agent; empty restores the default.
    #[serde(default)]
    pub model: Option<String>,
    pub confirm_worktree: bool,
    pub confirm_context: bool,
    #[serde(default)]
    pub omit_saved_images: bool,
    #[serde(skip)]
    pub manual: bool,
    #[serde(skip)]
    pub disable_automatic_failover: bool,
    #[serde(skip)]
    pub(crate) mobile_prompt: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    KeepRunning,
    Pause,
    Cancel,
    Switch(Provider),
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputEvent {
    pub repository_id: String,
    pub task_id: String,
    pub attempt_id: String,
    #[serde(skip)]
    pub mobile_prompt: bool,
    #[serde(flatten)]
    pub block: OutputBlock,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
}

/// A file the user sent with a message, kept in the task directory to show it again.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub id: String,
    pub mime_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ActivityPhase {
    #[default]
    Running,
    Thinking,
    Responding,
    Tool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Activity {
    pub phase: ActivityPhase,
    pub model: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEvent<'a> {
    pub repository_id: &'a str,
    pub task_id: &'a str,
    pub attempt_id: &'a str,
    #[serde(flatten)]
    pub activity: &'a Activity,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct OutputBlock {
    pub kind: OutputKind,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    User,
    Assistant,
    Status,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Model ids reach the CLI as a separate argument; this keeps them to the shapes the CLIs list.
pub fn valid_model(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && !id.starts_with('-')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/' | '[' | ']' | '@'))
}
