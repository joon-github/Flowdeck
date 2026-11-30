use super::index::IndexLock;
use super::worktree::{STALE, Target, WorkingFile};
use super::{ConflictData, ConflictResolution};
use crate::git::diff::{BLOB_LIMIT, blob, decode};
use crate::git::executor::{ExecutionError, execute, execute_with_index, git};
use std::ffi::OsStr;
use std::path::Path;

const DEFAULT_MARKER_SIZE: usize = 7;
const UNSUPPORTED_TEXT: &str =
    "Binary or non-UTF-8 files must be resolved in the project terminal.";
const TOO_LARGE: &str = "This conflict exceeds the text editor size limit.";

struct Stage<'a> {
    mode: &'a str,
    oid: &'a str,
}

impl Stage<'_> {
    fn is_regular(&self) -> bool {
        matches!(self.mode, "100644" | "100755")
    }
}

fn parse_stages<'a>(raw: &'a [u8], path: &str) -> Result<[Option<Stage<'a>>; 3], String> {
    let mut stages = [None, None, None];
    for entry in raw
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let Some(separator) = entry.iter().position(|byte| *byte == b'\t') else {
            return Err("Git returned malformed conflict stages".into());
        };
        if &entry[separator + 1..] != path.as_bytes() {
            continue;
        }
        let fields = std::str::from_utf8(&entry[..separator])
            .map_err(|_| "Git returned malformed conflict stages")?;
        let mut fields = fields.split(' ');
        let (mode, oid, stage) = match (fields.next(), fields.next(), fields.next()) {
            (Some(mode), Some(oid), Some(stage)) => (mode, oid, stage),
            _ => return Err("Git returned malformed conflict stages".into()),
        };
        let slot = match stage {
            "1" => 0,
            "2" => 1,
            "3" => 2,
            _ => return Err("Git returned malformed conflict stages".into()),
        };
        if !valid_oid(oid) || stages[slot].is_some() {
            return Err("Git returned malformed conflict stages".into());
        }
        stages[slot] = Some(Stage { mode, oid });
    }
    if stages.iter().all(Option::is_none) {
        return Err("This path no longer has unmerged Git stages. Reload it and try again.".into());
    }
    Ok(stages)
}

fn valid_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn parse_oid(bytes: &[u8]) -> Result<String, String> {
    let oid = std::str::from_utf8(bytes)
        .map_err(|_| "Git returned an invalid object ID")?
        .trim();
    if !valid_oid(oid) {
        return Err("Git returned an invalid object ID".into());
    }
    Ok(oid.into())
}

fn limited_text(output: Result<Vec<u8>, ExecutionError>) -> Result<String, String> {
    match output {
        Ok(bytes) => decode(bytes).ok_or_else(|| UNSUPPORTED_TEXT.into()),
        Err(ExecutionError::OutputLimit(_)) => Err(TOO_LARGE.into()),
        Err(error) => Err(error.into()),
    }
}

async fn stage_text(
    root: &Path,
    path_env: &OsStr,
    stage: Option<&Stage<'_>>,
) -> Result<Option<String>, String> {
    let Some(stage) = stage else { return Ok(None) };
    if !stage.is_regular() {
        return Err(
            "Symbolic link and submodule conflicts must be resolved in the project terminal."
                .into(),
        );
    }
    limited_text(blob(root, path_env, stage.oid.into()).await).map(Some)
}

struct Attributes {
    marker_size: usize,
    binary: bool,
}

async fn attributes(root: &Path, path_env: &OsStr, path: &str) -> Result<Attributes, String> {
    let raw = git(
        root,
        path_env,
        [
            "check-attr",
            "-z",
            "diff",
            "merge",
            "conflict-marker-size",
            "--",
            path,
        ],
    )
    .await?;
    let attrs = raw.split(|byte| *byte == 0).collect::<Vec<_>>();
    let mut result = Attributes {
        marker_size: DEFAULT_MARKER_SIZE,
        binary: false,
    };
    for attr in attrs.chunks_exact(3) {
        match (attr[1], attr[2]) {
            (b"diff", b"unset") | (b"merge", b"unset" | b"binary") => result.binary = true,
            (b"conflict-marker-size", value) => {
                if let Some(length) = std::str::from_utf8(value)
                    .ok()
                    .and_then(|value| value.parse::<usize>().ok())
                    .filter(|length| *length > 0)
                {
                    result.marker_size = length.min(BLOB_LIMIT + 1);
                }
            }
            _ => {}
        }
    }
    Ok(result)
}

