use hyper::HeaderMap;
use serde::Serialize;
use std::time::{Duration, Instant};
use tauri::Url;
use uuid::Uuid;

#[cfg(test)]
mod tests;

const PAIR_TTL: Duration = Duration::from_secs(300);
pub const SESSION_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const PAIR_ATTEMPTS: u8 = 6;
pub const SESSION_COOKIE: &str = "flowdeck_mobile";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingView {
    pub code: String,
    expires_at: u64,
}

struct Pairing {
    view: PairingView,
    deadline: Instant,
    attempts: u8,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Browser {
    origin: String,
    login: Option<String>,
}

impl Browser {
    pub fn secure(&self) -> bool {
        self.login.is_some()
    }

    pub fn accepts_api(&self, headers: &HeaderMap, changing: bool) -> bool {
        if header(headers, "sec-fetch-site").is_some_and(|site| site != "same-origin") {
            return false;
        }
        header(headers, "origin").map_or(!changing && !headers.contains_key("origin"), |value| {
            value == self.origin
        })
    }
}

struct Session {
    browser: Browser,
    token: String,
    deadline: Instant,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PairError {
    Expired,
    Invalid,
    RateLimited,
}

pub struct Access {
    port: u16,
    origin: Option<String>,
    pairing: Option<Pairing>,
    session: Option<Session>,
    active: bool,
}

impl Access {
    pub fn new(port: u16) -> Self {
        Self {
            port,
            origin: None,
            pairing: None,
            session: None,
            active: true,
        }
    }

    pub fn origin(&self) -> Option<&str> {
        self.origin.as_deref()
    }

    pub fn set_origin(&mut self, origin: Option<String>) {
        if self.origin != origin {
            self.revoke();
            self.origin = origin;
        }
    }

    pub fn browser(&self, headers: &HeaderMap) -> Option<Browser> {
        if !self.active {
            return None;
        }
        let host = header(headers, "host")?;
        let local = host == format!("127.0.0.1:{}", self.port)
            || host == format!("localhost:{}", self.port);
        let remote = headers.contains_key("x-forwarded-host")
            || headers.contains_key("x-forwarded-proto")
            || headers.contains_key("tailscale-user-login");
        if !remote {
            return local.then(|| Browser {
                origin: format!("http://{host}"),
                login: None,
            });
        }
        let forwarded = header(headers, "x-forwarded-host")?;
        let origin = self.origin.as_ref()?;
        if header(headers, "x-forwarded-proto") != Some("https")
            || origin.strip_prefix("https://") != Some(forwarded)
            || (!local && host != forwarded)
        {
            return None;
        }
        let login = header(headers, "tailscale-user-login")?.trim();
        if login.is_empty() || login.len() > 320 {
            return None;
        }
        Some(Browser {
            origin: origin.clone(),
            login: Some(login.to_owned()),
        })
    }

    pub fn pairing(&self) -> Option<&PairingView> {
        self.pairing
            .as_ref()
            .filter(|pair| Instant::now() < pair.deadline)
            .map(|pair| &pair.view)
    }

    pub fn paired(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| Instant::now() < session.deadline)
    }

    pub fn rotate(&mut self) -> &PairingView {
        let random = Uuid::new_v4().simple().to_string().to_ascii_uppercase();
        let code = format!("{}-{}", &random[..4], &random[4..8]);
        &self
            .pairing
            .insert(Pairing {
                view: PairingView {
                    code,
                    expires_at: crate::repository::timestamp() + PAIR_TTL.as_millis() as u64,
                },
                deadline: Instant::now() + PAIR_TTL,
                attempts: 0,
            })
            .view
    }

    pub fn pair(&mut self, browser: &Browser, code: &str) -> Result<String, PairError> {
        let pairing = self
            .pairing
            .as_mut()
            .filter(|p| Instant::now() < p.deadline)
            .ok_or(PairError::Expired)?;
        let normalized = code.trim().replace('-', "").to_ascii_uppercase();
        if !matches_secret(&normalized, &pairing.view.code.replace('-', "")) {
            pairing.attempts += 1;
            if pairing.attempts >= PAIR_ATTEMPTS {
                self.pairing = None;
                return Err(PairError::RateLimited);
            }
            return Err(PairError::Invalid);
        }
        let token = Uuid::new_v4().simple().to_string();
        self.session = Some(Session {
            browser: browser.clone(),
            token: token.clone(),
            deadline: Instant::now() + SESSION_TTL,
        });
        self.pairing = None;
        Ok(token)
    }

    pub fn authenticated(&self, browser: &Browser, token: &str) -> bool {
        self.active
            && self.session.as_ref().is_some_and(|session| {
                session.browser == *browser
                    && Instant::now() < session.deadline
                    && matches_secret(&session.token, token)
            })
    }

    pub fn revoke(&mut self) {
        self.session = None;
        self.pairing = None;
    }

    pub fn shutdown(&mut self) {
        self.revoke();
        self.active = false;
    }
}

pub fn https_origin(input: &str) -> Result<String, String> {
    let error = "Tailscale Serve가 표시한 HTTPS 주소를 입력하세요.";
    if input.len() > 300 {
        return Err(error.into());
    }
    let address = Url::parse(input.trim()).map_err(|_| error)?;
    let hostname = address.host_str().ok_or(error)?;
    if address.scheme() != "https"
        || !hostname.ends_with(".ts.net")
        || hostname.split('.').count() < 4
        || !address.username().is_empty()
        || address.password().is_some()
        || address.path() != "/"
        || address.query().is_some()
        || address.fragment().is_some()
        || address.port() == Some(0)
    {
        return Err(error.into());
    }
    Ok(address.origin().ascii_serialization())
}

fn header<'a>(headers: &'a HeaderMap, name: &'static str) -> Option<&'a str> {
    let all = headers.get_all(name);
    let mut values = all.iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok()
}

fn matches_secret(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}
