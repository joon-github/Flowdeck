use crate::{ai, state::Workspace};
use tauri::State;

#[tauri::command]
pub async fn ai_generate_commit_message(
    state: State<'_, Workspace>,
    repository_id: String,
    request: ai::GenerateRequest,
) -> Result<ai::GenerateResponse, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    let path_env = state.path_env().to_os_string();
    ai::generate(&repo.root_path, &path_env, &repository_id, request).await
}

#[tauri::command]
pub fn ai_cancel_commit_message(repository_id: String) {
    ai::cancel(&repository_id);
}

#[tauri::command]
pub fn ai_clear_cooldown(provider: Option<String>) {
    ai::clear_cooldown(provider.as_deref());
}
