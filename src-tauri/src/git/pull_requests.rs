use super::executor::{ExecutionError, execute, execute_command, git};
use crate::context::redact;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{ffi::OsStr, path::Path};
use tokio::process::Command;

const RESULT_LIMIT: usize = 4 * 1024 * 1024;
const PATCH_LIMIT: usize = 240_000;
const SUMMARY: &str = "number,title,state,isDraft,author,headRefName,baseRefName,updatedAt";
const DETAIL: &str = "number,title,state,isDraft,author,headRefName,baseRefName,updatedAt,body,headRefOid,additions,deletions,changedFiles,reviewDecision,statusCheckRollup";

#[derive(Serialize)]
pub struct Remote {
    pub name: String,
    pub slug: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullList {
    pub default_branch: String,
    pub items: Value,
}

#[derive(Serialize)]
pub struct LocalBranch {
    pub head: Option<String>,
    pub oid: Option<String>,
    pub branches: Vec<String>,
    pub published: bool,
}

#[derive(Serialize)]
pub struct Patch {
    pub text: String,
    pub truncated: bool,
}

#[derive(Deserialize)]
pub struct CreateRequest {
    pub base: String,
    pub head: String,
    pub oid: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReviewEvent {
    Approve,
    Comment,
    RequestChanges,
}

impl ReviewEvent {
    fn github(&self) -> &'static str {
        match self {
            Self::Approve => "APPROVE",
            Self::Comment => "COMMENT",
            Self::RequestChanges => "REQUEST_CHANGES",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

fn github_slug(url: &str) -> Option<String> {
    let path = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("git@github.com:"))
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .or_else(|| url.strip_prefix("ssh://git@github.com:22/"))?;
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/')?;
    let valid = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    };
    (valid(owner) && valid(repo)).then(|| path.to_owned())
}

async fn remote_slug(
    root: &Path,
    path: &OsStr,
    name: &str,
    push: bool,
) -> Result<Option<String>, String> {
    let mut args = vec!["remote", "get-url"];
    if push {
        args.extend(["--push", "--all"]);
    }
    args.extend(["--", name]);
    let raw = git(root, path, args).await?;
    Ok(github_slug(String::from_utf8_lossy(&raw).trim()))
}

pub async fn remotes(root: &Path, path: &OsStr) -> Result<Vec<Remote>, String> {
    let mut result = Vec::new();
    for name in super::remotes(root, path).await? {
        if let Some(slug) = remote_slug(root, path, &name, false).await? {
            result.push(Remote { name, slug });
        }
    }
    result.sort_by_key(|remote| remote.name != "origin");
    Ok(result)
}

pub struct GitHub<'a> {
    root: &'a Path,
    path: &'a OsStr,
    remote: &'a str,
    slug: String,
}

impl<'a> GitHub<'a> {
    pub async fn resolve(root: &'a Path, path: &'a OsStr, remote: &'a str) -> Result<Self, String> {
        if !super::remotes(root, path)
            .await?
            .iter()
            .any(|name| name == remote)
        {
            return Err("등록된 GitHub 원격을 선택하세요.".into());
        }
        let slug = remote_slug(root, path, remote, false)
            .await?
            .ok_or("이 원격은 github.com 저장소가 아닙니다.")?;
        Ok(Self {
            root,
            path,
            remote,
            slug,
        })
    }

    fn command(&self, args: &[&str]) -> Result<Command, String> {
        let gh = which::which_in("gh", Some(self.path), std::env::temp_dir())
            .map_err(|_| "GitHub CLI(gh)를 설치한 뒤 gh auth login으로 로그인하세요.")?;
        let mut command = Command::new(gh);
        command
            .args(args)
            .current_dir(self.root)
            .env("PATH", self.path)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1")
            .env_remove("GH_DEBUG")
            .env_remove("DEBUG")
            .env_remove("GH_FORCE_TTY")
            .env_remove("GH_REPO")
            .env_remove("GIT_DIR")
            .env_remove("GIT_COMMON_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE");
        Ok(command)
    }

