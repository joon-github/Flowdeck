mod diff;
mod executor;
mod history;
mod operations;
mod status;

use executor::{OUTPUT_LIMIT, execute, git};
use serde::Serialize;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

pub use diff::{DiffKind, GitDiff, diff};
pub use history::{Commit, HistoryFile, history, history_diff, history_files};
pub use operations::{GitOperation, OperationResult, operate};
pub use status::GitStatus;

pub async fn discover(
    path: &Path,
    path_env: &OsStr,
) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let path = tokio::fs::canonicalize(path)
        .await
        .map_err(|error| error.to_string())?;
    if !path.is_dir() {
        return Err("Select a Git working directory".into());
    }
    let root = rev_path(&path, path_env, "--show-toplevel").await?;
    let git_dir = rev_path(&root, path_env, "--git-dir").await?;
    let common_git_dir = rev_path(&root, path_env, "--git-common-dir").await?;
    Ok((root, git_dir, common_git_dir))
}

async fn rev_path(path: &Path, path_env: &OsStr, kind: &str) -> Result<PathBuf, String> {
    let value = git(
        path,
        path_env,
        ["rev-parse", "--path-format=absolute", kind],
    )
    .await?;
    let mut value =
        String::from_utf8(value).map_err(|_| "Git returned a non-UTF-8 directory path")?;
    if value.ends_with('\n') {
        value.pop();
        if cfg!(windows) && value.ends_with('\r') {
            value.pop();
        }
    }
    tokio::fs::canonicalize(value)
        .await
        .map_err(|error| error.to_string())
}

pub async fn status(
    root: &Path,
    path_env: &OsStr,
    repository_id: &str,
    revision: u64,
) -> Result<GitStatus, String> {
    let bytes = git(
        root,
        path_env,
        [
            "-c",
            "status.renames=true",
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=all",
            "-z",
        ],
    )
    .await?;
    status::parse(&bytes, repository_id, revision)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Branch {
    pub name: String,
    pub current: bool,
    pub remote: bool,
}

pub async fn branches(root: &Path, path_env: &OsStr) -> Result<Vec<Branch>, String> {
    let raw = git(
        root,
        path_env,
        [
            "for-each-ref",
            "--format=%(refname)%00%(HEAD)%00%(symref)",
            "refs/heads/",
            "refs/remotes/",
        ],
    )
    .await?;
    let refs = std::str::from_utf8(&raw).map_err(|_| "Git returned a non-UTF-8 branch name")?;
    Ok(refs
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\0');
            let full_ref = fields.next()?;
            let current = fields.next()? == "*";
            if !fields.next()?.is_empty() {
                return None;
            }
            let remote = full_ref.starts_with("refs/remotes/");
            let name = full_ref.strip_prefix(if remote {
                "refs/remotes/"
            } else {
                "refs/heads/"
            })?;
            Some(Branch {
                name: name.into(),
                current,
                remote,
            })
        })
        .collect())
}

pub async fn remotes(root: &Path, path_env: &OsStr) -> Result<Vec<String>, String> {
    let bytes = git(root, path_env, ["remote"]).await?;
    let text = String::from_utf8(bytes).map_err(|_| "Git returned a non-UTF-8 remote name")?;
    Ok(text
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

pub async fn check_ignored(
    root: &Path,
    path_env: &OsStr,
    paths: &[PathBuf],
) -> Result<bool, String> {
    if paths.is_empty() {
        return Ok(false);
    }
    let mut input = Vec::new();
    for path in paths {
        let path = path.strip_prefix(root).unwrap_or(path);
        let Some(path) = path.to_str() else {
            return Ok(false);
        };
        if validate_path(path).is_err() {
            return Ok(false);
        }
        input.extend_from_slice(b"./");
        input.extend_from_slice(path.as_bytes());
        input.push(0);
    }
    let output = execute(
        root,
        path_env,
        ["--no-literal-pathspecs", "check-ignore", "-z", "--stdin"],
        Some(&input),
        OUTPUT_LIMIT,
    )
    .await?;
    if output.status.code() == Some(1) {
        return Ok(false);
    }
    let stdout = output.success()?;
    Ok(stdout.iter().filter(|byte| **byte == 0).count() == paths.len())
}

pub(super) fn validate_path(path: &str) -> Result<(), String> {
    let path = Path::new(path);
    if path.as_os_str().is_empty() || path.as_os_str().as_encoded_bytes().contains(&0)
        || path.components().any(|part| !matches!(part, Component::Normal(name) if !name.eq_ignore_ascii_case(OsStr::new(".git")))) {
        return Err("Expected a file path within the project".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
