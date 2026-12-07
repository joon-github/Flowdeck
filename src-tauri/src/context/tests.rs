use super::*;
use sessions::{ContextHomes, SessionSummary};
use std::fs;
use std::path::Path;

fn homes(root: &Path) -> ContextHomes {
    ContextHomes {
        codex: root.join("codex"),
        claude: root.join("claude"),
        cursor: root.join("cursor"),
    }
}

fn write(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
}

#[test]
fn lists_only_the_matching_worktree_and_requires_a_choice() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let other = temp.path().join("other");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&other).unwrap();
    let project = project.canonicalize().unwrap();
    let other = other.canonicalize().unwrap();
    let homes = homes(temp.path());
    write(
        &homes.codex.join("sessions/2026/11/30/one.jsonl"),
        &format!(
            "{}\n{}\n",
            serde_json::json!({"type":"session_meta","payload":{"session_id":"codex-one","cwd":project}}),
            serde_json::json!({"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"hidden"}]}})
        ),
    );
    write(
        &homes.codex.join("sessions/2026/11/30/two.jsonl"),
        &format!(
            "{}\n{}\n",
            serde_json::json!({"type":"session_meta","payload":{"session_id":"codex-two","cwd":project}}),
            serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"button label sk-1234567890abcdef"}]}})
        ),
    );
    write(
        &homes.codex.join("sessions/2026/11/30/elsewhere.jsonl"),
        &serde_json::json!({"type":"session_meta","payload":{"session_id":"codex-other","cwd":other}}).to_string(),
    );
    let listed = sessions::list(&homes, AgentProvider::Codex, &project).unwrap();
    assert_eq!(listed.sessions.len(), 2);
    assert!(select(&listed.sessions, None).is_err());
    let (chosen, confidence, _) = select(&listed.sessions, Some("codex-two")).unwrap();
    assert_eq!(confidence, "inferred");
    let record = sessions::read(&homes, AgentProvider::Codex, &chosen.unwrap().path).unwrap();
    assert_eq!(record.goal.as_deref(), Some("button label [redacted]"));
    assert!(record.messages.iter().all(|message| message.role != "developer"));
}

#[test]
fn claude_extracts_bash_commands_and_skips_thinking() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let project = project.canonicalize().unwrap();
    let homes = homes(temp.path());
    let session = "11111111-1111-1111-1111-111111111111";
    write(
        &homes.claude.join(format!("projects/-encoded/{session}.jsonl")),
        &format!(
            "{}\n{}\n",
            serde_json::json!({
                "type":"assistant","sessionId":session,"cwd":project,"isSidechain":false,
                "message":{"role":"assistant","content":[
                    {"type":"thinking","thinking":"private"},
                    {"type":"tool_use","name":"Bash","input":{"command":"cargo test token=secret-value"}},
                    {"type":"text","text":"테스트를 실행했습니다."}
                ]}
            }),
            serde_json::json!({"type":"user","sessionId":session,"cwd":project,"message":{"role":"user","content":"버튼 문구를 바꿔 주세요."}})
        ),
    );
    let listed = sessions::list(&homes, AgentProvider::Claude, &project).unwrap();
    assert_eq!(listed.sessions.len(), 1);
    let record = sessions::read(&homes, AgentProvider::Claude, &listed.sessions[0].path).unwrap();
    assert_eq!(record.goal.as_deref(), Some("버튼 문구를 바꿔 주세요."));
    assert_eq!(record.commands, vec!["cargo test [redacted]"]);
    assert!(record.messages.iter().all(|message| !message.text.contains("private")));
}

