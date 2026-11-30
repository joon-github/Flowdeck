use super::AgentProvider;
use super::redact::redact;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const MESSAGE_LIMIT: usize = 24;
const TEXT_LIMIT: usize = 2_000;
const FILE_LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct SessionSummary {
    pub session_id: String,
    pub title: String,
    pub path: PathBuf,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Default)]
pub struct SessionRecord {
    pub session_id: Option<String>,
    pub goal: Option<String>,
    pub messages: Vec<Turn>,
    pub commands: Vec<String>,
    pub tools: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Turn {
    pub role: String,
    pub text: String,
}

pub struct SessionQuery {
    pub sessions: Vec<SessionSummary>,
    pub warnings: Vec<String>,
}

pub struct ContextHomes {
    pub codex: PathBuf,
    pub claude: PathBuf,
    pub cursor: PathBuf,
}

impl ContextHomes {
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        Self {
            codex: env_dir("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
            claude: env_dir("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude")),
            cursor: env_dir("CURSOR_HOME").unwrap_or_else(|| home.join(".cursor")),
        }
    }
}

fn env_dir(name: &str) -> Option<PathBuf> {
    let value = std::env::var_os(name)?;
    if value.is_empty() { None } else { Some(PathBuf::from(value)) }
}

pub fn list(homes: &ContextHomes, provider: AgentProvider, root: &Path) -> Result<SessionQuery, String> {
    let root = canonicalize_dir(root)?;
    let (mut sessions, mut warnings) = match provider {
        AgentProvider::Codex => list_codex(&homes.codex, &root)?,
        AgentProvider::Claude => list_claude(&homes.claude, &root)?,
        AgentProvider::Cursor => list_cursor(&homes.cursor, &root)?,
    };
    sessions.sort_by(|left, right| right.updated_at.cmp(&left.updated_at).then_with(|| left.session_id.cmp(&right.session_id)));
    let mut seen = HashSet::new();
    sessions.retain(|session| seen.insert(session.session_id.clone()));
    if sessions.len() > 200 {
        sessions.truncate(200);
        warnings.push("세션이 많아 최근 200개만 표시합니다.".into());
    }
    Ok(SessionQuery { sessions, warnings })
}

pub fn read(homes: &ContextHomes, provider: AgentProvider, path: &Path) -> Result<SessionRecord, String> {
    let home = match provider {
        AgentProvider::Codex => &homes.codex,
        AgentProvider::Claude => &homes.claude,
        AgentProvider::Cursor => &homes.cursor,
    };
    let path = contained(home, path)?;
    match provider {
        AgentProvider::Codex => read_codex(&path),
        AgentProvider::Claude => read_claude(&path),
        AgentProvider::Cursor => read_cursor(&path),
    }
}

fn canonicalize_dir(path: &Path) -> Result<PathBuf, String> {
    let path = path.canonicalize().map_err(|error| error.to_string())?;
    if path.is_dir() { Ok(path) } else { Err("작업 폴더가 없습니다.".into()) }
}

fn contained(root: &Path, file: &Path) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    let file = file.canonicalize().map_err(|error| error.to_string())?;
    if file.starts_with(&root) { Ok(file) } else { Err("세션 파일이 허용된 디렉터리 밖에 있습니다.".into()) }
}

fn same_directory(root: &Path, cwd: &str) -> bool {
    let candidate = Path::new(cwd);
    match candidate.canonicalize() {
        Ok(path) => path == root,
        Err(_) => false,
    }
}

fn modified(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|time| time.as_secs())
        .unwrap_or(0)
}

