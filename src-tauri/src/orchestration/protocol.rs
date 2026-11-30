use super::{
    approval::{self, Request},
    model::{OutputBlock, OutputKind},
    usage::{OUTPUT_CHAR_LIMIT, Observation},
};
use crate::context::AgentProvider as Provider;
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path};

const INIT: &str = "gw-initialize";
const SESSION: &str = "gw-session";
const PROMPT: &str = "gw-prompt";

pub(super) struct Protocol {
    provider: Provider,
    cwd: String,
    prompt: String,
    session: Option<String>,
    thread: Option<String>,
    turn: Option<String>,
    items: HashMap<String, Value>,
    phase: Phase,
    cursor_text: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Initialize,
    Session,
    Prompt,
}

#[derive(Default)]
pub(super) struct Update {
    pub messages: Vec<Value>,
    pub approval: Option<Request>,
    pub revoke: Option<Value>,
    pub lines: Vec<OutputBlock>,
    pub done: bool,
}

impl Protocol {
    pub fn new(provider: Provider, cwd: &Path, prompt: String, session: Option<&str>) -> Self {
        Self {
            provider,
            cwd: cwd.to_string_lossy().into_owned(),
            prompt,
            session: session.map(str::to_owned),
            thread: None,
            turn: None,
            items: HashMap::new(),
            phase: Phase::Initialize,
            cursor_text: String::new(),
        }
    }

    pub fn initialize(&self) -> Value {
        let client = json!({"name":"gitworkspace","title":"GitWorkspace","version":env!("CARGO_PKG_VERSION")});
        match self.provider {
            Provider::Claude => claude_control(INIT, json!({"subtype":"initialize"})),
            Provider::Codex => rpc(
                Provider::Codex,
                INIT,
                "initialize",
                json!({"clientInfo":client}),
            ),
            Provider::Cursor => rpc(
                Provider::Cursor,
                INIT,
                "initialize",
                json!({"protocolVersion":1,"clientInfo":client,"clientCapabilities":{}}),
            ),
        }
    }

    pub fn is_starting(&self) -> bool {
        self.phase != Phase::Prompt
    }

    pub fn receive(&mut self, value: &Value, observation: &mut Observation) -> Update {
        match self.provider {
            Provider::Claude => self.claude(value, observation),
            Provider::Codex | Provider::Cursor => self.rpc_event(value, observation),
        }
    }

    fn claude(&mut self, value: &Value, observation: &mut Observation) -> Update {
        let mut update = Update::default();
        match value["type"].as_str() {
            Some("control_response")
                if self.phase == Phase::Initialize && value["response"]["request_id"] == INIT =>
            {
                if value["response"]["subtype"] != "success" {
                    return protocol_error(
                        observation,
                        "Claude 승인 연결을 초기화하지 못했습니다.",
                    );
                }
                self.phase = Phase::Prompt;
                update.messages.push(json!({
                    "type":"user","session_id":self.session.as_deref().unwrap_or(""),"parent_tool_use_id":null,
                    "message":{"role":"user","content":[{"type":"text","text":self.prompt}]}
                }));
            }
            Some("control_request") if self.phase == Phase::Prompt => {
                update.approval = approval::claude_request(value);
                if update.approval.is_none() {
                    if let Some(id) = value["request_id"].as_str() {
                        update.messages.push(json!({"type":"control_response","response":{
                            "subtype":"error","request_id":id,"error":"Unsupported control request"
                        }}));
                    }
                    observation.approval_required = true;
                }
            }
            Some("control_cancel_request") => update.revoke = value.get("request_id").cloned(),
            Some("result") if self.phase == Phase::Prompt => {
                let blocked = observation.approval_required;
                update.lines = observation.event(Provider::Claude, value);
                observation.approval_required |= blocked;
                update.done = true;
            }
            _ => update.lines = observation.event(Provider::Claude, value),
        }
        update
    }