#[test]
fn cursor_reads_role_objects_and_rejects_another_worktree() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let other = temp.path().join("other");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&other).unwrap();
    let project = project.canonicalize().unwrap();
    let other = other.canonicalize().unwrap();
    let homes = homes(temp.path());
    let id = "cursor-session";
    let directory = homes.cursor.join("chats/hash").join(id);
    write(&directory.join("meta.json"), &serde_json::json!({"cwd":project,"title":"탭 전환","updatedAtMs":10}).to_string());
    let mut database = b"noise {\"role\":\"system\",\"content\":\"ignore\"} ".to_vec();
    database.extend(r#"{"role":"user","content":"<user_info>secret</user_info> continue the remaining work"}"#.as_bytes());
    database.extend(b"\0\x01 binary {\"role\":\"assistant\",\"content\":\"edited the button\"}");
    fs::write(directory.join("store.db"), database).unwrap();
    write(
        &homes.cursor.join("chats/hash/other-chat/meta.json"),
        &serde_json::json!({"cwd":other,"title":"다른 프로젝트"}).to_string(),
    );
    let listed = sessions::list(&homes, AgentProvider::Cursor, &project).unwrap();
    assert_eq!(listed.sessions.len(), 1);
    assert_eq!(listed.sessions[0].title, "탭 전환");
    let record = sessions::read(&homes, AgentProvider::Cursor, &listed.sessions[0].path).unwrap();
    assert_eq!(record.goal.as_deref(), Some("continue the remaining work"));
    assert!(record.messages.iter().all(|message| message.role != "system"));
    let outside = temp.path().join("outside.jsonl");
    write(&outside, "{}");
    assert!(sessions::read(&homes, AgentProvider::Cursor, &outside).is_err());
}

#[test]
fn package_stays_outside_the_repository_and_drops_raw_files_after_an_edit() {
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("app");
    let repo = temp.path().join("repo");
    fs::create_dir_all(&store).unwrap();
    fs::create_dir_all(store.join("handoffs")).unwrap();
    fs::create_dir_all(&repo).unwrap();
    let session = SessionSummary {
        session_id: "codex-one".into(),
        title: "Codex".into(),
        path: repo.join("not-a-session"),
        updated_at: 1,
    };
    let record = sessions::SessionRecord {
        session_id: Some("codex-one".into()),
        goal: Some("요청".into()),
        messages: vec![sessions::Turn { role: "user".into(), text: "sk-1234567890abcdef".into() }],
        commands: vec!["npm test".into()],
        tools: Vec::new(),
    };
    let options = HandoffOptions {
        provider: "codex".into(),
        session_id: Some("codex-one".into()),
        include_conversation: true,
        include_git: false,
        include_commands: true,
        include_workspace: true,
        include_tools: false,
    };
    let written = package::write(
        &store,
        AgentProvider::Codex,
        &repo,
        &Some(session.clone()),
        "inferred",
        &options,
        &record,
        None,
        "확인한 본문 [redacted]",
        false,
        &[],
    )
    .unwrap();
    assert!(written.context_path.starts_with(store.canonicalize().unwrap()));
    assert!(!repo.join("handoffs").exists());
    assert!(written.context_path.with_file_name("conversation.jsonl").exists());
    let edited = package::write(
        &store,
        AgentProvider::Codex,
        &repo,
        &Some(session),
        "inferred",
        &options,
        &record,
        None,
        "사용자가 지운 본문",
        true,
        &[],
    )
    .unwrap();
    assert!(!edited.context_path.with_file_name("conversation.jsonl").exists());
    assert!(!edited.context_path.with_file_name("commands.json").exists());
    delete_handoff(&store, &written.id).unwrap();
    assert!(!written.context_path.exists());
    assert!(delete_handoff(&store, "../secret").is_err());
}

#[tokio::test]
async fn refuses_unconfirmed_handoff() {
    let error = commit(
        Path::new("unused"),
        Path::new("unused"),
        std::ffi::OsStr::new(""),
        &HandoffOptions {
            provider: "codex".into(),
            session_id: None,
            include_conversation: false,
            include_git: false,
            include_commands: false,
            include_workspace: false,
            include_tools: false,
        },
        "본문",
        false,
        false,
    )
    .await
    .unwrap_err();
    assert!(error.contains("확인"));
}