fn take_text(
    result: Result<Option<String>, String>,
    reason: &mut Option<String>,
) -> Option<String> {
    match result {
        Ok(text) => text,
        Err(error) => {
            reason.get_or_insert(error);
            None
        }
    }
}

struct State {
    attrs: Attributes,
    target: Result<Target, String>,
    current: Result<Option<WorkingFile>, String>,
    stage_bytes: Vec<u8>,
}

impl State {
    async fn read(root: &Path, path_env: &OsStr, path: &str) -> Result<Self, String> {
        let (stage_bytes, attrs) = tokio::try_join!(
            git(root, path_env, ["ls-files", "-u", "-z", "--", path]),
            attributes(root, path_env, path),
        )?;
        parse_stages(&stage_bytes, path)?;
        let target = Target::open(root, path);
        let current = match &target {
            Ok(target) => target.read(),
            Err(error) => Err(error.clone()),
        };
        Ok(Self {
            attrs,
            target,
            current,
            stage_bytes,
        })
    }

    async fn snapshot(&self, root: &Path, path_env: &OsStr, path: &str) -> Result<String, String> {
        let current = self.current.as_ref().map_err(Clone::clone)?;
        let mut bytes = self.stage_bytes.clone();
        bytes.extend_from_slice(path.as_bytes());
        bytes.push(0);
        bytes.extend(self.attrs.marker_size.to_le_bytes());
        bytes.push(u8::from(self.attrs.binary));
        if let Some(current) = current {
            bytes.push(1);
            current.fingerprint(&mut bytes);
        } else {
            bytes.push(0);
        }
        let oid = execute(
            root,
            path_env,
            ["hash-object", "--stdin"],
            Some(&bytes),
            128,
        )
        .await?
        .success()?;
        parse_oid(&oid)
    }
}

pub(super) async fn inspect(
    root: &Path,
    path_env: &OsStr,
    path: &str,
) -> Result<ConflictData, String> {
    let state = State::read(root, path_env, path).await?;
    let stages = parse_stages(&state.stage_bytes, path)?;
    let (base, ours, theirs) = tokio::join!(
        stage_text(root, path_env, stages[0].as_ref()),
        stage_text(root, path_env, stages[1].as_ref()),
        stage_text(root, path_env, stages[2].as_ref()),
    );
    let mut reason = state.attrs.binary.then(|| UNSUPPORTED_TEXT.into());
    let base = take_text(base, &mut reason);
    let ours = take_text(ours, &mut reason);
    let theirs = take_text(theirs, &mut reason);
    let current = take_text(
        state
            .current
            .as_ref()
            .map(|file| file.as_ref().map(|file| file.text.clone()))
            .map_err(Clone::clone),
        &mut reason,
    );
    let snapshot = if reason.is_none() {
        state.snapshot(root, path_env, path).await?
    } else {
        String::new()
    };
    Ok(ConflictData {
        base,
        ours,
        theirs,
        current,
        snapshot,
        editable: reason.is_none(),
        reason,
        marker_size: (state.attrs.marker_size != DEFAULT_MARKER_SIZE)
            .then_some(state.attrs.marker_size),
    })
}

fn has_markers(content: &str, size: usize) -> bool {
    [b'<', b'>', b'|'].iter().any(|marker| {
        content.lines().any(|line| {
            let bytes = line.as_bytes();
            bytes
                .get(..size)
                .is_some_and(|prefix| prefix.iter().all(|byte| byte == marker))
                && matches!(bytes.get(size), None | Some(b' '))
        })
    })
}

struct Replacement {
    text: String,
    mode: &'static str,
    oid: String,
    permissions: u32,
}

