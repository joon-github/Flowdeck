use super::model::*;
use crate::{
    context::{AgentProvider as Provider, redact},
    terminal::{TerminalKind, agent_executable},
};
use serde_json::{Value, json};
use std::{
    ffi::{OsStr, OsString},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};

pub(super) const OUTPUT_CHAR_LIMIT: usize = 24_000;

pub(super) fn clean_output(value: &str) -> String {
    value.chars()
        .filter(|character| *character == '\n' || *character == '\t' || !character.is_control())
        .collect()
}

pub fn kind(provider: Provider) -> TerminalKind {
    match provider {
        Provider::Claude => TerminalKind::Claude,
        Provider::Codex => TerminalKind::Codex,
        Provider::Cursor => TerminalKind::Cursor,
    }
}

pub fn executable(provider: Provider, root: &Path, path: &OsStr) -> Option<OsString> {
    agent_executable(kind(provider), "", path, root).map(|(program, _)| program)
}

pub async fn probe(provider: Provider, root: &Path, path: &OsStr) -> Usage {
    let status = |state| Usage::new(provider, state, Confidence::Unknown, Source::OfficialApi);
    let Some(program) = executable(provider, root, path) else {
        return status(UsageState::Unavailable);
    };
    if provider == Provider::Codex {
        return timeout(Duration::from_secs(8), codex_probe(&program, root, path))
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| status(UsageState::Unknown));
    }
    let (args, key, api_key): (&[&str], _, _) = match provider {
        Provider::Claude => (
            &["auth", "status", "--json"],
            "loggedIn",
            "ANTHROPIC_API_KEY",
        ),
        Provider::Cursor => (
            &["status", "--format", "json"],
            "isAuthenticated",
            "CURSOR_API_KEY",
        ),
        Provider::Codex => unreachable!(),
    };
    let data = timeout(
        Duration::from_secs(5),
        command(&program, root, path)
            .args(args)
            .stdin(Stdio::null())
            .output(),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .and_then(|output| {
        (output.stdout.len() < 32_768)
            .then(|| serde_json::from_slice::<Value>(&output.stdout).ok())
            .flatten()
    });
    let state = match data.as_ref().and_then(|value| value[key].as_bool()) {
        Some(false) => UsageState::AuthenticationRequired,
        Some(true)
            if std::env::var_os(api_key).is_some()
                || (provider == Provider::Claude
                    && data.as_ref().is_some_and(|value| {
                        value["authMethod"].as_str() != Some("claude.ai")
                            || value["apiProvider"].as_str() != Some("firstParty")
                            || value["subscriptionType"].as_str().is_none_or(str::is_empty)
                    })) =>
        {
            UsageState::AuthenticationRequired
        }
        _ => UsageState::Unknown,
    };
    let mut result = status(state);
    result.authenticated = match state {
        UsageState::AuthenticationRequired => Some(false),
        _ => data.as_ref().and_then(|value| value[key].as_bool()),
    };
    if result.authenticated != Some(true) {
        return result;
    }
    let reading = match provider {
        Provider::Claude => timeout(Duration::from_secs(8), claude_probe(&program, root, path))
            .await
            .ok()
            .flatten(),
        Provider::Cursor => timeout(Duration::from_secs(8), cursor_probe(&program, root, path))
            .await
            .ok()
            .flatten(),
        Provider::Codex => unreachable!(),
    };
    if let Some(reading) = reading {
        return reading;
    }
    result.reason = Some(
        match provider {
            Provider::Claude => "Claude Code CLI에서 구독 사용량을 가져오지 못했습니다.",
            Provider::Cursor => "Cursor CLI에서 구독 사용량을 가져오지 못했습니다.",
            Provider::Codex => unreachable!(),
        }
        .into(),
    );
    result
}

async fn cursor_probe(program: &OsStr, root: &Path, path: &OsStr) -> Option<Usage> {
    let output = command(program, root, path)
        .args(["usage", "--json"])
        .stdin(Stdio::null())
        .output()
        .await
        .ok()?;
    if !output.status.success() || output.stdout.len() >= 32_768 {
        return None;
    }
    cursor_usage(&serde_json::from_slice(&output.stdout).ok()?)
}

