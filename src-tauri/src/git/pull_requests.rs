use super::executor::{ExecutionError, execute, execute_command, git};
use crate::context::redact;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{ffi::OsStr, path::Path};
use tokio::process::Command;

mod comparison;
pub use comparison::{CompareSource, PullComparison};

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
pub struct BranchRef {
    name: String,
    oid: String,
}

#[derive(Serialize)]
pub struct Branches {
    current: Option<String>,
    local: Vec<BranchRef>,
    remote: Vec<BranchRef>,
}

#[derive(Deserialize)]
struct RemoteBranch {
    name: String,
    commit: RemoteCommit,
}

#[derive(Deserialize)]
struct RemoteCommit {
    sha: String,
}

#[derive(Deserialize, Serialize)]
pub struct Patch {
    pub text: String,
    pub truncated: bool,
}

#[derive(Deserialize)]
pub struct CreateRequest {
    #[serde(flatten)]
    pub source: CompareSource,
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
        let detail = if !output.status.success() && data.is_some() {
            serde_json::from_slice::<Value>(&output.stdout)
                .ok()
                .and_then(|response| {
                    response["errors"]
                        .as_array()?
                        .iter()
                        .find_map(|error| error["message"].as_str().map(str::to_owned))
                })
        } else {
            None
        };
        output.success().map_err(|mut error| {
            if let Some(detail) = detail {
                error.push_str(&format!("\n{detail}"));
            }
            redact(&error).chars().take(500).collect()
        })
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
        let arguments = [
            "pr", "list", "--state", filter, "--limit", "50", "--json", SUMMARY,
        ];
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