#[tokio::test]
async fn git_snapshot_reads_status_without_changing_the_worktree() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(&root)
            .status()
            .unwrap();
        assert!(status.success());
    };
    git(&["init", "-b", "main"]);
    git(&["config", "user.name", "GitWorkspace Test"]);
    git(&["config", "user.email", "test@example.invalid"]);
    git(&["config", "commit.gpgsign", "false"]);
    git(&["config", "core.hooksPath", ".git/hooks-test"]);
    fs::write(root.join("tracked"), "base\n").unwrap();
    git(&["add", "tracked"]);
    git(&["commit", "-m", "initial"]);
    fs::write(root.join("tracked"), "changed\n").unwrap();
    fs::write(root.join("fresh"), "new\n").unwrap();
    let before = fs::read(root.join("tracked")).unwrap();
    let patches = git::handoff_patches(&root, &std::env::var_os("PATH").unwrap()).await.unwrap();
    assert_eq!(fs::read(root.join("tracked")).unwrap(), before);
    assert!(fs::read(root.join("fresh")).is_ok());
    assert_eq!(patches.branch.as_deref(), Some("main"));
    assert_eq!(patches.unstaged_files, vec!["tracked".to_string()]);
    assert_eq!(patches.untracked_files, vec!["fresh".to_string()]);
    assert!(patches.staged.is_empty());
    assert!(patches.unstaged.contains("changed"));
}

#[test]
fn save_uses_the_newest_session_without_asking() {
    let newest = SessionSummary { session_id: "new".into(), title: "최근".into(), path: Path::new("new").into(), updated_at: 2 };
    let older = SessionSummary { session_id: "old".into(), title: "이전".into(), path: Path::new("old").into(), updated_at: 1 };
    let (selected, _, warnings) = select_latest(&[newest, older]).unwrap();
    assert_eq!(selected.unwrap().session_id, "new");
    assert!(warnings.is_empty());
    let (none, confidence, missing) = select_latest(&[]).unwrap();
    assert!(none.is_none());
    assert_eq!(confidence, "unknown");
    assert!(!missing.is_empty());
}

#[test]
fn save_note_writes_redacted_markdown_and_rejects_unsafe_paths() {
    let temp = tempfile::tempdir().unwrap();
    let notes = temp.path().join("notes");
    fs::create_dir(&notes).unwrap();
    let notes = notes.canonicalize().unwrap();
    let target = notes.join("작업-내용.md");
    package::save_note(&target, "요청 sk-1234567890abcdef").unwrap();
    let saved = fs::read_to_string(&target).unwrap();
    assert!(saved.contains("[redacted]"));
    assert!(!saved.contains("sk-1234567890abcdef"));

    fs::write(&target, "이전").unwrap();
    package::save_note(&target, "다시 저장").unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "다시 저장");

    assert!(package::save_note(&target, "   ").is_err());
    assert!(package::save_note(Path::new("작업-내용.md"), "본문").is_err());
    assert!(package::save_note(&notes.join("note.txt"), "본문").is_err());
    assert!(package::save_note(&temp.path().join("missing").join("note.md"), "본문").is_err());

    let directory = notes.join("folder.md");
    fs::create_dir(&directory).unwrap();
    assert!(package::save_note(&directory, "본문").is_err());

    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let secret = outside.join("secret.md");
    fs::write(&secret, "keep").unwrap();
    std::os::unix::fs::symlink(&secret, notes.join("link.md")).unwrap();
    assert!(package::save_note(&notes.join("link.md"), "덮어쓰기").is_err());
    assert_eq!(fs::read_to_string(secret).unwrap(), "keep");
}

#[test]
fn key_prefixes_inside_ordinary_words_are_not_secrets() {
    use crate::context::redact;
    let text = "task-management_service disk-cleanup_scheduler";
    assert_eq!(redact(text), text);
    assert_eq!(redact("key: sk-1234567890abcdef"), "key: [redacted]");
    assert_eq!(redact("KEY=ghp_1234567890abcdef"), "KEY=[redacted]");
    assert_eq!(redact("access_token=abc"), "access_[redacted]");
}
