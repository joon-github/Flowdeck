use super::*;
use std::time::{Duration, Instant};

fn terminals() -> MobileTerminals {
    MobileTerminals::with_program(CommandConfiguration {
        command: "/bin/sh".into(),
        args: vec!["-i".into()],
    })
}

fn place(dir: &tempfile::TempDir) -> Place {
    Place {
        id: HOME_PLACE.into(),
        name: "홈 폴더".into(),
        cwd: dir.path().canonicalize().unwrap(),
        path_env: "/usr/bin:/bin".into(),
    }
}

fn read_until(terminals: &MobileTerminals, epoch: u64, id: &str, needle: &str) -> (String, u64) {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut offset = 0;
    let mut transcript = Vec::new();
    loop {
        let (chunk, _) = terminals.read(epoch, id, offset).unwrap();
        transcript.extend(BASE64.decode(&chunk.data).unwrap());
        offset = chunk.offset;
        let text = String::from_utf8_lossy(&transcript).into_owned();
        if text.contains(needle) {
            return (text, offset);
        }
        assert!(Instant::now() < deadline, "missing {needle:?} in {text:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
#[test]
fn phone_shell_runs_input_in_the_chosen_folder_and_reports_exit() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let terminals = terminals();
    let session = terminals.open(1, place(&dir), 80, 24).unwrap();
    assert_eq!(session.status, Status::Running);
    assert_eq!(session.place_name, "홈 폴더");

    terminals
        .resize(
            1,
            &ResizeRequest {
                id: session.id.clone(),
                cols: 41,
                rows: 9,
            },
        )
        .unwrap();
    terminals
        .write(
            1,
            &InputRequest {
                id: session.id.clone(),
                data: "pwd -P; stty size; echo 준비\r".into(),
            },
        )
        .unwrap();
    let (text, offset) = read_until(&terminals, 1, &session.id, "\r\n준비\r\n");
    assert!(text.contains(cwd.to_str().unwrap()));
    assert!(text.contains("9 41"));

    terminals
        .write(
            1,
            &InputRequest {
                id: session.id.clone(),
                data: "exit 3\r".into(),
            },
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    let chunk = loop {
        let (chunk, _) = terminals.read(1, &session.id, offset).unwrap();
        if chunk.status != Status::Running {
            break chunk;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(chunk.status, Status::Exited);
    assert_eq!(chunk.code, Some(3));
    assert_eq!(
        terminals.list(1).len(),
        1,
        "an exited shell stays until the phone closes it"
    );

    terminals
        .close(
            1,
            &CloseRequest {
                id: session.id.clone(),
            },
        )
        .unwrap();
    assert!(terminals.list(1).is_empty());
}

#[cfg(unix)]
#[test]
fn a_new_pairing_or_permission_epoch_closes_earlier_shells() {
    let dir = tempfile::tempdir().unwrap();
    let terminals = terminals();
    let session = terminals.open(1, place(&dir), 80, 24).unwrap();

    assert!(terminals.list(2).is_empty());
    assert!(terminals.read(2, &session.id, 0).is_err());
    assert!(
        terminals
            .write(
                1,
                &InputRequest {
                    id: session.id,
                    data: "echo late\r".into()
                }
            )
            .is_err(),
        "the old epoch does not come back"
    );
}

#[cfg(unix)]
#[test]
fn rejects_oversized_input_and_too_many_shells() {
    let dir = tempfile::tempdir().unwrap();
    let terminals = terminals();
    let first = terminals.open(1, place(&dir), 80, 24).unwrap();
    let error = terminals
        .write(
            1,
            &InputRequest {
                id: first.id.clone(),
                data: "x".repeat(INPUT_BYTES + 1),
            },
        )
        .unwrap_err();
    assert!(error.contains("8KB"));
    for _ in 1..MAX_SESSIONS {
        terminals.open(1, place(&dir), 80, 24).unwrap();
    }
    assert!(
        terminals
            .open(1, place(&dir), 80, 24)
            .unwrap_err()
            .contains(&format!("최대 {MAX_SESSIONS}개"))
    );

    terminals
        .write(1, &InputRequest { id: first.id.clone(), data: "exit\r".into() })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while terminals.read(1, &first.id, 0).unwrap().0.status == Status::Running {
        assert!(Instant::now() < deadline, "the shell did not exit");
        std::thread::sleep(Duration::from_millis(20));
    }
    let replacement = terminals.open(1, place(&dir), 80, 24).unwrap();
    let open: Vec<_> = terminals.list(1).into_iter().map(|session| session.id).collect();
    assert_eq!(open.len(), MAX_SESSIONS, "an ended shell makes room for a new one");
    assert!(!open.contains(&first.id) && open.contains(&replacement.id));
    terminals.close_all();
    assert!(terminals.list(1).is_empty());
}

#[test]
fn reading_behind_the_buffer_restarts_from_the_oldest_kept_byte() {
    let feed = Feed {
        output: Mutex::new(Output {
            view: SessionView {
                id: "s".into(),
                place_id: HOME_PLACE.into(),
                place_name: "홈".into(),
                title: "zsh".into(),
                status: Status::Running,
            },
            start: 0,
            data: VecDeque::new(),
            code: None,
            message: None,
        }),
        changed: watch::channel(0).0,
    };
    let mut updates = feed.changed.subscribe();
    feed.record(TerminalEvent::Output {
        session_id: "s".into(),
        data: BASE64.encode(vec![b'a'; BUFFER_BYTES + 10]),
    });
    assert!(updates.has_changed().unwrap());
    updates.mark_unchanged();

    let chunk = feed.read(0);
    assert!(chunk.reset);
    assert_eq!(chunk.offset, 10 + READ_BYTES as u64);

    let tail = feed.read((BUFFER_BYTES + 10) as u64);
    assert!(tail.is_empty());
    assert_eq!(tail.offset, (BUFFER_BYTES + 10) as u64);

    assert!(
        feed.read(u64::MAX).reset,
        "an offset from another session restarts too"
    );
}
