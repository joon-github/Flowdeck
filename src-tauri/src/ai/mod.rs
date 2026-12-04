mod parse;
mod process;
mod prompt;

use crate::context::redact;
use crate::git;
use git::pull_requests::Patch;
pub use prompt::PullTask;
use parse::classify;
use process::{Cancel, run, stop, temp_dir};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Provider {
    Codex,
    Claude,
    Cursor,
}

impl Provider {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "codex" => Some(Self::Codex),
            "claude" => Some(Self::Claude),
            "cursor" => Some(Self::Cursor),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Cursor => "cursor",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Cursor => "Cursor CLI",
        }
    }

    fn names(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &["codex"],
            Self::Claude => &["claude"],
            // `agent` is the newer name, but other tools use it too; the Cursor-specific one comes first.
            Self::Cursor => &["cursor-agent", "agent"],
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateRequest {
    pub scope: String,
    pub provider: String,
    pub order: Vec<String>,
    pub allowed: Vec<String>,
    pub fallback: bool,
    pub language: String,
    pub style: String,
    pub custom_instructions: String,
    pub models: HashMap<String, String>,
    pub executables: HashMap<String, String>,
    pub timeout_ms: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateResponse {
    pub status: String,
    pub message: String,
    pub provider: Option<String>,
    pub fingerprint: String,
    pub duration_ms: u64,
    pub kind: Option<String>,
    pub fallback: bool,
}

struct Failure {
    kind: &'static str,
    message: String,
    provider: Option<String>,
}

struct Jobs {
    running: HashMap<String, Cancel>,
    cooldown: HashMap<String, u64>,
}

fn jobs() -> &'static Mutex<Jobs> {
    static JOBS: OnceLock<Mutex<Jobs>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(Jobs { running: HashMap::new(), cooldown: HashMap::new() }))
}

fn slots() -> &'static Semaphore {
    static SLOTS: OnceLock<Semaphore> = OnceLock::new();
    SLOTS.get_or_init(|| Semaphore::new(2))
}

pub fn cancel(repository_id: &str) {
    if let Ok(jobs) = jobs().lock() && let Some(job) = jobs.running.get(repository_id) {
        job.flag.store(true, Ordering::Release);
        stop(job.pid.load(Ordering::Acquire));
    }
}

pub fn shutdown() {
    let jobs = jobs().lock().ok().map(|mut jobs| jobs.running.drain().map(|(_, job)| job).collect::<Vec<_>>());
    for job in jobs.unwrap_or_default() {
        job.flag.store(true, Ordering::Release);
        stop(job.pid.load(Ordering::Acquire));
    }
}

pub async fn generate(root: &Path, path_env: &OsStr, repository_id: &str, request: GenerateRequest) -> Result<GenerateResponse, String> {
    run_job(path_env, repository_id, request, Task::Commit(root)).await
}

pub async fn generate_pull_request(path_env: &OsStr, repository_id: &str, request: GenerateRequest, task: PullTask, patch: Patch) -> Result<GenerateResponse, String> {
    if patch.text.trim().is_empty() {
        return Err("검토할 변경사항이 없습니다.".into());
    }
    let prompt = prompt::pull_prompt(task, &patch, &request.language);
    run_job(path_env, repository_id, request, Task::PullRequest(prompt)).await
}

enum Task<'a> {
    Commit(&'a Path),
    PullRequest(String),
}

async fn run_job(path_env: &OsStr, repository_id: &str, request: GenerateRequest, task: Task<'_>) -> Result<GenerateResponse, String> {
    validate(&request)?;
    let _slot = slots().try_acquire().map_err(|_| "다른 AI 작업이 끝난 뒤 다시 시도하세요.".to_string())?;
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let pid = Arc::new(AtomicI32::new(0));
    {
        let mut jobs = jobs().lock().map_err(|error| error.to_string())?;
        if jobs.running.contains_key(repository_id) {
            return Err("이 프로젝트에서 이미 AI 작업이 실행 중입니다.".into());
        }
        jobs.running.insert(repository_id.to_owned(), Cancel { flag: Arc::clone(&cancel_flag), pid: Arc::clone(&pid) });
    }
    let started = Instant::now();
    let result = generate_inner(path_env, &request, task, &cancel_flag, &pid).await;
    if let Ok(mut jobs) = jobs().lock() {
        jobs.running.remove(repository_id);
    }
    let duration = started.elapsed().as_millis() as u64;
    match result {
        Ok(response) => Ok(GenerateResponse { duration_ms: duration, ..response }),
        Err(failure) => Ok(GenerateResponse {
            status: if failure.kind == "cancelled" { "cancelled" } else { "failed" }.into(),
            message: redact(&failure.message),
            provider: failure.provider,
            fingerprint: String::new(),
            duration_ms: duration,
            kind: Some(failure.kind.into()),
            fallback: false,
        }),
    }
}