fn list_codex(home: &Path, root: &Path) -> Result<(Vec<SessionSummary>, Vec<String>), String> {
    let sessions = home.join("sessions");
    if !sessions.exists() { return Ok((Vec::new(), Vec::new())); }
    let mut found = Vec::new();
    let mut scanned = 0usize;
    let mut warnings = Vec::new();
    for file in walk_files(&sessions, "jsonl", 3000) {
        scanned += 1;
        let Some(line) = first_line(&file) else { continue };
        let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
        let payload = &value["payload"];
        if value["type"] != "session_meta" { continue }
        let Some(cwd) = payload["cwd"].as_str() else { continue };
        if !same_directory(root, cwd) { continue }
        let Some(id) = payload["session_id"].as_str().filter(|id| safe_id(id)) else { continue };
        found.push(SessionSummary {
            title: format!("Codex {id}"),
            session_id: id.to_owned(),
            updated_at: modified(&file),
            path: file,
        });
    }
    if scanned == 3000 {
        warnings.push("Codex 세션 파일이 많아 일부만 살펴봤습니다.".into());
    }
    Ok((found, warnings))
}

fn read_codex(path: &Path) -> Result<SessionRecord, String> {
    let mut record = SessionRecord::default();
    for line in read_lines(path)? {
        let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
        let payload = &value["payload"];
        if value["type"] == "session_meta" {
            record.session_id = payload["session_id"].as_str().map(str::to_owned);
        }
        if value["type"] == "response_item" && payload["type"] == "message" {
            let role = payload["role"].as_str().unwrap_or("unknown");
            if role == "developer" { continue }
            let text = texts(&payload["content"]);
            if text.is_empty() { continue }
            push_message(&mut record, role, &text);
        }
    }
    finish(&mut record);
    Ok(record)
}

fn list_claude(home: &Path, root: &Path) -> Result<(Vec<SessionSummary>, Vec<String>), String> {
    let projects = home.join("projects");
    if !projects.exists() { return Ok((Vec::new(), Vec::new())); }
    let mut found = Vec::new();
    let mut scanned = 0usize;
    for directory in fs::read_dir(&projects).map_err(|error| error.to_string())?.flatten() {
        let directory = directory.path();
        if !directory.is_dir() { continue }
        for file in fs::read_dir(&directory).into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().and_then(|value| value.to_str()) != Some("jsonl") { continue }
            scanned += 1;
            if scanned > 2000 { break }
            let Some(line) = first_line(&path) else { continue };
            let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
            let Some(cwd) = value["cwd"].as_str() else { continue };
            if !same_directory(root, cwd) { continue }
            let Some(id) = value["sessionId"].as_str().filter(|id| safe_id(id)) else { continue };
            found.push(SessionSummary {
                title: format!("Claude {id}"),
                session_id: id.to_owned(),
                updated_at: modified(&path),
                path,
            });
        }
    }
    let warnings = if scanned > 2000 {
        vec!["Claude 세션 파일이 많아 일부만 살펴봤습니다.".into()]
    } else {
        Vec::new()
    };
    Ok((found, warnings))
}

fn read_claude(path: &Path) -> Result<SessionRecord, String> {
    let mut record = SessionRecord::default();
    for line in read_lines(path)? {
        let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
        if value["isSidechain"] == true { continue }
        record.session_id = record.session_id.or_else(|| value["sessionId"].as_str().map(str::to_owned));
        let kind = value["type"].as_str().unwrap_or("");
        if kind != "user" && kind != "assistant" { continue }
        let message = &value["message"];
        let role = message["role"].as_str().unwrap_or(kind);
        for block in content_blocks(&message["content"]) {
            match block.kind.as_str() {
                "text" if !block.text.is_empty() => push_message(&mut record, role, &block.text),
                "tool_use" if block.command.as_ref().is_some() => {
                    record.commands.push(limit(block.command.as_deref().unwrap_or_default()));
                }
                "tool_use" => record.tools.push(limit(&block.name.unwrap_or_else(|| "tool".into()))),
                "tool_result" if !block.text.is_empty() => record.tools.push(limit(&block.text)),
                _ => {}
            }
        }
    }
    finish(&mut record);
    Ok(record)
}

struct Block {
    kind: String,
    name: Option<String>,
    text: String,
    command: Option<String>,
}

