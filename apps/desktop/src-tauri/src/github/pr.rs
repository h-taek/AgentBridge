//! PR 하나에 대한 명령(spec/02 6.7절): 바뀐 파일 · 설명과 리뷰 · diff 탭 내용 · Checkout · Review · 댓글 · 병합.
//!
//! - 파일 목록과 내용은 REST(`gh api`)로 읽는다. 이름이 바뀐 파일의 옛 경로(`previous_filename`)가 거기에만 있고,
//!   로컬 저장소에는 아무것도 쓰지 않는다(`git fetch`로 ref를 만들지 않는다).
//! - diff의 옛 쪽은 합치는 브랜치와 PR 머리의 공통 조상(merge base) 시점의 파일이다. GitHub의 PR 화면과 같다. 공통 조상을
//!   못 구하면 base 커밋으로 대신하지 않고 오류다(다른 diff가 나온다).
//! - 파일 내용은 PR 파일 상태가 `added`면 옛 쪽, `removed`면 새 쪽만 비어 있다. 그 밖의 조회 실패(404 포함)는 오류다.
//! - 모든 명령은 `pin`(`소유자/레포`)을 받는다. 화면이 연 저장소와 지금 폴더의 원격이 다르면 거절한다(`repo::find`).
//! - 병합 방식은 사용자의 기본(`viewerDefaultMergeMethod`)이고, 못 읽거나 막힌 방식이면 허용된 것 중 merge → squash → rebase 순이다.

use serde::Serialize;
use serde_json::Value;

use crate::error::{AppError, AppResult, NOT_FOUND};

use super::checks::{self, CheckItem, Checks};
use super::gh::{Gh, LONG};
use super::lists::{self, Label};
use super::repo::{self, HOST, Repo};