pub(super) async fn resolve(
    root: &Path,
    path_env: &OsStr,
    path: &str,
    snapshot: &str,
    resolution: ConflictResolution,
) -> Result<(), String> {
    let mut lock = IndexLock::acquire(root, path_env).await?;
    let state = State::read(root, path_env, path).await?;
    let stages = parse_stages(&state.stage_bytes, path)?;
    if !valid_oid(snapshot) || state.snapshot(root, path_env, path).await.as_deref() != Ok(snapshot)
    {
        return Err(STALE.into());
    }
    if state.attrs.binary {
        return Err(UNSUPPORTED_TEXT.into());
    }
    tokio::try_join!(
        stage_text(root, path_env, stages[0].as_ref()),
        stage_text(root, path_env, stages[1].as_ref()),
        stage_text(root, path_env, stages[2].as_ref()),
    )?;
    let current = state.current.as_ref().map_err(Clone::clone)?.as_ref();
    let target = state.target.as_ref().map_err(Clone::clone)?;
    let index = lock.copy_for_git()?;
    let path_argument = format!("--path={path}");
    let replacement = match resolution {
        ConflictResolution::Delete => {
            if stages[1].is_some() && stages[2].is_some() {
                return Err("Neither side deleted this file.".into());
            }
            None
        }
        ConflictResolution::Ours | ConflictResolution::Theirs => {
            let side = if matches!(resolution, ConflictResolution::Ours) {
                1
            } else {
                2
            };
            let stage = stages[side]
                .as_ref()
                .ok_or("This side deleted the file. Choose Stage deletion to confirm.")?;
            let result = execute_with_index(
                root,
                path_env,
                ["cat-file", "--filters", &path_argument, stage.oid],
                None,
                BLOB_LIMIT,
                index,
            )
            .await;
            let text = limited_text(
                result.and_then(|output| output.success().map_err(ExecutionError::Failed)),
            )?;
            let current_mode = current.map(WorkingFile::permissions).unwrap_or(0o644);
            let permissions = if stage.mode == "100755" {
                current_mode | ((current_mode & 0o444) >> 2) | 0o100
            } else {
                current_mode & !0o111
            };
            Some(Replacement {
                text,
                mode: if stage.mode == "100755" {
                    "100755"
                } else {
                    "100644"
                },
                oid: stage.oid.into(),
                permissions,
            })
        }
        ConflictResolution::Manual { content } => {
            if content.len() > BLOB_LIMIT {
                return Err(TOO_LARGE.into());
            }
            if content.contains('\0') {
                return Err(UNSUPPORTED_TEXT.into());
            }
            if has_markers(&content, DEFAULT_MARKER_SIZE)
                || has_markers(&content, state.attrs.marker_size)
            {
                return Err(
                    "Remove the remaining conflict markers before staging the result.".into(),
                );
            }
            let oid = execute_with_index(
                root,
                path_env,
                ["hash-object", "-w", "--stdin", &path_argument],
                Some(content.as_bytes()),
                128,
                index,
            )
            .await?
            .success()?;
            let default_mode = stages[1]
                .as_ref()
                .or(stages[2].as_ref())
                .or(stages[0].as_ref())
                .map(|stage| stage.mode);
            let permissions = current.map(WorkingFile::permissions).unwrap_or(
                if default_mode == Some("100755") {
                    0o755
                } else {
                    0o644
                },
            );
            let mode = if permissions & 0o100 != 0 {
                "100755"
            } else {
                "100644"
            };
            Some(Replacement {
                text: content,
                mode,
                oid: parse_oid(&oid)?,
                permissions,
            })
        }
    };

    let oid_length = stages.iter().flatten().next().unwrap().oid.len();
    let mut records = format!("0 {}\t{path}\0", "0".repeat(oid_length));
    if let Some(file) = &replacement {
        records.push_str(&format!("{} {}\t{path}\0", file.mode, file.oid));
    }
    execute_with_index(
        root,
        path_env,
        ["update-index", "-z", "--index-info"],
        Some(records.as_bytes()),
        4096,
        index,
    )
    .await?
    .success()?;
    lock.prepare_publish()?;
    target.apply(
        root,
        path,
        current,
        replacement
            .as_ref()
            .map(|file| (file.text.as_str(), file.permissions)),
        || lock.publish(),
    )
}