fn content_blocks(value: &Value) -> Vec<Block> {
    if let Some(text) = value.as_str() {
        return vec![Block { kind: "text".into(), name: None, text: text.to_owned(), command: None }];
    }
    value.as_array().into_iter().flatten().filter_map(|block| {
        if let Some(text) = block.as_str() {
            return Some(Block { kind: "text".into(), name: None, text: text.to_owned(), command: None });
        }
        let kind = block["type"].as_str().unwrap_or("text");
        if kind == "thinking" { return None; }
        let command = block["input"]["command"].as_str().map(str::to_owned);
        let text = block["text"].as_str()
            .or_else(|| block["content"].as_str())
            .map(str::to_owned)
            .unwrap_or_default();
        Some(Block { kind: kind.to_owned(), name: block["name"].as_str().map(str::to_owned), text, command })
    }).collect()
}

fn list_cursor(home: &Path, root: &Path) -> Result<(Vec<SessionSummary>, Vec<String>), String> {
    let chats = home.join("chats");
    if !chats.exists() { return Ok((Vec::new(), Vec::new())); }
    let mut found = Vec::new();
    for workspace in fs::read_dir(&chats).map_err(|error| error.to_string())?.flatten() {
        let workspace = workspace.path();
        if !workspace.is_dir() { continue }
        for chat in fs::read_dir(&workspace).into_iter().flatten().flatten() {
            let directory = chat.path();
            let meta_path = directory.join("meta.json");
            let Ok(text) = fs::read_to_string(&meta_path) else { continue };
            let Ok(meta) = serde_json::from_str::<Value>(&text) else { continue };
            let Some(cwd) = meta["cwd"].as_str() else { continue };
            if !same_directory(root, cwd) { continue }
            let Some(id) = directory.file_name().and_then(|name| name.to_str()).filter(|id| safe_id(id)) else { continue };
            let title = meta["title"].as_str().filter(|title| !title.is_empty()).unwrap_or(id);
            found.push(SessionSummary {
                title: title.chars().take(80).collect(),
                session_id: id.to_owned(),
                updated_at: meta["updatedAtMs"].as_u64().map(|value| value / 1000).unwrap_or_else(|| modified(&meta_path)),
                path: directory,
            });
        }
    }
    Ok((found, Vec::new()))
}

fn read_cursor(path: &Path) -> Result<SessionRecord, String> {
    let mut record = SessionRecord { session_id: path.file_name().and_then(|name| name.to_str()).map(str::to_owned), ..SessionRecord::default() };
    for name in ["store.db", "store.db-wal"] {
        let file = path.join(name);
        let Ok(metadata) = fs::metadata(&file) else { continue };
        if metadata.len() > FILE_LIMIT { continue }
        let bytes = fs::read(&file).map_err(|error| error.to_string())?;
        for value in json_objects(&bytes) {
            let role = value["role"].as_str().unwrap_or("");
            if role == "system" { continue }
            let text = texts(&value["content"]);
            if text.is_empty() { continue }
            if role == "tool" {
                record.tools.push(limit(&text));
            } else if role == "user" || role == "assistant" {
                push_message(&mut record, role, &text);
            }
        }
    }
    finish(&mut record);
    Ok(record)
}

fn json_objects(bytes: &[u8]) -> Vec<Value> {
    let needle = b"{\"role\"";
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut index = 0;
    while index + needle.len() < bytes.len() && found.len() < 200 {
        if bytes[index..].starts_with(needle) {
            if let Some(slice) = balanced_json(bytes, index) {
                if let Ok(value) = serde_json::from_slice::<Value>(&slice) {
                    let role = value.get("role").and_then(Value::as_str).unwrap_or("");
                    let text = texts(&value["content"]);
                    if !role.is_empty() && seen.insert(format!("{role}\n{text}")) {
                        found.push(value);
                    }
                }
                index += slice.len().max(1);
                continue;
            }
        }
        index += 1;
    }
    found
}

