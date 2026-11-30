use super::{AgentProvider, HandoffOptions};
use super::sessions::{SessionRecord, SessionSummary};
use crate::git::HandoffPatches;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

pub struct WrittenHandoff {
    pub id: String,
    pub context_path: PathBuf,
}

pub fn write(
    store: &Path,
    provider: AgentProvider,
    root: &Path,
    session: &Option<SessionSummary>,
    confidence: &str,
    options: &HandoffOptions,
    record: &SessionRecord,
    patches: Option<&HandoffPatches>,
    markdown: &str,
    preview_edited: bool,
    warnings: &[String],
) -> Result<WrittenHandoff, String> {
    let store = store.canonicalize().map_err(|error| error.to_string())?;
    let id = Uuid::new_v4().to_string();
    let directory = store.join("handoffs").join(&id);
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).ok();
    }
    let context_path = directory.join("context.md");
    write_private(&context_path, markdown.as_bytes())?;
    let manifest = serde_json::json!({
        "schemaVersion": 1,
        "id": id,
        "sourceProvider": provider.label(),
        "sessionId": session.as_ref().map(|session| &session.session_id),
        "confidence": confidence,
        "workspace": root,
        "previewEdited": preview_edited,
        "warnings": warnings,
        "createdAt": now(),
    });
    write_private(&directory.join("manifest.json"), serde_json::to_vec_pretty(&manifest).map_err(|error| error.to_string())?.as_slice())?;
    if !preview_edited {
        if options.include_conversation {
            let mut lines = String::new();
            for message in &record.messages {
                lines.push_str(&serde_json::to_string(&serde_json::json!({"role": message.role, "text": message.text})).unwrap_or_default());
                lines.push('\n');
            }
            write_private(&directory.join("conversation.jsonl"), lines.as_bytes())?;
        }
        if options.include_commands {
            write_private(&directory.join("commands.json"), serde_json::to_vec_pretty(&record.commands).map_err(|error| error.to_string())?.as_slice())?;
        }
        if let Some(patches) = patches {
            write_private(&directory.join("staged.diff"), super::redact::redact(&patches.staged).as_bytes())?;
            write_private(&directory.join("unstaged.diff"), super::redact::redact(&patches.unstaged).as_bytes())?;
            write_private(&directory.join("git-status.json"), serde_json::to_vec_pretty(&serde_json::json!({
                "head": patches.head,
                "branch": patches.branch,
                "stagedFiles": patches.staged_files,
                "unstagedFiles": patches.unstaged_files,
                "untrackedFiles": patches.untracked_files,
                "conflictFiles": patches.conflict_files,
                "truncated": patches.truncated,
            })).map_err(|error| error.to_string())?.as_slice())?;
        }
    }
    sweep(&store.join("handoffs"), retention_days());
    Ok(WrittenHandoff { id, context_path })
}

pub fn delete_handoff(store: &Path, id: &str) -> Result<(), String> {
    if !safe_uuid(id) {
        return Err("삭제할 인계 기록의 형식이 올바르지 않습니다.".into());
    }
    let store = store.canonicalize().map_err(|error| error.to_string())?;
    let handoffs = store.join("handoffs").canonicalize().map_err(|_| "인계 기록이 없습니다.".to_string())?;
    let directory = handoffs.join(id).canonicalize().map_err(|_| "인계 기록이 없습니다.".to_string())?;
    if directory.parent() != Some(handoffs.as_path()) {
        return Err("인계 기록 경로가 올바르지 않습니다.".into());
    }
    fs::remove_dir_all(directory).map_err(|error| error.to_string())
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path).and_then(|mut file| file.write_all(bytes)).map_err(|error| error.to_string())
}

fn sweep(root: &Path, days: u64) {
    let Some(cutoff) = SystemTime::now().checked_sub(std::time::Duration::from_secs(days.saturating_mul(86_400))).and_then(|time| time.duration_since(UNIX_EPOCH).ok()) else { return };
    let Ok(entries) = fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else { continue };
        if !safe_uuid(name) { continue }
        let Ok(modified) = entry.metadata().and_then(|metadata| metadata.modified()) else { continue };
        let Ok(modified) = modified.duration_since(UNIX_EPOCH) else { continue };
        if modified < cutoff { fs::remove_dir_all(path).ok(); }
    }
}

fn retention_days() -> u64 {
    std::env::var("GITWORKSPACE_HANDOFF_DAYS").ok().and_then(|value| value.parse().ok()).filter(|days| (1..=365).contains(days)).unwrap_or(14)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs()).unwrap_or(0)
}

fn safe_uuid(value: &str) -> bool {
    Uuid::parse_str(value).is_ok()
}
