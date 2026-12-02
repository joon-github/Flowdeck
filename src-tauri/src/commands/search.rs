use crate::{
    git::search::{self, TextQuery, TextSearch},
    state::Workspace,
};
use tauri::State;

#[tauri::command]
pub async fn search_files(state: State<'_, Workspace>, repository_id: String) -> Result<Vec<String>, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    search::files(&repo.root_path, state.path_env()).await
}

#[tauri::command]
pub async fn search_text(
    state: State<'_, Workspace>,
    repository_id: String,
    query: TextQuery,
) -> Result<TextSearch, String> {
    let repo = state.repository(&repository_id)?.snapshot();
    search::text(&repo.root_path, state.path_env(), &query).await
}
