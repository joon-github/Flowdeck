use super::*;

#[test]
fn cli_install_dirs_follow_the_users_own_path() {
    let home = tempfile::tempdir().unwrap();
    for version in ["v18.20.8", "v24.11.1", "v9.0.0", "system"] {
        std::fs::create_dir_all(home.path().join(".nvm/versions/node").join(version).join("bin")).unwrap();
    }
    let dirs = cli_dirs(home.path());
    assert!(dirs.contains(&home.path().join(".local/bin")));
    assert!(dirs.contains(&home.path().join(".claude/local")));
    assert!(dirs.contains(&home.path().join(".nvm/versions/node/v24.11.1/bin")), "the newest Node version");
    assert!(!dirs.iter().any(|dir| dir.ends_with("v18.20.8/bin") || dir.ends_with("v9.0.0/bin")));

    let own = std::env::join_paths([home.path().join(".local/bin"), PathBuf::from("/usr/bin")]).unwrap();
    let merged: Vec<PathBuf> = std::env::split_paths(&with_cli_dirs(&own, Some(home.path()))).collect();
    assert_eq!(merged[0], home.path().join(".local/bin"), "the user's order comes first");
    assert_eq!(merged[1], PathBuf::from("/usr/bin"));
    assert_eq!(merged.iter().filter(|dir| **dir == home.path().join(".local/bin")).count(), 1);
    assert!(merged.contains(&home.path().join(".bun/bin")));
    assert_eq!(with_cli_dirs(&own, Some(Path::new("relative"))), own, "only an absolute home is used");
}
