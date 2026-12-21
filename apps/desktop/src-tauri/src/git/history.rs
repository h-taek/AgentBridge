//! 그래프(커밋 기록)와 커밋이 바꾼 파일. 그래프는 HEAD와 지역 · 원격 브랜치 전부를 읽는다(`--topo-order`). 줄 배치는 화면이 한다.

use serde::Serialize;

use crate::error::{AppError, AppResult};

use super::repo::Repo;
use super::run;
use super::status::{Change, parse_numstat};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommitRef {
    pub name: String,
    /// `head`(지금 브랜치, 분리된 HEAD면 이름 `HEAD`) · `upstream`(그 원격 짝) · `local`(다른 지역 브랜치) · `remote`(다른 원격 브랜치).
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Commit {
    pub sha: String,
    pub short_sha: String,
    pub parents: Vec<String>,
    pub subject: String,
    pub refs: Vec<CommitRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Graph {
    pub commits: Vec<Commit>,
    pub has_more: bool,
}

const FIELD: char = '\x1f';

/// `log -z --decorate=full --format=%H\x1f%P\x1f%h\x1f%D\x1f%s` 출력. `head`는 지금 브랜치 이름(분리된 HEAD면 없음),
/// `upstream`은 그 원격 짝(`origin/main`)이다. 표지는 지역 · 원격 브랜치만 단다 — 태그와 `원격/HEAD`는 뺀다. 한 커밋의 표지는
/// 지금 브랜치 · 원격 짝 · 다른 지역 · 다른 원격 순이다.
pub fn parse_log(raw: &[u8], head: Option<&str>, upstream: Option<&str>) -> Vec<Commit> {
    let text = String::from_utf8_lossy(raw);
    text.split('\0')
        .filter(|r| !r.trim().is_empty())
        .filter_map(|rec| {
            let mut f = rec.trim_start_matches('\n').splitn(5, FIELD);
            let sha = f.next()?.to_string();
            let parents = f.next()?.split_whitespace().map(str::to_string).collect();
            let short_sha = f.next()?.to_string();
            let decor = f.next()?;
            let subject = f.next().unwrap_or("").to_string();
            let mut refs = Vec::new();
            for part in decor.split(", ") {
                // "HEAD -> refs/heads/develop", "HEAD", "refs/remotes/origin/develop", "tag: refs/tags/v1"
                let part = part.strip_prefix("HEAD -> ").unwrap_or(part);
                let (name, kind) = if part == "HEAD" {
                    if head.is_some() {
                        continue;
                    }
                    ("HEAD", "head")
                } else if let Some(name) = part.strip_prefix("refs/heads/") {
                    (name, if head == Some(name) { "head" } else { "local" })
                } else if let Some(name) = part.strip_prefix("refs/remotes/") {
                    if name.ends_with("/HEAD") {
                        continue;
                    }
                    (
                        name,
                        if upstream == Some(name) {
                            "upstream"
                        } else {
                            "remote"
                        },
                    )
                } else {
                    continue;
                };
                refs.push(CommitRef {
                    name: name.to_string(),
                    kind: kind.into(),
                });
            }
            refs.sort_by_key(|r| match r.kind.as_str() {
                "head" => 0,
                "upstream" => 1,
                "local" => 2,
                _ => 3,
            });
            Some(Commit {
                sha,
                short_sha,
                parents,
                subject,
                refs,
            })
        })
        .collect()
}

pub async fn graph(repo: &Repo, skip: usize, limit: usize) -> AppResult<Graph> {
    let has_head = run::run(&repo.top, &["rev-parse", "--verify", "-q", "HEAD"])
        .await?
        .success();
    if !has_head {
        return Ok(Graph {
            commits: vec![],
            has_more: false,
        });
    }
    let head = run::run(&repo.top, &["symbolic-ref", "-q", "--short", "HEAD"]).await?;
    let head = head.success().then(|| head.text().trim().to_string());
    let up = run::run(
        &repo.top,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .await?;
    let upstream = up.success().then(|| up.text().trim().to_string());
    let skip_arg = format!("--skip={skip}");
    let max_arg = format!("--max-count={}", limit + 1);
    let args = [
        "log",
        "--topo-order",
        "-z",
        "--decorate=full",
        "--format=%H\x1f%P\x1f%h\x1f%D\x1f%s",
        &skip_arg,
        &max_arg,
        "--branches",
        "--remotes",
        "HEAD",
    ];
    let out = run::run_ok(&repo.top, &args).await?;
    let mut commits = parse_log(&out.stdout, head.as_deref(), upstream.as_deref());
    let has_more = commits.len() > limit;
    commits.truncate(limit);
    Ok(Graph { commits, has_more })
}

/// `--name-status -z` 출력: `M\0경로\0`, 이름 바꿈·복사는 `R100\0옛\0새\0`.
pub fn parse_name_status(raw: &[u8]) -> Vec<Change> {
    let text = String::from_utf8_lossy(raw);
    let mut out = Vec::new();
    let mut it = text.split('\0');
    while let Some(s) = it.next() {
        let Some(first) = s.chars().next() else {
            continue;
        };
        let status = match first {
            'M' | 'A' | 'D' | 'R' | 'C' | 'T' => first.to_string(),
            _ => continue,
        };
        if first == 'R' || first == 'C' {
            let old = it.next().unwrap_or("").to_string();
            let new = it.next().unwrap_or("").to_string();
            out.push(Change {
                path: new,
                orig_path: Some(old),
                status,
                added: None,
                deleted: None,
            });
        } else {
            let p = it.next().unwrap_or("").to_string();
            out.push(Change {
                path: p,
                orig_path: None,
                status,
                added: None,
                deleted: None,
            });
        }
    }
    out
}

/// 커밋이 첫 부모 대비 바꾼 파일(루트 커밋은 빈 트리 대비). 이름 바뀐 파일은 새 경로에 옛 경로를 붙인다.
pub async fn commit_files(repo: &Repo, sha: &str) -> AppResult<Vec<Change>> {
    let parent = first_parent(repo, sha).await?;
    let mut ns = vec![
        "diff-tree",
        "-r",
        "-M",
        "-z",
        "--no-commit-id",
        "--name-status",
    ];
    let mut nu = vec!["diff-tree", "-r", "-M", "-z", "--no-commit-id", "--numstat"];
    let range: Vec<&str> = match parent.as_deref() {
        Some(p) => vec![p, sha],
        None => vec!["--root", sha],
    };
    ns.extend(&range);
    nu.extend(&range);
    let (a, b) = tokio::try_join!(run::run_ok(&repo.top, &ns), run::run_ok(&repo.top, &nu))?;
    let stat = parse_numstat(&b.stdout);
    let mut files = parse_name_status(&a.stdout);
    for f in &mut files {
        if let Some((add, del)) = stat.get(&f.path) {
            f.added = *add;
            f.deleted = *del;
        }
    }
    files.sort_by(|x, y| x.path.cmp(&y.path));
    Ok(files)
}

/// 그래프 줄에 마우스를 올렸을 때 보이는 커밋 정보(VS Code 그래프 호버).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitDetail {
    pub author: String,
    pub email: String,
    /// 작성 시각(ISO 8601, `%aI`).
    pub date: String,
    /// 커밋 메시지 전체(`%B`, 끝 공백은 뗀다).
    pub message: String,
    pub files: u32,
    pub insertions: u32,
    pub deletions: u32,
    /// origin이 GitHub면 그 커밋의 웹 주소.
    pub web_url: Option<String>,
}

/// 커밋 하나의 작성자·시각·메시지·변경 규모(첫 부모 대비, `--shortstat`)와 GitHub 주소.
pub async fn commit_detail(repo: &Repo, sha: &str) -> AppResult<CommitDetail> {
    check_rev(sha)?;
    let meta = ["show", "-s", "--format=%an%x1f%ae%x1f%aI%x1f%B", sha];
    let stat = [
        "show",
        "--shortstat",
        "--format=",
        "--diff-merges=first-parent",
        sha,
    ];
    let (m, s) = tokio::try_join!(run::run_ok(&repo.top, &meta), run::run_ok(&repo.top, &stat))?;
    let remote = run::run(&repo.top, &["remote", "get-url", "origin"]).await?;
    let text = m.text();
    let mut f = text.splitn(4, FIELD);
    let (files, insertions, deletions) = parse_shortstat(&s.text());
    Ok(CommitDetail {
        author: f.next().unwrap_or("").to_string(),
        email: f.next().unwrap_or("").to_string(),
        date: f.next().unwrap_or("").to_string(),
        message: f.next().unwrap_or("").trim_end().to_string(),
        files,
        insertions,
        deletions,
        web_url: if remote.success() {
            github_commit_url(remote.text().trim(), sha)
        } else {
            None
        },
    })
}

/// ` 2 files changed, 27 insertions(+), 1 deletion(-)` → (2, 27, 1). 없는 항목은 0.
pub fn parse_shortstat(s: &str) -> (u32, u32, u32) {
    let (mut files, mut ins, mut del) = (0, 0, 0);
    for part in s.trim().split(',') {
        let mut w = part.split_whitespace();
        let (Some(n), Some(word)) = (w.next(), w.next()) else {
            continue;
        };
        let Ok(n) = n.parse::<u32>() else { continue };
        if word.starts_with("file") {
            files = n;
        } else if word.starts_with("insertion") {
            ins = n;
        } else if word.starts_with("deletion") {
            del = n;
        }
    }
    (files, ins, del)
}

/// origin 주소(`git@github.com:o/r.git`, `https://github.com/o/r(.git)`, `ssh://git@github.com/o/r`)가 GitHub면 커밋 웹 주소.
pub fn github_commit_url(remote: &str, sha: &str) -> Option<String> {
    let rest = remote
        .strip_prefix("git@github.com:")
        .or_else(|| remote.strip_prefix("https://github.com/"))
        .or_else(|| remote.strip_prefix("ssh://git@github.com/"))?;
    let repo = rest.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = repo.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    if owner.is_empty() || name.is_empty() {
        return None;
    }
    Some(format!("https://github.com/{owner}/{name}/commit/{sha}"))
}

/// 커밋의 첫 부모. 루트 커밋이면 없다.
pub async fn first_parent(repo: &Repo, sha: &str) -> AppResult<Option<String>> {
    check_rev(sha)?;
    let out = run::run_ok(&repo.top, &["log", "-1", "--format=%P", sha]).await?;
    Ok(out.text().split_whitespace().next().map(str::to_string))
}

/// 해시 자리에 옵션이 끼어들지 못하게 한다.
pub fn check_rev(sha: &str) -> AppResult<()> {
    if sha.is_empty() || sha.starts_with('-') || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::invalid("커밋 해시가 아니다"));
    }
    Ok(())
}
