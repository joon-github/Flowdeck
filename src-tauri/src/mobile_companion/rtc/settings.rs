use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::Url;

/// What the mobile connection should look like at the next start. Stopping it on purpose is
/// saved before anything closes, so a restart never turns it back on by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<String>,
    #[serde(default)]
    pub direct_only: bool,
}

pub struct SettingsStore {
    file: Option<PathBuf>,
    current: Settings,
}

impl SettingsStore {
    pub fn load(file: Option<PathBuf>) -> Self {
        let saved = file
            .as_ref()
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|bytes| serde_json::from_slice::<Settings>(&bytes).ok());
        // The build's default address applies until the person saves settings of their own,
        // so clearing the address on purpose is kept.
        let mut current = saved.unwrap_or_else(|| Settings {
            web: option_env!("FLOWDECK_MOBILE_WEB").and_then(|web| web_origin(web).ok()),
            ..Settings::default()
        });
        if current.web.as_deref().is_some_and(|web| web_origin(web).is_err()) {
            current.web = None;
        }
        Self { file, current }
    }

    pub fn get(&self) -> &Settings {
        &self.current
    }

    pub fn update(&mut self, edit: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
        let mut next = self.current.clone();
        edit(&mut next);
        if next == self.current {
            return Ok(next);
        }
        if let Some(file) = &self.file {
            if let Some(parent) = file.parent() {
                crate::orchestration::private_dir(parent)?;
            }
            let bytes = serde_json::to_vec(&next).map_err(|error| error.to_string())?;
            crate::orchestration::atomic_write(file, &bytes)?;
        }
        self.current = next.clone();
        Ok(next)
    }
}

/// The mobile web app's address: HTTPS, or plain HTTP on this Mac for a local relay under test.
pub fn web_origin(input: &str) -> Result<String, String> {
    let error = "모바일 웹 주소는 https://로 시작하는 주소여야 합니다.";
    if input.len() > 300 {
        return Err(error.into());
    }
    let url = Url::parse(input.trim()).map_err(|_| error)?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if !(url.scheme() == "https" || url.scheme() == "http" && local)
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(error.into());
    }
    Ok(url.origin().ascii_serialization())
}

/// A WebSocket address the relay's `config.json` names; secure unless the relay runs on this Mac.
pub fn socket_url(input: &str) -> Option<String> {
    let url = Url::parse(input).ok()?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    (url.scheme() == "wss" || url.scheme() == "ws" && local)
        .then(|| url.to_string())
        .filter(|_| url.username().is_empty() && url.password().is_none() && url.fragment().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_https_or_a_local_http_web_address() {
        assert_eq!(web_origin("https://m.example.com/").unwrap(), "https://m.example.com");
        assert_eq!(web_origin("http://127.0.0.1:8080").unwrap(), "http://127.0.0.1:8080");
        for bad in ["http://m.example.com", "https://m.example.com/app", "https://u:p@m.example.com", "ftp://x"] {
            assert!(web_origin(bad).is_err(), "{bad}");
        }
        assert!(socket_url("wss://s.example.com/signal").is_some());
        assert!(socket_url("ws://127.0.0.1:8081/signal").is_some());
        assert!(socket_url("ws://s.example.com/signal").is_none());
    }

    #[test]
    fn saves_settings_before_reporting_them() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("settings.json");
        let mut store = SettingsStore::load(Some(file.clone()));
        store
            .update(|settings| {
                settings.enabled = true;
                settings.web = Some("https://m.example.com".into());
            })
            .unwrap();
        let restored = SettingsStore::load(Some(file));
        assert!(restored.get().enabled);
        assert_eq!(restored.get().web.as_deref(), Some("https://m.example.com"));
    }
}
