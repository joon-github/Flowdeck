use super::*;
use serde_json::{json, to_value};
use std::{fs, sync::Arc};

#[test]
fn workspace_overview_includes_only_registered_tasks_and_summary_fields() {
    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().join("registered");
    let workspace = Workspace::new();
    let repository = Repository {
        id: "registered".into(),
        name: "Project".into(),
        path: project.clone(),
        root_path: project.clone(),
        git_dir: project.join(".git"),
        common_git_dir: project.join(".git"),
        created_at: 0,
        last_opened_at: 0,
    };
    workspace.repositories.write().unwrap().insert(
        repository.id.clone(),
        Arc::new(crate::repository::RegisteredRepository::new(
            repository.clone(),
        )),
    );
    let empty_project = Repository {
        id: "empty".into(),
        name: "Empty worktree".into(),
        ..repository.clone()
    };
    workspace.repositories.write().unwrap().insert(
        empty_project.id.clone(),
        Arc::new(crate::repository::RegisteredRepository::new(empty_project)),
    );
    let saved_task = |repository: &str| {
        json!({
            "id": uuid::Uuid::new_v4().to_string(), "repositoryId": repository,
            "worktreePath": project, "title": format!("Build {}", project.display()),
            "status":"idle", "attempts":[], "failoverCount":0,
            "autoFailoverEnabled":false, "message":"private details", "createdAt":0,
            "updatedAt":1, "revision":1, "initialProvider":"claude"
        })
    };
    fs::write(
        directory.path().join("tasks.json"),
        serde_json::to_vec(&json!({
            "settings":{"enabled":true, "enabledProviders":["claude"]},
            "tasks":[saved_task("registered"), saved_task("removed")]
        }))
        .unwrap(),
    )
    .unwrap();
    let manager = Manager::open(directory.path().to_owned()).unwrap();
    let overview = to_value(workspace_overview(&manager, &workspace)).unwrap();
    let tasks = overview["tasks"].as_array().unwrap();

    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["repositoryId"], "registered");
    assert_eq!(tasks[0]["title"], "Build [작업 경로]");
    assert_eq!(tasks[0]["provider"], "claude");
    assert_eq!(tasks[0]["canFollowup"], true);
    assert_eq!(tasks[0]["canDelete"], true);
    assert!(tasks[0].get("message").is_none());
    assert!(tasks[0].get("notice").is_none(), "an idle task has nothing to report");
    assert!(tasks[0].get("worktreePath").is_none());
    assert_eq!(
        overview["projects"],
        json!([
            {"id":"empty", "name":"Empty worktree"}, {"id":"registered", "name":"Project"}
        ])
    );
    assert_eq!(overview["enabledProviders"], json!(["claude"]));

    let mut task = manager.tasks("registered").pop().unwrap();
    task.status = TaskStatus::Running;
    assert!(!manager.can_delete(&task));
    assert!(!permits_followup(&task, &repository));
    task.status = TaskStatus::Paused;
    task.context_requires_review = true;
    assert!(permits_followup(&task, &repository), "the review is confirmed with the request, as on the desktop");
    task.context_requires_review = false;
    task.worktree_path = project.join("other-worktree");
    assert!(!permits_followup(&task, &repository));
    assert!(manager.delete("removed", &task.id).is_err());
    manager.delete("registered", &task.id).unwrap();
    assert!(manager.tasks("registered").is_empty());
}

#[test]
fn overview_preserves_active_and_pending_work_beyond_recent_history() {
    let mut tasks: Vec<_> = (0..24)
        .map(|index| task_summary(format!("recent-{index}"), TaskStatus::Completed, index))
        .collect();
    tasks.push(task_summary("running".into(), TaskStatus::Running, 0));
    tasks.push(task_summary("pending".into(), TaskStatus::Paused, 1));
    let tasks = select_tasks(tasks, &HashSet::from(["pending"]));
    let ids: Vec<_> = tasks.iter().map(|task| task.id.as_str()).collect();

    assert_eq!(ids.len(), 17);
    assert_eq!(&ids[..3], &["pending", "running", "recent-23"]);
    assert_eq!(ids.last(), Some(&"recent-9"));
}

