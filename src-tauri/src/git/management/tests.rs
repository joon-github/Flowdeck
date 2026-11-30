use super::*;
use crate::git::executor::git;
use std::{env, ffi::OsString, fs};

struct Repo {
    _temp: tempfile::TempDir,
    parent: PathBuf,
    root: PathBuf,
    path_env: OsString,
}

impl Repo {
    async fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().canonicalize().unwrap();
        let root = parent.join("original");
        fs::create_dir(&root).unwrap();
        let repo = Self {
            _temp: temp,
            parent,
            root,
            path_env: env::var_os("PATH").unwrap(),
        };
        repo.git(["init", "-b", "main"]).await;
        repo.git(["config", "user.name", "GitWorkspace Test"]).await;
        repo.git(["config", "user.email", "test@example.invalid"])
            .await;
        repo.git(["config", "commit.gpgsign", "false"]).await;
        repo.git(["config", "core.hooksPath", ".git/hooks-test"])
            .await;
        fs::write(repo.root.join("tracked"), "base\n").unwrap();
        fs::write(repo.root.join(".gitignore"), "ignored\n").unwrap();
        repo.git(["add", "--", "tracked", ".gitignore"]).await;
        repo.git(["commit", "-m", "initial"]).await;
        repo
    }

    async fn git<const N: usize>(&self, args: [&str; N]) -> Vec<u8> {
        git(&self.root, &self.path_env, args).await.unwrap()
    }

    async fn stashes(&self) -> Vec<StashEntry> {
        stash_list(&self.root, &self.path_env).await.unwrap()
    }

    async fn change(&self, action: StashAction) -> Result<(), String> {
        stash_change(&self.root, &self.path_env, action).await
    }

    async fn worktrees(&self) -> Vec<WorktreeEntry> {
        worktree_list(&self.root, &self.path_env).await.unwrap()
    }
}

#[tokio::test]
async fn stash_round_trip_restores_index_and_untracked_files() {
    let repo = Repo::new().await;
    assert!(repo.stashes().await.is_empty());
    fs::write(repo.root.join("tracked"), "staged\n").unwrap();
    repo.git(["add", "tracked"]).await;
    fs::write(repo.root.join("untracked"), "other\n").unwrap();

    repo.change(StashAction::Create {
        message: Some("notes: 보관".into()),
        include_untracked: true,
    })
    .await
    .unwrap();
    let mut entries = repo.stashes().await;
    assert_eq!(entries.len(), 1);
    let entry = entries.pop().unwrap();
    assert_eq!(entry.selector, "stash@{0}");
    assert_eq!(entry.message, "On main: notes: 보관");
    assert!(!repo.root.join("untracked").exists());

    repo.change(StashAction::Pop {
        selector: entry.selector,
        hash: entry.hash,
        restore_index: true,
    })
    .await
    .unwrap();
    assert_eq!(repo.git(["show", ":tracked"]).await, b"staged\n");
    assert_eq!(fs::read(repo.root.join("untracked")).unwrap(), b"other\n");
    assert!(repo.stashes().await.is_empty());
}

#[tokio::test]
async fn stale_stash_selection_does_not_change_another_entry() {
    let repo = Repo::new().await;
    fs::write(repo.root.join("tracked"), "selected\n").unwrap();
    repo.git(["stash", "push", "-m", "selected"]).await;
    let selected = repo.stashes().await.pop().unwrap();
    fs::write(repo.root.join("tracked"), "newer\n").unwrap();
    repo.git(["stash", "push", "-m", "newer"]).await;
    assert!(
        repo.change(StashAction::Drop {
            selector: selected.selector,
            hash: selected.hash.clone(),
        })
        .await
        .is_err()
    );
    let entries = repo.stashes().await;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].hash, selected.hash);

    repo.change(StashAction::Drop {
        selector: entries[1].selector.clone(),
        hash: entries[1].hash.clone(),
    })
    .await
    .unwrap();
    assert_eq!(repo.stashes().await[0].hash, entries[0].hash);
}

#[tokio::test]
async fn worktree_list_preserves_names_and_identifies_the_active_checkout() {
    let repo = Repo::new().await;
    let linked = worktree_create(
        &repo.root,
        &repo.path_env,
        &repo.parent,
        "with space\nand newline",
        Some("topic"),
        true,
    )
    .await
    .unwrap();
    assert_eq!(linked, repo.parent.join("with space\nand newline"));
    let worktrees = worktree_list(&linked, &repo.path_env).await.unwrap();
    assert_eq!(worktrees.len(), 2);
    assert!(worktrees[0].main);
    assert!(!worktrees[0].current);
    assert_eq!(worktrees[1].path, linked);
    assert_eq!(worktrees[1].branch.as_deref(), Some("topic"));
    assert!(worktrees[1].current);
    assert_eq!(worktrees[1].dirty, Some(false));
}

