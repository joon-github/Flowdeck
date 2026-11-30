use crate::context::{self, AgentProvider};
use crate::git::management::{worktree_copy_uncommitted, worktree_create};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkCapability {
    pub provider: &'static str,
    pub native_fork: bool,
    pub cross_agent_fork: bool,
    pub fork_by_session_id: bool,
    pub interactive_fork_only: bool,
    pub can_override_working_directory: bool,
    pub can_resolve_forked_session_id: bool,
    pub cli_version: &'static str,
    pub limitations: &'static [&'static str],
}

pub fn capabilities() -> Vec<ForkCapability> {
    vec![
        ForkCapability {
            provider: "codex",
            native_fork: true,
            cross_agent_fork: true,
            fork_by_session_id: true,
            interactive_fork_only: true,
            can_override_working_directory: true,
            can_resolve_forked_session_id: false,
            cli_version: "0.171.0-alpha.13.2",
            limitations: &[
                "codex fork SESSION_ID를 확인했다. 없는 ID는 PTY에서 약 1초 만에 거절했다.",
                "실제 대화를 분기해 새 세션 ID와 원본 보존을 확인하지는 않았다.",
                "다른 디렉터리는 -C로 지정한다. Codex --worktree는 쓰지 않는다.",
            ],
        },
        ForkCapability {
            provider: "claude",
            native_fork: true,
            cross_agent_fork: true,
            fork_by_session_id: true,
            interactive_fork_only: true,
            can_override_working_directory: false,
            can_resolve_forked_session_id: false,
            cli_version: "2.1.116",
            limitations: &[
                "--resume ID --fork-session을 확인했다. 없는 ID는 2.3초 만에 거절했다.",
                "실제 대화를 분기해 새 세션 ID를 확인하지는 않았다.",
                "작업 디렉터리를 바꾸는 옵션을 확인하지 못했다. 새 worktree는 컨텍스트 분기다.",
            ],
        },
        ForkCapability {
            provider: "cursor",
            native_fork: false,
            cross_agent_fork: true,
            fork_by_session_id: false,
            interactive_fork_only: false,
            can_override_working_directory: false,
            can_resolve_forked_session_id: false,
            cli_version: "2026.11.22-e9042b2",
            limitations: &[
                "fork 하위 명령이 없다. agent fork는 프롬프트로 해석되어 신뢰 확인이 나왔다.",
                "같은 세션을 다른 프로세스에서 resume하지 않는다.",
                "같은 Agent 분기도 컨텍스트 분기로 표시한다.",
            ],
        },
    ]
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkRequest {
    pub source_terminal_id: String,
    pub source_provider: String,
    pub source_session_id: String,
    pub target_provider: String,
    pub name: String,
    pub workspace_mode: String,
    pub folder: Option<String>,
    pub branch: Option<String>,
    pub include_uncommitted: bool,
    pub confirmed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkRecord {
    pub id: String,
    pub repository_id: String,
    pub source_terminal_id: String,
    pub source_session_id: String,
    pub source_provider: String,
    pub target_terminal_id: Option<String>,
    pub target_session_id: Option<String>,
    pub target_session_confidence: Option<String>,
    pub target_provider: String,
    pub parent_fork_id: Option<String>,
    pub root_session_id: String,
    pub mode: String,
    pub workspace_mode: String,
    pub source_worktree_path: String,
    pub target_worktree_path: String,
    pub context_package_id: Option<String>,
    pub context_path: Option<String>,
    pub status: String,
    pub created_at: u64,
    pub note: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkPlan {
    pub record: ForkRecord,
    pub args: Vec<String>,
    pub cwd: String,
    pub warnings: Vec<String>,
}

pub async fn plan(
    store: &Path,
    repository_id: &str,
    root: &Path,
    path_env: &std::ffi::OsStr,
    request: ForkRequest,
) -> Result<ForkPlan, String> {
    let source = AgentProvider::parse(&request.source_provider)?;
    let target = AgentProvider::parse(&request.target_provider)?;
    validate_id(&request.source_session_id)?;
    validate_name(&request.name)?;
    if request.workspace_mode != "same-worktree" && request.workspace_mode != "new-worktree" {
        return Err("작업 환경이 올바르지 않습니다.".into());
    }
    let known = context::list_sessions(root, source_name(source))?;
    if !known.iter().any(|session| session.session_id == request.source_session_id) {
        return Err("원본 세션을 찾지 못했습니다.".into());
    }
    let capability = capabilities().into_iter().find(|item| item.provider == target_name(target)).expect("provider");
    let native = source == target && capability.native_fork && (request.workspace_mode == "same-worktree" || capability.can_override_working_directory);
    if !native && !request.confirmed {
        return Err("다른 Agent 또는 컨텍스트 분기는 확인 후에만 실행할 수 있습니다.".into());
    }
    let mut warnings = Vec::new();
    let mut target_path = root.to_path_buf();
    if request.workspace_mode == "new-worktree" {
        let folder = request.folder.as_deref().unwrap_or("").trim();
        let branch = request.branch.as_deref().map(str::trim).filter(|value| !value.is_empty());
        let parent = root.parent().ok_or("저장소 상위 폴더를 찾지 못했습니다.")?;
        target_path = worktree_create(root, path_env, parent, folder, branch, true).await?;
        if request.include_uncommitted {
            warnings.extend(worktree_copy_uncommitted(root, &target_path, path_env).await?);
        }
        if source == target && capability.native_fork && !capability.can_override_working_directory {
            warnings.push("이 Agent의 Native Fork에서 작업 디렉터리 변경을 확인하지 못해 컨텍스트 분기로 실행합니다.".into());
        }
    }
    let (mode, args, context_id, context_path, note) = if native {
        ("native", native_args(target, &request.source_session_id, &target_path, &request.name)?, None, None, "공식 Fork 명령을 새 터미널에서 실행합니다. 새 세션 ID는 아직 확인되지 않았습니다.".to_string())
    } else {
        let packaged = context::fork_package(store, root, path_env, source_name(source), &request.source_session_id).await?;
        warnings.extend(packaged.warnings);
        let prompt = packaged.prompt;
        if prompt.contains('\0') || prompt.len() > 16_000 {
            return Err("분기 프롬프트가 올바르지 않습니다.".into());
        }
        ("context", vec![prompt], Some(packaged.handoff_id), Some(packaged.context_path), "컨텍스트 기반 분기입니다. Native Fork가 아닙니다. 초기 안내를 읽으며 모델이 한 번 응답할 수 있습니다.".to_string())
    };
    let records = load(store)?;
    let parent = records.iter().rev().find(|record| record.target_terminal_id.as_deref() == Some(request.source_terminal_id.as_str()));
    let record = ForkRecord {
        id: Uuid::new_v4().to_string(),
        repository_id: repository_id.to_owned(),
        source_terminal_id: request.source_terminal_id,
        source_session_id: request.source_session_id.clone(),
        source_provider: source_name(source).to_owned(),
        target_terminal_id: None,
        target_session_id: None,
        target_session_confidence: None,
        target_provider: target_name(target).to_owned(),
        parent_fork_id: parent.map(|record| record.id.clone()),
        root_session_id: parent.map(|record| record.root_session_id.clone()).unwrap_or(request.source_session_id),
        mode: mode.to_owned(),
        workspace_mode: request.workspace_mode,
        source_worktree_path: root.display().to_string(),
        target_worktree_path: target_path.display().to_string(),
        context_package_id: context_id,
        context_path,
        status: "creating-session".into(),
        created_at: unix_now(),
        note,
    };
    save_one(store, record.clone())?;
    Ok(ForkPlan { cwd: target_path.display().to_string(), warnings, args, record })
}

pub fn attach(store: &Path, fork_id: &str, terminal_id: &str) -> Result<ForkRecord, String> {
    validate_id(terminal_id)?;
    let mut records = load(store)?;
    let record = records.iter_mut().find(|record| record.id == fork_id).ok_or("분기 기록을 찾지 못했습니다.")?;
    if record.target_terminal_id.as_ref().is_some_and(|id| id != terminal_id) {
        return Err("이 분기는 이미 다른 터미널에 연결되었습니다.".into());
    }
    record.target_terminal_id = Some(terminal_id.to_owned());
    record.status = "ready".into();
    let updated = record.clone();
    write(store, &records)?;
    Ok(updated)
}

pub fn note_session(store: &Path, fork_id: &str, session_id: &str, confidence: &str) -> Result<ForkRecord, String> {
    if confidence != "inferred" { return Err("세션 ID 확인 수준이 올바르지 않습니다.".into()); }
    validate_id(session_id)?;
    let mut records = load(store)?;
    let record = records.iter_mut().find(|record| record.id == fork_id).ok_or("분기 기록을 찾지 못했습니다.")?;
    if record.target_session_id.as_ref().is_some_and(|current| current != session_id) {
        return Err("이미 다른 세션 ID가 기록되어 있습니다.".into());
    }
    if session_id == record.source_session_id {
        return Err("원본 세션 ID와 같은 값은 분기 결과로 기록하지 않습니다.".into());
    }
    record.target_session_id = Some(session_id.to_owned());
    record.target_session_confidence = Some(confidence.to_owned());
    let updated = record.clone();
    write(store, &records)?;
    Ok(updated)
}

pub fn lineage(store: &Path, repository_id: &str) -> Result<Vec<ForkRecord>, String> {
    let mut records = load(store)?;
    records.retain(|record| record.repository_id == repository_id);
    Ok(records)
}

fn native_args(provider: AgentProvider, session_id: &str, cwd: &Path, name: &str) -> Result<Vec<String>, String> {
    match provider {
        AgentProvider::Codex => Ok(vec!["fork".into(), "-C".into(), cwd.display().to_string(), session_id.into()]),
        AgentProvider::Claude => Ok(vec!["--resume".into(), session_id.into(), "--fork-session".into(), "-n".into(), name.into()]),
        AgentProvider::Cursor => Err("Cursor CLI의 Native Fork 명령을 확인하지 못했습니다.".into()),
    }
}

fn validate_id(value: &str) -> Result<(), String> {
    if (1..=80).contains(&value.len()) && value.chars().all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_') && !value.starts_with('-') {
        Ok(())
    } else {
        Err("세션 식별자가 올바르지 않습니다.".into())
    }
}

fn validate_name(value: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > 80 || value.contains(['\n', '\r', '\0']) || value.starts_with('-') {
        Err("세션 이름이 올바르지 않습니다.".into())
    } else {
        Ok(())
    }
}

fn source_name(provider: AgentProvider) -> &'static str {
    match provider {
        AgentProvider::Codex => "codex",
        AgentProvider::Claude => "claude",
        AgentProvider::Cursor => "cursor",
    }
}

fn target_name(provider: AgentProvider) -> &'static str {
    source_name(provider)
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs()).unwrap_or(0)
}

