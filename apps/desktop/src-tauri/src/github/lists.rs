//! 오른쪽 패널 GitHub 쪽이 한 번에 읽는 목록(spec/02 6.7절): PR 세 묶음과 이슈 두 묶음.
//!
//! Waiting For My Review는 `review-requested:@me`, Created By Me는 `author:@me`, All Open은 열린 PR 전부다.
//! My Issues는 내게 배정된 열린 이슈, Created Issues는 내가 만든 열린 이슈다. 묶음마다 100건까지 읽는다.
//! 다섯 목록은 서로 기다리지 않고 함께 읽는다.

use serde::Serialize;
use serde_json::Value;

use crate::error::AppResult;

use super::checks::{self, Checks};
use super::gh::{Gh, Out};
use super::repo::{self, Repo};

const LIMIT: &str = "100";

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrItem {
    pub number: u64,
    pub title: String,
    pub checks: Checks,
    pub draft: bool,
    pub head_ref: String,
    pub author: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Label {
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IssueItem {
    pub number: u64,
    pub title: String,
    pub labels: Vec<Label>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub repo: Repo,
    pub viewer: String,
    pub root: String,
    pub waiting: Vec<PrItem>,
    pub created: Vec<PrItem>,
    pub open: Vec<PrItem>,
    pub mine: Vec<IssueItem>,
    pub created_issues: Vec<IssueItem>,
}

pub fn json(out: &Out) -> AppResult<Value> {
    Ok(serde_json::from_slice(&out.stdout)?)
}

fn str_of(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

pub fn labels(v: &Value) -> Vec<Label> {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|l| Label {
                    name: str_of(l, "name"),
                    color: str_of(l, "color"),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn pr_items(v: &Value) -> Vec<PrItem> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    Some(PrItem {
                        number: p.get("number")?.as_u64()?,
                        title: str_of(p, "title"),
                        checks: p
                            .get("statusCheckRollup")
                            .map_or(Checks::None, checks::rollup),
                        draft: p.get("isDraft").and_then(Value::as_bool).unwrap_or(false),
                        head_ref: str_of(p, "headRefName"),
                        author: p
                            .get("author")
                            .map(|a| str_of(a, "login"))
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn issue_items(v: &Value) -> Vec<IssueItem> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|i| {
                    Some(IssueItem {
                        number: i.get("number")?.as_u64()?,
                        title: str_of(i, "title"),
                        labels: i.get("labels").map(labels).unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn prs(gh: &Gh, slug: &str, search: Option<&str>) -> AppResult<Vec<PrItem>> {
    let mut args = vec![
        "pr",
        "list",
        "-R",
        slug,
        "--state",
        "open",
        "--limit",
        LIMIT,
        "--json",
        "number,title,isDraft,headRefName,author,statusCheckRollup",
    ];
    if let Some(s) = search {
        args.extend(["--search", s]);
    }
    let out = gh.run(&args).await?.ok(&args)?;
    Ok(pr_items(&json(&out)?))
}

async fn issues(gh: &Gh, slug: &str, who: [&str; 2]) -> AppResult<Vec<IssueItem>> {
    let mut args = vec![
        "issue",
        "list",
        "-R",
        slug,
        "--state",
        "open",
        "--limit",
        LIMIT,
        "--json",
        "number,title,labels",
    ];
    args.extend(who);
    let out = gh.run(&args).await?;
    // 이슈를 끈 레포는 빈 목록이다.
    if !out.success() && out.stderr.contains("disabled issues") {
        return Ok(Vec::new());
    }
    Ok(issue_items(&json(&out.ok(&args)?)?))
}

pub async fn overview(gh: &Gh, cwd: &str) -> AppResult<Overview> {
    let ctx = repo::context(gh, cwd).await?;
    let slug = ctx.repo.slug();
    let (waiting, created, open, mine, created_issues) = tokio::join!(
        prs(gh, &slug, Some("review-requested:@me")),
        prs(gh, &slug, Some("author:@me")),
        prs(gh, &slug, None),
        issues(gh, &slug, ["--assignee", "@me"]),
        issues(gh, &slug, ["--author", "@me"]),
    );
    Ok(Overview {
        repo: ctx.repo,
        viewer: ctx.viewer,
        root: ctx.root,
        waiting: waiting?,
        created: created?,
        open: open?,
        mine: mine?,
        created_issues: created_issues?,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IssueDetail {
    pub number: u64,
    pub title: String,
    pub body: String,
}

/// 이슈 하나의 번호 · 제목 · 본문. Start Working on Issue가 새 세션의 첫 지시를 만들 때 읽는다.
pub async fn issue(gh: &Gh, cwd: &str, number: u64) -> AppResult<IssueDetail> {
    let (_, repo) = repo::find(cwd).await?;
    let (n, slug) = (number.to_string(), repo.slug());
    let args = [
        "issue",
        "view",
        &n,
        "-R",
        &slug,
        "--json",
        "number,title,body",
    ];
    let v = json(&gh.run(&args).await?.ok(&args)?)?;
    Ok(IssueDetail {
        number: v.get("number").and_then(Value::as_u64).unwrap_or(number),
        title: str_of(&v, "title"),
        body: str_of(&v, "body"),
    })
}
