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
        &json!({"id":"gw-session","result":{"sessionId":"cursor-session","models":{"currentModelId":"cursor-model"}}}),
        &mut observation,
    );
    assert_eq!(observation.activity.model.as_deref(), Some("cursor-model"));
    for (update, expected) in [
        (
            json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"discard"}}),
            ActivityPhase::Thinking,
        ),
        (
            json!({"sessionUpdate":"tool_call","toolCallId":"one","status":"in_progress"}),
            ActivityPhase::Tool,
        ),
        (
            json!({"sessionUpdate":"tool_call","toolCallId":"two","status":"pending"}),
            ActivityPhase::Tool,
        ),
        (
            json!({"sessionUpdate":"tool_call_update","toolCallId":"one","status":"completed"}),
            ActivityPhase::Tool,
        ),
        (
            json!({"sessionUpdate":"tool_call_update","toolCallId":"two","status":"completed"}),
            ActivityPhase::Running,
        ),
    ] {
        let event = protocol.receive(
            &json!({"method":"session/update","params":{"sessionId":"cursor-session","update":update}}),
            &mut observation,
        );
        assert!(event.lines.is_empty());
        assert_eq!(observation.activity.phase, expected);
    }
    assert!(observation.transcript.is_empty());
    let code = "example line\n".repeat(800);
    for text in ["```text\n", code.as_str(), "```"] {
        let update = protocol.receive(
            &json!({"method":"session/update","params":{"sessionId":"cursor-session","update":{
                "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}
            }}}),
            &mut observation,
        );
        assert!(update.lines.is_empty());
        assert_eq!(observation.activity.phase, ActivityPhase::Responding);
        assert!(update.live_changed);
    }
    assert!(protocol.live_preview().contains("example line"));
    let complete = protocol.receive(
        &json!({"id":"gw-prompt","result":{"stopReason":"end_turn"}}),
        &mut observation,
    );
    assert!(complete.done && observation.complete);
    assert_eq!(complete.lines.len(), 1);
    assert_eq!(complete.lines[0].text, format!("```text\n{code}```"));
    assert!(protocol.live_preview().is_empty());
}

#[test]
fn claude_stream_reports_activity_without_publishing_thoughts_or_partial_output() {
    let mut observation = Observation::default();
    for (event, expected) in [
        (
            json!({"type":"message_start","message":{"model":"claude-model"}}),
            ActivityPhase::Running,
        ),
        (
            json!({"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"discard"}}),
            ActivityPhase::Thinking,
        ),
        (
            json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"partial"}}),
            ActivityPhase::Responding,
        ),
        (
            json!({"type":"content_block_start","content_block":{"type":"tool_use","name":"Bash"}}),
            ActivityPhase::Tool,
        ),
    ] {
        let lines = observation.event(
            Provider::Claude,
            &json!({"type":"stream_event","event":event}),
        );
        assert!(lines.is_empty());
        assert_eq!(observation.activity.phase, expected);
    }
    assert!(observation.transcript.is_empty());
    assert_eq!(observation.activity.model.as_deref(), Some("claude-model"));
}

#[test]
fn claude_shows_live_public_text_and_masks_credentials_across_chunks() {
    use super::protocol::Protocol;
    let directory = tempfile::tempdir().unwrap();
    let mut protocol = Protocol::new(Provider::Claude, directory.path(), "fixture".into(), None);
    let mut observation = Observation::default();
    protocol.receive(&json!({"type":"control_response","response":{"request_id":"gw-initialize","subtype":"success"}}), &mut observation);
    for (delta, parent, expected) in [
        (json!({"type":"thinking_delta","thinking":"비공개 추론"}), None, ""),
        (json!({"type":"text_delta","text":"하위 작업 내용 "}), Some("tool"), ""),
        (json!({"type":"text_delta","text":"연결을 확인합니다 sk-fix"}), None, "연결을 확인합니다"),
        (json!({"type":"text_delta","text":"tureonly123456 "}), None, "연결을 확인합니다 [redacted]"),
    ] {
        let event = json!({"type":"stream_event","parent_tool_use_id":parent,"event":{"type":"content_block_delta","delta":delta}});
        assert!(protocol.receive(&event, &mut observation).lines.is_empty());
        assert_eq!(protocol.live_preview(), expected);
        assert!(observation.transcript.is_empty());
    }
    let final_message = json!({"type":"assistant","message":{"content":[{"type":"text","text":"연결을 확인합니다 sk-fixtureonly123456 완료."}]}});
    let result = protocol.receive(&final_message, &mut observation);
    assert_eq!(result.lines.len(), 1);
    assert_eq!(result.lines[0].text, "연결을 확인합니다 [redacted] 완료.");
    assert!(protocol.live_preview().is_empty());
}

#[test]
fn codex_activity_follows_the_current_thread_and_rerouted_model() {
    use super::protocol::Protocol;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let mut protocol = Protocol::new(Provider::Codex, &root, "fixture".into(), None);
    let mut observation = Observation::default();
    protocol.receive(&json!({"id":"gw-initialize","result":{}}), &mut observation);
    protocol.receive(
        &json!({"id":"gw-session","result":{"cwd":root,"thread":{"id":"thread"},"model":"first-model"}}),
        &mut observation,
    );
    assert_eq!(observation.activity.model.as_deref(), Some("first-model"));
    for (method, thread, extra, expected) in [
        (
            "item/reasoning/summaryTextDelta",
            "other",
            json!({"delta":"discard"}),
            ActivityPhase::Running,
        ),
        (
            "item/reasoning/summaryTextDelta",
            "thread",
            json!({"delta":"discard"}),
            ActivityPhase::Thinking,
        ),
        (
            "model/rerouted",
            "thread",
            json!({"toModel":"routed-model"}),
            ActivityPhase::Thinking,
        ),
        (
            "item/started",
            "thread",
            json!({"item":{"id":"tool","type":"mcpToolCall"}}),
            ActivityPhase::Tool,
        ),
        (
            "item/completed",
            "thread",
            json!({"item":{"id":"tool","type":"mcpToolCall"}}),
            ActivityPhase::Running,
        ),
        (
            "item/agentMessage/delta",
            "thread",
            json!({"itemId":"reply","delta":"작업 중입니다 "}),
            ActivityPhase::Responding,
        ),
    ] {
        let mut params = extra;
        params["threadId"] = json!(thread);
        let event = protocol.receive(&json!({"method":method,"params":params}), &mut observation);
        assert_eq!(observation.activity.phase, expected);
        assert!(event.lines.is_empty());
    }
    assert!(observation.transcript.is_empty());
    assert_eq!(observation.activity.model.as_deref(), Some("routed-model"));
    assert_eq!(protocol.live_preview(), "작업 중입니다");
    let complete = protocol.receive(&json!({"method":"item/completed","params":{
        "threadId":"thread","item":{"id":"reply","type":"agentMessage","text":"작업 중입니다. 거의 끝났습니다."}
    }}), &mut observation);
    assert_eq!(complete.lines.len(), 1);
    assert!(protocol.live_preview().is_empty());
}

