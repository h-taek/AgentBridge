//! 스테이징 · 커밋(다섯 방식) · 브랜치 목록 · 브랜치 옮기기.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::json;

use crate::error::{AppError, AppResult};

use super::repo::Repo;
use super::run;
use super::status;

fn check_paths(paths: &[String]) -> AppResult<()> {
    for p in paths {
        let ok = !p.is_empty()
            && Path::new(p)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !ok {
            return Err(AppError::new(
                crate::error::OUTSIDE_ROOT,
                "저장소 밖 경로다",
            ));
        }
    }
    Ok(())
}

/// 경로 목록을 표준 입력으로 넘긴다(NUL로 구분). 인자로 넘기면 변경이 많을 때 운영체제 인자 길이 제한에 걸린다.
fn nul_joined(list: &[String]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for p in list {
        bytes.extend_from_slice(p.as_bytes());
        bytes.push(0);
    }
    bytes
}

async fn add_paths(repo: &Repo, list: &[String]) -> AppResult<()> {
    if list.is_empty() {
        return Ok(());
    }
    check_paths(list)?;
    let args = ["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"];
    run::run_with(&repo.top, &args, Some(&nul_joined(list)), run::COMMIT)
        .await?
        .ok(&args)?;
    Ok(())
}

async fn reset_paths(repo: &Repo, list: &[String]) -> AppResult<()> {
    if list.is_empty() {
        return Ok(());
    }
    check_paths(list)?;
    let args = [
        "reset",
        "-q",
        "--pathspec-from-file=-",
        "--pathspec-file-nul",
    ];
    run::run_with(&repo.top, &args, Some(&nul_joined(list)), run::COMMIT)
        .await?
        .ok(&args)?;
    Ok(())
}

/// 스테이징. `paths`가 없으면 패널 '변경' 묶음에 보이는 파일 전부다. 충돌 파일은 건드리지 않는다 —
/// 충돌 해결은 사용자가 파일을 고친 뒤 그 줄에서 직접 스테이징한다(`add -A`로 한꺼번에 하면 해결한 것으로 표시된다).
pub async fn stage(repo: &Repo, paths: Option<&[String]>) -> AppResult<()> {
    match paths {
        None => {
            let shown: Vec<String> = status::read(repo)
                .await?
                .changes
                .into_iter()
                .filter(|c| c.status != "!")
                .map(|c| c.path)
                .collect();
            add_paths(repo, &shown).await
        }
        Some(list) => add_paths(repo, list).await,
    }
}

/// 스테이징 취소. `paths`가 없으면 패널 '스테이징된 변경' 묶음에 보이는 경로만(이름 바뀐 파일은 옛 경로도) 되돌린다 —
/// 인덱스 전체를 되돌리는 `reset`은 병합 충돌 파일의 인덱스 단계와 병합 상태까지 지운다. 아직 커밋이 없어도 된다.
pub async fn unstage(repo: &Repo, paths: Option<&[String]>) -> AppResult<()> {
    match paths {
        None => {
            let mut shown = Vec::new();
            for c in status::read(repo).await?.staged {
                shown.extend(c.orig_path);
                shown.push(c.path);
            }
            reset_paths(repo, &shown).await
        }
        Some(list) => reset_paths(repo, list).await,
    }
}

fn step_error(e: AppError, step: &str, committed: bool) -> AppError {
    let mut data = e.data.clone().unwrap_or_else(|| json!({}));
    data["step"] = json!(step);
    data["committed"] = json!(committed);
    e.with_data(data)
}

/// 커밋 방식. 이름은 VS Code 소스 제어와 같다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Commit,
    CommitPush,
    CommitSync,
    Amend,
    AmendPush,
}

impl Mode {
    pub fn parse(s: &str) -> AppResult<Mode> {
        Ok(match s {
            "commit" => Mode::Commit,
            "commit-push" => Mode::CommitPush,
            "commit-sync" => Mode::CommitSync,
            "amend" => Mode::Amend,
            "amend-push" => Mode::AmendPush,
            _ => return Err(AppError::invalid("커밋 방식을 모른다")),
        })
    }
    fn amend(self) -> bool {
        matches!(self, Mode::Amend | Mode::AmendPush)
    }
}

