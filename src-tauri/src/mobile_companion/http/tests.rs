use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    task::JoinHandle,
};

#[derive(Clone)]
struct Fixture(Arc<AtomicUsize>, watch::Sender<u64>, Arc<MobileTerminals>);

impl Default for Fixture {
    fn default() -> Self {
        Self(
            Arc::default(),
            watch::channel(0).0,
            Arc::new(MobileTerminals::with_program(
                crate::terminal::CommandConfiguration {
                    command: "/bin/sh".into(),
                    args: vec!["-i".into()],
                },
            )),
        )
    }
}

impl Backend for Fixture {
    fn overview(&self) -> Result<Value, String> {
        Ok(json!({"tasks": [{"id": "task", "title": "Mobile smoke test"}], "requests": []}))
    }

    fn output(&self, query: &OutputQuery) -> Result<Value, String> {
        assert_eq!(query.repository_id, "repo 한글");
        assert_eq!(query.task_id, "task");
        let mut output = json!({"entries": [{"kind": "assistant", "text": "모바일 테스트"}]});
        if *self.1.borrow() != 0 {
            output["preview"] = json!("도착한 응답");
        }
        Ok(output)
    }

    fn chat_updates(&self) -> Option<watch::Receiver<u64>> {
        Some(self.1.subscribe())
    }

    fn respond(&self, _request: ResponseRequest) -> Result<(), String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn isolate_project<'a>(
        &'a self,
        id: &'a str,
        prompt: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send + 'a>>
    {
        Box::pin(async move {
            assert_eq!((id, prompt), ("repo", "테스트 실행"));
            Ok("repo-worktree".to_owned())
        })
    }

    fn attachment(&self, query: &AttachmentQuery) -> Result<(String, Vec<u8>), String> {
        assert_eq!((query.repository_id.as_str(), query.task_id.as_str()), ("repo", "task"));
        match query.id.as_str() {
            "photo" => Ok(("image/png".into(), b"fixture-image".to_vec())),
            _ => Err("첨부 파일을 찾을 수 없습니다.".into()),
        }
    }

    fn models<'a>(
        &'a self,
        provider: crate::context::AgentProvider,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + 'a>>
    {
        Box::pin(async move {
            assert_eq!(provider, crate::context::AgentProvider::Codex);
            Ok(json!([{"id":"gpt-6.2-sol","label":"GPT-6.2-Sol"}]))
        })
    }

    fn register_project<'a>(
        &'a self,
        id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send + 'a>>
    {
        Box::pin(async move {
            match id {
                "folder-0123" => Ok("repo".to_owned()),
                _ => Err("저장소를 찾을 수 없습니다.".to_owned()),
            }
        })
    }

    fn submit_prompt(&self, request: PromptRequest) -> Result<String, String> {
        match request {
            PromptRequest::New {
                repository_id,
                provider,
                prompt,
                model,
                images: _,
                isolate,
            } => {
                assert_eq!(model.as_deref(), Some("gpt-6.2-sol"));
                assert_eq!(repository_id, if isolate { "repo-worktree" } else { "repo" });
                assert_eq!(provider, Some(crate::context::AgentProvider::Codex));
                assert_eq!(prompt, "테스트 실행");
                Ok("new-task".into())
            }
            PromptRequest::Followup {
                repository_id,
                task_id,
                prompt,
                provider,
                model: _,
                images,
                confirm_context: _,
            } => {
                assert!(images.len() <= 1);
                assert_eq!(repository_id, "repo");
                assert_eq!(task_id, "task");
                assert_eq!(provider, None);
                assert_eq!(prompt, "결과 설명");
                Ok(task_id)
            }
            PromptRequest::Resume {
                repository_id,
                task_id,
                confirm_worktree,
                confirm_context: _,
                prompt,
                provider: _,
                model: _,
                images: _,
            } => {
                assert_eq!(repository_id, "repo");
                assert!(confirm_worktree);
                assert_eq!(prompt, None);
                Ok(task_id)
            }
        }
    }