/// diff 탭이 받는 한 쪽의 크기 상한. `git_file_versions`와 같다.
/// 큰 파일 확인 기준(spec/02 6.3절, git/versions.rs와 같다).
pub const MAX_BYTES: usize = 500 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrFile {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_path: Option<String>,
    /// `A` 새로 더함 · `M` 고침 · `D` 지움 · `R` 이름 바꿈.
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reviewer {
    pub name: String,
    /// `pending` · `approved` · `changes-requested` · `commented` · `dismissed`.
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    /// `comment`(PR 댓글) · `review`(리뷰 하나) · `inline`(코드 줄에 단 리뷰 댓글).
    pub kind: String,
    pub author: String,
    pub created_at: String,
    pub body: String,
    /// 리뷰의 판정: `approved` · `changes-requested` · `commented` · `dismissed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrDetail {
    pub repo: Repo,
    pub viewer: String,
    pub root: String,
    pub number: u64,
    pub title: String,
    /// `open` · `closed` · `merged`.
    pub state: String,
    pub draft: bool,
    pub url: String,
    pub author: String,
    pub created_at: String,
    pub body: String,
    pub base: String,
    pub head: String,
    /// 읽은 때의 head 커밋. 병합은 이 커밋일 때만 한다(`--match-head-commit`).
    pub head_sha: String,
    pub commits: u64,
    pub additions: u64,
    pub deletions: u64,
    pub changed_files: u64,
    pub labels: Vec<Label>,
    pub reviewers: Vec<Reviewer>,
    pub checks: Checks,
    pub check_items: Vec<CheckItem>,
    /// `mergeable` · `conflicting` · `unknown`.
    pub mergeable: String,
    pub timeline: Vec<Entry>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Versions {
    pub root: String,
    pub old: Option<String>,
    pub new: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub too_large: bool,
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn num(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// 삭제된 사용자는 GitHub가 `null`로 돌려준다.
fn login(v: Option<&Value>) -> String {
    v.and_then(|a| a.get("login"))
        .and_then(Value::as_str)
        .unwrap_or("ghost")
        .to_string()
}

fn number_arg(n: u64) -> String {
    n.to_string()
}

/// `gh api --paginate`는 쪽마다 배열을 이어 붙여 낸다(`[..][..]`). 하나의 목록으로 합친다.
pub fn paged(bytes: &[u8]) -> AppResult<Vec<Value>> {
    let mut all = Vec::new();
    for page in serde_json::Deserializer::from_slice(bytes).into_iter::<Vec<Value>>() {
        all.extend(page?);
    }
    Ok(all)
}

async fn api_pages(gh: &Gh, path: &str) -> AppResult<Vec<Value>> {
    let args = ["api", "--hostname", HOST, "--paginate", path];
    paged(&gh.run(&args).await?.ok(&args)?.stdout)
}

fn file_of(v: &Value) -> PrFile {
    let status = match v.get("status").and_then(Value::as_str).unwrap_or("") {
        "added" | "copied" => "A",
        "removed" => "D",
        "renamed" => "R",
        _ => "M",
    };
    PrFile {
        path: text(v, "filename"),
        previous_path: v
            .get("previous_filename")
            .and_then(Value::as_str)
            .map(str::to_string),
        status: status.into(),
        additions: num(v, "additions"),
        deletions: num(v, "deletions"),
    }
}

async fn files_in(gh: &Gh, repo: &Repo, number: u64) -> AppResult<Vec<PrFile>> {
    let path = format!("{}/pulls/{number}/files?per_page=100", repo.api());
    Ok(api_pages(gh, &path).await?.iter().map(file_of).collect())
}

pub async fn files(gh: &Gh, cwd: &str, pin: Option<&str>, number: u64) -> AppResult<Vec<PrFile>> {
    let (_, repo) = repo::find(cwd, pin).await?;
    files_in(gh, &repo, number).await
}

fn review_state(s: &str) -> String {
    s.to_ascii_lowercase().replace('_', "-")
}

pub fn reviewers(view: &Value) -> Vec<Reviewer> {
    let mut out: Vec<Reviewer> = Vec::new();
    for r in view
        .get("latestReviews")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        out.push(Reviewer {
            name: login(r.get("author")),
            state: review_state(&text(r, "state")),
        });
    }
    for r in view
        .get("reviewRequests")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        // 사용자는 `login`, 팀은 `slug`(없으면 `name`)다.
        let name = ["login", "slug", "name"]
            .iter()
            .map(|k| text(r, k))
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        if !name.is_empty() && !out.iter().any(|x| x.name == name) {
            out.push(Reviewer {
                name,
                state: "pending".into(),
            });
        }
    }
    out
}

/// 댓글·리뷰·코드 줄 댓글을 시간순 하나로 합친다. 글도 판정도 없는 리뷰(코드 줄 댓글을 묶는 껍데기)와 임시 저장 리뷰는 버린다.
pub fn timeline(view: &Value, inline: &[Value]) -> Vec<Entry> {
    let mut out = Vec::new();
    for c in view
        .get("comments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        out.push(Entry {
            id: text(c, "id"),
            kind: "comment".into(),
            author: login(c.get("author")),
            created_at: text(c, "createdAt"),
            body: text(c, "body"),
            state: None,
            path: None,
            line: None,
        });
    }
    for r in view
        .get("reviews")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let state = text(r, "state");
        let body = text(r, "body");
        if state == "PENDING" || (state == "COMMENTED" && body.trim().is_empty()) {
            continue;
        }
        out.push(Entry {
            id: text(r, "id"),
            kind: "review".into(),
            author: login(r.get("author")),
            created_at: text(r, "submittedAt"),
            body,
            state: Some(review_state(&state)),
            path: None,
            line: None,
        });
    }
    for c in inline {
        out.push(Entry {
            id: c.get("id").map(|i| i.to_string()).unwrap_or_default(),
            kind: "inline".into(),
            author: login(c.get("user")),
            created_at: text(c, "created_at"),
            body: text(c, "body"),
            state: None,
            path: Some(text(c, "path")),
            line: c
                .get("line")
                .or_else(|| c.get("original_line"))
                .and_then(Value::as_u64),
        });
    }
    // ISO 8601(UTC)이라 글자 순서가 시간 순서다. 같은 때면 읽은 순서를 지킨다.
    out.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    out
}

const VIEW_FIELDS: &str = "number,title,state,isDraft,url,author,createdAt,body,baseRefName,headRefName,headRefOid,commits,additions,deletions,changedFiles,labels,reviewRequests,latestReviews,reviews,comments,statusCheckRollup,mergeable";

