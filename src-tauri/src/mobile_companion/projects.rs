//! Finds the Git repositories under the folders the user shared with the phone.

use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

pub const ID_PREFIX: &str = "folder-";
const MAX_DEPTH: usize = 4;
const MAX_REPOSITORIES: usize = 300;
const MAX_DIRECTORIES: usize = 20_000;
const CACHE_TTL: Duration = Duration::from_secs(30);
const SKIPPED: &[&str] = &["node_modules", "target", "vendor", "dist", "build", "Library"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    /// Path below the shared folder, shown instead of the full local path.
    pub name: String,
    pub path: PathBuf,
}

/// Walks each folder breadth-first without following links, stopping at every
/// repository it finds so nested checkouts and submodules are not listed.
pub fn scan(roots: &[PathBuf]) -> Vec<Found> {
    let mut found = Vec::new();
    let mut visited = 0;
    for root in roots {
        let Ok(root) = root.canonicalize() else { continue };
        let label = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut queue = VecDeque::from([(root.clone(), 0)]);
        while let Some((directory, depth)) = queue.pop_front() {
            visited += 1;
            if visited > MAX_DIRECTORIES || found.len() >= MAX_REPOSITORIES {
                return found;
            }
            if directory.join(".git").symlink_metadata().is_ok() {
                let relative = directory.strip_prefix(&root).unwrap_or(&directory);
                let name = if relative.as_os_str().is_empty() {
                    label.clone()
                } else {
                    relative.to_string_lossy().into_owned()
                };
                if !found.iter().any(|item: &Found| item.path == directory) {
                    found.push(Found { id: id_for(&directory), name, path: directory });
                }
                continue;
            }
            if depth == MAX_DEPTH {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&directory) else { continue };
            let mut children: Vec<_> = entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .filter(|entry| {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    !name.starts_with('.') && !SKIPPED.contains(&name.as_ref())
                })
                .map(|entry| entry.path())
                .collect();
            children.sort();
            queue.extend(children.into_iter().map(|child| (child, depth + 1)));
        }
    }
    found
}

fn id_for(path: &Path) -> String {
    let digest = Sha256::digest(path.as_os_str().as_encoded_bytes());
    let hex: String = digest[..12].iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{ID_PREFIX}{hex}")
}

type Scan = (Instant, Vec<PathBuf>, Vec<Found>);

/// Rescanning on every overview poll would walk the disk every few seconds.
pub fn cached(roots: &[PathBuf]) -> Vec<Found> {
    static CACHE: Mutex<Option<Scan>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap();
    if let Some((at, cached_roots, found)) = cache.as_ref()
        && cached_roots == roots
        && at.elapsed() < CACHE_TTL
    {
        return found.clone();
    }
    let found = scan(roots);
    *cache = Some((Instant::now(), roots.to_vec(), found.clone()));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn finds_repositories_below_the_shared_folders_only() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("projects");
        for path in ["app/.git", "team/api/.git", "team/api/nested/.git", ".hidden/x/.git", "node_modules/y/.git", "a/b/c/d/e/.git"] {
            fs::create_dir_all(root.join(path)).unwrap();
        }
        fs::create_dir_all(root.join("worktree")).unwrap();
        fs::write(root.join("worktree/.git"), "gitdir: elsewhere").unwrap();
        fs::create_dir_all(directory.path().join("outside/.git")).unwrap();

        let found = scan(&[root.clone(), root.join("missing")]);
        let names: Vec<_> = found.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, ["app", "worktree", "team/api"]);
        let canonical = root.canonicalize().unwrap();
        assert_eq!(found[0].path, canonical.join("app"));
        assert!(found[0].id.starts_with(ID_PREFIX) && found[0].id.len() == ID_PREFIX.len() + 24);
        assert_ne!(found[0].id, found[1].id);
        assert_eq!(scan(&[root.join("app")])[0].name, "app", "a shared repository lists itself");
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_links_out_of_the_shared_folder() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("projects");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(directory.path().join("private/.git")).unwrap();
        std::os::unix::fs::symlink(directory.path().join("private"), root.join("link")).unwrap();
        assert!(scan(&[root]).is_empty());
    }
}
