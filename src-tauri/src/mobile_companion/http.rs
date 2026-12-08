use super::{
    access::{Access, Browser, Caller, PairError, SESSION_COOKIE, SESSION_TTL},
    deliver,
    preview::Previews,
    push::{Message, Sender, Subscription},
    tasks::{
        self, AttachmentQuery, DeleteTaskRequest, OutputQuery, PromptRequest, ResponseRequest,
        StopTaskRequest,
    },
    terminal::{
        CloseRequest, InputRequest, MobileTerminals, OpenRequest, Place, PlaceSummary,
        ResizeRequest,
    },
};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    HeaderMap, Method, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header,
    server::conn::http1,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::hash_map::DefaultHasher,
    convert::Infallible,
    hash::{Hash, Hasher},
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Url};
use tokio::sync::watch;
use tokio::{net::TcpListener, task::JoinSet, time::timeout};

#[cfg(test)]
mod tests;

const INDEX: &str = include_str!("../../../src/features/mobile-companion/web/index.html");
const CSS: &str = include_str!("../../../src/features/mobile-companion/web/app.css");
const JS: &str = include_str!("../../../src/features/mobile-companion/web/app.js");
const CHAT: &str = include_str!("../../../src/features/mobile-companion/web/chat.js");
const TERMINAL: &str = include_str!("../../../src/features/mobile-companion/web/terminal.js");
const PUSH: &str = include_str!("../../../src/features/mobile-companion/web/push.js");
const PREVIEW: &str = include_str!("../../../src/features/mobile-companion/web/preview.js");
const GIT: &str = include_str!("../../../src/features/mobile-companion/web/git.js");
const RTC: &str = include_str!("../../../src/features/mobile-companion/web/rtc.js");
const WORKER: &str = include_str!("../../../src/features/mobile-companion/web/sw.js");
const XTERM_JS: &str = include_str!("../../../node_modules/@xterm/xterm/lib/xterm.js");
const XTERM_FIT: &str = include_str!("../../../node_modules/@xterm/addon-fit/lib/addon-fit.js");
const XTERM_CSS: &str = include_str!("../../../node_modules/@xterm/xterm/css/xterm.css");
const MANIFEST: &str =
    include_str!("../../../src/features/mobile-companion/web/manifest.webmanifest");
const ICON: &[u8] = include_bytes!("../../icons/icon.png");
const MAX_REQUEST_BYTES: usize = 20 * 1024;
// Attached images in base64 up to the Agent request limit, plus the prompt.
const MAX_PROMPT_BYTES: usize = 32 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 16;
const BODY_TIMEOUT: Duration = Duration::from_secs(5);
const PROMPT_BODY_TIMEOUT: Duration = Duration::from_secs(120);
const LONG_POLL: Duration = Duration::from_secs(12);
// xterm.js injects its own <style> elements for the terminal theme; scripts stay 'self' only.
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob:; connect-src 'self'; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

pub type WebResponse = Response<Full<Bytes>>;

pub trait RequestBody:
    hyper::body::Body<Data = Bytes, Error: Into<Box<dyn std::error::Error + Send + Sync>>> + Send + Unpin
{
}

impl<T> RequestBody for T where
    T: hyper::body::Body<Data = Bytes, Error: Into<Box<dyn std::error::Error + Send + Sync>>> + Send + Unpin
{
}
type WebResult<T> = Result<T, WebError>;

struct WebError {
    status: StatusCode,
    message: String,
}

impl WebError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn response(self) -> WebResponse {
        json_response(self.status, json!({"error": self.message}))
    }

    fn forbidden() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "Flowdeck에 등록한 비공개 HTTPS 주소로 접속하세요.",
        )
    }

    fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "Flowdeck에 표시한 코드로 기기를 연결하세요.",
        )
    }
}

pub trait Backend: Send + Sync + 'static {
    fn overview(&self) -> Result<Value, String>;
    fn output(&self, query: &OutputQuery) -> Result<Value, String>;
    fn chat_updates(&self) -> Option<watch::Receiver<u64>> {
        None
    }
    fn respond(&self, request: ResponseRequest) -> Result<(), String>;
    fn submit_prompt(&self, request: PromptRequest) -> Result<String, String>;
    /// Adds a repository listed from a shared folder and returns its project id.
    fn register_project<'a>(
        &'a self,
        _id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send + 'a>>
    {
        Box::pin(async { Err("저장소를 추가할 수 없습니다.".to_owned()) })
    }
    fn delete_task(&self, request: DeleteTaskRequest) -> Result<(), String>;
    fn stop_task(&self, request: StopTaskRequest) -> Result<(), String>;
    /// Opens a new worktree of the project for a task and returns its project id.
    fn isolate_project<'a>(
        &'a self,
        _id: &'a str,
        _prompt: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send + 'a>>
    {
        Box::pin(async { Err("새 Worktree를 만들 수 없습니다.".to_owned()) })
    }
    fn attachment(&self, _query: &AttachmentQuery) -> Result<(String, Vec<u8>), String> {
        Err("첨부 파일을 찾을 수 없습니다.".into())
    }
    fn models<'a>(
        &'a self,
        _provider: crate::context::AgentProvider,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + 'a>>
    {
        Box::pin(async { Err("모델 목록을 가져올 수 없습니다.".to_owned()) })
    }
    fn terminals(&self) -> Option<&MobileTerminals> {
        None
    }
    fn terminal_places(&self) -> Vec<PlaceSummary> {
        Vec::new()
    }
    fn terminal_place(&self, _id: &str) -> Result<Place, String> {
        Err(PLACE_MISSING.into())
    }
    /// The project a server's working folder belongs to, as the phone may show it.
    fn project_name(&self, _folder: &std::path::Path) -> Option<String> {
        None
    }
    fn git<'a>(
        &'a self,
        _request: super::git::Request,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(async { Err("Git을 사용할 수 없습니다.".to_owned()) })
    }
}

