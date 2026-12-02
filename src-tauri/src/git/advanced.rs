use super::executor::{OUTPUT_LIMIT, execute, git};
use super::operations::{configured_upstream, current_branch, named_remote, validate_branch};
use super::status;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::Path;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InProgress {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Resolution {
    Continue,
    Skip,
    Abort,
}

const PROTECTED: [&str; 2] = ["main", "master"];

pub(super) fn validate_hash(hash: &str) -> Result<(), String> {
    if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Expected a full Git commit hash".into());
    }
    Ok(())
}

pub(super) async fn validate_tag(root: &Path, path_env: &OsStr, name: &str) -> Result<(), String> {
    if name.is_empty() || name.starts_with('-') || name.len() > 200 {
        return Err("Enter a valid tag name".into());
    }
    let full = format!("refs/tags/{name}");
    let result = execute(root, path_env, ["check-ref-format", &full], None, OUTPUT_LIMIT).await?;
    if !result.status.success() {
        return Err("Enter a valid tag name".into());
    }
    Ok(())
}

async fn is_merge(root: &Path, path_env: &OsStr, hash: &str) -> Result<bool, String> {
    let bytes = git(root, path_env, ["rev-list", "--parents", "-n", "1", hash, "--"]).await?;
    Ok(String::from_utf8_lossy(&bytes).split_ascii_whitespace().count() > 2)
}

async fn require_clean(root: &Path, path_env: &OsStr, action: &str) -> Result<(), String> {
    let current = status(root, path_env, "", 0).await?;
    if !current.staged.is_empty() || !current.unstaged.is_empty() || !current.conflicts.is_empty() {
        return Err(format!("{action} 전에 변경사항을 커밋하거나 스태시하세요."));
    }
    Ok(())
}

fn short(hash: &str) -> &str {
    &hash[..8]
}

/// Reports a merge, rebase, cherry-pick or revert that stopped and waits for the user.
pub async fn in_progress(root: &Path, path_env: &OsStr) -> Result<Option<InProgress>, String> {
    let markers = [
        ("rebase-merge", InProgress::Rebase),
        ("rebase-apply", InProgress::Rebase),
        ("CHERRY_PICK_HEAD", InProgress::CherryPick),
        ("REVERT_HEAD", InProgress::Revert),
        ("MERGE_HEAD", InProgress::Merge),
    ];
    let mut arguments = vec!["rev-parse"];
    for (marker, _) in markers {
        arguments.extend(["--git-path", marker]);
    }
    let bytes = git(root, path_env, arguments).await?;
    let text = String::from_utf8(bytes).map_err(|_| "Git returned a non-UTF-8 path")?;
    for (line, (_, kind)) in text.lines().zip(markers) {
        if tokio::fs::try_exists(root.join(line)).await.unwrap_or(false) {
            return Ok(Some(kind));
        }
    }
    Ok(None)
}

pub async fn checkout(root: &Path, path_env: &OsStr, hash: &str) -> Result<String, String> {
    validate_hash(hash)?;
    git(root, path_env, ["switch", "--detach", hash]).await?;
    Ok(format!("{} 커밋을 체크아웃했습니다. 분리된 HEAD 상태입니다.", short(hash)))
}

pub async fn switch_back(root: &Path, path_env: &OsStr) -> Result<String, String> {
    git(root, path_env, ["switch", "-"]).await?;
    Ok("이전 브랜치로 돌아왔습니다.".into())
}

pub async fn branch_at(
    root: &Path,
    path_env: &OsStr,
    name: &str,
    hash: &str,
    checkout: bool,
) -> Result<String, String> {
    validate_hash(hash)?;
    validate_branch(root, path_env, name).await?;
    if checkout {
        git(root, path_env, ["switch", "-c", name, hash]).await?;
        Ok(format!("{name} 브랜치를 만들고 전환했습니다."))
    } else {
        git(root, path_env, ["branch", name, hash]).await?;
        Ok(format!("{name} 브랜치를 만들었습니다."))
    }
}

pub async fn cherry_pick(root: &Path, path_env: &OsStr, hash: &str, no_commit: bool) -> Result<String, String> {
    validate_hash(hash)?;
    let mut arguments = vec!["-c", "core.editor=true", "cherry-pick"];
    if no_commit {
        arguments.push("--no-commit");
    }
    if is_merge(root, path_env, hash).await? {
        arguments.extend(["-m", "1"]);
    }
    arguments.push(hash);
    git(root, path_env, arguments).await.map_err(stopped)?;
    Ok(if no_commit {
        format!("{} 커밋의 변경사항을 가져왔습니다. 확인한 뒤 커밋하세요.", short(hash))
    } else {
        format!("{} 커밋을 체리픽했습니다.", short(hash))
    })
}

