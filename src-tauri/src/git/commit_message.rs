use super::executor::git;
use std::collections::hash_map::DefaultHasher;
use std::ffi::OsStr;
use std::hash::{Hash, Hasher};
use std::path::Path;

const TOTAL_LIMIT: usize = 48 * 1024;
const FILE_LIMIT: usize = 8 * 1024;

#[derive(Clone, Debug)]
pub struct CommitSnapshot {
    pub head: Option<String>,
    pub branch: Option<String>,
    pub files: Vec<String>,
    pub stat: String,
    pub diff: String,
    pub commits: Vec<String>,
    pub truncated: bool,
    pub fingerprint: String,
}

pub async fn commit_snapshot(root: &Path, path_env: &OsStr, all: bool) -> Result<CommitSnapshot, String> {
    let head = rev(root, path_env, ["rev-parse", "HEAD"]).await;
    let branch = rev(root, path_env, ["branch", "--show-current"]).await;
    let staged = text(root, path_env, ["diff", "--cached", "--no-color", "--no-ext-diff", "--no-textconv"]).await?;
    let staged_names = names(root, path_env, ["diff", "--cached", "--name-status", "-z"]).await?;
    let (files, diff, truncated) = if all {
        let unstaged = text(root, path_env, ["diff", "--no-color", "--no-ext-diff", "--no-textconv"]).await?;
        let mut unstaged_names = names(root, path_env, ["diff", "--name-status", "-z"]).await?;
        let untracked = untracked(root, path_env).await?;
        let mut files = staged_names;
        files.append(&mut unstaged_names);
        files.extend(untracked.iter().map(|(path, _)| path.clone()));
        files.sort();
        files.dedup();
        let mut raw = String::new();
        raw.push_str(&staged);
        raw.push_str(&unstaged);
        for (path, body) in untracked {
            raw.push_str(&body);
            let _ = path;
        }
        let (diff, cut) = limit_diff(&raw);
        (files, diff, cut)
    } else {
        if staged.trim().is_empty() && staged_names.is_empty() {
            return Err("스테이징된 변경이 없습니다.".into());
        }
        let (diff, cut) = limit_diff(&staged);
        (staged_names, diff, cut)
    };
    if files.is_empty() && diff.trim().is_empty() {
        return Err("커밋할 변경사항이 없습니다.".into());
    }
    let stat = if all {
        let cached = text(root, path_env, ["diff", "--cached", "--stat"]).await.unwrap_or_default();
        let worktree = text(root, path_env, ["diff", "--stat"]).await.unwrap_or_default();
        format!("{cached}{worktree}")
    } else {
        text(root, path_env, ["diff", "--cached", "--stat"]).await.unwrap_or_default()
    };
    let commits = log(root, path_env).await;
    let fingerprint = fingerprint(&head, &branch, all, &files, &diff);
    Ok(CommitSnapshot { head, branch, files, stat, diff, commits, truncated, fingerprint })
}

