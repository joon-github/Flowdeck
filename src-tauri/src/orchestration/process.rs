use super::{
    approval,
    model::{Confidence, OutputBlock, OutputKind, Stop, UsageState},
    protocol::Protocol,
    usage::{self, Observation},
};
use crate::context::AgentProvider as Provider;
use serde_json::Value;
use std::{
    collections::HashSet,
    ffi::OsStr,
    path::Path,
    process::{ExitStatus, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader},
    sync::{mpsc, oneshot, watch},
    time::timeout,
};

pub(super) enum ApprovalEvent {
    Requested {
        request: approval::Request,
        session_id: Option<String>,
        sink: mpsc::UnboundedSender<Value>,
    },
    Revoked(Value),
}

type ApprovalHandler = Box<dyn Fn(ApprovalEvent) + Send + Sync + 'static>;

pub struct Outcome {
    pub status: ExitStatus,
    pub observation: Observation,
    pub stopped: Stop,
    pub quiescent: bool,
    pub stalled_after_limit: bool,
}

pub struct Run<'a> {
    pub provider: Provider,
    pub program: &'a OsStr,
    pub root: &'a Path,
    pub path: &'a OsStr,
    pub prompt: &'a Path,
    pub session: Option<&'a str>,
    pub images: &'a [super::images::ImageInput],
    pub model: Option<&'a str>,
}

