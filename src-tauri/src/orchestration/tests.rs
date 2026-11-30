use super::runner::{automatic, continuation_session, eligible, outcome_status, snapshot};
use super::usage::{Observation, codex_usage};
use super::*;
use serde_json::json;

#[test]
fn agent_output_keeps_markdown_and_tool_status_distinct_and_preserves_long_code_blocks() {
    let mut observation = Observation::default();
    let markdown = format!("```text\n{}\nBearer example-value\n```", "코드".repeat(2000));
    let output = observation.event(
        Provider::Claude,
        &json!({"type":"assistant","message":{"content":[
            {"type":"text","text":markdown},
            {"type":"tool_use","name":"test_*"}
        ]}}),
    );
    assert_eq!(output.len(), 2);
    assert_eq!(output[0].kind, OutputKind::Assistant);
    assert!(output[0].text.starts_with("```text\n"));
    assert!(output[0].text.ends_with("[redacted]\n```"));
    assert_eq!(output[1].kind, OutputKind::Status);
    assert_eq!(output[1].text, "도구 실행: test_*");
    assert!(observation.sensitive);
    assert!(observation.transcript.chars().count() < output[0].text.chars().count());
}

#[test]
fn cursor_keeps_a_markdown_block_together_across_cli_chunks() {
    use super::protocol::Protocol;
    let directory = tempfile::tempdir().unwrap();
    let mut protocol = Protocol::new(Provider::Cursor, directory.path(), "fixture".into(), None);
    let mut observation = Observation::default();
    protocol.receive(
        &json!({"id":"gw-initialize","result":{"protocolVersion":1}}),
        &mut observation,
    );
    protocol.receive(
        &json!({"id":"gw-session","result":{"sessionId":"cursor-session"}}),
        &mut observation,
    );
    let code = "example line\n".repeat(800);
    for text in ["```text\n", code.as_str(), "```"] {
        let update = protocol.receive(
            &json!({"method":"session/update","params":{"sessionId":"cursor-session","update":{
                "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}
            }}}),
            &mut observation,
        );
        assert!(update.lines.is_empty());
    }
    let complete = protocol.receive(
        &json!({"id":"gw-prompt","result":{"stopReason":"end_turn"}}),
        &mut observation,
    );
    assert!(complete.done && observation.complete);
    assert_eq!(complete.lines.len(), 1);
    assert_eq!(complete.lines[0].text, format!("```text\n{code}```"));
}

#[test]
fn claude_distinguishes_subscription_rejection_from_transient_and_embedded_text() {
    let mut observed = Observation::default();
    observed.event(
        Provider::Claude,
        &json!({
            "type": "assistant", "message": {"content":[{"type":"text","text":"usage limit"}]}
        }),
    );
    assert!(observed.limit.is_none());
    observed.event(
        Provider::Claude,
        &json!({
            "type": "rate_limit_event", "rate_limit_info": {"status":"allowed_warning"}
        }),
    );
    assert!(observed.limit.is_none());
    observed.event(
        Provider::Claude,
        &json!({
            "type":"rate_limit_event", "rate_limit_info":{"status":"rejected","resetsAt":100}
        }),
    );
    assert_eq!(
        observed.limit.as_ref().unwrap().state,
        UsageState::TemporarilyLimited
    );
    observed.event(Provider::Claude, &json!({
        "type":"rate_limit_event", "rate_limit_info":{"status":"rejected","errorCode":"credits_required"}
    }));
    assert_eq!(observed.limit.unwrap().state, UsageState::Exhausted);
}

#[test]
fn codex_requires_explicit_account_status_for_exhaustion_and_recovery() {
    let base = json!({"accountId":"scope","rateLimits":{"limitId":"codex","primary":{"usedPercent":100,"resetsAt":1}}});
    assert_eq!(codex_usage(&base).state, UsageState::Unknown);
    let mut blocked = base.clone();
    blocked["ordinaryUsageAllowed"] = json!(false);
    assert_eq!(codex_usage(&blocked).state, UsageState::Exhausted);
    blocked["ordinaryUsageAllowed"] = json!(true);
    assert_eq!(codex_usage(&blocked).state, UsageState::Available);
}