const PLACE_MISSING: &str = "터미널을 열 위치를 찾을 수 없습니다.";

impl Backend for AppHandle {
    fn overview(&self) -> Result<Value, String> {
        serializable(tasks::overview(self)?)
    }

    fn output(&self, query: &OutputQuery) -> Result<Value, String> {
        serializable(tasks::output(self, query)?)
    }

    fn chat_updates(&self) -> Option<watch::Receiver<u64>> {
        use tauri::Manager as _;
        Some(
            self.try_state::<crate::orchestration::Manager>()?
                .chat_updates(),
        )
    }

    fn respond(&self, request: ResponseRequest) -> Result<(), String> {
        tasks::respond(self, request)
    }

    fn register_project<'a>(
        &'a self,
        id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send + 'a>>
    {
        Box::pin(tasks::register_folder_project(self, id))
    }

    fn submit_prompt(&self, request: PromptRequest) -> Result<String, String> {
        tasks::submit_prompt(self, request)
    }

    fn delete_task(&self, request: DeleteTaskRequest) -> Result<(), String> {
        tasks::delete_task(self, request)
    }

    fn stop_task(&self, request: StopTaskRequest) -> Result<(), String> {
        tasks::stop_task(self, request)
    }

    fn attachment(&self, query: &AttachmentQuery) -> Result<(String, Vec<u8>), String> {
        tasks::attachment(self, query)
    }

    fn isolate_project<'a>(
        &'a self,
        id: &'a str,
        prompt: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send + 'a>>
    {
        Box::pin(crate::commands::failover::isolated_project(self, id, prompt))
    }

    fn models<'a>(
        &'a self,
        provider: crate::context::AgentProvider,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + 'a>>
    {
        Box::pin(async move { serializable(tasks::models(self, provider).await?) })
    }

    fn terminals(&self) -> Option<&MobileTerminals> {
        use tauri::Manager as _;
        self.try_state::<MobileTerminals>()
            .map(|state| state.inner())
    }

    fn terminal_places(&self) -> Vec<PlaceSummary> {
        tasks::terminal_places(self)
            .into_iter()
            .map(|place| PlaceSummary {
                id: place.id,
                name: place.name,
            })
            .collect()
    }

    fn project_name(&self, folder: &std::path::Path) -> Option<String> {
        tasks::project_name(self, folder)
    }

    fn git<'a>(
        &'a self,
        request: super::git::Request,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(super::git::handle(self, request))
    }

    fn terminal_place(&self, id: &str) -> Result<Place, String> {
        tasks::terminal_places(self)
            .into_iter()
            .find(|place| place.id == id)
            .ok_or_else(|| PLACE_MISSING.into())
    }
}

fn serializable(data: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(data).map_err(|_| "Agent 정보를 표시할 수 없습니다.".to_owned())
}

pub async fn serve(
    listener: TcpListener,
    access: Arc<Mutex<Access>>,
    push: Option<Arc<Sender>>,
    previews: Option<Arc<Previews>>,
    backend: impl Backend,
) {
    let backend = Arc::new(backend);
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = connections.join_next(), if !connections.is_empty() => {},
            incoming = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                let Ok((socket, peer)) = incoming else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                if !peer.ip().is_loopback() { continue; }
                let access = access.clone();
                let push = push.clone();
                let previews = previews.clone();
                let backend = backend.clone();
                connections.spawn(async move {
                    let service = hyper::service::service_fn(move |request| {
                        let access = access.clone();
                        let push = push.clone();
                        let previews = previews.clone();
                        let backend = backend.clone();
                        async move {
                            let response = route(request, access, push.as_deref(), previews.as_ref(), &*backend).await.unwrap_or_else(WebError::response);
                            Ok::<_, Infallible>(response)
                        }
                    });
                    let _ = http1::Builder::new().timer(TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(7)).max_buf_size(16 * 1024).keep_alive(false)
                        .serve_connection(TokioIo::new(socket), service).await;
                });
            }
        }
    }
}

