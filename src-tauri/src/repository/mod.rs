pub mod files;

use crate::git::{self, GitStatus};
use notify::RecommendedWatcher;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    path::{Component, Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Repository {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub root_path: PathBuf,
    pub git_dir: PathBuf,
    pub common_git_dir: PathBuf,
    pub created_at: u64,
    pub last_opened_at: u64,
}

pub struct RegisteredRepository {
    pub metadata: Mutex<Repository>,
    pub watcher: Mutex<Option<RecommendedWatcher>>,
    pub status: tokio::sync::Mutex<Option<GitStatus>>,
    pub operation: tokio::sync::Mutex<()>,
}

impl RegisteredRepository {
    pub fn new(metadata: Repository) -> Self {
        Self {
            metadata: Mutex::new(metadata),
            watcher: Mutex::new(None),
            status: tokio::sync::Mutex::new(None),
            operation: tokio::sync::Mutex::new(()),
        }
    }

    pub fn snapshot(&self) -> Repository {
        self.metadata.lock().unwrap().clone()
    }
}

pub fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub async fn discover(path: &Path, env: &OsStr) -> Result<Repository, String> {
    let (root_path, git_dir, common_git_dir) = git::discover(path, env).await?;
    let now = timestamp();
    let name = root_path
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("Repository")
        .to_owned();
    Ok(Repository {
        id: Uuid::new_v4().to_string(),
        name,
        path: root_path.clone(),
        root_path,
        git_dir,
        common_git_dir,
        created_at: now,
        last_opened_at: now,
    })
}

pub fn file_for_open(root: &Path, file: &str) -> Result<PathBuf, String> {
    let relative = Path::new(file);
    if file.is_empty()
        || relative.components().any(|component| match component {
            Component::Normal(name) => name.eq_ignore_ascii_case(".git"),
            _ => true,
        })
    {
        return Err("올바른 저장소 파일 경로가 아닙니다.".into());
    }
    let target = root.join(relative);
    let canonical = target.canonicalize().map_err(|e| e.to_string())?;
    let resolved = canonical
        .strip_prefix(root)
        .map_err(|_| "저장소 밖의 파일을 열 수 없습니다.")?;
    if resolved.components().any(|component| {
        matches!(component, Component::Normal(name) if name.eq_ignore_ascii_case(".git"))
    }) {
        return Err("Git 내부 파일을 열 수 없습니다.".into());
    }
    Ok(target)
}