fn file(store: &Path) -> PathBuf {
    store.join("session-forks.json")
}

fn load(store: &Path) -> Result<Vec<ForkRecord>, String> {
    let path = file(store);
    if !path.exists() { return Ok(Vec::new()); }
    let bytes = fs::read(&path).map_err(|error| error.to_string())?;
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

fn save_one(store: &Path, record: ForkRecord) -> Result<(), String> {
    let mut records = load(store)?;
    records.push(record);
    if records.len() > 500 { records.drain(0..records.len() - 500); }
    write(store, &records)
}

fn write(store: &Path, records: &[ForkRecord]) -> Result<(), String> {
    fs::create_dir_all(store).map_err(|error| error.to_string())?;
    let path = file(store);
    let bytes = serde_json::to_vec_pretty(records).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    fs::rename(&temporary, &path).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_native_args_do_not_include_a_prompt() {
        let args = native_args(AgentProvider::Codex, "abc123", Path::new("/tmp/repo"), "Codex (Fork)").unwrap();
        assert_eq!(args, vec!["fork", "-C", "/tmp/repo", "abc123"]);
    }

    #[test]
    fn claude_native_uses_resume_and_fork_session() {
        let args = native_args(AgentProvider::Claude, "abc123", Path::new("/tmp/repo"), "Claude (Fork)").unwrap();
        assert_eq!(args, vec!["--resume", "abc123", "--fork-session", "-n", "Claude (Fork)"]);
    }

    #[test]
    fn cursor_has_no_native_fork_command() {
        assert!(!capabilities().iter().find(|item| item.provider == "cursor").unwrap().native_fork);
        assert!(native_args(AgentProvider::Cursor, "abc", Path::new("/tmp"), "Cursor").is_err());
    }

    #[test]
    fn fork_prompt_does_not_continue_the_previous_task() {
        let prompt = context::fork_prompt("Codex", Path::new("/tmp/context.md"));
        assert!(prompt.contains("자동으로 실행하지 마세요"));
        assert!(prompt.contains("사용자 입력을 기다리세요"));
        assert!(!prompt.contains("이어서 진행"));
    }

    #[test]
    fn lineage_keeps_parent_and_rejects_the_same_session_id() {
        let store = tempfile::tempdir().unwrap();
        let request_root = store.path().join("repo");
        fs::create_dir_all(&request_root).unwrap();
        let mut record = ForkRecord {
            id: "fork-1".into(), repository_id: "repo".into(), source_terminal_id: "term-a".into(),
            source_session_id: "source".into(), source_provider: "cursor".into(), target_terminal_id: None,
            target_session_id: None, target_session_confidence: None, target_provider: "cursor".into(),
            parent_fork_id: None, root_session_id: "source".into(), mode: "context".into(),
            workspace_mode: "same-worktree".into(), source_worktree_path: request_root.display().to_string(),
            target_worktree_path: request_root.display().to_string(), context_package_id: None, context_path: None,
            status: "creating-session".into(), created_at: 1, note: String::new(),
        };
        save_one(store.path(), record.clone()).unwrap();
        record = attach(store.path(), &record.id, "term-b").unwrap();
        assert_eq!(record.target_terminal_id.as_deref(), Some("term-b"));
        assert!(note_session(store.path(), "fork-1", "source", "inferred").is_err());
        let noted = note_session(store.path(), "fork-1", "child", "inferred").unwrap();
        assert_eq!(noted.target_session_confidence.as_deref(), Some("inferred"));
    }
}
