use super::*;
use crate::git::{diff, executor::git, status};
use std::{env, ffi::OsString, fs, path::PathBuf};
use tempfile::TempDir;

struct Repo {
    _temp: TempDir,
    root: PathBuf,
    path_env: OsString,
}

impl Repo {
    async fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let repo = Self {
            root: temp.path().canonicalize().unwrap(),
            path_env: env::var_os("PATH").unwrap(),
            _temp: temp,
        };
        repo.git(["init", "-b", "main"]).await;
        repo.git(["config", "user.name", "GitWorkspace Test"]).await;
        repo.git(["config", "user.email", "test@example.invalid"])
            .await;
        repo.git(["config", "commit.gpgSign", "false"]).await;
        repo.git(["config", "core.hooksPath", ".git/hooks-test"])
            .await;
        repo
    }

    async fn git<const N: usize>(&self, args: [&str; N]) -> String {
        String::from_utf8(git(&self.root, &self.path_env, args).await.unwrap()).unwrap()
    }

    fn write(&self, path: &str, content: &str) {
        fs::write(self.root.join(path), content).unwrap();
    }

    async fn commit(&self, path: &str, content: &str) {
        self.write(path, content);
        self.git(["add", "--", path]).await;
        self.git(["commit", "-m", "initial"]).await;
    }

    async fn patch(&self, path: &str, original: Option<&str>, kind: DiffKind) -> String {
        diff(&self.root, &self.path_env, path, original, kind)
            .await
            .unwrap()
            .patch
    }

    async fn select(
        &self,
        path: &str,
        kind: DiffKind,
        patch: &str,
        hunk: usize,
        lines: Option<&[usize]>,
    ) -> Result<(), String> {
        apply(
            &self.root,
            &self.path_env,
            path,
            None,
            kind,
            patch,
            hunk,
            lines,
        )
        .await
    }
}

#[tokio::test]
async fn stages_individual_addition_and_deletion_with_both_status_groups() {
    let repo = Repo::new().await;
    repo.commit("file.txt", "keep\nold one\nold two\nend\n")
        .await;
    repo.write("file.txt", "keep\nnew one\nnew two\nend\n");
    let patch = repo.patch("file.txt", None, DiffKind::Unstaged).await;
    repo.select("file.txt", DiffKind::Unstaged, &patch, 0, Some(&[1, 4]))
        .await
        .unwrap();
    assert_eq!(
        repo.git(["show", ":file.txt"]).await,
        "keep\nold two\nnew two\nend\n"
    );
    assert_eq!(
        fs::read_to_string(repo.root.join("file.txt")).unwrap(),
        "keep\nnew one\nnew two\nend\n"
    );
    let status = status(&repo.root, &repo.path_env, "test", 1).await.unwrap();
    assert_eq!(status.staged[0].path, "file.txt");
    assert_eq!(status.unstaged[0].path, "file.txt");
}

#[tokio::test]
async fn stages_later_hunk_at_the_index_position() {
    let repo = Repo::new().await;
    let unchanged = (0..15)
        .map(|line| format!("line {line}\n"))
        .collect::<String>();
    repo.commit("file", &format!("top\n{unchanged}bottom\n"))
        .await;
    repo.write("file", &format!("extra\ntop\n{unchanged}new bottom\n"));
    let patch = repo.patch("file", None, DiffKind::Unstaged).await;
    repo.select("file", DiffKind::Unstaged, &patch, 1, None)
        .await
        .unwrap();
    assert_eq!(
        repo.git(["show", ":file"]).await,
        format!("top\n{unchanged}new bottom\n")
    );
}

#[tokio::test]
async fn unstages_one_line_preserving_index_and_worktree_changes() {
    let repo = Repo::new().await;
    repo.commit("file", "first\nlast\n").await;
    repo.write("file", "first\nstaged one\nstaged two\nlast\n");
    repo.git(["add", "file"]).await;
    repo.write("file", "first\nstaged one\nstaged two\nlast\nworktree\n");
    let patch = repo.patch("file", None, DiffKind::Staged).await;
    repo.select("file", DiffKind::Staged, &patch, 0, Some(&[1]))
        .await
        .unwrap();
    assert_eq!(
        repo.git(["show", ":file"]).await,
        "first\nstaged two\nlast\n"
    );
    assert_eq!(
        fs::read_to_string(repo.root.join("file")).unwrap(),
        "first\nstaged one\nstaged two\nlast\nworktree\n"
    );
}

