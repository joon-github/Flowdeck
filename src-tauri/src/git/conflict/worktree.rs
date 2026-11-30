use crate::git::diff::{BLOB_LIMIT, decode};
use std::ffi::{CStr, CString};
use std::fs::{File, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use uuid::Uuid;

pub(super) const STALE: &str = "The conflict changed outside the editor. Reload it and try again.";

#[derive(PartialEq, Debug)]
struct Identity {
    device: u64,
    inode: u64,
    mode: u32,
    modified: i64,
    modified_ns: i64,
}

impl Identity {
    fn read(file: &File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            mode: metadata.mode(),
            modified: metadata.mtime(),
            modified_ns: metadata.mtime_nsec(),
        })
    }
}

#[derive(PartialEq)]
pub(super) struct WorkingFile {
    identity: Identity,
    pub(super) text: String,
}

impl WorkingFile {
    pub(super) fn permissions(&self) -> u32 {
        self.identity.mode & 0o777
    }

    pub(super) fn fingerprint(&self, bytes: &mut Vec<u8>) {
        bytes.extend(self.identity.device.to_le_bytes());
        bytes.extend(self.identity.inode.to_le_bytes());
        bytes.extend(self.identity.mode.to_le_bytes());
        bytes.extend(self.identity.modified.to_le_bytes());
        bytes.extend(self.identity.modified_ns.to_le_bytes());
        bytes.extend(self.text.as_bytes());
    }
}

pub(super) struct Target {
    directory: File,
    name: CString,
}

fn open_at(directory: &File, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    let descriptor = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags, 0o600) };
    if descriptor == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(descriptor) })
}

fn read_at(directory: &File, name: &CStr) -> Result<Option<WorkingFile>, String> {
    let file = match open_at(
        directory,
        name,
        libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
    ) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            return Err("Symbolic links must be resolved in the project terminal.".into());
        }
        Err(error) => return Err(error.to_string()),
    };
    let identity = Identity::read(&file).map_err(|error| error.to_string())?;
    if identity.mode & libc::S_IFMT as u32 != libc::S_IFREG as u32 {
        return Err("Only regular text files can be resolved here.".into());
    }
    let mut bytes = Vec::new();
    (&file)
        .take(BLOB_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if identity != Identity::read(&file).map_err(|error| error.to_string())? {
        return Err(STALE.into());
    }
    if bytes.len() > BLOB_LIMIT {
        return Err("This conflict exceeds the text editor size limit.".into());
    }
    let text = decode(bytes)
        .ok_or("Binary or non-UTF-8 files must be resolved in the project terminal.")?;
    Ok(Some(WorkingFile { identity, text }))
}

#[derive(Clone, Copy)]
enum Rename {
    Exchange,
    NoReplace,
}

fn rename_at(directory: &File, from: &CStr, to: &CStr, operation: Rename) -> io::Result<()> {
    let fd = directory.as_raw_fd();
    #[cfg(target_os = "macos")]
    let result = unsafe {
        libc::renameatx_np(
            fd,
            from.as_ptr(),
            fd,
            to.as_ptr(),
            match operation {
                Rename::Exchange => libc::RENAME_SWAP,
                Rename::NoReplace => libc::RENAME_EXCL,
            },
        )
    };
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            fd,
            from.as_ptr(),
            fd,
            to.as_ptr(),
            match operation {
                Rename::Exchange => libc::RENAME_EXCHANGE,
                Rename::NoReplace => libc::RENAME_NOREPLACE,
            },
        )
    };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

struct TemporaryEntry<'a> {
    target: &'a Target,
    name: CString,
    cleanup: bool,
}

impl TemporaryEntry<'_> {
    fn retain(&mut self, cause: String) -> String {
        self.cleanup = false;
        format!(
            "{cause}\nThe prior file is preserved alongside the conflicted path as {}.",
            self.name.to_string_lossy()
        )
    }
}

impl Drop for TemporaryEntry<'_> {
    fn drop(&mut self) {
        if self.cleanup {
            unsafe { libc::unlinkat(self.target.directory.as_raw_fd(), self.name.as_ptr(), 0) };
        }
    }
}