#[test]
fn mobile_output_includes_mobile_prompts_and_masks_private_content() {
    let mut mobile_prompt = output_row("user", "폰에서 요청한 작업");
    mobile_prompt.mobile_prompt = true;
    let history = vec![
        output_row("user", "private user input"),
        mobile_prompt,
        output_row(
            "assistant",
            "explanation for /home/name/project/src/main.rs",
        ),
        output_row("status", "token=private-value"),
    ];
    let paths = [Path::new("/home/name/project")];

    assert_eq!(
        to_value(summarize_output(history, &paths)).unwrap(),
        json!({"entries":[
            {"kind":"user", "text":"폰에서 요청한 작업"},
            {"kind":"assistant", "text":"explanation for [작업 경로]/src/main.rs"},
            {"kind":"status", "text":"[redacted]"}
        ]})
    );
}

#[test]
fn masks_private_path_prefixes_that_cross_preview_boundaries() {
    let paths = [Path::new("/home/name/My Project")];
    assert_eq!(
        visible_preview("작업 위치 /home/name/My", &paths).as_deref(),
        Some("작업 위치 ")
    );
    assert_eq!(
        visible_preview("작업 위치 /home/name/My Project", &paths).as_deref(),
        Some("작업 위치 [작업 경로]")
    );
}

#[test]
fn mobile_output_caps_recent_text_without_splitting_utf8() {
    let long = "가".repeat(3_000);
    let mut history: Vec<_> = (0..65)
        .map(|_| output_row("status", "old activity"))
        .collect();
    history.extend((0..70).map(|_| output_row("assistant", &long)));
    history.push(output_row("status", "latest activity"));
    let output = summarize_output(history, &[]);

    assert_eq!(output.entries.last().unwrap().text, "latest activity");
    assert!(
        output
            .entries
            .iter()
            .all(|entry| entry.text != "old activity")
    );
    assert!(output.entries.len() <= MAX_OUTPUT_ENTRIES);
    assert!(
        output
            .entries
            .iter()
            .map(|entry| entry.text.len())
            .sum::<usize>()
            <= MAX_OUTPUT_TEXT_BYTES
    );
}

#[test]
fn response_wire_shape_accepts_an_optional_session_grant() {
    let mut request = json!({
        "kind":"approval", "repositoryId":"repo", "taskId":"task",
        "requestId":"request", "allow":true
    });
    let parsed = serde_json::from_value::<ResponseRequest>(request.clone()).unwrap();
    assert!(matches!(parsed, ResponseRequest::Approval { for_session: false, .. }));
    request["forSession"] = json!(true);
    let parsed = serde_json::from_value::<ResponseRequest>(request.clone()).unwrap();
    assert!(matches!(parsed, ResponseRequest::Approval { for_session: true, .. }));
    request["scope"] = json!("all");
    assert!(serde_json::from_value::<ResponseRequest>(request).is_err());
}

#[test]
fn approval_description_masks_paths_but_keeps_the_session_grant_like_the_desktop() {
    let mut approval = approval("git status in /home/name/project/src");
    approval.session_scope = vec!["모든 명령 실행".into(), "읽기: /home/name/project/**".into()];
    let paths = [Path::new("/home/name/project")];
    let request = to_value(MobileRequest::from_approval(approval, &paths)).unwrap();

    assert_eq!(request["canAllow"], true);
    assert_eq!(request["canAllowForSession"], true);
    assert_eq!(request["detail"], "git status in [작업 경로]/src");
    assert_eq!(
        request["sessionScope"],
        serde_json::json!(["모든 명령 실행", "읽기: [작업 경로]/**"])
    );
    assert!(request.get("desktopOnly").is_none());
}

#[test]
fn the_phone_offers_a_session_grant_whenever_the_agent_did() {
    let paths = [Path::new("/home/name/project")];
    let shown = to_value(MobileRequest::from_approval(approval("git status"), &paths)).unwrap();
    assert_eq!(shown["canAllowForSession"], true);

    let mut not_offered = approval("git status");
    not_offered.can_allow_for_session = false;
    not_offered.session_scope = vec!["모든 명령 실행".into()];
    let request = to_value(MobileRequest::from_approval(not_offered, &paths)).unwrap();
    assert_eq!(request["canAllowForSession"], false);
    assert!(request.get("sessionScope").is_none());

    let mut unapprovable = approval("git status");
    unapprovable.can_allow = false;
    assert!(!MobileRequest::session_grantable(&unapprovable));
}

#[test]
fn pending_questions_cannot_be_answered_through_approval_path() {
    let mut approval = approval("");
    assert!(!MobileRequest::matches_kind(
        &approval,
        RequestKind::Question
    ));
    approval.questions = Some(Vec::new());
    assert!(!MobileRequest::matches_kind(
        &approval,
        RequestKind::Approval
    ));
    assert!(MobileRequest::matches_kind(
        &approval,
        RequestKind::Question
    ));
}