#[tokio::test]
async fn stale_snapshot_and_invalid_line_cannot_change_the_index() {
    let repo = Repo::new().await;
    repo.commit("file", "old\n").await;
    repo.write("file", "first\n");
    let stale = repo.patch("file", None, DiffKind::Unstaged).await;
    repo.write("file", "second\n");
    let error = repo
        .select("file", DiffKind::Unstaged, &stale, 0, None)
        .await
        .unwrap_err();
    assert!(error.contains("changed"));
    let latest = repo.patch("file", None, DiffKind::Unstaged).await;
    assert!(
        repo.select("file", DiffKind::Unstaged, &latest, 0, Some(&[10]))
            .await
            .is_err()
    );
    assert_eq!(repo.git(["show", ":file"]).await, "old\n");
}

#[tokio::test]
async fn preserves_missing_final_newline_with_an_independent_selection() {
    let repo = Repo::new().await;
    repo.commit("file", "head\nlast").await;
    repo.write("file", "new first\nhead\nnew last");
    let patch = repo.patch("file", None, DiffKind::Unstaged).await;
    repo.select("file", DiffKind::Unstaged, &patch, 0, Some(&[0]))
        .await
        .unwrap();
    assert_eq!(repo.git(["show", ":file"]).await, "new first\nhead\nlast");
    let patch = repo.patch("file", None, DiffKind::Unstaged).await;
    repo.select("file", DiffKind::Unstaged, &patch, 0, None)
        .await
        .unwrap();
    assert_eq!(
        repo.git(["show", ":file"]).await,
        "new first\nhead\nnew last"
    );
}

#[tokio::test]
async fn stages_part_of_a_new_file_and_unstages_it_completely() {
    let repo = Repo::new().await;
    let path = "new file [] \"한글.txt";
    repo.write(path, "first\nsecond\n");
    let patch = repo.patch(path, None, DiffKind::Untracked).await;
    repo.select(path, DiffKind::Untracked, &patch, 0, Some(&[1]))
        .await
        .unwrap();
    assert_eq!(repo.git(["show", &format!(":{path}")]).await, "second\n");
    assert!(
        repo.select(path, DiffKind::Untracked, &patch, 0, None)
            .await
            .is_err()
    );
    let patch = repo.patch(path, None, DiffKind::Staged).await;
    repo.select(path, DiffKind::Staged, &patch, 0, None)
        .await
        .unwrap();
    assert!(repo.git(["ls-files", "--", path]).await.is_empty());
    assert_eq!(
        fs::read_to_string(repo.root.join(path)).unwrap(),
        "first\nsecond\n"
    );
}

#[tokio::test]
async fn stages_and_restores_selected_deletions_without_writing_the_worktree() {
    let repo = Repo::new().await;
    repo.commit("file", "first\nlast\n").await;
    fs::remove_file(repo.root.join("file")).unwrap();
    let patch = repo.patch("file", None, DiffKind::Unstaged).await;
    repo.select("file", DiffKind::Unstaged, &patch, 0, Some(&[0]))
        .await
        .unwrap();
    assert_eq!(repo.git(["show", ":file"]).await, "last\n");
    let patch = repo.patch("file", None, DiffKind::Unstaged).await;
    repo.select("file", DiffKind::Unstaged, &patch, 0, None)
        .await
        .unwrap();
    assert!(repo.git(["ls-files", "--", "file"]).await.is_empty());
    let patch = repo.patch("file", None, DiffKind::Staged).await;
    repo.select("file", DiffKind::Staged, &patch, 0, Some(&[0]))
        .await
        .unwrap();
    assert_eq!(repo.git(["show", ":file"]).await, "first\n");
    assert!(!repo.root.join("file").exists());
}

#[tokio::test]
async fn unstages_rename_content_without_reverting_the_rename() {
    let repo = Repo::new().await;
    let old = "first\nsome long retained line to keep the similarity score high\nlast\n";
    repo.commit("old", old).await;
    repo.git(["mv", "old", "new"]).await;
    repo.write("new", &old.replace("last", "changed"));
    repo.git(["add", "new"]).await;
    let patch = repo.patch("new", Some("old"), DiffKind::Staged).await;
    apply(
        &repo.root,
        &repo.path_env,
        "new",
        Some("old"),
        DiffKind::Staged,
        &patch,
        0,
        None,
    )
    .await
    .unwrap();
    assert_eq!(repo.git(["show", ":new"]).await, old);
    assert_eq!(repo.git(["ls-files", "--", "old"]).await, "");
}
