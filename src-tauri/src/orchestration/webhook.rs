//! Posts alerts to a user-configured chat webhook, formatted for the service it points at.

use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderValue};
use serde_json::{Value, json};
use std::{sync::OnceLock, time::Duration};
use tauri::{AppHandle, Manager as _, Url};

const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const INVALID: &str = "웹훅 주소는 https://로 시작하는 전체 주소여야 합니다.";
const JANDI_ACCEPT: &str = "application/vnd.tosslab.jandi-v2+json";
const JSON: &str = "application/json";

#[derive(Debug, PartialEq, Eq)]
enum Format {
    Jandi,
    Slack,
    Json,
}

/// A checked webhook address with the headers it is sent with.
#[derive(Debug)]
pub struct Target {
    url: Url,
    accept: Option<HeaderValue>,
    content_type: HeaderValue,
}

impl Target {
    /// Blank headers fall back to what the service behind the address expects.
    pub fn new(url: &str, accept: Option<&str>, content_type: Option<&str>) -> Result<Self, String> {
        let url = validate(url)?;
        let accept = match header("Accept", accept)? {
            Some(value) => Some(value),
            None if format(&url) == Format::Jandi => Some(HeaderValue::from_static(JANDI_ACCEPT)),
            None => None,
        };
        let content_type =
            header("Content-Type", content_type)?.unwrap_or(HeaderValue::from_static(JSON));
        Ok(Self {
            url,
            accept,
            content_type,
        })
    }

    pub fn from_settings(settings: &super::Settings) -> Option<Result<Self, String>> {
        let url = settings.webhook.as_deref()?;
        Some(Self::new(
            url,
            settings.webhook_accept.as_deref(),
            settings.webhook_content_type.as_deref(),
        ))
    }
}

fn validate(input: &str) -> Result<Url, String> {
    if input.len() > 500 {
        return Err(INVALID.into());
    }
    let url = Url::parse(input.trim()).map_err(|_| INVALID)?;
    if url.scheme() != "https"
        || url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(INVALID.into());
    }
    Ok(url)
}

fn header(name: &str, input: Option<&str>) -> Result<Option<HeaderValue>, String> {
    let Some(value) = input.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.len() > 200 || !value.bytes().all(|byte| byte == b' ' || byte.is_ascii_graphic()) {
        return Err(format!("{name} 값은 200자 이하의 영문, 숫자와 기호로 입력하세요."));
    }
    HeaderValue::from_str(value)
        .map(Some)
        .map_err(|_| format!("{name} 값을 확인하세요."))
}

fn format(url: &Url) -> Format {
    match url.host_str() {
        Some("wh.jandi.com") => Format::Jandi,
        Some("hooks.slack.com") => Format::Slack,
        _ => Format::Json,
    }
}

fn payload(format: &Format, title: &str, body: &str) -> Value {
    match format {
        Format::Jandi => json!({
            "body": format!("[Flowdeck] {title}"),
            "connectColor": "#2BB5A0",
            "connectInfo": [{ "title": title, "description": body }],
        }),
        Format::Slack => json!({ "text": format!("*[Flowdeck] {title}*\n{body}") }),
        Format::Json => json!({ "source": "Flowdeck", "title": title, "body": body }),
    }
}

fn client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let client = reqwest::Client::builder()
        .timeout(SEND_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| error.to_string())?;
    Ok(CLIENT.get_or_init(|| client))
}

/// The address carries the webhook's secret token, so errors never include it.
pub async fn send(target: &Target, title: &str, body: &str) -> Result<(), String> {
    let mut request = client()?
        .post(target.url.as_str())
        .header(CONTENT_TYPE, target.content_type.clone())
        .body(payload(&format(&target.url), title, body).to_string());
    if let Some(accept) = &target.accept {
        request = request.header(ACCEPT, accept.clone());
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("웹훅을 보내지 못했습니다. {}", error.without_url()))?;
    let status = response.status();
    if status.is_success() {
        Ok(())
    } else {
        Err(format!("웹훅 서버가 요청을 거절했습니다. (HTTP {})", status.as_u16()))
    }
}