    async fn remote_oid(&self, branch: &str) -> Result<Option<String>, String> {
        let suffix = format!("git/ref/heads/{}", encode_ref(branch));
        match self.api("GET", &suffix, None).await {
            Ok(response) => {
                let oid = response["object"]["sha"]
                    .as_str()
                    .ok_or("GitHub 브랜치 커밋을 확인하지 못했습니다.")?;
                validate_oid(oid)?;
                Ok(Some(oid.to_owned()))
            }
            Err(error) if error.contains("HTTP 404") => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn branches(&self) -> Result<Branches, String> {
        let endpoint = format!("repos/{}/branches?per_page=100", self.slug);
        let arguments = [
            "api",
            "--hostname",
            "github.com",
            "--paginate",
            "--slurp",
            &endpoint,
        ];
        let (refs, pages) = tokio::try_join!(
            git(
                self.root,
                self.path,
                [
                    "for-each-ref",
                    "--format=%(refname)%00%(objectname)%00%(HEAD)",
                    "refs/heads/"
                ]
            ),
            self.checked(&arguments, None),
        )?;
        let mut current = None;
        let mut local = Vec::new();
        let refs = std::str::from_utf8(&refs).map_err(|_| "로컬 브랜치 이름을 읽지 못했습니다.")?;
        for entry in refs.lines() {
            let mut fields = entry.split('\0');
            if let (Some(name), Some(oid), Some(active)) =
                (fields.next(), fields.next(), fields.next())
                && let Some(name) = name.strip_prefix("refs/heads/")
            {
                validate_oid(oid)?;
                if active == "*" {
                    current = Some(name.to_owned());
                }
                local.push(BranchRef {
                    name: name.to_owned(),
                    oid: oid.to_owned(),
                });
            }
        }
        let pages: Vec<Vec<RemoteBranch>> =
            serde_json::from_slice(&pages).map_err(|_| "GitHub 브랜치 목록을 읽지 못했습니다.")?;
        let mut remote = Vec::new();
        for branch in pages.into_iter().flatten() {
            validate_oid(&branch.commit.sha)?;
            remote.push(BranchRef {
                name: branch.name,
                oid: branch.commit.sha,
            });
        }
        Ok(Branches {
            current,
            local,
            remote,
        })
    }

    async fn check_local_source(&self, head: &str, oid: &str) -> Result<(), String> {
        self.check_branch(head).await?;
        validate_oid(oid)?;
        let reference = format!("refs/heads/{head}^{{commit}}");
        let resolved = git(
            self.root,
            self.path,
            ["rev-parse", "--verify", "--end-of-options", &reference],
        )
        .await
        .map_err(
            |_| "선택한 비교 브랜치를 로컬에서 찾지 못했습니다. 브랜치 목록을 새로고침하세요.",
        )?;
        if String::from_utf8_lossy(&resolved).trim() != oid {
            return Err("비교 브랜치의 커밋이 바뀌었습니다. 브랜치 목록을 새로고침하세요.".into());
        }
        Ok(())
    }

    async fn check_branch(&self, name: &str) -> Result<(), String> {
        if name.is_empty() || name.len() > 1024 || name.starts_with('-') || name.contains('\0') {
            return Err("브랜치 이름이 올바르지 않습니다.".into());
        }
        git(
            self.root,
            self.path,
            ["check-ref-format", &format!("refs/heads/{name}")],
        )
        .await
        .map_err(|_| "브랜치 이름이 올바르지 않습니다.".to_owned())?;
        Ok(())
    }

    async fn check_pair(&self, base: &str, head: &str, oid: &str) -> Result<(), String> {
        if base == head {
            return Err("대상과 비교에 서로 다른 브랜치를 선택하세요.".into());
        }
        validate_oid(oid)?;
        tokio::try_join!(self.check_branch(base), self.check_branch(head))?;
        Ok(())
    }

    pub async fn publish_source(&self, head: &str, oid: &str) -> Result<(), String> {
        self.check_local_source(head, oid).await?;
        let push_target = remote_slug(self.root, self.path, self.remote, true).await?;
        if !push_target.is_some_and(|target| target.eq_ignore_ascii_case(&self.slug)) {
            return Err(
                "이 원격의 푸시 주소가 PR 대상과 다릅니다. 소스 제어에서 직접 푸시하세요.".into(),
            );
        }
        // Push the displayed commit even if the selected local ref changes during the operation.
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
        let source = &request.source;
        self.check_pair(&source.base, &source.head, &source.oid)
            .await?;
        validate_oid(&source.base_oid)?;
        let title = request.title.trim();
        if title.is_empty() || title.chars().count() > 256 || title.contains(['\n', '\r', '\0']) {
            return Err("PR 제목을 한 줄로 입력하세요.".into());
        }
        check_body(&request.body)?;
        if !self.selected_branch_tips(source).await? {
            return Err("GitHub의 비교 브랜치가 선택한 커밋과 다릅니다. 브랜치 목록을 새로고침하거나 선택한 로컬 브랜치를 푸시하세요.".into());
        }
        let response = self
            .api(
                "POST",
                "pulls",
                Some(&json!({
                    "base": source.base, "head": source.head, "title": title,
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

    #[cfg(unix)]
    #[tokio::test]
    async fn selects_local_and_remote_branches_without_switching_the_worktree() {
        use super::{CompareSource, CreateRequest, GitHub, git};
        use std::{env, fs, os::unix::fs::PermissionsExt};

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = env::join_paths(
            std::iter::once(root.to_path_buf())
                .chain(env::split_paths(&env::var_os("PATH").unwrap())),
        )
        .unwrap();
        git(root, &path, ["init", "-b", "main"]).await.unwrap();
        git(
            root,
            &path,
            ["remote", "add", "origin", "https://github.com/acme/app.git"],
        )
        .await
        .unwrap();
        git(
            root,
            &path,
            [
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--allow-empty",
                "--no-gpg-sign",
                "-m",
                "Base",
            ],
        )
        .await
        .unwrap();
        git(
            root,
            &path,
            ["update-ref", "refs/remotes/origin/main", "HEAD"],
        )
        .await
        .unwrap();
        git(root, &path, ["switch", "-c", "feature/pr"])
            .await
            .unwrap();
        fs::write(root.join("file.txt"), "committed context").unwrap();
        git(root, &path, ["add", "file.txt"]).await.unwrap();
        git(
            root,
            &path,
            [
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--no-gpg-sign",
                "-m",
                "Change",
            ],
        )
        .await
        .unwrap();
        let oid =
            String::from_utf8(git(root, &path, ["rev-parse", "HEAD"]).await.unwrap()).unwrap();
        let oid = oid.trim();
        git(root, &path, ["switch", "main"]).await.unwrap();
        fs::write(root.join("file.txt"), "uncommitted context").unwrap();
        let base =
            String::from_utf8(git(root, &path, ["rev-parse", "HEAD"]).await.unwrap()).unwrap();
        let base = base.trim();
        let remote_oid = "b".repeat(40);
        let gh = root.join("gh");
        let fake = format!(
            r#"#!/bin/sh
case "$*" in
  "api --hostname github.com --method GET repos/acme/app") printf '%s' '{{"default_branch":"main"}}' ;;
  "pr list --state open --limit 50 --json "*"--repo github.com/acme/app") printf '[]' ;;
  "api --hostname github.com --paginate --slurp repos/acme/app/branches?per_page=100")
    printf '%s' '[[{{"name":"main","commit":{{"sha":"{base}"}}}}],[{{"name":"feature/remote","commit":{{"sha":"{remote_oid}"}}}}]]' ;;
  "api --hostname github.com --method GET repos/acme/app/git/ref/heads/main") printf '%s' '{{"object":{{"sha":"{base}"}}}}' ;;
  "api --hostname github.com --method GET repos/acme/app/git/ref/heads/feature/pr") echo 'HTTP 404' >&2; exit 1 ;;
  "api --hostname github.com --method GET repos/acme/app/git/ref/heads/feature/remote") printf '%s' '{{"object":{{"sha":"{remote_oid}"}}}}' ;;
  "api --hostname github.com --header Accept: application/vnd.github.diff repos/acme/app/compare/{base}...{remote_oid}")
    printf '%s' '+remote changes' ;;
  "api --hostname github.com repos/acme/app/compare/{base}...{remote_oid}?per_page=1 --jq "*)
    printf '%s' '{{"text":"@@ -1 +1 @@\n+remote file","truncated":false}}' ;;
  "api --hostname github.com repos/acme/app/compare/{base}...{remote_oid} --jq "*)
    printf '%s' '{{"commitCount":1,"commits":[{{"hash":"{remote_oid}","author":"Test","date":"","message":"Remote commit","refs":[],"parents":[]}}],"files":[{{"path":"remote.txt","originalPath":null,"status":"A"}}],"filesTruncated":false}}' ;;
  "api --hostname github.com --method POST repos/acme/app/pulls --input -")
    cat > request.json
    printf '%s' '{{"number":18}}' ;;
  *) exit 1 ;;
