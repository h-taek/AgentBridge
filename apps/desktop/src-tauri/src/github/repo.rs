//! 폴더가 가리키는 GitHub 레포와 지금 로그인한 사용자를 찾는다.
//!
//! - 레포는 `origin` 원격(없거나 GitHub가 아니면 다른 원격 중 첫 GitHub 원격)이다. VS Code GitHub 확장처럼 `origin`을 먼저 본다.
//! - GitHub는 호스트가 `github.com`인 원격만이다. 원격이 없거나 GitHub가 아니거나 git 저장소가 아니면 모두 같은 안내다.
//! - 로그인은 `gh api user`로 본다. 종료 코드 4(인증 필요)나 `gh auth login` 안내면 로그인이 없는 것이다.

use std::path::Path;
use std::process::Stdio;

use ergane_platform::process::{GIT_ARGS, Launch, Prepare};
use serde::Serialize;
use serde_json::json;
#[cfg(test)]
use tokio::process::Command;

use crate::error::{AppError, AppResult, IO, NOT_FOUND, TIMEOUT};

use super::gh::{Gh, SHORT};

pub const HOST: &str = "github.com";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Repo {
    pub host: String,
    pub owner: String,
    pub name: String,
}

impl Repo {
    /// `gh -R`에 넘기는 `호스트/소유자/레포`.
    pub fn slug(&self) -> String {
        format!("{}/{}/{}", self.host, self.owner, self.name)
    }

    /// `소유자/레포`. PR 탭·요청이 고정해 두는 저장소 표시다.
    pub fn full(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    /// REST 경로의 앞부분.
    pub fn api(&self) -> String {
        format!("repos/{}/{}", self.owner, self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Context {
    pub repo: Repo,
    /// 로그인한 사용자의 GitHub 이름.
    pub viewer: String,
    /// 저장소 맨 위 폴더(절대 경로).
    pub root: String,
}

pub fn no_remote() -> AppError {
    AppError::invalid("이 레포는 GitHub 원격이 없다")
        .with_text("github.no-remote", [])
        .with_data(json!({ "reason": "no-github-remote" }))
}

pub fn not_logged_in() -> AppError {
    AppError::invalid("GitHub CLI에 로그인되어 있지 않다")
        .with_text("github.not-logged-in", [])
        .with_data(json!({ "reason": "not-logged-in" }))
}

/// 화면이 고정해 둔 저장소와 지금 폴더의 원격이 다르다. 그 사이 `origin`이 바뀐 것이다.
pub fn repo_changed(expected: &str, actual: &str) -> AppError {
    AppError::invalid(format!(
        "이 폴더의 GitHub 원격이 {expected}에서 {actual}로 바뀌었다"
    ))
    .with_text(
        "github.repo-changed",
        [
            ("expected", expected.to_owned()),
            ("actual", actual.to_owned()),
        ],
    )
    .with_data(json!({ "reason": "repo-changed", "expected": expected, "actual": actual }))
}

/// 원격 주소 하나에서 GitHub 레포를 읽는다. `https://github.com/o/r(.git)` · `git@github.com:o/r.git` ·
/// `ssh://git@github.com(:포트)/o/r.git` · `git://github.com/o/r`. 그 밖은 `None`이다.
pub fn parse_remote(url: &str) -> Option<Repo> {
    let url = url.trim();
    let (authority, path) = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?,
        None => {
            // scp 형식: `[사용자@]호스트:경로`. 경로가 `/`로 시작하면 로컬 경로일 수 있어 호스트 칸에 `/`가 없어야 한다.
            let (host, path) = url.split_once(':')?;
            if host.contains('/') {
                return None;
            }
            (host, path)
        }
    };
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?.to_ascii_lowercase();
    if host != HOST && host != "ssh.github.com" {
        return None;
    }
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    if owner.is_empty() || name.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(Repo {
        host: HOST.into(),
        owner: owner.into(),
        name: name.into(),
    })
}

struct GitOut {
    code: i32,
    stdout: String,
}

async fn git(cwd: &Path, args: &[&str]) -> AppResult<GitOut> {
    #[cfg(test)]
    let mut cmd = {
        let mut c = Command::new("git");
        c.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        c
    };
    #[cfg(not(test))]
    let mut cmd = crate::env::tool("git").await?;
    cmd.current_dir(cwd)
        .args(GIT_ARGS)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .prepare(Launch::Child)
        .kill_on_drop(true);
    let child = cmd.spawn().map_err(AppError::from)?;
    match tokio::time::timeout(SHORT, child.wait_with_output()).await {
        Err(_) => Err(AppError::new(TIMEOUT, "git이 시한을 넘겼다")
            .with_text("tool.timeout", [("command", "git".to_owned())])),
        Ok(Err(e)) => Err(AppError::from(e)),
        Ok(Ok(o)) => Ok(GitOut {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        }),
    }
}

/// 저장소 맨 위 폴더와 GitHub 레포. git 저장소가 아니거나 GitHub 원격이 없으면 `no-github-remote`다.
/// `expected`(`소유자/레포`)가 있으면 지금 원격이 그것과 같을 때만 돌려준다 — 쓰기가 엉뚱한 저장소의 같은 번호 PR로 가지 않게 한다.
pub async fn find(cwd: &str, expected: Option<&str>) -> AppResult<(String, Repo)> {
    let dir = Path::new(cwd);
    if !dir.is_absolute() {
        return Err(AppError::invalid("절대 경로가 아니다"));
    }
    if !dir.is_dir() {
        return Err(AppError::new(NOT_FOUND, "폴더가 없다").with_text("fs.no-folder", []));
    }
    let top = git(dir, &["rev-parse", "--show-toplevel"]).await?;
    if top.code != 0 {
        return Err(no_remote());
    }
    let top = top.stdout.trim().to_string();
    let names = git(dir, &["remote"]).await?;
    let mut names: Vec<&str> = names
        .stdout
        .lines()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .collect();
    names.sort_by_key(|n| *n != "origin");
    for name in names {
        let url = git(dir, &["remote", "get-url", name]).await?;
        if url.code != 0 {
            continue;
        }
        if let Some(repo) = parse_remote(&url.stdout) {
            if let Some(want) = expected
                && !want.eq_ignore_ascii_case(&repo.full())
            {
                return Err(repo_changed(want, &repo.full()));
            }
            return Ok((top, repo));
        }
    }
    Err(no_remote())
}

/// 로그인한 사용자의 이름. 로그인이 없으면 `not-logged-in`이다.
pub async fn viewer(gh: &Gh) -> AppResult<String> {
    let args = ["api", "--hostname", HOST, "user", "--jq", ".login"];
    let out = gh.run(&args).await?;
    if out.success() {
        let login = out.text().trim().to_string();
        if !login.is_empty() {
            return Ok(login);
        }
        return Err(AppError::new(IO, "로그인한 사용자를 알 수 없다"));
    }
    if out.code == 4 || out.stderr.contains("gh auth login") {
        return Err(not_logged_in());
    }
    Err(out.failure(&args))
}

pub async fn context(gh: &Gh, cwd: &str, expected: Option<&str>) -> AppResult<Context> {
    let (root, repo) = find(cwd, expected).await?;
    let viewer = viewer(gh).await?;
    Ok(Context { repo, viewer, root })
}
