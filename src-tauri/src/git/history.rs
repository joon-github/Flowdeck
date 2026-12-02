use super::diff::{GitDiff, PATCH_LIMIT, blob, decode};
use super::executor::{ExecutionError, execute, git};
use super::validate_path;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::Path;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Commit {
    pub hash: String,
    pub author: String,
    pub date: String,
    pub message: String,
    pub refs: Vec<String>,
    pub parents: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryFile {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_path: Option<String>,
    pub status: char,
}

pub async fn history(
    root: &Path,
    path_env: &OsStr,
    limit: usize,
    graph: bool,
) -> Result<Vec<Commit>, String> {
    let unborn = super::status(root, path_env, "", 0).await?.is_unborn;
    if unborn && !graph {
        return Ok(Vec::new());
    }
    let count = limit.clamp(1, 200).to_string();
    let mut arguments = vec![
        "log",
        "-n",
        &count,
        "-z",
        "--decorate=short",
        "--no-show-signature",
        "--no-notes",
        "--no-color",
        "--format=%H%x00%an%x00%aI%x00%s%x00%D%x00%P",
    ];
    if graph {
        arguments.extend(["--topo-order", "--branches", "--remotes", "--tags"]);
    }
    if !unborn {
        arguments.push("HEAD");
    }
    arguments.push("--");
    let bytes = git(root, path_env, arguments).await?;
    parse_commits(&bytes)
}

pub(super) fn parse_commits(bytes: &[u8]) -> Result<Vec<Commit>, String> {
    let text = String::from_utf8_lossy(bytes);
    let mut fields = text.split('\0');
    let mut commits = Vec::new();
    while let Some(hash) = fields.next().filter(|hash| !hash.is_empty()) {
        let author = fields.next().ok_or("Missing commit author")?;
        let date = fields.next().ok_or("Missing commit date")?;
        let message = fields.next().ok_or("Missing commit message")?;
        let refs = fields.next().ok_or("Missing commit refs")?;
        let parents = fields.next().ok_or("Missing commit parents")?;
        commits.push(Commit {
            hash: hash.into(),
            author: author.into(),
            date: date.into(),
            message: message.into(),
            parents: parents
                .split_ascii_whitespace()
                .map(str::to_owned)
                .collect(),
            refs: refs
                .split(", ")
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .collect(),
        });
    }
    Ok(commits)
}

async fn compare_args(root: &Path, path_env: &OsStr, hash: &str) -> Result<Vec<String>, String> {
    if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Expected a full Git commit hash".into());
    }
    let bytes = git(
        root,
        path_env,
        ["rev-list", "--parents", "-n", "1", hash, "--"],
    )
    .await?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "Git returned an invalid commit hash")?;
    let parts = text.split_ascii_whitespace().take(2).collect::<Vec<_>>();
    match parts.as_slice() {
        [_, parent] => Ok(vec!["diff".into(), (*parent).into(), hash.into()]),
        [_] => Ok(vec![
            "diff-tree".into(),
            "--root".into(),
            "--no-commit-id".into(),
            "-r".into(),
            hash.into(),
        ]),
        _ => Err("Commit could not be read".into()),
    }
}

pub async fn history_files(
    root: &Path,
    path_env: &OsStr,
    hash: &str,
) -> Result<Vec<HistoryFile>, String> {
    let mut args = compare_args(root, path_env, hash).await?;
    args.extend(["--name-status", "-z", "--find-renames", "--"].map(str::to_owned));
    let bytes = git(root, path_env, args).await?;
    parse_files(&bytes)
}

pub(super) fn parse_files(bytes: &[u8]) -> Result<Vec<HistoryFile>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Git returned a non-UTF-8 commit path")?;
    let mut fields = text.split('\0');
    let mut files = Vec::new();
    while let Some(status) = fields.next().and_then(|status| status.chars().next()) {
        let path = fields.next().ok_or("Missing history path")?;
        let (path, original_path) = if matches!(status, 'C' | 'R') {
            (
                fields.next().ok_or("Missing rename destination")?,
                Some(path.into()),
            )
        } else {
            (path, None)
        };
        files.push(HistoryFile {
            path: path.into(),
            original_path,
            status,
        });
    }
    Ok(files)
}

async fn compute_history_diff(
    root: &Path,
    path_env: &OsStr,
    hash: &str,
    path: &str,
    original_path: Option<&str>,
) -> Result<GitDiff, ExecutionError> {
    let mut args = compare_args(root, path_env, hash)
        .await
        .map_err(ExecutionError::Failed)?;
    let parent = (args[0] == "diff").then(|| args[1].clone());
    args.extend(
        [
            "-p",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--",
            path,
        ]
        .map(str::to_owned),
    );
    if let Some(original) = original_path {
        args.push(original.into());
    }
    let patch = execute(root, path_env, args, None, PATCH_LIMIT)
        .await?
        .success()
        .map_err(ExecutionError::Failed)?;
    let Some(patch) = decode(patch) else {
        return Ok(GitDiff::binary(String::new()));
    };
    let headers = patch
        .lines()
        .take_while(|line| !line.starts_with("@@"))
        .collect::<Vec<_>>();
    if headers
        .iter()
        .any(|line| line.starts_with("Binary files ") && line.ends_with(" differ"))
    {
        return Ok(GitDiff::binary(patch));
    }
    if headers.iter().any(|line| {
        line.starts_with("Submodule ") || (line.starts_with("index ") && line.ends_with(" 160000"))
    }) {
        return Ok(GitDiff {
            patch,
            ..GitDiff::default()
        });
    }

    let before = async {
        match parent {
            Some(parent) if !headers.iter().any(|line| line.starts_with("new file mode")) => {
                blob(
                    root,
                    path_env,
                    format!("{parent}:{}", original_path.unwrap_or(path)),
                )
                .await
            }
            _ => Ok(Vec::new()),
        }
    };
    let after = async {
        if headers
            .iter()
            .any(|line| line.starts_with("deleted file mode"))
        {
            Ok(Vec::new())
        } else {
            blob(root, path_env, format!("{hash}:{path}")).await
        }
    };
    let (before, after) = match tokio::try_join!(before, after) {
        Ok(pair) => pair,
        Err(ExecutionError::OutputLimit(_)) => {
            return Ok(GitDiff {
                patch,
                too_large: true,
                ..GitDiff::default()
            });
        }
        Err(error) => return Err(error),
    };
    let (Some(before), Some(after)) = (decode(before), decode(after)) else {
        return Ok(GitDiff::binary(patch));
    };
    Ok(GitDiff {
        patch,
        before,
        after,
        ..GitDiff::default()
    })
}

pub async fn history_diff(
    root: &Path,
    path_env: &OsStr,
    hash: &str,
    path: &str,
    original_path: Option<&str>,
) -> Result<GitDiff, String> {
    validate_path(path)?;
    if let Some(original) = original_path {
        validate_path(original)?;
    }
    match compute_history_diff(root, path_env, hash, path, original_path).await {
        Ok(diff) => Ok(diff),
        Err(ExecutionError::OutputLimit(prefix)) => Ok(GitDiff::large(prefix)),
        Err(error) => Err(error.into()),
    }
}
