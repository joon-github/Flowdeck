use super::question::{Question, Questions};
use crate::context::{AgentProvider, redact};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub id: String,
    pub task_id: String,
    pub repository_id: String,
    pub provider: AgentProvider,
    pub action: String,
    pub detail: String,
    pub can_allow: bool,
    pub can_allow_for_session: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub session_scope: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub questions: Option<Vec<Question>>,
}

#[derive(Clone, Serialize)]
pub struct ApprovalList {
    pub revision: u64,
    pub requests: Vec<Approval>,
}

pub(super) struct Request {
    pub provider: AgentProvider,
    pub wire_id: Value,
    pub action: &'static str,
    pub detail: String,
    pub allowed: Option<Value>,
    pub denied: Value,
    pub session_key: Option<String>,
    /// Sent instead of `allowed` for a session grant, so the Agent applies its own wider rule.
    pub session_allowed: Option<Value>,
    pub session_scope: Vec<String>,
    pub questions: Option<Questions>,
}

pub(super) struct Pending {
    pub view: Approval,
    pub attempt: String,
    pub request: Request,
    pub sink: mpsc::UnboundedSender<Value>,
    pub permission: Option<SessionPermission>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct SessionPermission {
    pub repository_id: String,
    pub task_id: String,
    pub provider: AgentProvider,
    pub session_id: String,
    pub key: String,
}

#[derive(Default)]
pub(super) struct SessionApprovals {
    granted: Vec<SessionPermission>,
}

impl SessionApprovals {
    pub fn contains(&self, permission: &SessionPermission) -> bool {
        self.granted.contains(permission)
    }

    pub fn remember(&mut self, permission: SessionPermission) {
        if self.contains(&permission) {
            return;
        }
        if self.granted.len() >= 256 {
            self.granted.remove(0);
        }
        self.granted.push(permission);
    }

    pub fn retain_task_session(&mut self, task_id: &str, session: Option<(AgentProvider, &str)>) {
        self.granted.retain(|grant| {
            grant.task_id != task_id || session == Some((grant.provider, grant.session_id.as_str()))
        });
    }
}

const HIDDEN: &str = "CLI가 실행할 내용을 알려주지 않아 이 요청을 허용할 수 없습니다. 거절한 뒤 Agent에게 다시 요청하세요.";
const PREVIEW_TEXT: usize = 2_000;
const PREVIEW_ITEMS: usize = 40;
const PREVIEW_TOTAL: usize = 12_000;

/// The exact text, or `None` when it holds a secret so the caller shows the masked `preview`.
pub(super) fn display(action: Option<&Value>) -> Option<String> {
    exact(action).filter(|detail| redact(detail) == *detail)
}

/// The exact text when it is short and has no hidden characters, secrets included.
pub(super) fn exact(action: Option<&Value>) -> Option<String> {
    let action = action?;
    if action.is_null() {
        return None;
    }
    let detail = match action {
        Value::String(text) => text.clone(),
        _ => serde_json::to_string_pretty(action).ok()?,
    };
    (!detail.trim().is_empty()
        && detail.len() <= 12_000
        && !detail.chars().any(|ch| {
            (ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
                || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }))
    .then_some(detail)
}

/// What the person reads before allowing a request: secrets are masked, long values are
/// shortened and invisible characters are spelled out, so a large edit or a command that
/// mentions a key can still be reviewed and allowed. `display` stays exact for grant keys.
pub(super) fn preview(action: Option<&Value>) -> Option<String> {
    let action = action.filter(|value| !value.is_null())?;
    let text = match action {
        Value::String(text) => clip(text, PREVIEW_TEXT),
        _ => serde_json::to_string_pretty(&abridge(action)).ok()?,
    };
    let text = clip(&visible(&redact(&text)), PREVIEW_TOTAL);
    (!text.trim().is_empty()).then_some(text)
}

fn abridge(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(clip(text, PREVIEW_TEXT)),
        Value::Array(items) => {
            let mut list: Vec<_> = items.iter().take(PREVIEW_ITEMS).map(abridge).collect();
            if items.len() > PREVIEW_ITEMS {
                list.push(json!(format!("… {}개 항목 생략", items.len() - PREVIEW_ITEMS)));
            }
            Value::Array(list)
        }
        Value::Object(map) => Value::Object(map.iter().map(|(key, value)| (key.clone(), abridge(value))).collect()),
        other => other.clone(),
    }
}

fn clip(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}\n… {}자 생략", &text[..end], text[end..].chars().count()),
        None => text.to_owned(),
    }
}

fn visible(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if (ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
                || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                format!("\\u{{{:04x}}}", ch as u32)
            } else {
                ch.to_string()
            }
        })
        .collect()
}

