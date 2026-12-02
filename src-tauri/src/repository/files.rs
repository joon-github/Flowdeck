use base64::{Engine, engine::general_purpose::STANDARD};
#[cfg(unix)]
use cap_fs_ext::OpenOptionsSyncExt;
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, File, OpenOptions},
};
use serde::Serialize;
use std::{
    ffi::OsStr,
    io::{Read, Write},
    path::{Component, Path},
};

const TEXT_LIMIT: usize = 512 * 1024;
const IMAGE_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
enum EntryKind {
    Directory,
    File,
}

#[derive(Debug, Serialize)]
pub struct DirectoryEntry {
    name: String,
    kind: EntryKind,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FilePreview {
    Text { text: String, truncated: bool },
    Image { mime: &'static str, base64: String },
    Binary,
    TooLarge,
}

fn relative_path(path: &str) -> Result<&Path, String> {
    let relative = Path::new(path);
    if path.contains('\0')
        || cfg!(windows) && path.contains(':')
        || relative.components().any(|component| {
            !matches!(component, Component::Normal(name) if !name.eq_ignore_ascii_case(".git"))
        })
    {
        return Err("프로젝트 안의 상대 경로를 선택하세요.".into());
    }
    Ok(relative)
}

fn directory(root: &Path, relative: &Path) -> Result<Dir, String> {
    let base = root
        .ancestors()
        .last()
        .filter(|base| base.is_absolute())
        .ok_or("등록된 프로젝트 경로가 올바르지 않습니다.")?;
    let mut dir =
        Dir::open_ambient_dir(base, ambient_authority()).map_err(|error| error.to_string())?;
    let root_parts = root
        .strip_prefix(base)
        .map_err(|error| error.to_string())?
        .iter();
    for component in root_parts.chain(relative.iter()) {
        dir = dir
            .open_dir_nofollow(component)
            .map_err(|error| error.to_string())?;
    }
    Ok(dir)
}

pub fn list_directory(root: &Path, path: &str) -> Result<Vec<DirectoryEntry>, String> {
    let dir = directory(root, relative_path(path)?)?;
    let mut entries = Vec::new();
    for entry in dir.entries().map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.eq_ignore_ascii_case(".git") {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            entries.push(DirectoryEntry {
                name,
                kind: EntryKind::Directory,
            });
        } else if kind.is_file() {
            entries.push(DirectoryEntry {
                name,
                kind: EntryKind::File,
            });
        }
    }
    entries.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
    Ok(entries)
}

pub fn preview_file(root: &Path, path: &str) -> Result<FilePreview, String> {
    let path = relative_path(path)?;
    let name = path.file_name().ok_or("미리 볼 파일을 선택하세요.")?;
    let dir = directory(root, path.parent().unwrap_or_else(|| Path::new("")))?;
    let mut file = open_regular(&dir, name, false)?;

    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(16)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    let mime = image_type(&bytes);
    let limit = if mime.is_some() {
        IMAGE_LIMIT
    } else {
        TEXT_LIMIT
    };
    file.take((limit - bytes.len() + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    let truncated = bytes.len() > limit;
    if let Some(mime) = mime {
        return Ok(if truncated {
            FilePreview::TooLarge
        } else {
            FilePreview::Image {
                mime,
                base64: STANDARD.encode(bytes),
            }
        });
    }

    bytes.truncate(limit);
    if bytes.contains(&0) {
        return Ok(FilePreview::Binary);
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if truncated && error.utf8_error().error_len().is_none() => {
            let boundary = error.utf8_error().valid_up_to();
            let mut bytes = error.into_bytes();
            bytes.truncate(boundary);
            String::from_utf8(bytes).map_err(|error| error.to_string())?
        }
        Err(_) => return Ok(FilePreview::Binary),
    };
    Ok(FilePreview::Text { text, truncated })
}

fn open_regular(dir: &Dir, name: &OsStr, write: bool) -> Result<File, String> {
    let metadata = dir
        .symlink_metadata(name)
        .map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("일반 파일만 열 수 있습니다.".into());
    }
    let mut options = OpenOptions::new();
    options.read(true).write(write).follow(FollowSymlinks::No);
    #[cfg(unix)]
    options.nonblock(true);
    let file = dir
        .open_with(name, &options)
        .map_err(|error| error.to_string())?;
    let opened = file.metadata().map_err(|error| error.to_string())?;
    if !opened.is_file() || (metadata.dev(), metadata.ino()) != (opened.dev(), opened.ino()) {
        return Err("파일이 바뀌었습니다. 다시 열어 주세요.".into());
    }
    Ok(file)
}

pub fn save_text_file(root: &Path, path: &str, expected: &str, text: &str) -> Result<(), String> {
    if expected.len() > TEXT_LIMIT || text.len() > TEXT_LIMIT {
        return Err("512 KB 이하의 텍스트 파일만 저장할 수 있습니다.".into());
    }
    if expected.contains('\0') || text.contains('\0') || image_type(expected.as_bytes()).is_some() {
        return Err("UTF-8 텍스트 파일만 저장할 수 있습니다.".into());
    }
    let path = relative_path(path)?;
    let name = path.file_name().ok_or("저장할 파일을 선택하세요.")?;
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let dir = directory(root, parent)?;
    let file = open_regular(&dir, name, true)?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    check_file_contents(&file, expected)?;
    if expected == text {
        return Ok(());
    }

    let temporary = format!(".flowdeck-save-{}", uuid::Uuid::new_v4());
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = dir
        .open_with(&temporary, &options)
        .map_err(|error| error.to_string())?;
    let result = (|| {
        output
            .write_all(text.as_bytes())
            .map_err(|error| error.to_string())?;
        output
            .set_permissions(metadata.permissions())
            .map_err(|error| error.to_string())?;
        output.sync_all().map_err(|error| error.to_string())?;
        drop(output);

        let target_dir = directory(root, parent)?;
        let old_dir = dir.dir_metadata().map_err(|error| error.to_string())?;
        let new_dir = target_dir
            .dir_metadata()
            .map_err(|error| error.to_string())?;
        if (old_dir.dev(), old_dir.ino()) != (new_dir.dev(), new_dir.ino()) {
            return Err("파일 위치가 바뀌었습니다. 다시 열어 주세요.".into());
        }
        let current = open_regular(&target_dir, name, true)?;
        let latest = current.metadata().map_err(|error| error.to_string())?;
        if (metadata.dev(), metadata.ino()) != (latest.dev(), latest.ino()) {
            return Err("파일이 다른 곳에서 바뀌었습니다. 새로고침해 확인하세요.".into());
        }
        check_file_contents(&current, expected)?;
        drop(current);
        drop(file);
        dir.rename(&temporary, &target_dir, name)
            .map_err(|error| error.to_string())
    })();
    if result.is_err() {
        let _ = dir.remove_file(&temporary);
    }
    result
}

fn check_file_contents(file: &File, expected: &str) -> Result<(), String> {
    let mut bytes = Vec::new();
    file.take((TEXT_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes != expected.as_bytes() {
        return Err("파일이 다른 곳에서 바뀌었습니다. 새로고침해 확인하세요.".into());
    }
    Ok(())
}

fn image_type(prefix: &[u8]) -> Option<&'static str> {
    if prefix.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if prefix.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if prefix.starts_with(b"GIF87a") || prefix.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if prefix.starts_with(b"RIFF") && prefix.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn browses_direct_children_and_reads_bounded_previews() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::create_dir(root.join("src")).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(".gitignore"), "dist\n").unwrap();
        fs::write(root.join("src/한글 파일.ts"), "const text = '안녕';\n").unwrap();
        fs::write(root.join("logo.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        fs::write(root.join("binary"), [0u8, 16]).unwrap();
        let entries = list_directory(&root, "").unwrap();
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["src", ".gitignore", "binary", "logo.png"]
        );
        assert_eq!(entries[0].kind, EntryKind::Directory);
        assert_eq!(
            list_directory(&root, "src").unwrap()[0].name,
            "한글 파일.ts"
        );
        assert_eq!(
            preview_file(&root, "src/한글 파일.ts").unwrap(),
            FilePreview::Text {
                text: "const text = '안녕';\n".into(),
                truncated: false
            }
        );
        assert!(matches!(
            preview_file(&root, "logo.png").unwrap(),
            FilePreview::Image {
                mime: "image/png",
                ..
            }
        ));
        assert_eq!(preview_file(&root, "binary").unwrap(), FilePreview::Binary);

        let content = "x".repeat(TEXT_LIMIT - 1) + "한";
        fs::write(root.join("long.txt"), content).unwrap();
        assert!(matches!(preview_file(&root, "long.txt").unwrap(),
            FilePreview::Text { truncated: true, text } if text.len() == TEXT_LIMIT - 1));
    }

    #[test]
    fn rejects_paths_outside_the_worktree_and_git_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(repo.join(".git/config"), "git metadata").unwrap();
        fs::write(root.join("outside"), "another project").unwrap();
        for path in [
            "../outside",
            "/outside",
            ".git/config",
            ".GIT/config",
            "bad\0name",
        ] {
            assert!(preview_file(&repo, path).is_err());
            assert!(list_directory(&repo, path).is_err());
            assert!(save_text_file(&repo, path, "another project", "edit").is_err());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&root, repo.join("linked-dir")).unwrap();
            std::os::unix::fs::symlink(root.join("outside"), repo.join("linked-file")).unwrap();
            std::os::unix::fs::symlink(".git", repo.join("git-alias")).unwrap();
            assert!(list_directory(&repo, "").unwrap().is_empty());
            assert!(list_directory(&repo, "linked-dir").is_err());
            assert!(preview_file(&repo, "linked-dir/outside").is_err());
            assert!(preview_file(&repo, "linked-file").is_err());
            assert!(preview_file(&repo, "git-alias/config").is_err());
            assert!(save_text_file(&repo, "linked-file", "another project", "edit").is_err());
            assert!(
                save_text_file(&repo, "linked-dir/outside", "another project", "edit").is_err()
            );
            assert_eq!(
                fs::read_to_string(root.join("outside")).unwrap(),
                "another project"
            );
        }
    }

    #[test]
    fn saves_matching_text_and_preserves_external_changes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join("script.sh");
        fs::write(&path, "#!/bin/sh\r\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o751)).unwrap();
        }

        save_text_file(
            &root,
            "script.sh",
            "#!/bin/sh\r\n",
            "#!/bin/sh\r\necho hi\r\n",
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"#!/bin/sh\r\necho hi\r\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o751
            );
        }
        assert!(save_text_file(&root, "script.sh", "#!/bin/sh\r\n", "stale draft").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"#!/bin/sh\r\necho hi\r\n");
        assert!(save_text_file(&root, "missing.txt", "", "text").is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    }
}
