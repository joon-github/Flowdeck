use portable_pty::{ChildKiller, MasterPty};
use std::io::{self, Read, Write};
use std::sync::Mutex;

pub(super) struct Process {
    pub master: Mutex<Box<dyn MasterPty + Send>>,
    pub writer: Mutex<Box<dyn Write + Send>>,
    pub killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    pub stop_reader: ReaderStop,
    #[cfg(unix)]
    pub pid: Option<u32>,
}

impl Process {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub fn foreground_name(&self) -> Option<String> {
        let leader = libc::pid_t::try_from(self.pid?).ok()?;
        let foreground = self.master.lock().ok()?.process_group_leader()?;
        if foreground <= 1 {
            return None;
        }
        if unsafe { libc::getsid(foreground) } == leader {
            if let Some(name) = process_name(foreground) {
                return Some(name);
            }
        }
        session_members(leader)?
            .into_iter()
            .filter(|pid| unsafe { libc::getpgid(*pid) } == foreground)
            .find_map(process_name)
    }

    pub fn terminate(&self) {
        #[cfg(unix)]
        if let Some(pid) = self.pid.and_then(|pid| libc::pid_t::try_from(pid).ok()) {
            for member in session_members(pid).unwrap_or_default() {
                // The PTY child is the session leader. Shell jobs may use separate groups.
                unsafe { libc::kill(member, libc::SIGKILL) };
            }
        }
        self.stop_reader.stop();
        if let Ok(mut killer) = self.killer.lock() {
            let _ = killer.kill();
        }
    }
}

#[cfg(target_os = "macos")]
fn process_name(pid: libc::pid_t) -> Option<String> {
    let mut buffer = [0u8; 256];
    let len = unsafe { libc::proc_name(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    let name = buffer.get(..usize::try_from(len).ok()?)?;
    valid_process_name(std::str::from_utf8(name).ok()?.trim_end_matches('\0'))
}

#[cfg(target_os = "linux")]
fn process_name(pid: libc::pid_t) -> Option<String> {
    valid_process_name(&std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn valid_process_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()
        && !name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }))
    .then(|| name.chars().take(80).collect())
}

#[cfg(unix)]
pub(crate) fn session_members(leader: libc::pid_t) -> Option<Vec<libc::pid_t>> {
    Some(
        os_processes()?
            .into_iter()
            .filter(|pid| *pid > 1 && unsafe { libc::getsid(*pid) == leader })
            .collect(),
    )
}

#[cfg(target_os = "macos")]
fn os_processes() -> Option<Vec<libc::pid_t>> {
    let capacity = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if capacity <= 0 {
        return None;
    }
    let mut result = vec![0; capacity as usize + 512];
    let bytes = (result.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    let count = unsafe { libc::proc_listallpids(result.as_mut_ptr().cast(), bytes) };
    if count <= 0 || count as usize >= result.len() {
        return None;
    }
    result.truncate(count as usize);
    Some(result)
}

#[cfg(target_os = "linux")]
fn os_processes() -> Option<Vec<libc::pid_t>> {
    Some(
        std::fs::read_dir("/proc")
            .ok()?
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .collect(),
    )
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
fn os_processes() -> Option<Vec<libc::pid_t>> {
    None
}

#[cfg(unix)]
mod reader {
    use portable_pty::MasterPty;
    use std::fs::File;
    use std::io::{self, Read};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::net::UnixStream;

    pub(super) struct Reader {
        pty: File,
        cancel: UnixStream,
    }

    pub(in crate::terminal) struct ReaderStop(UnixStream);

    impl ReaderStop {
        pub(in crate::terminal) fn stop(&self) {
            let _ = self.0.shutdown(std::net::Shutdown::Both);
        }
    }

    pub(super) fn open(master: &dyn MasterPty) -> io::Result<(Reader, ReaderStop)> {
        let source = master
            .as_raw_fd()
            .ok_or_else(|| io::Error::other("터미널의 파일 디스크립터를 열 수 없습니다."))?;
        let fd = unsafe { libc::fcntl(source, libc::F_DUPFD_CLOEXEC, 0) };
        if fd == -1 {
            return Err(io::Error::last_os_error());
        }
        let pty = unsafe { File::from_raw_fd(fd) };
        let (cancel, signal) = UnixStream::pair()?;
        Ok((Reader { pty, cancel }, ReaderStop(signal)))
    }

    impl Read for Reader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let mut poll = [
                libc::pollfd {
                    fd: self.pty.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: self.cancel.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let ready = unsafe { libc::poll(poll.as_mut_ptr(), 2, -1) };
            if ready < 0 {
                return Err(io::Error::last_os_error());
            }
            if poll[1].revents != 0 {
                return Ok(0);
            }
            match self.pty.read(buffer) {
                Err(error) if error.raw_os_error() == Some(libc::EIO) => Ok(0),
                result => result,
            }
        }
    }
}

#[cfg(not(unix))]
mod reader {
    use portable_pty::MasterPty;
    use std::io::{self, Read};

    pub(in crate::terminal) struct ReaderStop;

    impl ReaderStop {
        pub(in crate::terminal) fn stop(&self) {}
    }

    pub(super) fn open(master: &dyn MasterPty) -> io::Result<(Box<dyn Read + Send>, ReaderStop)> {
        master
            .try_clone_reader()
            .map(|reader| (reader, ReaderStop))
            .map_err(|error| io::Error::other(error.to_string()))
    }
}

pub(super) use reader::ReaderStop;

pub(super) fn open_reader(
    master: &dyn MasterPty,
) -> io::Result<(impl Read + Send + 'static, ReaderStop)> {
    reader::open(master)
}
