use crate::{
    context::AgentProvider,
    orchestration::{Launch, Manager, Task},
    state::Workspace,
};
use serde::Deserialize;
use std::path::PathBuf;
use tauri::{AppHandle, State};

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ReviewDeliveryTarget {
    Existing {
        task_id: String,
        provider: AgentProvider,
    },
    New {
        provider: AgentProvider,
    },
    Auto,
}

#[tauri::command]
pub async fn deliver_diff_review(
    app: AppHandle,
    state: State<'_, Workspace>,
    manager: State<'_, Manager>,
    repository_id: String,
    worktree_path: PathBuf,
    prompt: String,
    target: ReviewDeliveryTarget,
) -> Result<Task, String> {
    let _registration = state.registration.lock().await;
    let repo = state.repository(&repository_id)?.snapshot();
    if repo.root_path != worktree_path {
        return Err("리뷰의 Worktree가 등록된 프로젝트와 일치하지 않습니다.".into());
    }
    if state.terminals.has_agent_in(&repo.root_path) || manager.reserves(&repo.root_path) {
        return Err(
            "같은 Worktree의 Agent가 작업 중입니다. 작업이 끝난 뒤 다시 시도하세요.".into(),
        );
    }

    let provider = match target {
        ReviewDeliveryTarget::Existing { task_id, provider } => {
            return manager.resume_review(
                &app,
                &repo.id,
                &repo.root_path,
                &task_id,
                provider,
                prompt,
            );
        }
        ReviewDeliveryTarget::New { provider } => Some(provider),
        ReviewDeliveryTarget::Auto => {
            if manager.settings().enabled_providers.is_empty() {
                return Err("설정에서 사용할 Agent를 선택하세요.".into());
            }
            None
        }
    };

    let task =
        manager.create_with_provider(&app, repo.id, repo.root_path, Some(&prompt), provider)?;
    manager.start(
        &app,
        &task.repository_id,
        &task.id,
        Launch {
            provider,
            disable_automatic_failover: provider.is_some(),
            ..Launch::default()
        },
        None,
        Vec::new(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn existing_review_destination_requires_an_explicit_provider_and_task_id() {
        let input = json!({"type":"existing", "taskId":"review-task", "provider":"cursor"});
        assert!(matches!(
            serde_json::from_value::<ReviewDeliveryTarget>(input).unwrap(),
            ReviewDeliveryTarget::Existing { task_id, provider: AgentProvider::Cursor }
                if task_id == "review-task"
        ));
        let missing_provider = json!({"type":"existing", "taskId":"review-task"});
        assert!(serde_json::from_value::<ReviewDeliveryTarget>(missing_provider).is_err());
    }
}
