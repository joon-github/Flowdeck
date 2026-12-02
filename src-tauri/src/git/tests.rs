use super::*;
use std::{env, ffi::OsString, fs};
use tempfile::TempDir;

struct Fixture {
    temp: TempDir,
    root: PathBuf,
    path_env: OsString,
}

impl Fixture {
    async fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path_env = env::var_os("PATH").unwrap();
        let fixture = Self {
            temp,
            root,
            path_env,
        };
        fixture.git(["init", "-b", "main"]).await;
        fixture
            .git(["config", "user.name", "GitWorkspace Test"])
            .await;
        fixture
            .git(["config", "user.email", "test@example.invalid"])
            .await;
        fixture.git(["config", "commit.gpgSign", "false"]).await;
        fixture
            .git(["config", "core.hooksPath", ".git/hooks-test"])
            .await;
        fixture
    }

    async fn git<const N: usize>(&self, args: [&str; N]) -> Vec<u8> {
        git(&self.root, &self.path_env, args).await.unwrap()
    }

    async fn status(&self) -> GitStatus {
        status(&self.root, &self.path_env, "test", 1).await.unwrap()
    }

    async fn operate(&self, operation: GitOperation) -> OperationResult {
        operate(&self.root, &self.path_env, operation)
            .await
            .unwrap()
    }

    async fn commit(&self, message: &str) {
        let result = self
            .operate(GitOperation::Commit {
                message: message.into(),
                amend: false,
                push: false,
                all: false,
            })
            .await;
        assert!(result.committed);
    }

    fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        fs::write(self.root.join(path), text).unwrap();
    }

    async fn stage(&self, path: &str) {
        self.operate(GitOperation::Stage {
            path: path.into(),
            original_path: None,
        })
        .await;
    }
}

#[tokio::test]
async fn first_commit_uses_only_index_and_status_keeps_independent_utf8_paths() {
    let repo = Fixture::new().await;
    let path = "공백 있는 파일[*.txt";
    repo.write(path, "first\n");
    repo.write("never stage me", "public\n");
    assert!(repo.status().await.is_unborn);
    repo.stage(path).await;
    repo.operate(GitOperation::Unstage {
        path: path.into(),
        original_path: None,
    })
    .await;
    assert!(repo.status().await.staged.is_empty());
    repo.stage(path).await;
    let initial = diff(&repo.root, &repo.path_env, path, None, DiffKind::Staged)
        .await
        .unwrap();
    assert_eq!(
        (initial.before.as_str(), initial.after.as_str()),
        ("", "first\n")
    );
    repo.commit("initial").await;
    assert_eq!(repo.status().await.untracked[0].path, "never stage me");

    repo.write(path, "index\n");
    repo.stage(path).await;
    repo.write(path, "worktree\n");
    let after = repo.status().await;
    assert_eq!(after.staged[0].path, path);
    assert_eq!(after.unstaged[0].path, path);
    assert_eq!(after.staged[0].index_status, 'M');
    assert_eq!(after.unstaged[0].work_tree_status, 'M');
    let staged = diff(&repo.root, &repo.path_env, path, None, DiffKind::Staged)
        .await
        .unwrap();
    let unstaged = diff(&repo.root, &repo.path_env, path, None, DiffKind::Unstaged)
        .await
        .unwrap();
    assert_eq!(
        (staged.before.as_str(), staged.after.as_str()),
        ("first\n", "index\n")
    );
    assert_eq!(
        (unstaged.before.as_str(), unstaged.after.as_str()),
        ("index\n", "worktree\n")
    );
    repo.operate(GitOperation::Discard { path: path.into() })
        .await;
    assert!(repo.status().await.unstaged.is_empty());
    assert_eq!(fs::read_to_string(repo.root.join(path)).unwrap(), "index\n");
}

