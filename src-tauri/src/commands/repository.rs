use crate::{
    repository::{self, RegisteredRepository, Repository},
    settings::STORE,
    state::Workspace,
    watcher,
};
use std::{path::Path, sync::Arc};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_store::StoreExt;

fn persist(app: &AppHandle, repositories: Vec<Repository>) -> Result<(), String> {
    let store = app.store(STORE).map_err(|e| e.to_string())?;
    store.set(
        "repositories",
        serde_json::to_value(repositories).map_err(|e| e.to_string())?,
    );
    store.save().map_err(|e| e.to_string())
}

pub fn restore(app: &AppHandle) -> Result<(), String> {
    let store = app.store(STORE).map_err(|e| e.to_string())?;
    let saved = store
        .get("repositories")
        .unwrap_or_else(|| serde_json::json!([]));
    let saved: Vec<Repository> = serde_json::from_value(saved).map_err(|e| e.to_string())?;
    let workspace = app.state::<Workspace>();
    for metadata in saved {
        let id = metadata.id.clone();
        let entry = Arc::new(RegisteredRepository::new(metadata));
        workspace
            .repositories
            .write()
            .unwrap()
            .insert(id, Arc::clone(&entry));
        if let Err(error) = watcher::attach(app, &entry) {
            tracing::debug!(%error, "repository watch registration");
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn repository_validate(
    state: State<'_, Workspace>,
    path: String,
) -> Result<Repository, String> {
    repository::discover(Path::new(&path), state.path_env()).await
}

#[tauri::command]
pub fn repository_list(state: State<'_, Workspace>) -> Vec<Repository> {
    let mut projects: Vec<_> = state
        .repositories
        .read()
        .unwrap()
        .values()
        .map(|entry| entry.snapshot())
        .collect();
    projects.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then_with(|| left.name.cmp(&right.name))
    });
    projects
}

#[tauri::command]
pub async fn repository_add(app: AppHandle, path: String) -> Result<Repository, String> {
    register(&app, Path::new(&path)).await
}

/// Adds the repository at `path` to the workspace, or refreshes it when already added.
pub async fn register(app: &AppHandle, path: &Path) -> Result<Repository, String> {
    let state = app.state::<Workspace>();
    let _registration = state.registration.lock().await;
    let mut metadata = repository::discover(path, state.path_env()).await?;
    let mut projects = repository_list(state.clone());
    let existing = projects
        .iter()
        .find(|entry| entry.root_path == metadata.root_path)
        .cloned();
    if let Some(existing) = existing {
        let entry = state.repository(&existing.id)?;
        if entry.snapshot().git_dir == metadata.git_dir
            && entry.snapshot().common_git_dir == metadata.common_git_dir
            && entry.watcher.lock().unwrap().is_some()
        {
            return Ok(existing);
        }
        metadata.id = existing.id;
        metadata.name = existing.name;
        metadata.created_at = existing.created_at;
        projects.retain(|entry| entry.id != metadata.id);
    }
    let entry = Arc::new(RegisteredRepository::new(metadata.clone()));
    watcher::attach(app, &entry)?;
    projects.push(metadata.clone());
    persist(app, projects)?;
    state
        .repositories
        .write()
        .unwrap()
        .insert(metadata.id.clone(), entry);
    let _ = app.emit("repository:changed", &metadata.id);
    Ok(metadata)
}

#[tauri::command]
pub async fn repository_remove(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
) -> Result<(), String> {
    let _registration = state.registration.lock().await;
    let mut projects = repository_list(state.clone());
    projects.retain(|entry| entry.id != repository_id);
    persist(&app, projects)?;
    let removed = state.repositories.write().unwrap().remove(&repository_id);
    if let Some(entry) = removed {
        entry.watcher.lock().unwrap().take();
    }
    state.terminals.close_repository(&repository_id);
    state.language_servers.close_repository(&repository_id);
    crate::ai::cancel(&repository_id);
    if let Some(manager) = app.try_state::<crate::orchestration::Manager>() {
        manager.cancel_repository(&repository_id);
    }
    let _ = app.emit("repository:changed", &repository_id);
    Ok(())
}

#[tauri::command]
pub async fn repository_rename(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    name: String,
) -> Result<Repository, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err("프로젝트 이름은 1~100자여야 합니다.".into());
    }
    let _registration = state.registration.lock().await;
    let repository = state.repository(&repository_id)?;
    let mut metadata = repository.snapshot();
    metadata.name = name.to_owned();
    let mut projects = repository_list(state.clone());
    projects.retain(|entry| entry.id != repository_id);
    projects.push(metadata.clone());
    persist(&app, projects)?;
    *repository.metadata.lock().unwrap() = metadata.clone();
    let _ = app.emit("repository:changed", &repository_id);
    Ok(metadata)
}

#[tauri::command]
pub fn repository_activate(
    state: State<'_, Workspace>,
    repository_id: Option<String>,
) -> Result<(), String> {
    if let Some(id) = &repository_id {
        let repository = state.repository(id)?;
        repository.metadata.lock().unwrap().last_opened_at = repository::timestamp();
    }
    *state.active.write().unwrap() = repository_id;
    Ok(())
}

#[tauri::command]
pub async fn repository_list_directory(
    state: State<'_, Workspace>,
    repository_id: String,
    path: String,
) -> Result<Vec<repository::files::DirectoryEntry>, String> {
    let root = state.repository(&repository_id)?.snapshot().root_path;
    tokio::task::spawn_blocking(move || repository::files::list_directory(&root, &path))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn repository_preview_file(
    state: State<'_, Workspace>,
    repository_id: String,
    path: String,
) -> Result<repository::files::FilePreview, String> {
    let root = state.repository(&repository_id)?.snapshot().root_path;
    tokio::task::spawn_blocking(move || repository::files::preview_file(&root, &path))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn repository_save_file(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    path: String,
    expected: String,
    text: String,
) -> Result<(), String> {
    super::git::mutate(&app, &state, &repository_id, false, |repo| async move {
        tokio::task::spawn_blocking(move || {
            repository::files::save_text_file(&repo.root_path, &path, &expected, &text)
        })
        .await
        .map_err(|error| error.to_string())?
    })
    .await
}

#[tauri::command]
pub fn repository_open_folder(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
) -> Result<(), String> {
    let root = state.repository(&repository_id)?.snapshot().root_path;
    app.opener()
        .open_path(root.to_string_lossy(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn repository_open_file(
    app: AppHandle,
    state: State<'_, Workspace>,
    repository_id: String,
    path: String,
    reveal: bool,
) -> Result<(), String> {
    let repo = state.repository(&repository_id)?.snapshot();
    let target = repository::file_for_open(&repo.root_path, &path)?;
    let opener = app.opener();
    if reveal {
        opener.reveal_item_in_dir(target).map_err(|e| e.to_string())
    } else {
        opener
            .open_path(target.to_string_lossy(), None::<&str>)
            .map_err(|e| e.to_string())
    }
}
