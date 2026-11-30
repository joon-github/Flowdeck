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
}

pub(super) struct Pending {
    pub view: Approval,
    pub attempt: String,
    pub request: Request,
    pub sink: mpsc::UnboundedSender<Value>,
}

const HIDDEN: &str = "CLI가 확인 가능한 실행 정보를 제공하지 않았거나 민감정보가 포함되어 있습니다. 이 요청은 현재 화면에서 거절할 수 있습니다.";

fn display(action: Option<&Value>) -> Option<String> {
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
        && redact(&detail) == detail
        && !detail.chars().any(|ch| {
            (ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
                || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }))
    .then_some(detail)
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
    let detail = if tool == "Bash" {
        input
            .and_then(|v| v.get("command"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .and_then(|_| display(input))
    } else {
        input.and_then(|input| display(Some(&json!({"tool":tool,"input":input}))))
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
    Some(Request {
        provider: AgentProvider::Claude,
        wire_id: json!(id),
        action: if tool == "Bash" {
            "명령 실행"
        } else {
            "도구 실행"
        },
        detail: detail.unwrap_or_else(|| HIDDEN.into()),
        allowed,
        denied: reply(
            json!({"behavior":"deny","message":"사용자가 이 요청을 허용하지 않았습니다."}),
        ),
    })
}

pub(super) fn codex_request(event: &Value, item: Option<&Value>) -> Option<Request> {
    let id = rpc_id(event)?;
    let params = &event["params"];
    let (action, detail) = match event["method"].as_str()? {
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
                    .and_then(|_| display(Some(network)));
                ("네트워크 접근", detail)
            } else {
                let detail = command.filter(|command| !command.trim().is_empty())
                    .and_then(|_| display(Some(&json!({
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
                    display(Some(&json!({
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
    let detail = input
        .filter(|input| {
            let identified = title.is_some() || kind.is_some_and(|kind| kind != "other");
            identified
                && (kind != Some("execute")
                    || input["command"]
                        .as_str()
                        .is_some_and(|command| !command.trim().is_empty()))
        })
        .and_then(|input| {
            display(Some(&json!({
                "title":title,"kind":kind,"input":input,
                "locations":field("locations"),"content":field("content"),
            })))
        });
    let reply = |selected: Option<&str>| {
        json!({
            "jsonrpc":"2.0","id":id,"result":{"outcome": selected.map_or_else(
                ||json!({"outcome":"cancelled"}), |choice|json!({"outcome":"selected","optionId":choice}))
            }
        })
    };
    Some(Request {
        provider: AgentProvider::Cursor,
        wire_id: id.clone(),
        action: "도구 실행",
        allowed: detail
            .as_ref()
            .and_then(|_| option("allow_once"))
            .map(|id| reply(Some(id))),
        detail: detail.unwrap_or_else(|| HIDDEN.into()),
        denied: reply(option("reject_once")),
    })
}