impl Target {
    pub(super) fn open(root: &Path, path: &str) -> Result<Self, String> {
        let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let mut directory = OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(root)
            .map_err(|error| error.to_string())?;
        let mut components = Path::new(path).iter().peekable();
        while let Some(component) = components.next() {
            let name = CString::new(component.as_bytes()).map_err(|error| error.to_string())?;
            if components.peek().is_none() {
                return Ok(Self { directory, name });
            }
            directory = open_at(&directory, &name, flags).map_err(
                |_| "The conflict's parent directory must exist without symbolic links.",
            )?;
        }
        Err("Expected a file path within the project".into())
    }

    fn directory_identity(&self) -> io::Result<(u64, u64)> {
        let metadata = self.directory.metadata()?;
        Ok((metadata.dev(), metadata.ino()))
    }

    pub(super) fn read(&self) -> Result<Option<WorkingFile>, String> {
        read_at(&self.directory, &self.name)
    }

    pub(super) fn apply(
        &self,
        root: &Path,
        path: &str,
        before: Option<&WorkingFile>,
        after: Option<(&str, u32)>,
        publish: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let check_directory = || {
            let current = Self::open(root, path).map_err(|_| STALE)?;
            if self.directory_identity().ok() != current.directory_identity().ok() {
                return Err(STALE);
            }
            Ok(())
        };
        let check_original = || {
            check_directory()?;
            if self.read().map_err(|_| STALE)?.as_ref() != before {
                return Err(STALE);
            }
            Ok(())
        };
        if before.map(|file| (file.text.as_str(), file.permissions())) == after {
            check_original()?;
            return publish();
        }

        let name = CString::new(format!(".git-workspace-conflict-{}", Uuid::new_v4())).unwrap();
        let mut temporary = TemporaryEntry {
            target: self,
            name,
            cleanup: false,
        };
        let replacement = if let Some((text, mode)) = after {
            let mut file = open_at(
                &self.directory,
                &temporary.name,
                libc::O_WRONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_CREAT | libc::O_EXCL,
            )
            .map_err(|error| error.to_string())?;
            temporary.cleanup = true;
            file.write_all(text.as_bytes())
                .map_err(|error| error.to_string())?;
            file.set_permissions(Permissions::from_mode(mode))
                .map_err(|error| error.to_string())?;
            Some(WorkingFile {
                identity: Identity::read(&file).map_err(|error| error.to_string())?,
                text: text.into(),
            })
        } else {
            None
        };
        check_original()?;

        let change = match (before, after) {
            (Some(_), Some(_)) => rename_at(
                &self.directory,
                &temporary.name,
                &self.name,
                Rename::Exchange,
            ),
            (Some(_), None) => rename_at(
                &self.directory,
                &self.name,
                &temporary.name,
                Rename::NoReplace,
            ),
            (None, Some(_)) => rename_at(
                &self.directory,
                &temporary.name,
                &self.name,
                Rename::NoReplace,
            ),
            (None, None) => return publish(),
        };
        change.map_err(|error| format!("Could not update the working file. {error}"))?;
        temporary.cleanup = before.is_some();

        // Compare the displaced inode too, in case an editor writes between validation and rename.
        let original_matches = read_at(&self.directory, &temporary.name)
            .is_ok_and(|original| original.as_ref() == before);
        let replacement_present = || self.read().is_ok_and(|file| file == replacement);
        let result = if original_matches && replacement_present() && check_directory().is_ok() {
            publish()
        } else {
            Err(STALE.into())
        };
        let Err(cause) = result else {
            return Ok(());
        };
        if !replacement_present() {
            return Err(if before.is_some() {
                temporary.retain(cause)
            } else {
                cause
            });
        }
        let rollback = match (before, after) {
            (Some(_), Some(_)) => rename_at(
                &self.directory,
                &temporary.name,
                &self.name,
                Rename::Exchange,
            ),
            (Some(_), None) => rename_at(
                &self.directory,
                &temporary.name,
                &self.name,
                Rename::NoReplace,
            ),
            (None, Some(_)) => rename_at(
                &self.directory,
                &self.name,
                &temporary.name,
                Rename::NoReplace,
            ),
            (None, None) => return Err(cause),
        };
        if rollback.is_err() && before.is_some() {
            return Err(temporary.retain(cause));
        }
        temporary.cleanup = rollback.is_ok();
        if rollback.is_ok()
            && after.is_some()
            && !read_at(&self.directory, &temporary.name).is_ok_and(|file| file == replacement)
        {
            return Err(temporary.retain(cause));
        }
        Err(cause)
    }
}