#[test]
fn all_six_orders_can_select_three_distinct_providers() {
    for first in PROVIDERS {
        for second in PROVIDERS.into_iter().filter(|provider| *provider != first) {
            let third = PROVIDERS
                .into_iter()
                .find(|provider| *provider != first && *provider != second)
                .unwrap();
            let mut settings = Settings {
                priority: [first, second, third],
                ..Settings::default()
            };
            for transfer in &mut settings.transfers {
                transfer.allowed = true;
            }
            let candidates = PROVIDERS.map(|provider| {
                Usage::new(
                    provider,
                    UsageState::Unknown,
                    Confidence::Unknown,
                    Source::Manual,
                )
            });
            let mut visited = vec![];
            for (source, expected) in [(None, first), (Some(first), second), (Some(second), third)]
            {
                let next = choose(&settings, &candidates, source, &visited, None).unwrap();
                assert_eq!(next.provider, expected);
                visited.push(expected);
            }
            assert!(choose(&settings, &candidates, Some(third), &visited, None).is_none());
        }
    }
}

fn task(root: &Path) -> Task {
    let now = timestamp();
    Task {
        id: Uuid::new_v4().to_string(),
        repository_id: "test".into(),
        worktree_path: root.to_path_buf(),
        title: "fixture".into(),
        status: TaskStatus::Paused,
        active_agent: None,
        attempts: vec![],
        turn: 0,
        has_prompt: true,
        failover_count: 0,
        auto_failover_enabled: true,
        message: None,
        created_at: now,
        updated_at: now,
        revision: 1,
        anchor: None,
        worktree_review: None,
        process_group: None,
        context_requires_review: false,
    }
}

#[test]
fn worktree_confirmation_applies_to_the_head_that_was_shown() {
    let mut task = task(Path::new("/fixture"));
    let previous = Anchor {
        git_dir: "/fixture/.git".into(),
        branch: Some("main".into()),
        head: Some("previous".into()),
    };
    let shown = Anchor {
        branch: Some("feature".into()),
        head: Some("shown".into()),
        ..previous.clone()
    };
    let moved_again = Anchor {
        head: Some("new-head".into()),
        ..shown.clone()
    };
    task.anchor = Some(previous.clone());
    assert!(!task.needs_worktree_review(&previous, false));
    assert!(task.needs_worktree_review(&shown, true));
    task.worktree_review = Some(shown.clone());
    assert!(task.needs_worktree_review(&shown, false));
    assert!(!task.needs_worktree_review(&shown, true));
    assert!(task.needs_worktree_review(&moved_again, true));
}

#[test]
fn protects_earlier_sources_and_excludes_disabled_and_unavailable_agents() {
    let mut settings = Settings::default();
    settings
        .transfers
        .iter_mut()
        .find(|rule| rule.source == Provider::Codex && rule.target == Provider::Cursor)
        .unwrap()
        .allowed = true;
    let candidates = [Usage::new(
        Provider::Cursor,
        UsageState::Unknown,
        Confidence::Verified,
        Source::OfficialApi,
    )];
    let visited = [Provider::Claude, Provider::Codex];
    assert!(
        choose(
            &settings,
            &candidates,
            Some(Provider::Codex),
            &visited,
            None
        )
        .is_none()
    );
    settings
        .transfers
        .iter_mut()
        .find(|rule| rule.source == Provider::Claude && rule.target == Provider::Cursor)
        .unwrap()
        .allowed = true;
    assert!(
        choose(
            &settings,
            &candidates,
            Some(Provider::Codex),
            &visited,
            None
        )
        .is_some()
    );
    settings
        .enabled_providers
        .retain(|provider| *provider != Provider::Cursor);
    assert!(
        choose(
            &settings,
            &candidates,
            Some(Provider::Codex),
            &visited,
            None
        )
        .is_none()
    );
    settings.enabled_providers.push(Provider::Cursor);
    let missing = [Usage::new(
        Provider::Cursor,
        UsageState::Unavailable,
        Confidence::Unknown,
        Source::OfficialApi,
    )];
    assert!(choose(&settings, &missing, Some(Provider::Codex), &visited, None).is_none());
}

#[test]
fn requires_verified_limits_and_blocks_secret_context_and_unapproved_automation() {
    let mut settings = Settings {
        enabled: true,
        mode: Mode::Automatic,
        ..Settings::default()
    };
    let mut task = task(Path::new("/fixture"));
    assert!(automatic(&settings, &task, true, true));
    assert!(!automatic(&settings, &task, false, true));
    assert!(!automatic(&settings, &task, true, false));
    task.context_requires_review = true;
    assert!(!automatic(&settings, &task, true, true));
    task.context_requires_review = false;
    settings.projects.insert(task.repository_id.clone(), false);
    assert!(!automatic(&settings, &task, true, true));
    settings.projects.clear();
    settings.mode = Mode::Confirm;
    assert!(!automatic(&settings, &task, true, true));
}