async fn route(
    request: Request<Incoming>,
    access: Arc<Mutex<Access>>,
    push: Option<&Sender>,
    previews: Option<&Arc<Previews>>,
    backend: &impl Backend,
) -> WebResult<WebResponse> {
    let (parts, body) = request.into_parts();
    let browser = access
        .lock()
        .unwrap()
        .browser(&parts.headers)
        .ok_or_else(WebError::forbidden)?;
    let path = parts.uri.path();
    if !path.starts_with("/api/") {
        return if parts.method == Method::GET {
            asset(path, &browser)
        } else {
            Err(method_not_allowed())
        };
    }
    if parts.method != Method::GET && parts.method != Method::POST {
        return Err(method_not_allowed());
    }
    if !browser.accepts_api(&parts.headers, parts.method == Method::POST) {
        return Err(WebError::forbidden());
    }

    if parts.method == Method::POST && path == "/api/pair" {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct PairRequest {
            code: String,
        }
        let input: PairRequest = read_json(&parts.headers, body).await?;
        let token = {
            let mut state = access.lock().unwrap();
            if state.browser(&parts.headers).as_ref() != Some(&browser) {
                return Err(WebError::forbidden());
            }
            state
                .pair(&browser, &input.code)
                .map_err(|error| match error {
                    PairError::Expired => {
                        WebError::new(StatusCode::CONFLICT, "PC에서 새 연결 코드를 발급하세요.")
                    }
                    PairError::Invalid => {
                        WebError::new(StatusCode::BAD_REQUEST, "연결 코드를 확인하세요.")
                    }
                    PairError::RateLimited => WebError::new(
                        StatusCode::TOO_MANY_REQUESTS,
                        "입력 횟수를 초과했습니다. PC에서 새 코드를 발급하세요.",
                    ),
                })?
        };
        return Ok(with_cookie(
            json_response(StatusCode::OK, json!({"paired": true})),
            &browser,
            &token,
        ));
    }

    let token = token(&parts.headers).ok_or_else(WebError::unauthorized)?;
    let caller = Caller::Web { browser: browser.clone(), token: token.to_owned() };
    let response = api(&parts, body, &access, &caller, push, previews, backend).await?;
    if path == "/api/disconnect" {
        return Ok(with_cookie(response, &browser, ""));
    }
    Ok(response)
}

/// Answers one `/api` request from a phone that is already signed in, over HTTP or WebRTC.
#[allow(clippy::too_many_arguments)]
pub async fn call(
    method: Method,
    target: &str,
    body: Option<Value>,
    access: &Mutex<Access>,
    caller: &Caller,
    push: Option<&Sender>,
    previews: Option<&Arc<Previews>>,
    backend: &(impl Backend + ?Sized),
) -> WebResponse {
    let request = Request::builder()
        .method(method)
        .uri(target)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(body.map(|body| body.to_string()).unwrap_or_default())));
    let Ok(request) = request else {
        return WebError::new(StatusCode::BAD_REQUEST, "요청 내용을 확인하세요.").response();
    };
    let (parts, body) = request.into_parts();
    if !parts.uri.path().starts_with("/api/") || parts.uri.path() == "/api/pair" {
        return not_found().response();
    }
    if !access.lock().unwrap().allows(caller) {
        return WebError::unauthorized().response();
    }
    api(&parts, body, access, caller, push, previews, backend)
        .await
        .unwrap_or_else(WebError::response)
}