    fn rpc_event(&mut self, value: &Value, observation: &mut Observation) -> Update {
        if let Some(method) = value["method"].as_str() {
            return if self.provider == Provider::Codex {
                self.codex_notification(method, value, observation)
            } else {
                self.cursor_notification(method, value, observation)
            };
        }
        let mut update = Update::default();
        match (self.phase, value["id"].as_str()) {
            (Phase::Initialize, Some(INIT)) => {
                if !value["result"].is_object()
                    || (self.provider == Provider::Cursor
                        && value["result"]["protocolVersion"] != 1)
                {
                    return protocol_error(
                        observation,
                        "CLI 승인 프로토콜을 초기화하지 못했습니다.",
                    );
                }
                self.phase = Phase::Session;
                match self.provider {
                    Provider::Codex => {
                        update.messages.push(json!({"method":"initialized"}));
                        // Codex can treat an explicit cwd as a workspace trust decision.
                        let (method, params) = self.session.as_ref().map_or_else(
                            || ("thread/start", json!({})),
                            |id| ("thread/resume", json!({"threadId":id,"excludeTurns":true})),
                        );
                        update
                            .messages
                            .push(rpc(self.provider, SESSION, method, params));
                    }
                    Provider::Cursor => {
                        let (method, params) = self.session.as_ref().map_or_else(
                            || ("session/new", json!({"cwd":self.cwd,"mcpServers":[]})),
                            |id| {
                                (
                                    "session/load",
                                    json!({"cwd":self.cwd,"sessionId":id,"mcpServers":[]}),
                                )
                            },
                        );
                        update
                            .messages
                            .push(rpc(self.provider, SESSION, method, params));
                    }
                    Provider::Claude => unreachable!(),
                }
            }
            (Phase::Session, Some(SESSION)) => {
                if !value["result"].is_object() {
                    return protocol_result_error(
                        self.provider,
                        value,
                        observation,
                        "CLI 대화를 열 수 없습니다.",
                    );
                }
                if self.provider == Provider::Codex {
                    let actual = value["result"]["cwd"]
                        .as_str()
                        .or_else(|| value["result"]["thread"]["cwd"].as_str());
                    let same_root = actual
                        .and_then(|path| std::fs::canonicalize(path).ok())
                        .is_some_and(|cwd| cwd == Path::new(&self.cwd));
                    if !same_root {
                        return protocol_error(
                            observation,
                            "Codex가 응답한 작업 폴더가 등록된 Worktree와 일치하지 않습니다.",
                        );
                    }
                }
                let id = if self.provider == Provider::Codex {
                    value["result"]["thread"]["id"].as_str()
                } else {
                    value["result"]["sessionId"]
                        .as_str()
                        .or(self.session.as_deref())
                };
                let Some(id) = id.filter(|id| {
                    valid_id(id)
                        && self
                            .session
                            .as_deref()
                            .is_none_or(|expected| *id == expected)
                }) else {
                    return protocol_error(
                        observation,
                        "CLI가 반환한 세션 ID를 확인할 수 없습니다.",
                    );
                };
                self.thread = Some(id.into());
                observation.session_id = Some(id.into());
                self.phase = Phase::Prompt;
                let (method, params) = if self.provider == Provider::Codex {
                    (
                        "turn/start",
                        json!({"threadId":id,"input":[{"type":"text","text":self.prompt,"textElements":[]}]}),
                    )
                } else {
                    (
                        "session/prompt",
                        json!({"sessionId":id,"prompt":[{"type":"text","text":self.prompt}]}),
                    )
                };
                update
                    .messages
                    .push(rpc(self.provider, PROMPT, method, params));
            }
            (Phase::Prompt, Some(PROMPT)) => {
                if !value["result"].is_object() {
                    return protocol_result_error(
                        self.provider,
                        value,
                        observation,
                        "CLI에서 작업 요청을 처리하지 못했습니다.",
                    );
                }
                match self.provider {
                    Provider::Codex => {
                        if let Some(id) = value["result"]["turn"]["id"]
                            .as_str()
                            .filter(|id| valid_id(id))
                        {
                            self.turn.get_or_insert(id.into());
                        }
                    }
                    Provider::Cursor => {
                        self.flush_cursor(observation, &mut update.lines);
                        observation.complete = value["result"]["stopReason"] == "end_turn";
                        update.done = true;
                    }
                    Provider::Claude => unreachable!(),
                }
            }
            _ => {}
        }
        update
    }

    fn codex_notification(
        &mut self,
        method: &str,
        event: &Value,
        observation: &mut Observation,
    ) -> Update {
        let params = &event["params"];
        let matches_thread = params["threadId"]
            .as_str()
            .is_some_and(|id| Some(id) == self.thread.as_deref());
        let matches_turn = params["turnId"]
            .as_str()
            .is_none_or(|id| self.turn.as_deref().is_none_or(|turn| id == turn));
        let mut update = Update::default();
        if self.phase == Phase::Prompt && matches_thread && matches_turn {
            match method {
                "turn/started" => {
                    if let Some(id) = params["turn"]["id"].as_str().filter(|id| valid_id(id)) {
                        self.turn.get_or_insert(id.into());
                    }
                }
                "item/started" => self.remember(params["item"]["id"].as_str(), &params["item"]),
                "item/completed" => {
                    let item = &params["item"];
                    if let Some(id) = item["id"].as_str() {
                        self.items.remove(id);
                    }
                    let lines = match item["type"].as_str() {
                        Some("agentMessage") => json!({"type":"agent_message","text":item["text"]}),
                        Some("commandExecution") => {
                            json!({"type":"command_execution","command":item["command"],"exit_code":item["exitCode"]})
                        }
                        _ => Value::Null,
                    };
                    update.lines = observation.event(
                        Provider::Codex,
                        &json!({"type":"item.completed","item":lines}),
                    );
                }
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval"
                    if self
                        .turn
                        .as_deref()
                        .is_some_and(|turn| params["turnId"].as_str() == Some(turn)) =>
                {
                    let item = params["itemId"].as_str().and_then(|id| self.items.get(id));
                    update.approval = approval::codex_request(event, item);
                }
                "serverRequest/resolved" => update.revoke = params.get("requestId").cloned(),
                "error" if params["willRetry"] == false => {
                    update.lines = codex_failure(observation, &params["error"]);
                }
                "turn/completed"
                    if params["turn"]["id"]
                        .as_str()
                        .is_some_and(|id| self.turn.as_deref().is_none_or(|turn| turn == id)) =>
                {
                    let turn = &params["turn"];
                    if turn["status"] == "completed" {
                        observation.complete = true;
                    } else {
                        update.lines = codex_failure(observation, &turn["error"]);
                    }
                    update.done = true;
                }
                _ => {}
            }
        }
        if update.approval.is_none() && event.get("id").is_some() {
            update.messages.push(rpc_error(event, Provider::Codex));
            if matches_thread && matches_turn && self.phase == Phase::Prompt {
                observation.approval_required = true;
            }
        }
        update
    }