#[test]
fn codex_exhaustion_cannot_recover_from_a_new_account_or_elapsed_time() {
    let mut task = task(Path::new("/fixture"));
    let mut exhausted = Usage::new(
        Provider::Codex,
        UsageState::Exhausted,
        Confidence::Verified,
        Source::OfficialApi,
    );
    exhausted.reset_at = Some(1);
    exhausted.account_scope_id = Some("same".to_string());
    task.attempts.push(Attempt {
        id: "attempt".into(),
        turn: 0,
        provider: Provider::Codex,
        session_id: None,
        started_at: 1,
        ended_at: Some(2),
        outcome: Some(TaskStatus::LimitDetected),
        handoff_id: None,
        usage: Some(exhausted.clone()),
    });
    let unknown = Usage::new(
        Provider::Codex,
        UsageState::Unknown,
        Confidence::Verified,
        Source::OfficialApi,
    );
    assert!(eligible(&task, vec![unknown]).is_empty());
    exhausted.state = UsageState::Available;
    assert_eq!(eligible(&task, vec![exhausted.clone()]).len(), 1);
    exhausted.account_scope_id = Some("different".into());
    assert!(eligible(&task, vec![exhausted]).is_empty());
}

#[test]
fn cursor_plain_errors_are_never_verified() {
    let mut observation = Observation::default();
    observation.event(Provider::Cursor, &json!({
        "type":"assistant", "message":{"content":[{"type":"text","text":"You have exceeded your subscription usage limit"}]}
    }));
    observation.failed_stderr(Provider::Cursor, "Network error: retry");
    assert!(observation.limit.is_none());
    assert!(observation.failure == Some(usage::Failure::Network));
    observation.failed_stderr(
        Provider::Cursor,
        "Error: You have exceeded your subscription usage limit",
    );
    let limit = observation.limit.unwrap();
    assert_eq!(limit.state, UsageState::SuspectedLimit);
    assert_eq!(limit.confidence, Confidence::Inferred);
}

#[test]
fn shutdown_saves_an_active_task_for_resuming_the_same_session() {
    let dir = tempfile::tempdir().unwrap();
    let manager = Manager::open(dir.path().into()).unwrap();
    let mut running = task(dir.path());
    running.status = TaskStatus::Running;
    running.active_agent = Some(Provider::Claude);
    running.attempts.push(Attempt {
        id: Uuid::new_v4().to_string(),
        turn: running.turn,
        provider: Provider::Claude,
        session_id: Some("last-claude-session".into()),
        started_at: 1,
        ended_at: None,
        outcome: None,
        handoff_id: None,
        usage: None,
    });
    let mut earlier_pause = running.attempts[0].clone();
    earlier_pause.ended_at = Some(2);
    earlier_pause.outcome = Some(TaskStatus::Paused);
    for _ in 0..MAX_ATTEMPTS {
        earlier_pause.id = Uuid::new_v4().to_string();
        running.attempts.insert(0, earlier_pause.clone());
    }
    let (control, receiver) = watch::channel(Stop::KeepRunning);
    manager
        .update(|journal| {
            journal.tasks.push(running.clone());
            Ok(())
        })
        .unwrap();
    manager
        .inner
        .lock()
        .unwrap()
        .jobs
        .insert(running.id.clone(), control);
    manager.shutdown();
    assert!(*receiver.borrow() == Stop::Pause);
    drop(manager);

    let restored = Manager::open(dir.path().into()).unwrap();
    let paused = restored.get("test", &running.id).unwrap();
    assert_eq!(paused.status, TaskStatus::Paused);
    assert!(paused.active_agent.is_none());
    assert_eq!(
        continuation_session(&paused, Provider::Claude),
        Some("last-claude-session")
    );
    assert_eq!(continuation_session(&paused, Provider::Cursor), None);
    assert_eq!(paused.attempts_toward_limit().count(), 0);
    let available = Usage::new(Provider::Claude, UsageState::Available, Confidence::Verified, Source::OfficialApi);
    assert_eq!(eligible(&paused, vec![available]).len(), 1);
}