fn approval(detail: &str) -> Approval {
    Approval {
        id: "request".into(),
        repository_id: "repo".into(),
        task_id: "task".into(),
        provider: AgentProvider::Codex,
        action: "도구 실행".into(),
        detail: detail.into(),
        can_allow: true,
        can_allow_for_session: true,
        session_scope: Vec::new(),
        questions: None,
    }
}

fn task_summary(id: String, status: TaskStatus, updated_at: u64) -> TaskSummary {
    TaskSummary {
        id,
        repository_id: "repo".into(),
        repository_name: "Repo".into(),
        title: "Task".into(),
        status,
        provider: None,
        model: None,
        updated_at,
        can_followup: false,
        can_delete: true,
        notice: None,
        can_resume: false,
        can_stop: false,
        context_review: false,
        blocked: None,
        worktree_change: None,
        agents: Vec::new(),
    }
}

fn output_row(kind: &str, text: &str) -> StoredOutput {
    serde_json::from_value(json!({"attemptId":"fixture", "kind":kind, "text":text})).unwrap()
}

#[test]
fn usage_summary_sends_only_quota_figures() {
    let usage: Usage = serde_json::from_value(json!({
        "provider":"claude","accountScopeId":"account-secret","authenticated":true,"modelId":"opus",
        "limitScope":"account","state":"available","confidence":"verified","source":"official_api",
        "reason":"token=abc123 from CLI","updatedAt":1000,
        "windows":[
            {"id":"five_hour","label":"5시간","modelId":null,"usedPercent":42.5,"resetAt":2000,"exhausted":false},
            {"id":"weekly","label":"주간","modelId":"opus","usedPercent":140.0,"resetAt":null,"exhausted":true}
        ]
    }))
    .unwrap();
    let summary = to_value(usage_summary(vec![usage])).unwrap();
    assert_eq!(
        summary,
        json!([{
            "provider":"claude","state":"available","authenticated":true,"updatedAt":1000,
            "windows":[
                {"label":"5시간","modelId":null,"usedPercent":42.5,"resetAt":2000,"exhausted":false},
                {"label":"주간","modelId":"opus","usedPercent":100.0,"resetAt":null,"exhausted":true}
            ]
        }])
    );
}

#[test]
fn overview_lists_repositories_in_shared_folders_that_are_not_added_yet() {
    let directory = tempfile::tempdir().unwrap();
    let shared = directory.path().join("shared");
    let added = shared.join("added");
    for path in [added.join(".git"), shared.join("team/new-app/.git")] {
        fs::create_dir_all(path).unwrap();
    }
    let workspace = Workspace::new();
    let repository = Repository {
        id: "added".into(),
        name: "Added".into(),
        path: added.clone(),
        root_path: added.clone(),
        git_dir: added.join(".git"),
        common_git_dir: added.join(".git"),
        created_at: 0,
        last_opened_at: 0,
    };
    workspace.repositories.write().unwrap().insert(
        repository.id.clone(),
        Arc::new(crate::repository::RegisteredRepository::new(repository)),
    );
    let state = |enabled: bool| {
        fs::write(
            directory.path().join("tasks.json"),
            serde_json::to_vec(&json!({
                "settings":{"enabled":enabled, "enabledProviders":["claude"], "repositoryRoots":[shared]},
                "tasks":[]
            }))
            .unwrap(),
        )
        .unwrap();
        let manager = Manager::open(directory.path().to_owned()).unwrap();
        to_value(workspace_overview(&manager, &workspace)).unwrap()["projects"].clone()
    };

    let projects = state(true);
    let found = &projects.as_array().unwrap()[1];
    assert_eq!(projects[0], json!({"id":"added","name":"Added"}));
    assert_eq!(found["name"], "team/new-app");
    assert_eq!(found["folder"], true);
    assert!(is_folder_project(found["id"].as_str().unwrap()));
    assert_eq!(projects.as_array().unwrap().len(), 2, "an added repository is not listed twice");
    assert_eq!(state(false), json!([]), "nothing is listed while Auto Agent is off");
}

