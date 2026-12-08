use super::*;
use serde_json::from_value;

fn operation(value: Value) -> Result<GitOperation, String> {
    from_value::<Operation>(value).map_err(|error| error.to_string())?.into_git()
}

#[test]
fn the_phone_cannot_send_history_rewriting_operations() {
    for kind in ["forcePush", "reset", "restoreTo", "rebase", "checkoutCommit", "cherryPick"] {
        assert!(
            from_value::<Operation>(json!({"type": kind, "hash": "a".repeat(40)})).is_err(),
            "{kind} is desktop only"
        );
    }
    assert!(
        from_value::<Operation>(json!({"type": "commit", "message": "x", "amend": true})).is_err(),
        "amending can rewrite a pushed commit, so the phone never asks for it"
    );
    assert!(matches!(
        operation(json!({"type": "commit", "message": "기능 추가", "push": true})),
        Ok(GitOperation::Commit { amend: false, push: true, all: false, .. })
    ));
    assert!(operation(json!({"type": "commit", "message": "  "})).unwrap_err().contains("커밋 메시지"));
}

#[test]
fn destructive_operations_need_the_phone_to_confirm_them() {
    for unconfirmed in [
        json!({"type": "discard", "path": "src/main.rs", "confirmed": false}),
        json!({"type": "deleteBranch", "name": "feature", "confirmed": false}),
        json!({"type": "merge", "reference": "develop", "confirmed": false}),
        json!({"type": "resolve", "resolution": "abort"}),
    ] {
        assert!(operation(unconfirmed).unwrap_err().contains("확인하세요"));
    }
    assert!(matches!(
        operation(json!({"type": "discard", "path": "src/main.rs", "confirmed": true})),
        Ok(GitOperation::Discard { .. })
    ));
    assert!(matches!(
        operation(json!({"type": "merge", "reference": "develop", "confirmed": true})),
        Ok(GitOperation::Merge { ref reference, no_ff: false }) if reference == "develop"
    ));
    assert!(from_value::<Operation>(json!({"type": "merge", "reference": "develop", "noFf": true, "confirmed": true})).is_err());
    assert!(matches!(
        operation(json!({"type": "resolve", "resolution": "continue"})),
        Ok(GitOperation::Resolve { resolution: Resolution::Continue })
    ));
    let drop = |confirmed| {
        from_value::<Stash>(json!({"type": "drop", "selector": "stash@{0}", "hash": "a".repeat(40), "confirmed": confirmed}))
            .unwrap()
            .into_action()
    };
    assert!(drop(false).is_err());
    assert!(matches!(drop(true), Ok(StashAction::Drop { .. })));
}

#[test]
fn commit_messages_follow_the_desktop_settings_and_need_consent() {
    let root = Path::new("/work/app");
    let unset = json!({});
    assert!(commit_request(&unset, root, Scope::Staged, false).unwrap_err().contains("동의"));
    let request = commit_request(&unset, root, Scope::All, true).unwrap();
    assert_eq!(request.scope, "all");
    assert_eq!(request.provider, "auto");
    assert_eq!(request.order, ["cursor", "claude", "codex"]);
    assert_eq!(request.language, "history");

    let saved = json!({
        "commitAi": {"accepted": true, "provider": "claude", "order": ["codex", "bogus"], "models": {"claude": "sonnet"},
            "language": "custom", "customLanguage": "한국어"},
        "projectCommitAi": {"/work/app": {"allowed": ["claude"], "models": {"codex": "gpt"}}},
    });
    let request = commit_request(&saved, root, Scope::Staged, false).unwrap();
    assert_eq!(request.provider, "claude");
    assert_eq!(request.order, ["codex"]);
    assert_eq!(request.allowed, ["claude"]);
    assert_eq!(request.language, "한국어");
    assert_eq!(request.models.get("claude").map(String::as_str), Some("sonnet"));
    assert_eq!(request.models.get("codex").map(String::as_str), Some("gpt"));

    let off = json!({"projectCommitAi": {"/work/app": {"enabled": false}}});
    assert!(commit_request(&off, root, Scope::Staged, true).unwrap_err().contains("꺼져"));
}
