#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nul_delimited_renames_and_skips_unsafe_paths() {
        let output = b"R100\0old name\twith tab.txt\0new name\nwith newline.txt\0R079\0\xff\0valid.txt\0R100\0../escape.txt\0moved.txt\0R100\0dir/.git/config\0metadata.txt\0R050\0old.txt\0new.txt\0";

        assert_eq!(
            parse_renames(output).unwrap(),
            [
                (
                    "old name\twith tab.txt".into(),
                    "new name\nwith newline.txt".into()
                ),
                ("old.txt".into(), "new.txt".into())
            ]
        );
        assert!(parse_renames(b"R100\0old.txt\0new.txt").is_err());
        assert!(parse_renames(b"R100\0old.txt\0").is_err());
    }

    #[tokio::test]
    async fn returns_committed_renames_using_full_commit_hashes() {
        let directory = tempfile::tempdir().unwrap();
        let path_env = std::env::var_os("PATH").unwrap();
        let root = directory.path();
        let run = |arguments: &[&str]| {
            git(
                root,
                &path_env,
                arguments.iter().map(|&arg| arg.to_owned()).collect::<Vec<_>>(),
            )
        };
        run(&["init", "-q"]).await.unwrap();
        let commit = [
            "-c",
            "user.name=Review Test",
            "-c",
            "user.email=review@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=.git/no-test-hooks",
            "commit",
            "-qm",
            "rename test",
        ];

        std::fs::write(root.join("old name.txt"), "same content\n").unwrap();
        run(&["add", "--", "old name.txt"]).await.unwrap();
        run(&commit).await.unwrap();
        let base = run(&["rev-parse", "HEAD"]).await.unwrap();
        let base = std::str::from_utf8(&base).unwrap().trim();

        run(&["mv", "--", "old name.txt", "new name.txt"])
            .await
            .unwrap();
        std::fs::write(root.join("another.txt"), "additional content\n").unwrap();
        run(&["add", "--", "another.txt"]).await.unwrap();
        run(&commit).await.unwrap();
        let head = run(&["rev-parse", "HEAD"]).await.unwrap();
        let head = std::str::from_utf8(&head).unwrap().trim();

        assert_eq!(
            review_renames(root, &path_env, base, head).await.unwrap(),
            [("old name.txt".into(), "new name.txt".into())]
        );
        assert!(
            review_renames(root, &path_env, "HEAD~1", head)
                .await
                .is_err()
        );
    }
}