#[test]
fn a_stopped_task_tells_the_phone_why_with_local_paths_masked() {
    let root = std::path::PathBuf::from("/home/name/project");
    let repository = Repository {
        id: "repo".into(),
        name: "Project".into(),
        path: root.clone(),
        root_path: root.clone(),
        git_dir: root.join(".git"),
        common_git_dir: root.join(".git"),
        created_at: 0,
        last_opened_at: 0,
    };
    let task = |status: &str, message: &str| -> Task {
        serde_json::from_value(json!({
            "id":"task", "repositoryId":"repo", "worktreePath":root, "title":"Build",
            "status":status, "attempts":[], "failoverCount":0, "autoFailoverEnabled":false,
            "message":message, "createdAt":0, "updatedAt":1, "revision":1
        }))
        .unwrap()
    };
    let changed = "브랜치 또는 HEAD가 바뀌었습니다. Git 상태를 확인한 후 재개하세요.";
    let summary = to_value(summarize_task(&task("awaiting_user", changed), &repository, &Settings::default(), true, false, true)).unwrap();
    assert_eq!(summary["notice"], changed);

    let failed = to_value(summarize_task(
        &task("failed", "실행 실패: /home/name/project/src/main.rs token=abc123"),
        &repository,
        &Settings::default(),
        true,
        false,
        true,
    ))
    .unwrap();
    assert_eq!(failed["notice"], "실행 실패: [작업 경로]/src/main.rs [redacted]");

    let running = to_value(summarize_task(&task("running", "진행 중"), &repository, &Settings::default(), true, false, true)).unwrap();
    assert!(running.get("notice").is_none());
    assert_eq!(running["canStop"], true, "a running Agent can be paused from the phone");
    assert!(summary.get("canStop").is_none(), "a task waiting for the user has nothing to stop");
    assert!(failed.get("canStop").is_none());
}

#[test]
fn a_task_waiting_on_a_changed_head_can_be_resumed_from_the_phone_after_review() {
    let root = std::path::PathBuf::from("/home/name/project");
    let repository = Repository {
        id: "repo".into(),
        name: "Project".into(),
        path: root.clone(),
        root_path: root.clone(),
        git_dir: root.join(".git"),
        common_git_dir: root.join(".git"),
        created_at: 0,
        last_opened_at: 0,
    };
    let task = |fields: serde_json::Value| -> Task {
        let mut value = json!({
            "id":"task", "repositoryId":"repo", "worktreePath":root, "title":"Build",
            "status":"awaiting_user", "attempts":[], "failoverCount":0, "autoFailoverEnabled":false,
            "createdAt":0, "updatedAt":1, "revision":1, "hasPrompt":true,
            "anchor":{"gitDir":root.join(".git"),"branch":"main","head":"1111111111aaaa"},
            "worktreeReview":{"gitDir":root.join(".git"),"branch":null,"head":"2222222222bbbb"}
        });
        value.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        serde_json::from_value(value).unwrap()
    };
    let summary = to_value(summarize_task(&task(json!({})), &repository, &Settings::default(), true, false, true)).unwrap();
    assert_eq!(summary["canResume"], true);
    assert_eq!(
        summary["worktreeChange"],
        json!({"before":"main · 11111111","after":"분리된 HEAD · 22222222"})
    );
    let review = to_value(summarize_task(&task(json!({"contextRequiresReview":true})), &repository, &Settings::default(), true, false, true)).unwrap();
    assert_eq!(review["canResume"], true);
    assert_eq!(review["contextReview"], true);
    assert!(summary.get("contextReview").is_none());
    assert!(!permits_resume(&task(json!({"status":"running"})), &repository));
    assert!(!permits_resume(&task(json!({"worktreePath":"/elsewhere"})), &repository));
    assert!(check_resume(&task(json!({})), &repository, true, false).is_ok());
    assert!(
        check_resume(&task(json!({})), &repository, false, false).is_err(),
        "the change must be confirmed"
    );
    assert!(check_resume(&task(json!({})), &repository, true, true).is_err());
    assert!(check_resume(&task(json!({"worktreeReview":null})), &repository, false, false).is_ok());
    let busy = to_value(summarize_task(&task(json!({})), &repository, &Settings::default(), true, true, true)).unwrap();
    assert_eq!(busy["canResume"], false, "not while the checkout is in use");
    assert!(busy["blocked"].as_str().unwrap().contains("다른 Agent"));
    let cancelled = to_value(summarize_task(&task(json!({"status":"cancelled"})), &repository, &Settings::default(), true, false, true)).unwrap();
    assert!(cancelled["blocked"].as_str().unwrap().contains("취소"));
    assert!(summary.get("blocked").is_none());

    let request: PromptRequest = serde_json::from_value(
        json!({"kind":"resume","repositoryId":"repo","taskId":"task","confirmWorktree":true}),
    )
    .unwrap();
    assert!(matches!(request, PromptRequest::Resume { confirm_worktree: true, confirm_context: false, prompt: None, provider: None, .. }));
    let request: PromptRequest = serde_json::from_value(
        json!({"kind":"followup","repositoryId":"repo","taskId":"task","prompt":"계속","confirmContext":true}),
    )
    .unwrap();
    assert!(matches!(request, PromptRequest::Followup { confirm_context: true, .. }));
}