pub async fn detail(gh: &Gh, cwd: &str, pin: Option<&str>, number: u64) -> AppResult<PrDetail> {
    let ctx = repo::context(gh, cwd, pin).await?;
    let n = number_arg(number);
    let slug = ctx.repo.slug();
    let view_args = ["pr", "view", &n, "-R", &slug, "--json", VIEW_FIELDS];
    let inline_path = format!("{}/pulls/{number}/comments?per_page=100", ctx.repo.api());
    let (view, inline) = tokio::join!(gh.run(&view_args), api_pages(gh, &inline_path));
    let view = lists::json(&view?.ok(&view_args)?)?;
    let inline = inline?;
    // 읽지 못한 검사는 `unreadable`로 알리고 목록은 비운다(화면이 병합을 막는다).
    let parsed = view.get("statusCheckRollup").and_then(checks::items);
    let (checks, items) = match parsed {
        Some(items) => (checks::summarize(&items), items),
        None => (Checks::Unreadable, Vec::new()),
    };
    Ok(PrDetail {
        number: num(&view, "number"),
        title: text(&view, "title"),
        state: text(&view, "state").to_ascii_lowercase(),
        draft: view
            .get("isDraft")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        url: text(&view, "url"),
        author: login(view.get("author")),
        created_at: text(&view, "createdAt"),
        body: text(&view, "body"),
        base: text(&view, "baseRefName"),
        head: text(&view, "headRefName"),
        head_sha: text(&view, "headRefOid"),
        commits: view
            .get("commits")
            .and_then(Value::as_array)
            .map_or(0, |c| c.len() as u64),
        additions: num(&view, "additions"),
        deletions: num(&view, "deletions"),
        changed_files: num(&view, "changedFiles"),
        labels: view.get("labels").map(lists::labels).unwrap_or_default(),
        reviewers: reviewers(&view),
        checks,
        check_items: items,
        mergeable: match text(&view, "mergeable").as_str() {
            "MERGEABLE" => "mergeable",
            "CONFLICTING" => "conflicting",
            _ => "unknown",
        }
        .into(),
        timeline: timeline(&view, &inline),
        repo: ctx.repo,
        viewer: ctx.viewer,
        root: ctx.root,
    })
}

/// URL 경로 한 마디로 쓰도록 `/`와 안 예약 글자 말고는 `%XX`로 바꾼다(`?`·`#`·공백이 경로를 깨지 않게).
pub fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

enum Side {
    /// PR 파일 상태가 `added`(옛 쪽) · `removed`(새 쪽)라 원래 없는 쪽. 조회하지 않는다.
    Missing,
    Big,
    Data(Vec<u8>),
}

async fn content(gh: &Gh, repo: &Repo, path: &str, sha: &str, limit: usize) -> AppResult<Side> {
    let endpoint = format!("{}/contents/{}?ref={sha}", repo.api(), encode_path(path));
    let args = [
        "api",
        "--hostname",
        HOST,
        "-H",
        "Accept: application/vnd.github.raw",
        &endpoint,
    ];
    let out = gh.run(&args).await?.ok(&args)?;
    Ok(if out.stdout.len() > limit {
        Side::Big
    } else {
        Side::Data(out.stdout)
    })
}

/// 합치는 브랜치와 PR 머리의 공통 조상과 PR 머리 커밋. 공통 조상을 못 구하면 오류다.
async fn merge_base(gh: &Gh, repo: &Repo, number: u64) -> AppResult<(String, String)> {
    let path = format!("{}/pulls/{number}", repo.api());
    let args = [
        "api",
        "--hostname",
        HOST,
        &path,
        "--jq",
        ".base.sha + \" \" + .head.sha",
    ];
    let out = gh.run(&args).await?.ok(&args)?.text();
    let (base, head) = out
        .trim()
        .split_once(' ')
        .ok_or_else(|| AppError::invalid("PR의 커밋을 읽지 못했다"))?;
    let compare = format!("{}/compare/{base}...{head}", repo.api());
    let cargs = [
        "api",
        "--hostname",
        HOST,
        &compare,
        "--jq",
        ".merge_base_commit.sha",
    ];
    let from = gh.run(&cargs).await?.ok(&cargs)?.text().trim().to_string();
    if from.is_empty() {
        return Err(AppError::invalid("PR의 공통 조상을 읽지 못했다"));
    }
    Ok((from, head.to_string()))
}

