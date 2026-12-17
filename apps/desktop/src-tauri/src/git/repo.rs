//! 폴더가 가리키는 git 저장소(작업 트리 맨 위와 git 디렉터리)를 찾는다.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::error::{AppError, AppResult, NOT_FOUND};

use super::run;

#[derive(Debug, Clone)]
pub struct Repo {
    /// 작업 트리 맨 위 폴더. 모든 경로는 이 기준이다.
    pub top: PathBuf,
    /// 이 작업 트리의 git 디렉터리(연결된 worktree면 `<공통>/worktrees/<이름>`).
    pub git_dir: PathBuf,
    /// 공통 git 디렉터리(refs·packed-refs가 있다). 연결된 worktree가 아니면 `git_dir`와 같다.
    pub common_dir: PathBuf,
}

pub fn not_a_repo() -> AppError {
    AppError::invalid("Git 저장소가 아니다").with_data(json!({ "reason": "not-a-repo" }))
}

/// `cwd`가 속한 저장소를 연다. 폴더가 없으면 `not-found`, 저장소가 아니면 `invalid`(`data.reason: 'not-a-repo'`).
pub async fn open(cwd: &str) -> AppResult<Repo> {
    let dir = Path::new(cwd);
    if !dir.is_absolute() {
        return Err(AppError::invalid("절대 경로가 아니다"));
    }
    if !dir.is_dir() {
        return Err(AppError::new(NOT_FOUND, "폴더가 없다"));
    }
    let args = [
        "rev-parse",
        "--path-format=absolute",
        "--show-toplevel",
        "--git-dir",
        "--git-common-dir",
    ];
    let out = run::run(dir, &args).await?;
    if !out.success() {
        return if out.stderr.contains("not a git repository")
            || out
                .stderr
                .contains("this operation must be run in a work tree")
        {
            Err(not_a_repo())
        } else {
            out.ok(&args).map(|_| unreachable!())
        };
    }
    let text = out.text();
    let mut lines = text.lines();
    let (Some(top), Some(git_dir), Some(common)) = (lines.next(), lines.next(), lines.next())
    else {
        return Err(not_a_repo());
    };
    Ok(Repo {
        top: PathBuf::from(top),
        git_dir: PathBuf::from(git_dir),
        common_dir: PathBuf::from(common),
    })
}