async fn api(
    parts: &hyper::http::request::Parts,
    body: impl RequestBody,
    access: &Mutex<Access>,
    caller: &Caller,
    push: Option<&Sender>,
    previews: Option<&Arc<Previews>>,
    backend: &(impl Backend + ?Sized),
) -> WebResult<WebResponse> {
    let path = parts.uri.path();
    if !access.lock().unwrap().allows(caller) {
        return Err(WebError::unauthorized());
    }
    if path == "/api/terminal" || path.starts_with("/api/terminal/") {
        return terminal_route(parts, body, access, caller, backend).await;
    }
    if path == "/api/push" || path.starts_with("/api/push/") {
        return push_route(parts, body, access, caller, push).await;
    }
    if path == "/api/previews" || path.starts_with("/api/previews/") {
        return preview_route(parts, body, access, caller, previews, backend).await;
    }
    match (&parts.method, path) {
        (&Method::GET, "/api/overview") => Ok(json_response(
            StatusCode::OK,
            backend.overview().map_err(agent_error)?,
        )),
        (&Method::GET, "/api/output") => {
            let (query, cursor) = output_query(parts.uri.query())?;
            let mut updates = cursor.since.as_ref().and_then(|_| backend.chat_updates());
            let deadline = tokio::time::Instant::now() + LONG_POLL;
            loop {
                if !access.lock().unwrap().allows(caller) {
                    return Err(WebError::unauthorized());
                }
                let mut data = backend.output(&query).map_err(agent_error)?;
                let revision = output_revision(&data);
                if cursor.since.as_deref() != Some(revision.as_str()) {
                    let history = output_revision(&data["entries"]);
                    if cursor.history.as_deref() == Some(history.as_str())
                        && let Some(fields) = data.as_object_mut()
                    {
                        fields.remove("entries");
                    }
                    data["history"] = json!(history);
                    data["revision"] = json!(revision);
                    return Ok(json_response(StatusCode::OK, data));
                }
                let changed = if let Some(updates) = &mut updates {
                    tokio::time::timeout_at(deadline, updates.changed())
                        .await
                        .is_ok_and(|update| update.is_ok())
                } else {
                    false
                };
                if !changed {
                    if !access.lock().unwrap().allows(caller) {
                        return Err(WebError::unauthorized());
                    }
                    return Ok(json_response(
                        StatusCode::OK,
                        json!({ "revision": revision }),
                    ));
                }
            }
        }
        (&Method::GET, "/api/attachment") => {
            let mut url = Url::parse("http://127.0.0.1/").expect("localhost URL");
            url.set_query(parts.uri.query());
            let field = |name: &str| {
                url.query_pairs()
                    .find(|(key, value)| key == name && !value.is_empty() && value.len() <= 128)
                    .map(|(_, value)| value.into_owned())
            };
            let query = (|| {
                Some(AttachmentQuery {
                    repository_id: field("repositoryId")?,
                    task_id: field("taskId")?,
                    id: field("id")?,
                })
            })()
            .ok_or_else(|| WebError::new(StatusCode::BAD_REQUEST, "첨부 파일을 확인하세요."))?;
            let (mime, bytes) = backend
                .attachment(&query)
                .map_err(|message| WebError::new(StatusCode::NOT_FOUND, message))?;
            let content_type = match mime.as_str() {
                "image/png" => "image/png",
                "image/jpeg" => "image/jpeg",
                "image/webp" => "image/webp",
                _ => return Err(not_found()),
            };
            let mut image = response(StatusCode::OK, content_type, Bytes::from(bytes));
            // Uploads never change under their id.
            image.headers_mut().insert(
                header::CACHE_CONTROL,
                header::HeaderValue::from_static("private, max-age=86400, immutable"),
            );
            Ok(image)
        }
        (&Method::GET, "/api/models") => {
            let mut url = Url::parse("http://127.0.0.1/").expect("localhost URL");
            url.set_query(parts.uri.query());
            let provider = url
                .query_pairs()
                .find(|(key, _)| key == "provider")
                .and_then(|(_, value)| serde_json::from_value(json!(value)).ok())
                .ok_or_else(|| WebError::new(StatusCode::BAD_REQUEST, "Agent를 확인하세요."))?;
            let models = backend.models(provider).await.map_err(agent_error)?;
            if !access.lock().unwrap().allows(caller) {
                return Err(WebError::unauthorized());
            }
            Ok(json_response(StatusCode::OK, json!({ "models": models })))
        }
        (&Method::POST, "/api/respond") => {
            let input: ResponseRequest = read_json(&parts.headers, body).await?;
            let state = access.lock().unwrap();
            if !state.allows(caller) {
                return Err(WebError::unauthorized());
            }
            backend.respond(input).map_err(agent_error)?;
            Ok(json_response(StatusCode::OK, json!({"ok": true})))
        }
        (&Method::POST, "/api/prompt") => {
            let mut input =
                read_json_within(&parts.headers, body, MAX_PROMPT_BYTES, PROMPT_BODY_TIMEOUT).await?;
            if let PromptRequest::New { repository_id, .. } = &mut input
                && tasks::is_folder_project(repository_id)
            {
                if !access.lock().unwrap().allows(caller) {
                    return Err(WebError::unauthorized());
                }
                *repository_id = backend.register_project(repository_id).await.map_err(agent_error)?;
            }
            if let PromptRequest::New { repository_id, prompt, isolate: true, .. } = &mut input {
                if !access.lock().unwrap().allows(caller) {
                    return Err(WebError::unauthorized());
                }
                *repository_id = backend.isolate_project(repository_id, prompt).await.map_err(agent_error)?;
            }
            let repository_id = match &input {
                PromptRequest::New { repository_id, .. }
                | PromptRequest::Followup { repository_id, .. }
                | PromptRequest::Resume { repository_id, .. } => repository_id.clone(),
            };
            let state = access.lock().unwrap();
            if !state.allows(caller) {
                return Err(WebError::unauthorized());
            }
            let task_id = backend.submit_prompt(input).map_err(agent_error)?;
            Ok(json_response(
                StatusCode::OK,
                json!({"taskId": task_id, "repositoryId": repository_id}),
            ))
        }
        (&Method::POST, "/api/task/delete") => {
            let input: DeleteTaskRequest = read_json(&parts.headers, body).await?;
            let state = access.lock().unwrap();
            if !state.allows(caller) {
                return Err(WebError::unauthorized());
            }
            if !input.confirmed {
                return Err(WebError::new(
                    StatusCode::BAD_REQUEST,
                    "작업 기록 삭제를 확인하세요.",
                ));
            }
            backend.delete_task(input).map_err(agent_error)?;
            Ok(json_response(StatusCode::OK, json!({"ok": true})))
        }
        (&Method::POST, "/api/git") => {
            let input: super::git::Request = read_json(&parts.headers, body).await?;
            if !access.lock().unwrap().allows(caller) {
                return Err(WebError::unauthorized());
            }
            let data = backend.git(input).await.map_err(agent_error)?;
            Ok(json_response(StatusCode::OK, data))
        }
        (&Method::POST, "/api/task/stop") => {
            let input: StopTaskRequest = read_json(&parts.headers, body).await?;
            let state = access.lock().unwrap();
            if !state.allows(caller) {
                return Err(WebError::unauthorized());
            }
            backend.stop_task(input).map_err(agent_error)?;
            Ok(json_response(StatusCode::OK, json!({"ok": true})))
        }
        (&Method::POST, "/api/disconnect") => {
            let input: Value = read_json(&parts.headers, body).await?;
            if input.as_object().is_none_or(|fields| !fields.is_empty()) {
                return Err(WebError::new(
                    StatusCode::BAD_REQUEST,
                    "연결 해제 요청을 확인하세요.",
                ));
            }
            let mut state = access.lock().unwrap();
            if !state.allows(caller) {
                return Err(WebError::unauthorized());
            }
            let outcome = state.disconnect(caller);
            drop(state);
            if let Some(terminals) = backend.terminals() {
                terminals.close_all();
            }
            outcome.map_err(|message| WebError::new(StatusCode::INTERNAL_SERVER_ERROR, message))?;
            Ok(json_response(StatusCode::OK, json!({"ok": true})))
        }
        _ => Err(WebError::new(
            StatusCode::NOT_FOUND,
            "요청한 페이지를 찾을 수 없습니다.",
        )),
    }
}