#[test]
fn managed_prompt_sends_image_in_the_provider_input_format() {
    use super::protocol::Protocol;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let input = [ImageInput {
        mime_type: "image/png".into(),
        data: "iVBORw0KGgo=".into(),
        name: None,
    }];

    for provider in PROVIDERS {
        let mut protocol = Protocol::new(provider, &root, "확인".into(), None).with_images(&input);
        let mut observation = Observation::default();
        let reply = match provider {
            Provider::Claude => protocol.receive(
                &json!({"type":"control_response","response":{"request_id":"gw-initialize","subtype":"success"}}),
                &mut observation,
            ),
            Provider::Codex => {
                protocol.receive(&json!({"id":"gw-initialize","result":{}}), &mut observation);
                protocol.receive(
                    &json!({"id":"gw-session","result":{"cwd":root,"thread":{"id":"codex-session"}}}),
                    &mut observation,
                )
            }
            Provider::Cursor => {
                protocol.receive(
                    &json!({"id":"gw-initialize","result":{"protocolVersion":1,"agentCapabilities":{"promptCapabilities":{"image":true}}}}),
                    &mut observation,
                );
                protocol.receive(
                    &json!({"id":"gw-session","result":{"sessionId":"cursor-session"}}),
                    &mut observation,
                )
            }
        };
        let (content, image) = match provider {
            Provider::Claude => (
                &reply.messages[0]["message"]["content"],
                json!({
                    "type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgo="}
                }),
            ),
            Provider::Codex => (
                &reply.messages[0]["params"]["input"],
                json!({
                    "type":"image","url":"data:image/png;base64,iVBORw0KGgo="
                }),
            ),
            Provider::Cursor => (
                &reply.messages[0]["params"]["prompt"],
                json!({
                    "type":"image","mimeType":"image/png","data":"iVBORw0KGgo="
                }),
            ),
        };
        assert_eq!(content[0]["text"], "확인");
        assert_eq!(content[1], image);
    }

    let mut cursor =
        Protocol::new(Provider::Cursor, &root, "확인".into(), None).with_images(&input);
    let mut observation = Observation::default();
    let unsupported = cursor.receive(
        &json!({"id":"gw-initialize","result":{"protocolVersion":1,"agentCapabilities":{"promptCapabilities":{"image":false}}}}),
        &mut observation,
    );
    assert!(unsupported.done && unsupported.messages.is_empty());
    assert!(observation.failure == Some(super::usage::Failure::ImageInput));
}