    async fn checked(&self, args: &[&str], data: Option<&Value>) -> Result<Vec<u8>, String> {
        let input = data
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|error| error.to_string())?;
        let output = execute_command(self.command(args)?, input.as_deref(), RESULT_LIMIT)
            .await
            .map_err(String::from)?;
        output
            .success()
            .map_err(|error| redact(&error).chars().take(500).collect())
    }

    async fn gh(&self, args: &[&str]) -> Result<Value, String> {
        let repository = format!("github.com/{}", self.slug);
        let mut args = args.to_vec();
        args.extend(["--repo", &repository]);
        let output = self.checked(&args, None).await?;
        serde_json::from_slice(&output).map_err(|_| "GitHub 응답을 읽지 못했습니다.".into())
    }

    async fn api(&self, method: &str, suffix: &str, data: Option<&Value>) -> Result<Value, String> {
        let endpoint = if suffix.is_empty() {
            format!("repos/{}", self.slug)
        } else {
            format!("repos/{}/{suffix}", self.slug)
        };
        let mut args = vec![
            "api",
            "--hostname",
            "github.com",
            "--method",
            method,
            &endpoint,
        ];
        if data.is_some() {
            args.extend(["--input", "-"]);
        }
        let result = self.checked(&args, data).await?;
        serde_json::from_slice(&result).map_err(|_| "GitHub 응답을 읽지 못했습니다.".into())
    }

    pub async fn list(&self, filter: &str) -> Result<PullList, String> {
        if !matches!(filter, "open" | "closed" | "merged" | "all") {
            return Err("PR 상태 필터가 올바르지 않습니다.".into());
        }
        let arguments = ["pr", "list", "--state", filter, "--limit", "50", "--json", SUMMARY];
        let (metadata, items) = tokio::try_join!(self.api("GET", "", None), self.gh(&arguments))?;
        let default_branch = metadata["default_branch"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        Ok(PullList {
            default_branch,
            items,
        })
    }

    pub async fn detail(&self, number: u32) -> Result<Value, String> {
        validate_number(number)?;
        self.gh(&["pr", "view", &number.to_string(), "--json", DETAIL])
            .await
    }

    pub fn url(&self, number: u32) -> Result<String, String> {
        validate_number(number)?;
        Ok(format!("https://github.com/{}/pull/{number}", self.slug))
    }

    async fn local_head(&self) -> Result<(Option<String>, Option<String>), String> {
        let (branch, commit) = tokio::try_join!(
            execute(
                self.root,
                self.path,
                ["symbolic-ref", "--quiet", "--short", "HEAD"],
                None,
                RESULT_LIMIT
            ),
            execute(
                self.root,
                self.path,
                ["rev-parse", "--verify", "HEAD^{commit}"],
                None,
                RESULT_LIMIT
            ),
        )?;
        let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).trim_end().to_owned();
        Ok((
            branch.status.success().then(|| text(branch.stdout)),
            commit.status.success().then(|| text(commit.stdout)),
        ))
    }

