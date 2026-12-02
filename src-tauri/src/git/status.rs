use serde::Serialize;

#[derive(Debug, Serialize, PartialEq, Eq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitFile {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_path: Option<String>,
    pub index_status: char,
    pub work_tree_status: char,
}

#[derive(Debug, Serialize, PartialEq, Eq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub repository_id: String,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
    pub staged: Vec<GitFile>,
    pub unstaged: Vec<GitFile>,
    pub conflicts: Vec<GitFile>,
    pub untracked: Vec<GitFile>,
    pub is_detached_head: bool,
    pub is_unborn: bool,
    pub in_progress: Option<super::InProgress>,
    pub head: Option<String>,
    pub revision: u64,
}

fn fields(record: &str, count: usize) -> Result<(&str, &str), String> {
    let mut fields = record.splitn(count, ' ');
    let marks = fields.nth(1).ok_or("Malformed Git status flags")?;
    let path = fields.last().ok_or("Missing Git status path")?;
    Ok((marks, path))
}

fn file(path: &str, original_path: Option<&str>, marks: &str) -> Result<GitFile, String> {
    let mut marks = marks.chars();
    let index_status = marks.next().ok_or("Missing Git index status")?;
    let work_tree_status = marks.next().ok_or("Missing Git work tree status")?;
    Ok(GitFile {
        path: path.to_owned(),
        original_path: original_path.map(str::to_owned),
        index_status,
        work_tree_status,
    })
}

pub(super) fn parse(bytes: &[u8], repository_id: &str, revision: u64) -> Result<GitStatus, String> {
    let content = std::str::from_utf8(bytes).map_err(|_| "Git returned a non-UTF-8 path")?;
    let mut status = GitStatus {
        repository_id: repository_id.into(),
        revision,
        branch: None,
        upstream: None,
        ahead: None,
        behind: None,
        staged: Vec::new(),
        unstaged: Vec::new(),
        conflicts: Vec::new(),
        untracked: Vec::new(),
        is_detached_head: false,
        is_unborn: false,
        in_progress: None,
        head: None,
    };
    let mut records = content.split('\0');
    while let Some(record) = records.next() {
        if let Some(value) = record.strip_prefix("# branch.oid ") {
            status.is_unborn = value == "(initial)";
            status.head = (!status.is_unborn).then(|| value.into());
        } else if let Some(value) = record.strip_prefix("# branch.head ") {
            status.is_detached_head = value == "(detached)";
            status.branch = (!status.is_detached_head).then(|| value.into());
        } else if let Some(value) = record.strip_prefix("# branch.upstream ") {
            status.upstream = Some(value.into());
        } else if let Some(value) = record.strip_prefix("# branch.ab ") {
            let mut distances = value.split_ascii_whitespace();
            status.ahead = distances
                .next()
                .and_then(|value| value.strip_prefix('+')?.parse().ok());
            status.behind = distances
                .next()
                .and_then(|value| value.strip_prefix('-')?.parse().ok());
        } else if let Some(path) = record.strip_prefix("? ") {
            status.untracked.push(file(path, None, ".?")?);
        } else if record.starts_with("u ") {
            let (marks, path) = fields(record, 11)?;
            status.conflicts.push(file(path, None, marks)?);
        } else if record.starts_with("1 ") || record.starts_with("2 ") {
            let renamed = record.starts_with("2 ");
            let (marks, path) = fields(record, if renamed { 10 } else { 9 })?;
            let original = if renamed {
                Some(records.next().ok_or("Missing Git rename source")?)
            } else {
                None
            };
            let file = file(path, original, marks)?;
            if file.index_status != '.' {
                status.staged.push(file.clone());
            }
            if file.work_tree_status != '.' {
                status.unstaged.push(file);
            }
        }
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_branch_and_both_change_columns_with_nul_rename_source() {
        let status = parse(
            "# branch.head feature/test\0# branch.upstream origin/feature/test\0# branch.ab +3 -2\0\
             2 RM N... 100644 100644 100644 aaa bbb R100 새 파일\n이름.ts\0원래 이름.ts\0\
             ? untracked file\0u UU N... 100644 100644 100644 100644 a b c conflict\0".as_bytes(),
            "project",
            7,
        ).unwrap();
        assert_eq!(status.branch.as_deref(), Some("feature/test"));
        assert_eq!(status.ahead, Some(3));
        assert_eq!(status.behind, Some(2));
        assert_eq!(status.staged, status.unstaged);
        assert_eq!(status.staged[0].path, "새 파일\n이름.ts");
        assert_eq!(
            status.staged[0].original_path.as_deref(),
            Some("원래 이름.ts")
        );
        assert_eq!(status.untracked[0].path, "untracked file");
        assert_eq!(status.conflicts[0].path, "conflict");
    }
}
