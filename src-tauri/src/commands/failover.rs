use crate::{
    context::AgentProvider,
    orchestration::{
        ImageInput, Launch, Manager, ModelOption, Settings, Stop, StoredOutput, Task, Usage, WebhookTarget,
        send_webhook, show_notification,
    },
    state::Workspace,
};
use tauri::{AppHandle, State};
use std::collections::BTreeMap;

#[tauri::command]
pub fn failover_get_settings(manager: State<'_, Manager>) -> Settings {
    manager.settings()
}

#[tauri::command]
pub fn failover_update_settings(
    manager: State<'_, Manager>,
    settings: Settings,
    confirmed: bool,
) -> Result<(), String> {
    manager.update_settings(settings, confirmed)
}

/// Waits before showing the notification so the user can bring another app to the front;
/// macOS keeps banners from the frontmost app out of view.
#[tauri::command]
pub async fn notification_test(app: AppHandle, delay_seconds: u64) -> Result<(), String> {
    if delay_seconds > 10 {
        return Err("알림 대기 시간은 10초 이하여야 합니다.".into());
    }
    tokio::time::sleep(std::time::Duration::from_secs(delay_seconds)).await;
    show_notification(
        &app,
        "Flowdeck 알림 테스트",
        "이 알림이 보이면 OS 알림이 정상적으로 동작합니다.",
    )
}

#[tauri::command]
pub async fn notification_test_webhook(
    url: String,
    accept: Option<String>,
    content_type: Option<String>,
) -> Result<(), String> {
    send_webhook(
        &WebhookTarget::new(&url, accept.as_deref(), content_type.as_deref())?,
        "알림 테스트",
        "이 메시지가 보이면 Flowdeck 웹훅 알림이 정상적으로 동작합니다.",
    )
    .await
}

#[tauri::command]
pub fn failover_get_agent_status(manager: State<'_, Manager>) -> Vec<Usage> {
    manager.status()
}

/// A file sent with a message, as a data URL the task pane can show.
#[tauri::command]
pub fn failover_read_attachment(
    manager: State<'_, Manager>,
    repository_id: String,
    task_id: String,
    id: String,
) -> Result<String, String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (mime, bytes) = manager.upload(&repository_id, &task_id, &id)?;
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

#[tauri::command]
pub async fn failover_list_models(
    state: State<'_, Workspace>,
    manager: State<'_, Manager>,
    provider: AgentProvider,
) -> Result<Vec<ModelOption>, String> {
    manager.models(provider, state.path_env()).await
}

#[tauri::command]
pub async fn failover_refresh_agent_status(
    app: AppHandle,
    state: State<'_, Workspace>,
    manager: State<'_, Manager>,
    repository_id: Option<String>,
) -> Result<Vec<Usage>, String> {
    if let Some(id) = repository_id {
        state.repository(&id)?;
    }
    manager.refresh_account_usage(&app, state.path_env()).await
}

#[tauri::command]
pub fn failover_list_tasks(
    state: State<'_, Workspace>,
    manager: State<'_, Manager>,
    repository_id: String,
) -> Result<Vec<Task>, String> {
    state.repository(&repository_id)?;
    Ok(manager.tasks(&repository_id))
}

#[tauri::command]
pub async fn failover_create_task(
    app: AppHandle,
    state: State<'_, Workspace>,
    manager: State<'_, Manager>,
    repository_id: String,
    prompt: Option<String>,
    provider: Option<AgentProvider>,
    model: Option<String>,
) -> Result<Task, String> {
    let _registration = state.registration.lock().await;
    create_registered_task(
        &app,
        &state,
        &manager,
        &repository_id,
        prompt.as_deref(),
        provider,
        TaskStart {
            model,
            ..TaskStart::default()
        },
    )
}

/// What the first run of a new task starts with besides its prompt.
#[derive(Default)]
pub(crate) struct TaskStart {
    pub model: Option<String>,
    pub images: Vec<ImageInput>,
    pub mobile: bool,
}