pub async fn revert(root: &Path, path_env: &OsStr, hash: &str) -> Result<String, String> {
    validate_hash(hash)?;
    let mut arguments = vec!["revert", "--no-edit"];
    if is_merge(root, path_env, hash).await? {
        arguments.extend(["-m", "1"]);
    }
    arguments.push(hash);
    git(root, path_env, arguments).await.map_err(stopped)?;
    Ok(format!("{} 커밋을 되돌리는 커밋을 만들었습니다.", short(hash)))
}

/// Makes the working tree match `hash` with one new commit, keeping the existing history.
pub async fn restore(root: &Path, path_env: &OsStr, hash: &str) -> Result<String, String> {
    validate_hash(hash)?;
    require_clean(root, path_env, "되돌리기").await?;
    git(root, path_env, ["restore", "--source", hash, "--staged", "--worktree", "--", "."]).await?;
    let current = status(root, path_env, "", 0).await?;
    if current.staged.is_empty() {
        return Err("현재 상태가 이미 선택한 커밋과 같습니다.".into());
    }
    let subject = git(root, path_env, ["log", "-1", "--format=%s", hash, "--"]).await?;
    let subject = String::from_utf8_lossy(&subject);
    let message = format!("Restore to {}: {}", short(hash), subject.trim_end());
    if let Err(error) = git(root, path_env, ["commit", "-m", &message]).await {
        let _ = git(root, path_env, ["reset", "--hard", "HEAD"]).await;
        return Err(error);
    }
    Ok(format!("{} 커밋의 상태로 되돌리는 커밋을 만들었습니다.", short(hash)))
}

pub async fn reset(root: &Path, path_env: &OsStr, hash: &str, mode: ResetMode) -> Result<String, String> {
    validate_hash(hash)?;
    if in_progress(root, path_env).await?.is_some() {
        return Err("진행 중인 병합·리베이스·체리픽을 먼저 끝내거나 중단하세요.".into());
    }
    let flag = match mode {
        ResetMode::Soft => "--soft",
        ResetMode::Mixed => "--mixed",
        ResetMode::Hard => "--hard",
    };
    git(root, path_env, ["reset", flag, hash, "--"]).await?;
    Ok(match mode {
        ResetMode::Soft => format!("브랜치를 {}로 옮겼습니다. 이후 변경사항은 스테이징되어 있습니다.", short(hash)),
        ResetMode::Mixed => format!("브랜치를 {}로 옮겼습니다. 이후 변경사항은 작업 폴더에 남아 있습니다.", short(hash)),
        ResetMode::Hard => format!("브랜치를 {}로 옮기고 이후 변경사항을 버렸습니다.", short(hash)),
    })
}

/// Pushes a rewritten branch, failing if the remote moved since the last fetch.
pub async fn force_push(root: &Path, path_env: &OsStr) -> Result<String, String> {
    let branch = current_branch(root, path_env).await?;
    let (remote, target) = configured_upstream(root, path_env, &branch).await?;
    if PROTECTED.contains(&target.as_str()) || is_remote_default(root, path_env, &remote, &target).await {
        return Err(format!(
            "{remote}/{target}은 기본 브랜치라 강제 푸시하지 않습니다. 대신 ‘새 커밋으로 되돌리기’를 사용하세요."
        ));
    }
    let tracking = format!("refs/remotes/{remote}/{target}");
    let expected = git(root, path_env, ["rev-parse", "--verify", "--quiet", &tracking]).await?;
    let expected = String::from_utf8_lossy(&expected).trim().to_owned();
    let lease = format!("--force-with-lease=refs/heads/{target}:{expected}");
    let spec = format!("refs/heads/{branch}:refs/heads/{target}");
    git(root, path_env, ["-c", "push.followTags=false", "push", &lease, "--", &remote, &spec]).await?;
    Ok(format!("{remote}/{target}을 로컬 브랜치 상태로 덮어썼습니다."))
}

async fn is_remote_default(root: &Path, path_env: &OsStr, remote: &str, target: &str) -> bool {
    let head = format!("refs/remotes/{remote}/HEAD");
    git(root, path_env, ["symbolic-ref", "--quiet", "--short", &head])
        .await
        .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).trim() == format!("{remote}/{target}"))
}

