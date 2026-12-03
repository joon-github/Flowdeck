use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    task::JoinHandle,
};

#[derive(Clone)]
struct Fixture(Arc<AtomicUsize>, watch::Sender<u64>);

impl Default for Fixture {
    fn default() -> Self {
        Self(Arc::default(), watch::channel(0).0)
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

    fn submit_prompt(&self, request: PromptRequest) -> Result<String, String> {
        match request {
            PromptRequest::New {
                repository_id,
                provider,
                prompt,
            } => {
                assert_eq!(repository_id, "repo");
                assert_eq!(provider, Some(crate::context::AgentProvider::Codex));
                assert_eq!(prompt, "테스트 실행");
                Ok("new-task".into())
            }
            PromptRequest::Followup {
                repository_id,
                task_id,
                prompt,
            } => {
                assert_eq!(repository_id, "repo");
                assert_eq!(task_id, "task");
                assert_eq!(prompt, "결과 설명");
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
}

struct TestService {
    port: u16,
    access: Arc<Mutex<Access>>,
    backend: Fixture,
    join: JoinHandle<()>,
}

impl TestService {
    async fn start() -> Self {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let access = Arc::new(Mutex::new(Access::new(port)));
        let backend = Fixture::default();
        let join = tokio::spawn(serve(listener, access.clone(), backend.clone()));
        Self {
            port,
            access,
            backend,
            join,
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
    let bad = approve.replace("\"allow\":true", "\"allow\":true,\"forSession\":true");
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
        r#"{"kind":"new","repositoryId":"repo","provider":"codex","prompt":"테스트 실행"}"#;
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
    assert!(created.contains(r#"{"taskId":"new-task"}"#), "{created}");
    let followup =
        r#"{"kind":"followup","repositoryId":"repo","taskId":"task","prompt":"결과 설명"}"#;
    let continued = service
        .request("POST", "/api/prompt", &headers, followup)
        .await;
    assert!(continued.contains(r#"{"taskId":"task"}"#), "{continued}");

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