pub(crate) fn create_registered_task(
    app: &AppHandle,
    state: &Workspace,
    manager: &Manager,
    repository_id: &str,
    prompt: Option<&str>,
    provider: Option<AgentProvider>,
    start: TaskStart,
) -> Result<Task, String> {
    if start.model.is_some() && provider.is_none() {
        return Err("모델을 고르려면 먼저 Agent를 선택하세요.".into());
    }
    let repo = state.repository(repository_id)?.snapshot();
    if prompt.is_some() && state.terminals.has_agent_in(&repo.root_path) {
        return Err("같은 Worktree에서 실행 중인 Agent 터미널을 먼저 닫으세요.".into());
    }
    if prompt.is_some() && manager.reserves(&repo.root_path) {
        return Err("이 Worktree에서 실행 중인 Auto Agent 작업을 먼저 일시 중지하세요.".into());
    }
    let task = manager.create_with_provider(app, repo.id, repo.root_path, prompt, provider)?;
    if prompt.is_some() {
        manager.start(
            app,
            &task.repository_id,
            &task.id,
            Launch {
                model: start.model,
                mobile_prompt: start.mobile,
                ..Launch::default()
            },
            None,
            start.images,
        )
    } else {
        Ok(task)
    }
}

#[tauri::command]
pub async fn failover_resume(
    app: AppHandle,
    state: State<'_, Workspace>,
    manager: State<'_, Manager>,
    repository_id: String,
    task_id: String,
    launch: Launch,
    followup: Option<String>,
    images: Option<Vec<ImageInput>>,
) -> Result<Task, String> {
    let _registration = state.registration.lock().await;
    let repo = state.repository(&repository_id)?.snapshot();
    if state.terminals.has_agent_in(&repo.root_path) {
        return Err("같은 Worktree에서 실행 중인 Agent 터미널을 먼저 닫으세요.".into());
    }
    manager.start(
        &app,
        &repository_id,
        &task_id,
        Launch {
            manual: true,
            ..launch
        },
        followup,
        images.unwrap_or_default(),
    )
}

#[tauri::command]
pub fn failover_pause(
    app: AppHandle,
    manager: State<'_, Manager>,
    repository_id: String,
    task_id: String,
) -> Result<(), String> {
    manager.stop(&app, &repository_id, &task_id, Stop::Pause)
}

#[tauri::command]
pub fn failover_cancel(
    app: AppHandle,
    manager: State<'_, Manager>,
    repository_id: String,
    task_id: String,
) -> Result<(), String> {
    manager.stop(&app, &repository_id, &task_id, Stop::Cancel)
}

#[tauri::command]
pub fn failover_switch_agent(
    app: AppHandle,
    manager: State<'_, Manager>,
    repository_id: String,
    task_id: String,
    provider: AgentProvider,
) -> Result<(), String> {
    manager.stop(&app, &repository_id, &task_id, Stop::Switch(provider))
}

#[tauri::command]
pub fn failover_read_output(
    state: State<'_, Workspace>,
    manager: State<'_, Manager>,
    repository_id: String,
    task_id: String,
) -> Result<Vec<StoredOutput>, String> {
    state.repository(&repository_id)?;
    manager.output(&repository_id, &task_id)
}

#[tauri::command]
pub fn failover_read_context(
    manager: State<'_, Manager>,
    repository_id: String,
    task_id: String,
    handoff_id: String,
) -> Result<String, String> {
    manager.context(&repository_id, &task_id, &handoff_id)
}

#[tauri::command]
pub fn failover_delete_task(
    app: AppHandle,
    manager: State<'_, Manager>,
    repository_id: String,
    task_id: String,
    confirmed: bool,
) -> Result<(), String> {
    manager.delete_confirmed(&app, &repository_id, &task_id, confirmed)
}

#[tauri::command]
pub fn failover_set_task_automation(
    app: AppHandle,
    manager: State<'_, Manager>,
    repository_id: String,
    task_id: String,
    enabled: bool,
) -> Result<(), String> {
    manager.set_task_automation(&app, &repository_id, &task_id, enabled)
}

#[tauri::command]
pub fn failover_list_approvals(
    state: State<'_, Workspace>,
    manager: State<'_, Manager>,
    repository_id: String,
) -> Result<crate::orchestration::ApprovalList, String> {
    state.repository(&repository_id)?;
    Ok(manager.pending_approvals(&repository_id))
}

#[tauri::command]
pub fn failover_answer_approval(
    app: AppHandle,
    manager: State<'_, Manager>,
    repository_id: String,
    task_id: String,
    approval_id: String,
    allow: bool,
    for_session: Option<bool>,
) -> Result<(), String> {
    manager.answer_approval(
        &app,
        &repository_id,
        &task_id,
        &approval_id,
        allow,
        for_session.unwrap_or_default(),
    )
}

#[tauri::command]
pub fn failover_answer_question(
    app: AppHandle,
    manager: State<'_, Manager>,
    repository_id: String,
    task_id: String,
    request_id: String,
    answers: BTreeMap<String, Vec<String>>,
) -> Result<(), String> {
    manager.answer_question(&app, &repository_id, &task_id, &request_id, answers)
}