fn balanced_json(bytes: &[u8], start: usize) -> Option<Vec<u8>> {
    let mut output = Vec::new();
    let mut index = start;
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    while index < bytes.len() && output.len() < 200_000 {
        let byte = bytes[index];
        if in_string {
            if escaped {
                escaped = false;
                output.push(byte);
            } else if byte == b'\\' {
                escaped = true;
                output.push(byte);
            } else if byte == b'"' {
                in_string = false;
                output.push(byte);
            } else if byte < 0x20 {
                output.push(b' ');
            } else {
                output.push(byte);
            }
        } else if byte == b'"' {
            in_string = true;
            output.push(byte);
        } else if byte == b'{' {
            depth += 1;
            output.push(byte);
        } else if byte == b'}' {
            depth -= 1;
            output.push(byte);
            if depth == 0 {
                return Some(output);
            }
        } else if byte >= 0x20 {
            output.push(byte);
        }
        index += 1;
    }
    None
}

fn texts(value: &Value) -> String {
    if let Some(text) = value.as_str() { return text.to_owned(); }
    let mut output = String::new();
    if let Some(items) = value.as_array() {
        for item in items {
            let text = item["text"].as_str().or_else(|| item.as_str());
            if let Some(text) = text {
                if !output.is_empty() { output.push('\n'); }
                output.push_str(text);
            }
        }
    }
    output
}

fn push_message(record: &mut SessionRecord, role: &str, text: &str) {
    let mut text = text.to_owned();
    if role == "user" {
        text = strip_user_info(&text);
    }
    let text = limit(&text);
    if text.trim().is_empty() { return }
    if role == "user" && record.goal.is_none() {
        record.goal = Some(text.clone());
    }
    record.messages.push(Turn { role: role.to_owned(), text });
}

fn strip_user_info(text: &str) -> String {
    let trimmed = text.trim_start();
    if let Some(rest) = trimmed.strip_prefix("<user_info>") {
        if let Some(end) = rest.find("</user_info>") {
            return rest[end + "</user_info>".len()..].trim().to_owned();
        }
    }
    text.to_owned()
}

fn finish(record: &mut SessionRecord) {
    if record.messages.len() > MESSAGE_LIMIT {
        let skip = record.messages.len() - MESSAGE_LIMIT;
        record.messages.drain(0..skip);
    }
    for message in &mut record.messages {
        message.text = redact(&message.text);
    }
    record.goal = record.goal.as_ref().map(|goal| redact(goal));
    record.commands = record.commands.iter().map(|value| redact(value)).filter(|value| !value.is_empty()).take(20).collect();
    record.tools = record.tools.iter().map(|value| redact(value)).filter(|value| !value.is_empty()).take(20).collect();
}

fn limit(text: &str) -> String {
    text.chars().take(TEXT_LIMIT).collect()
}

fn safe_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.chars().all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_')
}

fn first_line(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut reader = std::io::BufReader::new(file);
    let mut line = String::new();
    use std::io::BufRead;
    reader.read_line(&mut line).ok()?;
    if line.len() > 64 * 1024 { return None; }
    Some(line)
}

fn read_lines(path: &Path) -> Result<Vec<String>, String> {
    let metadata = fs::metadata(path).map_err(|error| error.to_string())?;
    if metadata.len() > FILE_LIMIT {
        return Err("세션 파일이 읽을 수 있는 크기를 초과했습니다.".into());
    }
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let reader = std::io::BufReader::new(file);
    use std::io::BufRead;
    reader.lines().take(4_000).collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())
}

fn walk_files(root: &Path, extension: &str, limit: usize) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(&directory) else { continue };
        for entry in entries.flatten() {
            if files.len() >= limit { return files; }
            let path = entry.path();
            if path.is_dir() { pending.push(path); continue }
            if path.extension().and_then(|value| value.to_str()) == Some(extension) {
                files.push(path);
            }
        }
    }
    files
}