pub async fn file_versions(
    gh: &Gh,
    cwd: &str,
    pin: Option<&str>,
    number: u64,
    path: &str,
    force: bool,
) -> AppResult<Versions> {
    let limit = if force {
        crate::fs::MAX_TEXT_BYTES as usize
    } else {
        MAX_BYTES
    };
    let (root, repo) = repo::find(cwd, pin).await?;
    let files = files_in(gh, &repo, number).await?;
    let file = files
        .iter()
        .find(|f| f.path == path)
        .ok_or_else(|| AppError::new(NOT_FOUND, "이 PR에서 바뀐 파일이 아니다"))?;
    let (base_sha, head_sha) = merge_base(gh, &repo, number).await?;
    let old_path = file.previous_path.as_deref().unwrap_or(path);
    let old = async {
        if file.status == "A" {
            Ok(Side::Missing)
        } else {
            content(gh, &repo, old_path, &base_sha, limit).await
        }
    };
    let new = async {
        if file.status == "D" {
            Ok(Side::Missing)
        } else {
            content(gh, &repo, path, &head_sha, limit).await
        }
    };
    let (old, new) = tokio::join!(old, new);
    let (old, new) = (old?, new?);
    let binary = |s: &Side| matches!(s, Side::Data(b) if b.iter().take(8000).any(|x| *x == 0));
    let mut v = Versions {
        root,
        ..Versions::default()
    };
    if binary(&old) || binary(&new) {
        v.binary = true;
    } else if matches!(old, Side::Big) || matches!(new, Side::Big) {
        v.too_large = true;
    } else {
        let read = |s: Side| match s {
            Side::Data(b) => Some(String::from_utf8_lossy(&b).into_owned()),
            _ => None,
        };
        v.old = read(old);
        v.new = read(new);
    }
    Ok(v)
}

pub async fn checkout(gh: &Gh, cwd: &str, pin: Option<&str>, number: u64) -> AppResult<()> {
    let (_, repo) = repo::find(cwd, pin).await?;
    let n = number_arg(number);
    let slug = repo.slug();
    let args = ["pr", "checkout", &n, "-R", &slug];
    // `gh`가 git을 이 폴더(작업 트리)에서 돌린다. 격리 서브의 worktree면 `cwd`가 맨 위 폴더와 다르다.
    gh.run_in(Some(cwd), &args, None, LONG).await?.ok(&args)?;
    Ok(())
}

pub async fn review(
    gh: &Gh,
    cwd: &str,
    pin: Option<&str>,
    number: u64,
    kind: &str,
    body: &str,
) -> AppResult<()> {
    let flag = match kind {
        "comment" => "--comment",
        "approve" => "--approve",
        "request-changes" => "--request-changes",
        _ => return Err(AppError::invalid("모르는 리뷰 종류다")),
    };
    let body = body.trim();
    if body.is_empty() && kind != "approve" {
        return Err(AppError::invalid("리뷰 글이 비었다").with_text("github.empty-review", []));
    }
    let (_, repo) = repo::find(cwd, pin).await?;
    let n = number_arg(number);
    let slug = repo.slug();
    let mut args = vec!["pr", "review", &n, "-R", &slug, flag];
    if !body.is_empty() {
        args.extend(["-F", "-"]);
    }
    let out = gh
        .run_with(&args, (!body.is_empty()).then_some(body.as_bytes()), LONG)
        .await?;
    out.ok(&args)?;
    Ok(())
}

pub async fn comment(
    gh: &Gh,
    cwd: &str,
    pin: Option<&str>,
    number: u64,
    body: &str,
) -> AppResult<()> {
    let body = body.trim();
    if body.is_empty() {
        return Err(AppError::invalid("댓글이 비었다").with_text("github.empty-comment", []));
    }
    let (_, repo) = repo::find(cwd, pin).await?;
    let n = number_arg(number);
    let slug = repo.slug();
    let args = ["pr", "comment", &n, "-R", &slug, "-F", "-"];
    gh.run_with(&args, Some(body.as_bytes()), LONG)
        .await?
        .ok(&args)?;
    Ok(())
}