fn allowed<'a>(
    access: &'a Mutex<Access>,
    caller: &Caller,
) -> WebResult<std::sync::MutexGuard<'a, Access>> {
    let state = access.lock().unwrap();
    if !state.allows(caller) {
        return Err(WebError::unauthorized());
    }
    Ok(state)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewRequest {
    port: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StopServerRequest {
    port: u16,
    confirmed: bool,
}

async fn preview_route(
    parts: &hyper::http::request::Parts,
    body: impl RequestBody,
    access: &Mutex<Access>,
    caller: &Caller,
    previews: Option<&Arc<Previews>>,
    backend: &(impl Backend + ?Sized),
) -> WebResult<WebResponse> {
    let previews = previews.filter(|previews| previews.serves(caller));
    let blocked = || WebError::new(StatusCode::FORBIDDEN, "Mac의 Flowdeck 모바일 연결 창에서 휴대폰 미리보기를 허용하세요.");
    let unavailable = || WebError::new(StatusCode::CONFLICT, "이 연결에서는 미리보기를 사용할 수 없습니다.");
    match (&parts.method, parts.uri.path()) {
        (&Method::GET, "/api/previews") => {
            let allowed = allowed(access, caller)?.preview();
            let servers = match previews.filter(|_| allowed) {
                Some(previews) => previews.list(|folder| backend.project_name(folder?)).await,
                None => Vec::new(),
            };
            Ok(json_response(
                StatusCode::OK,
                json!({"available": previews.is_some(), "allowed": allowed, "servers": servers}),
            ))
        }
        (&Method::POST, "/api/previews/open") => {
            let input: PreviewRequest = read_json(&parts.headers, body).await?;
            let previews = previews.ok_or_else(unavailable)?;
            if !allowed(access, caller)?.preview() {
                return Err(blocked());
            }
            let name = previews
                .list(|folder| backend.project_name(folder?))
                .await
                .into_iter()
                .find(|server| server.port == input.port)
                .map_or_else(|| format!("localhost:{}", input.port), |server| server.name);
            let opened = previews.open(input.port, name).await.map_err(agent_error)?;
            Ok(json_response(StatusCode::OK, serializable(opened).map_err(agent_error)?))
        }
        (&Method::POST, "/api/previews/stop") => {
            let input: StopServerRequest = read_json(&parts.headers, body).await?;
            let previews = previews.ok_or_else(unavailable)?;
            if !allowed(access, caller)?.preview() {
                return Err(blocked());
            }
            if !input.confirmed {
                return Err(WebError::new(StatusCode::BAD_REQUEST, "서버 종료를 확인하세요."));
            }
            let stopped = previews.stop(input.port).await.map_err(agent_error)?;
            Ok(json_response(StatusCode::OK, json!({"stopped": stopped})))
        }
        (&Method::POST, "/api/previews/close") => {
            let input: PreviewRequest = read_json(&parts.headers, body).await?;
            drop(allowed(access, caller)?);
            previews.ok_or_else(unavailable)?.close(input.port);
            Ok(json_response(StatusCode::OK, json!({"ok": true})))
        }
        _ => Err(method_not_allowed()),
    }
}

async fn push_route(
    parts: &hyper::http::request::Parts,
    body: impl RequestBody,
    access: &Mutex<Access>,
    caller: &Caller,
    push: Option<&Sender>,
) -> WebResult<WebResponse> {
    // Browsers only offer push on the HTTPS address, never on the local preview.
    let push = push.filter(|_| caller.secure());
    let unavailable = || {
        WebError::new(
            StatusCode::CONFLICT,
            "이 연결에서는 휴대폰 알림을 사용할 수 없습니다.",
        )
    };
    match (&parts.method, parts.uri.path()) {
        (&Method::GET, "/api/push") => {
            let state = allowed(access, caller)?;
            Ok(json_response(
                StatusCode::OK,
                json!({
                    "available": push.is_some(),
                    "publicKey": push.map(Sender::public_key),
                    "endpoint": state.push_for(caller).map(|subscription| &subscription.endpoint),
                }),
            ))
        }
        (&Method::POST, "/api/push/subscribe") => {
            let input: Subscription = read_json(&parts.headers, body).await?;
            push.ok_or_else(unavailable)?;
            let subscription = input
                .validate()
                .map_err(|message| WebError::new(StatusCode::BAD_REQUEST, message))?;
            allowed(access, caller)?.set_push_for(caller, Some(subscription));
            Ok(json_response(StatusCode::OK, json!({"ok": true})))
        }
        (&Method::POST, "/api/push/unsubscribe") => {
            empty_request(&parts.headers, body).await?;
            allowed(access, caller)?.set_push_for(caller, None);
            Ok(json_response(StatusCode::OK, json!({"ok": true})))
        }
        (&Method::POST, "/api/push/test") => {
            empty_request(&parts.headers, body).await?;
            let sender = push.ok_or_else(unavailable)?;
            let (subscription, subject) = {
                let state = allowed(access, caller)?;
                let subscription = state.push_for(caller).cloned().ok_or_else(|| {
                    WebError::new(StatusCode::CONFLICT, "먼저 휴대폰 알림을 켜세요.")
                })?;
                (subscription, state.push_subject().ok_or_else(unavailable)?.to_owned())
            };
            let message = Message {
                title: "Flowdeck 알림 테스트",
                body: "이 알림이 보이면 휴대폰 알림이 정상적으로 동작합니다.",
            };
            deliver(sender, access, &subscription, &message, &subject)
                .await
                .map_err(|message| WebError::new(StatusCode::BAD_GATEWAY, message))?;
            Ok(json_response(StatusCode::OK, json!({"ok": true})))
        }
        _ => Err(WebError::new(
            StatusCode::NOT_FOUND,
            "요청한 페이지를 찾을 수 없습니다.",
        )),
    }
}

async fn empty_request(headers: &HeaderMap, body: impl RequestBody) -> WebResult<()> {
    let input: Value = read_json(headers, body).await?;
    if input.as_object().is_none_or(|fields| !fields.is_empty()) {
        return Err(WebError::new(StatusCode::BAD_REQUEST, "요청 내용을 확인하세요."));
    }
    Ok(())
}

fn terminal_forbidden() -> WebError {
    WebError::new(
        StatusCode::FORBIDDEN,
        "PC의 모바일 연결 창에서 휴대폰 터미널 사용을 허용하세요.",
    )
}

// Returns the terminal epoch only while the phone is still paired and allowed.
fn terminal_epoch(access: &Mutex<Access>, caller: &Caller) -> WebResult<u64> {
    let state = access.lock().unwrap();
    if !state.allows(caller) {
        return Err(WebError::unauthorized());
    }
    state.terminal_epoch().ok_or_else(terminal_forbidden)
}

async fn terminal_route(
    parts: &hyper::http::request::Parts,
    body: impl RequestBody,
    access: &Mutex<Access>,
    caller: &Caller,
    backend: &(impl Backend + ?Sized),
) -> WebResult<WebResponse> {
    let path = parts.uri.path();
    if parts.method == Method::GET && path == "/api/terminal" {
        let epoch = {
            let state = access.lock().unwrap();
            if !state.allows(caller) {
                return Err(WebError::unauthorized());
            }
            state.terminal_epoch()
        };
        let Some(epoch) = epoch else {
            return Ok(json_response(StatusCode::OK, json!({"allowed": false})));
        };
        let terminals = backend.terminals().ok_or_else(terminal_forbidden)?;
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "allowed": true,
                "places": backend.terminal_places(),
                "sessions": terminals.list(epoch),
                "limit": super::terminal::MAX_SESSIONS,
            }),
        ));
    }
    if parts.method == Method::GET && path == "/api/terminal/output" {
        let (id, offset) = terminal_query(parts.uri.query())?;
        let deadline = tokio::time::Instant::now() + LONG_POLL;
        loop {
            let epoch = terminal_epoch(access, caller)?;
            let terminals = backend.terminals().ok_or_else(terminal_forbidden)?;
            let (chunk, mut updates) = terminals.read(epoch, &id, offset).map_err(agent_error)?;
            if !chunk.is_empty() {
                return Ok(json_response(StatusCode::OK, json!(chunk)));
            }
            // Wake at least every second so a revoked phone loses the stream promptly.
            let slice = deadline.min(tokio::time::Instant::now() + Duration::from_secs(1));
            let woke = tokio::time::timeout_at(slice, updates.changed()).await;
            if matches!(woke, Ok(Err(_))) || (woke.is_err() && slice == deadline) {
                terminal_epoch(access, caller)?;
                return Ok(json_response(StatusCode::OK, json!(chunk)));
            }
        }
    }
    if parts.method != Method::POST {
        return Err(not_found());
    }
    macro_rules! act {
        ($request:ty, |$terminals:ident, $epoch:ident, $input:ident| $action:expr) => {{
            let $input: $request = read_json(&parts.headers, body).await?;
            let $epoch = terminal_epoch(access, caller)?;
            let $terminals = backend.terminals().ok_or_else(terminal_forbidden)?;
            $action.map_err(agent_error)
        }};
    }
    let result = match path {
        "/api/terminal/open" => act!(OpenRequest, |terminals, epoch, input| {
            if input.place.len() > 128 {
                return Err(WebError::new(StatusCode::BAD_REQUEST, PLACE_MISSING));
            }
            backend
                .terminal_place(&input.place)
                .and_then(|place| terminals.open(epoch, place, input.cols, input.rows))
                .map(|session| json!(session))
        }),
        "/api/terminal/input" => act!(InputRequest, |terminals, epoch, input| terminals
            .write(epoch, &input)
            .map(|()| json!({"ok": true}))),
        "/api/terminal/resize" => act!(ResizeRequest, |terminals, epoch, input| terminals
            .resize(epoch, &input)
            .map(|()| json!({"ok": true}))),
        "/api/terminal/close" => act!(CloseRequest, |terminals, epoch, input| terminals
            .close(epoch, &input)
            .map(|()| json!({"ok": true}))),
        _ => return Err(not_found()),
    }?;
    Ok(json_response(StatusCode::OK, result))
}

