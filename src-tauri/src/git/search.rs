use super::executor::{git, git_command};
use serde::{Deserialize, Serialize};
use std::{ffi::OsStr, path::Path, process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

const MATCH_LIMIT: usize = 2000;
const QUERY_LIMIT: usize = 1000;
const PREVIEW_CHARS: usize = 300;
const PREVIEW_CONTEXT: usize = 60;
const STDERR_LIMIT: u64 = 64 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(15);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextQuery {
    pub query: String,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub whole_word: bool,
    #[serde(default)]
    pub regex: bool,
    /// Comma-separated globs; a file must match one of them when any are given.
    #[serde(default)]
    pub include: String,
    #[serde(default)]
    pub exclude: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextMatch {
    pub path: String,
    pub line: u32,
    pub character: u32,
    pub preview: String,
    pub preview_start: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextSearch {
    pub matches: Vec<TextMatch>,
    pub truncated: bool,
}

/// Tracked and untracked files that are not ignored, relative to the repository root.
pub async fn files(root: &Path, path_env: &OsStr) -> Result<Vec<String>, String> {
    let bytes = git(
        root,
        path_env,
        [
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--deduplicate",
        ],
    )
    .await?;
    Ok(bytes
        .split(|byte| *byte == 0)
        .filter_map(|path| std::str::from_utf8(path).ok())
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect())
}

pub async fn text(root: &Path, path_env: &OsStr, query: &TextQuery) -> Result<TextSearch, String> {
    let pattern = query.query.as_str();
    let include = globs(&query.include);
    let exclude = globs(&query.exclude);
    let wanted = |path: &str| {
        (include.is_empty() || include.iter().any(|glob| path_matches(glob, path)))
            && !exclude.iter().any(|glob| path_matches(glob, path))
    };
    if pattern.is_empty() || pattern.len() > QUERY_LIMIT || pattern.contains(['\0', '\n', '\r']) {
        return Err("검색어는 한 줄, 1000자 이하로 입력하세요.".into());
    }
    if query.include.len() > QUERY_LIMIT || query.exclude.len() > QUERY_LIMIT {
        return Err("포함/제외 경로는 1000자 이하로 입력하세요.".into());
    }
    let mut arguments = vec![
        "grep",
        "--untracked",
        "-I",
        "-n",
        "--column",
        "-z",
        "--no-color",
        "--full-name",
    ];
    if !query.case_sensitive {
        arguments.push("-i");
    }
    if query.whole_word {
        arguments.push("-w");
    }
    arguments.push(if query.regex { "-E" } else { "-F" });
    arguments.extend(["-e", pattern]);

    let mut command = git_command(root, path_env, arguments);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let errors = tokio::spawn(async move {
        let mut bytes = Vec::new();
        let _ = stderr.take(STDERR_LIMIT).read_to_end(&mut bytes).await;
        bytes
    });

    let collect = async {
        let mut reader = BufReader::new(stdout);
        let mut matches = Vec::new();
        let mut record = Vec::new();
        loop {
            record.clear();
            if reader.read_until(b'\n', &mut record).await? == 0 {
                return Ok::<_, std::io::Error>((matches, false));
            }
            if matches.len() >= MATCH_LIMIT {
                return Ok((matches, true));
            }
            matches.extend(parse_match(&record).filter(|found| wanted(&found.path)));
        }
    };
    let (matches, truncated) = match tokio::time::timeout(TIME_LIMIT, collect).await {
        Ok(result) => result.map_err(|error| error.to_string())?,
        Err(_) => return Err("검색 시간이 초과되었습니다. 검색어를 더 구체적으로 입력하세요.".into()),
    };
    if truncated {
        let _ = child.kill().await;
        return Ok(TextSearch { matches, truncated });
    }
    let status = child.wait().await.map_err(|error| error.to_string())?;
    // git grep exits with 1 when nothing matched.
    if matches!(status.code(), Some(0 | 1)) {
        return Ok(TextSearch { matches, truncated });
    }
    let detail = String::from_utf8_lossy(&errors.await.unwrap_or_default()).trim().to_owned();
    Err(if detail.is_empty() {
        format!("Git grep exited with {status}")
    } else {
        detail
    })
}

fn globs(list: &str) -> Vec<&str> {
    list.split(',')
        .map(|glob| glob.trim().trim_start_matches("./").trim_start_matches('/').trim_end_matches('/'))
        .filter(|glob| !glob.is_empty())
        .collect()
}

/// VS Code style: a glob without `/` matches any path segment (a file name or a folder anywhere);
/// otherwise it matches from the root, and a matching folder includes everything below it.
fn path_matches(glob: &str, path: &str) -> bool {
    let glob = glob.as_bytes();
    if !glob.contains(&b'/') {
        return path.split('/').any(|segment| glob_matches(glob, segment.as_bytes()));
    }
    let path = path.as_bytes();
    glob_matches(glob, path)
        || path
            .iter()
            .enumerate()
            .any(|(index, byte)| *byte == b'/' && glob_matches(glob, &path[..index]))
}

fn glob_matches(glob: &[u8], text: &[u8]) -> bool {
    match glob {
        [] => text.is_empty(),
        [b'*', b'*', b'/', rest @ ..] => {
            glob_matches(rest, text)
                || text
                    .iter()
                    .enumerate()
                    .any(|(index, byte)| *byte == b'/' && glob_matches(rest, &text[index + 1..]))
        }
        [b'*', b'*', rest @ ..] => (0..=text.len()).any(|index| glob_matches(rest, &text[index..])),
        [b'*', rest @ ..] => (0..=text.len())
            .take_while(|index| *index == 0 || text[index - 1] != b'/')
            .any(|index| glob_matches(rest, &text[index..])),
        [b'?', rest @ ..] => matches!(text, [first, tail @ ..] if *first != b'/' && glob_matches(rest, tail)),
        [expected, rest @ ..] => matches!(text, [first, tail @ ..] if first == expected && glob_matches(rest, tail)),
    }
}

fn utf16_len(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

fn parse_match(record: &[u8]) -> Option<TextMatch> {
    let record = record.strip_suffix(b"\n").unwrap_or(record);
    let mut fields = record.splitn(4, |byte| *byte == 0);
    let path = std::str::from_utf8(fields.next()?).ok()?.to_owned();
    let line: u32 = std::str::from_utf8(fields.next()?).ok()?.parse().ok()?;
    let column: usize = std::str::from_utf8(fields.next()?).ok()?.parse().ok()?;
    let text = fields.next()?;
    let text = text.strip_suffix(b"\r").unwrap_or(text);
    let before = String::from_utf8_lossy(&text[..column.saturating_sub(1).min(text.len())]);
    let full = String::from_utf8_lossy(text);

    let skipped = before.chars().count().saturating_sub(PREVIEW_CONTEXT);
    let (preview, preview_start) = if full.chars().count() <= PREVIEW_CHARS {
        (full.into_owned(), 0)
    } else {
        let prefix: String = full.chars().take(skipped).collect();
        let preview: String = full.chars().skip(skipped).take(PREVIEW_CHARS).collect();
        (preview, utf16_len(&prefix))
    };
    Some(TextMatch {
        path,
        line: line.checked_sub(1)?,
        character: utf16_len(&before),
        preview,
        preview_start,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs};

    async fn repository() -> (tempfile::TempDir, std::ffi::OsString) {
        let temp = tempfile::tempdir().unwrap();
        let path_env = env::var_os("PATH").unwrap();
        git(temp.path(), &path_env, ["init", "-b", "main"]).await.unwrap();
        (temp, path_env)
    }

    fn query(text: &str) -> TextQuery {
        TextQuery {
            query: text.into(),
            case_sensitive: false,
            whole_word: false,
            regex: false,
            include: String::new(),
            exclude: String::new(),
        }
    }

    #[tokio::test]
    async fn lists_tracked_and_untracked_files_but_not_ignored_ones() {
        let (temp, path_env) = repository().await;
        let root = temp.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(root.join(".gitignore"), "target/\n").unwrap();
        fs::create_dir(root.join("target")).unwrap();
        fs::write(root.join("target/out"), "build\n").unwrap();
        git(root, &path_env, ["add", "src/main.rs"]).await.unwrap();

        let mut listed = files(root, &path_env).await.unwrap();
        listed.sort();
        assert_eq!(listed, [".gitignore", "src/main.rs"]);
    }

    #[tokio::test]
    async fn finds_literal_text_with_editor_positions_and_skips_binary_and_ignored_files() {
        let (temp, path_env) = repository().await;
        let root = temp.path();
        fs::write(root.join("a.ts"), "const 한글 = 'Needle(1)'\nneedle\n").unwrap();
        fs::write(root.join("blob.bin"), b"needle\0binary").unwrap();
        fs::write(root.join(".gitignore"), "ignored.txt\n").unwrap();
        fs::write(root.join("ignored.txt"), "needle\n").unwrap();

        let found = text(root, &path_env, &query("needle(")).await.unwrap();
        assert!(!found.truncated);
        assert_eq!(
            found.matches,
            [TextMatch {
                path: "a.ts".into(),
                line: 0,
                character: 12,
                preview: "const 한글 = 'Needle(1)'".into(),
                preview_start: 0,
            }]
        );

        let exact = TextQuery { case_sensitive: true, ..query("needle") };
        let found = text(root, &path_env, &exact).await.unwrap();
        assert_eq!(found.matches.iter().map(|m| (m.path.as_str(), m.line)).collect::<Vec<_>>(), [("a.ts", 1)]);

        let regex = TextQuery { regex: true, ..query("^NEEDLE$") };
        assert_eq!(text(root, &path_env, &regex).await.unwrap().matches.len(), 1);
        assert!(text(root, &path_env, &query("absent")).await.unwrap().matches.is_empty());
        assert!(text(root, &path_env, &query("")).await.is_err());
        assert!(text(root, &path_env, &TextQuery { regex: true, ..query("(") }).await.is_err());
    }

    #[test]
    fn long_lines_are_previewed_around_the_match() {
        let line = format!("{}needle{}", "x".repeat(500), "y".repeat(500));
        let record = format!("min.js\x001\x00501\x00{line}\n");
        let found = parse_match(record.as_bytes()).unwrap();
        assert_eq!(found.character, 500);
        assert_eq!(found.preview_start, 440);
        assert_eq!(found.preview.chars().count(), PREVIEW_CHARS);
        assert!(found.preview.starts_with(&"x".repeat(60)));
        assert_eq!(&found.preview[60..66], "needle");
    }

    #[test]
    fn globs_match_names_anywhere_and_rooted_folders() {
        assert!(path_matches("*.ts", "src/app/App.ts"));
        assert!(!path_matches("*.ts", "src/app/App.tsx"));
        assert!(path_matches("node_modules", "web/node_modules/a/index.js"));
        assert!(path_matches("src/features", "src/features/home/Home.tsx"));
        assert!(!path_matches("src/features", "lib/src/features/a.ts"));
        assert!(path_matches("src/**/*.test.tsx", "src/features/home/Home.test.tsx"));
        assert!(path_matches("src/**/*.test.tsx", "src/Home.test.tsx"));
        assert!(!path_matches("src/*.tsx", "src/features/Home.tsx"));
        assert!(path_matches("src-?auri", "src-tauri/src/lib.rs"));
        assert_eq!(globs(" *.ts, ./docs/ ,,"), ["*.ts", "docs"]);
    }

    #[tokio::test]
    async fn include_and_exclude_globs_filter_text_matches() {
        let (temp, path_env) = repository().await;
        let root = temp.path();
        fs::create_dir_all(root.join("src/generated")).unwrap();
        fs::write(root.join("src/a.ts"), "needle\n").unwrap();
        fs::write(root.join("src/generated/b.ts"), "needle\n").unwrap();
        fs::write(root.join("notes.md"), "needle\n").unwrap();

        let filtered = TextQuery { include: "*.ts".into(), exclude: "generated".into(), ..query("needle") };
        let found = text(root, &path_env, &filtered).await.unwrap();
        assert_eq!(found.matches.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["src/a.ts"]);
    }
}