#[tokio::test]
async fn worktree_and_rename_resolve_distinct_index_and_shared_common_dir() {
    let repo = Fixture::new().await;
    repo.write("old file", "original\n");
    repo.stage("old file").await;
    repo.commit("initial").await;
    repo.git(["mv", "--", "old file", "new file"]).await;
    repo.write("new file", "changed\n");
    let status = repo.status().await;
    assert_eq!(status.staged[0].original_path.as_deref(), Some("old file"));
    let staged = diff(
        &repo.root,
        &repo.path_env,
        "new file",
        Some("old file"),
        DiffKind::Staged,
    )
    .await
    .unwrap();
    assert!(staged.patch.contains("rename from old file"));
    assert_eq!(staged.before, staged.after);
    let unstaged = diff(
        &repo.root,
        &repo.path_env,
        "new file",
        Some("old file"),
        DiffKind::Unstaged,
    )
    .await
    .unwrap();
    assert_eq!(unstaged.before, "original\n");
    assert_eq!(unstaged.after, "changed\n");
    repo.operate(GitOperation::Unstage {
        path: "new file".into(),
        original_path: Some("old file".into()),
    })
    .await;
    assert!(repo.status().await.staged.is_empty());

    let workspace = tempfile::tempdir().unwrap();
    let worktree = workspace.path().join("another worktree");
    repo.git(["worktree", "add", "-b", "other", worktree.to_str().unwrap()])
        .await;
    let (_, base_git, common) = discover(&repo.root, &repo.path_env).await.unwrap();
    let (root, worktree_git, shared) = discover(&worktree, &repo.path_env).await.unwrap();
    assert_eq!(root, worktree.canonicalize().unwrap());
    assert_ne!(base_git, worktree_git);
    assert_eq!(common, shared);
}

#[tokio::test]
async fn publish_fetch_switch_and_push_use_a_local_bare_remote() {
    let repo = Fixture::new().await;
    let bare = tempfile::tempdir().unwrap();
    git(
        bare.path(),
        &repo.path_env,
        ["init", "--bare", "-b", "main"],
    )
    .await
    .unwrap();
    repo.git(["remote", "add", "origin", bare.path().to_str().unwrap()])
        .await;
    repo.write("tracked", "one\n");
    repo.stage("tracked").await;
    repo.commit("initial").await;
    assert!(
        operate(&repo.root, &repo.path_env, GitOperation::Push)
            .await
            .is_err()
    );
    repo.operate(GitOperation::Publish {
        remote: "origin".into(),
        branch: "main".into(),
    })
    .await;
    repo.operate(GitOperation::Fetch {
        remote: Some("origin".into()),
    })
    .await;
    repo.operate(GitOperation::Pull {
        strategy: super::operations::PullStrategy::FfOnly,
    })
    .await;
    assert_eq!(repo.status().await.upstream.as_deref(), Some("origin/main"));
    repo.operate(GitOperation::CreateBranch {
        name: "feature/one".into(),
    })
    .await;
    repo.operate(GitOperation::Publish {
        remote: "origin".into(),
        branch: "feature/one".into(),
    })
    .await;
    repo.operate(GitOperation::SwitchBranch {
        name: "main".into(),
        remote: false,
    })
    .await;
    repo.operate(GitOperation::RenameBranch {
        name: "feature/one".into(),
        new_name: "feature/two".into(),
    })
    .await;
    repo.operate(GitOperation::SwitchBranch {
        name: "origin/feature/one".into(),
        remote: true,
    })
    .await;
    assert_eq!(repo.status().await.branch.as_deref(), Some("feature/one"));
    repo.write("tracked", "two\n");
    repo.stage("tracked").await;
    repo.commit("next").await;
    assert_eq!(repo.status().await.ahead, Some(1));
    repo.operate(GitOperation::Push).await;
    assert_eq!(repo.status().await.ahead, Some(0));
    repo.operate(GitOperation::SwitchBranch {
        name: "origin/main".into(),
        remote: true,
    })
    .await;
    assert_eq!(repo.status().await.branch.as_deref(), Some("main"));
}

#[tokio::test]
async fn untracked_diff_detects_binary_and_size_and_history_includes_initial_commit() {
    let repo = Fixture::new().await;
    repo.write("binary", b"nul\0");
    repo.write("large", vec![b'a'; 512 * 1024 + 1]);
    assert!(
        diff(
            &repo.root,
            &repo.path_env,
            "binary",
            None,
            DiffKind::Untracked
        )
        .await
        .unwrap()
        .binary
    );
    assert!(
        diff(
            &repo.root,
            &repo.path_env,
            "large",
            None,
            DiffKind::Untracked
        )
        .await
        .unwrap()
        .too_large
    );
    repo.write("text", "first");
    let untracked = diff(
        &repo.root,
        &repo.path_env,
        "text",
        None,
        DiffKind::Untracked,
    )
    .await
    .unwrap();
    assert!(untracked.patch.contains("+first\n\\ No newline"));
    repo.stage("text").await;
    repo.commit("initial").await;
    let commits = history(&repo.root, &repo.path_env, 20, false).await.unwrap();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].message, "initial");
    let files = history_files(&repo.root, &repo.path_env, &commits[0].hash)
        .await
        .unwrap();
    assert_eq!(files[0].path, "text");
    assert_eq!(files[0].status, 'A');
    let shown = history_diff(&repo.root, &repo.path_env, &commits[0].hash, "text", None)
        .await
        .unwrap();
    assert_eq!(shown.after, "first");
    assert_eq!(shown.before, "");
}

