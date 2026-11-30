use std::ffi::OsStr;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

const OUTPUT_LIMIT: usize = 256 * 1024;

pub struct ProcessOutput {
    pub stdout: String,
    pub stderr: String,
    pub code: Option<i32>,
    pub last_message: Option<String>,
}

pub async fn run(
    program: &OsStr,
    args: &[String],
    cwd: &Path,
    path_env: &OsStr,
    stdin: &str,
    last_message: Option<&Path>,
    timeout: Duration,
    cancel: &AtomicBool,
    pid: &AtomicI32,
) -> Result<ProcessOutput, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("PATH", path_env)
        .env("NO_COLOR", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR");
    #[cfg(unix)]
    {
        unsafe {
            command.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    if let Some(id) = child.id() {
        pid.store(id as i32, Ordering::Release);
    }
    if let Some(mut pipe) = child.stdin.take() {
        let _ = pipe.write_all(stdin.as_bytes()).await;
        let _ = pipe.shutdown().await;
    }
    let stdout_task = tokio::spawn(read_capped(child.stdout.take()));
    let stderr_task = tokio::spawn(read_capped(child.stderr.take()));
    let finished = tokio::select! {
        _ = wait_cancel(cancel) => Err("cancelled".to_string()),
        _ = tokio::time::sleep(timeout) => Err("timeout".to_string()),
        status = child.wait() => status.map(|status| status.code()).map_err(|error| error.to_string()),
    };
    if finished.is_err() {
        stop(pid.load(Ordering::Acquire));
        let _ = child.start_kill();
    }
    pid.store(0, Ordering::Release);
    let stdout = tokio::time::timeout(Duration::from_secs(2), stdout_task).await.unwrap_or(Ok(Vec::new())).unwrap_or_default();
    let stderr = tokio::time::timeout(Duration::from_secs(2), stderr_task).await.unwrap_or(Ok(Vec::new())).unwrap_or_default();
    let code = finished?;
    let last_message = match last_message {
        Some(path) => tokio::fs::read_to_string(path).await.ok(),
        None => None,
    };
    Ok(ProcessOutput {
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        code,
        last_message,
    })
}

async fn read_capped(pipe: Option<impl AsyncReadExt + Unpin>) -> Vec<u8> {
    let Some(mut pipe) = pipe else { return Vec::new() };
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        match pipe.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                let room = OUTPUT_LIMIT.saturating_sub(bytes.len());
                bytes.extend_from_slice(&buffer[..count.min(room)]);
                if bytes.len() >= OUTPUT_LIMIT { break; }
            }
        }
    }
    bytes
}

async fn wait_cancel(cancel: &AtomicBool) {
    while !cancel.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub fn stop(pid: i32) {
    if pid <= 0 { return; }
    #[cfg(unix)]
    unsafe {
        libc::killpg(pid, libc::SIGKILL);
    }
}

pub fn temp_dir() -> Result<std::path::PathBuf, String> {
    let path = std::env::temp_dir().join(format!("gitworkspace-ai-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).ok();
    }
    Ok(path)
}

pub struct Cancel {
    pub flag: Arc<AtomicBool>,
    pub pid: Arc<AtomicI32>,
}