fn terminal_query(raw: Option<&str>) -> WebResult<(String, u64)> {
    let bad = || WebError::new(StatusCode::BAD_REQUEST, "터미널을 선택하세요.");
    let mut url = Url::parse("http://127.0.0.1/").expect("localhost URL");
    url.set_query(raw);
    let (mut id, mut offset) = (None, None);
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "id" if id.is_none()
                && !value.is_empty()
                && value.len() <= 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') =>
            {
                id = Some(value.into_owned())
            }
            "offset" if offset.is_none() => offset = Some(value.parse().map_err(|_| bad())?),
            _ => return Err(bad()),
        }
    }
    Ok((id.ok_or_else(bad)?, offset.ok_or_else(bad)?))
}

fn not_found() -> WebError {
    WebError::new(StatusCode::NOT_FOUND, "요청한 페이지를 찾을 수 없습니다.")
}

async fn read_json<T: DeserializeOwned>(headers: &HeaderMap, body: impl RequestBody) -> WebResult<T> {
    read_json_within(headers, body, MAX_REQUEST_BYTES, BODY_TIMEOUT).await
}

async fn read_json_within<T: DeserializeOwned>(
    headers: &HeaderMap,
    body: impl RequestBody,
    limit: usize,
    wait: Duration,
) -> WebResult<T> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    if !content_type.is_some_and(|value| {
        value
            .split(';')
            .next()
            .is_some_and(|kind| kind.trim() == "application/json")
    }) {
        return Err(WebError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "JSON 요청이 필요합니다.",
        ));
    }
    let bytes = timeout(wait, Limited::new(body, limit).collect())
    .await
    .map_err(|_| WebError::new(StatusCode::REQUEST_TIMEOUT, "요청 시간이 초과되었습니다."))?
    .map_err(|_| {
        WebError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "요청이 너무 크거나 읽을 수 없습니다.",
        )
    })?
    .to_bytes();
    serde_json::from_slice(&bytes)
        .map_err(|_| WebError::new(StatusCode::BAD_REQUEST, "요청 내용을 확인하세요."))
}

