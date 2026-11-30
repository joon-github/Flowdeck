use super::executor::{ExecutionError, PREVIEW_LIMIT, execute};
use super::validate_path;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use tokio::io::AsyncReadExt;

pub(super) const BLOB_LIMIT: usize = 512 * 1024;
pub(super) const PATCH_LIMIT: usize = 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffKind {
    Staged,
    Unstaged,
    Untracked,
    Conflict,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitDiff {
    pub patch: String,
    pub before: String,
    pub after: String,
    pub binary: bool,
    pub too_large: bool,
}

impl GitDiff {
    pub(super) fn large(prefix: Vec<u8>) -> Self {
        Self {
            patch: preview_text(&prefix).unwrap_or_default().to_owned(),
            too_large: true,
            ..Self::default()
        }
    }

    pub(super) fn binary(patch: String) -> Self {
        Self {
            patch,
            binary: true,
            ..Self::default()
        }
    }
}

fn preview_text(bytes: &[u8]) -> Option<&str> {
    if bytes.contains(&0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text),
        Err(error) if error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).ok()
        }
        Err(_) => None,
    }
}

pub(super) fn decode(bytes: Vec<u8>) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

pub(super) async fn existing_worktree_path(root: &Path, path: &str) -> Result<PathBuf, String> {
    validate_path(path)?;
    let joined = root.join(path);
    let parent = joined.parent().ok_or("Missing file parent directory")?;
    let canonical = tokio::fs::canonicalize(parent)
        .await
        .map_err(|error| error.to_string())?;
    if !canonical.starts_with(root) {
        return Err("The file path resolves outside the project".into());
    }
    Ok(canonical.join(joined.file_name().ok_or("Missing file name")?))
}

async fn worktree(root: &Path, path: &str) -> Result<(Vec<u8>, &'static str), ExecutionError> {
    let file = existing_worktree_path(root, path)
        .await
        .map_err(ExecutionError::Failed)?;
    let metadata = tokio::fs::symlink_metadata(&file)
        .await
        .map_err(file_error)?;
    if metadata.file_type().is_symlink() {
        let target = tokio::fs::read_link(file).await.map_err(file_error)?;
        return Ok((target.as_os_str().as_encoded_bytes().to_vec(), "120000"));
    }
    if !metadata.is_file() {
        return Err(ExecutionError::Failed(
            "Only regular files and symbolic links can be displayed".into(),
        ));
    }
    let mut options = tokio::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let oversized = metadata.len() > BLOB_LIMIT as u64;
    let read_limit = if oversized {
        PREVIEW_LIMIT
    } else {
        BLOB_LIMIT + 1
    };
    let mut stream = options
        .open(file)
        .await
        .map_err(file_error)?
        .take(read_limit as u64);
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).await.map_err(file_error)?;
    if oversized || bytes.len() > BLOB_LIMIT {
        bytes.truncate(PREVIEW_LIMIT);
        return Err(ExecutionError::OutputLimit(bytes));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o100 != 0 {
            return Ok((bytes, "100755"));
        }
    }
    Ok((bytes, "100644"))
}

fn file_error(error: std::io::Error) -> ExecutionError {
    ExecutionError::Failed(error.to_string())
}

pub(super) async fn blob(
    root: &Path,
    path_env: &OsStr,
    revision: String,
) -> Result<Vec<u8>, ExecutionError> {
    execute(
        root,
        path_env,
        ["cat-file", "blob", &revision],
        None,
        BLOB_LIMIT,
    )
    .await?
    .success()
    .map_err(ExecutionError::Failed)
}

pub(super) fn quote_path(prefix: char, path: &str) -> String {
    let mut quoted = format!("\"{prefix}/");
    for byte in path.bytes() {
        match byte {
            b'\\' | b'"' => {
                quoted.push('\\');
                quoted.push(char::from(byte));
            }
            b' '..=b'~' => quoted.push(char::from(byte)),
            _ => write!(quoted, "\\{byte:03o}").unwrap(),
        }
    }
    quoted.push('"');
    quoted
}

fn new_patch(path: &str, content: &str, mode: &str) -> String {
    let old = quote_path('a', path);
    let new = quote_path('b', path);
    let mut patch =
        format!("diff --git {old} {new}\nnew file mode {mode}\n--- /dev/null\n+++ {new}\n");
    if !content.is_empty() {
        let count = content.split_terminator('\n').count();
        patch.push_str(&format!("@@ -0,0 +1,{count} @@\n"));
        for line in content.split_terminator('\n') {
            patch.push('+');
            patch.push_str(line);
            patch.push('\n');
        }
        if !content.ends_with('\n') {
            patch.push_str("\\ No newline at end of file\n");
        }
    }
    patch
}