#[test]
fn a_crash_during_handoff_does_not_reopen_a_completed_turn() {
    let dir = tempfile::tempdir().unwrap();
    let mut finished = task(dir.path());
    finished.status = TaskStatus::PreparingContext;
    finished.attempts.push(Attempt {
        id: Uuid::new_v4().to_string(),
        turn: finished.turn,
        provider: Provider::Claude,
        session_id: Some("completed-session".into()),
        started_at: 1,
        ended_at: Some(2),
        outcome: Some(TaskStatus::Completed),
        handoff_id: None,
        usage: None,
    });
    let id = finished.id.clone();
    store::save(
        dir.path(),
        &store::Journal {
            tasks: vec![finished],
            ..store::Journal::default()
        },
    )
    .unwrap();
    let manager = Manager::open(dir.path().into()).unwrap();
    assert_eq!(manager.get("test", &id).unwrap().status, TaskStatus::Completed);
}

#[test]
fn journal_recovers_an_interrupted_task_without_sending_its_request_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut task = task(dir.path());
    let task_id = task.id.clone();
    task.status = TaskStatus::SwitchingAgent;
    task.active_agent = Some(Provider::Claude);
    store::requirements(dir.path(), &task_id, 0, "첫 번째 사용자 요청", false).unwrap();
    store::requirements(dir.path(), &task_id, 0, "추가 요구사항", true).unwrap();
    assert!(store::requirements(dir.path(), &task_id, 0, "token=sensitive-value", true).is_err());
    store::save(
        dir.path(),
        &store::Journal {
            tasks: vec![task],
            ..store::Journal::default()
        },
    )
    .unwrap();
    let manager = Manager::open(dir.path().into()).unwrap();
    let recovered = manager.get("test", &task_id).unwrap();
    assert_eq!(recovered.status, TaskStatus::Paused);
    assert!(recovered.active_agent.is_none());
    assert!(!manager.has_running());
    let saved = std::fs::read_to_string(dir.path().join(task_id).join("requirements.md")).unwrap();
    assert_eq!(saved.matches("첫 번째 사용자 요청").count(), 1);
    assert_eq!(saved.matches("추가 요구사항").count(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn structured_processes_capture_exact_sessions_and_stop_before_handoff() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("fake-agent");
    let prompt = dir.path().join("prompt.txt");
    fs::write(&prompt, "fixture\n").unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let run = |provider, body: &str| {
        fs::write(
            &executable,
            format!(
                "#!/bin/sh\nIFS= read -r prompt\n[ \"$prompt\" = fixture ] || exit 21\n{body}\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        process::Run {
            provider,
            program: executable.as_os_str(),
            root: dir.path(),
            path: &path,
            prompt: &prompt,
            session: None,
        }
    };
    for (provider, script) in [
        (
            Provider::Claude,
            r#"printf '%s\n' '{"type":"system","subtype":"init","session_id":"claude-session"}' '{"type":"result","subtype":"success","is_error":false}'"#,
        ),
        (
            Provider::Codex,
            r#"printf '%s\n' '{"type":"thread.started","thread_id":"codex-session"}' '{"type":"turn.completed"}'"#,
        ),
        (
            Provider::Cursor,
            r#"printf '%s\n' '{"type":"system","subtype":"init","session_id":"cursor-session"}' '{"type":"result","subtype":"success","is_error":false}'"#,
        ),
    ] {
        let (_tx, rx) = watch::channel(Stop::KeepRunning);
        let result = run(provider, script)
            .execute(
                rx,
                |_, gate| gate().map_err(|error| error.to_string()),
                |_, _, _, _| {},
            )
            .await
            .unwrap();
        assert!(result.quiescent && result.status.success() && result.observation.complete);
        assert!(result.observation.session_id.unwrap().ends_with("-session"));
    }

    let (tx, rx) = watch::channel(Stop::KeepRunning);
    let cancelling = tx.clone();
    let result = run(
        Provider::Codex,
        r#"printf '%s\n' '{"type":"thread.started","thread_id":"codex-session"}'
while :; do sleep 1; done"#,
    )
    .execute(
        rx,
        |_, gate| gate().map_err(|error| error.to_string()),
        move |_, _, _, _| {
            cancelling.send_replace(Stop::Cancel);
        },
    )
    .await
    .unwrap();
    assert!(result.quiescent);
    assert!(result.stopped == Stop::Cancel);
    assert!(!result.observation.complete);
}

#[tokio::test]
async fn worktree_snapshot_and_incremental_context_preserve_git_and_prior_requirements() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let app_data = tempfile::tempdir().unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let run_git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    run_git(&["init", "-b", "start"]);
    std::fs::write(root.join("staged.txt"), "base").unwrap();
    std::fs::write(root.join("unstaged.txt"), "base").unwrap();
    run_git(&["add", "."]);
    run_git(&[
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "user.name=Test",
        "commit",
        "-m",
        "base",
    ]);
    std::fs::write(root.join("staged.txt"), "staged changes").unwrap();
    run_git(&["add", "staged.txt"]);
    std::fs::write(root.join("unstaged.txt"), "unstaged changes").unwrap();
    std::fs::write(root.join("untracked.txt"), "untracked").unwrap();
    let status = run_git(&["status", "--porcelain", "-z"]);
    let workspace = Workspace::new();
    let repo = crate::repository::discover(&root, &path).await.unwrap();
    let mut task = task(&root);
    task.repository_id = repo.id.clone();
    workspace.repositories.write().unwrap().insert(
        repo.id.clone(),
        std::sync::Arc::new(crate::repository::RegisteredRepository::new(repo)),
    );
    let (patches, base) = snapshot(&workspace, &task, &path).await.unwrap();
    store::requirements(app_data.path(), &task.id, 0, "최초 요구사항", false).unwrap();
    let directory = store::task_dir(app_data.path(), &task.id).unwrap();
    let make = |provider, text, previous: &[String]| {
        context::ManagedHandoff {
            task_id: &task.id,
            store: &directory,
            root: &root,
            provider,
            session_id: Some("session"),
            transcript: text,
            previous,
            request: None,
            snapshot: &patches,
        }
        .write()
        .unwrap()
    };
    let first = make(Provider::Claude, "Claude 작업 완료 항목", &[]);
    let second = make(
        Provider::Codex,
        "Codex 작업 완료 항목",
        std::slice::from_ref(&first),
    );
    let path_to = |id: &str| directory.join("handoffs").join(id).join("context.md");
    let result = std::fs::read_to_string(path_to(&second)).unwrap();
    assert!(result.contains(&first));
    assert!(result.contains("Codex 작업 완료 항목"));
    assert!(!result.contains("Claude 작업 완료 항목"));
    assert!(!result.contains("최초 요구사항"));
    assert!(result.contains("requirements.md"));
    assert!(
        result.contains("staged.txt")
            && result.contains("unstaged.txt")
            && result.contains("untracked.txt")
    );
    assert_eq!(status, run_git(&["status", "--porcelain", "-z"]));

    run_git(&["switch", "-c", "elsewhere"]);
    let (_, after) = snapshot(&workspace, &task, &path).await.unwrap();
    assert!(base != after);
    assert_eq!(status, run_git(&["status", "--porcelain", "-z"]));
}

#[test]
fn only_one_manager_can_open_a_task_journal() {
    let directory = tempfile::tempdir().unwrap();
    let first = Manager::open(directory.path().to_path_buf()).unwrap();
    assert!(Manager::open(directory.path().to_path_buf()).is_err());
    drop(first);
    assert!(Manager::open(directory.path().to_path_buf()).is_ok());
}

#[cfg(unix)]
#[tokio::test]
async fn launch_rejected_before_the_gate_does_not_execute_the_agent() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let directory = tempfile::tempdir().unwrap();
    let agent = directory.path().join("fake-agent");
    let prompt = directory.path().join("prompt.txt");
    fs::write(&prompt, "fixture\n").unwrap();
    fs::write(&agent, "#!/bin/sh\nprintf executed > started\n").unwrap();
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o700)).unwrap();
    let (_control, rx) = watch::channel(Stop::KeepRunning);
    let result = process::Run {
        provider: Provider::Claude,
        program: agent.as_os_str(),
        root: directory.path(),
        path: OsStr::new("/usr/bin:/bin"),
        prompt: &prompt,
        session: None,
    }
    .execute(
        rx,
        |_, _| Err("cancelled before launch".into()),
        |_, _, _, _| {},
    )
    .await;
    assert!(result.is_err());
    assert!(!directory.path().join("started").exists());
}

