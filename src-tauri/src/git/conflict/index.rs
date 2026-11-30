use crate::git::executor::git;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Seek};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(super) struct IndexLock {
    index: PathBuf,
    lock: PathBuf,
    file: File,
    temporary: Option<PathBuf>,
}

impl IndexLock {
    pub(super) async fn acquire(root: &Path, path_env: &OsStr) -> Result<Self, String> {
        let mut path = git(
            root,
            path_env,
            ["rev-parse", "--path-format=absolute", "--git-path", "index"],
        )
        .await?;
        if path.last() == Some(&b'\n') {
            path.pop();
        }
        let index = PathBuf::from(OsString::from_vec(path));
        let lock = index.with_file_name("index.lock");
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&lock)
            .map_err(|error| {
                if error.kind() == ErrorKind::AlreadyExists {
                    "The Git index is locked by another process. Retry after it finishes.".into()
                } else {
                    error.to_string()
                }
            })?;
        Ok(Self {
            index,
            lock,
            file,
            temporary: None,
        })
    }

    pub(super) fn copy_for_git(&mut self) -> Result<&Path, String> {
        let mut index = File::open(&self.index).map_err(|error| error.to_string())?;
        let temporary = self
            .index
            .with_file_name(format!("git-workspace-{}.index", Uuid::new_v4()));
        let mut copy = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)
            .map_err(|error| error.to_string())?;
        self.temporary = Some(temporary);
        io::copy(&mut index, &mut copy).map_err(|error| error.to_string())?;
        self.file
            .set_permissions(
                index
                    .metadata()
                    .map_err(|error| error.to_string())?
                    .permissions(),
            )
            .map_err(|error| error.to_string())?;
        Ok(self.temporary.as_deref().unwrap())
    }

    pub(super) fn prepare_publish(&mut self) -> Result<(), String> {
        let staged = self
            .temporary
            .as_ref()
            .ok_or("No conflict resolution has been prepared.")?;
        let mut staged = File::open(staged).map_err(|error| error.to_string())?;
        self.file.rewind().map_err(|error| error.to_string())?;
        io::copy(&mut staged, &mut self.file).map_err(|error| error.to_string())?;
        self.file.sync_all().map_err(|error| error.to_string())
    }

    fn owns_lock(&self) -> bool {
        let Ok(expected) = self.file.metadata() else {
            return false;
        };
        let Ok(actual) = fs::symlink_metadata(&self.lock) else {
            return false;
        };
        (expected.dev(), expected.ino()) == (actual.dev(), actual.ino())
    }

    pub(super) fn publish(&self) -> Result<(), String> {
        if !self.owns_lock() {
            return Err(
                "Another process replaced the Git index lock. Retry after it finishes.".into(),
            );
        }
        fs::rename(&self.lock, &self.index).map_err(|error| error.to_string())
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        if let Some(temporary) = &self.temporary {
            let _ = fs::remove_file(temporary);
            let _ = fs::remove_file(temporary.with_extension("index.lock"));
        }
        if self.owns_lock() {
            let _ = fs::remove_file(&self.lock);
        }
    }
}