#[derive(Default)]
struct OutputCursor {
    since: Option<String>,
    history: Option<String>,
}

fn output_revision(value: &Value) -> String {
    let mut hash = DefaultHasher::new();
    value.to_string().hash(&mut hash);
    format!("{:016x}", hash.finish())
}

fn output_query(raw: Option<&str>) -> WebResult<(OutputQuery, OutputCursor)> {
    let bad_query = || {
        WebError::new(
            StatusCode::BAD_REQUEST,
            "프로젝트와 Agent 작업을 선택하세요.",
        )
    };
    let mut url = Url::parse("http://127.0.0.1/").expect("localhost URL");
    url.set_query(raw);
    let (mut repo, mut task) = (None, None);
    let mut cursor = OutputCursor::default();
    for (key, value) in url.query_pairs() {
        if value.is_empty() || value.len() > 128 {
            return Err(bad_query());
        }
        let revision = value.len() == 16 && value.bytes().all(|byte| byte.is_ascii_hexdigit());
        match key.as_ref() {
            "repositoryId" if repo.is_none() => repo = Some(value.into_owned()),
            "taskId" if task.is_none() => task = Some(value.into_owned()),
            "since" if cursor.since.is_none() && revision => {
                cursor.since = Some(value.into_owned())
            }
            "history" if cursor.history.is_none() && revision => {
                cursor.history = Some(value.into_owned())
            }
            _ => return Err(bad_query()),
        }
    }
    Ok((
        OutputQuery {
            repository_id: repo.ok_or_else(bad_query)?,
            task_id: task.ok_or_else(bad_query)?,
        },
        cursor,
    ))
}

