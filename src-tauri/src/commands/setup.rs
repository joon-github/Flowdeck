use crate::{
    context::AgentProvider,
    setup::{self, Action, AgentCheck, Jobs},
    state::Workspace,
};
use std::path::PathBuf;
use tauri::{AppHandle, State};

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .unwrap_or_else(std::env::temp_dir)
}

#[tauri::command]
pub async fn setup_check(state: State<'_, Workspace>) -> Result<Vec<AgentCheck>, String> {
    Ok(setup::check(state.path_env(), &home()).await)
}

/// Installs or signs in to an Agent CLI with its fixed command; `false` when the command failed.
#[tauri::command]
pub async fn setup_run(
    app: AppHandle,
    state: State<'_, Workspace>,
    jobs: State<'_, Jobs>,
    provider: AgentProvider,
    action: Action,
) -> Result<bool, String> {
    setup::run(&app, &jobs, provider, action, state.path_env(), &home()).await
}

#[tauri::command]
pub fn setup_cancel(jobs: State<'_, Jobs>, provider: AgentProvider) {
    jobs.cancel(provider);
}
