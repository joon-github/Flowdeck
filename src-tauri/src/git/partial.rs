use super::diff::{BLOB_LIMIT, PATCH_LIMIT, blob, quote_path};
use super::executor::{execute, git};
use super::{DiffKind, diff, validate_path};
use std::collections::BTreeSet;
use std::fmt::Write;
use std::{ffi::OsStr, path::Path};

const STALE: &str = "The diff changed. Review the refreshed changes and try again.";
const UNAVAILABLE: &str = "Partial staging is available for regular text files.";
const INVALID_HUNK: &str = "Select a hunk from the current diff.";
const INVALID_LINES: &str = "Select changed lines from the current hunk.";
const NO_NEWLINE: &str = "This selection would put a line without a final newline in the middle of the file. Select the complete change at the end of the file.";

pub async fn apply(
    root: &Path,
    path_env: &OsStr,
    path: &str,
    original_path: Option<&str>,
    kind: DiffKind,
    snapshot: &str,
    hunk: usize,
    lines: Option<&[usize]>,
) -> Result<(), String> {
    validate_path(path)?;
    if matches!(kind, DiffKind::Conflict) || snapshot.len() > PATCH_LIMIT {
        return Err(UNAVAILABLE.into());
    }
    let reverse = matches!(kind, DiffKind::Staged);
    let untracked = matches!(kind, DiffKind::Untracked);
    let latest = diff(root, path_env, path, original_path, kind).await?;
    if latest.patch != snapshot {
        return Err(STALE.into());
    }
    if latest.binary || latest.too_large {
        return Err(UNAVAILABLE.into());
    }
    if untracked {
        let paths = git(
            root,
            path_env,
            [
                "ls-files",
                "--others",
                "--exclude-standard",
                "-z",
                "--",
                path,
            ],
        )
        .await?;
        if paths.strip_suffix(&[0]) != Some(path.as_bytes()) {
            return Err(STALE.into());
        }
    }

    let modes = file_modes(&latest.patch)?;
    let (creating, deleting) = if reverse {
        (modes.deleted, modes.added)
    } else {
        (modes.added, modes.deleted)
    };
    let source = if reverse {
        &latest.after
    } else {
        &latest.before
    };
    let entry = index_entry(root, path_env, path).await?;
    match (creating, entry) {
        (Some(_), None) => {}
        (None, Some(id)) => {
            if blob(root, path_env, id).await? != source.as_bytes() {
                return Err(STALE.into());
            }
        }
        _ => return Err(STALE.into()),
    }

    let body = select_hunk(&latest.patch, source, reverse, hunk, lines)?;
    let patch = create_patch(path, source, creating, deleting, &body)?;
    for check in [true, false] {
        let mut args = vec![
            "apply",
            "--cached",
            "--whitespace=nowarn",
            "--no-ignore-whitespace",
        ];
        if check {
            args.push("--check");
        }
        args.push("-");
        execute(root, path_env, args, Some(patch.as_bytes()), BLOB_LIMIT)
            .await?
            .success()?;
    }
    Ok(())
}

async fn index_entry(root: &Path, path_env: &OsStr, path: &str) -> Result<Option<String>, String> {
    let output = git(root, path_env, ["ls-files", "--stage", "-z", "--", path]).await?;
    if output.is_empty() {
        return Ok(None);
    }
    let record = std::str::from_utf8(output.strip_suffix(&[0]).ok_or(UNAVAILABLE)?)
        .map_err(|_| UNAVAILABLE)?;
    let (header, name) = record.split_once('\t').ok_or(UNAVAILABLE)?;
    let mut fields = header.split(' ');
    let mode = fields.next().ok_or(UNAVAILABLE)?;
    let id = fields.next().ok_or(UNAVAILABLE)?;
    if fields.next() != Some("0") || fields.next().is_some() || name != path || !regular_mode(mode)
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(Some(id.to_owned()))
}

#[derive(Default)]
struct FileModes<'a> {
    added: Option<&'a str>,
    deleted: Option<&'a str>,
}

fn regular_mode(mode: &str) -> bool {
    matches!(mode, "100644" | "100755")
}

fn file_modes(patch: &str) -> Result<FileModes<'_>, String> {
    let mut headers = patch
        .split_terminator('\n')
        .take_while(|line| !line.starts_with("@@ "));
    if patch
        .split_terminator('\n')
        .filter(|line| line.starts_with("diff --git "))
        .count()
        != 1
        || !patch
            .split_terminator('\n')
            .any(|line| line.starts_with("@@ "))
    {
        return Err(UNAVAILABLE.into());
    }
    let mut modes = FileModes::default();
    for line in &mut headers {
        if let Some(mode) = line.strip_prefix("new file mode ") {
            modes.added = Some(mode);
        } else if let Some(mode) = line.strip_prefix("deleted file mode ") {
            modes.deleted = Some(mode);
        } else if let Some(mode) = line
            .strip_prefix("new mode ")
            .or_else(|| line.strip_prefix("old mode "))
            && !regular_mode(mode)
        {
            return Err(UNAVAILABLE.into());
        }
    }
    if modes
        .added
        .into_iter()
        .chain(modes.deleted)
        .any(|mode| !regular_mode(mode))
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(modes)
}

