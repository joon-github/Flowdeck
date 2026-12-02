use super::{advanced::validate_hash, executor::git, validate_path};
use std::{ffi::OsStr, path::Path};

pub async fn review_renames(
    root: &Path,
    path_env: &OsStr,
    base: &str,
    head: &str,
) -> Result<Vec<(String, String)>, String> {
    for hash in [base, head] {
        validate_hash(hash).map_err(|_| "전체 Git 커밋 해시를 사용하세요.")?;
    }
    let bytes = git(
        root,
        path_env,
        [
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--diff-filter=R",
            "--name-status",
            "-z",
            base,
            head,
            "--",
        ],
    )
    .await
    .map_err(|error| format!("커밋에서 이름이 바뀐 파일을 확인할 수 없습니다. {error}"))?;
    parse_renames(&bytes)
}

fn parse_renames(bytes: &[u8]) -> Result<Vec<(String, String)>, String> {
    const INVALID_OUTPUT: &str = "Git 파일 이름 변경 정보의 형식이 올바르지 않습니다.";
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let records = bytes.strip_suffix(b"\0").ok_or(INVALID_OUTPUT)?;
    let mut fields = records.split(|byte| *byte == 0);
    let mut renames = Vec::new();
    while let Some(status) = fields.next() {
        let score = status.strip_prefix(b"R").ok_or(INVALID_OUTPUT)?;
        if score.len() != 3 || !score.iter().all(u8::is_ascii_digit) || score > b"100".as_slice() {
            return Err(INVALID_OUTPUT.into());
        }
        let original = fields.next().ok_or(INVALID_OUTPUT)?;
        let current = fields.next().ok_or(INVALID_OUTPUT)?;
        if let (Some(original), Some(current)) = (rename_path(original), rename_path(current)) {
            renames.push((original.to_owned(), current.to_owned()));
        }
    }
    Ok(renames)
}

fn rename_path(bytes: &[u8]) -> Option<&str> {
    let path = std::str::from_utf8(bytes).ok()?;
    (validate_path(path).is_ok() && (!cfg!(windows) || !path.contains(':'))).then_some(path)
}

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
                    "old name\twith tab.txt".to_owned(),
                    "new name\nwith newline.txt".to_owned()
                ),
                ("old.txt".to_owned(), "new.txt".to_owned())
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
                arguments
                    .iter()
                    .map(|&arg| arg.to_owned())
                    .collect::<Vec<_>>(),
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
            [("old name.txt".to_owned(), "new name.txt".to_owned())]
        );
        assert!(
            review_renames(root, &path_env, "HEAD~1", head)
                .await
                .is_err()
        );
    }
}