fn asset(path: &str, browser: &Browser) -> WebResult<WebResponse> {
    let (content_type, data) = match path {
        "/" => (
            "text/html; charset=utf-8",
            Bytes::from_static(INDEX.as_bytes()),
        ),
        "/app.css" => (
            "text/css; charset=utf-8",
            Bytes::from_static(CSS.as_bytes()),
        ),
        "/app.js" => (
            "text/javascript; charset=utf-8",
            Bytes::from_static(JS.as_bytes()),
        ),
        "/chat.js" => (
            "text/javascript; charset=utf-8",
            Bytes::from_static(CHAT.as_bytes()),
        ),
        "/terminal.js" => (
            "text/javascript; charset=utf-8",
            Bytes::from_static(TERMINAL.as_bytes()),
        ),
        "/push.js" => (
            "text/javascript; charset=utf-8",
            Bytes::from_static(PUSH.as_bytes()),
        ),
        "/preview.js" => (
            "text/javascript; charset=utf-8",
            Bytes::from_static(PREVIEW.as_bytes()),
        ),
        "/git.js" => (
            "text/javascript; charset=utf-8",
            Bytes::from_static(GIT.as_bytes()),
        ),
        "/rtc.js" => (
            "text/javascript; charset=utf-8",
            Bytes::from_static(RTC.as_bytes()),
        ),
        "/sw.js" => (
            "text/javascript; charset=utf-8",
            Bytes::from_static(WORKER.as_bytes()),
        ),
        "/xterm.js" => (
            "text/javascript; charset=utf-8",
            Bytes::from_static(XTERM_JS.as_bytes()),
        ),
        "/xterm-fit.js" => (
            "text/javascript; charset=utf-8",
            Bytes::from_static(XTERM_FIT.as_bytes()),
        ),
        "/xterm.css" => (
            "text/css; charset=utf-8",
            Bytes::from_static(XTERM_CSS.as_bytes()),
        ),
        "/manifest.webmanifest" => (
            "application/manifest+json; charset=utf-8",
            Bytes::from_static(MANIFEST.as_bytes()),
        ),
        "/icon.png" => ("image/png", Bytes::from_static(ICON)),
        _ => {
            return Err(WebError::new(
                StatusCode::NOT_FOUND,
                "요청한 페이지를 찾을 수 없습니다.",
            ));
        }
    };
    let csp = match browser.preview_frames() {
        Some(frames) if path == "/" => format!("{CSP}; frame-src {frames}"),
        _ => CSP.to_owned(),
    };
    Ok(response_with_policy(StatusCode::OK, content_type, data, &csp))
}

fn token(headers: &HeaderMap) -> Option<&str> {
    let mut tokens = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|line| line.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter_map(|(key, value)| (key == SESSION_COOKIE).then_some(value));
    let token = tokens.next()?;
    (token.len() == 32 && tokens.next().is_none()).then_some(token)
}

fn with_cookie(mut response: WebResponse, browser: &Browser, token: &str) -> WebResponse {
    let seconds = if token.is_empty() {
        0
    } else {
        SESSION_TTL.as_secs()
    };
    let security = if browser.secure() { "; Secure" } else { "" };
    let cookie = format!(
        "{SESSION_COOKIE}={token}; Path=/api; Max-Age={seconds}; HttpOnly; SameSite=Strict{security}"
    );
    response.headers_mut().insert(
        header::SET_COOKIE,
        cookie.parse().expect("valid session cookie"),
    );
    response
}

fn method_not_allowed() -> WebError {
    WebError::new(StatusCode::METHOD_NOT_ALLOWED, "지원하지 않는 요청입니다.")
}
fn agent_error(message: String) -> WebError {
    WebError::new(StatusCode::CONFLICT, message)
}

fn json_response(status: StatusCode, payload: Value) -> WebResponse {
    response(
        status,
        "application/json; charset=utf-8",
        Bytes::from(payload.to_string()),
    )
}

fn response(status: StatusCode, content_type: &'static str, data: Bytes) -> WebResponse {
    response_with_policy(status, content_type, data, CSP)
}

fn response_with_policy(status: StatusCode, content_type: &'static str, data: Bytes, csp: &str) -> WebResponse {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONTENT_SECURITY_POLICY, csp)
        .header("cross-origin-resource-policy", "same-origin")
        .header("referrer-policy", "no-referrer")
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "DENY")
        .body(Full::new(data))
        .expect("valid mobile response")
}
