use std::ffi::OsStr;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::time::timeout;

pub(super) const OUTPUT_LIMIT: usize = 16 * 1024 * 1024;
pub(super) const PREVIEW_LIMIT: usize = 64 * 1024;
const STDERR_LIMIT: usize = 64 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub(super) enum ExecutionError {
    OutputLimit(Vec<u8>),
    Failed(String),
}

impl From<ExecutionError> for String {
    fn from(error: ExecutionError) -> Self {
        match error {
            ExecutionError::OutputLimit(_) => "Git output exceeded the display limit".into(),
            ExecutionError::Failed(message) => message,
        }
    }
}

pub(super) struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Output {
    pub fn success(self) -> Result<Vec<u8>, String> {
        if self.status.success() {
            return Ok(self.stdout);
        }
        let fallback = String::from_utf8_lossy(&self.stdout);
        let stderr = String::from_utf8_lossy(&self.stderr);
        let detail = if stderr.trim().is_empty() {
            &fallback
        } else {
            &stderr
        };
        let detail = sanitize(detail.trim());
        if detail.is_empty() {
            return Err(format!("Git exited with {}", self.status));
        }
        if detail.contains("index.lock") {
            return Err(format!(
                "The Git index is locked by another process. Retry after it finishes.\n{detail}"
            ));
        }
        if detail.contains("terminal prompts disabled")
            || detail.contains("Inappropriate ioctl for device")
        {
            return Err(format!(
                "{detail}\nRun the command in the project terminal to enter credentials or a signing passphrase."
            ));
        }
        Err(detail)
    }
}

fn sanitize(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut remainder = input;
    while let Some(index) = remainder.find("://") {
        let prefix = &remainder[..index + 3];
        result.push_str(prefix);
        remainder = &remainder[index + 3..];
        let end = remainder
            .find(|value: char| {
                value.is_whitespace() || matches!(value, '\'' | '"' | '<' | '>' | ')' | ']')
            })
            .unwrap_or(remainder.len());
        let url = &remainder[..end];
        let (address, _) = url.split_once(['?', '#']).unwrap_or((url, ""));
        let authority_end = address.find('/').unwrap_or(address.len());
        if let Some(at) = address[..authority_end].rfind('@') {
            result.push_str("[redacted]@");
            result.push_str(&address[at + 1..]);
        } else {
            result.push_str(address);
        }
        if address.len() != url.len() {
            result.push_str("?[redacted]");
        }
        remainder = &remainder[end..];
    }
    result.push_str(remainder);
    result
}

async fn read_bounded<R: AsyncRead + Unpin>(
    reader: R,
    max: usize,
) -> Result<Vec<u8>, ExecutionError> {
    let mut bytes = Vec::new();
    reader
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(io_error)?;
    if bytes.len() > max {
        bytes.truncate(PREVIEW_LIMIT);
        return Err(ExecutionError::OutputLimit(bytes));
    }
    Ok(bytes)
}

async fn read_stderr<R: AsyncRead + Unpin>(mut reader: R) -> Result<Vec<u8>, ExecutionError> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8 * 1024];
    loop {
        let count = reader.read(&mut buffer).await.map_err(io_error)?;
        if count == 0 {
            return Ok(bytes);
        }
        let remaining = STDERR_LIMIT.saturating_sub(bytes.len());
        bytes.extend_from_slice(&buffer[..count.min(remaining)]);
    }
}

fn io_error(error: std::io::Error) -> ExecutionError {
    ExecutionError::Failed(error.to_string())
}

pub(super) async fn execute(
    root: &Path,
    path_env: &OsStr,
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
    input: Option<&[u8]>,
    max: usize,
) -> Result<Output, ExecutionError> {
    execute_git(root, path_env, arguments, input, max, None).await
}

pub(super) async fn execute_with_index(
    root: &Path,
    path_env: &OsStr,
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
    input: Option<&[u8]>,
    max: usize,
    index: &Path,
) -> Result<Output, ExecutionError> {
    execute_git(root, path_env, arguments, input, max, Some(index)).await
}

async fn execute_git(
    root: &Path,
    path_env: &OsStr,
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
    input: Option<&[u8]>,
    max: usize,
    index: Option<&Path>,
) -> Result<Output, ExecutionError> {
    let mut command = git_command(root, path_env, arguments);
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    execute_command(command, input, max).await
}

pub(super) fn git_command(
    root: &Path,
    path_env: &OsStr,
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
) -> Command {
    let mut command = Command::new("git");
    command
        .arg("--no-pager")
        .arg("--literal-pathspecs")
        .args(arguments)
        .current_dir(root)
        .env("PATH", path_env)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_NAMESPACE")
        .env_remove("GIT_GLOB_PATHSPECS")
        .env_remove("GIT_NOGLOB_PATHSPECS")
        .env_remove("GIT_ICASE_PATHSPECS")
        .env_remove("GIT_TRACE")
        .env_remove("GIT_TRACE_CURL")
        .env_remove("GIT_CURL_VERBOSE")
        .env_remove("GIT_TRACE_PACKET")
        .env_remove("GIT_TRACE2")
        .env_remove("GIT_TRACE2_EVENT")
        .env_remove("GIT_TRACE2_PERF");
    command
}

pub(super) async fn execute_command(
    mut command: Command,
    input: Option<&[u8]>,
    max: usize,
) -> Result<Output, ExecutionError> {
    command
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(io_error)?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let mut stdin = child.stdin.take();
    let work = async {
        let write = async {
            if let (Some(mut stdin), Some(input)) = (stdin.take(), input) {
                if let Err(error) = stdin.write_all(input).await {
                    if error.kind() != std::io::ErrorKind::BrokenPipe {
                        return Err(io_error(error));
                    }
                }
            }
            Ok(())
        };
        let (stdout, stderr, _, status) = tokio::try_join!(
            read_bounded(stdout, max),
            read_stderr(stderr),
            write,
            async { child.wait().await.map_err(io_error) },
        )?;
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    };
    timeout(TIME_LIMIT, work).await.map_err(|_| {
        ExecutionError::Failed("Git timed out. If authentication or signing requires input, run the command in the project terminal.".into())
    })?
}

pub(super) async fn git(
    root: &Path,
    path_env: &OsStr,
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
) -> Result<Vec<u8>, String> {
    execute(root, path_env, arguments, None, OUTPUT_LIMIT)
        .await?
        .success()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_http_credentials_and_query_params() {
        assert_eq!(
            sanitize("fatal: could not read from 'https://user:secret@host/project?token=123'"),
            "fatal: could not read from 'https://[redacted]@host/project?[redacted]'"
        );
    }
}
