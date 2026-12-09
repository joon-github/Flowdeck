use super::{push::Subscription, rtc::devices::Devices};
use hyper::HeaderMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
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

    /// Previews run on other ports of the same Tailscale host, so the app may frame only those.
    pub fn preview_frames(&self) -> Option<String> {
        let authority = self.origin.strip_prefix("https://").filter(|_| self.secure())?;
        let host = authority.split_once(':').map_or(authority, |(host, _)| host);
        Some(format!("https://{host}:*"))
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

/// Who sent an `/api` request: a browser signed in with the Tailscale cookie, or a phone whose
/// WebRTC connection proved its registered device key.
#[derive(Clone)]
pub enum Caller {
    Web { browser: Browser, token: String },
    Device { id: String },
}

impl Caller {
    pub fn secure(&self) -> bool {
        match self {
            Self::Web { browser, .. } => browser.secure(),
            Self::Device { .. } => true,
        }
    }
}

struct Session {
    browser: Browser,
    token_hash: String,
    deadline: Instant,
    expires_at: u64,
    push: Option<Subscription>,
}

// What survives a server or app restart: only a Tailscale-identified phone,
// and only a hash of its cookie, so the file alone cannot be used to sign in.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SavedSession {
    origin: String,
    login: String,
    token_hash: String,
    expires_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    push: Option<Subscription>,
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
    terminal: bool,
    /// Hash of the cookie that lets the paired phone open dev server previews, while allowed.
    preview: Option<String>,
    epoch: u64,
    store: Option<PathBuf>,
    devices: Devices,
    /// The fixed HTTPS address of the mobile web app that WebRTC phones use.
    web: Option<String>,
}

impl Access {
    pub fn new(port: u16) -> Self {
        Self {
            port,
            origin: None,
            pairing: None,
            session: None,
            active: true,
            terminal: false,
            preview: None,
            epoch: 0,
            store: None,
            devices: Devices::default(),
            web: None,
        }
    }

    pub fn with_store(port: u16, file: PathBuf) -> Self {
        Self {
            store: Some(file),
            ..Self::new(port)
        }
    }

    pub fn with_devices(mut self, file: PathBuf) -> Self {
        self.devices = Devices::load(file);
        self
    }

    pub fn origin(&self) -> Option<&str> {
        self.origin.as_deref()
    }

    // A changed address invalidates the paired phone. Losing the address (the
    // Tailscale route dropped) only forgets it in memory, so it is restored
    // from the saved session once the same address comes back.
    pub fn set_origin(&mut self, origin: Option<String>) {
        if self.origin == origin {
            return;
        }
        if self.origin.is_some() && origin.is_some() {
            self.revoke_session();
        } else {
            self.forget();
        }
        self.origin = origin;
        if self.origin.is_some() {
            self.session = self.restore();
        }
    }

    fn restore(&mut self) -> Option<Session> {
        let file = self.store.as_ref()?;
        let bytes = std::fs::read(file).ok()?;
        let saved = serde_json::from_slice::<SavedSession>(&bytes).ok();
        let now = crate::repository::timestamp();
        let valid = saved.filter(|saved| {
            Some(saved.origin.as_str()) == self.origin.as_deref()
                && saved.expires_at > now
                && saved.expires_at <= now + SESSION_TTL.as_millis() as u64
                && !saved.login.trim().is_empty()
                && saved.login.len() <= 320
                && saved.token_hash.len() == 64
                && saved
                    .token_hash
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
        });
        let Some(saved) = valid else {
            self.persist();
            return None;
        };
        Some(Session {
            browser: Browser {
                origin: saved.origin,
                login: Some(saved.login),
            },
            token_hash: saved.token_hash,
            deadline: Instant::now() + Duration::from_millis(saved.expires_at - now),
            expires_at: saved.expires_at,
            push: saved.push.and_then(|push| push.validate().ok()),
        })
    }

    fn persist(&self) {
        let Some(file) = &self.store else {
            return;
        };
        let saved = self.session.as_ref().and_then(|session| {
            Some(SavedSession {
                origin: session.browser.origin.clone(),
                login: session.browser.login.clone()?,
                token_hash: session.token_hash.clone(),
                expires_at: session.expires_at,
                push: session.push.clone(),
            })
        });
        let result = match saved {
            Some(saved) => file
                .parent()
                .map_or(Ok(()), crate::orchestration::private_dir)
                .and_then(|()| serde_json::to_vec(&saved).map_err(|error| error.to_string()))
                .and_then(|bytes| crate::orchestration::atomic_write(file, &bytes)),
            None => match std::fs::remove_file(file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(error.to_string())
                }
                _ => Ok(()),
            },
        };
        if let Err(error) = result {
            tracing::warn!(%error, "mobile session store");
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
        !self.devices.is_empty()
            || self
                .session
                .as_ref()
                .is_some_and(|session| Instant::now() < session.deadline)
    }

    /// Only the Tailscale browser session, for the screens of that connection.
    pub fn session_paired(&self) -> bool {
        self.session.as_ref().is_some_and(|session| Instant::now() < session.deadline)
    }

    pub fn devices(&self) -> &Devices {
        &self.devices
    }

    pub fn devices_mut(&mut self) -> &mut Devices {
        &mut self.devices
    }

    pub fn web(&self) -> Option<&str> {
        self.web.as_deref()
    }

    pub fn set_web(&mut self, web: Option<String>) {
        self.web = web;
    }

    pub fn allows(&self, caller: &Caller) -> bool {
        match caller {
            Caller::Web { browser, token } => self.authenticated(browser, token),
            Caller::Device { id } => self.active && self.devices.get(id).is_some(),
        }
    }