    fn delete_task(&self, request: DeleteTaskRequest) -> Result<(), String> {
        assert_eq!(request.repository_id, "repo");
        assert_eq!(request.task_id, "task");
        assert!(request.confirmed);
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn stop_task(&self, request: StopTaskRequest) -> Result<(), String> {
        assert_eq!(request.repository_id, "repo");
        assert_eq!(request.task_id, "task");
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn terminals(&self) -> Option<&MobileTerminals> {
        Some(&self.2)
    }

    fn terminal_places(&self) -> Vec<PlaceSummary> {
        vec![PlaceSummary {
            id: "home".into(),
            name: "홈 폴더".into(),
        }]
    }

    fn terminal_place(&self, id: &str) -> Result<Place, String> {
        (id == "home")
            .then(|| Place {
                id: id.into(),
                name: "홈 폴더".into(),
                cwd: std::env::temp_dir().canonicalize().unwrap(),
                path_env: "/usr/bin:/bin".into(),
            })
            .ok_or_else(|| PLACE_MISSING.into())
    }
}

struct TestService {
    port: u16,
    access: Arc<Mutex<Access>>,
    backend: Fixture,
    join: JoinHandle<()>,
    push: Arc<Sender>,
    _keys: tempfile::TempDir,
}

impl TestService {
    async fn start() -> Self {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let access = Arc::new(Mutex::new(Access::new(port)));
        let backend = Fixture::default();
        let keys = tempfile::tempdir().unwrap();
        let push = Arc::new(Sender::load(&keys.path().join("push-key")).unwrap());
        let join = tokio::spawn(serve(
            listener,
            access.clone(),
            Some(push.clone()),
            Some(Arc::new(Previews::new(std::ffi::OsString::new(), access.clone(), port))),
            backend.clone(),
        ));
        Self {
            port,
            access,
            backend,
            join,
            push,
            _keys: keys,
        }
    }

    async fn request(&self, method: &str, path: &str, headers: &str, body: &str) -> String {
        let mut stream = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, self.port))
            .await
            .unwrap();
        stream.write_all(format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            self.port, body.len()).as_bytes()).await.unwrap();
        let mut output = String::new();
        stream.read_to_string(&mut output).await.unwrap();
        output
    }
}

impl Drop for TestService {
    fn drop(&mut self) {
        self.join.abort();
    }
}

fn cookie(response: &str) -> &str {
    response
        .lines()
        .find_map(|line| line.strip_prefix("set-cookie: "))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
}

#[tokio::test]
async fn chat_waits_for_new_output_and_checks_that_the_phone_is_still_paired() {
    let service = TestService::start().await;
    let code = service.access.lock().unwrap().rotate().code.clone();
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", service.port);
    let pairing = service
        .request(
            "POST",
            "/api/pair",
            &origin,
            &json!({"code":code}).to_string(),
        )
        .await;
    let headers = format!("{origin}Cookie: {}\r\n", cookie(&pairing));
    let path = "/api/output?taskId=task&repositoryId=repo%20%ED%95%9C%EA%B8%80";
    let initial = service.request("GET", path, &headers, "").await;
    let payload = |response: &str| -> Value {
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap()
    };
    let initial = payload(&initial);
    let history = initial["history"].as_str().unwrap();
    let next = format!(
        "{path}&since={}&history={history}",
        initial["revision"].as_str().unwrap()
    );
    let mut waiting = Box::pin(service.request("GET", &next, &headers, ""));
    assert!(
        timeout(Duration::from_millis(40), &mut waiting)
            .await
            .is_err()
    );
    service.backend.1.send_replace(1);
    let updated = timeout(Duration::from_secs(1), waiting).await.unwrap();
    let updated = payload(&updated);
    assert_eq!(updated["preview"], "도착한 응답");
    assert!(updated.get("entries").is_none());
    let next = format!("{path}&since={}", updated["revision"].as_str().unwrap());
    let mut waiting = Box::pin(service.request("GET", &next, &headers, ""));
    assert!(
        timeout(Duration::from_millis(40), &mut waiting)
            .await
            .is_err()
    );
    service.access.lock().unwrap().revoke();
    service.backend.1.send_replace(2);
    let revoked = timeout(Duration::from_secs(1), waiting).await.unwrap();
    assert!(revoked.starts_with("HTTP/1.1 401"));
}