impl Run<'_> {
    #[cfg(test)]
    pub async fn execute(
        &self,
        control: watch::Receiver<Stop>,
        register: impl FnOnce(u32, &mut dyn FnMut() -> std::io::Result<()>) -> Result<(), String>,
        report: impl Fn(Option<&str>, &[OutputBlock], &str, bool) + Send + 'static,
    ) -> Result<Outcome, String> {
        self.run(
            control,
            register,
            move |session, lines, transcript, sensitive, _, _, _| {
                report(session, lines, transcript, sensitive)
            },
            None,
        )
        .await
    }

    pub async fn run(
        &self,
        mut control: watch::Receiver<Stop>,
        register: impl FnOnce(u32, &mut dyn FnMut() -> std::io::Result<()>) -> Result<(), String>,
        report: impl Fn(
            Option<&str>,
            &[OutputBlock],
            &str,
            bool,
            &[super::model::QuotaWindow],
            Option<&super::model::Activity>,
            Option<&str>,
        ) + Send
        + 'static,
        approvals: Option<ApprovalHandler>,
    ) -> Result<Outcome, String> {
        if !cfg!(any(target_os = "macos", target_os = "linux")) {
            return Err(
                "이 운영체제에서는 Agent 하위 프로세스의 종료를 확인할 수 없습니다.".into(),
            );
        }
        let mut command = usage::command(OsStr::new("/bin/sh"), self.root, self.path);
        // A closed gate exits on EOF, including when the app dies before journaling the session.
        let protocol = if approvals.is_some() {
            let prompt = std::fs::read_to_string(self.prompt).map_err(|error| error.to_string())?;
            Some(
                Protocol::new(self.provider, self.root, prompt, self.session)
                    .with_images(self.images)
                    .with_model(self.model),
            )
        } else {
            None
        };
        let gate = if protocol.is_some() {
            r#"IFS= read -r gate && [ "$gate" = launch ] || exit 1; exec "$@""#
        } else {
            r#"IFS= read -r gate && [ "$gate" = launch ] || exit 1; prompt=$1; shift; exec "$@" < "$prompt""#
        };
        command.args(["-c", gate, "gitworkspace-agent"]);
        if protocol.is_none() {
            command.arg(self.prompt);
        }
        command.arg(self.program);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match (self.provider, self.session, protocol.is_some()) {
            (Provider::Claude, session, managed) => {
                command.args(["-p", "--verbose", "--output-format", "stream-json"]);
                if managed {
                    command.args([
                        "--input-format",
                        "stream-json",
                        "--include-partial-messages",
                        "--permission-prompt-tool",
                        "stdio",
                    ]);
                }
                if let Some(id) = session {
                    command.args(["--resume", id]);
                }
                if let Some(model) = self.model {
                    command.args(["--model", model]);
                }
            }
            // The app server takes the model with the thread request instead.
            (Provider::Codex, _, true) => {
                command.args(["app-server", "--listen", "stdio://"]);
            }
            (Provider::Codex, session, false) => {
                command.arg("exec");
                if session.is_some() {
                    command.arg("resume");
                }
                if let Some(model) = self.model {
                    command.args(["--model", model]);
                }
                command.arg("--json");
                match session {
                    Some(id) => command.args([id, "-"]),
                    None => command.args(["--color", "never", "-"]),
                };
            }
            (Provider::Cursor, _, true) => {
                if let Some(model) = self.model {
                    command.args(["--model", model]);
                }
                command.arg("acp");
            }
            (Provider::Cursor, session, false) => {
                command.args(["-p", "--output-format", "stream-json"]);
                if let Some(id) = session {
                    command.args(["--resume", id]);
                }
                if let Some(model) = self.model {
                    command.args(["--model", model]);
                }
            }
        }
        #[cfg(unix)]
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().map_err(|error| error.to_string())?;
        let group = child
            .id()
            .ok_or("Agent 프로세스 ID를 확인하지 못했습니다.")?;
        let mut input = child.stdin.take().expect("piped stdin");
        if let Err(error) = register(group, &mut || open_gate(&input)) {
            signal(group, true);
            let _ = child.kill().await;
            return Err(error);
        }
        let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        let mut stderr = child.stderr.take().expect("piped stderr");
        let provider = self.provider;

        let managed_protocol = protocol.is_some();
        let frame_limit = 1024 * 1024
            + self
                .images
                .iter()
                .map(|image| image.data.len())
                .sum::<usize>();
        let (confirmed_limit, limit_signal) = oneshot::channel();
        let (protocol_ended, end_signal) = oneshot::channel();
        let mut output_task = tokio::spawn(async move {
            let mut confirmed_limit = Some(confirmed_limit);
            let mut observation = Observation::default();
            let mut reported_activity = super::model::Activity::default();
            let mut protocol = protocol;
            let (reply_sender, mut replies) = mpsc::unbounded_channel();
            let mut seen = HashSet::new();
            let mut frames = usage::FrameReader::default();
            let mut live_changed = false;
            let mut live_tick = tokio::time::interval(Duration::from_millis(120));
            live_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let startup = tokio::time::sleep(Duration::from_secs(45));
            tokio::pin!(startup);
            if let Some(protocol) = &protocol {
                write_message(&mut input, &protocol.initialize()).await?;
            }
            loop {
                let frame = tokio::select! {
                    frame = frames.read(&mut stdout, frame_limit) => match frame {
                        Ok(frame) => frame,
                        Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                            let mut lines = Vec::new();
                            observation.approval_required = managed_protocol;
                            observation.append(OutputKind::Status, "CLI 메시지가 크기 제한을 넘었습니다. 대화형 터미널에서 실행 내용을 확인하세요.", &mut lines);
                            report(observation.session_id.as_deref(), &lines, &observation.transcript, observation.sensitive, &[], None, None);
                            break;
                        }
                        Err(error) => return Err(error),
                    },
                    Some(reply) = replies.recv(), if protocol.is_some() => {
                        write_message(&mut input, &reply).await?;
                        continue;
                    }
                    _ = live_tick.tick(), if live_changed => {
                        live_changed = false;
                        if let Some(protocol) = &protocol {
                            let preview = protocol.live_preview();
                            report(None, &[], "", false, &[], None, Some(&preview));
                        }
                        continue;
                    }
                    _ = &mut startup, if protocol.as_ref().is_some_and(Protocol::is_starting) => {
                        let mut lines = Vec::new();
                        observation.append(OutputKind::Status, "CLI 승인 연결 응답 시간이 초과됐습니다.", &mut lines);
                        report(observation.session_id.as_deref(), &lines, &observation.transcript, observation.sensitive, &[], None, None);
                        break;
                    }
                };
                let Some(frame) = frame else { break };
                let Ok(event) = serde_json::from_slice::<Value>(&frame) else {
                    continue;
                };
                let had_session = observation.session_id.is_some();
                let (lines, done) = if let Some(protocol) = &mut protocol {
                    let update = protocol.receive(&event, &mut observation);
                    live_changed |= update.live_changed;
                    for message in update.messages {
                        write_message(&mut input, &message).await?;
                    }
                    if let (Some(handle), Some(id)) = (&approvals, update.revoke) {
                        handle(ApprovalEvent::Revoked(id));
                    }
                    if let (Some(handle), Some(request)) = (&approvals, update.approval) {
                        if seen.len() >= 1024 {
                            write_message(&mut input, &request.denied).await?;
                        } else if seen.insert(request.wire_id.to_string()) {
                            handle(ApprovalEvent::Requested {
                                request,
                                session_id: observation.session_id.clone(),
                                sink: reply_sender.clone(),
                            });
                        }
                    }
                    (update.lines, update.done)
                } else {
                    (observation.event(provider, &event), false)
                };
                if observation.limit.as_ref().is_some_and(|usage| {
                    usage.state == UsageState::Exhausted && usage.confidence == Confidence::Verified
                }) {
                    if let Some(notify) = confirmed_limit.take() {
                        let _ = notify.send(());
                    }
                }
                let activity_changed =
                    managed_protocol && !done && observation.activity != reported_activity;
                if activity_changed
                    || !lines.is_empty()
                    || !observation.windows.is_empty()
                    || (!had_session && observation.session_id.is_some())
                {
                    report(
                        observation.session_id.as_deref(),
                        &lines,
                        &observation.transcript,
                        observation.sensitive,
                        &std::mem::take(&mut observation.windows),
                        activity_changed.then_some(&observation.activity),
                        None,
                    );
                }
                if activity_changed {
                    reported_activity.clone_from(&observation.activity);
                }
                if done {
                    break;
                }
            }
            if let Some(protocol) = &mut protocol {
                let mut lines = Vec::new();
                protocol.flush_cursor(&mut observation, &mut lines);
                if !lines.is_empty() {
                    report(
                        observation.session_id.as_deref(),
                        &lines,
                        &observation.transcript,
                        observation.sensitive,
                        &[],
                        None,
                        None,
                    );
                }
            }
            drop(input);
            if protocol.is_some() {
                let _ = protocol_ended.send(());
                let mut remaining = [0; 4096];
                while stdout.read(&mut remaining).await.unwrap_or(0) != 0 {}
            }
            Ok::<_, std::io::Error>(observation)
        });
        let mut error_task = tokio::spawn(async move {
            let mut output = Vec::new();
            let mut buffer = [0; 4096];
            while let Ok(count) = stderr.read(&mut buffer).await {
                if count == 0 {
                    break;
                }
                output.extend_from_slice(&buffer[..count]);
                if output.len() > 16 * 1024 {
                    output.drain(..output.len() - 16 * 1024);
                }
            }
            output
        });
        let mut stopped = *control.borrow_and_update();
        let mut stalled_after_limit = false;
        let exit = if stopped != Stop::KeepRunning {
            finish(&mut child, group).await
        } else {
            tokio::select! {
                status = child.wait() => status,
                _ = end_signal, if managed_protocol => {
                    match timeout(Duration::from_secs(3), child.wait()).await {
                        Ok(status) => status,
                        Err(_) => finish(&mut child, group).await,
                    }
                }
                _ = wait_after_limit(limit_signal) => {
                    stalled_after_limit = true;
                    finish(&mut child, group).await
                }
                _ = control.changed() => {
                    stopped = *control.borrow_and_update();
                    finish(&mut child, group).await
                }
            }
        };
        let status = exit.map_err(|error| error.to_string())?;
        let (parsed, stderr) = tokio::join!(
            timeout(Duration::from_secs(2), &mut output_task),
            timeout(Duration::from_secs(2), &mut error_task),
        );
        let mut stream_ok = true;
        let mut observation = if let Ok(Ok(Ok(parsed))) = parsed {
            parsed
        } else {
            output_task.abort();
            stream_ok = false;
            Observation::default()
        };
        if let Ok(Ok(stderr)) = stderr {
            if !status.success() {
                observation.failed_stderr(provider, &String::from_utf8_lossy(&stderr));
            }
        } else {
            error_task.abort();
            stream_ok = false;
        }
        if group_alive(group) {
            // Helpers such as MCP servers can outlive a finished agent; they belong to its session.
            let interrupted = stopped != Stop::KeepRunning || stalled_after_limit;
            if interrupted || !settle(group, false, Duration::from_secs(2)).await {
                settle(group, true, Duration::from_secs(1)).await;
            }
        }
        Ok(Outcome {
            observation,
            stopped,
            status,
            quiescent: stream_ok && !group_alive(group),
            stalled_after_limit,
        })
    }
}