#[tokio::test]
async fn graph_history_includes_branch_tips_and_merge_parents_in_topological_order() {
    let repo = Fixture::new().await;
    assert!(
        history(&repo.root, &repo.path_env, 20, true)
            .await
            .unwrap()
            .is_empty()
    );

    repo.write("base", "base");
    repo.stage("base").await;
    repo.commit("root").await;
    repo.git(["switch", "-c", "feature"]).await;
    repo.write("feature", "feature");
    repo.stage("feature").await;
    repo.commit("feature").await;
    repo.git(["switch", "main"]).await;
    repo.write("main", "main");
    repo.stage("main").await;
    repo.commit("main").await;
    repo.git(["merge", "--no-ff", "-m", "merge feature", "feature"])
        .await;

    repo.git(["switch", "-c", "side", "feature"]).await;
    repo.write("side", "side");
    repo.stage("side").await;
    repo.commit("side").await;
    repo.git(["switch", "main"]).await;

    let list = history(&repo.root, &repo.path_env, 20, false).await.unwrap();
    let graph = history(&repo.root, &repo.path_env, 20, true).await.unwrap();
    assert_eq!(list.len(), 4);
    assert_eq!(graph.len(), 5);
    assert!(graph.iter().any(|commit| commit.message == "side"));
    let commit = |message| graph.iter().find(|commit| commit.message == message).unwrap();
    assert_eq!(
        commit("merge feature").parents,
        [commit("main").hash.as_str(), commit("feature").hash.as_str()]
    );
    for (index, commit) in graph.iter().enumerate() {
        for parent in &commit.parents {
            assert!(graph[index + 1..].iter().any(|entry| entry.hash == *parent));
        }
    }
}

#[tokio::test]
async fn batched_ignore_filter_keeps_tracked_changes() {
    let repo = Fixture::new().await;
    repo.write("tracked", "");
    repo.stage("tracked").await;
    repo.write(".gitignore", "ignored\ntracked\n");
    repo.write("ignored", "");
    let ignored = repo.root.join("ignored");
    assert!(
        check_ignored(&repo.root, &repo.path_env, std::slice::from_ref(&ignored))
            .await
            .unwrap()
    );
    assert!(
        !check_ignored(
            &repo.root,
            &repo.path_env,
            &[ignored, repo.root.join("tracked")]
        )
        .await
        .unwrap()
    );
    assert!(repo.temp.path().exists());
}

