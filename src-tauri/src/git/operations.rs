use super::diff::existing_worktree_path;
use super::advanced::{self, ResetMode, Resolution};
use super::executor::{OUTPUT_LIMIT, execute, git};
use super::{remotes, status, validate_path};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::Path;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PullStrategy {
    FfOnly,
    Merge,
    Rebase,
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum GitOperation {
    Stage {
        path: String,
        original_path: Option<String>,
    },
    Unstage {
        path: String,
        original_path: Option<String>,
    },
    StageAll,
    UnstageAll,
    Discard {
        path: String,
    },
    Commit {
        message: String,
        #[serde(default)]
        amend: bool,
        #[serde(default)]
        push: bool,
        #[serde(default)]
        all: bool,
    },
    Push,
    Publish {
        remote: String,
        branch: String,
    },
    Pull {
        strategy: PullStrategy,
    },
    Fetch {
        remote: Option<String>,
    },
    Sync,
    SetUpstream {
        upstream: String,
    },
    SwitchBranch {
        name: String,
        remote: bool,
    },
    CreateBranch {
        name: String,
    },
    RenameBranch {
        name: String,
        new_name: String,
    },
    DeleteBranch {
        name: String,
    },
    PreviousMessage,
    CheckoutCommit {
        hash: String,
    },
    SwitchPrevious,
    CreateBranchAt {
        name: String,
        hash: String,
        checkout: bool,
    },
    CherryPick {
        hash: String,
        #[serde(default)]
        no_commit: bool,
    },
    Revert {
        hash: String,
    },
    RestoreTo {
        hash: String,
        #[serde(default)]
        push: bool,
    },
    Reset {
        hash: String,
        mode: ResetMode,
        #[serde(default)]
        force_push: bool,
    },
    ForcePush,
    CreateTag {
        name: String,
        hash: String,
        message: Option<String>,
        remote: Option<String>,
    },
    DeleteTag {
        name: String,
    },
    PushTag {
        name: String,
        remote: String,
    },
    Merge {
        reference: String,
        #[serde(default)]
        no_ff: bool,
    },
    Rebase {
        reference: String,
    },
    Resolve {
        resolution: Resolution,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationResult {
    pub message: String,
    pub committed: bool,
}

pub(super) async fn validate_branch(root: &Path, path_env: &OsStr, name: &str) -> Result<(), String> {
    if name.is_empty() || name.starts_with('-') || name.starts_with('@') {
        return Err("Enter a valid branch name".into());
    }
    let out = git(root, path_env, ["check-ref-format", "--branch", name]).await?;
    if out.strip_suffix(b"\n").unwrap_or(&out) != name.as_bytes() {
        return Err("Enter a valid branch name".into());
    }
    Ok(())
}

pub(super) async fn current_branch(root: &Path, path_env: &OsStr) -> Result<String, String> {
    let head = execute(
        root,
        path_env,
        ["symbolic-ref", "--quiet", "--short", "HEAD"],
        None,
        OUTPUT_LIMIT,
    )
    .await?;
    if head.status.code() == Some(1) {
        return Err("Switch to a branch before using this Git action".into());
    }
    let text =
        String::from_utf8(head.success()?).map_err(|_| "Git returned a non-UTF-8 branch name")?;
    Ok(text.trim_end_matches(['\n', '\r']).into())
}

async fn has_head(root: &Path, path_env: &OsStr) -> Result<bool, String> {
    let result = execute(
        root,
        path_env,
        ["rev-parse", "--verify", "--quiet", "HEAD"],
        None,
        OUTPUT_LIMIT,
    )
    .await?;
    if result.status.code() == Some(1) {
        return Ok(false);
    }
    result.success().map(|_| true)
}

pub(super) async fn configured_upstream(
    root: &Path,
    path_env: &OsStr,
    branch: &str,
) -> Result<(String, String), String> {
    let remote_key = format!("branch.{branch}.remote");
    let merge_key = format!("branch.{branch}.merge");
    let (remote, merge) = tokio::try_join!(
        execute(
            root,
            path_env,
            ["config", "--get", &remote_key],
            None,
            OUTPUT_LIMIT
        ),
        execute(
            root,
            path_env,
            ["config", "--get-all", &merge_key],
            None,
            OUTPUT_LIMIT
        ),
    )?;
    if remote.status.code() == Some(1) || merge.status.code() == Some(1) {
        return Err(
            "This branch has no upstream. Publish it or choose an upstream branch first.".into(),
        );
    }
    let remote =
        String::from_utf8(remote.success()?).map_err(|_| "Git returned a non-UTF-8 remote name")?;
    let merge = String::from_utf8(merge.success()?)
        .map_err(|_| "Git returned a non-UTF-8 upstream branch")?;
    let mut refs = merge.lines();
    let target = refs
        .next()
        .and_then(|value| value.strip_prefix("refs/heads/"))
        .filter(|_| refs.next().is_none())
        .ok_or("Expected exactly one upstream branch on the remote")?;
    Ok((remote.trim_end_matches(['\n', '\r']).into(), target.into()))
}

pub(super) async fn named_remote(root: &Path, path_env: &OsStr, remote: &str) -> Result<(), String> {
    if remote.starts_with('-')
        || !remotes(root, path_env)
            .await?
            .iter()
            .any(|configured| configured == remote)
    {
        return Err("Select a configured remote".into());
    }
    Ok(())
}

async fn push_branch(
    root: &Path,
    path_env: &OsStr,
    remote: &str,
    source: &str,
    destination: &str,
    publish: bool,
) -> Result<(), String> {
    named_remote(root, path_env, remote).await?;
    validate_branch(root, path_env, source).await?;
    validate_branch(root, path_env, destination).await?;
    let spec = format!("refs/heads/{source}:refs/heads/{destination}");
    let mut args = vec!["-c", "push.followTags=false", "push"];
    if publish {
        args.push("--set-upstream");
    }
    args.extend(["--", remote, &spec]);
    git(root, path_env, args).await?;
    Ok(())
}

async fn push(root: &Path, path_env: &OsStr) -> Result<(), String> {
    let branch = current_branch(root, path_env).await?;
    let (remote, target) = configured_upstream(root, path_env, &branch).await?;
    push_branch(root, path_env, &remote, &branch, &target, false).await
}

async fn pull(root: &Path, path_env: &OsStr, strategy: PullStrategy) -> Result<(), String> {
    let opts = match strategy {
        PullStrategy::FfOnly => ["--ff-only", "--no-rebase", "--no-autostash", "--no-edit"],
        PullStrategy::Merge => ["--ff", "--no-rebase", "--no-autostash", "--no-edit"],
        PullStrategy::Rebase => ["--ff", "--rebase", "--no-autostash", "--no-edit"],
    };
    let branch = current_branch(root, path_env).await?;
    configured_upstream(root, path_env, &branch).await?;
    git(root, path_env, std::iter::once("pull").chain(opts)).await?;
    Ok(())
}

async fn discard(root: &Path, path_env: &OsStr, path: &str) -> Result<(), String> {
    validate_path(path)?;
    let current = status(root, path_env, "", 0).await?;
    if current.untracked.iter().any(|file| file.path == path) {
        let absolute = existing_worktree_path(root, path).await?;
        let metadata = tokio::fs::symlink_metadata(absolute)
            .await
            .map_err(|error| error.to_string())?;
        if !metadata.is_file() && !metadata.file_type().is_symlink() {
            return Err("Only an individual untracked file can be discarded".into());
        }
        git(root, path_env, ["clean", "-f", "--", path]).await?;
    } else if current.unstaged.iter().any(|file| file.path == path) {
        git(root, path_env, ["restore", "--worktree", "--", path]).await?;
    } else {
        return Err(
            "The file has no discardable working changes. Refresh the project and retry.".into(),
        );
    }
    Ok(())
}

async fn switch_tracking_branch(root: &Path, path_env: &OsStr, name: &str) -> Result<(), String> {
    let remotes = remotes(root, path_env).await?;
    let remote_name = remotes
        .iter()
        .filter(|remote| {
            name.strip_prefix(*remote)
                .is_some_and(|suffix| suffix.starts_with('/'))
        })
        .max_by_key(|remote| remote.len())
        .ok_or("Select a configured remote branch")?;
    let local = &name[remote_name.len() + 1..];
    validate_branch(root, path_env, local).await?;
    let full_ref = format!("refs/remotes/{name}");
    let local_ref = format!("refs/heads/{local}");
    let refs = git(
        root,
        path_env,
        [
            "for-each-ref",
            "--format=%(refname)%00%(upstream)",
            "--",
            &local_ref,
        ],
    )
    .await?;
    let refs = String::from_utf8_lossy(&refs);
    let upstream = refs
        .lines()
        .filter_map(|line| line.split_once('\0'))
        .find_map(|(reference, upstream)| (reference == local_ref).then_some(upstream));
    match upstream {
        Some(upstream) if upstream == full_ref => {
            git(root, path_env, ["switch", "--no-guess", "--", local]).await?
        }
        Some(_) => {
            return Err(format!(
                "A local branch named {local} already exists with different tracking settings. Select it in Local Branches or set its upstream explicitly."
            ));
        }
        None => {
            git(
                root,
                path_env,
                ["switch", "--track", "-c", local, "--", &full_ref],
            )
            .await?
        }
    };
    Ok(())
}

pub async fn operate(
    root: &Path,
    path_env: &OsStr,
    operation: GitOperation,
) -> Result<OperationResult, String> {
    // Boxed so callers do not inline every operation's state machine on their stack.
    Box::pin(run(root, path_env, operation)).await
}

async fn run(
    root: &Path,
    path_env: &OsStr,
    operation: GitOperation,
) -> Result<OperationResult, String> {
    let mut committed = false;
    let message: String = match operation {
        GitOperation::Stage {
            path,
            original_path,
        } => {
            validate_path(&path)?;
            let mut args = vec!["add", "-A", "--", &path];
            if let Some(original) = original_path.as_deref().filter(|value| *value != path) {
                validate_path(original)?;
                let current = status(root, path_env, "", 0).await?;
                if current.unstaged.iter().any(|file| {
                    file.path == path
                        && file.work_tree_status == 'R'
                        && file.original_path.as_deref() == Some(original)
                }) {
                    args.push(original);
                }
            }
            git(root, path_env, args).await?;
            "File staged".into()
        }
        GitOperation::Unstage {
            path,
            original_path,
        } => {
            validate_path(&path)?;
            let mut args = if has_head(root, path_env).await? {
                vec!["restore", "--staged", "--", &path]
            } else {
                vec!["rm", "--cached", "--force", "--ignore-unmatch", "--", &path]
            };
            if let Some(original) = original_path.as_deref().filter(|value| *value != path) {
                validate_path(original)?;
                let current = status(root, path_env, "", 0).await?;
                if current.staged.iter().any(|file| {
                    file.path == path
                        && file.index_status == 'R'
                        && file.original_path.as_deref() == Some(original)
                }) {
                    args.push(original);
                }
            }
            git(root, path_env, args).await?;
            "File unstaged".into()
        }
        GitOperation::StageAll => {
            git(root, path_env, ["add", "-A", "--"]).await?;
            "All changes staged".into()
        }
        GitOperation::UnstageAll => {
            let args = if has_head(root, path_env).await? {
                vec!["restore", "--staged", "--", "."]
            } else {
                vec![
                    "rm",
                    "-r",
                    "--cached",
                    "--force",
                    "--ignore-unmatch",
                    "--",
                    ".",
                ]
            };
            git(root, path_env, args).await?;
            "All changes unstaged".into()
        }
        GitOperation::Discard { path } => {
            discard(root, path_env, &path).await?;
            "Working changes discarded".into()
        }
        GitOperation::Commit {
            message,
            amend,
            push: should_push,
            all,
        } => {
            if message.trim().is_empty() {
                return Err("Enter a commit message".into());
            }
            if all {
                git(root, path_env, ["add", "-A", "--"]).await?;
            }
            let mut args = vec!["commit"];
            if amend {
                args.push("--amend");
            }
            args.extend(["-m", &message]);
            git(root, path_env, args).await?;
            committed = true;
            if should_push {
                match push(root, path_env).await {
                    Ok(()) => "Commit created and pushed".into(),
                    Err(error) => format!("Commit created. Push failed. {error}"),
                }
            } else if amend {
                "Commit amended".into()
            } else {
                "Commit created".into()
            }
        }
        GitOperation::Push => {
            push(root, path_env).await?;
            "Changes pushed".into()
        }
        GitOperation::Publish { remote, branch } => {
            let source = current_branch(root, path_env).await?;
            push_branch(root, path_env, &remote, &source, &branch, true).await?;
            format!("Branch published to {remote}/{branch}")
        }
        GitOperation::Pull { strategy } => {
            pull(root, path_env, strategy).await?;
            "Changes pulled".into()
        }
        GitOperation::Fetch { remote } => {
            if let Some(remote) = remote {
                named_remote(root, path_env, &remote).await?;
                git(root, path_env, ["fetch", "--", &remote]).await?;
            } else {
                git(root, path_env, ["fetch", "--all"]).await?;
            }
            "Changes fetched".into()
        }
        GitOperation::Sync => {
            pull(root, path_env, PullStrategy::FfOnly).await?;
            push(root, path_env)
                .await
                .map_err(|error| format!("Pull completed. Push failed. {error}"))?;
            "Changes synced".into()
        }
        GitOperation::SetUpstream { upstream } => {
            validate_branch(root, path_env, &upstream).await?;
            git(root, path_env, ["branch", "--set-upstream-to", &upstream]).await?;
            format!("Upstream set to {upstream}")
        }
        GitOperation::SwitchBranch { name, remote } => {
            validate_branch(root, path_env, &name).await?;
            if remote {
                switch_tracking_branch(root, path_env, &name).await?;
            } else {
                git(root, path_env, ["switch", "--no-guess", "--", &name]).await?;
            }
            format!("Switched to {name}")
        }
        GitOperation::CreateBranch { name } => {
            validate_branch(root, path_env, &name).await?;
            git(root, path_env, ["switch", "-c", &name]).await?;
            format!("Branch {name} created")
        }
        GitOperation::RenameBranch { name, new_name } => {
            validate_branch(root, path_env, &name).await?;
            validate_branch(root, path_env, &new_name).await?;
            git(root, path_env, ["branch", "-m", "--", &name, &new_name]).await?;
            format!("Branch renamed to {new_name}")
        }
        GitOperation::DeleteBranch { name } => {
            validate_branch(root, path_env, &name).await?;
            git(root, path_env, ["branch", "-d", "--", &name]).await?;
            format!("Branch {name} deleted")
        }
        GitOperation::CheckoutCommit { hash } => Box::pin(advanced::checkout(root, path_env, &hash)).await?,
        GitOperation::SwitchPrevious => Box::pin(advanced::switch_back(root, path_env)).await?,
        GitOperation::CreateBranchAt { name, hash, checkout } => {
            Box::pin(advanced::branch_at(root, path_env, &name, &hash, checkout)).await?
        }
        GitOperation::CherryPick { hash, no_commit } => {
            committed = !no_commit;
            Box::pin(advanced::cherry_pick(root, path_env, &hash, no_commit)).await?
        }
        GitOperation::Revert { hash } => {
            committed = true;
            Box::pin(advanced::revert(root, path_env, &hash)).await?
        }
        GitOperation::RestoreTo { hash, push: should_push } => {
            let message = Box::pin(advanced::restore(root, path_env, &hash)).await?;
            committed = true;
            if should_push {
                match push(root, path_env).await {
                    Ok(()) => format!("{message} 원격에 푸시했습니다."),
                    Err(error) => format!("{message} 푸시는 실패했습니다. {error}"),
                }
            } else {
                message
            }
        }
        GitOperation::Reset { hash, mode, force_push } => {
            let message = Box::pin(advanced::reset(root, path_env, &hash, mode)).await?;
            if force_push {
                match Box::pin(advanced::force_push(root, path_env)).await {
                    Ok(pushed) => format!("{message} {pushed}"),
                    Err(error) => format!("{message} 원격 반영은 실패했습니다. {error}"),
                }
            } else {
                message
            }
        }
        GitOperation::ForcePush => Box::pin(advanced::force_push(root, path_env)).await?,
        GitOperation::CreateTag { name, hash, message, remote } => {
            let created = Box::pin(advanced::create_tag(root, path_env, &name, &hash, message.as_deref())).await?;
            match remote {
                Some(remote) => match Box::pin(advanced::push_tag(root, path_env, &name, &remote)).await {
                    Ok(pushed) => pushed,
                    Err(error) => format!("{created} 푸시는 실패했습니다. {error}"),
                },
                None => created,
            }
        }
        GitOperation::DeleteTag { name } => Box::pin(advanced::delete_tag(root, path_env, &name)).await?,
        GitOperation::PushTag { name, remote } => Box::pin(advanced::push_tag(root, path_env, &name, &remote)).await?,
        GitOperation::Merge { reference, no_ff } => {
            committed = true;
            Box::pin(advanced::merge(root, path_env, &reference, no_ff)).await?
        }
        GitOperation::Rebase { reference } => Box::pin(advanced::rebase(root, path_env, &reference)).await?,
        GitOperation::Resolve { resolution } => Box::pin(advanced::resolve(root, path_env, resolution)).await?,
        GitOperation::PreviousMessage => {
            let raw = git(root, path_env, ["log", "-1", "--format=%B", "HEAD", "--"]).await?;
            String::from_utf8_lossy(&raw)
                .trim_end_matches(['\n', '\r'])
                .into()
        }
    };
    Ok(OperationResult { message, committed })
}
