use super::{GitHub, PATCH_LIMIT, Patch, execute, execute_command, git, patch, validate_oid};
use crate::git::{
    history::{Commit, HistoryFile, parse_commits, parse_files},
    validate_path,
};
use serde::{Deserialize, Serialize};

const COMMIT_LIMIT: usize = 100;
const FILE_LIMIT: usize = 300;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareSource {
    pub base: String,
    pub head: String,
    pub oid: String,
    pub base_oid: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullComparison {
    pub commit_count: u64,
    pub commits: Vec<Commit>,
    pub files: Vec<HistoryFile>,
    pub files_truncated: bool,
}

impl GitHub<'_> {
    pub(super) async fn selected_branch_tips(
        &self,
        source: &CompareSource,
    ) -> Result<bool, String> {
        let (base, head) =
            tokio::try_join!(self.remote_oid(&source.base), self.remote_oid(&source.head))?;
        if base.as_deref() != Some(&source.base_oid) {
            return Err("대상 브랜치가 바뀌었습니다. 브랜치 목록을 새로고침하세요.".into());
        }
        Ok(head.as_deref() == Some(&source.oid))
    }

    async fn compare_on_github(&self, source: &CompareSource) -> Result<bool, String> {
        self.check_pair(&source.base, &source.head, &source.oid)
            .await?;
        validate_oid(&source.base_oid)?;
        let on_github = self.selected_branch_tips(source).await?;
        if !on_github {
            self.check_local_source(&source.head, &source.oid).await?;
            git(self.root, self.path, ["cat-file", "-e", &format!("{}^{{commit}}", source.base_oid)])
                .await.map_err(|_| "대상 브랜치의 최신 커밋을 가져온 뒤 다시 비교하세요. 소스 제어에서 가져오기를 실행할 수 있습니다.")?;
        }
        Ok(on_github)
    }

    pub async fn compare(&self, source: &CompareSource) -> Result<PullComparison, String> {
        let on_github = self.compare_on_github(source).await?;
        let range = format!("{}...{}", source.base_oid, source.oid);
        if on_github {
            let endpoint = format!("repos/{}/compare/{range}", self.slug);
            let query = format!(
                r#"{{
                commitCount: .ahead_by,
                commits: [.commits[-{COMMIT_LIMIT}:][] | {{
                    hash: .sha, author: (.commit.author.name // .author.login // ""),
                    date: (.commit.author.date // ""),
                    message: ((.commit.message // "") | split("\n")[0]),
                    refs: [], parents: []
                }}] | reverse,
                files: [.files[]? | {{
                    path: .filename, originalPath: .previous_filename,
                    status: ({{"added":"A", "removed":"D", "renamed":"R", "copied":"C", "changed":"T"}}[.status] // "M")
                }}],
                filesTruncated: ((.files // []) | length >= {FILE_LIMIT})
            }}"#
            );
            let output = self
                .checked(
                    &["api", "--hostname", "github.com", &endpoint, "--jq", &query],
                    None,
                )
                .await?;
            return serde_json::from_slice(&output)
                .map_err(|_| "GitHub 브랜치 비교 결과를 읽지 못했습니다.".into());
        }

        let commits_range = format!("{}..{}", source.base_oid, source.oid);
        let limit = COMMIT_LIMIT.to_string();
        let (count, commits, files) = tokio::try_join!(
            git(
                self.root,
                self.path,
                ["rev-list", "--count", &commits_range, "--"]
            ),
            git(
                self.root,
                self.path,
                [
                    "log",
                    "-n",
                    &limit,
                    "-z",
                    "--no-show-signature",
                    "--no-notes",
                    "--no-color",
                    "--format=%H%x00%an%x00%aI%x00%s%x00%D%x00%P",
                    &commits_range,
                    "--"
                ]
            ),
            git(
                self.root,
                self.path,
                [
                    "diff",
                    "--name-status",
                    "-z",
                    "--find-renames",
                    "--no-ext-diff",
                    "--no-textconv",
                    &range,
                    "--"
                ]
            ),
        )?;
        let commit_count = String::from_utf8_lossy(&count)
            .trim()
            .parse()
            .map_err(|_| "커밋 개수를 읽지 못했습니다.")?;
        let mut files = parse_files(&files)?;
        let files_truncated = files.len() > FILE_LIMIT;
        files.truncate(FILE_LIMIT);
        Ok(PullComparison {
            commit_count,
            commits: parse_commits(&commits)?,
            files,
            files_truncated,
        })
    }

    pub async fn compare_file(
        &self,
        source: &CompareSource,
        path: &str,
        original_path: Option<&str>,
    ) -> Result<Patch, String> {
        validate_path(path)?;
        if let Some(original_path) = original_path {
            validate_path(original_path)?;
        }
        let on_github = self.compare_on_github(source).await?;
        let range = format!("{}...{}", source.base_oid, source.oid);
        if on_github {
            let endpoint = format!("repos/{}/compare/{range}?per_page=1", self.slug);
            let name = serde_json::to_string(path).map_err(|error| error.to_string())?;
            let query = format!(
                r#"{{text: ([.files[]? | select(.filename == {name}) | .patch][0] // ""), truncated: false}}"#
            );
            let bytes = self
                .checked(
                    &["api", "--hostname", "github.com", &endpoint, "--jq", &query],
                    None,
                )
                .await?;
            let mut data: Patch =
                serde_json::from_slice(&bytes).map_err(|_| "파일 Diff를 읽지 못했습니다.")?;
            if data.text.len() > PATCH_LIMIT {
                data.text
                    .truncate(data.text.floor_char_boundary(PATCH_LIMIT));
                data.truncated = true;
            }
            return Ok(data);
        }

        let mut paths = vec![path];
        if let Some(original_path) = original_path.filter(|old| *old != path) {
            paths.push(original_path);
        }
        self.local_patch(&range, &paths).await
    }

    pub async fn compare_patch(&self, source: &CompareSource) -> Result<Patch, String> {
        let on_github = self.compare_on_github(source).await?;
        let range = format!("{}...{}", source.base_oid, source.oid);
        if on_github {
            let endpoint = format!("repos/{}/compare/{range}", self.slug);
            let command = self.command(&[
                "api",
                "--hostname",
                "github.com",
                "--header",
                "Accept: application/vnd.github.diff",
                &endpoint,
            ])?;
            return patch(execute_command(command, None, PATCH_LIMIT).await);
        }
        self.local_patch(&range, &[]).await
    }

    async fn local_patch(&self, range: &str, paths: &[&str]) -> Result<Patch, String> {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--find-renames",
            range,
            "--",
        ];
        args.extend(paths);
        patch(execute(self.root, self.path, args, None, PATCH_LIMIT).await)
    }
}