    fn cursor_notification(
        &mut self,
        method: &str,
        event: &Value,
        observation: &mut Observation,
    ) -> Update {
        let params = &event["params"];
        let matches_session = params["sessionId"]
            .as_str()
            .is_some_and(|id| Some(id) == self.thread.as_deref());
        let mut update = Update::default();
        if self.phase == Phase::Prompt && matches_session {
            match method {
                "session/update" => {
                    let event = &params["update"];
                    match event["sessionUpdate"].as_str() {
                        Some("agent_message_chunk") if event["content"]["type"] == "text" => {
                            if let Some(text) = event["content"]["text"].as_str() {
                                // Keep each response together through code fences and tables.
                                let remaining = OUTPUT_CHAR_LIMIT * 4 - self.cursor_text.len();
                                let end = text.floor_char_boundary(text.len().min(remaining));
                                self.cursor_text.push_str(&text[..end]);
                            }
                        }
                        Some("tool_call" | "tool_call_update") => {
                            self.flush_cursor(observation, &mut update.lines);
                            self.remember_cursor(event);
                        }
                        _ => {}
                    }
                }
                "session/request_permission" => {
                    let item = params["toolCall"]["toolCallId"]
                        .as_str()
                        .and_then(|id| self.items.get(id));
                    update.approval = approval::cursor_request(event, item);
                }
                _ => {}
            }
        }
        if update.approval.is_none() && event.get("id").is_some() {
            update.messages.push(rpc_error(event, Provider::Cursor));
            if matches_session && self.phase == Phase::Prompt {
                observation.approval_required = true;
            }
        }
        update
    }

    pub(super) fn flush_cursor(&mut self, observation: &mut Observation, lines: &mut Vec<OutputBlock>) {
        if !self.cursor_text.is_empty() {
            observation.append(OutputKind::Assistant, &self.cursor_text, lines);
            self.cursor_text.clear();
        }
    }

    fn remember_cursor(&mut self, value: &Value) {
        let Some(id) = value["toolCallId"].as_str().filter(|id| valid_id(id)) else {
            return;
        };
        let mut current = self
            .items
            .get(id)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for field in ["title", "kind", "rawInput", "locations", "content"] {
            if let Some(value) = value.get(field).filter(|value| !value.is_null()) {
                current.insert(field.into(), value.clone());
            }
        }
        self.remember(Some(id), &Value::Object(current));
    }

    fn remember(&mut self, id: Option<&str>, value: &Value) {
        if self.items.len() >= 64 {
            self.items.clear();
        }
        if let Some(id) = id.filter(|id| valid_id(id)) {
            self.items.insert(id.into(), value.clone());
        }
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
}

fn claude_control(id: &str, request: Value) -> Value {
    json!({"type":"control_request","request_id":id,"request":request})
}

fn rpc(provider: Provider, id: &str, method: &str, params: Value) -> Value {
    let mut message = json!({"id":id,"method":method,"params":params});
    if provider == Provider::Cursor {
        message["jsonrpc"] = json!("2.0");
    }
    message
}

fn rpc_error(event: &Value, provider: Provider) -> Value {
    let mut message =
        json!({"id":event["id"],"error":{"code":-32601,"message":"Unsupported client request"}});
    if provider == Provider::Cursor {
        message["jsonrpc"] = json!("2.0");
    }
    message
}

fn protocol_error(observation: &mut Observation, detail: &str) -> Update {
    let mut update = Update {
        done: true,
        ..Update::default()
    };
    observation.append(OutputKind::Status, detail, &mut update.lines);
    update
}

fn codex_failure(observation: &mut Observation, error: &Value) -> Vec<OutputBlock> {
    let reason = error["codexErrorInfo"].as_str();
    let message = if matches!(reason, Some("usageLimitExceeded" | "usageLimitReached")) {
        json!("usage_limit_reached")
    } else {
        error["message"].clone()
    };
    observation.event(
        Provider::Codex,
        &json!({"type":"turn.failed","error":{"message":message}}),
    )
}

fn protocol_result_error(
    provider: Provider,
    value: &Value,
    observation: &mut Observation,
    message: &str,
) -> Update {
    if let Some(detail) = value["error"]["message"].as_str() {
        observation.failed_stderr(provider, detail);
        if provider == Provider::Codex {
            codex_failure(observation, &value["error"]);
        }
    }
    protocol_error(observation, message)
}