#[test]
fn the_phone_can_continue_a_conversation_on_another_agent_only_where_transfers_allow() {
    let root = std::path::PathBuf::from("/home/name/project");
    let repository = Repository {
        id: "repo".into(),
        name: "Project".into(),
        path: root.clone(),
        root_path: root.clone(),
        git_dir: root.join(".git"),
        common_git_dir: root.join(".git"),
        created_at: 0,
        last_opened_at: 0,
    };
    let task = |failover_count: usize| -> Task {
        serde_json::from_value(json!({
            "id":"task", "repositoryId":"repo", "worktreePath":root, "title":"Build",
            "status":"completed", "failoverCount":failover_count, "autoFailoverEnabled":false,
            "createdAt":0, "updatedAt":1, "revision":1,
            "attempts":[{"id":"a", "turn":0, "provider":"claude", "sessionId":null,
                "startedAt":0, "endedAt":1, "outcome":"completed", "handoffId":null}]
        }))
        .unwrap()
    };
    let mut settings: Settings = serde_json::from_value(json!({
        "enabled":true, "enabledProviders":["claude", "codex"],
        "transfers":[{"source":"claude", "target":"codex", "allowed":true}]
    }))
    .unwrap();
    let summary = to_value(summarize_task(&task(0), &repository, &settings, true, false, true)).unwrap();
    assert_eq!(summary["agents"], json!(["claude", "codex"]));
    assert!(summary.get("model").is_none());
    let mut chosen = task(0);
    chosen.models.insert(AgentProvider::Codex, "gpt-6.2-sol".into());
    chosen.models.insert(AgentProvider::Claude, "opus".into());
    let summary = to_value(summarize_task(&chosen, &repository, &settings, true, false, true)).unwrap();
    assert_eq!(summary["model"], "opus", "the model of the Agent that ran last");
    assert!(check_agent(&task(0), &settings, Some(AgentProvider::Codex)).is_ok());
    assert!(check_agent(&task(0), &settings, Some(AgentProvider::Cursor)).is_err(), "not enabled");
    assert!(check_agent(&task(2), &settings, Some(AgentProvider::Codex)).is_err(), "switch limit");
    assert!(check_agent(&task(2), &settings, Some(AgentProvider::Claude)).is_ok());
    settings.transfers.clear();
    assert!(check_agent(&task(0), &settings, Some(AgentProvider::Codex)).is_err(), "transfer not allowed");
    let busy = to_value(summarize_task(&task(0), &repository, &settings, true, true, true)).unwrap();
    assert!(busy.get("agents").is_none());

    let request: PromptRequest = serde_json::from_value(
        json!({"kind":"followup","repositoryId":"repo","taskId":"task","prompt":"go","provider":"codex"}),
    )
    .unwrap();
    assert!(matches!(request, PromptRequest::Followup { provider: Some(AgentProvider::Codex), .. }));
}

#[test]
fn mobile_messages_carry_their_attachments_instead_of_the_count_line() {
    let row = |text: &str, count: usize| -> StoredOutput {
        let attachments: Vec<_> = (0..count)
            .map(|index| json!({"id":format!("upload-{index}"), "mimeType":"image/jpeg", "name":"IMG_0001.jpg"}))
            .collect();
        serde_json::from_value(json!({"attemptId":"fixture", "kind":"user", "text":text,
            "mobilePrompt":true, "attachments":attachments})).unwrap()
    };
    let history = vec![
        row("화면 확인해줘\n\n이미지 2개 첨부", 2),
        row(&format!("{IMAGE_PROMPT}\n\n이미지 1개 첨부"), 1),
        row("이미지 없는 요청", 0),
    ];
    let entries = to_value(summarize_output(history, &[])).unwrap()["entries"].clone();
    assert_eq!(entries[0]["text"], "화면 확인해줘");
    assert_eq!(entries[0]["attachments"].as_array().unwrap().len(), 2);
    assert_eq!(entries[0]["attachments"][0], json!({"id":"upload-0", "mimeType":"image/jpeg", "name":"IMG_0001.jpg"}));
    assert_eq!(entries[1]["text"], "", "a photo alone needs no bubble text");
    assert!(entries[2].get("attachments").is_none());
}
