use super::*;

#[test]
fn output_lines_lose_colors_and_redrawn_progress() {
    assert_eq!(clean_line("\u{1b}[32m✓\u{1b}[0m Logged in"), "✓ Logged in");
    assert_eq!(clean_line("Downloading 10%\rDownloading 55%\rDownloading 100%"), "Downloading 100%");
    assert_eq!(clean_line("\u{1b}]8;;https://x\u{7}link\u{1b}]8;;\u{7}"), "link");
    assert_eq!(clean_line(&"a".repeat(500)).len(), LINE_LIMIT);
}

#[test]
fn sign_in_pages_are_picked_out_of_cli_output() {
    assert_eq!(
        find_url("Open https://claude.ai/oauth/authorize?code=true&state=abc. to sign in").as_deref(),
        Some("https://claude.ai/oauth/authorize?code=true&state=abc")
    );
    assert_eq!(find_url("Visit <https://auth.openai.com/x>").as_deref(), Some("https://auth.openai.com/x"));
    assert_eq!(find_url("no link here http://insecure.example"), None);
    assert_eq!(find_url("https://"), None);
}

#[cfg(unix)]
#[test]
fn codex_installs_through_the_package_manager_this_mac_has() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().as_os_str();
    assert!(install_command(AgentProvider::Codex, path).is_err());
    assert_eq!(install_command(AgentProvider::Claude, path), Ok("curl -fsSL https://claude.ai/install.sh | bash"));
    let tool = |name: &str| {
        let file = dir.path().join(name);
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    tool("npm");
    assert_eq!(install_command(AgentProvider::Codex, path), Ok("npm install -g @openai/codex"));
    tool("brew");
    assert_eq!(install_command(AgentProvider::Codex, path), Ok("brew install --cask codex"));
    assert_eq!(login_args(AgentProvider::Cursor), ["login", "--oauth"]);
}

#[cfg(unix)]
#[tokio::test]
async fn installed_clis_report_their_path_and_version() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("codex");
    std::fs::write(&file, "#!/bin/sh\nprintf '\\033[1mcodex-cli 0.172.0\\033[0m\\n'\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths([dir.path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
    let checks = check(&path, dir.path()).await;
    let codex = checks.iter().find(|check| check.provider == AgentProvider::Codex).unwrap();
    assert!(codex.installed);
    assert_eq!(codex.version.as_deref(), Some("codex-cli 0.172.0"));
    assert_eq!(codex.path.as_deref(), Some(file.to_str().unwrap()));
    let cursor = checks.iter().find(|check| check.provider == AgentProvider::Cursor).unwrap();
    assert!(!cursor.installed && cursor.version.is_none());
    assert_eq!(cursor.install.as_deref(), Some("curl https://cursor.com/install -fsS | bash"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_run_reports_its_output_and_can_be_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let (_keep, never) = oneshot::channel();
    let mut lines = Vec::new();
    let ok = run_command(
        OsStr::new("/bin/sh"),
        &["-c", "echo 'Open https://example.com/login'; echo done >&2"],
        &path,
        dir.path(),
        never,
        |line| lines.push(line),
    )
    .await
    .unwrap();
    assert!(ok);
    assert!(lines.contains(&"Open https://example.com/login".to_owned()) && lines.contains(&"done".to_owned()));

    let (_keep, never) = oneshot::channel();
    assert!(!run_command(OsStr::new("/bin/sh"), &["-c", "exit 3"], &path, dir.path(), never, |_| {}).await.unwrap());

    let (cancel, cancelled) = oneshot::channel();
    let running = run_command(OsStr::new("/bin/sh"), &["-c", "sleep 30"], &path, dir.path(), cancelled, |_| {});
    let _ = cancel.send(());
    assert_eq!(running.await, Err("취소했습니다.".to_owned()));
}