#[tokio::test]
async fn phone_can_pair_follow_one_task_answer_and_disconnect_over_private_https_proxy() {
    let service = TestService::start().await;
    let host = "desktop.example.ts.net:8443";
    service
        .access
        .lock()
        .unwrap()
        .set_origin(Some(format!("https://{host}")));
    let code = service.access.lock().unwrap().rotate().code.clone();
    let proxy = format!(
        "X-Forwarded-Proto: https\r\nX-Forwarded-Host: {host}\r\nOrigin: https://{host}\r\n"
    );
    assert!(
        service
            .request("GET", "/", &proxy, "")
            .await
            .starts_with("HTTP/1.1 403")
    );
    let phone =
        format!("{proxy}Tailscale-User-Login: user@example.com\r\nSec-Fetch-Site: same-origin\r\n");
    let html = service.request("GET", "/", &phone, "").await;
    assert!(html.starts_with("HTTP/1.1 200"));
    assert!(html.contains("frame-ancestors 'none'"));
    assert!(
        html.contains("frame-src https://desktop.example.ts.net:*\r\n"),
        "the app frames previews on its own Tailscale host only: {html}"
    );
    assert!(
        service
            .request("GET", "/api/overview", &phone, "")
            .await
            .starts_with("HTTP/1.1 401")
    );
    let pair = service
        .request(
            "POST",
            "/api/pair",
            &phone,
            &json!({"code":code}).to_string(),
        )
        .await;
    assert!(pair.starts_with("HTTP/1.1 200"), "{pair}");
    assert!(pair.contains("HttpOnly; SameSite=Strict; Secure"));
    let headers = format!("{phone}Cookie: {}\r\n", cookie(&pair));
    let overview = service.request("GET", "/api/overview", &headers, "").await;
    assert!(overview.contains("Mobile smoke test"));
    let photo = service
        .request("GET", "/api/attachment?repositoryId=repo&taskId=task&id=photo", &headers, "")
        .await;
    assert!(photo.starts_with("HTTP/1.1 200"), "{photo}");
    assert!(photo.contains("content-type: image/png") && photo.contains("private, max-age=86400"));
    for (path, status) in [
        ("/api/attachment?repositoryId=repo&taskId=task&id=missing", "404"),
        ("/api/attachment?repositoryId=repo&taskId=task", "400"),
    ] {
        assert!(service.request("GET", path, &headers, "").await.starts_with(&format!("HTTP/1.1 {status}")));
    }
    assert!(
        service
            .request("GET", "/api/attachment?repositoryId=repo&taskId=task&id=photo", &phone, "")
            .await
            .starts_with("HTTP/1.1 401")
    );
    let models = service.request("GET", "/api/models?provider=codex", &headers, "").await;
    assert!(models.starts_with("HTTP/1.1 200") && models.contains("GPT-6.2-Sol"), "{models}");
    assert!(
        service
            .request("GET", "/api/models?provider=other", &headers, "")
            .await
            .starts_with("HTTP/1.1 400")
    );
    assert!(
        service
            .request("GET", "/api/models?provider=codex", &phone, "")
            .await
            .starts_with("HTTP/1.1 401")
    );
    assert!(overview.contains("cache-control: no-store"));

    let output = service
        .request(
            "GET",
            "/api/output?taskId=task&repositoryId=repo%20%ED%95%9C%EA%B8%80",
            &headers,
            "",
        )
        .await;
    assert!(output.contains("모바일 테스트"));
    let approve = r#"{"kind":"approval","repositoryId":"repo","taskId":"task","requestId":"request","allow":true}"#;
    let other_user = headers.replace("user@example.com", "other@example.com");
    assert!(
        service
            .request("POST", "/api/respond", &other_user, approve)
            .await
            .starts_with("HTTP/1.1 401")
    );
    let foreign_origin = headers.replace(
        &format!("Origin: https://{host}"),
        "Origin: https://other.example",
    );
    assert!(
        service
            .request("POST", "/api/respond", &foreign_origin, approve)
            .await
            .starts_with("HTTP/1.1 403")
    );
    let bad = approve.replace("\"allow\":true", "\"allow\":true,\"scope\":\"all\"");
    assert!(
        service
            .request("POST", "/api/respond", &headers, &bad)
            .await
            .starts_with("HTTP/1.1 400")
    );
    assert_eq!(service.backend.0.load(Ordering::SeqCst), 0);
    assert!(
        service
            .request("POST", "/api/respond", &headers, approve)
            .await
            .starts_with("HTTP/1.1 200")
    );
    assert_eq!(service.backend.0.load(Ordering::SeqCst), 1);

    let new_prompt =
        r#"{"kind":"new","repositoryId":"repo","provider":"codex","prompt":"테스트 실행","model":"gpt-6.2-sol"}"#;
    for (headers, status) in [
        (&phone, "401"),
        (&other_user, "401"),
        (&foreign_origin, "403"),
    ] {
        let response = service
            .request("POST", "/api/prompt", headers, new_prompt)
            .await;
        assert!(
            response.starts_with(&format!("HTTP/1.1 {status}")),
            "{response}"
        );
    }
    let invalid = r#"{"kind":"new","repositoryId":"repo","prompt":"test","worktreePath":"/tmp","confirmContext":true}"#;
    assert!(
        service
            .request("POST", "/api/prompt", &headers, invalid)
            .await
            .starts_with("HTTP/1.1 400")
    );
    let created = service
        .request("POST", "/api/prompt", &headers, new_prompt)
        .await;
    assert!(created.contains(r#""taskId":"new-task""#), "{created}");
    let in_folder =
        r#"{"kind":"new","repositoryId":"folder-0123","provider":"codex","prompt":"테스트 실행","model":"gpt-6.2-sol"}"#;
    assert!(
        service
            .request("POST", "/api/prompt", &phone, in_folder)
            .await
            .starts_with("HTTP/1.1 401"),
        "an unpaired phone cannot add repositories"
    );
    let added = service
        .request("POST", "/api/prompt", &headers, in_folder)
        .await;
    assert!(
        added.contains(r#""taskId":"new-task""#) && added.contains(r#""repositoryId":"repo""#),
        "the phone learns the project id the repository was added under: {added}"
    );
    let unknown = service
        .request(
            "POST",
            "/api/prompt",
            &headers,
            &in_folder.replace("folder-0123", "folder-9999"),
        )
        .await;
    assert!(unknown.contains("저장소를 찾을 수 없습니다."), "{unknown}");
    let isolated = service
        .request("POST", "/api/prompt", &headers, &new_prompt.replace(r#""kind":"new","#, r#""kind":"new","isolate":true,"#))
        .await;
    assert!(isolated.contains(r#""repositoryId":"repo-worktree""#), "a busy project starts in its own worktree: {isolated}");
    let followup =
        r#"{"kind":"followup","repositoryId":"repo","taskId":"task","prompt":"결과 설명"}"#;
    let continued = service
        .request("POST", "/api/prompt", &headers, followup)
        .await;
    assert!(continued.contains(r#""taskId":"task""#), "{continued}");
    let photo = json!({
        "kind":"followup", "repositoryId":"repo", "taskId":"task", "prompt":"결과 설명",
        "images":[{"mimeType":"image/jpeg", "data":"A".repeat(300 * 1024)}]
    })
    .to_string();
    let attached = service.request("POST", "/api/prompt", &headers, &photo).await;
    assert!(attached.contains(r#""taskId":"task""#), "an attached photo fits the prompt limit: {attached}");
    let oversized = json!({"repositoryId":"repo", "taskId":"task", "confirmed":true, "pad":"A".repeat(30 * 1024)});
    assert!(
        service
            .request("POST", "/api/task/delete", &headers, &oversized.to_string())
            .await
            .starts_with("HTTP/1.1 413"),
        "other requests keep the small limit"
    );
    let resume = r#"{"kind":"resume","repositoryId":"repo","taskId":"task","confirmWorktree":true}"#;
    assert!(
        service
            .request("POST", "/api/prompt", &phone, resume)
            .await
            .starts_with("HTTP/1.1 401")
    );
    let resumed = service
        .request("POST", "/api/prompt", &headers, resume)
        .await;
    assert!(resumed.contains(r#""taskId":"task""#), "{resumed}");

    let delete = "/api/task/delete";
    let confirmed = r#"{"repositoryId":"repo","taskId":"task","confirmed":true}"#;
    for (headers, status) in [
        (&phone, "401"),
        (&other_user, "401"),
        (&foreign_origin, "403"),
    ] {
        let response = service.request("POST", delete, headers, confirmed).await;
        assert!(
            response.starts_with(&format!("HTTP/1.1 {status}")),
            "{response}"
        );
    }
    let unconfirmed = confirmed.replace("true", "false");
    let unexpected_field = confirmed.replace("true", r#"true,"path":"/tmp""#);
    for body in [&unconfirmed, &unexpected_field] {
        let response = service.request("POST", delete, &headers, body).await;
        assert!(response.starts_with("HTTP/1.1 400"), "{response}");
    }
    assert_eq!(service.backend.0.load(Ordering::SeqCst), 1);
    let response = service.request("POST", delete, &headers, confirmed).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert_eq!(service.backend.0.load(Ordering::SeqCst), 2);

    let stop = "/api/task/stop";
    let target = r#"{"repositoryId":"repo","taskId":"task"}"#;
    for (headers, status) in [
        (&phone, "401"),
        (&other_user, "401"),
        (&foreign_origin, "403"),
    ] {
        let response = service.request("POST", stop, headers, target).await;
        assert!(response.starts_with(&format!("HTTP/1.1 {status}")), "{response}");
    }
    let unexpected_field = target.replace("}", r#","path":"/tmp"}"#);
    let response = service.request("POST", stop, &headers, &unexpected_field).await;
    assert!(response.starts_with("HTTP/1.1 400"), "{response}");
    assert_eq!(service.backend.0.load(Ordering::SeqCst), 2);
    let response = service.request("POST", stop, &headers, target).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert_eq!(service.backend.0.load(Ordering::SeqCst), 3);

    let git = r#"{"kind":"status","repositoryId":"repo"}"#;
    assert!(service.request("POST", "/api/git", &phone, git).await.starts_with("HTTP/1.1 401"));
    assert!(service.request("POST", "/api/git", &foreign_origin, git).await.starts_with("HTTP/1.1 403"));
    let forced = r#"{"kind":"operate","repositoryId":"repo","operation":{"type":"forcePush"}}"#;
    assert!(service.request("POST", "/api/git", &headers, forced).await.starts_with("HTTP/1.1 400"));
    let unsupported = service.request("POST", "/api/git", &headers, git).await;
    assert!(unsupported.starts_with("HTTP/1.1 409") && unsupported.contains("Git을 사용할 수 없습니다"), "{unsupported}");

    let disconnect = service
        .request("POST", "/api/disconnect", &headers, "{}")
        .await;
    assert!(disconnect.starts_with("HTTP/1.1 200"));
    assert!(disconnect.contains("Max-Age=0"));
    assert!(
        service
            .request("GET", "/api/overview", &headers, "")
            .await
            .starts_with("HTTP/1.1 401")
    );
}

#[tokio::test]
async fn local_preview_rejects_malformed_requests_and_has_no_arbitrary_action_endpoint() {
    let service = TestService::start().await;
    let code = service.access.lock().unwrap().rotate().code.clone();
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", service.port);
    let html = service.request("GET", "/", "", "").await;
    assert!(html.starts_with("HTTP/1.1 200"), "{html}");
    assert!(!html.contains("frame-src"), "the local address has no previews to frame");
    assert!(
        service
            .request(
                "POST",
                "/api/pair",
                &origin,
                &"a".repeat(MAX_REQUEST_BYTES + 1)
            )
            .await
            .starts_with("HTTP/1.1 413")
    );
    let pair = service
        .request(
            "POST",
            "/api/pair",
            &origin,
            &json!({"code":code}).to_string(),
        )
        .await;
    assert!(pair.starts_with("HTTP/1.1 200"));
    let headers = format!("{origin}Cookie: {}\r\n", cookie(&pair));
    assert!(
        service
            .request("POST", "/api/terminal", &headers, "{}")
            .await
            .starts_with("HTTP/1.1 404")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn phone_terminal_needs_desktop_permission_and_streams_a_shell() {
    let service = TestService::start().await;
    let code = service.access.lock().unwrap().rotate().code.clone();
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", service.port);
    let pair = service
        .request(
            "POST",
            "/api/pair",
            &origin,
            &json!({"code":code}).to_string(),
        )
        .await;
    let headers = format!("{origin}Cookie: {}\r\n", cookie(&pair));
    let payload = |response: &str| -> Value {
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap()
    };
    let open = json!({"place": "home", "cols": 60, "rows": 20}).to_string();

    let list = service.request("GET", "/api/terminal", &headers, "").await;
    assert_eq!(payload(&list), json!({"allowed": false}));
    assert!(
        service
            .request("POST", "/api/terminal/open", &headers, &open)
            .await
            .starts_with("HTTP/1.1 403")
    );

    service.access.lock().unwrap().set_terminal(true).unwrap();
    let list = payload(&service.request("GET", "/api/terminal", &headers, "").await);
    assert_eq!(list["allowed"], true);
    assert_eq!(list["places"][0]["name"], "홈 폴더");
    assert!(
        service
            .request(
                "POST",
                "/api/terminal/open",
                &headers,
                r#"{"place":"elsewhere","cols":60,"rows":20}"#
            )
            .await
            .starts_with("HTTP/1.1 409")
    );
    let session = payload(
        &service
            .request("POST", "/api/terminal/open", &headers, &open)
            .await,
    );
    let id = session["id"].as_str().unwrap().to_owned();
    let input = json!({"id": id, "data": "echo 휴대폰-$((40+2))\r"}).to_string();
    assert!(
        service
            .request("POST", "/api/terminal/input", "", &input)
            .await
            .starts_with("HTTP/1.1 403"),
        "a cross-site POST without the paired origin is refused"
    );
    let typed = service
        .request("POST", "/api/terminal/input", &headers, &input)
        .await;
    assert!(typed.starts_with("HTTP/1.1 200"), "{typed}");

    let mut offset = 0;
    let mut transcript = Vec::new();
    while !String::from_utf8_lossy(&transcript).contains("휴대폰-42") {
        let chunk = payload(
            &timeout(
                Duration::from_secs(8),
                service.request(
                    "GET",
                    &format!("/api/terminal/output?id={id}&offset={offset}"),
                    &headers,
                    "",
                ),
            )
            .await
            .unwrap(),
        );
        transcript.extend(
            base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                chunk["data"].as_str().unwrap(),
            )
            .unwrap(),
        );
        offset = chunk["offset"].as_u64().unwrap();
    }

    let next = format!("/api/terminal/output?id={id}&offset={offset}");
    let mut waiting = Box::pin(service.request("GET", &next, &headers, ""));
    assert!(
        timeout(Duration::from_millis(60), &mut waiting)
            .await
            .is_err()
    );
    service.access.lock().unwrap().set_terminal(false).unwrap();
    service
        .request(
            "POST",
            "/api/terminal/input",
            &headers,
            &json!({"id": id, "data": "\r"}).to_string(),
        )
        .await;
    let ended = timeout(Duration::from_secs(3), waiting).await.unwrap();
    assert!(ended.starts_with("HTTP/1.1 403"), "{ended}");
    service.access.lock().unwrap().set_terminal(true).unwrap();
    let list = payload(&service.request("GET", "/api/terminal", &headers, "").await);
    assert_eq!(
        list["sessions"],
        json!([]),
        "shells from before the permission change are closed"
    );
}

#[tokio::test]
async fn the_paired_phone_subscribes_to_push_only_on_its_https_address() {
    let service = TestService::start().await;
    let host = "desktop.example.ts.net:8443";
    service
        .access
        .lock()
        .unwrap()
        .set_origin(Some(format!("https://{host}")));
    let code = service.access.lock().unwrap().rotate().code.clone();
    let phone = format!(
        "X-Forwarded-Proto: https\r\nX-Forwarded-Host: {host}\r\nOrigin: https://{host}\r\nTailscale-User-Login: user@example.com\r\nSec-Fetch-Site: same-origin\r\n"
    );
    let payload = |response: &str| -> Value {
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap()
    };
    assert!(service.request("GET", "/sw.js", &phone, "").await.contains("showNotification"));
    assert!(
        service
            .request("GET", "/api/push", &phone, "")
            .await
            .starts_with("HTTP/1.1 401")
    );
    let pair = service
        .request("POST", "/api/pair", &phone, &json!({"code": code}).to_string())
        .await;
    let headers = format!("{phone}Cookie: {}\r\n", cookie(&pair));

    let status = payload(&service.request("GET", "/api/push", &headers, "").await);
    assert_eq!(status["available"], true);
    assert_eq!(status["publicKey"], service.push.public_key());
    assert_eq!(status["endpoint"], Value::Null);

    let foreign = json!({
        "endpoint": "https://attacker.example/collect",
        "p256dh": "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
        "auth": "BTBZMqHH6r4Tts7J_aSIgg",
    });
    let refused = service
        .request("POST", "/api/push/subscribe", &headers, &foreign.to_string())
        .await;
    assert!(refused.starts_with("HTTP/1.1 400"), "{refused}");

    let mut apple = foreign.clone();
    apple["endpoint"] = json!("https://web.push.apple.com/QGuQ");
    let subscribed = service
        .request("POST", "/api/push/subscribe", &headers, &apple.to_string())
        .await;
    assert!(subscribed.starts_with("HTTP/1.1 200"), "{subscribed}");
    let status = payload(&service.request("GET", "/api/push", &headers, "").await);
    assert_eq!(status["endpoint"], "https://web.push.apple.com/QGuQ");

    let unsubscribed = service
        .request("POST", "/api/push/unsubscribe", &headers, "{}")
        .await;
    assert!(unsubscribed.starts_with("HTTP/1.1 200"));
    assert!(service.access.lock().unwrap().push().is_none());
    let test = service.request("POST", "/api/push/test", &headers, "{}").await;
    assert!(test.starts_with("HTTP/1.1 409"), "{test}");
}

#[tokio::test]
async fn the_local_preview_does_not_offer_push() {
    let service = TestService::start().await;
    let code = service.access.lock().unwrap().rotate().code.clone();
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", service.port);
    let pairing = service
        .request("POST", "/api/pair", &origin, &json!({"code": code}).to_string())
        .await;
    let headers = format!("{origin}Cookie: {}\r\n", cookie(&pairing));
    let status = service.request("GET", "/api/push", &headers, "").await;
    assert!(status.contains(r#""available":false"#), "{status}");
    assert!(status.contains(r#""publicKey":null"#));
    let subscribe = json!({
        "endpoint": "https://web.push.apple.com/QGuQ",
        "p256dh": "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
        "auth": "BTBZMqHH6r4Tts7J_aSIgg",
    });
    let refused = service
        .request("POST", "/api/push/subscribe", &headers, &subscribe.to_string())
        .await;
    assert!(refused.starts_with("HTTP/1.1 409"), "{refused}");
}

#[tokio::test]
async fn previews_need_the_paired_phone_on_https_and_desktop_permission() {
    let service = TestService::start().await;
    let host = "desktop.example.ts.net:8443";
    service.access.lock().unwrap().set_origin(Some(format!("https://{host}")));
    let code = service.access.lock().unwrap().rotate().code.clone();
    let phone = format!(
        "X-Forwarded-Proto: https\r\nX-Forwarded-Host: {host}\r\nOrigin: https://{host}\r\nTailscale-User-Login: user@example.com\r\nSec-Fetch-Site: same-origin\r\n"
    );
    assert!(service.request("GET", "/preview.js", &phone, "").await.contains("FlowdeckPreview"));
    assert!(service.request("GET", "/api/previews", &phone, "").await.starts_with("HTTP/1.1 401"));
    let pair = service
        .request("POST", "/api/pair", &phone, &json!({"code": code}).to_string())
        .await;
    let headers = format!("{phone}Cookie: {}\r\n", cookie(&pair));

    let listed = service.request("GET", "/api/previews", &headers, "").await;
    assert!(listed.contains(r#""allowed":false"#) && listed.contains(r#""available":true"#), "{listed}");
    assert!(listed.contains(r#""servers":[]"#), "nothing is listed before the desktop allows it: {listed}");
    let refused = service
        .request("POST", "/api/previews/open", &headers, r#"{"port":5173}"#)
        .await;
    assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");
    let invalid = service
        .request("POST", "/api/previews/open", &headers, r#"{"port":5173,"host":"10.0.0.1"}"#)
        .await;
    assert!(invalid.starts_with("HTTP/1.1 400"), "{invalid}");
    let stop = service
        .request("POST", "/api/previews/stop", &headers, r#"{"port":5173,"confirmed":true}"#)
        .await;
    assert!(stop.starts_with("HTTP/1.1 403"), "stopping a server needs the desktop's permission: {stop}");

    service.access.lock().unwrap().set_preview(true).unwrap();
    for body in [r#"{"port":5173}"#, r#"{"port":5173,"confirmed":false}"#] {
        let unconfirmed = service.request("POST", "/api/previews/stop", &headers, body).await;
        assert!(unconfirmed.starts_with("HTTP/1.1 400"), "{body}: {unconfirmed}");
    }
    let listed = service.request("GET", "/api/previews", &headers, "").await;
    assert!(listed.contains(r#""allowed":true"#), "{listed}");
    let closed = service
        .request("POST", "/api/previews/close", &headers, r#"{"port":5173}"#)
        .await;
    assert!(closed.starts_with("HTTP/1.1 200"), "{closed}");
}

#[tokio::test]
async fn the_local_address_does_not_offer_previews() {
    let service = TestService::start().await;
    let code = service.access.lock().unwrap().rotate().code.clone();
    let origin = format!("Origin: http://127.0.0.1:{}\r\n", service.port);
    let pairing = service
        .request("POST", "/api/pair", &origin, &json!({"code": code}).to_string())
        .await;
    let headers = format!("{origin}Cookie: {}\r\n", cookie(&pairing));
    let listed = service.request("GET", "/api/previews", &headers, "").await;
    assert!(listed.contains(r#""available":false"#), "{listed}");
    let open = service
        .request("POST", "/api/previews/open", &headers, r#"{"port":5173}"#)
        .await;
    assert!(open.starts_with("HTTP/1.1 409"), "{open}");
}