    async fn published(&self, branch: &str, oid: &str) -> Result<bool, String> {
        let suffix = format!("git/ref/heads/{}", encode_ref(branch));
        match self.api("GET", &suffix, None).await {
            Ok(response) => Ok(response["object"]["sha"].as_str() == Some(oid)),
            Err(error) if error.contains("HTTP 404") => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub async fn local(&self) -> Result<LocalBranch, String> {
        let (head, oid) = self.local_head().await?;
        let prefix = format!("{}/", self.remote);
        let branches = super::branches(self.root, self.path)
            .await?
            .into_iter()
            .filter(|branch| branch.remote)
            .filter_map(|branch| branch.name.strip_prefix(&prefix).map(str::to_owned))
            .collect();
        let published = match (&head, &oid) {
            (Some(head), Some(oid)) => self.published(head, oid).await?,
            _ => false,
        };
        Ok(LocalBranch {
            head,
            oid,
            branches,
            published,
        })
    }

    async fn check_source(&self, head: &str, oid: &str) -> Result<(), String> {
        validate_oid(oid)?;
        let (current, commit) = self.local_head().await?;
        if current.as_deref() != Some(head) || commit.as_deref() != Some(oid) {
            return Err(
                "현재 브랜치 또는 커밋이 바뀌었습니다. 새 PR 화면을 다시 열어 주세요.".into(),
            );
        }
        Ok(())
    }

    async fn check_base(&self, base: &str, head: &str) -> Result<(), String> {
        if base.is_empty()
            || base == head
            || base.len() > 255
            || base.starts_with('-')
            || base.contains('\0')
        {
            return Err("현재 브랜치와 다른 대상 브랜치를 입력하세요.".into());
        }
        git(
            self.root,
            self.path,
            ["check-ref-format", &format!("refs/heads/{base}")],
        )
        .await
        .map_err(|_| "대상 브랜치 이름이 올바르지 않습니다.".to_owned())?;
        Ok(())
    }

    pub async fn publish_source(&self, head: &str, oid: &str) -> Result<(), String> {
        self.check_source(head, oid).await?;
        let push_target = remote_slug(self.root, self.path, self.remote, true).await?;
        if !push_target.is_some_and(|target| target.eq_ignore_ascii_case(&self.slug)) {
            return Err(
                "이 원격의 푸시 주소가 PR 대상과 다릅니다. 소스 제어에서 직접 푸시하세요.".into(),
            );
        }
        // Use the displayed commit as the source even if HEAD changes during the push.
        let destination = format!("{oid}:refs/heads/{head}");
        git(
            self.root,
            self.path,
            [
                "-c",
                "push.followTags=false",
                "push",
                "--",
                self.remote,
                &destination,
            ],
        )
        .await?;
        Ok(())
    }

    pub async fn create(&self, request: CreateRequest) -> Result<u32, String> {
        self.check_source(&request.head, &request.oid).await?;
        self.check_base(&request.base, &request.head).await?;
        let title = request.title.trim();
        if title.is_empty() || title.chars().count() > 256 || title.contains(['\n', '\r', '\0']) {
            return Err("PR 제목을 한 줄로 입력하세요.".into());
        }
        check_body(&request.body)?;
        if !self.published(&request.head, &request.oid).await? {
            return Err("현재 커밋을 PR 대상 원격에 먼저 푸시하세요.".into());
        }
        let response = self
            .api(
                "POST",
                "pulls",
                Some(&json!({
                    "base": request.base, "head": request.head, "title": title,
                    "body": request.body, "draft": request.draft,
                })),
            )
            .await?;
        response["number"]
            .as_u64()
            .and_then(|number| u32::try_from(number).ok())
            .filter(|&number| number > 0)
            .ok_or_else(|| "생성 결과에서 PR 번호를 읽지 못했습니다. 목록을 새로고침하세요.".into())
    }

    pub async fn local_patch(&self, base: &str, head: &str, oid: &str) -> Result<Patch, String> {
        self.check_source(head, oid).await?;
        self.check_base(base, head).await?;
        let base_ref = format!("refs/remotes/{}/{base}", self.remote);
        let base_oid = git(self.root, self.path, ["rev-parse", "--verify", "--end-of-options", &format!("{base_ref}^{{commit}}")])
            .await.map_err(|_| "대상 브랜치를 가져온 뒤 다시 시도하세요. 소스 제어에서 가져오기를 실행할 수 있습니다.")?;
        let base_oid = String::from_utf8_lossy(&base_oid);
        let base_oid = base_oid.trim();
        validate_oid(base_oid)?;
        let range = format!("{base_oid}...{oid}");
        let result = execute(
            self.root,
            self.path,
            [
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                &range,
                "--",
            ],
            None,
            PATCH_LIMIT,
        )
        .await;
        patch(result)
    }

    pub async fn diff(&self, number: u32, oid: &str) -> Result<Patch, String> {
        self.check_remote_head(number, oid).await?;
        let repository = format!("github.com/{}", self.slug);
        let command = self.command(&[
            "pr",
            "diff",
            &number.to_string(),
            "--repo",
            &repository,
            "--color",
            "never",
        ])?;
        let result = patch(execute_command(command, None, PATCH_LIMIT).await)?;
        self.check_remote_head(number, oid).await?;
        Ok(result)
    }

    pub async fn check_remote_head(&self, number: u32, oid: &str) -> Result<(), String> {
        validate_number(number)?;
        validate_oid(oid)?;
        let detail = self
            .gh(&["pr", "view", &number.to_string(), "--json", "headRefOid"])
            .await?;
        if detail["headRefOid"].as_str() != Some(oid) {
            return Err("PR에 새 커밋이 추가되었습니다. 상세를 새로고침하세요.".into());
        }
        Ok(())
    }

    pub async fn review(
        &self,
        number: u32,
        oid: &str,
        event: ReviewEvent,
        body: &str,
    ) -> Result<(), String> {
        check_body(body)?;
        if !matches!(event, ReviewEvent::Approve) && body.trim().is_empty() {
            return Err("리뷰 내용을 입력하세요.".into());
        }
        self.check_remote_head(number, oid).await?;
        self.api(
            "POST",
            &format!("pulls/{number}/reviews"),
            Some(&json!({
                "event": event.github(), "commit_id": oid, "body": body,
            })),
        )
        .await?;
        Ok(())
    }

    pub async fn merge(&self, number: u32, oid: &str, method: MergeMethod) -> Result<(), String> {
        validate_number(number)?;
        validate_oid(oid)?;
        let method = match method {
            MergeMethod::Merge => "merge",
            MergeMethod::Squash => "squash",
            MergeMethod::Rebase => "rebase",
        };
        let result = self
            .api(
                "PUT",
                &format!("pulls/{number}/merge"),
                Some(&json!({ "sha": oid, "merge_method": method })),
            )
            .await?;
        if result["merged"].as_bool() != Some(true) {
            return Err("GitHub에서 PR 머지를 완료하지 못했습니다.".into());
        }
        Ok(())
    }
}

fn validate_number(number: u32) -> Result<(), String> {
    if number == 0 {
        Err("PR 번호가 올바르지 않습니다.".into())
    } else {
        Ok(())
    }
}

fn validate_oid(oid: &str) -> Result<(), String> {
    if matches!(oid.len(), 40 | 64) && oid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err("커밋 SHA가 올바르지 않습니다.".into())
    }
}

fn check_body(body: &str) -> Result<(), String> {
    if body.len() > 64_000 || body.contains('\0') {
        Err("본문이 너무 길거나 올바르지 않습니다.".into())
    } else {
        Ok(())
    }
}

fn encode_ref(branch: &str) -> String {
    branch
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

fn patch(result: Result<super::executor::Output, ExecutionError>) -> Result<Patch, String> {
    let (bytes, truncated) = match result {
        Ok(output) => (
            output
                .success()
                .map_err(|error| redact(&error).chars().take(500).collect::<String>())?,
            false,
        ),
        Err(ExecutionError::OutputLimit(prefix)) => (prefix, true),
        Err(error) => return Err(error.into()),
    };
    Ok(Patch {
        text: String::from_utf8_lossy(&bytes).into_owned(),
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::{encode_ref, github_slug, validate_oid};

    #[test]
    fn github_targets_are_canonical_and_fixed_to_github() {
        for url in [
            "https://github.com/acme/app.git",
            "git@github.com:acme/app.git",
            "ssh://git@github.com/acme/app",
        ] {
            assert_eq!(github_slug(url).as_deref(), Some("acme/app"));
        }
        for url in [
            "https://github.com.evil/acme/app",
            "https://github.com@evil/acme/app",
            "https://github.com/acme/../app",
            "https://github.com/acme/app?token=x",
            "file:///acme/app",
        ] {
            assert!(github_slug(url).is_none(), "{url}");
        }
    }

    #[test]
    fn branch_names_cannot_inject_path_delimiters_or_revision_queries() {
        assert_eq!(
            encode_ref("feature/#한글%"),
            "feature/%23%ED%95%9C%EA%B8%80%25"
        );
        assert!(validate_oid("--overwrite").is_err());
    }
}