#[test]
fn process_approval_and_cancellation_take_precedence_over_quota() {
    assert_eq!(
        outcome_status(true, Stop::KeepRunning, false, true, true),
        TaskStatus::AwaitingUser
    );
    assert_eq!(
        outcome_status(true, Stop::Cancel, true, false, true),
        TaskStatus::Cancelled
    );
    assert_eq!(
        outcome_status(true, Stop::KeepRunning, true, false, true),
        TaskStatus::Completed
    );
    assert_eq!(
        outcome_status(false, Stop::KeepRunning, false, false, true),
        TaskStatus::Failed
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_verified_limit_with_no_exit_is_stopped_without_allowing_automatic_handoff() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let directory = tempfile::tempdir().unwrap();
    let agent = directory.path().join("fake-agent");
    let prompt = directory.path().join("prompt.txt");
    fs::write(&prompt, "fixture\n").unwrap();
    fs::write(&agent, r#"#!/bin/sh
read -r prompt
printf '%s\n' '{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","errorCode":"credits_required"}}'
while :; do sleep 1; done
"#).unwrap();
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o700)).unwrap();
    let (_sender, receiver) = watch::channel(Stop::KeepRunning);
    let result = process::Run {
        provider: Provider::Claude,
        program: agent.as_os_str(),
        root: directory.path(),
        path: OsStr::new("/usr/bin:/bin"),
        prompt: &prompt,
        session: None,
    }
    .execute(
        receiver,
        |_, gate| gate().map_err(|error| error.to_string()),
        |_, _, _, _| {},
    )
    .await
    .unwrap();
    assert!(result.stalled_after_limit && result.quiescent);
    assert_eq!(
        outcome_status(
            result.quiescent,
            result.stopped,
            false,
            result.stalled_after_limit,
            result.observation.limit.is_some()
        ),
        TaskStatus::AwaitingUser
    );
}

