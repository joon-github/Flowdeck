//! First-run checks for the Agent CLIs, and the fixed install and sign-in commands Flowdeck runs
//! for the user from the setup checklist.

use crate::{
    context::AgentProvider,
    terminal::{TerminalKind, agent_executable},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::Duration,
};
use tauri::{AppHandle, Emitter};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
    time::timeout,
};

const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const RUN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const LINE_LIMIT: usize = 300;
const PROVIDERS: [AgentProvider; 3] = [AgentProvider::Claude, AgentProvider::Codex, AgentProvider::Cursor];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCheck {
    pub provider: AgentProvider,
    pub installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The command the checklist runs to install it, shown before it runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install: Option<String>,
    /// Why it cannot be installed from here, such as a missing package manager.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_note: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Install,
    Login,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputEvent {
    pub provider: AgentProvider,
    pub action: Action,
    pub line: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// One install or sign-in at a time per Agent, each cancellable from the checklist.
#[derive(Default)]
pub struct Jobs(Mutex<HashMap<AgentProvider, oneshot::Sender<()>>>);

impl Jobs {
    pub fn cancel(&self, provider: AgentProvider) {
        if let Some(cancel) = self.0.lock().unwrap().remove(&provider) {
            let _ = cancel.send(());
        }
    }
}

fn kind(provider: AgentProvider) -> TerminalKind {
    match provider {
        AgentProvider::Claude => TerminalKind::Claude,
        AgentProvider::Codex => TerminalKind::Codex,
        AgentProvider::Cursor => TerminalKind::Cursor,
    }
}

fn which(name: &str, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path).map(|dir| dir.join(name)).find(|file| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.metadata().is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        file.is_file()
    })
}

/// The official installer for each CLI; Codex goes through the package manager this Mac has.
pub(crate) fn install_command(provider: AgentProvider, path: &OsStr) -> Result<&'static str, &'static str> {
    match provider {
        AgentProvider::Claude => Ok("curl -fsSL https://claude.ai/install.sh | bash"),
        AgentProvider::Cursor => Ok("curl https://cursor.com/install -fsS | bash"),
        AgentProvider::Codex if which("brew", path).is_some() => Ok("brew install --cask codex"),
        AgentProvider::Codex if which("npm", path).is_some() => Ok("npm install -g @openai/codex"),
        AgentProvider::Codex => Err("Codex는 Homebrew나 Node.js(npm)로 설치합니다. 둘 중 하나를 먼저 설치하세요."),
    }
}

/// Each CLI's browser sign-in, so no terminal input is needed.
pub(crate) fn login_args(provider: AgentProvider) -> &'static [&'static str] {
    match provider {
        AgentProvider::Claude => &["auth", "login", "--claudeai"],
        AgentProvider::Codex => &["login"],
        AgentProvider::Cursor => &["login", "--oauth"],
    }
}

/// Drops terminal colors and keeps the last state of a line redrawn with carriage returns.
pub(crate) fn clean_line(raw: &str) -> String {
    let raw = raw.rsplit('\r').find(|part| !part.trim().is_empty()).unwrap_or("");
    let mut line = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                while chars.next().is_some_and(|c| !c.is_ascii_alphabetic()) {}
            } else if chars.peek() == Some(&']') {
                while chars.next().is_some_and(|c| c != '\u{7}') {}
            }
            continue;
        }
        if !c.is_control() || c == '\t' {
            line.push(c);
        }
    }
    line.trim_end().chars().take(LINE_LIMIT).collect()
}

/// The sign-in page a CLI prints, in case its own attempt to open the browser fails.
pub(crate) fn find_url(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let url: String = line[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '<' | '>' | '`'))
        .collect();
    let url = url.trim_end_matches(['.', ',', ')', ']', ';', ':']);
    (url.len() > "https://".len()).then(|| url.to_owned())
}