/// 허용된 방식 중 사용자의 기본을 고른다. 기본이 없거나 막혔으면 merge → squash → rebase 순 첫 번째다.
pub fn pick_method(
    default: Option<&str>,
    merge: bool,
    squash: bool,
    rebase: bool,
) -> Option<&'static str> {
    let allowed = |m: &str| match m {
        "merge" => merge,
        "squash" => squash,
        "rebase" => rebase,
        _ => false,
    };
    let default = match default {
        Some("MERGE") => Some("merge"),
        Some("SQUASH") => Some("squash"),
        Some("REBASE") => Some("rebase"),
        _ => None,
    };
    default.filter(|m| allowed(m)).or_else(|| {
        ["merge", "squash", "rebase"]
            .into_iter()
            .find(|m| allowed(m))
    })
}

const MERGE_QUERY: &str = "query($owner:String!,$name:String!){repository(owner:$owner,name:$name){viewerDefaultMergeMethod mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed}}";
const MERGE_QUERY_PLAIN: &str = "query($owner:String!,$name:String!){repository(owner:$owner,name:$name){mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed}}";

async fn merge_settings(gh: &Gh, repo: &Repo, query: &str) -> AppResult<Value> {
    let q = format!("query={query}");
    let (owner, name) = (
        format!("owner={}", repo.owner),
        format!("name={}", repo.name),
    );
    // 값은 `-f`(글자 그대로)로 넘긴다. `-F`는 숫자처럼 생긴 레포 이름을 정수로 바꾼다.
    let args = [
        "api",
        "graphql",
        "--hostname",
        HOST,
        "-f",
        &q,
        "-f",
        &owner,
        "-f",
        &name,
    ];
    let out = gh.run(&args).await?.ok(&args)?;
    Ok(lists::json(&out)?
        .pointer("/data/repository")
        .cloned()
        .unwrap_or(Value::Null))
}

/// 이 레포에서 쓸 병합 방식: `merge` · `squash` · `rebase`.
pub async fn merge_method(gh: &Gh, cwd: &str, pin: Option<&str>) -> AppResult<String> {
    let (_, repo) = repo::find(cwd, pin).await?;
    // `viewerDefaultMergeMethod`를 못 읽는 환경(옛 GitHub Enterprise 등)이면 허용 목록만으로 고른다.
    let settings = match merge_settings(gh, &repo, MERGE_QUERY).await {
        Ok(s) if !s.is_null() => s,
        _ => merge_settings(gh, &repo, MERGE_QUERY_PLAIN).await?,
    };
    let flag = |k: &str| settings.get(k).and_then(Value::as_bool).unwrap_or(false);
    pick_method(
        settings
            .get("viewerDefaultMergeMethod")
            .and_then(Value::as_str),
        flag("mergeCommitAllowed"),
        flag("squashMergeAllowed"),
        flag("rebaseMergeAllowed"),
    )
    .map(str::to_string)
    .ok_or_else(|| {
        AppError::invalid("이 레포는 병합을 허용하지 않는다").with_text("github.no-merge", [])
    })
}

pub async fn merge(
    gh: &Gh,
    cwd: &str,
    pin: Option<&str>,
    number: u64,
    method: &str,
    head_sha: &str,
) -> AppResult<()> {
    // 사용자가 확인 창에서 본 커밋. 그 사이 새 커밋이 올라오면 gh가 거절한다.
    if !(40..=64).contains(&head_sha.len()) || !head_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::invalid("병합할 커밋을 알 수 없다"));
    }
    let flag = match method {
        "merge" => "--merge",
        "squash" => "--squash",
        "rebase" => "--rebase",
        _ => return Err(AppError::invalid("모르는 병합 방식이다")),
    };
    let (_, repo) = repo::find(cwd, pin).await?;
    let n = number_arg(number);
    let slug = repo.slug();
    let args = [
        "pr",
        "merge",
        &n,
        "-R",
        &slug,
        flag,
        "--match-head-commit",
        head_sha,
    ];
    gh.run_with(&args, None, LONG).await?.ok(&args)?;
    Ok(())
}
