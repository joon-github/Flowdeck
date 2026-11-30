use super::*;
use crate::git::diff::BLOB_LIMIT;
use crate::git::executor::{execute, git};
use std::{env, ffi::OsString, fs, path::PathBuf};
use tempfile::TempDir;

struct Fixture {
    _temp: TempDir,
    root: PathBuf,
    path_env: OsString,
}

impl Fixture {
    async fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let fixture = Self {
            root: temp.path().canonicalize().unwrap(),
            _temp: temp,
            path_env: env::var_os("PATH").unwrap(),
        };
        fixture.git(["init", "-b", "main"]).await;
        fixture.git(["config", "user.name", "Test"]).await;
        fixture
            .git(["config", "user.email", "test@example.invalid"])
            .await;
        fixture.git(["config", "commit.gpgSign", "false"]).await;
        fixture
            .git(["config", "core.hooksPath", ".git/no-hooks"])
            .await;
        fixture
    }

    async fn git<const N: usize>(&self, args: [&str; N]) -> Vec<u8> {
        git(&self.root, &self.path_env, args).await.unwrap()
    }

    fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        fs::write(self.root.join(path), content).unwrap();
    }

    async fn stage(&self, path: &str) {
        self.git(["add", "--", path]).await;
    }

    async fn commit(&self, message: &str) {
        self.git(["commit", "-m", message]).await;
    }
}

const FILE: &str = "내용 [test]*.txt";

async fn make_conflict(incoming: Option<&str>) -> Fixture {
    let repo = Fixture::new().await;
    repo.write(FILE, "base\n");
    repo.write("unrelated", "unchanged\n");
    repo.git(["add", "--", FILE, "unrelated"]).await;
    repo.commit("base").await;
    repo.git(["switch", "-c", "incoming"]).await;
    if let Some(incoming) = incoming {
        repo.write(FILE, incoming);
        repo.stage(FILE).await;
    } else {
        repo.git(["rm", "--", FILE]).await;
    }
    repo.commit("incoming").await;
    repo.git(["switch", "main"]).await;
    repo.write(FILE, "ours\n");
    repo.stage(FILE).await;
    repo.commit("ours").await;
    let merge = execute(
        &repo.root,
        &repo.path_env,
        ["-c", "merge.conflictStyle=merge", "merge", "incoming"],
        None,
        BLOB_LIMIT,
    )
    .await
    .unwrap();
    assert_eq!(merge.status.code(), Some(1));
    repo
}