async fn rev(root: &Path, path_env: &OsStr, args: [&str; 2]) -> Option<String> {
    let text = String::from_utf8(git(root, path_env, args).await.ok()?).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

async fn text(root: &Path, path_env: &OsStr, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<String, String> {
    Ok(String::from_utf8_lossy(&git(root, path_env, args).await?).into_owned())
}

async fn names(root: &Path, path_env: &OsStr, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<Vec<String>, String> {
    let bytes = git(root, path_env, args).await?;
    let mut parts = bytes.split(|byte| *byte == 0).filter(|part| !part.is_empty());
    let mut files = Vec::new();
    while let Some(status) = parts.next() {
        let status = String::from_utf8_lossy(status);
        let Some(path) = parts.next() else { break };
        let path = String::from_utf8_lossy(path);
        if status.starts_with('R') || status.starts_with('C') {
            if let Some(destination) = parts.next() {
                files.push(String::from_utf8_lossy(destination).into_owned());
            }
        } else {
            files.push(path.into_owned());
        }
    }
    Ok(files)
}

async fn untracked(root: &Path, path_env: &OsStr) -> Result<Vec<(String, String)>, String> {
    let bytes = git(root, path_env, ["ls-files", "--others", "--exclude-standard", "-z"]).await?;
    let mut files = Vec::new();
    for path in bytes.split(|byte| *byte == 0).filter(|part| !part.is_empty()) {
        let path = String::from_utf8_lossy(path).into_owned();
        if path.contains('\0') || path.len() > 4096 || path.split('/').any(|part| part == "..") { continue }
        let full = root.join(&path);
        let body = match tokio::fs::read(&full).await {
            Ok(bytes) if bytes.contains(&0) || bytes.len() > FILE_LIMIT => format!("diff --git a/{path} b/{path}\n[binary or large untracked file omitted]\n"),
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                let mut diff = format!("diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n");
                for line in text.lines().take(200) {
                    diff.push('+');
                    diff.push_str(line);
                    diff.push('\n');
                }
                diff
            }
            Err(_) => format!("diff --git a/{path} b/{path}\n[untracked file could not be read]\n"),
        };
        files.push((path, body));
    }
    Ok(files)
}

async fn log(root: &Path, path_env: &OsStr) -> Vec<String> {
    let Ok(bytes) = git(root, path_env, ["log", "-5", "--format=%s"]).await else { return Vec::new() };
    String::from_utf8_lossy(&bytes).lines().take(5).map(|line| line.chars().take(200).collect()).filter(|line: &String| !line.is_empty()).collect()
}

fn limit_diff(raw: &str) -> (String, bool) {
    let mut truncated = false;
    let mut output = String::new();
    for chunk in split_diffs(raw) {
        let mut chunk = shrink_special(&chunk, &mut truncated);
        if chunk.len() > FILE_LIMIT {
            truncated = true;
            chunk = format!("{}\n[file diff truncated]\n", chunk.chars().take(FILE_LIMIT).collect::<String>());
        }
        if output.len() + chunk.len() > TOTAL_LIMIT {
            truncated = true;
            output.push_str("\n[remaining diffs omitted]\n");
            break;
        }
        output.push_str(&chunk);
        if !output.ends_with('\n') { output.push('\n'); }
    }
    (output, truncated)
}

fn split_diffs(raw: &str) -> Vec<String> {
    if raw.is_empty() { return Vec::new(); }
    let mut parts = Vec::new();
    let mut rest = raw;
    if !rest.starts_with("diff --git ") {
        if let Some(index) = rest.find("diff --git ") {
            parts.push(rest[..index].to_owned());
            rest = &rest[index..];
        } else {
            return vec![raw.to_owned()];
        }
    }
    while let Some(next) = rest[10..].find("diff --git ") {
        let end = next + 10;
        parts.push(rest[..end].to_owned());
        rest = &rest[end..];
    }
    if !rest.is_empty() { parts.push(rest.to_owned()); }
    parts
}

fn shrink_special(chunk: &str, truncated: &mut bool) -> String {
    let path = chunk.lines().next().and_then(|line| line.strip_prefix("diff --git ")).unwrap_or("");
    let name = path.rsplit(' ').next().unwrap_or(path).trim_start_matches("b/");
    let lower = name.to_ascii_lowercase();
    let lock = lower.ends_with("package-lock.json") || lower.ends_with("yarn.lock") || lower.ends_with("pnpm-lock.yaml") || lower.ends_with("cargo.lock");
    let generated = lower.contains("/dist/") || lower.ends_with(".min.js") || lower.ends_with(".min.css");
    if lock || generated {
        *truncated = true;
        return format!("diff --git a/{name} b/{name}\n[{} changed; diff omitted]\n", if lock { "lockfile" } else { "generated file" });
    }
    chunk.to_owned()
}

fn fingerprint(head: &Option<String>, branch: &Option<String>, all: bool, files: &[String], diff: &str) -> String {
    let mut hasher = DefaultHasher::new();
    head.hash(&mut hasher);
    branch.hash(&mut hasher);
    all.hash(&mut hasher);
    files.hash(&mut hasher);
    diff.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