#[test]
fn final_cancel_keeps_the_warning_and_reservation_when_process_exit_is_uncertain() {
    let mut entry = task(Path::new("/fixture"));
    entry.status = TaskStatus::Failed;
    entry.message = Some("process did not stop".into());
    entry.process_group = Some(42);
    assert!(!finalize_job_state(
        &mut entry,
        Some(TaskStatus::Cancelled),
        Ok(())
    ));
    assert_eq!(entry.status, TaskStatus::Failed);
    assert_eq!(entry.message.as_deref(), Some("process did not stop"));
    assert_eq!(entry.process_group, Some(42));
}

#[test]
fn a_new_reply_can_continue_the_exact_preceding_session_after_many_turns() {
    let mut conversation = task(Path::new("/fixture"));
    let provider = Provider::Claude;
    for turn in 0..8 {
        conversation.attempts.push(Attempt {
            id: Uuid::new_v4().to_string(),
            turn,
            provider,
            session_id: Some("same-conversation".into()),
            started_at: 1,
            ended_at: Some(2),
            outcome: Some(TaskStatus::Completed),
            handoff_id: None,
            usage: None,
        });
    }
    conversation.turn = 8;
    let mut status = Usage::new(
        provider,
        UsageState::Unknown,
        Confidence::Unknown,
        Source::OfficialApi,
    );
    status.authenticated = Some(true);
    assert_eq!(eligible(&conversation, vec![status]).len(), 1);
    assert_eq!(
        continuation_session(&conversation, provider),
        Some("same-conversation")
    );
    assert_eq!(continuation_session(&conversation, Provider::Codex), None);
    conversation.attempts.last_mut().unwrap().session_id = Some("--not-a-session".into());
    assert_eq!(continuation_session(&conversation, provider), None);
}

#[test]
fn each_followup_is_saved_separately_from_the_original_request() {
    let directory = tempfile::tempdir().unwrap();
    let task = task(directory.path());
    store::requirements(directory.path(), &task.id, 0, "원래 요구사항", false).unwrap();
    for turn in 1..8 {
        store::requirements(
            directory.path(),
            &task.id,
            turn,
            &format!("{turn} {}", "x".repeat(8_000)),
            false,
        )
        .unwrap();
    }
    let work = store::task_dir(directory.path(), &task.id).unwrap();
    assert!(
        std::fs::read_to_string(store::request_path(&work, 0))
            .unwrap()
            .contains("원래 요구사항")
    );
    assert!(
        std::fs::read_to_string(store::request_path(&work, 7))
            .unwrap()
            .trim_start()
            .starts_with("7 x")
    );
}

#[test]
fn the_reply_becomes_available_only_after_the_completed_worker_releases_its_job() {
    let mut conversation = task(Path::new("/fixture"));
    conversation.status = TaskStatus::PreparingContext;
    conversation.attempts.push(Attempt {
        id: Uuid::new_v4().to_string(),
        turn: 0,
        provider: Provider::Codex,
        session_id: None,
        started_at: 1,
        ended_at: Some(2),
        outcome: Some(TaskStatus::Completed),
        handoff_id: None,
        usage: None,
    });
    assert!(finalize_job_state(&mut conversation, None, Ok(())));
    assert_eq!(conversation.status, TaskStatus::Completed);
}