    /// The phone signs itself out: the browser session, or this device's registration.
    pub fn disconnect(&mut self, caller: &Caller) -> Result<(), String> {
        match caller {
            Caller::Web { .. } => {
                self.revoke_session();
                Ok(())
            }
            Caller::Device { id } => {
                let removed = self.devices.remove(id);
                if !self.paired() {
                    self.forget_permissions();
                }
                removed.map(drop)
            }
        }
    }

    pub fn push_for(&self, caller: &Caller) -> Option<&Subscription> {
        match caller {
            Caller::Web { .. } => self.push(),
            Caller::Device { id } => self.devices.get(id)?.push.as_ref(),
        }
    }

    pub fn set_push_for(&mut self, caller: &Caller, push: Option<Subscription>) {
        match caller {
            Caller::Web { .. } => self.set_push(push),
            Caller::Device { id } => {
                if let Err(error) = self.devices.set_push(id, push) {
                    tracing::warn!(%error, "mobile devices store");
                }
            }
        }
    }

    /// Web Push names the sender by the address the phone subscribed on.
    pub fn push_subject(&self) -> Option<&str> {
        self.origin.as_deref().or(self.web.as_deref())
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
        self.terminal = false;
        self.preview = None;
        self.epoch += 1;
        self.session = Some(Session {
            browser: browser.clone(),
            token_hash: digest(&token),
            deadline: Instant::now() + SESSION_TTL,
            expires_at: crate::repository::timestamp() + SESSION_TTL.as_millis() as u64,
            push: None,
        });
        self.pairing = None;
        self.persist();
        Ok(token)
    }

    pub fn authenticated(&self, browser: &Browser, token: &str) -> bool {
        self.active
            && self.session.as_ref().is_some_and(|session| {
                session.browser == *browser
                    && Instant::now() < session.deadline
                    && matches_secret(&session.token_hash, &digest(token))
            })
    }

    // The subscription belongs to the paired phone, so re-pairing or revoking drops it.
    pub fn push(&self) -> Option<&Subscription> {
        self.session
            .as_ref()
            .filter(|session| self.active && Instant::now() < session.deadline)?
            .push
            .as_ref()
    }

    pub fn set_push(&mut self, push: Option<Subscription>) {
        if let Some(session) = self.session.as_mut()
            && session.push != push
        {
            session.push = push;
            self.persist();
        }
    }

    // Only forgets the subscription the push service rejected, not a newer one.
    pub fn drop_push(&mut self, endpoint: &str) {
        if self.push().is_some_and(|push| push.endpoint == endpoint) {
            self.set_push(None);
        }
        self.devices.drop_push(endpoint);
    }

    /// Signs out every phone: the browser session and all registered devices.
    pub fn revoke(&mut self) -> Result<(), String> {
        self.revoke_session();
        self.forget_permissions();
        self.devices.clear()
    }

    fn revoke_session(&mut self) {
        self.forget();
        self.persist();
    }

    fn forget(&mut self) {
        self.session = None;
        self.pairing = None;
        self.forget_permissions();
    }

    pub fn forget_permissions(&mut self) {
        self.terminal = false;
        self.preview = None;
        self.epoch += 1;
    }

    pub fn terminal(&self) -> bool {
        self.terminal && self.paired()
    }

    pub fn set_terminal(&mut self, allowed: bool) -> Result<(), &'static str> {
        if allowed && !self.paired() {
            return Err("휴대폰을 먼저 연결하세요.");
        }
        if self.terminal != allowed {
            self.terminal = allowed;
            self.epoch += 1;
        }
        Ok(())
    }

    // Identifies the paired phone together with its terminal permission, so
    // shells opened under an earlier pairing or permission can be closed.
    pub fn terminal_epoch(&self) -> Option<u64> {
        self.terminal().then_some(self.epoch)
    }

    pub fn preview(&self) -> bool {
        self.preview.is_some() && self.paired()
    }

    pub fn set_preview(&mut self, allowed: bool) -> Result<(), &'static str> {
        if allowed && !self.paired() {
            return Err("휴대폰을 먼저 연결하세요.");
        }
        if allowed != self.preview.is_some() {
            self.preview = allowed.then(|| digest(&Uuid::new_v4().simple().to_string()));
        }
        Ok(())
    }

    /// A fresh cookie for the preview pages; earlier ones stop working.
    pub fn issue_preview_cookie(&mut self) -> Option<String> {
        if !self.preview() {
            return None;
        }
        let token = Uuid::new_v4().simple().to_string();
        self.preview = Some(digest(&token));
        Some(token)
    }

    /// Preview pages are served on other ports of the same Tailscale name, so they check
    /// the Tailscale login of the paired phone and their own cookie instead of the session.
    #[cfg(test)]
    pub fn preview_allows(&self, login: Option<&str>, cookie: Option<&str>) -> bool {
        self.preview_login(login) && self.preview_cookie(cookie)
    }

    pub fn preview_cookie(&self, cookie: Option<&str>) -> bool {
        self.active
            && self.preview()
            && cookie.zip(self.preview.as_deref()).is_some_and(|(cookie, hash)| matches_secret(hash, &digest(cookie)))
    }

    pub fn preview_login(&self, login: Option<&str>) -> bool {
        self.active
            && self.preview()
            && login.is_some_and(|login| {
                self.session
                    .as_ref()
                    .and_then(|session| session.browser.login.as_deref())
                    == Some(login.trim())
            })
    }

    // Stopping the server keeps the saved session so the bookmarked page
    // still works after the next start.
    pub fn shutdown(&mut self) {
        self.forget();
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

fn digest(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn matches_secret(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}