struct PatchLine<'a> {
    marker: char,
    content: &'a str,
    terminated: bool,
}

impl<'a> PatchLine<'a> {
    fn context(line: &'a str) -> Self {
        let content = line.strip_suffix('\n');
        Self {
            marker: ' ',
            content: content.unwrap_or(line),
            terminated: content.is_some(),
        }
    }
}

fn select_hunk<'a>(
    patch: &'a str,
    source: &'a str,
    reverse: bool,
    hunk: usize,
    lines: Option<&[usize]>,
) -> Result<Vec<PatchLine<'a>>, String> {
    let selected = lines.map(|lines| lines.iter().copied().collect::<BTreeSet<_>>());
    if lines
        .zip(selected.as_ref())
        .is_some_and(|(lines, selected)| selected.is_empty() || lines.len() != selected.len())
    {
        return Err(INVALID_LINES.into());
    }

    let (header_index, header) = patch
        .split_terminator('\n')
        .enumerate()
        .filter(|(_, line)| line.starts_with("@@ "))
        .nth(hunk)
        .ok_or(INVALID_HUNK)?;
    let range = header
        .split_ascii_whitespace()
        .nth(if reverse { 2 } else { 1 })
        .ok_or(INVALID_HUNK)?;
    let range = range
        .strip_prefix(if reverse { '+' } else { '-' })
        .ok_or(INVALID_HUNK)?;
    let (start, count) = range.split_once(',').unwrap_or((range, "1"));
    let start = start.parse::<usize>().map_err(|_| INVALID_HUNK)?;
    let count = count.parse::<usize>().map_err(|_| INVALID_HUNK)?;
    let offset = if count == 0 {
        start
    } else {
        start.checked_sub(1).ok_or(INVALID_HUNK)?
    };
    let mut source = source.split_inclusive('\n').map(PatchLine::context);
    let mut result = Vec::new();
    for _ in 0..offset {
        result.push(source.next().ok_or(STALE)?);
    }

    let mut body = patch
        .split_terminator('\n')
        .skip(header_index + 1)
        .take_while(|line| !line.starts_with("@@ "))
        .enumerate()
        .peekable();
    let mut matched = 0;
    let mut consumed = 0;
    let deletion = if reverse { '+' } else { '-' };
    while let Some((index, line)) = body.next() {
        let marker = match line.as_bytes().first() {
            Some(&marker @ (b' ' | b'-' | b'+')) => char::from(marker),
            _ => return Err(INVALID_HUNK.into()),
        };
        let terminated = !body
            .next_if(|(_, line)| *line == "\\ No newline at end of file")
            .is_some();
        let mut line = PatchLine {
            marker,
            content: &line[1..],
            terminated,
        };
        let chosen = marker != ' ' && selected.as_ref().is_none_or(|lines| lines.contains(&index));
        if chosen {
            matched += 1;
        }
        if marker == ' ' || marker == deletion {
            let indexed = source.next().ok_or(STALE)?;
            if line.content != indexed.content || line.terminated != indexed.terminated {
                return Err(STALE.into());
            }
            consumed += 1;
            line.marker = if chosen { '-' } else { ' ' };
        } else if chosen {
            line.marker = '+';
        } else {
            continue;
        }
        result.push(line);
    }
    if consumed != count
        || matched == 0
        || selected.is_some_and(|selected| selected.len() != matched)
    {
        return Err(INVALID_LINES.into());
    }
    result.extend(source);
    Ok(result)
}

fn create_patch(
    path: &str,
    source: &str,
    create: Option<&str>,
    delete: Option<&str>,
    body: &[PatchLine<'_>],
) -> Result<String, String> {
    let mut output_lines = body.iter().filter(|line| line.marker != '-').peekable();
    let mut after_count = 0;
    while let Some(line) = output_lines.next() {
        if !line.terminated && output_lines.peek().is_some() {
            return Err(NO_NEWLINE.into());
        }
        after_count += 1;
    }

    let old = quote_path('a', path);
    let new = quote_path('b', path);
    let delete = delete.filter(|_| after_count == 0);
    let mut patch = format!("diff --git {old} {new}\n");
    if let Some(mode) = create {
        writeln!(patch, "new file mode {mode}").unwrap();
    }
    if let Some(mode) = delete {
        writeln!(patch, "deleted file mode {mode}").unwrap();
    }
    let old = if create.is_some() { "/dev/null" } else { &old };
    let new = if delete.is_some() { "/dev/null" } else { &new };
    let before_count = source.split_inclusive('\n').count();
    let before_start = usize::from(before_count != 0);
    let after_start = usize::from(after_count != 0);
    writeln!(
        patch,
        "--- {old}\n+++ {new}\n@@ -{before_start},{before_count} +{after_start},{after_count} @@"
    )
    .unwrap();
    for line in body {
        writeln!(patch, "{}{}", line.marker, line.content).unwrap();
        if !line.terminated {
            patch.push_str("\\ No newline at end of file\n");
        }
    }
    Ok(patch)
}

#[cfg(test)]
mod tests;
