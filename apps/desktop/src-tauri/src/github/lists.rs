//! 오른쪽 패널 GitHub 쪽이 한 번에 읽는 목록(spec/02 6.7절): PR 세 묶음과 이슈 두 묶음.
//!
//! Waiting For My Review는 `review-requested:@me`, Created By Me는 `author:@me`, All Open은 열린 PR 전부다.
//! My Issues는 내게 배정된 열린 이슈, Created Issues는 내가 만든 열린 이슈다. 묶음마다 100건까지 읽는다.
//! 다섯 목록은 서로 기다리지 않고 함께 읽는다. 묶음이 꽉 차면(`limit`건) 더 있을 수 있어, 화면이 '더 보기'로 그 묶음만
//! 100건 더 크게 다시 읽는다(`gh`에는 쪽 넘기기가 없어 한도를 키워 처음부터 읽는다). 한도는 최대 1000건이다.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;

use crate::error::AppResult;

use super::checks::{self, Checks};
use super::gh::{Gh, Out};
use super::repo::{self, Repo};

/// 묶음 하나를 한 번에 읽는 건수이자 '더 보기'로 느는 단위.
pub const PAGE: u32 = 100;
const MAX: u32 = 1000;

/// 화면이 쥔 묶음별 한도(`waiting` · `created` · `open` · `mine` · `createdIssues`). 없으면 한 쪽이다.
pub type Limits = HashMap<String, u32>;

fn limit_of(limits: &Limits, group: &str) -> u32 {
    limits.get(group).copied().unwrap_or(PAGE).clamp(PAGE, MAX)
}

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
                        checks: checks::rollup(p.get("statusCheckRollup")),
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

async fn prs(gh: &Gh, slug: &str, search: Option<&str>, limit: u32) -> AppResult<Vec<PrItem>> {
    let limit = limit.to_string();
    let mut args = vec![
        "pr",
        "list",
        "-R",
        slug,
        "--state",
        "open",
        "--limit",
        &limit,
        "--json",
        "number,title,isDraft,headRefName,author,statusCheckRollup",
    ];
    if let Some(s) = search {
        args.extend(["--search", s]);
    }
    let out = gh.run(&args).await?.ok(&args)?;
    Ok(pr_items(&json(&out)?))
}

async fn issues(gh: &Gh, slug: &str, who: [&str; 2], limit: u32) -> AppResult<Vec<IssueItem>> {
    let limit = limit.to_string();
    let mut args = vec![
        "issue",
        "list",
        "-R",
        slug,
        "--state",
        "open",
        "--limit",
        &limit,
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

pub async fn overview(
    gh: &Gh,
    cwd: &str,
    pin: Option<&str>,
    limits: &Limits,
) -> AppResult<Overview> {
    let ctx = repo::context(gh, cwd, pin).await?;
    let slug = ctx.repo.slug();
    let (waiting, created, open, mine, created_issues) = tokio::join!(
        prs(
            gh,
            &slug,
            Some("review-requested:@me"),
            limit_of(limits, "waiting")
        ),
        prs(gh, &slug, Some("author:@me"), limit_of(limits, "created")),
        prs(gh, &slug, None, limit_of(limits, "open")),
        issues(gh, &slug, ["--assignee", "@me"], limit_of(limits, "mine")),
        issues(
            gh,
            &slug,
            ["--author", "@me"],
            limit_of(limits, "createdIssues")
        ),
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
pub async fn issue(gh: &Gh, cwd: &str, pin: Option<&str>, number: u64) -> AppResult<IssueDetail> {
    let (_, repo) = repo::find(cwd, pin).await?;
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

/// '더 보기'가 읽는 묶음 하나(PR 묶음이면 `prs`, 이슈 묶음이면 `issues`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Items {
    Prs(Vec<PrItem>),
    Issues(Vec<IssueItem>),
}

pub async fn group(
    gh: &Gh,
    cwd: &str,
    pin: Option<&str>,
    group: &str,
    limit: u32,
) -> AppResult<Items> {
    let (_, repo) = repo::find(cwd, pin).await?;
    let slug = repo.slug();
    let limit = limit.clamp(PAGE, MAX);
    Ok(match group {
        "waiting" => Items::Prs(prs(gh, &slug, Some("review-requested:@me"), limit).await?),
        "created" => Items::Prs(prs(gh, &slug, Some("author:@me"), limit).await?),
        "open" => Items::Prs(prs(gh, &slug, None, limit).await?),
        "mine" => Items::Issues(issues(gh, &slug, ["--assignee", "@me"], limit).await?),
        "createdIssues" => Items::Issues(issues(gh, &slug, ["--author", "@me"], limit).await?),
        _ => return Err(crate::error::AppError::invalid("모르는 묶음이다")),
    })
}
