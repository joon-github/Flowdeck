use crate::{
    git::{self, GitStatus},
    lsp::LanguageServers,
    repository::RegisteredRepository,
    terminal::TerminalManager,
};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex as SyncMutex, OnceLock, RwLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
};
use tauri::{AppHandle, Emitter};
use tokio::sync::{Mutex, Semaphore};

pub struct Workspace {
    pub repositories: RwLock<HashMap<String, Arc<RegisteredRepository>>>,
    pub active: RwLock<Option<String>>,
    pub registration: Mutex<()>,
    pub terminals: TerminalManager,
    pub language_servers: LanguageServers,
    fallback_path: OsString,
    login_path: Arc<OnceLock<OsString>>,
    shared_operations: SyncMutex<HashMap<PathBuf, Weak<Mutex<()>>>>,
    status_limit: Semaphore,
    next_revision: AtomicU64,
}

impl Workspace {
    pub fn new() -> Self {
        let fallback_path = fallback_path();
        let login_path = Arc::new(OnceLock::new());
        #[cfg(target_os = "macos")]
        {
            let path = Arc::clone(&login_path);
            let fallback = fallback_path.clone();
            let _ = std::thread::Builder::new()
                .name("login-shell-path".into())
                .spawn(move || {
                    let _ = path.set(shell_path(fallback));
                });
        }
        Self {
            fallback_path,
            login_path,
            terminals: TerminalManager::default(),
            language_servers: LanguageServers::default(),
            repositories: RwLock::default(),
            active: RwLock::default(),
            registration: Mutex::new(()),
            shared_operations: SyncMutex::default(),
            status_limit: Semaphore::new(3),
            next_revision: AtomicU64::new(1),
        }
    }

    pub fn path_env(&self) -> &OsStr {
        self.login_path.get().unwrap_or(&self.fallback_path)
    }

    pub fn repository(&self, id: &str) -> Result<Arc<RegisteredRepository>, String> {
        self.repositories
            .read()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| "프로젝트를 찾을 수 없습니다.".into())
    }

    pub fn shared_operation(&self, git_dir: &Path) -> Arc<Mutex<()>> {
        let mut operations = self.shared_operations.lock().unwrap();
        operations.retain(|_, lock| lock.strong_count() != 0);
        if let Some(lock) = operations.get(git_dir).and_then(Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        operations.insert(git_dir.to_owned(), Arc::downgrade(&lock));
        lock
    }

    pub async fn refresh(
        &self,
        repository: &RegisteredRepository,
        app: &AppHandle,
    ) -> Result<GitStatus, String> {
        let requested_at = self.next_revision.load(Ordering::Acquire);
        let mut cache = repository.status.lock().await;
        if let Some(status) = cache
            .as_ref()
            .filter(|status| status.revision >= requested_at)
        {
            return Ok(status.clone());
        }
        let metadata = repository.snapshot();
        let _permit = self
            .status_limit
            .acquire()
            .await
            .map_err(|e| e.to_string())?;
        let status = git::status(
            &metadata.root_path,
            self.path_env(),
            &metadata.id,
            self.next_revision.fetch_add(1, Ordering::AcqRel),
        )
        .await?;
        *cache = Some(status.clone());
        let _ = app.emit("git:status-changed", &status);
        Ok(status)
    }
}

fn fallback_path() -> OsString {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    #[cfg(target_os = "macos")]
    let inherited = merge_paths(
        &inherited,
        OsStr::new("/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"),
    );
    with_cli_dirs(&inherited, std::env::var_os("HOME").map(PathBuf::from).as_deref())
}

/// Where Agent CLI installers put their commands. They come after the user's own PATH, so a CLI
/// installed but missing from the shell profile, or installed while Flowdeck runs, is still found.
pub(crate) fn cli_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = [
        ".local/bin",
        ".claude/local",
        ".npm-global/bin",
        ".bun/bin",
        ".volta/bin",
        ".cargo/bin",
        "Library/pnpm",
        ".local/share/pnpm",
    ]
    .iter()
    .map(|dir| home.join(dir))
    .collect();
    // Global npm packages live with the Node version; the newest one is the likely default.
    let newest = std::fs::read_dir(home.join(".nvm/versions/node"))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let version: Vec<u32> = name.strip_prefix('v')?.split('.').map(str::parse).collect::<Result<_, _>>().ok()?;
            Some((version, name))
        })
        .max();
    if let Some((_, name)) = newest {
        dirs.push(home.join(".nvm/versions/node").join(name).join("bin"));
    }
    dirs
}

fn with_cli_dirs(path: &OsStr, home: Option<&Path>) -> OsString {
    let Some(home) = home.filter(|home| home.is_absolute()) else {
        return path.to_owned();
    };
    let mut paths: Vec<PathBuf> = std::env::split_paths(path).collect();
    for dir in cli_dirs(home) {
        if !paths.contains(&dir) {
            paths.push(dir);
        }
    }
    std::env::join_paths(paths).unwrap_or_else(|_| path.to_owned())
}

#[cfg(target_os = "macos")]
fn merge_paths(preferred: &OsStr, fallback: &OsStr) -> OsString {
    let mut paths = Vec::new();
    for path in std::env::split_paths(preferred).chain(std::env::split_paths(fallback)) {
        if path.is_absolute() && !paths.contains(&path) {
            paths.push(path);
        }
    }
    std::env::join_paths(paths).unwrap_or_else(|_| fallback.to_owned())
}

#[cfg(target_os = "macos")]
fn shell_path(fallback: OsString) -> OsString {
    use std::process::{Command, Stdio};

    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into());
    let output = (|| {
        let mut child = Command::new(shell)
            .args(["-ilc", "printf '\n__GITWORKSPACE_PATH__%s\n' \"$PATH\""])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(900);
        loop {
            if child.try_wait().ok()?.is_some() {
                return child.wait_with_output().ok();
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    })();
    let login = output
        .and_then(|output| {
            String::from_utf8(output.stdout)
                .ok()?
                .lines()
                .rev()
                .find_map(|line| {
                    line.strip_prefix("__GITWORKSPACE_PATH__")
                        .map(OsString::from)
                })
        })
        .unwrap_or_default();
    merge_paths(&login, &fallback)
}

#[cfg(test)]
mod tests;