#[test]
fn attachment_checkpoint_validates_input_and_removes_uncommitted_sets() {
    let directory = tempfile::tempdir().unwrap();
    let image = ImageInput {
        mime_type: "image/png".into(),
        data: "iVBORw0KGgo=".into(),
        name: Some("../screen\u{7}shot.png".into()),
    };
    let forged = ImageInput {
        mime_type: "image/jpeg".into(),
        ..image.clone()
    };
    assert!(images::Staged::save(directory.path(), &[forged]).is_err());
    assert!(images::Staged::save(directory.path(), &vec![image.clone(); 101]).is_err());

    let staged = images::Staged::save(directory.path(), &[image]).unwrap();
    let id = staged.id;
    assert_eq!(images::load(directory.path(), Some(id)).unwrap().len(), 1);
    drop(staged);
    assert!(images::load(directory.path(), Some(id)).is_err());
    assert!(images::load(directory.path(), None).unwrap().is_empty());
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
fn cursor_cli_usage_reports_the_subscription_percent_and_reset_time() {
    let mut payload = json!({
        "status": "ok", "period": "monthly", "usedPercent": 3.18181818,
        "resetsAt": "2026-12-02T04:45:47Z", "payAsYouGo": {"mode":"disabled"}
    });
    let status = super::usage::cursor_usage(&payload).unwrap();
    assert_eq!(status.state, UsageState::Available);
    assert_eq!(status.authenticated, Some(true));
    assert_eq!(status.windows[0].used_percent, Some(3.18181818));
    assert_eq!(status.windows[0].reset_at, Some(1796186747000));
    assert_eq!(status.windows[0].model_id, None);
    payload["usedPercent"] = json!(100);
    assert_eq!(
        super::usage::cursor_usage(&payload).unwrap().state,
        UsageState::Exhausted
    );
    payload["payAsYouGo"]["mode"] = json!("enabled");
    let metered = super::usage::cursor_usage(&payload).unwrap();
    assert_eq!(metered.state, UsageState::Unknown);
    assert!(metered.windows[0].exhausted);
    assert!(super::usage::cursor_usage(&json!({"status":"ok"})).is_none());
}

#[test]
fn claude_cli_usage_reads_subscription_and_model_windows() {
    let mut response = json!({
        "rate_limits_available": true,
        "rate_limits": {
            "five_hour": {"utilization": 22, "resets_at": "2026-12-02T04:45:47.488382Z"},
            "seven_day": {"utilization": 30},
            "seven_day_sonnet": {"utilization": 100},
            "seven_day_opus": null,
            "model_scoped": [{"display_name":"Fable","utilization":18}]
        }
    });
    let status = super::usage::claude_usage(&response).unwrap();
    assert_eq!(status.remaining_percent, Some(70.0));
    assert_eq!(status.windows.len(), 4);
    assert_eq!(status.windows[0].reset_at, Some(1_796_186_747_000));
    assert!(status.windows[2].exhausted);
    assert_eq!(status.windows[2].model_id.as_deref(), Some("Sonnet"));
    assert_eq!(status.windows[3].model_id.as_deref(), Some("Fable"));
    response["rate_limits_available"] = json!(false);
    assert!(super::usage::claude_usage(&response).is_none());
}

#[test]
fn model_quotas_keep_separate_windows_and_alert_once_per_exhaustion() {
    use super::monitor::{Alert, Tracker};
    let fixture = json!({
        "rateLimitsByLimitId": {
            "codex": {"primary":{"usedPercent":0,"windowDurationMins":300,"resetsAt":110}},
            "spark": {"normalModelSlug":"spark","primary":{"usedPercent":100,"windowDurationMins":300,"resetsAt":100}}
        }
    });
    let mut status = codex_usage(&fixture);
    let mut tracker = Tracker::default();
    let spark = "Codex spark 5시간 한도".to_owned();
    let account = "Codex 5시간 한도".to_owned();
    assert_eq!(
        tracker.update(&[status.clone()], 99_000),
        vec![Alert::Exhausted(spark.clone())]
    );
    assert!(tracker.update(&[status.clone()], 99_500).is_empty());
    assert_eq!(
        tracker.update(&[status.clone()], 100_000),
        vec![Alert::ResetDue(spark.clone())]
    );
    assert!(tracker.update(&[status.clone()], 101_000).is_empty());
    let spark_index = status
        .windows
        .iter()
        .position(|window| window.model_id.is_some())
        .unwrap();
    status.windows[spark_index].reset_at = Some(200_000);
    assert_eq!(
        tracker.update(std::slice::from_ref(&status), 110_000),
        vec![Alert::ResetDue(account)]
    );
    status.windows[spark_index].exhausted = false;
    status.windows[spark_index].used_percent = Some(40.0);
    assert!(
        tracker
            .update(std::slice::from_ref(&status), 120_000)
            .is_empty()
    );
    status.windows[spark_index].exhausted = true;
    status.windows[spark_index].used_percent = Some(100.0);
    assert_eq!(
        tracker.update(&[status], 130_000),
        vec![Alert::Exhausted(spark)]
    );
}

#[test]
fn exhaustion_alert_survives_incomplete_usage_refreshes_and_reset_estimate_changes() {
    use super::monitor::{Alert, Tracker};
    let mut status = codex_usage(&json!({
        "accountId":"fixture",
        "rateLimits":{"primary":{"usedPercent":100,"windowDurationMins":300,"resetsAt":300}}
    }));
    let mut tracker = Tracker::default();
    let label = "Codex 5시간 한도".to_owned();
    assert_eq!(
        tracker.update(std::slice::from_ref(&status), 60_000),
        vec![Alert::Exhausted(label.clone())]
    );

    status.windows[0].reset_at = Some(360_000);
    assert!(
        tracker
            .update(std::slice::from_ref(&status), 120_000)
            .is_empty()
    );
    let mut incomplete = status.clone();
    incomplete.windows.clear();
    assert!(tracker.update(&[incomplete], 180_000).is_empty());
    assert!(
        tracker
            .update(std::slice::from_ref(&status), 240_000)
            .is_empty()
    );

    let mut reset_only = status.clone();
    reset_only.windows[0].reset_at = None;
    reset_only.windows[0].used_percent = None;
    reset_only.windows[0].exhausted = false;
    assert!(tracker.update(&[reset_only], 300_000).is_empty());
    assert!(
        tracker
            .update(std::slice::from_ref(&status), 330_000)
            .is_empty()
    );
    assert_eq!(
        tracker.update(&[status], 360_000),
        vec![Alert::ResetDue(label)]
    );
}

#[test]
fn claude_rate_events_capture_model_and_reset_without_using_unreported_percentages() {
    let mut observed = Observation::default();
    observed.event(
        Provider::Claude,
        &json!({
            "type":"rate_limit_event","rate_limit_info":{
                "status":"allowed","rateLimitType":"seven_day_sonnet","resetsAt":150
            }
        }),
    );
    let window = &observed.windows[0];
    assert_eq!(window.model_id.as_deref(), Some("Sonnet"));
    assert_eq!(window.reset_at, Some(150_000));
    assert_eq!(window.used_percent, None);
    assert!(!window.exhausted);
    assert!(observed.limit.is_none());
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
        initial_provider: None,
        attempts: vec![],
        turn: 0,
        has_prompt: true,
        attachment_set: None,
        failover_count: 0,
        auto_failover_enabled: true,
        message: None,
        created_at: now,
        updated_at: now,
        revision: 1,
        anchor: None,
        worktree_review: None,
        process_group: None,
        models: HashMap::new(),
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
fn requires_verified_limits_and_blocks_unapproved_automation() {
    let mut settings = Settings {
        enabled: true,
        mode: Mode::Automatic,
        ..Settings::default()
    };
    let task = task(Path::new("/fixture"));
    assert!(automatic(&settings, &task, true, true));
    assert!(!automatic(&settings, &task, false, true));
    assert!(!automatic(&settings, &task, true, false));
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
    store::requirements(dir.path(), &task_id, 0, "token=sensitive-value", true).unwrap();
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
            images: &[],
            model: None,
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
async fn a_completed_agent_cleans_up_helpers_it_leaves_running() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("fake-agent");
    let prompt = dir.path().join("prompt.txt");
    let helper = dir.path().join("helper.pid");
    fs::write(&prompt, "fixture\n").unwrap();
    fs::write(
        &executable,
        format!(
            "#!/bin/sh\nIFS= read -r prompt\nsleep 30 </dev/null >/dev/null 2>&1 &\necho $! > '{}'\nprintf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"codex-session\"}}' '{{\"type\":\"turn.completed\"}}'\n",
            helper.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let (_tx, rx) = watch::channel(Stop::KeepRunning);
    let result = process::Run {
        provider: Provider::Codex,
        program: executable.as_os_str(),
        root: dir.path(),
        path: &path,
        prompt: &prompt,
        session: None,
        images: &[],
        model: None,
    }
    .execute(
        rx,
        |_, gate| gate().map_err(|error| error.to_string()),
        |_, _, _, _| {},
    )
    .await
    .unwrap();

    assert!(result.status.success() && result.observation.complete);
    assert!(result.quiescent, "a finished agent must not be reported as failed because of leftover helpers");
    let pid: libc::pid_t = fs::read_to_string(&helper).unwrap().trim().parse().unwrap();
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "the leftover helper should be stopped");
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
        images: &[],
        model: None,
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
        images: &[],
        model: None,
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
fn claude_session_grants_cover_the_whole_tool_kind_for_the_session_only() {
    use super::approval::claude_request;
    // Shape captured from Claude Code 2.1 for a `cd` outside the working directory.
    let request = claude_request(&json!({"type":"control_request","request_id":"p1","request":{
        "subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1",
        "input":{"command":"cd /work/other && ls","description":"List files"},
        "blocked_path":"/work/other",
        "permission_suggestions":[
            {"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"cd /work/other && ls"}],"behavior":"allow","destination":"localSettings"},
            {"type":"addRules","rules":[{"toolName":"Read","ruleContent":"//work/other/**"}],"behavior":"allow","destination":"session"},
            {"type":"addDirectories","directories":["/work/shared"],"destination":"projectSettings"},
            {"type":"setMode","mode":"bypassPermissions","destination":"session"},
            {"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"rm *"}],"behavior":"deny","destination":"session"},
            {"type":"replaceRules","rules":[{"toolName":"Bash"}],"behavior":"allow","destination":"session"},
            {"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"echo token=secret-value"}],"behavior":"allow","destination":"session"}
        ]
    }})).unwrap();
    let once = &request.allowed.as_ref().unwrap()["response"]["response"];
    assert!(once.get("updatedPermissions").is_none());
    let session = &request.session_allowed.as_ref().unwrap()["response"]["response"];
    assert_eq!(session["behavior"], "allow");
    assert_eq!(session["updatedInput"]["command"], "cd /work/other && ls");
    assert_eq!(
        session["updatedPermissions"],
        json!([
            {"type":"addRules","rules":[{"toolName":"Bash"}],"behavior":"allow","destination":"session"},
            {"type":"addRules","rules":[{"toolName":"Read","ruleContent":"//work/other/**"}],"behavior":"allow","destination":"session"},
            {"type":"addDirectories","directories":["/work/shared"],"destination":"session"}
        ])
    );
    assert_eq!(
        request.session_scope,
        ["모든 명령 실행", "읽기: /work/other/**", "작업 폴더 추가: /work/shared"]
    );
    let other = claude_request(&json!({"type":"control_request","request_id":"p2","request":{
        "subtype":"can_use_tool","tool_name":"Bash","input":{"command":"npm test","description":"Run tests"},
        "permission_suggestions":[{"type":"setMode","mode":"acceptEdits","destination":"session"}]
    }})).unwrap();
    assert_eq!(other.session_key, request.session_key, "any command shares the grant");
    assert_eq!(other.session_scope, ["모든 명령 실행"]);

    let edit = |tool: &str, id: &str| claude_request(&json!({"type":"control_request","request_id":id,"request":{
        "subtype":"can_use_tool","tool_name":tool,"input":{"file_path":format!("/work/{id}.md"),"content":"x"}
    }})).unwrap();
    let (write, edited) = (edit("Write", "a"), edit("Edit", "b"));
    assert_eq!(write.session_key, edited.session_key, "writes and edits share the grant");
    assert_ne!(write.session_key, request.session_key);
    assert_eq!(write.session_scope, ["모든 파일 편집"]);
    assert_eq!(
        write.session_allowed.unwrap()["response"]["response"]["updatedPermissions"][0]["rules"],
        json!([{"toolName":"Edit"},{"toolName":"Write"},{"toolName":"MultiEdit"},{"toolName":"NotebookEdit"}])
    );
    let mcp = edit("mcp__jandi__send_message", "c");
    assert_eq!(mcp.session_scope, ["mcp__jandi__send_message 도구 전체"]);
    assert_ne!(mcp.session_key, write.session_key);
}

#[test]
fn cursor_session_grants_follow_the_tool_kind() {
    use super::approval::cursor_request;
    let call = |kind: &str, input: serde_json::Value| cursor_request(&json!({"id":9,"method":"session/request_permission","params":{
        "sessionId":"s","toolCall":{"toolCallId":"t","kind":kind,"title":"Run","rawInput":input},
        "options":[{"kind":"allow_once","optionId":"once"},{"kind":"reject_once","optionId":"no"}]}}), None).unwrap();
    let push = call("execute", json!({"command":"git push"}));
    let test = call("execute", json!({"command":"npm test"}));
    assert_eq!(push.session_key, test.session_key);
    assert_eq!(push.session_scope, ["모든 명령 실행"]);
    let edit = call("edit", json!({"path":"a.rs"}));
    assert_eq!(edit.session_scope, ["모든 파일 변경"]);
    assert_ne!(edit.session_key, push.session_key);
    let (one, two) = (call("other", json!({"x":1})), call("other", json!({"x":2})));
    assert!(one.session_scope.is_empty() && one.session_key.is_some());
    assert_ne!(one.session_key, two.session_key, "unclassified tools keep the exact grant");
}

#[test]
fn provider_approvals_reject_hidden_or_missing_details() {
    use super::approval::{claude_request, codex_request, cursor_request};
    let empty = claude_request(&json!({"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":" "}}})).unwrap();
    assert!(empty.allowed.is_none());
    let unknown = codex_request(&json!({"id":8,"method":"item/commandExecution/requestApproval","params":{"reason":"auth"}}), None).unwrap();
    assert!(unknown.allowed.is_none());
    let cursor = cursor_request(&json!({"id":9,"method":"session/request_permission","params":{
        "toolCall":{"kind":"execute","title":"Execute"},"options":[{"kind":"allow_always","optionId":"remember"}]}}), None).unwrap();
    assert!(cursor.allowed.is_none());
}

#[test]
fn provider_approvals_mask_secrets_and_shorten_large_input_instead_of_hiding_it() {
    use super::approval::{claude_request, cursor_request};
    let secret = claude_request(&json!({"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"echo token=secret-value"}}})).unwrap();
    assert!(!secret.detail.contains("secret-value") && secret.detail.contains("[redacted]"));
    assert_eq!(
        secret.allowed.unwrap()["response"]["response"]["updatedInput"]["command"],
        "echo token=secret-value",
        "the Agent runs the original input, only the shown text is masked"
    );

    let content = format!("\u{1b}[1m{}", "fn task_management_service() {}\n".repeat(2_000));
    let write = claude_request(&json!({"type":"control_request","request_id":"p2","request":{"subtype":"can_use_tool","tool_name":"Write",
        "input":{"file_path":"/work/a.rs","content":content}}})).unwrap();
    assert!(write.allowed.is_some());
    assert!(write.detail.contains("/work/a.rs") && write.detail.contains("자 생략"));
    assert!(write.detail.chars().count() < 13_000 && !write.detail.contains('\u{1b}'));

    let options = json!([{"kind":"allow_once","optionId":"once"},{"kind":"reject_once","optionId":"no"}]);
    let id = "call-1-0\nfc_1_0";
    let large = cursor_request(&json!({"id":3,"method":"session/request_permission","params":{"sessionId":"s",
        "toolCall":{"toolCallId":id,"kind":"edit","title":"Write `a.rs`","rawInput":{"file_path":"a.rs","content":content}},
        "options":options}}), None).unwrap();
    assert!(large.allowed.is_some() && large.session_key.is_some());
    let fetch = cursor_request(&json!({"id":4,"method":"session/request_permission","params":{"sessionId":"s",
        "toolCall":{"toolCallId":id,"kind":"fetch","title":"Fetch: https://example.com"},"options":options}}), None).unwrap();
    assert!(fetch.allowed.is_some() && fetch.detail.contains("https://example.com"));
    let other = cursor_request(&json!({"id":5,"method":"session/request_permission","params":{"sessionId":"s",
        "toolCall":{"toolCallId":id,"kind":"other","title":"Search","rawInput":{"q":content}},"options":options}}), None).unwrap();
    assert!(other.allowed.is_some() && other.session_key.is_none(), "a shortened call is never granted for the session");
}

#[test]
fn cursor_permission_uses_the_input_of_a_tool_call_with_a_multiline_id() {
    use super::protocol::Protocol;
    let directory = tempfile::tempdir().unwrap();
    let mut protocol = Protocol::new(Provider::Cursor, directory.path(), "fixture".into(), None);
    let mut observation = Observation::default();
    protocol.receive(&json!({"id":"gw-initialize","result":{"protocolVersion":1}}), &mut observation);
    protocol.receive(&json!({"id":"gw-session","result":{"sessionId":"s"}}), &mut observation);
    // Shape captured from cursor-agent 2026.12 (`acp`): the ID spans two lines.
    let id = "call-53e4-0\nfc_f844_0";
    protocol.receive(&json!({"method":"session/update","params":{"sessionId":"s","update":{
        "sessionUpdate":"tool_call","toolCallId":id,"title":"run_terminal_command","rawInput":{"command":"ls -la"}}}}), &mut observation);
    let update = protocol.receive(&json!({"jsonrpc":"2.0","id":0,"method":"session/request_permission","params":{"sessionId":"s",
        "toolCall":{"toolCallId":id,"kind":"execute","title":"Execute `ls -la`"},
        "options":[{"optionId":"allow-once","name":"Yes","kind":"allow_once"},{"optionId":"reject-once","name":"No","kind":"reject_once"}]}}), &mut observation);
    let approval = update.approval.expect("permission request");
    assert!(approval.allowed.is_some());
    assert!(approval.detail.contains("ls -la"));
}

#[test]
fn questions_that_mention_secrets_are_still_asked() {
    let request = approval::claude_request(&json!({
        "type":"control_request","request_id":"ask-2","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion",
            "input":{"questions":[{"header":"인증","question":"Authorization: Bearer abcdef123456 값을 그대로 쓸까요?",
                "options":[{"label":"token=abcdef123456 사용"},{"label":"새로 발급"}]}]}}
    })).unwrap();
    let prompts = request.questions.unwrap();
    let reply = prompts.reply(&request.wire_id, [("0".into(), vec!["token=abcdef123456 사용".into()])].into()).unwrap();
    assert_eq!(
        reply["response"]["response"]["updatedInput"]["answers"]["Authorization: Bearer abcdef123456 값을 그대로 쓸까요?"],
        "token=abcdef123456 사용"
    );
}

#[test]
fn questions_require_explicit_replies_in_each_cli_format() {
    let claude = approval::claude_request(&json!({
        "type":"control_request","request_id":"ask-1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion",
            "input":{"questions":[{"header":"기능","question":"어떤 기능을 적용할까요?","multiSelect":true,
                "options":[{"label":"파일 보기","description":"현재 파일 목록"},{"label":"기록","description":"커밋 이력"}]}]}}
    })).unwrap();
    assert!(claude.allowed.is_none() && claude.session_key.is_none());
    let prompts = claude.questions.unwrap();
    assert!(prompts.reply(&claude.wire_id, Default::default()).is_err());
    let reply = prompts.reply(&claude.wire_id, [("0".into(), vec!["파일 보기".into(), "기록".into()])].into()).unwrap();
    assert_eq!(reply["response"]["request_id"], "ask-1");
    assert_eq!(reply["response"]["response"]["updatedInput"]["answers"]["어떤 기능을 적용할까요?"], "파일 보기, 기록");

    let codex = approval::codex_request(&json!({"id":71,"method":"item/tool/requestUserInput","params":{
        "questions":[{"id":"theme","header":"테마","question":"어떤 테마를 사용할까요?","isOther":false,
            "options":[{"label":"Dark","description":"어두운 테마"}]}]
    }}), None).unwrap();
    assert!(codex.allowed.is_none() && codex.session_key.is_none());
    let prompts = codex.questions.unwrap();
    assert!(prompts.reply(&codex.wire_id, [("theme".into(), vec!["forged".into()])].into()).is_err());
    let reply = prompts.reply(&codex.wire_id, [("theme".into(), vec!["Dark".into()])].into()).unwrap();
    assert_eq!(reply, json!({"id":71,"result":{"answers":{"theme":{"answers":["Dark"]}}}}));
}

#[test]
fn session_approval_covers_the_same_kind_of_request_in_the_exact_agent_session() {
    use super::approval::{SessionApprovals, SessionPermission, codex_request};
    let mut wire = json!({
        "id": 1,
        "method": "item/commandExecution/requestApproval",
        "params": {
            "threadId":"thread","turnId":"turn1","itemId":"item1",
            "command":"git push origin io","cwd":"/checkout",
            "availableDecisions":["accept","acceptForSession","decline"]
        }
    });
    let first = codex_request(&wire, None).unwrap();
    let original = SessionPermission {
        repository_id: "repository".into(),
        task_id: "task".into(),
        provider: Provider::Codex,
        session_id: "thread".into(),
        key: first.session_key.unwrap(),
    };
    let mut approvals = SessionApprovals::default();
    assert!(!approvals.contains(&original));
    approvals.remember(original.clone());

    wire["id"] = json!(2);
    wire["params"]["turnId"] = json!("turn2");
    wire["params"]["itemId"] = json!("item2");
    wire["params"]["reason"] = json!("다시 실행");
    let repeated = codex_request(&wire, None).unwrap();
    assert_eq!(
        repeated.allowed,
        Some(json!({"id":2,"result":{"decision":"accept"}}))
    );
    assert_eq!(repeated.session_key.as_deref(), Some(original.key.as_str()));
    assert_eq!(repeated.session_scope, ["모든 명령 실행"]);
    for (field, changed) in [
        ("command", json!("npm test")),
        ("cwd", json!("/other-checkout")),
        ("additionalPermissions", json!({"network":{"enabled":true}})),
    ] {
        let mut changed_wire = wire.clone();
        changed_wire["params"][field] = changed;
        let request = codex_request(&changed_wire, None).unwrap();
        assert_eq!(request.session_key.as_deref(), Some(original.key.as_str()), "{field}");
    }
    let mut network = wire.clone();
    network["params"]["networkApprovalContext"] = json!({"host":"example.com","protocol":"https"});
    let network = codex_request(&network, None).unwrap();
    assert_eq!(network.session_scope, ["모든 네트워크 접근"]);
    assert_ne!(network.session_key.as_deref(), Some(original.key.as_str()));
    let edit = codex_request(
        &json!({"id":3,"method":"item/fileChange/requestApproval","params":{"threadId":"thread"}}),
        Some(&json!({"changes":[{"path":"src/main.rs","kind":"update"}]})),
    )
    .unwrap();
    assert_eq!(edit.session_scope, ["모든 파일 변경"]);
    assert_ne!(edit.session_key.as_deref(), Some(original.key.as_str()));
    for permission in [
        SessionPermission {
            repository_id: "other".into(),
            ..original.clone()
        },
        SessionPermission {
            task_id: "other".into(),
            ..original.clone()
        },
        SessionPermission {
            provider: Provider::Claude,
            ..original.clone()
        },
        SessionPermission {
            session_id: "other".into(),
            ..original.clone()
        },
    ] {
        assert!(!approvals.contains(&permission));
    }
    approvals.retain_task_session("task", Some((Provider::Codex, "thread")));
    assert!(approvals.contains(&original));
    approvals.retain_task_session("task", Some((Provider::Codex, "new-thread")));
    assert!(!approvals.contains(&original));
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
                images: &[],
                model: None,
            }
            .run(
                rx,
                |_, gate| gate().map_err(|error| error.to_string()),
                |_, _, _, _, _, _, _| {},
                Some(Box::new(move |event| {
                    if let process::ApprovalEvent::Requested { request, sink, .. } = event {
                        reported.fetch_add(1, Ordering::Relaxed);
                        sink.send(request.allowed.unwrap()).unwrap();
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

#[cfg(unix)]
#[tokio::test]
async fn runner_reports_a_live_reply_while_the_cli_is_still_running() {
    use std::{fs, os::unix::fs::PermissionsExt};

    let directory = tempfile::tempdir().unwrap();
    let cli = directory.path().join("fixture-cli");
    let prompt = directory.path().join("prompt");
    let observed = directory.path().join("preview-observed");
    fs::write(&prompt, "fixture").unwrap();
    fs::write(
        &cli,
        r#"#!/bin/sh
IFS= read -r line || exit 1
printf '%s\n' '{"type":"control_response","response":{"request_id":"gw-initialize","subtype":"success"}}'
IFS= read -r line || exit 1
printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"응답을 시작합니다 "}}}'
remaining=30
while [ ! -f preview-observed ]; do
    [ "$remaining" -gt 0 ] || exit 2
    remaining=$((remaining - 1))
    sleep 0.05
done
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"응답을 시작합니다. 작업 완료."}]}}'
printf '%s\n' '{"type":"result","subtype":"success","session_id":"session","is_error":false}'
IFS= read -r ignored
exit 0
"#,
    )
    .unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let (_tx, rx) = watch::channel(Stop::KeepRunning);
    let run = process::Run {
        provider: Provider::Claude,
        program: cli.as_os_str(),
        root: directory.path(),
        path: OsStr::new("/usr/bin:/bin"),
        prompt: &prompt,
        session: None,
        images: &[],
        model: None,
    };
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(4),
        run.run(
            rx,
            |_, gate| gate().map_err(|error| error.to_string()),
            move |_, lines, _, _, _, _, preview| {
                if preview == Some("응답을 시작합니다") {
                    assert!(lines.is_empty());
                    fs::write(&observed, b"ok").unwrap();
                }
            },
            Some(Box::new(|_| {})),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(result.status.success());
    assert!(result.observation.complete);
    assert!(result.observation.transcript.contains("작업 완료."));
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

#[test]
fn conversation_output_survives_reopening_and_keeps_the_newest_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let task_id = Uuid::new_v4().to_string();
    let block = |kind, text: &str| OutputBlock { kind, text: text.into() };
    assert!(store::output(dir.path(), &task_id).unwrap().is_empty());
    store::append_output(dir.path(), &task_id, &task_id, &block(OutputKind::User, "질문"), false, &[]).unwrap();
    store::append_output(dir.path(), &task_id, "attempt", &block(OutputKind::Assistant, "답변\n둘째 줄"), false, &[]).unwrap();
    let saved = store::output(dir.path(), &task_id).unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].block.kind, OutputKind::User);
    assert_eq!(saved[1].attempt_id, "attempt");
    assert_eq!(saved[1].block.text, "답변\n둘째 줄");

    let long = "가".repeat(20_000);
    for index in 0..40 {
        store::append_output(dir.path(), &task_id, "attempt", &block(OutputKind::Assistant, &format!("{index}{long}")), false, &[]).unwrap();
    }
    let path = store::task_dir(dir.path(), &task_id).unwrap().join("output.jsonl");
    assert!(std::fs::metadata(path).unwrap().len() <= 512 * 1024);
    let saved = store::output(dir.path(), &task_id).unwrap();
    assert!(saved.last().unwrap().block.text.starts_with("39"));
    assert!(store::output(dir.path(), "../escape").is_err());
}

#[test]
fn notifications_default_on_for_saved_settings_and_only_end_states_alert() {
    let saved: Settings = serde_json::from_value(json!({ "enabled": true, "retentionDays": 30 })).unwrap();
    assert_eq!(saved.notifications, Notifications { question: true, approval: true, completion: true, usage: true, schedule: true });
    let quiet: Settings = serde_json::from_value(json!({ "notifications": { "approval": false } })).unwrap();
    assert!(quiet.notifications.question && !quiet.notifications.approval && quiet.notifications.completion);
    assert!(quiet.notifications.usage && quiet.notifications.schedule);
    assert_eq!(saved.webhook, None);
    let mut hooked = Settings::default();
    hooked.webhook = Some("https://wh.jandi.com/connect-api/webhook/1/token".into());
    assert!(hooked.validate().is_ok());
    hooked.webhook = Some("http://wh.jandi.com/connect-api/webhook/1/token".into());
    assert!(hooked.validate().is_err());
    assert_eq!(completion_title(TaskStatus::Completed), Some("Agent 작업 완료"));
    assert_eq!(completion_title(TaskStatus::Failed), Some("Agent 작업 실패"));
    assert_eq!(completion_title(TaskStatus::AwaitingUser), Some("Agent 작업 확인 필요"));
    assert_eq!(completion_title(TaskStatus::Paused), None);
    assert_eq!(completion_title(TaskStatus::Cancelled), None);
}

#[test]
fn repository_roots_must_be_a_few_distinct_absolute_folders() {
    let with = |roots: &[&str]| Settings {
        repository_roots: roots.iter().map(|root| (*root).to_owned()).collect(),
        ..Settings::default()
    }
    .validate();
    assert!(with(&["/Users/name/projects", "/Volumes/work"]).is_ok());
    for roots in [&["relative/path"][..], &["/"], &["/a", "/a"], &["/a\0b"]] {
        assert!(with(roots).is_err(), "{roots:?}");
    }
    let many: Vec<_> = (0..=8).map(|index| format!("/root{index}")).collect();
    assert!(with(&many.iter().map(String::as_str).collect::<Vec<_>>()).is_err());
}

#[test]
fn codex_threads_start_and_resume_on_the_chosen_model() {
    use super::protocol::Protocol;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    for (session, method, params) in [
        (None, "thread/start", json!({"model":"gpt-6.2-astra"})),
        (
            Some("session-id"),
            "thread/resume",
            json!({"threadId":"session-id","excludeTurns":true,"model":"gpt-6.2-astra"}),
        ),
    ] {
        let mut protocol = Protocol::new(Provider::Codex, &root, "fixture".into(), session)
            .with_model(Some("gpt-6.2-astra"));
        let init = protocol.receive(&json!({"id":"gw-initialize","result":{}}), &mut Observation::default());
        assert_eq!(init.messages[1]["method"], method);
        assert_eq!(init.messages[1]["params"], params);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn print_mode_agents_receive_the_chosen_model_as_an_argument() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("fake-agent");
    let prompt = dir.path().join("prompt.txt");
    fs::write(&prompt, "fixture\n").unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    for (provider, expected, done) in [
        (
            Provider::Claude,
            "-p --verbose --output-format stream-json --model opus",
            r#"'{"type":"system","subtype":"init","session_id":"s"}' '{"type":"result","subtype":"success","is_error":false}'"#,
        ),
        (
            Provider::Codex,
            "exec --model gpt-6.2-astra --json --color never -",
            r#"'{"type":"thread.started","thread_id":"s"}' '{"type":"turn.completed"}'"#,
        ),
        (
            Provider::Cursor,
            "-p --output-format stream-json --model composer-2.5",
            r#"'{"type":"system","subtype":"init","session_id":"s"}' '{"type":"result","subtype":"success","is_error":false}'"#,
        ),
    ] {
        let model = expected.rsplit("--model ").next().unwrap().split(' ').next().unwrap();
        fs::write(
            &executable,
            format!("#!/bin/sh\nIFS= read -r prompt\n[ \"$*\" = \"{expected}\" ] || exit 22\nprintf '%s\\n' {done}\n"),
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let (_tx, rx) = watch::channel(Stop::KeepRunning);
        let result = process::Run {
            provider,
            program: executable.as_os_str(),
            root: dir.path(),
            path: &path,
            prompt: &prompt,
            session: None,
            images: &[],
            model: Some(model),
        }
        .execute(rx, |_, gate| gate().map_err(|error| error.to_string()), |_, _, _, _| {})
        .await
        .unwrap();
        assert!(result.status.success(), "{provider:?} got unexpected arguments");
    }
}

#[test]
fn model_lists_follow_each_cli_and_skip_defaults_and_unsafe_ids() {
    use super::usage::{claude_models, codex_models, cursor_models};
    let claude = claude_models(&json!({"models":[
        {"value":"default","displayName":"Default (recommended)"},
        {"value":"opus","displayName":"Opus 5.5","description":"For complex work"},
        {"value":"--danger","displayName":"Bad"}
    ]}));
    assert_eq!(claude, vec![ModelOption {
        id: "opus".into(), label: "Opus 5.5".into(), description: Some("For complex work".into()),
    }]);
    let codex = codex_models(&json!({"data":[
        {"id":"gpt-6.2-sol","model":"gpt-6.2-sol","displayName":"GPT-6.2-Sol","hidden":false},
        {"id":"secret","model":"secret","displayName":"Hidden","hidden":true}
    ]}));
    assert_eq!(codex.iter().map(|model| model.label.as_str()).collect::<Vec<_>>(), ["GPT-6.2-Sol"]);
    let cursor = cursor_models("You are logged in.\n\nDefault model: default\n\nAvailable models:\n  * default (default)\n  - grok-4.7\n  - claude-opus-5-5 (current)\n");
    assert_eq!(cursor.iter().map(|model| model.id.as_str()).collect::<Vec<_>>(), ["grok-4.7", "claude-opus-5-5"]);
    assert!(valid_model("claude-sonnet-4-5[1m]") && !valid_model("-m") && !valid_model("a b") && !valid_model(""));
}

#[test]
fn a_chosen_model_belongs_to_the_agent_that_runs_it() {
    let mut task = task_fixture_for_models();
    super::choose_model(&mut task, None, "opus").unwrap();
    assert_eq!(task.models.get(&Provider::Claude).map(String::as_str), Some("opus"));
    super::choose_model(&mut task, Some(Provider::Codex), "gpt-6.2-sol").unwrap();
    assert_eq!(task.models.len(), 2);
    super::choose_model(&mut task, None, "").unwrap();
    assert!(!task.models.contains_key(&Provider::Claude), "empty restores the CLI default");
    assert!(super::choose_model(&mut task, None, "--help").is_err());
    task.initial_provider = None;
    assert!(super::choose_model(&mut task, None, "opus").is_err(), "an automatic task has no Agent yet");
}

fn task_fixture_for_models() -> Task {
    serde_json::from_value(json!({
        "id":"task", "repositoryId":"repo", "worktreePath":"/tmp/repo", "title":"Build",
        "status":"completed", "attempts":[], "failoverCount":0, "autoFailoverEnabled":false,
        "message":null, "createdAt":0, "updatedAt":1, "revision":1, "anchor":null,
        "processGroup":null, "initialProvider":"claude"
    }))
    .unwrap()
}

#[test]
fn an_auto_agent_task_takes_its_model_for_the_agent_that_ran() {
    let mut task = task_fixture_for_models();
    task.initial_provider = None;
    task.attempts = serde_json::from_value(json!([{"id":"a", "turn":0, "provider":"codex",
        "sessionId":null, "startedAt":0, "endedAt":1, "outcome":"completed", "handoffId":null}]))
    .unwrap();
    super::choose_model(&mut task, None, "gpt-6.2-astra").unwrap();
    assert_eq!(task.models.get(&Provider::Codex).map(String::as_str), Some("gpt-6.2-astra"));
}

#[test]
fn sent_images_are_kept_per_message_with_a_safe_name() {
    let directory = tempfile::tempdir().unwrap();
    let image: ImageInput = serde_json::from_value(json!({
        "mimeType":"image/png", "data":"iVBORw0KGgo=", "name":"../photos/screen\u{7}shot.png"
    }))
    .unwrap();
    let kept = images::keep(directory.path(), &[image]).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].name.as_deref(), Some("screenshot.png"));
    assert_eq!(kept[0].mime_type, "image/png");
    let (mime, bytes) = images::read_upload(directory.path(), &kept[0].id).unwrap();
    assert_eq!(mime, "image/png");
    assert!(bytes.starts_with(b"\x89PNG"));
    assert!(images::read_upload(directory.path(), "../tasks.json").is_err());
    assert!(images::read_upload(directory.path(), &uuid::Uuid::new_v4().to_string()).is_err());

    let forged: ImageInput = serde_json::from_value(json!({"mimeType":"image/jpeg", "data":"iVBORw0KGgo="})).unwrap();
    assert!(images::keep(directory.path(), &[forged]).is_err(), "kept images pass the same checks");
}

#[test]
fn images_sent_with_a_new_task_keep_its_saved_prompt() {
    assert_eq!(super::run_input(None, 1, true), None, "the saved prompt is shown, not the stand-in");
    assert_eq!(super::run_input(None, 1, false), Some("첨부한 이미지를 확인해 주세요."));
    assert_eq!(super::run_input(Some("  화면 고쳐줘 "), 1, false), Some("화면 고쳐줘"));
    assert_eq!(super::run_input(Some(" "), 0, true), None);
}