fn rpc_id(event: &Value) -> Option<Value> {
    let id = event.get("id")?;
    (id.is_u64()
        || id.is_i64()
        || id
            .as_str()
            .is_some_and(|id| !id.is_empty() && id.len() < 128))
    .then(|| id.clone())
}

fn session_key(detail: &str, metadata: &Value, ignored: &[&str]) -> Option<String> {
    let mut metadata = metadata.as_object()?.clone();
    for key in ignored {
        metadata.remove(*key);
    }
    display(Some(&json!({"operation": detail, "scope": metadata})))
}

const MAX_SESSION_RULES: usize = 8;

// Claude suggests the rules that would have let the call through: often a folder
// rather than the exact command. Only additive allow rules are kept, and every one is
// limited to the session, even when Claude proposed saving it to a settings file.
fn claude_session_rules(suggestions: &Value, covered: &[String]) -> (Vec<Value>, Vec<String>) {
    let mut rules = Vec::new();
    let mut scope = Vec::new();
    for suggestion in suggestions.as_array().into_iter().flatten() {
        let update = match suggestion["type"].as_str() {
            Some("addRules") if suggestion["behavior"] == "allow" => {
                let Some(list) = suggestion["rules"].as_array().filter(|list| !list.is_empty()) else {
                    continue;
                };
                let parsed: Option<Vec<_>> = list
                    .iter()
                    .filter(|rule| !rule["toolName"].as_str().is_some_and(|tool| covered.iter().any(|name| name == tool)))
                    .map(claude_rule)
                    .collect();
                let Some(parsed) = parsed.filter(|parsed| !parsed.is_empty()) else { continue };
                let (values, labels): (Vec<_>, Vec<_>) = parsed.into_iter().unzip();
                scope.extend(labels);
                json!({"type":"addRules","rules":values,"behavior":"allow","destination":"session"})
            }
            Some("addDirectories") => {
                let Some(list) = suggestion["directories"].as_array().filter(|list| !list.is_empty()) else {
                    continue;
                };
                let directories: Option<Vec<_>> = list
                    .iter()
                    .map(|directory| directory.as_str().filter(|path| safe_rule_text(path)))
                    .collect();
                let Some(directories) = directories else { continue };
                scope.extend(directories.iter().map(|path| format!("작업 폴더 추가: {path}")));
                json!({"type":"addDirectories","directories":directories,"destination":"session"})
            }
            _ => continue,
        };
        rules.push(update);
        if rules.len() + 1 >= MAX_SESSION_RULES {
            break;
        }
    }
    (rules, scope)
}

fn claude_rule(rule: &Value) -> Option<(Value, String)> {
    let tool = rule["toolName"]
        .as_str()
        .filter(|name| !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))?;
    let content = match &rule["ruleContent"] {
        Value::Null => None,
        value => Some(value.as_str().filter(|text| safe_rule_text(text))?),
    };
    let label = match tool {
        "Read" => "읽기",
        "Edit" => "편집",
        "Write" => "쓰기",
        "Bash" => "명령",
        other => other,
    };
    let text = match content {
        // `//path` is how Claude writes an absolute path in a rule.
        Some(path) if matches!(tool, "Read" | "Edit" | "Write") => {
            format!("{label}: {}", path.strip_prefix('/').filter(|p| p.starts_with('/')).unwrap_or(path))
        }
        Some(content) => format!("{label}: {content}"),
        None => format!("{label}: 모두"),
    };
    let mut value = json!({"toolName": tool});
    if let Some(content) = content {
        value["ruleContent"] = json!(content);
    }
    Some((value, text))
}

/// What a session grant covers: every request of the same kind in that Agent session.
pub(super) struct Group {
    key: String,
    label: String,
    tools: Vec<String>,
}

fn group(key: &str, label: &str) -> Group {
    Group { key: key.into(), label: label.into(), tools: Vec::new() }
}

fn claude_group(tool: &str) -> Option<Group> {
    if tool.is_empty()
        || tool.len() > 128
        || !tool.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return None;
    }
    let (key, label, tools): (&str, &str, &[&str]) = match tool {
        "Bash" => ("command", "모든 명령 실행", &["Bash"]),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            ("edit", "모든 파일 편집", &["Edit", "Write", "MultiEdit", "NotebookEdit"])
        }
        "WebFetch" | "WebSearch" => ("web", "웹 검색과 가져오기", &["WebFetch", "WebSearch"]),
        _ => {
            return Some(Group {
                key: format!("tool:{tool}"),
                label: format!("{tool} 도구 전체"),
                tools: vec![tool.into()],
            });
        }
    };
    Some(Group { tools: tools.iter().map(|tool| (*tool).to_owned()).collect(), ..group(key, label) })
}

fn safe_rule_text(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 1000 && exact(Some(&json!(text))).as_deref() == Some(text)
}

