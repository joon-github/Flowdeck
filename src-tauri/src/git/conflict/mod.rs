use super::validate_path;
use serde::{Deserialize, Serialize};
use std::{ffi::OsStr, path::Path};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictData {
    pub base: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
    pub current: Option<String>,
    pub snapshot: String,
    pub editable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker_size: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ConflictResolution {
    Ours,
    Theirs,
    Delete,
    Manual { content: String },
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod index;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod resolution;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod worktree;

pub async fn inspect(root: &Path, path_env: &OsStr, path: &str) -> Result<ConflictData, String> {
    validate_path(path)?;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        resolution::inspect(root, path_env, path).await
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (root, path_env);
        Err("Resolve merge conflicts on this platform in the project terminal.".into())
    }
}

pub async fn resolve(
    root: &Path,
    path_env: &OsStr,
    path: &str,
    snapshot: &str,
    resolution: ConflictResolution,
) -> Result<(), String> {
    validate_path(path)?;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        resolution::resolve(root, path_env, path, snapshot, resolution).await
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (root, path_env, snapshot, resolution);
        Err("Resolve merge conflicts on this platform in the project terminal.".into())
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests;