async fn write_message(
    input: &mut tokio::process::ChildStdin,
    value: &Value,
) -> std::io::Result<()> {
    let mut message = serde_json::to_vec(value)?;
    message.push(b'\n');
    input.write_all(&message).await?;
    input.flush().await
}

async fn wait_signal(signal: oneshot::Receiver<()>) {
    if signal.await.is_err() {
        std::future::pending::<()>().await;
    }
}

async fn wait_after_limit(signal: oneshot::Receiver<()>) {
    wait_signal(signal).await;
    let grace = if cfg!(test) {
        Duration::from_millis(150)
    } else {
        Duration::from_secs(8)
    };
    tokio::time::sleep(grace).await;
}

async fn finish(child: &mut tokio::process::Child, group: u32) -> std::io::Result<ExitStatus> {
    signal(group, false);
    match timeout(Duration::from_secs(2), child.wait()).await {
        Ok(status) => status,
        Err(_) => {
            signal(group, true);
            child.wait().await
        }
    }
}

async fn settle(group: u32, force: bool, within: Duration) -> bool {
    signal(group, force);
    let deadline = tokio::time::Instant::now() + within;
    while group_alive(group) {
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    true
}

pub fn signal(group: u32, force: bool) {
    #[cfg(unix)]
    if let Ok(group) = libc::pid_t::try_from(group) {
        if group > 1 {
            let reason = if force { libc::SIGKILL } else { libc::SIGTERM };
            unsafe { libc::killpg(group, reason) };
            if let Some(members) = crate::terminal::session_members(group) {
                for member in members {
                    unsafe { libc::kill(member, reason) };
                }
            }
        }
    }
}

pub fn group_alive(group: u32) -> bool {
    #[cfg(unix)]
    if let Ok(group) = libc::pid_t::try_from(group) {
        if group > 1 {
            if unsafe { libc::killpg(group, 0) } == 0 {
                return true;
            }
            if std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
                return true;
            }
            return crate::terminal::session_members(group)
                .is_none_or(|members| !members.is_empty());
        }
    }
    true
}

fn open_gate(input: &tokio::process::ChildStdin) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let message = b"launch\n";
        let count =
            unsafe { libc::write(input.as_raw_fd(), message.as_ptr().cast(), message.len()) };
        if count == message.len() as isize {
            return Ok(());
        }
        Err(std::io::Error::last_os_error())
    }
    #[cfg(not(unix))]
    {
        let _ = input;
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
    }
}