pub(super) fn claude_request(event: &Value) -> Option<Request> {
    let data = &event["request"];
    if event["type"] != "control_request" || data["subtype"] != "can_use_tool" {
        return None;
    }
    let id = event["request_id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() < 128)?;
    let tool = data["tool_name"].as_str().unwrap_or_default();
    let input = data.get("input").filter(|value| value.is_object());
    let questions = if tool == "AskUserQuestion" {
        input.and_then(|input| Questions::parse(input, true))
    } else {
        None
    };
    let detail = if tool == "Bash" {
        input
            .and_then(|v| v.get("command"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .and_then(|_| preview(input))
    } else {
        input.and_then(|input| preview(Some(&json!({"tool":tool,"input":input}))))
    };
    let reply = |result: Value| {
        json!({"type":"control_response","response":{
            "subtype":"success","request_id":id,"response":result
        }})
    };
    let allowed = if matches!(tool, "AskUserQuestion" | "ExitPlanMode" | "") || detail.is_none() {
        None
    } else {
        Some(reply(json!({"behavior":"allow","updatedInput":input})))
    };
    // Claude applies the tool-wide rule itself, so it stops asking for that kind of call;
    // its own folder suggestions are kept for calls that reach outside the working tree.
    let group = allowed.as_ref().and_then(|_| claude_group(tool));
    let mut session_scope = Vec::new();
    let session_allowed = group.as_ref().map(|group| {
        let (extra, labels) = claude_session_rules(&data["permission_suggestions"], &group.tools);
        let tools: Vec<_> = group.tools.iter().map(|tool| json!({"toolName": tool})).collect();
        let mut rules = vec![json!({"type":"addRules","rules":tools,"behavior":"allow","destination":"session"})];
        rules.extend(extra);
        session_scope.push(group.label.clone());
        session_scope.extend(labels);
        reply(json!({"behavior":"allow","updatedInput":input,"updatedPermissions":rules}))
    });
    let session_key = group.map(|group| group.key);
    Some(Request {
        provider: AgentProvider::Claude,
        wire_id: json!(id),
        action: if questions.is_some() {
            "Agent 질문"
        } else if tool == "Bash" {
            "명령 실행"
        } else {
            "도구 실행"
        },
        detail: if questions.is_some() { String::new() } else { detail.unwrap_or_else(|| HIDDEN.into()) },
        allowed,
        denied: reply(
            json!({"behavior":"deny","message":"사용자가 이 요청을 허용하지 않았습니다."}),
        ),
        session_key,
        session_allowed,
        session_scope,
        questions,
    })
}

pub(super) fn codex_request(event: &Value, item: Option<&Value>) -> Option<Request> {
    let id = rpc_id(event)?;
    let params = &event["params"];
    let method = event["method"].as_str()?;
    if method == "item/tool/requestUserInput" {
        let questions = Questions::parse(params, false)?;
        return Some(Request {
            provider: AgentProvider::Codex, wire_id: id.clone(), action: "Agent 질문",
            detail: String::new(), allowed: None, session_key: None, questions: Some(questions),
            session_allowed: None, session_scope: Vec::new(),
            denied: json!({"id":id,"error":{"code":-32000,"message":"User declined to answer."}}),
        });
    }
    let (action, detail) = match method {
        "item/commandExecution/requestApproval" => {
            let command = params["command"]
                .as_str()
                .or_else(|| item.and_then(|i| i["command"].as_str()));
            let cwd = params["cwd"]
                .as_str()
                .or_else(|| item.and_then(|i| i["cwd"].as_str()));
            let context = params
                .get("networkApprovalContext")
                .filter(|value| !value.is_null());
            if let Some(network) = context {
                let detail = network["host"]
                    .as_str()
                    .filter(|host| !host.trim().is_empty())
                    .and_then(|_| preview(Some(network)));
                ("네트워크 접근", detail)
            } else {
                let detail = command.filter(|command| !command.trim().is_empty())
                    .and_then(|_| preview(Some(&json!({
                        "command":command,"cwd":cwd,"additionalPermissions":params.get("additionalPermissions"),
                    }))));
                ("명령 실행", detail)
            }
        }
        "item/fileChange/requestApproval" => {
            let changes = item
                .and_then(|i| i.get("changes"))
                .filter(|value| value.as_array().is_some_and(|list| !list.is_empty()));
            (
                "파일 변경",
                changes.and_then(|changes| {
                    preview(Some(&json!({
                        "changes": changes, "grantRoot":params.get("grantRoot"),
                    })))
                }),
            )
        }
        _ => return None,
    };
    let decision = |value: &str| json!({"id":id,"result":{"decision":value}});
    let offered = params["availableDecisions"].as_array();
    let allowed = detail.is_some()
        && offered.is_none_or(|choices| choices.iter().any(|choice| choice == "accept"));
    let kind = match action {
        "네트워크 접근" => group("network", "모든 네트워크 접근"),
        "파일 변경" => group("edit", "모든 파일 변경"),
        _ => group("command", "모든 명령 실행"),
    };
    let (session_key, session_scope) = if allowed {
        (Some(kind.key), vec![kind.label])
    } else {
        (None, Vec::new())
    };
    Some(Request {
        provider: AgentProvider::Codex,
        wire_id: id.clone(),
        action,
        detail: detail.unwrap_or_else(|| HIDDEN.into()),
        allowed: allowed.then(|| decision("accept")),
        denied: decision(
            if offered.is_some_and(|options| !options.iter().any(|option| option == "decline")) {
                "cancel"
            } else {
                "decline"
            },
        ),
        session_key,
        session_allowed: None,
        session_scope,
        questions: None,
    })
}

pub(super) fn cursor_request(event: &Value, previous: Option<&Value>) -> Option<Request> {
    if event["method"] != "session/request_permission" {
        return None;
    }
    let id = rpc_id(event)?;
    let params = &event["params"];
    let call = &params["toolCall"];
    let options = params["options"].as_array()?;
    let option = |kind: &str| {
        options
            .iter()
            .find(|option| option["kind"] == kind)
            .and_then(|entry| entry["optionId"].as_str())
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 128
                    && options
                        .iter()
                        .filter(|option| option["optionId"].as_str() == Some(*id))
                        .count()
                        == 1
            })
    };
    let field = |name: &str| {
        call.get(name).filter(|value| !value.is_null()).or_else(|| {
            previous
                .and_then(|item| item.get(name))
                .filter(|value| !value.is_null())
        })
    };
    let title = field("title")
        .and_then(Value::as_str)
        .filter(|title| !title.trim().is_empty());
    let kind = field("kind")
        .and_then(Value::as_str)
        .filter(|kind| !kind.trim().is_empty());
    let has_input = |value: &&Value| value.as_object().is_some_and(|object| !object.is_empty());
    let input = call.get("rawInput").filter(has_input).or_else(|| {
        previous
            .and_then(|item| item.get("rawInput"))
            .filter(has_input)
    });
    let command = input
        .and_then(|input| input["command"].as_str())
        .is_some_and(|command| !command.trim().is_empty());
    // Without its input a call is still known by the title Cursor shows for it, except a
    // command, whose title alone does not say exactly what would run.
    let identified = (title.is_some() || (input.is_some() && kind.is_some_and(|kind| kind != "other")))
        && (kind != Some("execute") || command);
    let shown = identified.then(|| {
        json!({
            "title":title,"kind":kind,"input":input,
            "locations":field("locations"),"content":field("content"),
        })
    });
    let exact = shown.as_ref().and_then(|shown| display(Some(shown)));
    let detail = exact.clone().or_else(|| preview(shown.as_ref()));
    let reply = |selected: Option<&str>| {
        json!({
            "jsonrpc":"2.0","id":id,"result":{"outcome": selected.map_or_else(
                ||json!({"outcome":"cancelled"}), |choice|json!({"outcome":"selected","optionId":choice}))
            }
        })
    };
    let allowed = detail
        .as_ref()
        .and_then(|_| option("allow_once"))
        .map(|id| reply(Some(id)));
    let kind_group = match kind {
        Some("execute") => Some(group("command", "모든 명령 실행")),
        Some("edit" | "delete" | "move") => Some(group("edit", "모든 파일 변경")),
        Some("read" | "search") => Some(group("read", "모든 파일 읽기와 검색")),
        Some("fetch") => Some(group("web", "웹 가져오기")),
        _ => None,
    };
    let mut session_scope = Vec::new();
    let session_key = match kind_group.filter(|_| allowed.is_some()) {
        Some(kind) => {
            session_scope.push(kind.label);
            Some(kind.key)
        }
        // Unclassified tools keep the narrow grant: the same call only.
        None => exact
        .as_deref()
        .filter(|_| allowed.is_some())
        .and_then(|detail| {
            let mut scope = params.clone();
            if let Some(tool_call) = scope["toolCall"].as_object_mut() {
                for key in [
                    "toolCallId",
                    "status",
                    "title",
                    "kind",
                    "rawInput",
                    "locations",
                    "content",
                ] {
                    tool_call.remove(key);
                }
            }
            session_key(detail, &scope, &["sessionId", "options"])
        }),
    };
    Some(Request {
        provider: AgentProvider::Cursor,
        wire_id: id.clone(),
        action: "도구 실행",
        allowed,
        detail: detail.unwrap_or_else(|| HIDDEN.into()),
        denied: reply(option("reject_once")),
        session_key,
        session_allowed: None,
        session_scope,
        questions: None,
    })
}