#[tokio::test]
async fn manual_resolution_saves_text_and_stages_only_the_conflicted_path() {
    let repo = make_conflict(Some("theirs\n")).await;
    repo.write("unrelated", "unstaged\n");
    let data = inspect(&repo.root, &repo.path_env, FILE).await.unwrap();
    assert!(data.editable);
    assert_eq!(data.base.as_deref(), Some("base\n"));
    assert_eq!(data.ours.as_deref(), Some("ours\n"));
    assert_eq!(data.theirs.as_deref(), Some("theirs\n"));
    assert!(data.current.unwrap().contains("<<<<<<< HEAD"));

    resolve(
        &repo.root,
        &repo.path_env,
        FILE,
        &data.snapshot,
        ConflictResolution::Manual {
            content: "merged".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(fs::read(repo.root.join(FILE)).unwrap(), b"merged");
    assert_eq!(repo.git(["show", &format!(":{FILE}")]).await, b"merged");
    assert_eq!(repo.git(["show", ":unrelated"]).await, b"unchanged\n");
    assert!(repo.git(["ls-files", "-u"]).await.is_empty());
}

#[tokio::test]
async fn absent_side_requires_explicitly_staging_a_deletion() {
    let repo = make_conflict(None).await;
    let data = inspect(&repo.root, &repo.path_env, FILE).await.unwrap();
    assert!(data.editable);
    assert_eq!(data.theirs, None);
    assert_eq!(data.current.as_deref(), Some("ours\n"));
    assert!(
        resolve(
            &repo.root,
            &repo.path_env,
            FILE,
            &data.snapshot,
            ConflictResolution::Theirs
        )
        .await
        .is_err()
    );
    assert!(repo.root.join(FILE).is_file());

    resolve(
        &repo.root,
        &repo.path_env,
        FILE,
        &data.snapshot,
        ConflictResolution::Delete,
    )
    .await
    .unwrap();
    assert!(!repo.root.join(FILE).exists());
    assert!(repo.git(["ls-files", "--", FILE]).await.is_empty());
}

#[tokio::test]
async fn stale_worktree_snapshot_preserves_external_edits_and_conflict_stages() {
    let repo = make_conflict(Some("theirs\n")).await;
    let data = inspect(&repo.root, &repo.path_env, FILE).await.unwrap();
    let staged_before = repo.git(["ls-files", "-u", "--", FILE]).await;
    repo.write(FILE, "external edit\n");

    let error = resolve(
        &repo.root,
        &repo.path_env,
        FILE,
        &data.snapshot,
        ConflictResolution::Ours,
    )
    .await
    .unwrap_err();
    assert!(error.contains("changed"));
    assert_eq!(fs::read(repo.root.join(FILE)).unwrap(), b"external edit\n");
    assert_eq!(
        repo.git(["ls-files", "-u", "--", FILE]).await,
        staged_before
    );
}

#[tokio::test]
async fn stale_index_snapshot_does_not_replace_an_external_resolution() {
    let repo = make_conflict(Some("theirs\n")).await;
    let data = inspect(&repo.root, &repo.path_env, FILE).await.unwrap();
    repo.write(FILE, "external resolution\n");
    repo.stage(FILE).await;
    repo.write(FILE, data.current.unwrap());

    assert!(
        resolve(
            &repo.root,
            &repo.path_env,
            FILE,
            &data.snapshot,
            ConflictResolution::Ours
        )
        .await
        .is_err()
    );
    assert_eq!(
        repo.git(["show", &format!(":{FILE}")]).await,
        b"external resolution\n"
    );
    assert!(
        fs::read_to_string(repo.root.join(FILE))
            .unwrap()
            .contains("<<<<<<< HEAD")
    );
}

#[tokio::test]
async fn external_index_lock_is_never_removed_or_changed() {
    let repo = make_conflict(Some("theirs\n")).await;
    let data = inspect(&repo.root, &repo.path_env, FILE).await.unwrap();
    let lock = repo.root.join(".git/index.lock");
    fs::write(&lock, b"another Git process").unwrap();

    assert!(
        resolve(
            &repo.root,
            &repo.path_env,
            FILE,
            &data.snapshot,
            ConflictResolution::Ours
        )
        .await
        .is_err()
    );
    assert_eq!(fs::read(lock).unwrap(), b"another Git process");
    assert_eq!(
        fs::read_to_string(repo.root.join(FILE)).unwrap(),
        data.current.unwrap()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_or_unsupported_worktree_content_disables_resolution() {
    let repo = make_conflict(Some("theirs\n")).await;
    repo.write(FILE, b"binary\0\n");
    let binary = inspect(&repo.root, &repo.path_env, FILE).await.unwrap();
    assert!(!binary.editable);
    repo.write(FILE, vec![b'x'; BLOB_LIMIT + 1]);
    let large = inspect(&repo.root, &repo.path_env, FILE).await.unwrap();
    assert!(!large.editable);
    fs::remove_file(repo.root.join(FILE)).unwrap();
    std::os::unix::fs::symlink(repo.root.join("unrelated"), repo.root.join(FILE)).unwrap();

    let symlink = inspect(&repo.root, &repo.path_env, FILE).await.unwrap();
    assert!(!symlink.editable);
    assert!(
        resolve(
            &repo.root,
            &repo.path_env,
            FILE,
            &symlink.snapshot,
            ConflictResolution::Ours
        )
        .await
        .is_err()
    );
    assert_eq!(
        fs::read(repo.root.join("unrelated")).unwrap(),
        b"unchanged\n"
    );
}