/// Sends the alert to the saved webhook, if any. Never blocks the caller.
pub(crate) fn post(app: &AppHandle, title: &str, body: &str) {
    let Some(manager) = app.try_state::<super::Manager>() else {
        return;
    };
    let Some(Ok(target)) = Target::from_settings(&manager.settings()) else {
        return;
    };
    let (title, body) = (title.to_owned(), body.to_owned());
    tauri::async_runtime::spawn(async move {
        if let Err(error) = send(&target, &title, &body).await {
            tracing::warn!(%error, "notification webhook");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_full_https_addresses() {
        assert!(validate("https://wh.jandi.com/connect-api/webhook/1/abc").is_ok());
        assert!(validate(" https://example.com/hook?x=1 ").is_ok());
        for input in [
            "http://wh.jandi.com/connect-api/webhook/1/abc",
            "https://user:pass@example.com/hook",
            "https://example.com/hook#part",
            "wh.jandi.com/connect-api/webhook/1/abc",
            "",
        ] {
            assert!(validate(input).is_err(), "{input}");
        }
        assert!(validate(&format!("https://example.com/{}", "a".repeat(500))).is_err());
    }

    #[test]
    fn blank_headers_fall_back_to_what_the_service_expects() {
        let jandi = Target::new("https://wh.jandi.com/connect-api/webhook/1/abc", None, Some(" ")).unwrap();
        assert_eq!(jandi.accept.unwrap(), JANDI_ACCEPT);
        assert_eq!(jandi.content_type, JSON);
        let other = Target::new("https://example.com/hook", Some(""), None).unwrap();
        assert_eq!(other.accept, None);
        assert_eq!(other.content_type, JSON);

        let custom = Target::new(
            "https://wh.jandi.com/connect-api/webhook/1/abc",
            Some(" application/json "),
            Some("application/json; charset=utf-8"),
        )
        .unwrap();
        assert_eq!(custom.accept.unwrap(), "application/json");
        assert_eq!(custom.content_type, "application/json; charset=utf-8");
    }

    #[test]
    fn refuses_header_values_that_could_split_the_request() {
        let url = "https://example.com/hook";
        for value in ["application/json\r\nX-Injected: 1", "text/plain\u{7f}", "애플리케이션/json"] {
            assert!(Target::new(url, Some(value), None).is_err(), "{value:?}");
            assert!(Target::new(url, None, Some(value)).is_err(), "{value:?}");
        }
        assert!(Target::new(url, Some(&"a".repeat(201)), None).is_err());
        assert_eq!(
            Target::new(url, None, Some("text/plain\n")).unwrap().content_type,
            "text/plain",
            "surrounding whitespace is trimmed"
        );
    }

    #[test]
    fn formats_the_message_for_the_service_behind_the_address() {
        let jandi = validate("https://wh.jandi.com/connect-api/webhook/1/abc").unwrap();
        assert_eq!(format(&jandi), Format::Jandi);
        assert_eq!(
            payload(&Format::Jandi, "Codex 질문", "작업\n무엇을 할까요?"),
            json!({
                "body": "[Flowdeck] Codex 질문",
                "connectColor": "#2BB5A0",
                "connectInfo": [{ "title": "Codex 질문", "description": "작업\n무엇을 할까요?" }],
            })
        );
        let slack = validate("https://hooks.slack.com/services/T/B/x").unwrap();
        assert_eq!(format(&slack), Format::Slack);
        assert_eq!(
            payload(&Format::Slack, "완료", "작업"),
            json!({ "text": "*[Flowdeck] 완료*\n작업" })
        );
        let other = validate("https://example.com/hook").unwrap();
        assert_eq!(format(&other), Format::Json);
        assert_eq!(
            payload(&Format::Json, "완료", "작업"),
            json!({ "source": "Flowdeck", "title": "완료", "body": "작업" })
        );
    }
}
