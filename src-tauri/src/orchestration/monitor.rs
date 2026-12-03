use super::{Manager, model::Usage};
use crate::{context::AgentProvider, repository::timestamp, state::Workspace};
use std::{collections::HashMap, time::Duration};
use tauri::{AppHandle, Manager as _};
use tauri_plugin_notification::NotificationExt;
use tokio::time::{MissedTickBehavior, interval};

pub(super) fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let manager = app.state::<Manager>();
        let workspace = app.state::<Workspace>();
        let refresh = async {
            let mut ticks = interval(Duration::from_secs(30));
            ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = ticks.tick() => {}
                    _ = manager.usage_refresh_due.notified() => {}
                }
                if manager.inner.lock().unwrap().shutting_down {
                    break;
                }
                if let Err(error) = manager
                    .refresh_account_usage(&app, workspace.path_env())
                    .await
                {
                    tracing::warn!(%error, "agent usage refresh");
                }
            }
        };
        let notifications = async {
            let mut tracker = Tracker::default();
            tracker.update(&manager.status(), timestamp());
            let mut ticks = interval(Duration::from_secs(1));
            ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                if manager.inner.lock().unwrap().shutting_down {
                    break;
                }
                let alerts = tracker.update(&manager.status(), timestamp());
                let enabled = manager.settings().notifications.usage;
                for alert in alerts {
                    let (title, body) = match alert {
                        Alert::Exhausted(label) => {
                            ("Agent 사용량 소진", format!("{label}을 모두 사용했습니다."))
                        }
                        Alert::ResetDue(label) => {
                            manager.usage_refresh_due.notify_one();
                            (
                                "Agent 사용량 초기화 시각",
                                format!("{label}의 예정된 초기화 시각입니다."),
                            )
                        }
                    };
                    if !enabled {
                        continue;
                    }
                    crate::mobile_companion::alert(&app, title, &body);
                    super::webhook::post(&app, title, &body);
                    if let Err(error) = show(&app, title, &body) {
                        tracing::warn!(%error, "agent usage notification");
                    }
                }
            }
        };
        tokio::join!(refresh, notifications);
    });
}

/// Alerts the paired phone and the chat webhook, and shows an OS notification unless a Flowdeck window
/// already has focus: someone at the Mac sees the window, the phone may be elsewhere.
pub(crate) fn notify(app: &AppHandle, title: &str, body: &str) {
    let body: String = crate::context::redact(body).chars().take(180).collect();
    crate::mobile_companion::alert(app, title, &body);
    super::webhook::post(app, title, &body);
    if app
        .webview_windows()
        .values()
        .any(|window| window.is_focused().unwrap_or(false))
    {
        return;
    }
    if let Err(error) = show(app, title, &body) {
        tracing::warn!(%error, "agent notification");
    }
}

pub(crate) fn show(app: &AppHandle, title: &str, body: &str) -> Result<(), String> {
    app.notification()
        .builder()
        .title(title)
        .body(body)
        .show()
        .map_err(|error| error.to_string())
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Alert {
    Exhausted(String),
    ResetDue(String),
}

type QuotaKey = (AgentProvider, Option<String>, String);

#[derive(Default)]
pub(super) struct Tracker {
    windows: HashMap<QuotaKey, Period>,
}

#[derive(Default)]
struct Period {
    reset_at: Option<u64>,
    exhausted_sent: bool,
    reset_sent: bool,
}

impl Tracker {
    pub fn update(&mut self, statuses: &[Usage], now: u64) -> Vec<Alert> {
        let mut alerts = Vec::new();
        let mut next = HashMap::new();
        for status in statuses {
            let agent = match status.provider {
                AgentProvider::Claude => "Claude Code",
                AgentProvider::Codex => "Codex",
                AgentProvider::Cursor => "Cursor",
            };
            for window in &status.windows {
                let key = (
                    status.provider,
                    status.account_scope_id.clone(),
                    window.id.clone(),
                );
                let label = match &window.model_id {
                    Some(model) => format!("{agent} {model} {}", window.label),
                    None => format!("{agent} {}", window.label),
                };
                let mut period = self.windows.remove(&key).unwrap_or_default();
                if !period.reset_sent && period.reset_at.is_some_and(|reset| reset <= now) {
                    alerts.push(Alert::ResetDue(label.clone()));
                    period.reset_sent = true;
                }
                if period.reset_at != window.reset_at {
                    period = Period {
                        reset_at: window.reset_at,
                        ..Period::default()
                    };
                }
                let active = window.reset_at.is_none_or(|reset| reset > now);
                if active && window.exhausted && !period.exhausted_sent {
                    alerts.push(Alert::Exhausted(label));
                    period.exhausted_sent = true;
                }
                if window.reset_at.is_none() && !window.exhausted {
                    period.exhausted_sent = false;
                }
                if !active {
                    period.reset_sent = true;
                }
                next.insert(key, period);
            }
        }
        self.windows = next;
        alerts
    }
}