pub async fn diff(
    root: &Path,
    path_env: &OsStr,
    path: &str,
    original_path: Option<&str>,
    kind: DiffKind,
) -> Result<GitDiff, String> {
    validate_path(path)?;
    if let Some(original) = original_path {
        validate_path(original)?;
    }
    match compute(root, path_env, path, original_path, kind).await {
        Ok(diff) => Ok(diff),
        Err(ExecutionError::OutputLimit(prefix)) => Ok(GitDiff::large(prefix)),
        Err(error) => Err(error.into()),
    }
}

async fn compute(
    root: &Path,
    path_env: &OsStr,
    path: &str,
    original_path: Option<&str>,
    kind: DiffKind,
) -> Result<GitDiff, ExecutionError> {
    if matches!(kind, DiffKind::Untracked) {
        let (bytes, mode) = match worktree(root, path).await {
            Ok(bytes) => bytes,
            Err(ExecutionError::OutputLimit(prefix)) => {
                let Some(preview) = preview_text(&prefix) else {
                    return Ok(GitDiff {
                        binary: true,
                        too_large: true,
                        ..GitDiff::default()
                    });
                };
                let patch = new_patch(path, preview, "100644");
                return Ok(GitDiff {
                    patch,
                    too_large: true,
                    ..GitDiff::default()
                });
            }
            Err(error) => return Err(error),
        };
        let Some(after) = decode(bytes) else {
            return Ok(GitDiff::binary(String::new()));
        };
        return Ok(GitDiff {
            patch: new_patch(path, &after, mode),
            after,
            ..GitDiff::default()
        });
    }

    let staged = matches!(kind, DiffKind::Staged);
    let conflict = matches!(kind, DiffKind::Conflict);
    let mut args = vec![
        "-c",
        "core.quotePath=false",
        "-c",
        "diff.suppressBlankEmpty=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-relative",
        "--full-index",
        "--output-indicator-new=+",
        "--output-indicator-old=-",
        "--output-indicator-context= ",
        "--find-renames",
    ];
    if staged {
        args.push("--cached");
    }
    args.extend(["--", path]);
    if staged {
        if let Some(original) = original_path.filter(|original| *original != path) {
            args.push(original);
        }
    }
    let patch = execute(root, path_env, args, None, PATCH_LIMIT)
        .await?
        .success()
        .map_err(ExecutionError::Failed)?;
    let Some(patch) = decode(patch) else {
        return Ok(GitDiff::binary(String::new()));
    };
    let header = patch.lines().take_while(|line| !line.starts_with("@@"));
    let headers: Vec<_> = header.collect();
    if headers.iter().any(|line| {
        (line.starts_with("Binary files ") && line.ends_with(" differ"))
            || line == &"GIT binary patch"
    }) {
        return Ok(GitDiff::binary(patch));
    }
    if headers.iter().any(|line| {
        line.starts_with("Submodule ") || (line.starts_with("index ") && line.ends_with(" 160000"))
    }) {
        return Ok(GitDiff {
            patch,
            ..GitDiff::default()
        });
    }
    let added = headers.iter().any(|line| line.starts_with("new file mode"));
    let deleted = headers
        .iter()
        .any(|line| line.starts_with("deleted file mode"));
    let before = async {
        if added {
            return Ok(Vec::new());
        }
        if staged {
            return blob(
                root,
                path_env,
                format!("HEAD:{}", original_path.unwrap_or(path)),
            )
            .await;
        }
        if conflict {
            let result = blob(root, path_env, format!(":2:{path}")).await;
            return match result {
                Err(ExecutionError::Failed(_)) => Ok(Vec::new()),
                other => other,
            };
        }
        blob(root, path_env, format!(":{path}")).await
    };
    let after = async {
        if deleted {
            return Ok(Vec::new());
        }
        if staged {
            return blob(root, path_env, format!(":{path}")).await;
        }
        if conflict
            && tokio::fs::symlink_metadata(root.join(path))
                .await
                .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(Vec::new());
        }
        worktree(root, path).await.map(|(bytes, _)| bytes)
    };
    let (before, after) = match tokio::try_join!(before, after) {
        Ok(pair) => pair,
        Err(ExecutionError::OutputLimit(_)) => {
            return Ok(GitDiff {
                patch,
                too_large: true,
                ..GitDiff::default()
            });
        }
        Err(error) => return Err(error),
    };
    let (Some(before), Some(after)) = (decode(before), decode(after)) else {
        return Ok(GitDiff::binary(patch));
    };
    Ok(GitDiff {
        patch,
        before,
        after,
        ..GitDiff::default()
    })
}
