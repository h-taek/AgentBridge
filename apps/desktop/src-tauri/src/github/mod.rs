//! `github_*` 명령(spec/02 6.7절, 계획 D7). 사용자의 `gh` 로그인으로 GitHub를 읽고 쓴다. `lib.rs`는 고치지 않고 이 모듈의
//! `handler`·`init`·`on_exit`만 채운다.
//!
//! 모든 명령은 `repo`(`소유자/레포`)를 받을 수 있다. 화면이 연 저장소를 고정해 두는 값으로, 지금 폴더의 원격이 다르면 거절한다.
//! 갱신은 화면이 요청할 때만 읽는다(패널을 열 때·창 초점·새로고침). 감시·폴링은 없어서 관리 상태도 없다.

mod checks;
mod gh;
mod lists;
mod pr;
mod repo;

#[cfg(test)]
mod tests;

use serde_json::Value;
use tauri::{AppHandle, Runtime};

use crate::compare::Follow;
use crate::error::AppResult;
use crate::git::Git;
use crate::service::{Args, out, unknown};

use gh::Gh;
use lists::{GroupItems, IssueDetail, Limits, Overview};
use pr::{PrDetail, PrFile};
use repo::Context;

/// 앱을 만들 때 한 번 부른다. 관리 상태·백그라운드 작업이 없다.
pub fn init<R: Runtime>(_app: &AppHandle<R>) -> AppResult<()> {
    Ok(())
}

/// 앱이 끝날 때 한 번 부른다.
pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

async fn github_context(cwd: String, repo: Option<String>) -> AppResult<Context> {
    repo::context(&Gh::system(), &cwd, repo.as_deref()).await
}

async fn github_overview(
    cwd: String,
    repo: Option<String>,
    limits: Option<Limits>,
) -> AppResult<Overview> {
    lists::overview(
        &Gh::system(),
        &cwd,
        repo.as_deref(),
        &limits.unwrap_or_default(),
    )
    .await
}

/// '더 보기': 묶음 하나를 `limit`건까지 다시 읽는다.
async fn github_group(
    cwd: String,
    repo: Option<String>,
    group: String,
    limit: u32,
) -> AppResult<GroupItems> {
    lists::group(&Gh::system(), &cwd, repo.as_deref(), &group, limit).await
}

async fn github_issue(cwd: String, repo: Option<String>, number: u64) -> AppResult<IssueDetail> {
    lists::issue(&Gh::system(), &cwd, repo.as_deref(), number).await
}

async fn github_commit_avatar(cwd: String, sha: String) -> AppResult<Option<String>> {
    lists::commit_avatar(&Gh::system(), &cwd, &sha).await
}

async fn github_pr_files(cwd: String, repo: Option<String>, number: u64) -> AppResult<Vec<PrFile>> {
    pr::files(&Gh::system(), &cwd, repo.as_deref(), number).await
}

async fn github_pr_detail(cwd: String, repo: Option<String>, number: u64) -> AppResult<PrDetail> {
    pr::detail(&Gh::system(), &cwd, repo.as_deref(), number).await
}

/// diff 탭이 여는 비교(`git_diff_open`과 같은 답): 합치는 브랜치와의 공통 조상 시점 ↔ PR 머리.
async fn github_pr_diff_open(git: &Git, a: &Args) -> AppResult<Value> {
    let v = pr::file_versions(
        &Gh::system(),
        &a.get::<String>("cwd")?,
        a.get::<Option<String>>("repo")?.as_deref(),
        a.get("number")?,
        &a.get::<String>("path")?,
        a.get::<Option<String>>("known")?.as_deref(),
    )
    .await?;
    git.compared()
        .answer(v, a.get::<Option<Follow>>("follow")?)
        .await
}

async fn github_pr_checkout(cwd: String, repo: Option<String>, number: u64) -> AppResult<()> {
    pr::checkout(&Gh::system(), &cwd, repo.as_deref(), number).await
}

/// `kind`: `comment` · `approve` · `request-changes`.
async fn github_pr_review(
    cwd: String,
    repo: Option<String>,
    number: u64,
    kind: String,
    body: String,
) -> AppResult<()> {
    pr::review(&Gh::system(), &cwd, repo.as_deref(), number, &kind, &body).await
}

async fn github_pr_comment(
    cwd: String,
    repo: Option<String>,
    number: u64,
    body: String,
) -> AppResult<()> {
    pr::comment(&Gh::system(), &cwd, repo.as_deref(), number, &body).await
}

/// 이 레포에서 쓸 병합 방식(`merge` · `squash` · `rebase`). 병합 확인 창이 보이고, 그 값을 `github_pr_merge`에 되넘긴다.
async fn github_merge_method(cwd: String, repo: Option<String>) -> AppResult<String> {
    pr::merge_method(&Gh::system(), &cwd, repo.as_deref()).await
}

async fn github_pr_merge(
    cwd: String,
    repo: Option<String>,
    number: u64,
    method: String,
    head_sha: String,
) -> AppResult<()> {
    pr::merge(
        &Gh::system(),
        &cwd,
        repo.as_deref(),
        number,
        &method,
        &head_sha,
    )
    .await
}

/// 명령 하나를 돌린다(`service::run`이 부른다).
/// `git`: 열린 비교를 두는 곳.
pub async fn run(git: &Git, command: &str, a: Args) -> AppResult<Value> {
    match command {
        "github_context" => out(github_context(a.get("cwd")?, a.get("repo")?).await),
        "github_overview" => {
            out(github_overview(a.get("cwd")?, a.get("repo")?, a.get("limits")?).await)
        }
        "github_group" => out(github_group(
            a.get("cwd")?,
            a.get("repo")?,
            a.get("group")?,
            a.get("limit")?,
        )
        .await),
        "github_issue" => out(github_issue(a.get("cwd")?, a.get("repo")?, a.get("number")?).await),
        "github_commit_avatar" => out(github_commit_avatar(a.get("cwd")?, a.get("sha")?).await),
        "github_pr_files" => {
            out(github_pr_files(a.get("cwd")?, a.get("repo")?, a.get("number")?).await)
        }
        "github_pr_detail" => {
            out(github_pr_detail(a.get("cwd")?, a.get("repo")?, a.get("number")?).await)
        }
        "github_pr_diff_open" => github_pr_diff_open(git, &a).await,
        "github_pr_checkout" => {
            out(github_pr_checkout(a.get("cwd")?, a.get("repo")?, a.get("number")?).await)
        }
        "github_pr_review" => out(github_pr_review(
            a.get("cwd")?,
            a.get("repo")?,
            a.get("number")?,
            a.get("kind")?,
            a.get("body")?,
        )
        .await),
        "github_pr_comment" => out(github_pr_comment(
            a.get("cwd")?,
            a.get("repo")?,
            a.get("number")?,
            a.get("body")?,
        )
        .await),
        "github_merge_method" => out(github_merge_method(a.get("cwd")?, a.get("repo")?).await),
        "github_pr_merge" => out(github_pr_merge(
            a.get("cwd")?,
            a.get("repo")?,
            a.get("number")?,
            a.get("method")?,
            a.get("headSha")?,
        )
        .await),
        _ => Err(unknown(command)),
    }
}