async fn generate_inner(path_env: &OsStr, request: &GenerateRequest, task: Task<'_>, cancel: &AtomicBool, pid: &AtomicI32) -> Result<GenerateResponse, Failure> {
    let all = request.scope == "all";
    let (prompt, commit) = match task {
        Task::Commit(root) => {
            let before = git::commit_snapshot(root, path_env, all).await.map_err(|message| Failure { kind: "unknown", message, provider: None })?;
            (prompt::commit_prompt(&before, &request.language, &request.style, &request.custom_instructions), Some((root, before.fingerprint)))
        }
        Task::PullRequest(prompt) => (prompt, None),
    };
    let plan = provider_plan(request, path_env);
    if plan.is_empty() {
        return Err(Failure { kind: "missing", message: "사용할 수 있는 Agent가 없습니다.".into(), provider: None });
    }
    let mut last = Failure { kind: "unknown", message: "AI 응답을 생성하지 못했습니다.".into(), provider: None };
    for (index, provider) in plan.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err(Failure { kind: "cancelled", message: "생성을 취소했습니다.".into(), provider: Some(provider.name().into()) });
        }
        if index > 0 && !request.fallback {
            break;
        }
        match run_provider(*provider, request, path_env, &prompt, commit.is_some(), cancel, pid).await {
            Ok(message) => {
                let fallback = index > 0;
                let mut fingerprint = String::new();
                if let Some((root, before)) = &commit {
                    let after = git::commit_snapshot(root, path_env, all).await.map_err(|message| Failure { kind: "unknown", message, provider: Some(provider.name().into()) })?;
                    if &after.fingerprint != before {
                        return Ok(GenerateResponse { status: "stale".into(), message: String::new(), provider: Some(provider.name().into()), fingerprint: after.fingerprint, duration_ms: 0, kind: None, fallback });
                    }
                    fingerprint = before.clone();
                }
                return Ok(GenerateResponse { status: "completed".into(), message, provider: Some(provider.name().into()), fingerprint, duration_ms: 0, kind: None, fallback });
            }
            Err(mut failure) => {
                failure.provider = Some(provider.name().into());
                if failure.kind == "quota" {
                    let until = unix_now() + 15 * 60;
                    if let Ok(mut jobs) = jobs().lock() { jobs.cooldown.insert(provider.name().into(), until); }
                }
                let stop = matches!(failure.kind, "cancelled" | "timeout" | "model" | "security" | "unknown");
                last = failure;
                if stop || !request.fallback { return Err(last); }
            }
        }
    }
    Err(last)
}

fn provider_plan(request: &GenerateRequest, path_env: &OsStr) -> Vec<Provider> {
    let allowed = request.allowed.iter().filter_map(|value| Provider::parse(value)).collect::<Vec<_>>();
    if let Some(provider) = Provider::parse(&request.provider) {
        return allowed.contains(&provider).then_some(provider).into_iter().collect();
    }
    let cooled = jobs().lock().ok().map(|jobs| jobs.cooldown.clone()).unwrap_or_default();
    let now = unix_now();
    request.order.iter().filter_map(|value| Provider::parse(value)).filter(|provider| {
        allowed.contains(provider)
            && cooled.get(provider.name()).is_none_or(|until| *until <= now)
            && resolve_program(*provider, request, path_env).is_some()
    }).collect()
}

fn validate(request: &GenerateRequest) -> Result<(), String> {
    if request.scope != "staged" && request.scope != "all" {
        return Err("커밋 메시지 범위가 올바르지 않습니다.".into());
    }
    if request.provider != "auto" && Provider::parse(&request.provider).is_none() {
        return Err("지원하지 않는 Agent입니다.".into());
    }
    if request.custom_instructions.len() > 2_000 || request.custom_instructions.contains('\0') {
        return Err("사용자 지시사항이 너무 깁니다.".into());
    }
    if !(10_000..=120_000).contains(&request.timeout_ms) {
        return Err("제한 시간이 올바르지 않습니다.".into());
    }
    for model in request.models.values() {
        if model.len() > 80 || model.contains([' ', '\n', '\0']) || model.starts_with('-') {
            return Err("모델 이름이 올바르지 않습니다.".into());
        }
    }
    Ok(())
}

