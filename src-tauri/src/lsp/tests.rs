use super::{read_message, repository_file, write_message};
use std::fs;
use tauri::Url;
use tokio::io::BufReader;

#[tokio::test]
async fn stdio_frames_use_utf8_bytes_and_keep_messages_separate() {
    let mut wire = Vec::new();
    let first = r#"{"text":"한글 🔎"}"#;
    let second = r#"{"result":null}"#;
    write_message(&mut wire, first).await.unwrap();
    write_message(&mut wire, second).await.unwrap();
    let mut reader = BufReader::new(wire.as_slice());
    assert_eq!(read_message(&mut reader).await.unwrap().as_deref(), Some(first));
    assert_eq!(read_message(&mut reader).await.unwrap().as_deref(), Some(second));
    assert!(read_message(&mut reader).await.unwrap().is_none());
}

#[tokio::test]
async fn rejects_invalid_or_oversized_stdio_frames() {
    for header in [
        "Content-Length: 20000000\r\n\r\n",
        "Content-Length: 2\r\nContent-Length: 2\r\n\r\n{}",
        "Content-Length: 4\r\n\r\n{}",
    ] {
        assert!(read_message(&mut BufReader::new(header.as_bytes())).await.is_err());
    }
}

#[test]
fn definitions_resolve_only_inside_the_registered_worktree() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path().canonicalize().unwrap();
    let root = parent.join("repo");
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join("한글 #%😺.ts"), "").unwrap();
    fs::write(root.join(".git/config"), "").unwrap();
    fs::write(parent.join("outside.ts"), "").unwrap();
    let resolve = |path| {
        let uri = Url::from_file_path(path).unwrap();
        repository_file(&root, uri.as_str())
    };
    assert_eq!(resolve(root.join("한글 #%😺.ts")).unwrap(), "한글 #%😺.ts");
    assert!(resolve(root.join(".git/config")).is_err());
    assert!(resolve(parent.join("outside.ts")).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(parent.join("outside.ts"), root.join("escape.ts")).unwrap();
        assert!(resolve(root.join("escape.ts")).is_err());
    }
}
