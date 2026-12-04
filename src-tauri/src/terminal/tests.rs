use super::*;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[cfg(unix)]
#[test]
fn real_pty_forwards_input_resizes_and_reaps() {
    let workspace = tempfile::tempdir().unwrap();
    let manager = TerminalManager::default();
    let (events, output) = mpsc::channel();
    let cwd = workspace.path().canonicalize().unwrap();
    let session = manager
        .start(
            "repo",
            &cwd,
            OsStr::new("/usr/bin:/bin"),
            TerminalKind::Custom,
            Some(CommandConfiguration {
                command: "/bin/sh".into(),
                args: vec!["-i".into()],
            }),
            80,
            24,
            move |event| events.send(event).is_ok(),
        )
        .unwrap();

    manager.resize("repo", &session.id, 53, 12).unwrap();
    assert!(manager.write("other", &session.id, b"exit\r").is_err());
    manager
        .write(
            "repo",
            &session.id,
            b"printf '\\033[31m'; pwd -P; stty size; echo READY\r",
        )
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(8);
    let mut transcript = Vec::new();
    while !String::from_utf8_lossy(&transcript).contains("\r\nREADY\r\n") {
        let event = output
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if let TerminalEvent::Output { data, .. } = event {
            transcript.extend(BASE64.decode(data).unwrap());
        }
    }
    let transcript = String::from_utf8_lossy(&transcript);
    assert!(transcript.contains(cwd.to_str().unwrap()));
    assert!(transcript.contains("\u{1b}[31m"));
    assert!(transcript.contains("12 53"));

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let (shell_name, wait_for_name) = {
        let process = manager.running_process("repo", &session.id).unwrap();
        let name = process.foreground_name().unwrap();
        (name, move |expected: &str| {
            let timeout = Instant::now() + Duration::from_secs(3);
            loop {
                let actual = process.foreground_name();
                if actual.as_deref() == Some(expected) {
                    break;
                }
                assert!(
                    Instant::now() < timeout,
                    "expected {expected}, current {actual:?}"
                );
                std::thread::sleep(Duration::from_millis(15));
            }
        })
    };

    manager.write("repo", &session.id, b"sleep 30\r").unwrap();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    wait_for_name("sleep");
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    std::thread::sleep(Duration::from_millis(200));
    manager.write("repo", &session.id, b"\x03").unwrap();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    wait_for_name(&shell_name);
    manager.write("repo", &session.id, b"exit 7\r").unwrap();

    let exit_code = loop {
        let event = output
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        match event {
            TerminalEvent::Exit { code, .. } => break code,
            TerminalEvent::Error { message, .. } => panic!("{message}"),
            _ => {}
        }
    };
    assert_eq!(exit_code, 7);
    assert_eq!(manager.list("repo")[0].status, SessionStatus::Exited);
    assert!(manager.list("other").is_empty());
    assert!(manager.resize("repo", &session.id, 80, 24).is_err());
    manager.close("repo", &session.id).unwrap();
    assert!(manager.list("repo").is_empty());
}

#[cfg(unix)]
#[test]
fn uses_legacy_cursor_cli_and_honors_explicit_override() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    for command in ["cursor-agent", "custom-agent"] {
        let file = directory.path().join(command);
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = directory.path().as_os_str();
    let result = detect_agents(path, &HashMap::new());
    assert_eq!(result[0].command, "cursor-agent");
    assert!(result[0].installed);
    assert!(!result[1].installed);

    let result = detect_agents(
        path,
        &HashMap::from([(
            TerminalKind::Cursor,
            CommandConfiguration {
                command: "custom-agent".into(),
                args: vec!["argument with spaces".into()],
            },
        )]),
    );
    assert_eq!(result[0].command, "custom-agent");
    assert!(result[0].installed);
    let result = detect_agents(
        path,
        &HashMap::from([(
            TerminalKind::Cursor,
            CommandConfiguration {
                command: String::new(),
                args: vec!["argument with spaces".into()],
            },
        )]),
    );
    assert_eq!(result[0].command, "cursor-agent");
    assert!(result[0].installed);
}

#[cfg(unix)]
#[test]
fn prefers_the_cursor_specific_cli_name_over_the_generic_agent() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let install = |name: &str| {
        let file = directory.path().join(name);
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let path = directory.path().as_os_str();
    install("agent");
    let found = |name| agent_executable(TerminalKind::Cursor, "", path, directory.path()).map(|(_, command)| command) == Some(name);
    assert!(found("agent".to_owned()), "a newer install with only the generic name still works");
    install("cursor-agent");
    assert!(found("cursor-agent".to_owned()), "both installed: the Cursor-specific name wins");
    assert_eq!(detect_agents(path, &HashMap::new())[0].command, "cursor-agent");
}

#[cfg(unix)]
#[test]
fn repository_shutdown_only_removes_its_own_processes() {
    let cwd = tempfile::tempdir().unwrap();
    let manager = TerminalManager::default();
    let start = |id| {
        manager
            .start(
                id,
                cwd.path(),
                OsStr::new("/usr/bin:/bin"),
                TerminalKind::Custom,
                Some(CommandConfiguration {
                    command: "/bin/sleep".into(),
                    args: vec!["30".into()],
                }),
                80,
                24,
                |_| true,
            )
            .unwrap()
    };
    let first = start("first");
    let second = start("second");
    manager.close_repository("first");
    assert!(manager.list("first").is_empty());
    assert!(manager.write("first", &first.id, b"\r").is_err());
    assert_eq!(manager.list("second")[0].id, second.id);
    manager.close_all();
    assert!(manager.list("second").is_empty());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn closing_a_pty_terminates_background_shell_jobs() {
    let workspace = tempfile::tempdir().unwrap();
    let directory = workspace.path();
    let manager = TerminalManager::default();
    let session = manager
        .start(
            "repo",
            directory,
            OsStr::new("/usr/bin:/bin"),
            TerminalKind::Custom,
            Some(CommandConfiguration {
                command: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    "/bin/sleep 30 & printf '%s' \"$!\" > child.pid; wait".into(),
                ],
            }),
            80,
            24,
            |_| true,
        )
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(3);
    let pid = loop {
        if let Some(pid) = std::fs::read_to_string(directory.join("child.pid"))
            .ok()
            .and_then(|value| value.parse::<libc::pid_t>().ok())
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "background job did not start");
        std::thread::sleep(Duration::from_millis(15));
    };
    manager.close("repo", &session.id).unwrap();

    while unsafe { libc::kill(pid, 0) } == 0 {
        #[cfg(target_os = "linux")]
        if std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(") ")
                    .map(|(_, tail)| tail.starts_with("Z "))
            })
            == Some(true)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "background job survived terminal close"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}
