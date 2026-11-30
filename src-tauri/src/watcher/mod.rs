use crate::{git, repository::RegisteredRepository, state::Workspace};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{AppHandle, Manager};

const MAX_PATHS: usize = 128;

#[derive(Default)]
struct Batch {
    metadata: bool,
    paths: HashSet<PathBuf>,
}

fn metadata_path(path: &Path, git_dir: &Path) -> Option<bool> {
    let suffix = path.strip_prefix(git_dir).ok()?;
    let first = suffix.components().next()?.as_os_str().to_str()?;
    if first == "logs" {
        return Some(suffix == Path::new("logs/refs/stash"));
    }
    if first == "worktrees" {
        return Some(suffix.components().count() <= 2);
    }
    Some(matches!(
        first,
        "index"
            | "HEAD"
            | "refs"
            | "packed-refs"
            | "config"
            | "MERGE_HEAD"
            | "CHERRY_PICK_HEAD"
            | "REBASE_HEAD"
            | "rebase-merge"
            | "rebase-apply"
    ))
}

fn record_event(event: Event, root: &Path, git_dir: &Path, common: &Path, batch: &mut Batch) {
    if event.need_rescan() {
        batch.metadata = true;
    }
    if matches!(event.kind, EventKind::Access(_)) {
        return;
    }
    for path in event.paths {
        if let Some(relevant) =
            metadata_path(&path, git_dir).or_else(|| metadata_path(&path, common))
        {
            batch.metadata |= relevant;
        } else if let Ok(relative) = path.strip_prefix(root) {
            if batch.paths.len() >= MAX_PATHS {
                batch.metadata = true;
            } else if relative.components().next().is_some() {
                batch.paths.insert(relative.to_owned());
            }
        }
    }
}

pub fn attach(app: &AppHandle, repository: &Arc<RegisteredRepository>) -> Result<(), String> {
    let metadata = repository.snapshot();
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let overflow = Arc::new(AtomicBool::new(false));
    let overflow_sender = Arc::clone(&overflow);
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        if tx.try_send(event).is_err() {
            overflow_sender.store(true, Ordering::Release);
        }
    })
    .map_err(|e| e.to_string())?;
    watcher
        .watch(&metadata.root_path, RecursiveMode::Recursive)
        .map_err(|e| e.to_string())?;
    for (index, git_dir) in [&metadata.git_dir, &metadata.common_git_dir]
        .into_iter()
        .enumerate()
    {
        if git_dir.starts_with(&metadata.root_path) || (index == 1 && git_dir == &metadata.git_dir)
        {
            continue;
        }
        watcher
            .watch(git_dir, RecursiveMode::NonRecursive)
            .map_err(|e| e.to_string())?;
        for (directory, recursion) in [
            ("refs", RecursiveMode::Recursive),
            ("logs/refs", RecursiveMode::NonRecursive),
            ("worktrees", RecursiveMode::NonRecursive),
        ] {
            let path = git_dir.join(directory);
            if path.is_dir() {
                watcher.watch(&path, recursion).map_err(|e| e.to_string())?;
            }
        }
    }
    let app = app.clone();
    let repository_weak: Weak<RegisteredRepository> = Arc::downgrade(repository);
    tauri::async_runtime::spawn(async move {
        while let Some(event) = rx.recv().await {
            let mut batch = Batch::default();
            let add = |event: notify::Result<Event>, batch: &mut Batch| match event {
                Ok(event) => record_event(
                    event,
                    &metadata.root_path,
                    &metadata.git_dir,
                    &metadata.common_git_dir,
                    batch,
                ),
                Err(_) => batch.metadata = true,
            };
            add(event, &mut batch);
            let state = app.state::<Workspace>();
            let active = state.active.read().unwrap().as_deref() == Some(&metadata.id);
            let delay = Duration::from_millis(if active { 300 } else { 550 });
            let first = tokio::time::Instant::now();
            let mut deadline = first + delay;
            loop {
                match tokio::time::timeout_at(deadline, rx.recv()).await {
                    Ok(Some(event)) => {
                        add(event, &mut batch);
                        let now = tokio::time::Instant::now();
                        if now >= first + Duration::from_secs(1) {
                            break;
                        }
                        if batch.metadata || !batch.paths.is_empty() {
                            deadline = (now + delay).min(first + Duration::from_secs(1));
                        }
                    }
                    _ => break,
                }
            }
            let Some(repository) = repository_weak.upgrade() else {
                break;
            };
            if overflow.swap(false, Ordering::AcqRel) {
                batch.metadata = true;
            }
            if !batch.metadata {
                let paths: Vec<_> = batch.paths.into_iter().collect();
                if paths.is_empty()
                    || git::check_ignored(&metadata.root_path, state.path_env(), &paths)
                        .await
                        .unwrap_or(false)
                {
                    continue;
                }
            }
            let _ = state.refresh(&repository, &app).await;
        }
    });
    *repository.watcher.lock().unwrap() = Some(watcher);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::ModifyKind;
    use std::{ffi::OsString, process::Command};

    #[test]
    fn classifies_worktree_changes_and_skips_object_writes() {
        let root = Path::new("/workspace/tree");
        let common = Path::new("/workspace/main/.git");
        let git_dir = common.join("worktrees/tree");
        let mut batch = Batch::default();
        let event = Event::new(EventKind::Modify(ModifyKind::Any))
            .add_path(common.join("objects/ab/cdef"))
            .add_path(root.join("src/한글 파일.ts"));
        record_event(event, root, &git_dir, common, &mut batch);
        assert!(!batch.metadata);
        assert!(batch.paths.contains(Path::new("src/한글 파일.ts")));
        let index = Event::new(EventKind::Modify(ModifyKind::Any)).add_path(git_dir.join("index"));
        record_event(index, root, &git_dir, common, &mut batch);
        assert!(batch.metadata);
    }

    #[test]
    fn tracks_stash_reflog_and_worktree_registration_without_sibling_index_updates() {
        let git_dir = Path::new("/workspace/main/.git");
        for changed in ["logs/refs/stash", "worktrees/next"] {
            assert_eq!(metadata_path(&git_dir.join(changed), git_dir), Some(true));
        }
        for changed in ["logs/HEAD", "worktrees/next/index"] {
            assert_eq!(metadata_path(&git_dir.join(changed), git_dir), Some(false));
        }
    }

    #[tokio::test]
    async fn real_filesystem_events_reach_git_status() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        assert!(
            Command::new("git")
                .arg("init")
                .current_dir(&root)
                .output()
                .unwrap()
                .status
                .success()
        );
        let git_dir = root.join(".git");
        let (send, receive) = std::sync::mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |event| {
            let _ = send.send(event);
        })
        .unwrap();
        watcher.watch(&root, RecursiveMode::Recursive).unwrap();
        let changed = PathBuf::from("파일 이름.txt");
        std::fs::write(root.join(&changed), "changed\n").unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        let mut batch = Batch::default();
        while !batch.paths.contains(&changed) {
            let event: notify::Result<Event> = receive
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .unwrap();
            record_event(event.unwrap(), &root, &git_dir, &git_dir, &mut batch);
        }
        let path = std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin"));
        let status = git::status(&root, &path, "sample", 1).await.unwrap();
        assert_eq!(status.untracked[0].path, "파일 이름.txt");
    }
}