async fn claude_probe(program: &OsStr, root: &Path, path: &OsStr) -> Option<Usage> {
    let mut child = command(program, root, path)
        .args([
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--safe-mode",
            "--strict-mcp-config",
            "--tools",
            "",
            "--settings",
            r#"{"disableAllHooks":true}"#,
            "--no-session-persistence",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let mut output = BufReader::new(child.stdout.take()?);
    let request = json!({
        "type": "control_request", "request_id": "flowdeck-usage",
        "request": { "subtype": "get_usage", "skip_behaviors": true }
    });
    input
        .write_all(format!("{request}\n").as_bytes())
        .await
        .ok()?;
    for _ in 0..48 {
        let frame = read_frame(&mut output, 256 * 1024).await.ok()??;
        let value: Value = serde_json::from_slice(&frame).ok()?;
        let response = &value["response"];
        if value["type"] == "control_response" && response["request_id"] == "flowdeck-usage" {
            return (response["subtype"] == "success")
                .then(|| claude_usage(&response["response"]))
                .flatten();
        }
    }
    None
}

pub(super) fn claude_usage(value: &Value) -> Option<Usage> {
    if value["rate_limits_available"] != true {
        return None;
    }
    let limits = &value["rate_limits"];
    let window = |id: String, label: &str, model_id: Option<String>, row: &Value| {
        let used = percent(&row["utilization"]);
        let reset_at = reset_time(&row["resets_at"]).map(|stamp| stamp / 1000 * 1000);
        if used.is_none() && reset_at.is_none() {
            return None;
        }
        Some(QuotaWindow {
            id,
            label: label.into(),
            model_id,
            used_percent: used,
            reset_at,
            exhausted: used.is_some_and(|used| used >= 100.0),
        })
    };
    let mut windows: Vec<_> = [
        "five_hour",
        "seven_day",
        "seven_day_opus",
        "seven_day_sonnet",
    ]
    .into_iter()
    .filter_map(|id| {
        let (label, model) = claude_limit_label(id)?;
        window(id.into(), label, model.map(str::to_owned), &limits[id])
    })
    .collect();
    if let Some(scoped) = limits["model_scoped"].as_array() {
        for row in scoped.iter().take(32) {
            let Some(model) = quota_name(&row["display_name"]) else {
                continue;
            };
            if windows
                .iter()
                .any(|window| window.model_id.as_deref() == Some(model))
            {
                continue;
            }
            windows.extend(window(
                format!("model/{model}"),
                "주간 한도",
                Some(model.into()),
                row,
            ));
        }
    }
    if windows.is_empty() {
        return None;
    }
    let mut status = Usage::new(
        Provider::Claude,
        UsageState::Unknown,
        Confidence::Verified,
        Source::OfficialApi,
    );
    status.authenticated = Some(true);
    status.limit_scope = LimitScope::Account;
    if let Some(window) = windows
        .iter()
        .filter(|window| window.model_id.is_none())
        .max_by(|left, right| {
            left.used_percent
                .unwrap_or(-1.0)
                .total_cmp(&right.used_percent.unwrap_or(-1.0))
        })
    {
        status.used_percent = window.used_percent;
        status.remaining_percent = window.used_percent.map(|used| 100.0 - used);
        status.reset_at = window.reset_at;
    }
    status.windows = windows;
    Some(status)
}

pub(super) fn cursor_usage(value: &Value) -> Option<Usage> {
    if value["status"] != "ok" {
        return None;
    }
    let used = percent(&value["usedPercent"])?;
    let reset = reset_time(&value["resetsAt"]).or_else(|| epoch_ms(&value["resetsAtMs"]));
    let state = match (used >= 100.0, &value["payAsYouGo"]["mode"]) {
        (false, _) => UsageState::Available,
        (true, mode) if mode == "disabled" => UsageState::Exhausted,
        _ => UsageState::Unknown,
    };
    let mut status = Usage::new(
        Provider::Cursor,
        state,
        Confidence::Verified,
        Source::OfficialApi,
    );
    status.authenticated = Some(true);
    status.limit_scope = LimitScope::Account;
    status.used_percent = Some(used);
    status.remaining_percent = Some(100.0 - used);
    status.reset_at = reset;
    let label = match value["period"].as_str() {
        Some("weekly") => "주간 포함 사용량",
        Some("monthly") => "월간 포함 사용량",
        _ => "구독 포함 사용량",
    };
    status.windows.push(QuotaWindow {
        id: "included".into(),
        label: label.into(),
        model_id: None,
        used_percent: Some(used),
        reset_at: reset,
        exhausted: used >= 100.0,
    });
    Some(status)
}

fn reset_time(value: &Value) -> Option<u64> {
    value
        .as_str()
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .and_then(|value| u64::try_from(value.timestamp_millis()).ok())
        .or_else(|| epoch_ms(value))
}

fn percent(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|used| *used >= 0.0)
        .map(|used| used.min(100.0))
}

fn epoch_ms(value: &Value) -> Option<u64> {
    let stamp = value.as_u64().filter(|stamp| *stamp > 0)?;
    if stamp >= 1_000_000_000_000 {
        (stamp <= 8_640_000_000_000_000).then_some(stamp)
    } else {
        stamp.checked_mul(1000)
    }
}

fn quota_name(value: &Value) -> Option<&str> {
    value.as_str().filter(|name| {
        !name.is_empty()
            && name.len() <= 100
            && !name.chars().any(char::is_control)
            && redact(name) == *name
    })
}

pub fn command(program: &OsStr, root: &Path, path: &OsStr) -> Command {
    let mut process = Command::new(program);
    process
        .current_dir(root)
        .env("PATH", path)
        .env("NO_COLOR", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .kill_on_drop(true);
    process
}

async fn codex_probe(program: &OsStr, root: &Path, path: &OsStr) -> Option<Usage> {
    let mut child = command(program, root, path)
        .args(["app-server", "--listen", "stdio://"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let mut output = BufReader::new(child.stdout.take()?);
    let reading = async {
        rpc(
            &mut input,
            &mut output,
            1,
            "initialize",
            json!({"clientInfo":{"name":"gitworkspace","version":"0.1"}}),
        )
        .await?;
        input
            .write_all(b"{\"method\":\"initialized\"}\n")
            .await
            .ok()?;
        let account = rpc(
            &mut input,
            &mut output,
            2,
            "account/read",
            json!({"refreshToken":false}),
        )
        .await?;
        if account["account"]["type"].as_str() != Some("chatgpt") {
            return Some(Usage::new(
                Provider::Codex,
                UsageState::AuthenticationRequired,
                Confidence::Verified,
                Source::OfficialApi,
            ));
        }
        let data = rpc(
            &mut input,
            &mut output,
            3,
            "account/rateLimits/read",
            json!({"excludeResetCreditDetails":true}),
        )
        .await;
        let mut status = data.as_ref().map(codex_usage).unwrap_or_else(|| {
            Usage::new(
                Provider::Codex,
                UsageState::Unknown,
                Confidence::Unknown,
                Source::OfficialApi,
            )
        });
        status.authenticated = Some(true);
        Some(status)
    }
    .await;
    drop(input);
    let _ = child.kill().await;
    reading
}

/// Lists models the way each CLI reports them; `None` when the CLI could not be asked.
pub async fn models(provider: Provider, root: &Path, path: &OsStr) -> Option<Vec<ModelOption>> {
    let program = executable(provider, root, path)?;
    let listing = async {
        match provider {
            Provider::Claude => claude_model_probe(&program, root, path).await,
            Provider::Codex => codex_model_probe(&program, root, path).await,
            Provider::Cursor => {
                let output = command(&program, root, path)
                    .arg("models")
                    .stdin(Stdio::null())
                    .output()
                    .await
                    .ok()?;
                (output.status.success() && output.stdout.len() < 65_536)
                    .then(|| cursor_models(&String::from_utf8_lossy(&output.stdout)))
            }
        }
    };
    timeout(Duration::from_secs(15), listing)
        .await
        .ok()
        .flatten()
        .filter(|models| !models.is_empty())
}

async fn claude_model_probe(program: &OsStr, root: &Path, path: &OsStr) -> Option<Vec<ModelOption>> {
    let mut child = command(program, root, path)
        .args([
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--safe-mode",
            "--strict-mcp-config",
            "--tools",
            "",
            "--settings",
            r#"{"disableAllHooks":true}"#,
            "--no-session-persistence",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let mut output = BufReader::new(child.stdout.take()?);
    let request = json!({
        "type": "control_request", "request_id": "flowdeck-models",
        "request": { "subtype": "initialize" }
    });
    input
        .write_all(format!("{request}\n").as_bytes())
        .await
        .ok()?;
    let mut models = None;
    for _ in 0..48 {
        let Ok(Some(frame)) = read_frame(&mut output, 1024 * 1024).await else {
            break;
        };
        let Ok(value) = serde_json::from_slice::<Value>(&frame) else {
            continue;
        };
        let response = &value["response"];
        if value["type"] == "control_response" && response["request_id"] == "flowdeck-models" {
            models = (response["subtype"] == "success").then(|| claude_models(&response["response"]));
            break;
        }
    }
    drop(input);
    let _ = child.kill().await;
    models
}

async fn codex_model_probe(program: &OsStr, root: &Path, path: &OsStr) -> Option<Vec<ModelOption>> {
    let mut child = command(program, root, path)
        .args(["app-server", "--listen", "stdio://"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let mut output = BufReader::new(child.stdout.take()?);
    let listing = async {
        rpc(
            &mut input,
            &mut output,
            1,
            "initialize",
            json!({"clientInfo":{"name":"gitworkspace","version":"0.1"}}),
        )
        .await?;
        input
            .write_all(b"{\"method\":\"initialized\"}\n")
            .await
            .ok()?;
        let data = rpc(&mut input, &mut output, 2, "model/list", json!({})).await?;
        Some(codex_models(&data))
    }
    .await;
    drop(input);
    let _ = child.kill().await;
    listing
}

fn model_option(id: Option<&str>, label: Option<&str>, description: Option<&str>) -> Option<ModelOption> {
    let id = id.filter(|id| valid_model(id))?;
    let text = |value: Option<&str>| {
        value
            .map(|value| clean_output(value).trim().chars().take(120).collect::<String>())
            .filter(|value| !value.is_empty())
    };
    Some(ModelOption {
        id: id.to_owned(),
        label: text(label).unwrap_or_else(|| id.to_owned()),
        description: text(description),
    })
}

/// The CLI's own default needs no flag, so it is left to the "default model" choice.
pub(super) fn claude_models(value: &Value) -> Vec<ModelOption> {
    value["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["value"] != "default")
        .filter_map(|model| {
            model_option(
                model["value"].as_str(),
                model["displayName"].as_str(),
                model["description"].as_str(),
            )
        })
        .take(64)
        .collect()
}

pub(super) fn codex_models(value: &Value) -> Vec<ModelOption> {
    value["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["hidden"] != true)
        .filter_map(|model| {
            model_option(
                model["model"].as_str().or(model["id"].as_str()),
                model["displayName"].as_str(),
                model["description"].as_str(),
            )
        })
        .take(64)
        .collect()
}

pub(super) fn cursor_models(text: &str) -> Vec<ModelOption> {
    text.lines()
        .skip_while(|line| !line.trim_start().starts_with("Available models"))
        .skip(1)
        .filter_map(|line| {
            let entry = line.trim().strip_prefix(['*', '-'])?.trim();
            let id = entry.split_whitespace().next()?;
            (id != "default").then(|| model_option(Some(id), None, None)).flatten()
        })
        .take(96)
        .collect()
}

async fn rpc(
    input: &mut tokio::process::ChildStdin,
    output: &mut BufReader<tokio::process::ChildStdout>,
    id: u64,
    method: &str,
    params: Value,
) -> Option<Value> {
    input
        .write_all(format!("{}\n", json!({"id":id,"method":method,"params":params})).as_bytes())
        .await
        .ok()?;
    for _ in 0..48 {
        let value =
            serde_json::from_slice::<Value>(&read_frame(output, 256 * 1024).await.ok()??).ok()?;
        if value["id"].as_u64() == Some(id) {
            return value.get("result").cloned();
        }
    }
    None
}

pub async fn read_frame<R: AsyncBufReadExt + Unpin>(
    input: &mut R,
    limit: usize,
) -> std::io::Result<Option<Vec<u8>>> {
    FrameReader::default().read(input, limit).await
}

#[derive(Default)]
pub(super) struct FrameReader {
    line: Vec<u8>,
}

impl FrameReader {
    pub async fn read<R: AsyncBufReadExt + Unpin>(
        &mut self,
        input: &mut R,
        limit: usize,
    ) -> std::io::Result<Option<Vec<u8>>> {
        loop {
            let bytes = input.fill_buf().await?;
            if bytes.is_empty() {
                return Ok((!self.line.is_empty()).then(|| std::mem::take(&mut self.line)));
            }
            let end = bytes.iter().position(|&byte| byte == b'\n');
            let len = end.map_or(bytes.len(), |i| i + 1);
            if self.line.len() + len > limit {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "CLI frame exceeded size limit",
                ));
            }
            self.line.extend_from_slice(&bytes[..len]);
            input.consume(len);
            if end.is_some() {
                return Ok(Some(std::mem::take(&mut self.line)));
            }
        }
    }
}

pub fn codex_usage(value: &Value) -> Usage {
    let mut status = Usage::new(
        Provider::Codex,
        UsageState::Unknown,
        Confidence::Unknown,
        Source::OfficialApi,
    );
    let snapshot = value
        .get("rateLimitsByLimitId")
        .and_then(|buckets| buckets.get("codex"))
        .unwrap_or(&value["rateLimits"]);
    status.windows = codex_windows(value);
    let scope = value["accountId"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 128);
    status.account_scope_id = scope.map(ToOwned::to_owned);
    if scope.is_some() && snapshot["limitId"].as_str().is_none_or(|id| id == "codex") {
        status.limit_scope = LimitScope::Account;
        status.state = match value["ordinaryUsageAllowed"].as_bool() {
            Some(false) => UsageState::Exhausted,
            Some(true) => UsageState::Available,
            None => UsageState::Unknown,
        };
        let window = [&snapshot["primary"], &snapshot["secondary"]]
            .into_iter()
            .filter_map(|window| {
                Some((window["usedPercent"].as_f64()?, window["resetsAt"].as_u64()))
            })
            .filter(|(used, _)| (0.0..=100.0).contains(used))
            .max_by(|(left, _), (right, _)| left.total_cmp(right));
        if let Some((used, reset)) = window {
            status.used_percent = Some(used);
            status.remaining_percent = Some(100.0 - used);
            status.reset_at = reset.and_then(|seconds| seconds.checked_mul(1000));
        }
    }
    if status.state != UsageState::Unknown {
        status.confidence = Confidence::Verified;
    }
    status
}

pub(super) fn codex_windows(value: &Value) -> Vec<QuotaWindow> {
    let mut buckets = value["rateLimitsByLimitId"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let fallback = &value["rateLimits"];
    let fallback_id = quota_name(&fallback["limitId"]).unwrap_or("codex");
    if fallback.is_object() && !buckets.contains_key(fallback_id) {
        buckets.insert(fallback_id.into(), fallback.clone());
    }
    let mut windows = Vec::new();
    for (bucket_id, bucket) in buckets.iter().take(32) {
        let Some(bucket_id) = quota_name(&Value::String(bucket_id.clone())).map(str::to_owned)
        else {
            continue;
        };
        let model_id = quota_name(&bucket["normalModelSlug"]).map(str::to_owned);
        let name = quota_name(&bucket["limitName"]).unwrap_or(&bucket_id);
        for (slot, fallback) in [("primary", "기본 한도"), ("secondary", "추가 한도")] {
            let window = &bucket[slot];
            let Some(used) = percent(&window["usedPercent"]) else {
                continue;
            };
            let period = match window["windowDurationMins"].as_u64() {
                Some(10_080) => "주간 한도".into(),
                Some(minutes) if minutes > 0 && minutes % 60 == 0 => {
                    format!("{}시간 한도", minutes / 60)
                }
                Some(minutes) if minutes > 0 => format!("{minutes}분 한도"),
                _ => fallback.into(),
            };
            windows.push(QuotaWindow {
                id: format!("{bucket_id}/{slot}"),
                label: if bucket_id == "codex" || model_id.as_deref() == Some(name) {
                    period
                } else {
                    format!("{name} · {period}")
                },
                model_id: model_id.clone(),
                used_percent: Some(used),
                reset_at: epoch_ms(&window["resetsAt"]),
                exhausted: used >= 100.0,
            });
        }
    }
    windows
}

fn claude_limit_label(id: &str) -> Option<(&'static str, Option<&'static str>)> {
    Some(match id {
        "five_hour" => ("5시간 한도", None),
        "seven_day" => ("주간 한도", None),
        "seven_day_opus" => ("주간 한도", Some("Opus")),
        "seven_day_sonnet" => ("주간 한도", Some("Sonnet")),
        _ => return None,
    })
}

fn claude_window(info: &Value) -> Option<QuotaWindow> {
    let id = info["rateLimitType"].as_str()?;
    let (label, model_id) = claude_limit_label(id)?;
    let used = info["utilization"]
        .as_f64()
        .filter(|used| *used >= 0.0)
        .map(|used| (used * 100.0).min(100.0));
    let exhausted = info["status"] == "rejected";
    let reset_at = epoch_ms(&info["resetsAt"]);
    if used.is_none() && reset_at.is_none() && !exhausted {
        return None;
    }
    Some(QuotaWindow {
        id: id.into(),
        label: label.into(),
        model_id: model_id.map(str::to_owned),
        used_percent: used.or_else(|| exhausted.then_some(100.0)),
        reset_at,
        exhausted,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    ImageInput,
    Authentication,
    Trust,
    Permission,
    Network,
    ContextWindow,
    Server,
}

impl Failure {
    pub fn message(self) -> &'static str {
        match self {
            Self::ImageInput => {
                "이 Cursor CLI는 이미지 입력을 지원하지 않습니다. 다른 Agent를 선택하거나 저장된 이미지를 제외한 후 재개하세요."
            }
            Self::Authentication => "CLI에서 구독 계정 로그인을 확인하세요.",
            Self::Trust => "Cursor CLI를 같은 Worktree에서 열고 작업 폴더 신뢰 여부를 확인하세요.",
            Self::Permission => {
                "Agent가 승인 또는 추가 입력을 요구했습니다. 대화형 CLI에서 확인하세요."
            }
            Self::Network => "CLI 연결에 실패했습니다. 연결을 확인한 후 다시 시도하세요.",
            Self::ContextWindow => {
                "Agent 컨텍스트 한도를 초과했습니다. 작업 범위를 줄인 후 재개하세요."
            }
            Self::Server => "Agent 서비스 오류로 실행이 중단되었습니다. 잠시 후 다시 시도하세요.",
        }
    }
}

#[derive(Default)]
pub struct Observation {
    pub session_id: Option<String>,
    pub limit: Option<Usage>,
    pub windows: Vec<QuotaWindow>,
    pub activity: Activity,
    pub complete: bool,
    pub approval_required: bool,
    pub failure: Option<Failure>,
    pub sensitive: bool,
    pub transcript: String,
}

fn claude_activity_phase(kind: &Value) -> Option<ActivityPhase> {
    match kind.as_str() {
        Some("thinking" | "redacted_thinking") => Some(ActivityPhase::Thinking),
        Some("text") => Some(ActivityPhase::Responding),
        Some("tool_use" | "server_tool_use") => Some(ActivityPhase::Tool),
        _ => None,
    }
}

impl Observation {
    pub fn observe_model(&mut self, model: &Value) {
        if let Some(model) = quota_name(model) {
            if self.activity.model.as_deref() != Some(model) {
                self.activity.model = Some(model.into());
            }
        }
    }

    pub fn event(&mut self, provider: Provider, value: &Value) -> Vec<OutputBlock> {
        let mut lines = Vec::new();
        let event = value["type"].as_str().unwrap_or_default();
        match (provider, event) {
            (Provider::Claude, "system") if value["subtype"] == "init" => {
                self.set_session(&value["session_id"]);
                self.observe_model(&value["model"]);
            }
            (Provider::Claude, "stream_event") => self.claude_activity(&value["event"]),
            (Provider::Claude, "tool_progress") => self.activity.phase = ActivityPhase::Tool,
            (Provider::Codex, "thread.started") => self.set_session(&value["thread_id"]),
            (Provider::Cursor, "system") if value["subtype"] == "init" => {
                self.set_session(&value["session_id"])
            }
            (Provider::Claude, "rate_limit_event") => {
                let info = &value["rate_limit_info"];
                self.windows.extend(claude_window(info));
                if info["status"] == "rejected" {
                    let confirmed = info["errorCode"] == "credits_required";
                    let mut usage = Usage::new(
                        provider,
                        if confirmed {
                            UsageState::Exhausted
                        } else {
                            UsageState::TemporarilyLimited
                        },
                        if confirmed {
                            Confidence::Verified
                        } else {
                            Confidence::Inferred
                        },
                        Source::StructuredEvent,
                    );
                    usage.limit_scope = if confirmed {
                        LimitScope::Account
                    } else {
                        LimitScope::Unknown
                    };
                    usage.reset_at = info["resetsAt"]
                        .as_u64()
                        .and_then(|seconds| seconds.checked_mul(1000));
                    if self
                        .limit
                        .as_ref()
                        .is_none_or(|existing| existing.confidence != Confidence::Verified)
                    {
                        self.limit = Some(usage);
                    }
                }
            }
            (Provider::Claude | Provider::Cursor, "assistant") => {
                if provider == Provider::Claude {
                    self.failure = match value["error"].as_str() {
                        Some("authentication_failed") => Some(Failure::Authentication),
                        Some("server_error") => Some(Failure::Server),
                        _ => self.failure,
                    };
                }
                if let Some(content) = value["message"]["content"].as_array() {
                    if provider == Provider::Claude {
                        self.observe_model(&value["message"]["model"]);
                        if let Some(phase) = content
                            .iter()
                            .rev()
                            .find_map(|part| claude_activity_phase(&part["type"]))
                        {
                            self.activity.phase = phase;
                        }
                    }
                    for part in content {
                        if part["type"] == "text" {
                            if let Some(text) = part["text"].as_str() {
                                self.append(OutputKind::Assistant, text, &mut lines);
                            }
                        } else if part["type"] == "tool_use" {
                            if let Some(name) = part["name"].as_str() {
                                self.append(OutputKind::Status, &format!("도구 실행: {name}"), &mut lines);
                            }
                        }
                    }
                }
            }
            (Provider::Cursor, "tool_call") if value["subtype"] == "completed" => {
                if let Some(call) = value["tool_call"].as_object() {
                    for name in call.keys() {
                        self.append(OutputKind::Status, &format!("도구 종료: {name}"), &mut lines);
                    }
                }
            }
            (Provider::Claude | Provider::Cursor, "result") => {
                self.set_session(&value["session_id"]);
                self.approval_required = value["permission_denials"]
                    .as_array()
                    .is_some_and(|denials| !denials.is_empty())
                    || value["subtype"] == "error_max_turns";
                self.complete =
                    value["subtype"] == "success" && value["is_error"].as_bool() == Some(false);
            }
            (Provider::Codex, "item.completed") => {
                let item = &value["item"];
                let kind = item["type"].as_str();
                if kind == Some("agent_message") {
                    if let Some(text) = item["text"].as_str() {
                        self.append(OutputKind::Assistant, text, &mut lines);
                    }
                } else if kind == Some("command_execution") {
                    if let Some(command) = item["command"].as_str() {
                        self.append(
                            OutputKind::Status,
                            &format!(
                                "명령 종료 [{}] {}",
                                item["exit_code"]
                                    .as_i64()
                                    .map_or("?".into(), |code| code.to_string()),
                                command
                            ),
                            &mut lines,
                        );
                    }
                }
            }
            (Provider::Codex, "turn.failed") => {
                if let Some(message) = value["error"]["message"].as_str() {
                    if quota_message(provider, message) {
                        self.limit = Some(Usage::new(
                            provider,
                            UsageState::SuspectedLimit,
                            Confidence::Inferred,
                            Source::StructuredEvent,
                        ));
                    } else {
                        self.failure = classify_failure(message);
                    }
                }
            }
            (Provider::Codex, "turn.completed") => self.complete = true,
            _ => {}
        }
        lines
    }

    fn claude_activity(&mut self, event: &Value) {
        let phase = match event["type"].as_str() {
            Some("message_start") => {
                self.observe_model(&event["message"]["model"]);
                Some(ActivityPhase::Running)
            }
            Some("content_block_start") => claude_activity_phase(&event["content_block"]["type"]),
            Some("content_block_delta") => match event["delta"]["type"].as_str() {
                Some("thinking_delta") => Some(ActivityPhase::Thinking),
                Some("text_delta") => Some(ActivityPhase::Responding),
                Some("input_json_delta") => Some(ActivityPhase::Tool),
                _ => None,
            },
            _ => None,
        };
        if let Some(phase) = phase {
            self.activity.phase = phase;
        }
    }

    pub fn failed_stderr(&mut self, provider: Provider, stderr: &str) {
        if provider == Provider::Cursor
            && stderr
                .lines()
                .any(|message| quota_message(provider, message))
        {
            self.limit = Some(Usage::new(
                provider,
                UsageState::SuspectedLimit,
                Confidence::Inferred,
                Source::TerminalOutput,
            ));
        }
        self.failure = self.failure.or_else(|| classify_failure(stderr));
        self.approval_required |=
            matches!(self.failure, Some(Failure::Trust | Failure::Permission));
    }

    fn set_session(&mut self, candidate: &Value) {
        if let Some(id) = candidate.as_str().filter(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
        }) {
            self.session_id.get_or_insert_with(|| id.to_owned());
        }
    }

    pub(super) fn append(&mut self, kind: OutputKind, value: &str, lines: &mut Vec<OutputBlock>) {
        let cleaned = clean_output(value);
        let safe = redact(&cleaned);
        self.sensitive |= safe != cleaned;
        if safe.is_empty() {
            return;
        }
        let transcript_end = safe
            .char_indices()
            .nth(3000)
            .map_or(safe.len(), |(end, _)| end);
        self.transcript.push_str(&safe[..transcript_end]);
        lines.push(OutputBlock {
            kind,
            text: safe.chars().take(OUTPUT_CHAR_LIMIT).collect(),
        });
        self.transcript.push_str("\n\n");
        if self.transcript.len() > 20_000 {
            let remove = self
                .transcript
                .ceil_char_boundary(self.transcript.len() - 20_000);
            self.transcript.drain(..remove);
        }
    }
}

fn quota_message(provider: Provider, message: &str) -> bool {
    let clean = message.trim().to_ascii_lowercase();
    match provider {
        Provider::Codex => {
            [
                "you've hit your usage limit",
                "you have reached your usage limit",
                "usage limit reached",
            ]
            .iter()
            .any(|prefix| clean.starts_with(prefix))
                || clean.contains("usage_limit_reached")
        }
        Provider::Cursor => {
            let clean = clean.strip_prefix("error: ").unwrap_or(&clean);
            [
                "you've hit your usage limit",
                "you have reached your usage limit",
                "you've reached your usage limit",
                "you have exceeded your subscription usage limit",
                "your subscription usage limit has been reached",
            ]
            .into_iter()
            .any(|prefix| clean.starts_with(prefix))
        }
        Provider::Claude => false,
    }
}

fn classify_failure(message: &str) -> Option<Failure> {
    let clean = message.to_ascii_lowercase();
    [
        (
            Failure::Trust,
            &[
                "workspace trust",
                "trusted workspace",
                "trust this workspace",
                "workspace is not trusted",
            ][..],
        ),
        (
            Failure::Authentication,
            &["not logged in", "authentication failed", "unauthorized"],
        ),
        (
            Failure::Permission,
            &["approval required", "permission denied"],
        ),
        (
            Failure::ContextWindow,
            &["context window", "context length exceeded"],
        ),
        (
            Failure::Network,
            &["connection reset", "network error", "connection refused"],
        ),
        (Failure::Server, &["server error", "service unavailable"]),
    ]
    .into_iter()
    .find_map(|(failure, patterns)| {
        patterns
            .iter()
            .any(|pattern| clean.contains(pattern))
            .then_some(failure)
    })
}
