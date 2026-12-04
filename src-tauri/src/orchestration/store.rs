use super::model::{Attachment, OutputBlock, Settings, Task, Usage};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Journal {
    pub settings: Settings,
    pub tasks: Vec<Task>,
    pub usage: Vec<Usage>,
}

pub fn lock(directory: &Path) -> Result<File, String> {
    private_dir(directory)?;
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(directory.join("journal.lock"))
        .map_err(|error| error.to_string())?;
    file.try_lock()
        .map_err(|error| format!("Auto Agent 작업 저장소를 사용 중입니다. {error}"))?;
    Ok(file)
}

pub fn open(directory: &Path) -> Result<Journal, String> {
    private_dir(directory)?;
    let path = directory.join("tasks.json");
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Journal::default()),
        Err(error) => Err(error.to_string()),
    }
}

pub fn save(directory: &Path, data: &Journal) -> Result<(), String> {
    let contents = serde_json::to_vec(data).map_err(|error| error.to_string())?;
    atomic_write(&directory.join("tasks.json"), &contents)
}

pub fn private_dir(directory: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(directory).map_err(|error| error.to_string())
}

pub fn atomic_write(destination: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary = destination.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        #[cfg(windows)]
        if destination.exists() {
            return Err(std::io::Error::other(
                "원자적 저장을 지원하지 않는 운영체제입니다.",
            ));
        }
        fs::rename(&temporary, destination)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|error| error.to_string())
}

pub fn task_dir(directory: &Path, id: &str) -> Result<PathBuf, String> {
    if Uuid::parse_str(id).is_err() {
        return Err("작업 ID가 올바르지 않습니다.".into());
    }
    Ok(directory.join(id))
}

pub fn request_path(directory: &Path, turn: u32) -> PathBuf {
    if turn == 0 {
        directory.join("requirements.md")
    } else {
        directory.join(format!("request-{turn}.md"))
    }
}

pub fn requirements(
    directory: &Path,
    id: &str,
    turn: u32,
    input: &str,
    append: bool,
) -> Result<(), String> {
    let input = input.trim();
    if input.is_empty() || input.len() > 12_000 || input.contains('\0') {
        return Err("작업 요청을 12KB 이내로 입력하세요.".into());
    }
    if crate::context::redact(input) != input {
        return Err(
            "작업 요청에서 민감정보를 발견했습니다. 민감정보를 지운 뒤 다시 시도하세요.".into(),
        );
    }
    let dir = task_dir(directory, id)?;
    private_dir(&dir)?;
    let file = request_path(&dir, turn);
    let mut text = if append {
        fs::read_to_string(&file).map_err(|error| error.to_string())?
    } else if turn == 0 {
        "# 사용자 요구사항\n".into()
    } else {
        String::new()
    };
    if append {
        text.push_str("\n## 후속 요청\n");
    }
    text.push_str("\n");
    text.push_str(input);
    text.push_str("\n");
    if text.len() > 48_000 {
        return Err("이 작업의 요구사항 기록이 크기 제한을 초과했습니다.".into());
    }
    atomic_write(&file, text.as_bytes())
}

pub fn context(directory: &Path, task: &Task, handoff_id: &str) -> Result<String, String> {
    if Uuid::parse_str(handoff_id).is_err()
        || !task
            .attempts
            .iter()
            .any(|attempt| attempt.handoff_id.as_deref() == Some(handoff_id))
    {
        return Err("작업에서 해당 인계 기록을 찾을 수 없습니다.".into());
    }
    let path = task_dir(directory, &task.id)?
        .join("handoffs")
        .join(handoff_id)
        .join("context.md");
    let result = fs::read_to_string(path).map_err(|error| error.to_string())?;
    Ok(crate::context::redact(&result))
}

const OUTPUT_FILE: &str = "output.jsonl";
const OUTPUT_COMPACT_BYTES: u64 = 512 * 1024;
const OUTPUT_KEEP_BYTES: usize = 128 * 1024;
const OUTPUT_READ_ENTRIES: usize = 200;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredOutput {
    pub attempt_id: String,
    #[serde(default)]
    pub mobile_prompt: bool,
    #[serde(flatten)]
    pub block: OutputBlock,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
}

/// Appends one conversation block so the task pane can show it again after a restart.
pub fn append_output(
    directory: &Path,
    id: &str,
    attempt_id: &str,
    block: &OutputBlock,
    mobile_prompt: bool,
    attachments: &[Attachment],
) -> Result<(), String> {
    let dir = task_dir(directory, id)?;
    private_dir(&dir)?;
    let path = dir.join(OUTPUT_FILE);
    let mut line = serde_json::to_vec(&StoredOutput {
        attempt_id: attempt_id.into(),
        mobile_prompt,
        block: block.clone(),
        attachments: attachments.to_vec(),
    })
    .map_err(|error| error.to_string())?;
    line.push(b'\n');
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(|error| error.to_string())?;
    file.write_all(&line).map_err(|error| error.to_string())?;
    let size = file.metadata().map_err(|error| error.to_string())?.len();
    drop(file);
    if size > OUTPUT_COMPACT_BYTES {
        let lines = output_lines(&path)?;
        let mut kept = 0;
        let start = lines
            .iter()
            .rposition(|line| {
                kept += line.len() + 1;
                kept > OUTPUT_KEEP_BYTES
            })
            .map_or(0, |index| index + 1);
        let mut contents = lines[start..].join("\n");
        contents.push('\n');
        atomic_write(&path, contents.as_bytes())?;
    }
    Ok(())
}

pub fn output(directory: &Path, id: &str) -> Result<Vec<StoredOutput>, String> {
    let path = task_dir(directory, id)?.join(OUTPUT_FILE);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let entries: Vec<StoredOutput> = output_lines(&path)?
        .iter()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let skip = entries.len().saturating_sub(OUTPUT_READ_ENTRIES);
    Ok(entries.into_iter().skip(skip).collect())
}

fn output_lines(path: &Path) -> Result<Vec<String>, String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    Ok(String::from_utf8_lossy(&bytes)
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}