#[test]
fn provider_approvals_only_allow_the_original_operation_once() {
    use super::approval::{claude_request, codex_request, cursor_request};
    let claude = claude_request(&json!({"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"git commit"}}})).unwrap();
    assert_eq!(
        claude.allowed.as_ref().unwrap()["response"]["response"]["updatedInput"]["command"],
        "git commit"
    );
    let codex = codex_request(&json!({"id":8,"method":"item/commandExecution/requestApproval","params":{"command":"git push","availableDecisions":["accept","acceptForSession","decline"]}}), None).unwrap();
    assert_eq!(
        codex.allowed.as_ref().unwrap()["result"]["decision"],
        "accept"
    );
    assert_eq!(codex.denied["result"]["decision"], "decline");
    let cursor = cursor_request(&json!({"id":9,"method":"session/request_permission","params":{
        "toolCall":{"kind":"execute","rawInput":{"command":"git push"}},"options":[{"kind":"allow_always","optionId":"remember"},{"kind":"allow_once","optionId":"once"},{"kind":"reject_once","optionId":"no"}]}}), None).unwrap();
    assert_eq!(
        cursor.allowed.as_ref().unwrap()["result"]["outcome"]["optionId"],
        "once"
    );
    assert_eq!(cursor.denied["result"]["outcome"]["optionId"], "no");
}

#[test]
fn provider_approvals_reject_hidden_or_missing_details() {
    use super::approval::{claude_request, codex_request, cursor_request};
    let secret = claude_request(&json!({"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"echo token=secret-value"}}})).unwrap();
    assert!(secret.allowed.is_none());
    assert!(!secret.detail.contains("secret-value"));
    let unknown = codex_request(&json!({"id":8,"method":"item/commandExecution/requestApproval","params":{"reason":"auth"}}), None).unwrap();
    assert!(unknown.allowed.is_none());
    let cursor = cursor_request(&json!({"id":9,"method":"session/request_permission","params":{
        "toolCall":{"kind":"execute","title":"Execute"},"options":[{"kind":"allow_always","optionId":"remember"}]}}), None).unwrap();
    assert!(cursor.allowed.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn wire_permissions_pause_the_running_cli_until_the_original_request_is_answered() {
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        sync::atomic::{AtomicUsize, Ordering},
    };
    let directory = tempfile::tempdir().unwrap();
    let cli = directory.path().join("fixture-cli");
    let prompt = directory.path().join("prompt");
    fs::write(&prompt, "fixture\n").unwrap();
    let expect_request = |needle: &str| {
        format!(
            "IFS= read -r line || exit 7\ncase \"$line\" in *'{needle}'*) ;; *) exit 8 ;; esac\n"
        )
    };
    let print = |message: serde_json::Value| format!("printf '%s\\n' '{message}'\n");
    for (provider, request, response, body) in [
        (
            Provider::Claude,
            json!({"type":"control_request","request_id":"permission-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"printf fixture"}}}),
            "\"behavior\":\"allow\"",
            expect_request("gw-initialize")
                + &print(
                    json!({"type":"control_response","response":{"request_id":"gw-initialize","subtype":"success","response":{}}}),
                )
                + &expect_request("fixture"),
        ),
        (
            Provider::Codex,
            json!({"id":4,"method":"item/commandExecution/requestApproval","params":{"threadId":"thread","turnId":"turn","command":"printf fixture","availableDecisions":["accept","decline"]}}),
            "\"decision\":\"accept\"",
            expect_request("gw-initialize")
                + &print(json!({"id":"gw-initialize","result":{}}))
                + &expect_request("initialized")
                + &expect_request("thread/start")
                + &print(
                    json!({"id":"gw-session","result":{"cwd":directory.path().canonicalize().unwrap(),"thread":{"id":"thread"}}}),
                )
                + &expect_request("fixture")
                + &print(
                    json!({"method":"turn/started","params":{"threadId":"thread","turn":{"id":"turn"}}}),
                ),
        ),
        (
            Provider::Cursor,
            json!({"jsonrpc":"2.0","id":4,"method":"session/request_permission","params":{"sessionId":"session","toolCall":{"kind":"execute","rawInput":{"command":"printf fixture"}},"options":[{"kind":"allow_once","optionId":"once"},{"kind":"reject_once","optionId":"no"}]}}),
            "\"optionId\":\"once\"",
            expect_request("gw-initialize")
                + &print(
                    json!({"jsonrpc":"2.0","id":"gw-initialize","result":{"protocolVersion":1}}),
                )
                + &expect_request("session/new")
                + &print(
                    json!({"jsonrpc":"2.0","id":"gw-session","result":{"sessionId":"session"}}),
                )
                + &expect_request("fixture"),
        ),
    ] {
        let completed = match provider {
            Provider::Claude => {
                json!({"type":"result","subtype":"success","session_id":"session","is_error":false})
            }
            Provider::Codex => {
                json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}})
            }
            Provider::Cursor => {
                json!({"jsonrpc":"2.0","id":"gw-prompt","result":{"stopReason":"end_turn"}})
            }
        };
        fs::write(
            &cli,
            format!(
                "#!/bin/sh\n{body}{}{}{}IFS= read -r ignored\nexit 0\n",
                print(request.clone()) + &print(request),
                expect_request(response),
                print(completed)
            ),
        )
        .unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
        let (_tx, rx) = watch::channel(Stop::KeepRunning);
        let approvals = std::sync::Arc::new(AtomicUsize::new(0));
        let reported = approvals.clone();
        let outcome = tokio::time::timeout(
            std::time::Duration::from_secs(4),
            process::Run {
                provider,
                program: cli.as_os_str(),
                root: &directory.path().canonicalize().unwrap(),
                path: OsStr::new("/usr/bin:/bin"),
                prompt: &prompt,
                session: None,
            }
            .run(
                rx,
                |_, gate| gate().map_err(|error| error.to_string()),
                |_, _, _, _| {},
                Some(Box::new(move |event| {
                    if let process::ApprovalEvent::Requested(request, reply) = event {
                        reported.fetch_add(1, Ordering::Relaxed);
                        reply.send(request.allowed.unwrap()).unwrap();
                    }
                })),
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(approvals.load(Ordering::Relaxed), 1);
        assert!(outcome.status.success() && outcome.observation.complete && outcome.quiescent);
    }
}

#[test]
fn codex_resume_keeps_process_trust_and_refuses_a_different_worktree() {
    use super::protocol::Protocol;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let mut protocol = Protocol::new(Provider::Codex, &root, "fixture".into(), Some("session-id"));
    let mut observation = Observation::default();
    let init = protocol.receive(&json!({"id":"gw-initialize","result":{}}), &mut observation);
    let resume = &init.messages[1];
    assert_eq!(resume["method"], "thread/resume");
    assert_eq!(
        resume["params"],
        json!({"threadId":"session-id","excludeTurns":true})
    );
    let wrong_root = protocol.receive(
        &json!({"id":"gw-session","result":{"cwd":"/","thread":{"id":"session-id"}}}),
        &mut observation,
    );
    assert!(wrong_root.done && wrong_root.messages.is_empty());
    assert!(observation.session_id.is_none());
}

#[test]
fn codex_permissions_bind_to_the_current_turn_and_keep_structured_limit_detection() {
    use super::protocol::Protocol;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let mut protocol = Protocol::new(Provider::Codex, &root, "fixture".into(), None);
    let mut observation = Observation::default();
    protocol.receive(&json!({"id":"gw-initialize","result":{}}), &mut observation);
    protocol.receive(
        &json!({"id":"gw-session","result":{"cwd":root,"thread":{"id":"thread"}}}),
        &mut observation,
    );
    protocol.receive(
        &json!({"method":"turn/started","params":{"threadId":"thread","turn":{"id":"current"}}}),
        &mut observation,
    );
    let result = protocol.receive(
        &json!({"id":4,"method":"item/commandExecution/requestApproval","params":{
        "threadId":"thread","turnId":"stale","command":"git push"}}),
        &mut observation,
    );
    assert!(result.approval.is_none() && result.messages[0]["error"].is_object());
    let result = protocol.receive(&json!({"method":"turn/completed","params":{
        "threadId":"thread","turn":{"id":"current","status":"failed","error":{"codexErrorInfo":"usageLimitExceeded","message":"Localized error"}}}}), &mut observation);
    assert!(result.done);
    assert_eq!(observation.limit.unwrap().state, UsageState::SuspectedLimit);
}

#[tokio::test]
async fn oversized_cli_messages_fail_without_waiting_for_the_line_to_end() {
    let mut stream = tokio::io::BufReader::new(&b"unbounded fixture"[..]);
    let error = super::usage::FrameReader::default()
        .read(&mut stream, 5)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}