#[tokio::test]
async fn switching_preserves_dirty_files_and_conflicts_report_index_and_worktree() {
    let repo = Fixture::new().await;
    repo.write("conflict", "initial\n");
    repo.stage("conflict").await;
    repo.commit("initial").await;
    repo.git(["switch", "-c", "incoming"]).await;
    repo.write("conflict", "incoming\n");
    repo.stage("conflict").await;
    repo.commit("incoming").await;
    repo.git(["switch", "main"]).await;
    repo.write("conflict", "local\n");
    let switched = operate(
        &repo.root,
        &repo.path_env,
        GitOperation::SwitchBranch {
            name: "incoming".into(),
            remote: false,
        },
    )
    .await;
    assert!(switched.is_err());
    assert_eq!(
        fs::read_to_string(repo.root.join("conflict")).unwrap(),
        "local\n"
    );
    assert_eq!(repo.status().await.branch.as_deref(), Some("main"));
    repo.stage("conflict").await;
    repo.commit("local").await;

    let merged = git(
        &repo.root,
        &repo.path_env,
        ["merge", "--no-edit", "incoming"],
    )
    .await;
    assert!(merged.is_err());
    let conflicted = repo.status().await;
    assert_eq!(conflicted.conflicts[0].path, "conflict");
    assert_eq!(conflicted.conflicts[0].index_status, 'U');
    assert_eq!(conflicted.conflicts[0].work_tree_status, 'U');
    let shown = diff(
        &repo.root,
        &repo.path_env,
        "conflict",
        None,
        DiffKind::Conflict,
    )
    .await
    .unwrap();
    assert_eq!(shown.before, "local\n");
    assert!(shown.after.contains("<<<<<<< HEAD"));
    assert!(shown.after.contains("incoming"));
    repo.git(["merge", "--abort"]).await;
    repo.git(["switch", "--detach", "HEAD"]).await;
    let detached = repo.status().await;
    assert!(detached.is_detached_head);
    assert!(detached.branch.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn failed_commit_hook_surfaces_error_and_keeps_the_index() {
    use std::os::unix::fs::PermissionsExt;

    let repo = Fixture::new().await;
    let hooks = repo.root.join(".git/hooks-test");
    fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    fs::write(
        &hook,
        "#!/bin/sh\nprintf 'Hook rejected this commit\\n' >&2\nexit 1\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    repo.write("staged", "first\n");
    repo.stage("staged").await;
    let result = operate(
        &repo.root,
        &repo.path_env,
        GitOperation::Commit {
            message: "run hook".into(),
            amend: false,
            push: false,
            all: false,
        },
    )
    .await
    .unwrap_err();
    assert!(result.contains("Hook rejected this commit"));
    let status = repo.status().await;
    assert!(status.is_unborn);
    assert_eq!(status.staged[0].path, "staged");
}

impl Fixture {
    async fn head(&self) -> String {
        String::from_utf8(self.git(["rev-parse", "HEAD"]).await).unwrap().trim().into()
    }

    async fn commit_file(&self, path: &str, text: &str, message: &str) -> String {
        self.write(path, text);
        self.stage(path).await;
        self.commit(message).await;
        self.head().await
    }

    async fn fails(&self, operation: GitOperation) -> String {
        operate(&self.root, &self.path_env, operation).await.err().unwrap()
    }
}

#[tokio::test]
async fn checkout_branch_cherry_pick_and_revert_work_from_commit_hashes() {
    use super::advanced::Resolution;
    let repo = Fixture::new().await;
    let first = repo.commit_file("file", "one\n", "first").await;
    let second = repo.commit_file("file", "two\n", "second").await;

    repo.operate(GitOperation::CheckoutCommit { hash: first.clone() }).await;
    let status = repo.status().await;
    assert!(status.is_detached_head);
    assert_eq!(status.head.as_deref(), Some(first.as_str()));
    repo.operate(GitOperation::SwitchPrevious).await;
    assert_eq!(repo.status().await.branch.as_deref(), Some("main"));

    repo.operate(GitOperation::CreateBranchAt { name: "topic".into(), hash: first.clone(), checkout: true }).await;
    let other = repo.commit_file("other", "x\n", "other").await;
    repo.operate(GitOperation::CherryPick { hash: second.clone(), no_commit: false }).await;
    assert_eq!(fs::read_to_string(repo.root.join("file")).unwrap(), "two\n");
    repo.operate(GitOperation::Revert { hash: other }).await;
    assert!(!repo.root.join("other").exists());

    repo.commit_file("file", "conflict\n", "diverge").await;
    let error = repo.fails(GitOperation::CherryPick { hash: second.clone(), no_commit: false }).await;
    assert!(error.contains("충돌"));
    assert_eq!(repo.status().await.in_progress, Some(InProgress::CherryPick));
    repo.operate(GitOperation::Resolve { resolution: Resolution::Abort }).await;
    assert_eq!(repo.status().await.in_progress, None);
    assert!(repo.fails(GitOperation::CheckoutCommit { hash: "--orphan".into() }).await.contains("hash"));
}

#[tokio::test]
async fn restore_reset_tags_and_force_push_protect_the_default_branch() {
    use super::advanced::ResetMode;
    let repo = Fixture::new().await;
    let bare = tempfile::tempdir().unwrap();
    git(bare.path(), &repo.path_env, ["init", "--bare", "-b", "main"]).await.unwrap();
    repo.git(["remote", "add", "origin", bare.path().to_str().unwrap()]).await;
    let first = repo.commit_file("file", "one\n", "first").await;
    repo.commit_file("added", "new\n", "second").await;
    repo.operate(GitOperation::Publish { remote: "origin".into(), branch: "main".into() }).await;

    repo.operate(GitOperation::RestoreTo { hash: first.clone(), push: true }).await;
    assert!(!repo.root.join("added").exists());
    assert_eq!(repo.status().await.ahead, Some(0));
    assert!(repo.fails(GitOperation::RestoreTo { hash: first.clone(), push: false }).await.contains("같습니다"));

    repo.operate(GitOperation::Reset { hash: first.clone(), mode: ResetMode::Hard, force_push: false }).await;
    assert_eq!(repo.head().await, first);
    assert!(repo.fails(GitOperation::ForcePush).await.contains("기본 브랜치"));

    repo.operate(GitOperation::CreateBranch { name: "feature".into() }).await;
    let feature = repo.commit_file("feature", "f\n", "feature").await;
    repo.operate(GitOperation::Publish { remote: "origin".into(), branch: "feature".into() }).await;
    repo.operate(GitOperation::Reset { hash: first.clone(), mode: ResetMode::Mixed, force_push: true }).await;
    assert!(repo.root.join("feature").exists());
    let remote = git(bare.path(), &repo.path_env, ["rev-parse", "refs/heads/feature"]).await.unwrap();
    assert_eq!(String::from_utf8(remote).unwrap().trim(), first);

    repo.operate(GitOperation::CreateTag {
        name: "v1.0".into(), hash: feature, message: Some("release".into()), remote: Some("origin".into()),
    }).await;
    assert!(git(bare.path(), &repo.path_env, ["rev-parse", "refs/tags/v1.0"]).await.is_ok());
    repo.operate(GitOperation::DeleteTag { name: "v1.0".into() }).await;
    assert!(repo.fails(GitOperation::DeleteTag { name: "-d".into() }).await.contains("tag"));
}

#[tokio::test]
async fn merge_and_rebase_accept_branches_and_report_conflicts() {
    use super::advanced::Resolution;
    let repo = Fixture::new().await;
    let base = repo.commit_file("file", "base\n", "base").await;
    repo.operate(GitOperation::CreateBranchAt { name: "side".into(), hash: base.clone(), checkout: true }).await;
    repo.commit_file("side", "s\n", "side").await;
    repo.operate(GitOperation::SwitchBranch { name: "main".into(), remote: false }).await;
    repo.commit_file("main", "m\n", "main").await;
    repo.operate(GitOperation::Merge { reference: "side".into(), no_ff: false }).await;
    assert!(repo.root.join("side").exists());
    repo.commit_file("file", "main\n", "main change").await;

    repo.operate(GitOperation::CreateBranchAt { name: "rebased".into(), hash: base, checkout: true }).await;
    repo.commit_file("file", "rebased\n", "rebased").await;
    let error = repo.fails(GitOperation::Rebase { reference: "main".into() }).await;
    assert!(error.contains("충돌"), "{error}");
    assert_eq!(repo.status().await.in_progress, Some(InProgress::Rebase));
    assert!(repo.fails(GitOperation::Reset { hash: repo.head().await, mode: super::advanced::ResetMode::Soft, force_push: false }).await.contains("진행 중"));
    repo.operate(GitOperation::Resolve { resolution: Resolution::Abort }).await;
    assert_eq!(repo.status().await.branch.as_deref(), Some("rebased"));
    assert!(repo.fails(GitOperation::Merge { reference: "missing".into(), no_ff: true }).await.contains("branch"));
}

#[tokio::test]
async fn changed_files_unions_worktree_and_new_commits() {
    let repo = Fixture::new().await;
    repo.write("b.txt", "one\n");
    repo.stage("b.txt").await;
    repo.commit("base").await;
    let base = String::from_utf8(repo.git(["rev-parse", "HEAD"]).await)
        .unwrap()
        .trim()
        .to_owned();
    repo.write("a.txt", "a\n");
    repo.stage("a.txt").await;
    repo.commit("add a").await;
    repo.write("b.txt", "two\n");
    repo.write("c.txt", "c\n");
    let both = changed_files(&repo.root, &repo.path_env, Some(&base))
        .await
        .unwrap();
    assert_eq!(both, ["a.txt", "b.txt", "c.txt"]);
    let worktree = changed_files(&repo.root, &repo.path_env, None)
        .await
        .unwrap();
    assert_eq!(worktree, ["b.txt", "c.txt"]);
    let invalid = changed_files(&repo.root, &repo.path_env, Some("--output=x"))
        .await
        .unwrap();
    assert_eq!(invalid, ["b.txt", "c.txt"]);
    let missing = changed_files(
        &repo.root,
        &repo.path_env,
        Some("0123456789abcdef0123456789abcdef01234567"),
    )
    .await
    .unwrap();
    assert_eq!(missing, ["b.txt", "c.txt"]);
}

#[tokio::test]
async fn init_workspace_creates_a_committed_repository_once() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("scheduled-workspace");
    std::fs::create_dir_all(&root).unwrap();
    let path_env = env::var_os("PATH").unwrap();

    init_workspace(&root, &path_env).await.unwrap();
    let head = git(&root, &path_env, ["rev-parse", "HEAD"]).await.unwrap();
    assert!(!head.is_empty());
    std::fs::write(root.join("note.md"), "결과").unwrap();

    init_workspace(&root, &path_env).await.unwrap();
    let after = git(&root, &path_env, ["rev-parse", "HEAD"]).await.unwrap();
    assert_eq!(head, after);
    assert!(root.join("note.md").exists());
}
