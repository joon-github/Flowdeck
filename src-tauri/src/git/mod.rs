mod advanced;
mod commit_message;
pub mod conflict;
mod diff;
mod executor;
mod history;
pub mod management;
mod operations;
pub mod pull_requests;
pub mod partial;
pub mod search;
pub mod review_renames;
mod status;

use executor::{OUTPUT_LIMIT, execute, git};
use serde::Serialize;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

pub use commit_message::{CommitSnapshot, commit_snapshot};
pub use diff::{DiffKind, GitDiff, diff};
pub use history::{Commit, HistoryFile, history, history_diff, history_files};
pub use operations::{GitOperation, OperationResult, operate};
pub use status::GitStatus;
pub use advanced::{InProgress, Resolution};
pub use operations::PullStrategy;

pub async fn init_workspace(root: &Path, path_env: &OsStr) -> Result<(), String> {
    if root.join(".git").exists() {
        return Ok(());
    }
    git(root, path_env, ["init", "--quiet"]).await?;
    tokio::fs::write(
        root.join("README.md"),
        "# 예약 작업 공간\n\n저장소 없이 예약한 Agent 작업의 결과물이 예약별 폴더에 저장됩니다.\n",
    )
    .await
    .map_err(|error| error.to_string())?;
    git(root, path_env, ["add", "README.md"]).await?;
    git(
        root,
        path_env,
        [
            "-c",
            "user.name=Flowdeck",
            "-c",
            "user.email=flowdeck@localhost",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "--no-verify",
            "-m",
            "예약 작업 공간을 만든다",
        ],
    )
    .await?;
    Ok(())
}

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
    let mut status = status::parse(&bytes, repository_id, revision)?;
    status.in_progress = Box::pin(advanced::in_progress(root, path_env)).await?;
    Ok(status)
}

pub async fn changed_files(
    root: &Path,
    path_env: &OsStr,
    base: Option<&str>,
) -> Result<Vec<String>, String> {
    let status = status(root, path_env, "", 0).await?;
    let mut paths: Vec<String> = [
        &status.staged,
        &status.unstaged,
        &status.conflicts,
        &status.untracked,
    ]
    .into_iter()
    .flatten()
    .map(|file| file.path.clone())
    .collect();
    let base = base.filter(|base| {
        (4..=64).contains(&base.len()) && base.bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    if let Some(base) = base.filter(|base| status.head.as_deref() != Some(*base)) {
        match git(root, path_env, ["diff", "--name-only", "-z", base, "HEAD"]).await {
            Ok(bytes) => paths.extend(
                bytes
                    .split(|byte| *byte == 0)
                    .filter(|path| !path.is_empty())
                    .map(|path| String::from_utf8_lossy(path).into_owned()),
            ),
            Err(error) => tracing::warn!(%error, "changed files base diff"),
        }
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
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

pub struct HandoffPatches {
    pub head: Option<String>,
    pub branch: Option<String>,
    pub staged_files: Vec<String>,
    pub unstaged_files: Vec<String>,
    pub untracked_files: Vec<String>,
    pub conflict_files: Vec<String>,
    pub staged: String,
    pub unstaged: String,
    pub truncated: bool,
}

pub async fn handoff_patches(root: &Path, path_env: &OsStr) -> Result<HandoffPatches, String> {
    let head = rev_parse_head(root, path_env).await;
    let before = porcelain(root, path_env).await?;
    let parsed = status::parse(&before, "handoff", 0)?;
    let mut truncated = false;
    let staged = bounded_diff(root, path_env, ["diff", "--cached", "--no-ext-diff"], &mut truncated).await?;
    let unstaged = bounded_diff(root, path_env, ["diff", "--no-ext-diff"], &mut truncated).await?;
    let after_head = rev_parse_head(root, path_env).await;
    let after = porcelain(root, path_env).await?;
    if head != after_head || before != after {
        return Err("인계를 준비하는 동안 Git 상태가 바뀌었습니다. 다시 시도하세요.".into());
    }
    Ok(HandoffPatches {
        head,
        branch: parsed.branch,
        staged_files: names(&parsed.staged),
        unstaged_files: names(&parsed.unstaged),
        untracked_files: names(&parsed.untracked),
        conflict_files: names(&parsed.conflicts),
        staged,
        unstaged,
        truncated,
    })
}

fn names(files: &[status::GitFile]) -> Vec<String> {
    files.iter().map(|file| file.path.clone()).collect()
}

async fn porcelain(root: &Path, path_env: &OsStr) -> Result<Vec<u8>, String> {
    git(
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
    .await
}

async fn rev_parse_head(root: &Path, path_env: &OsStr) -> Option<String> {
    let bytes = git(root, path_env, ["rev-parse", "HEAD"]).await.ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

async fn bounded_diff(
    root: &Path,
    path_env: &OsStr,
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
    truncated: &mut bool,
) -> Result<String, String> {
    const LIMIT: usize = 256 * 1024;
    match execute(root, path_env, arguments, None, LIMIT).await {
        Ok(output) => Ok(String::from_utf8_lossy(&output.success()?).into_owned()),
        Err(executor::ExecutionError::OutputLimit(bytes)) => {
            *truncated = true;
            Ok(format!(
                "{}\n\n[diff truncated]\n",
                String::from_utf8_lossy(&bytes)
            ))
        }
        Err(error) => Err(error.into()),
    }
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