pub async fn create_tag(
    root: &Path,
    path_env: &OsStr,
    name: &str,
    hash: &str,
    message: Option<&str>,
) -> Result<String, String> {
    validate_hash(hash)?;
    validate_tag(root, path_env, name).await?;
    match message.map(str::trim).filter(|message| !message.is_empty()) {
        Some(message) => git(root, path_env, ["tag", "-a", "-m", message, name, hash]).await?,
        None => git(root, path_env, ["tag", name, hash]).await?,
    };
    Ok(format!("{name} 태그를 만들었습니다."))
}

pub async fn delete_tag(root: &Path, path_env: &OsStr, name: &str) -> Result<String, String> {
    validate_tag(root, path_env, name).await?;
    git(root, path_env, ["tag", "-d", name]).await?;
    Ok(format!("{name} 태그를 삭제했습니다."))
}

pub async fn push_tag(root: &Path, path_env: &OsStr, name: &str, remote: &str) -> Result<String, String> {
    validate_tag(root, path_env, name).await?;
    named_remote(root, path_env, remote).await?;
    let spec = format!("refs/tags/{name}:refs/tags/{name}");
    git(root, path_env, ["push", "--", remote, &spec]).await?;
    Ok(format!("{name} 태그를 {remote}에 푸시했습니다."))
}

pub async fn merge(root: &Path, path_env: &OsStr, reference: &str, no_ff: bool) -> Result<String, String> {
    let target = revision(root, path_env, reference).await?;
    let mut arguments = vec!["merge", "--no-edit"];
    if no_ff {
        arguments.push("--no-ff");
    }
    arguments.push(&target);
    git(root, path_env, arguments).await.map_err(stopped)?;
    Ok(format!("{reference}을(를) 현재 브랜치에 병합했습니다."))
}

pub async fn rebase(root: &Path, path_env: &OsStr, reference: &str) -> Result<String, String> {
    current_branch(root, path_env).await?;
    require_clean(root, path_env, "리베이스").await?;
    let target = revision(root, path_env, reference).await?;
    git(root, path_env, ["-c", "core.editor=true", "rebase", &target])
        .await
        .map_err(stopped)?;
    Ok(format!("현재 브랜치를 {reference} 위로 리베이스했습니다."))
}

/// Accepts a full hash or an existing local/remote branch and returns a ref Git can't read as an option.
async fn revision(root: &Path, path_env: &OsStr, reference: &str) -> Result<String, String> {
    if validate_hash(reference).is_ok() {
        return Ok(reference.into());
    }
    if reference.is_empty() || reference.starts_with('-') {
        return Err("Select a branch or commit".into());
    }
    for prefix in ["refs/heads/", "refs/remotes/"] {
        let full = format!("{prefix}{reference}");
        let found = execute(root, path_env, ["show-ref", "--verify", "--quiet", &full], None, OUTPUT_LIMIT).await?;
        if found.status.success() {
            return Ok(full);
        }
    }
    Err("Select a branch or commit".into())
}

pub async fn resolve(root: &Path, path_env: &OsStr, resolution: Resolution) -> Result<String, String> {
    let kind = in_progress(root, path_env)
        .await?
        .ok_or("진행 중인 Git 작업이 없습니다.")?;
    let command = match kind {
        InProgress::Merge => "merge",
        InProgress::Rebase => "rebase",
        InProgress::CherryPick => "cherry-pick",
        InProgress::Revert => "revert",
    };
    let flag = match (resolution, kind) {
        (Resolution::Continue, _) => "--continue",
        (Resolution::Abort, _) => "--abort",
        (Resolution::Skip, InProgress::Merge) => return Err("병합은 건너뛸 수 없습니다.".into()),
        (Resolution::Skip, _) => "--skip",
    };
    git(root, path_env, ["-c", "core.editor=true", command, flag])
        .await
        .map_err(stopped)?;
    Ok(match resolution {
        Resolution::Continue => "작업을 이어서 진행했습니다.",
        Resolution::Skip => "현재 커밋을 건너뛰었습니다.",
        Resolution::Abort => "작업을 중단하고 이전 상태로 되돌렸습니다.",
    }
    .into())
}

fn stopped(error: String) -> String {
    if error.contains("CONFLICT") || error.contains("conflict") {
        format!("충돌이 발생해 작업을 멈췄습니다. 충돌을 해결한 뒤 ‘계속’을 누르거나 ‘중단’하세요.\n{error}")
    } else {
        error
    }
}
