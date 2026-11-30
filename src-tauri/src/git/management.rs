use super::executor::{OUTPUT_LIMIT, execute, git};
use super::rev_path;
use std::io::ErrorKind;
use std::path::Component;

mod stash_reflog;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StashEntry {
    pub selector: String,
    pub hash: String,
    pub message: String,
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum StashAction {
    Create {
        message: Option<String>,
        include_untracked: bool,
    },
    Apply {
        selector: String,
        hash: String,
        restore_index: bool,
    },
    Pop {
        selector: String,
        hash: String,
        restore_index: bool,
    },
    Drop {
        selector: String,
        hash: String,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeEntry {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub main: bool,
    pub current: bool,
    pub locked: bool,
    pub prunable: bool,
    pub dirty: Option<bool>,
}

pub async fn stash_list(root: &Path, path_env: &OsStr) -> Result<Vec<StashEntry>, String> {
    let output = git(
        root,
        path_env,
        [
            "-c",
            "log.showSignature=false",
            "stash",
            "list",
            "--no-color",
            "--format=%gd%x00%H%x00%gs",
            "-z",
        ],
    )
    .await?;
    output
        .strip_suffix(b"\0")
        .unwrap_or(&output)
        .split(|byte| *byte == 0)
        .collect::<Vec<_>>()
        .chunks(3)
        .filter(|record| *record != [b""])
        .map(|record| {
            let [selector, hash, message] = record else {
                return Err("Git returned an invalid stash entry".into());
            };
            Ok(StashEntry {
                selector: String::from_utf8_lossy(selector).into_owned(),
                hash: String::from_utf8_lossy(hash).into_owned(),
                message: String::from_utf8_lossy(message).into_owned(),
            })
        })
        .collect()
}

pub async fn stash_change(
    root: &Path,
    path_env: &OsStr,
    action: StashAction,
) -> Result<(), String> {
    match action {
        StashAction::Create {
            message,
            include_untracked,
        } => {
            // The shared Git runner enables --literal-pathspecs. Stash then
            // records untracked files but leaves them in the worktree, because
            // its cleanup pathspec no longer matches. Negate that option here.
            let mut args = vec!["--no-literal-pathspecs", "stash", "push"];
            if include_untracked {
                args.push("--include-untracked");
            }
            if let Some(message) = message
                .as_deref()
                .filter(|message| !message.trim().is_empty())
            {
                args.extend(["--message", message]);
            }
            git(root, path_env, args).await?;
            Ok(())
        }
        StashAction::Apply {
            selector,
            hash,
            restore_index,
        } => {
            validate_stash(root, path_env, &selector, &hash).await?;
            apply_stash(root, path_env, &hash, restore_index).await
        }
        StashAction::Pop {
            selector,
            hash,
            restore_index,
        } => {
            let common_dir = stash_reflog::files_location(root, path_env).await?;
            validate_stash(root, path_env, &selector, &hash).await?;
            apply_stash(root, path_env, &hash, restore_index).await?;
            stash_reflog::drop(common_dir, selector, hash)
                .await
                .map_err(|error| format!("Stash applied. Its entry was not removed. {error}"))
        }
        StashAction::Drop { selector, hash } => {
            let common_dir = stash_reflog::files_location(root, path_env).await?;
            stash_reflog::drop(common_dir, selector, hash).await
        }
    }
}

const STALE_STASH: &str = "The stash list changed. Refresh it and select the stash again.";

async fn validate_stash(
    root: &Path,
    path_env: &OsStr,
    selector: &str,
    hash: &str,
) -> Result<(), String> {
    if stash_list(root, path_env)
        .await?
        .iter()
        .any(|entry| entry.selector == selector && entry.hash == hash)
    {
        return Ok(());
    }
    Err(STALE_STASH.into())
}

async fn apply_stash(
    root: &Path,
    path_env: &OsStr,
    hash: &str,
    restore_index: bool,
) -> Result<(), String> {
    let mut args = vec!["stash", "apply"];
    if restore_index {
        args.push("--index");
    }
    args.extend(["--", hash]);
    git(root, path_env, args).await?;
    Ok(())
}

async fn listed_worktrees(root: &Path, path_env: &OsStr) -> Result<Vec<WorktreeEntry>, String> {
    let output = git(root, path_env, ["worktree", "list", "--porcelain", "-z"]).await?;
    let output =
        std::str::from_utf8(&output).map_err(|_| "Git returned a non-UTF-8 worktree path")?;
    let mut entries = Vec::new();

    for record in output.split("\0\0").filter(|record| !record.is_empty()) {
        let mut fields = record.split('\0');
        let path = fields
            .next()
            .and_then(|field| field.strip_prefix("worktree "))
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or("Git returned an invalid worktree path")?;
        let mut entry = WorktreeEntry {
            current: tokio::fs::canonicalize(&path)
                .await
                .is_ok_and(|path| path == root),
            path,
            branch: None,
            main: entries.is_empty(),
            locked: false,
            prunable: false,
            dirty: None,
        };

        for field in fields {
            if let Some(branch) = field.strip_prefix("branch refs/heads/") {
                entry.branch = Some(branch.into());
            } else if field == "locked" || field.starts_with("locked ") {
                entry.locked = true;
            } else if field == "prunable" || field.starts_with("prunable ") {
                entry.prunable = true;
            }
        }
        entries.push(entry);
    }

    Ok(entries)
}

async fn is_dirty(target: &Path, path_env: &OsStr, common_dir: &Path) -> Result<bool, String> {
    let target = tokio::fs::canonicalize(target)
        .await
        .map_err(|error| error.to_string())?;
    if rev_path(&target, path_env, "--show-toplevel").await? != target
        || rev_path(&target, path_env, "--git-common-dir").await? != common_dir
    {
        return Err("The listed directory no longer contains this Git worktree".into());
    }
    let output = git(
        &target,
        path_env,
        [
            "status",
            "--porcelain=v2",
            "--untracked-files=normal",
            "--ignored=matching",
            "--ignore-submodules=none",
            "-z",
        ],
    )
    .await?;
    Ok(!output.is_empty())
}

pub async fn worktree_directory(
    root: &Path,
    path_env: &OsStr,
    requested: &Path,
) -> Result<PathBuf, String> {
    if !requested.is_absolute() {
        return Err("Select a listed worktree folder".into());
    }
    let target = tokio::fs::canonicalize(requested)
        .await
        .map_err(|_| "The worktree folder is missing".to_string())?;
    if !target.is_dir() {
        return Err("The worktree folder is missing".into());
    }
    if target == root {
        return Ok(target);
    }
    let entries = listed_worktrees(root, path_env).await?;
    for entry in entries {
        if entry.prunable {
            continue;
        }
        let listed = tokio::fs::canonicalize(&entry.path).await.ok();
        if listed.as_deref() == Some(target.as_path()) {
            return Ok(target);
        }
    }
    Err("Select a listed worktree folder".into())
}

pub async fn worktree_list(root: &Path, path_env: &OsStr) -> Result<Vec<WorktreeEntry>, String> {
    let common_dir = rev_path(root, path_env, "--git-common-dir").await?;
    let mut entries = listed_worktrees(root, path_env).await?;
    for entry in &mut entries {
        if !entry.prunable {
            entry.dirty = is_dirty(&entry.path, path_env, &common_dir).await.ok();
        }
    }
    Ok(entries)
}

pub async fn worktree_create(
    root: &Path,
    path_env: &OsStr,
    parent: &Path,
    folder: &str,
    branch: Option<&str>,
    create_branch: bool,
) -> Result<PathBuf, String> {
    let mut components = Path::new(folder).components();
    if !matches!(components.next(), Some(Component::Normal(name)) if name == folder && !name.eq_ignore_ascii_case(OsStr::new(".git")))
        || components.next().is_some()
        || folder.contains('\0')
    {
        return Err("Enter a single folder name".into());
    }

    let parent = tokio::fs::canonicalize(parent)
        .await
        .map_err(|error| error.to_string())?;
    if !parent.is_dir() {
        return Err("Select a parent directory".into());
    }
    let common_dir = rev_path(root, path_env, "--git-common-dir").await?;
    if parent.starts_with(common_dir) {
        return Err("Choose a parent directory outside Git metadata".into());
    }
    let path = parent.join(folder);
    match tokio::fs::symlink_metadata(&path).await {
        Ok(_) => return Err("That worktree folder already exists".into()),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }

    let mut args = vec![
        OsStr::new("worktree"),
        OsStr::new("add"),
        OsStr::new("--no-guess-remote"),
    ];
    match branch {
        Some(branch) => {
            let normalized = git(root, path_env, ["check-ref-format", "--branch", branch]).await?;
            if branch.starts_with('-')
                || normalized.strip_suffix(b"\n").unwrap_or(&normalized) != branch.as_bytes()
            {
                return Err("Enter a valid local branch name".into());
            }
            if create_branch {
                args.extend([
                    OsStr::new("-b"),
                    OsStr::new(branch),
                    OsStr::new("--"),
                    path.as_os_str(),
                    OsStr::new("HEAD"),
                ]);
            } else {
                let local = format!("refs/heads/{branch}");
                git(root, path_env, ["show-ref", "--verify", "--", &local]).await?;
                args.extend([OsStr::new("--"), path.as_os_str(), OsStr::new(branch)]);
            }
        }
        None if create_branch => return Err("Enter a name for the new branch".into()),
        None => args.extend([
            OsStr::new("--detach"),
            OsStr::new("--"),
            path.as_os_str(),
            OsStr::new("HEAD"),
        ]),
    }
    git(root, path_env, args).await?;
    Ok(path)
}

pub async fn worktree_copy_uncommitted(source: &Path, destination: &Path, path_env: &OsStr) -> Result<Vec<String>, String> {
    let conflicts = git(source, path_env, ["diff", "--name-only", "--diff-filter=U"]).await?;
    if !String::from_utf8_lossy(&conflicts).trim().is_empty() {
        return Err("충돌 중인 변경은 새 worktree로 복제하지 않습니다. 원본은 변경하지 않았습니다.".into());
    }
    let directory = std::env::temp_dir().join(format!("gitworkspace-fork-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let staged = directory.join("staged.diff");
    let unstaged = directory.join("unstaged.diff");
    let result = copy_diffs(source, destination, path_env, &staged, &unstaged).await;
    let _ = std::fs::remove_dir_all(&directory);
    result
}

async fn copy_diffs(source: &Path, destination: &Path, path_env: &OsStr, staged: &Path, unstaged: &Path) -> Result<Vec<String>, String> {
    git(source, path_env, [OsStr::new("diff"), OsStr::new("--cached"), OsStr::new("--binary"), OsStr::new("--output"), staged.as_os_str()]).await?;
    git(source, path_env, [OsStr::new("diff"), OsStr::new("--binary"), OsStr::new("--output"), unstaged.as_os_str()]).await?;
    if std::fs::metadata(staged).map(|data| data.len()).unwrap_or(0) > 0 {
        git(destination, path_env, [OsStr::new("apply"), OsStr::new("--index"), OsStr::new("--binary"), OsStr::new("--"), staged.as_os_str()]).await?;
    }
    if std::fs::metadata(unstaged).map(|data| data.len()).unwrap_or(0) > 0 {
        git(destination, path_env, [OsStr::new("apply"), OsStr::new("--binary"), OsStr::new("--"), unstaged.as_os_str()]).await?;
    }
    let listed = git(source, path_env, ["ls-files", "--others", "--exclude-standard", "-z"]).await?;
    let mut warnings = Vec::new();
    for path in listed.split(|byte| *byte == 0).filter(|path| !path.is_empty()) {
        let relative = Path::new(std::str::from_utf8(path).map_err(|_| "파일 경로가 UTF-8이 아닙니다.".to_string())?);
        if relative.is_absolute() || relative.components().any(|component| matches!(component, Component::ParentDir)) {
            warnings.push(format!("경로를 건너뛰었습니다. {}", relative.display()));
            continue;
        }
        let name = relative.file_name().and_then(|name| name.to_str()).unwrap_or("");
        if name == ".env" || name.starts_with(".env.") || name == "credentials.json" || name == "id_rsa" || name == "id_rsa.pub" {
            warnings.push(format!("민감해 보이는 추적되지 않은 파일은 복사하지 않았습니다. {name}"));
            continue;
        }
        let from = source.join(relative);
        let metadata = std::fs::symlink_metadata(&from).map_err(|error| error.to_string())?;
        if metadata.file_type().is_symlink() {
            warnings.push(format!("심볼릭 링크는 복사하지 않았습니다. {}", relative.display()));
            continue;
        }
        if !metadata.is_file() { continue; }
        if metadata.len() > 2 * 1024 * 1024 {
            warnings.push(format!("큰 파일은 복사하지 않았습니다. {}", relative.display()));
            continue;
        }
        let to = destination.join(relative);
        if let Some(parent) = to.parent() { std::fs::create_dir_all(parent).map_err(|error| error.to_string())?; }
        std::fs::copy(&from, &to).map_err(|error| error.to_string())?;
    }
    Ok(warnings)
}

pub async fn worktree_remove(root: &Path, path_env: &OsStr, target: &Path) -> Result<(), String> {
    if !target.is_absolute() {
        return Err("Select a listed linked worktree".into());
    }
    let entries = listed_worktrees(root, path_env).await?;
    let entry = entries
        .iter()
        .find(|entry| entry.path == target)
        .ok_or("Select a listed linked worktree")?;
    if entry.main || entry.current || entry.locked || entry.prunable {
        return Err("This worktree is unavailable for removal".into());
    }
    let common_dir = rev_path(root, path_env, "--git-common-dir").await?;
    if is_dirty(target, path_env, &common_dir).await? {
        return Err("The worktree contains local files or changes".into());
    }
    git(
        root,
        path_env,
        [
            OsStr::new("worktree"),
            OsStr::new("remove"),
            OsStr::new("--"),
            target.as_os_str(),
        ],
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