esac
"#
        );
        fs::write(&gh, fake).unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o700)).unwrap();

        let target = GitHub::resolve(root, &path, "origin").await.unwrap();
        assert_eq!(target.list("open").await.unwrap().default_branch, "main");
        let branches = target.branches().await.unwrap();
        assert_eq!(branches.current.as_deref(), Some("main"));
        assert!(
            branches
                .local
                .iter()
                .any(|branch| branch.name == "feature/pr" && branch.oid == oid)
        );
        assert_eq!(branches.remote.len(), 2);
        assert_eq!(branches.remote[1].oid, remote_oid);
        let source = |head: &str, oid: &str| CompareSource {
            base: "main".into(),
            base_oid: base.into(),
            head: head.into(),
            oid: oid.into(),
        };
        let local = source("feature/pr", oid);
        let comparison = target.compare(&local).await.unwrap();
        assert_eq!(comparison.commit_count, 1);
        assert_eq!(comparison.commits[0].message, "Change");
        assert_eq!(comparison.files[0].path, "file.txt");
        let diff = target.compare_file(&local, "file.txt", None).await.unwrap();
        assert!(diff.text.contains("+committed context"));
        assert!(!diff.text.contains("uncommitted context"));
        let remote = source("feature/remote", &remote_oid);
        assert_eq!(
            target.compare(&remote).await.unwrap().commits[0].message,
            "Remote commit"
        );
        assert!(
            target
                .compare_file(&remote, "remote.txt", None)
                .await
                .unwrap()
                .text
                .contains("+remote file")
        );
        let diff = target.compare_patch(&remote).await.unwrap();
        assert_eq!(diff.text, "+remote changes");
        let request = |oid: &str| CreateRequest {
            source: source("feature/remote", oid),
            title: "Feature".into(),
            body: "Description\nDetails".into(),
            draft: true,
        };
        assert!(target.create(request(&"0".repeat(40))).await.is_err());
        let mut stale = request(&remote_oid);
        stale.source.base_oid = "0".repeat(40);
        assert!(target.create(stale).await.is_err());
        assert!(!root.join("request.json").exists());
        assert_eq!(target.create(request(&remote_oid)).await.unwrap(), 18);
        assert_eq!(
            git(root, &path, ["branch", "--show-current"])
                .await
                .unwrap(),
            b"main\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("file.txt")).unwrap(),
            "uncommitted context"
        );
        let payload: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("request.json")).unwrap()).unwrap();
        assert_eq!(
            payload,
            serde_json::json!({
                "head": "feature/remote", "base": "main", "title": "Feature", "body": "Description\nDetails", "draft": true,
            })
        );
    }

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