#[tokio::test]
async fn worktree_directory_accepts_only_the_active_checkout_and_listed_folders() {
    let repo = Repo::new().await;
    let linked = worktree_create(
        &repo.root,
        &repo.path_env,
        &repo.parent,
        "linked",
        Some("topic"),
        true,
    )
    .await
    .unwrap();

    assert_eq!(
        worktree_directory(&repo.root, &repo.path_env, &repo.root)
            .await
            .unwrap(),
        repo.root
    );
    assert_eq!(
        worktree_directory(&linked, &repo.path_env, &repo.root)
            .await
            .unwrap(),
        repo.root
    );
    assert_eq!(
        worktree_directory(&repo.root, &repo.path_env, &linked)
            .await
            .unwrap(),
        linked
    );
    assert!(
        worktree_directory(&repo.root, &repo.path_env, &repo.parent)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn worktree_removal_rejects_main_active_dirty_locked_and_unlisted_directories() {
    let repo = Repo::new().await;
    repo.git(["branch", "topic"]).await;
    let linked = worktree_create(
        &repo.root,
        &repo.path_env,
        &repo.parent,
        "linked",
        Some("topic"),
        false,
    )
    .await
    .unwrap();
    assert!(
        worktree_remove(&linked, &repo.path_env, &repo.root)
            .await
            .is_err()
    );
    assert!(
        worktree_remove(&linked, &repo.path_env, &linked)
            .await
            .is_err()
    );
    assert!(
        worktree_remove(&repo.root, &repo.path_env, &repo.parent)
            .await
            .is_err()
    );

    repo.git(["worktree", "lock", linked.to_str().unwrap()])
        .await;
    assert!(repo.worktrees().await[1].locked);
    assert!(
        worktree_remove(&repo.root, &repo.path_env, &linked)
            .await
            .is_err()
    );
    repo.git(["worktree", "unlock", linked.to_str().unwrap()])
        .await;

    for file in ["unsaved", "ignored"] {
        fs::write(linked.join(file), "keep me\n").unwrap();
        assert_eq!(repo.worktrees().await[1].dirty, Some(true));
        assert!(
            worktree_remove(&repo.root, &repo.path_env, &linked)
                .await
                .is_err()
        );
        assert_eq!(fs::read(linked.join(file)).unwrap(), b"keep me\n");
        fs::remove_file(linked.join(file)).unwrap();
    }

    worktree_remove(&repo.root, &repo.path_env, &linked)
        .await
        .unwrap();
    assert!(!linked.exists());
    assert_eq!(repo.worktrees().await.len(), 1);
}

#[tokio::test]
async fn worktree_creation_never_reuses_an_existing_or_nested_target() {
    let repo = Repo::new().await;
    let existing = repo.parent.join("existing");
    fs::create_dir(&existing).unwrap();
    for folder in ["existing", "", "nested/path", "../outside"] {
        assert!(
            worktree_create(
                &repo.root,
                &repo.path_env,
                &repo.parent,
                folder,
                None,
                false,
            )
            .await
            .is_err()
        );
    }
    assert!(existing.is_dir());
    assert_eq!(repo.worktrees().await.len(), 1);
}

#[tokio::test]
async fn worktree_copy_keeps_the_source_and_separates_staged_changes() {
    let repo = Repo::new().await;
    fs::write(repo.root.join("tracked"), "staged\n").unwrap();
    repo.git(["add", "--", "tracked"]).await;
    fs::write(repo.root.join("tracked"), "worktree\n").unwrap();
    fs::write(repo.root.join("fresh"), "new\n").unwrap();
    fs::write(repo.root.join("ignored"), "secret\n").unwrap();
    let before = repo.git(["status", "--porcelain=v1", "-z"]).await;
    let linked = worktree_create(&repo.root, &repo.path_env, &repo.parent, "copy", Some("fork-copy"), true).await.unwrap();
    let warnings = worktree_copy_uncommitted(&repo.root, &linked, &repo.path_env).await.unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(repo.git(["status", "--porcelain=v1", "-z"]).await, before);
    assert_eq!(fs::read_to_string(repo.root.join("tracked")).unwrap(), "worktree\n");
    assert_eq!(fs::read_to_string(linked.join("tracked")).unwrap(), "worktree\n");
    assert_eq!(git(&linked, &repo.path_env, ["show", ":tracked"]).await.unwrap(), b"staged\n");
    assert_eq!(fs::read_to_string(linked.join("fresh")).unwrap(), "new\n");
    assert!(!linked.join("ignored").exists());
}
