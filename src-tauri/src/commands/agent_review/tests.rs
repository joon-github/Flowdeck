use super::*;
use serde_json::{Value, json};

fn repository(root_path: &Path) -> Repository {
    Repository {
        id: Uuid::new_v4().to_string(),
        name: "review".into(),
        path: root_path.to_owned(),
        root_path: root_path.to_owned(),
        git_dir: root_path.join(".git"),
        common_git_dir: root_path.join(".git"),
        created_at: 0,
        last_opened_at: 0,
    }
}

fn comment_data(repository: &Repository) -> Value {
    json!({
        "id": "comment-id",
        "repositoryId": repository.id,
        "worktreePath": repository.root_path,
        "filePath": "gone/new.rs",
        "source": "diff",
        "diffSide": "original",
        "diffType": "commit",
        "originalPath": "gone/old.rs",
        "startLine": 2,
        "endLine": 3,
        "selectedCode": "some code\nmore code",
        "surroundingContext": "code around the selection",
        "beforeContext": "line before",
        "afterContext": "line after",
        "fileContentHash": "abc123",
        "baseCommit": "cba231",
        "branch": "main",
        "comment": "Consider renaming the function.",
        "status": "draft",
        "createdAt": 1_700_000_000_000_u64,
        "updatedAt": 1_700_000_000_001_u64,
        "locationPath": "gone/newest.rs",
        "currentStartLine": 4,
        "currentEndLine": 5,
        "stale": false
    })
}

fn review_comment(repository: &Repository) -> AgentReviewComment {
    serde_json::from_value(comment_data(repository)).unwrap()
}

#[test]
fn persists_removed_file_comments_per_repository_and_replaces_the_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let store = directory.path().join("reviews");
    let repo = repository(directory.path());
    let other_repo = repository(directory.path());
    save_comments(&store, &repo, &[review_comment(&repo)]).unwrap();

    let comments = load_comments(&store, &repo).unwrap();
    assert_eq!(
        serde_json::to_value(&comments).unwrap(),
        json!([comment_data(&repo)])
    );
    assert!(load_comments(&store, &other_repo).unwrap().is_empty());

    save_comments(&store, &repo, &[]).unwrap();
    assert!(load_comments(&store, &repo).unwrap().is_empty());
}

#[test]
fn rejects_invalid_reviews_and_preserves_the_previous_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let repo = repository(directory.path());
    let store = directory.path().join("reviews");
    save_comments(&store, &repo, &[review_comment(&repo)]).unwrap();

    for path in [
        "../outside",
        "nested/../../outside",
        "/outside",
        "a/.GIT/config",
        "",
    ] {
        let mut entry = review_comment(&repo);
        entry.file_path = path.into();
        assert!(save_comments(&store, &repo, &[entry]).is_err(), "{path}");
    }

    let mut wrong_root = review_comment(&repo);
    wrong_root.worktree_path = directory.path().join("another-root");
    assert!(save_comments(&store, &repo, &[wrong_root]).is_err());

    let mut wrong_repository = review_comment(&repo);
    wrong_repository.repository_id = Uuid::new_v4().to_string();
    assert!(save_comments(&store, &repo, &[wrong_repository]).is_err());

    let mut wrong_original_path = review_comment(&repo);
    wrong_original_path.original_path = Some("gone/.git/objects".into());
    assert!(save_comments(&store, &repo, &[wrong_original_path]).is_err());

    let mut wrong_location_path = review_comment(&repo);
    wrong_location_path.location_path = Some("../outside".into());
    assert!(save_comments(&store, &repo, &[wrong_location_path]).is_err());

    let mut reversed_range = review_comment(&repo);
    reversed_range.end_line = 1;
    assert!(save_comments(&store, &repo, &[reversed_range]).is_err());

    assert!(
        save_comments(
            &store,
            &repo,
            &[review_comment(&repo), review_comment(&repo)]
        )
        .is_err()
    );

    let mut oversized = review_comment(&repo);
    oversized.comment = "a".repeat(MAX_STORE_BYTES + 1);
    assert!(save_comments(&store, &repo, &[oversized]).is_err());

    assert_eq!(
        load_comments(&store, &repo).unwrap()[0].file_path,
        "gone/new.rs"
    );
}
