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
    result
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Failure {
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
    pub complete: bool,
    pub approval_required: bool,
    pub failure: Option<Failure>,
    pub sensitive: bool,
    pub transcript: String,
}

impl Observation {
    pub fn event(&mut self, provider: Provider, value: &Value) -> Vec<OutputBlock> {
        let mut lines = Vec::new();
        let event = value["type"].as_str().unwrap_or_default();
        match (provider, event) {
            (Provider::Claude, "system") if value["subtype"] == "init" => {
                self.set_session(&value["session_id"])
            }
            (Provider::Codex, "thread.started") => self.set_session(&value["thread_id"]),
            (Provider::Cursor, "system") if value["subtype"] == "init" => {
                self.set_session(&value["session_id"])
            }
            (Provider::Claude, "rate_limit_event") => {
                let info = &value["rate_limit_info"];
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
        let cleaned: String = value
            .chars()
            .filter(|character| *character == '\n' || *character == '\t' || !character.is_control())
            .collect();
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