async fn version(program: &OsStr, path: &OsStr) -> Option<String> {
    let output = timeout(
        VERSION_TIMEOUT,
        Command::new(program)
            .arg("--version")
            .env("PATH", path)
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    let text = String::from_utf8_lossy(if output.stdout.is_empty() { &output.stderr } else { &output.stdout }).into_owned();
    text.lines().map(clean_line).find(|line| !line.is_empty()).map(|line| line.chars().take(80).collect())
}

pub async fn check(path: &OsStr, cwd: &Path) -> Vec<AgentCheck> {
    let checks = PROVIDERS.map(|provider| async move {
        let program = agent_executable(kind(provider), "", path, cwd).map(|(program, _)| program);
        let version = match &program {
            Some(program) => version(program, path).await,
            None => None,
        };
        let install = install_command(provider, path);
        AgentCheck {
            provider,
            installed: program.is_some(),
            path: program.map(|program| program.to_string_lossy().into_owned()),
            version,
            install: install.ok().map(str::to_owned),
            install_note: install.err().map(str::to_owned),
        }
    });
    let [claude, codex, cursor] = checks;
    let (claude, codex, cursor) = tokio::join!(claude, codex, cursor);
    vec![claude, codex, cursor]
}

fn forward<R: AsyncRead + Unpin + Send + 'static>(stream: R, lines: mpsc::UnboundedSender<String>) {
    tokio::spawn(async move {
        let mut reader = BufReader::new(stream).lines();
        while let Ok(Some(line)) = reader.next_line().await {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
}

/// Runs `program` with `args`, reporting each output line; `Ok(false)` when it exits with an error.
pub(crate) async fn run_command(
    program: &OsStr,
    args: &[&str],
    path: &OsStr,
    cwd: &Path,
    mut cancel: oneshot::Receiver<()>,
    mut report: impl FnMut(String) + Send,
) -> Result<bool, String> {
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env("PATH", path)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("명령을 실행하지 못했습니다: {error}"))?;
    let (sender, mut lines) = mpsc::unbounded_channel();
    forward(child.stdout.take().expect("piped stdout"), sender.clone());
    forward(child.stderr.take().expect("piped stderr"), sender);
    let finished = timeout(RUN_TIMEOUT, async {
        loop {
            tokio::select! {
                Some(line) = lines.recv() => {
                    let line = clean_line(&line);
                    if !line.is_empty() {
                        report(line);
                    }
                }
                status = child.wait() => {
                    // The readers end at EOF; take what they still carry instead of dropping it.
                    while let Ok(Some(line)) = timeout(Duration::from_secs(1), lines.recv()).await {
                        let line = clean_line(&line);
                        if !line.is_empty() {
                            report(line);
                        }
                    }
                    return status.map(|status| status.success()).map_err(|error| error.to_string());
                }
                _ = &mut cancel => {
                    let _ = child.kill().await;
                    return Err("취소했습니다.".to_owned());
                }
            }
        }
    })
    .await;
    match finished {
        Ok(result) => result,
        Err(_) => {
            let _ = child.kill().await;
            Err("시간이 너무 오래 걸려 중단했습니다. 다시 시도하세요.".into())
        }
    }
}

pub async fn run(
    app: &AppHandle,
    jobs: &Jobs,
    provider: AgentProvider,
    action: Action,
    path: &OsStr,
    cwd: &Path,
) -> Result<bool, String> {
    let (program, args): (OsString, Vec<&str>) = match action {
        Action::Install => (OsString::from("/bin/sh"), vec!["-c", install_command(provider, path)?]),
        Action::Login => {
            let (program, _) = agent_executable(kind(provider), "", path, cwd)
                .ok_or("먼저 CLI를 설치하세요.")?;
            (program, login_args(provider).to_vec())
        }
    };
    let (cancel, cancelled) = oneshot::channel();
    {
        let mut running = jobs.0.lock().unwrap();
        if running.get(&provider).is_some_and(|job| !job.is_closed()) {
            return Err("이미 진행 중입니다.".into());
        }
        running.insert(provider, cancel);
    }
    let mut url_sent = false;
    let result = run_command(&program, &args, path, cwd, cancelled, |line| {
        let url = (!url_sent).then(|| find_url(&line)).flatten();
        url_sent |= url.is_some();
        let _ = app.emit("setup:output", OutputEvent { provider, action, line, url });
    })
    .await;
    jobs.0.lock().unwrap().remove(&provider);
    result
}

#[cfg(test)]
mod tests;
