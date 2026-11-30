use super::{OUTPUT_LIMIT, STALE_STASH, execute, rev_path};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub(super) async fn files_location(root: &Path, path_env: &OsStr) -> Result<PathBuf, String> {
    let config = execute(
        root,
        path_env,
        ["config", "--local", "--get", "extensions.refStorage"],
        None,
        OUTPUT_LIMIT,
    )
    .await?;
    if config.status.code() != Some(1) && config.success()?.strip_suffix(b"\n") != Some(b"files") {
        return Err("Removing stash entries in this repository’s reference format requires Git’s terminal command.".into());
    }
    rev_path(root, path_env, "--git-common-dir").await
}

pub(super) async fn drop(
    common_dir: PathBuf,
    selector: String,
    hash: String,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || drop_locked(&common_dir, &selector, hash.as_bytes()))
        .await
        .map_err(|error| error.to_string())?
}

fn drop_locked(common_dir: &Path, selector: &str, hash: &[u8]) -> Result<(), String> {
    let index: usize = selector
        .strip_prefix("stash@{")
        .and_then(|selector| selector.strip_suffix('}'))
        .and_then(|index| index.parse().ok())
        .filter(|index| selector == format!("stash@{{{index}}}"))
        .ok_or(STALE_STASH)?;
    if !valid_hash(hash) {
        return Err(STALE_STASH.into());
    }

    let reference = common_dir.join("refs/stash");
    let reflog = common_dir.join("logs/refs/stash");
    // Git holds the ref lock across reflog changes, so the verified selector cannot shift.
    let mut reference_lock = LockFile::acquire(&reference).map_err(lock_error)?;
    let log = read_optional(&reflog)
        .map_err(io_error)?
        .ok_or(STALE_STASH)?;
    let mut records = log
        .split_inclusive(|byte| *byte == b'\n')
        .collect::<Vec<_>>();
    let selected = records
        .len()
        .checked_sub(index)
        .and_then(|position| position.checked_sub(1))
        .filter(|&position| record_hash(records[position]) == Some(hash))
        .ok_or(STALE_STASH)?;
    let top = record_hash(records.last().ok_or(STALE_STASH)?).ok_or(STALE_STASH)?;
    let loose = read_optional(&reference).map_err(io_error)?;
    if loose
        .as_deref()
        .is_some_and(|value| value.strip_suffix(b"\n") != Some(top))
    {
        return Err(STALE_STASH.into());
    }

    let removed_top = selected == records.len() - 1;
    records.remove(selected);
    if records.is_empty() {
        let packed = common_dir.join("packed-refs");
        let mut packed_lock = LockFile::acquire(&packed).map_err(lock_error)?;
        if let Some(bytes) = read_optional(&packed).map_err(io_error)? {
            let mut discard_peel = false;
            let mut found = false;
            for line in bytes.split_inclusive(|byte| *byte == b'\n') {
                if line
                    .strip_suffix(b"\n")
                    .unwrap_or(line)
                    .ends_with(b" refs/stash")
                {
                    found = true;
                    discard_peel = true;
                    continue;
                }
                if std::mem::take(&mut discard_peel) && line.starts_with(b"^") {
                    continue;
                }
                packed_lock.write(line).map_err(io_error)?;
            }
            if found {
                packed_lock.commit(&packed).map_err(io_error)?;
            }
        }
        fs::remove_file(&reflog).map_err(io_error)?;
        if loose.is_some() {
            fs::remove_file(&reference).map_err(io_error)?;
        }
        return Ok(());
    }

    let mut log_lock = LockFile::acquire(&reflog).map_err(lock_error)?;
    let zeros = vec![b'0'; hash.len()];
    let mut previous = zeros.as_slice();
    for record in records {
        let oid = record_hash(record)
            .filter(|oid| oid.len() == hash.len())
            .ok_or(STALE_STASH)?;
        log_lock.write(previous).map_err(io_error)?;
        log_lock.write(&record[hash.len()..]).map_err(io_error)?;
        previous = oid;
    }
    if removed_top {
        reference_lock.write(previous).map_err(io_error)?;
        reference_lock.write(b"\n").map_err(io_error)?;
    }
    log_lock.commit(&reflog).map_err(io_error)?;
    if removed_top {
        reference_lock.commit(&reference).map_err(io_error)?;
    }
    Ok(())
}

fn valid_hash(hash: &[u8]) -> bool {
    matches!(hash.len(), 40 | 64) && hash.iter().all(u8::is_ascii_hexdigit)
}

fn record_hash(record: &[u8]) -> Option<&[u8]> {
    let mut fields = record.splitn(3, |byte| *byte == b' ');
    let old = fields.next()?;
    let hash = fields.next()?;
    if !record.ends_with(b"\n") || !valid_hash(old) || !valid_hash(hash) || old.len() != hash.len()
    {
        return None;
    }
    fields.next().map(|_| hash)
}

fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Expected a regular Git metadata file",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(OUTPUT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > OUTPUT_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Git metadata exceeds the size limit",
        ));
    }
    Ok(Some(bytes))
}

struct LockFile {
    file: File,
    path: Option<PathBuf>,
}

impl LockFile {
    fn acquire(target: &Path) -> io::Result<Self> {
        let mut path: OsString = target.as_os_str().into();
        path.push(".lock");
        let path: PathBuf = path.into();
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self {
            file,
            path: Some(path),
        })
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)
    }

    fn commit(&mut self, target: &Path) -> io::Result<()> {
        self.file.sync_all()?;
        if let Some(path) = &self.path {
            fs::rename(path, target)?;
            self.path = None;
        }
        Ok(())
    }
}

impl Drop for LockFile {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
        }
    }
}

fn io_error(error: io::Error) -> String {
    format!("Could not update the Git stash log. {error}")
}

fn lock_error(error: io::Error) -> String {
    if error.kind() == io::ErrorKind::AlreadyExists {
        "Git is updating the stash or packed references. Retry after it finishes.".into()
    } else {
        io_error(error)
    }
}