async fn has_upstream(repo: &Repo) -> AppResult<bool> {
    Ok(run::run(
        &repo.top,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .await?
    .success())
}

/// 푸시. 상류가 없으면 `origin`(없으면 첫 원격)에 같은 이름으로 올리고 상류로 삼는다.
pub async fn push(repo: &Repo) -> AppResult<()> {
    if has_upstream(repo).await? {
        run::run_with(&repo.top, &["push"], None, run::NETWORK)
            .await?
            .ok(&["push"])?;
        return Ok(());
    }
    let branch = run::run(&repo.top, &["symbolic-ref", "-q", "--short", "HEAD"]).await?;
    if !branch.success() {
        return Err(AppError::invalid("분리된 HEAD는 푸시할 수 없다")
            .with_text("git.detached", [])
            .with_data(json!({ "reason": "detached" })));
    }
    let remotes = run::run_ok(&repo.top, &["remote"]).await?.text();
    let names: Vec<&str> = remotes.lines().collect();
    let remote = if names.contains(&"origin") {
        "origin"
    } else {
        names.first().copied().unwrap_or("")
    };
    if remote.is_empty() {
        return Err(AppError::invalid("원격이 없다")
            .with_text("git.no-remote", [])
            .with_data(json!({ "reason": "no-remote" })));
    }
    let args = ["push", "-u", remote, "HEAD"];
    run::run_with(&repo.top, &args, None, run::NETWORK)
        .await?
        .ok(&args)?;
    Ok(())
}

/// 끌어오기(`pull`). 설정은 사용자의 git 설정을 따른다.
async fn pull(repo: &Repo) -> AppResult<()> {
    let args = ["pull", "--no-edit"];
    run::run_with(&repo.top, &args, None, run::NETWORK)
        .await?
        .ok(&args)?;
    Ok(())
}

/// 커밋. 스테이징된 변경이 없으면 `invalid`(`data.reason: 'nothing-staged'`). `amend`에서 글이 비면 직전 글을 쓴다.
/// 반환: 새 커밋 해시. 커밋 뒤 단계(푸시·끌어오기)가 실패하면 오류 `data`에 `step`과 `committed: true`가 붙는다.
pub async fn commit(repo: &Repo, message: &str, mode: Mode) -> AppResult<String> {
    let staged = run::run(&repo.top, &["diff", "--cached", "--quiet"]).await?;
    if staged.code == 0 {
        return Err(AppError::invalid("스테이징된 변경이 없다")
            .with_text("git.nothing-staged", [])
            .with_data(json!({ "reason": "nothing-staged" })));
    }
    let empty = message.trim().is_empty();
    if empty && !mode.amend() {
        return Err(AppError::invalid("커밋 메시지가 비었다")
            .with_text("git.empty-message", [])
            .with_data(json!({ "reason": "empty-message" })));
    }
    let mut args: Vec<&str> = vec!["commit"];
    if mode.amend() {
        args.push("--amend");
    }
    let stdin = if empty {
        args.push("--no-edit");
        None
    } else {
        args.extend(["-F", "-"]);
        Some(message.as_bytes())
    };
    run::run_with(&repo.top, &args, stdin, run::COMMIT)
        .await
        .and_then(|o| o.ok(&args))
        .map_err(|e| step_error(e, "commit", false))?;
    let sha = run::run_ok(&repo.top, &["rev-parse", "HEAD"])
        .await?
        .text()
        .trim()
        .to_string();
    match mode {
        Mode::CommitPush | Mode::AmendPush => {
            push(repo).await.map_err(|e| step_error(e, "push", true))?
        }
        Mode::CommitSync => {
            if has_upstream(repo).await? {
                pull(repo).await.map_err(|e| step_error(e, "pull", true))?;
            }
            push(repo).await.map_err(|e| step_error(e, "push", true))?;
        }
        Mode::Commit | Mode::Amend => {}
    }
    Ok(sha)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalBranch {
    pub name: String,
    pub sha: String,
    pub upstream: Option<String>,
    /// 다른 worktree에 체크아웃돼 있으면 그 폴더(이 작업 트리 자신은 뺀다).
    pub worktree: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RemoteBranch {
    pub name: String,
    pub sha: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Branches {
    pub current: Option<String>,
    pub local: Vec<LocalBranch>,
    pub remote: Vec<RemoteBranch>,
}

/// `worktree list --porcelain` → (브랜치 이름, 폴더).
pub fn parse_worktrees(text: &str) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut path: Option<PathBuf> = None;
    for line in text.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            path = Some(PathBuf::from(p));
        } else if let Some(b) = line.strip_prefix("branch refs/heads/")
            && let Some(p) = &path
        {
            out.push((b.to_string(), p.clone()));
        }
    }
    out
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

pub async fn branches(repo: &Repo) -> AppResult<Branches> {
    let fmt = "--format=%(refname)\x1f%(refname:short)\x1f%(objectname:short)\x1f%(upstream:short)\x1f%(HEAD)";
    let refs = run::run_ok(
        &repo.top,
        &["for-each-ref", fmt, "refs/heads", "refs/remotes"],
    )
    .await?
    .text();
    let trees = run::run(&repo.top, &["worktree", "list", "--porcelain"]).await?;
    let trees = parse_worktrees(&trees.text());
    let (mut local, mut remote, mut current) = (Vec::new(), Vec::new(), None);
    for line in refs.lines() {
        let f: Vec<&str> = line.split('\x1f').collect();
        let [full, short, sha, up, head] = f[..] else {
            continue;
        };
        if full.starts_with("refs/heads/") {
            if head == "*" {
                current = Some(short.to_string());
            }
            let worktree = trees
                .iter()
                .find(|(b, p)| b == short && !same_dir(p, &repo.top))
                .map(|(_, p)| p.to_string_lossy().into_owned());
            local.push(LocalBranch {
                name: short.to_string(),
                sha: sha.to_string(),
                upstream: (!up.is_empty()).then(|| up.to_string()),
                worktree,
            });
        } else if full.starts_with("refs/remotes/") && !full.ends_with("/HEAD") {
            remote.push(RemoteBranch {
                name: short.to_string(),
                sha: sha.to_string(),
            });
        }
    }
    Ok(Branches {
        current,
        local,
        remote,
    })
}

/// 브랜치를 옮기거나 새로 만든다. `kind`: `local` · `remote`(`origin/foo`: 그것을 따르는 지역 브랜치가 있으면 그리로, 같은 이름의 다른 지역 브랜치가 있으면 분리된 HEAD로, 없으면 새 지역 브랜치로) · `new`.
pub async fn switch(repo: &Repo, kind: &str, name: &str) -> AppResult<()> {
    if name.is_empty() || name.starts_with('-') {
        return Err(AppError::invalid("브랜치 이름이 잘못됐다")
            .with_text("git.bad-branch", [])
            .with_data(json!({ "reason": "bad-name" })));
    }
    match kind {
        "local" => {
            run::run_ok(&repo.top, &["switch", name]).await?;
        }
        "remote" => {
            let local = name.split_once('/').map_or(name, |(_, rest)| rest);
            let have = run::run(
                &repo.top,
                &["show-ref", "--verify", "-q", &format!("refs/heads/{local}")],
            )
            .await?;
            if have.success() {
                // 같은 이름의 지역 브랜치는 그것이 고른 원격 브랜치를 따를 때만 쓴다. 아니면 사용자의 다른 브랜치를
                // 건드리지 않고 고른 원격 브랜치에서 분리된 HEAD로 간다(VS Code와 같다).
                let up = run::run_ok(
                    &repo.top,
                    &[
                        "for-each-ref",
                        "--format=%(upstream:short)",
                        &format!("refs/heads/{local}"),
                    ],
                )
                .await?;
                if up.text().trim() == name {
                    run::run_ok(&repo.top, &["switch", local]).await?;
                } else {
                    run::run_ok(&repo.top, &["switch", "--detach", name]).await?;
                }
            } else {
                run::run_ok(&repo.top, &["switch", "--track", name]).await?;
            }
        }
        "new" => {
            let ok = run::run(&repo.top, &["check-ref-format", "--branch", name]).await?;
            if !ok.success() {
                return Err(AppError::invalid("브랜치 이름이 잘못됐다")
                    .with_text("git.bad-branch", [])
                    .with_data(json!({ "reason": "bad-name" })));
            }
            run::run_ok(&repo.top, &["switch", "-c", name]).await?;
        }
        _ => return Err(AppError::invalid("kind는 local · remote · new 중 하나다")),
    }
    Ok(())
}

/// 인덱스에 있는 경로 전부(저장소 맨 위 기준). 작업 트리 감시가 추적 중인 파일을 무시 패턴에서 건져 내는 데 쓴다.
pub async fn tracked_paths(repo: &Repo) -> std::collections::HashSet<String> {
    match run::run(&repo.top, &["ls-files", "-z"]).await {
        Ok(out) if out.success() => String::from_utf8_lossy(&out.stdout)
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Default::default(),
    }
}