async fn run_provider(provider: Provider, request: &GenerateRequest, path_env: &OsStr, prompt: &str, commit: bool, cancel: &AtomicBool, pid: &AtomicI32) -> Result<String, Failure> {
    let program = resolve_program(provider, request, path_env).ok_or_else(|| Failure { kind: "missing", message: format!("{} 실행 파일을 찾을 수 없습니다.", provider.label()), provider: Some(provider.name().into()) })?;
    let directory = temp_dir().map_err(|message| Failure { kind: "unknown", message, provider: Some(provider.name().into()) })?;
    let output_path = directory.join("last.txt");
    let model = request.models.get(provider.name()).map(String::as_str).filter(|model| !model.is_empty());
    let args = arguments(provider, model, prompt, &directory, &output_path);
    let stdin = if provider == Provider::Codex { prompt } else { "" };
    let timeout = Duration::from_millis(request.timeout_ms);
    let output = run(&program, &args, &directory, path_env, stdin, (provider == Provider::Codex).then_some(output_path.as_path()), timeout, cancel, pid).await;
    let _ = std::fs::remove_dir_all(&directory);
    let output = output.map_err(|kind| Failure { kind: if kind == "cancelled" { "cancelled" } else if kind == "timeout" { "timeout" } else { "unknown" }, message: match kind.as_str() { "cancelled" => "생성을 취소했습니다.".into(), "timeout" => "AI 응답 대기 시간이 초과되었습니다.".into(), other => other.into() }, provider: Some(provider.name().into()) })?;
    if output.code != Some(0) {
        let detail = format!("{}\n{}", output.stderr, output.stdout);
        let kind = classify(&detail);
        return Err(Failure { kind, message: format!("{} 실행이 실패했습니다.", provider.label()), provider: Some(provider.name().into()) });
    }
    let parsed = if commit {
        parse::commit_message(provider.name(), &output.stdout, output.last_message.as_deref())
    } else {
        parse::response(provider.name(), &output.stdout, output.last_message.as_deref(), 16 * 1024)
    };
    parsed.map_err(|message| Failure { kind: "unknown", message, provider: Some(provider.name().into()) })
}

fn arguments(provider: Provider, model: Option<&str>, prompt: &str, directory: &Path, output: &Path) -> Vec<String> {
    match provider {
        Provider::Codex => {
            let mut args = vec!["exec".into(), "--ephemeral".into(), "--sandbox".into(), "read-only".into(), "--color".into(), "never".into(), "--skip-git-repo-check".into(), "--ignore-user-config".into(), "-C".into(), directory.display().to_string(), "-o".into(), output.display().to_string()];
            if let Some(model) = model { args.extend(["-m".into(), model.into()]); }
            args.push("-".into());
            args
        }
        Provider::Claude => {
            let mut args = vec!["-p".into(), "--no-session-persistence".into(), "--output-format".into(), "json".into(), "--permission-mode".into(), "plan".into()];
            if let Some(model) = model { args.extend(["--model".into(), model.into()]); }
            args.push(prompt.into());
            args.extend(["--tools".into(), String::new()]);
            args
        }
        Provider::Cursor => {
            let mut args = vec!["-p".into(), "--mode".into(), "ask".into(), "--output-format".into(), "text".into(), "--trust".into()];
            if let Some(model) = model { args.extend(["--model".into(), model.into()]); }
            args.push(prompt.into());
            args
        }
    }
}

fn resolve_program(provider: Provider, request: &GenerateRequest, path_env: &OsStr) -> Option<OsString> {
    let override_name = request.executables.get(provider.name()).map(String::as_str).unwrap_or("");
    let names: Vec<&str> = if override_name.is_empty() { provider.names().to_vec() } else { vec![override_name] };
    let cwd = std::env::temp_dir();
    names.into_iter().find_map(|name| {
        let path = Path::new(name);
        if name.is_empty() || name.contains('\0') || (!path.is_absolute() && path.components().count() != 1) {
            return None;
        }
        which::which_in(name, Some(path_env), &cwd).ok().map(PathBuf::into_os_string)
    })
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests;
