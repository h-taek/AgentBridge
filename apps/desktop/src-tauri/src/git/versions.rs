//! `git_file_versions`: diff 탭이 두 쪽의 내용을 받는 명령(계획 D6.1 → D6.2).
//!
//! - `worktree`: 인덱스 ↔ 작업 파일, `staged`: HEAD ↔ 인덱스, `commit`: 첫 부모 ↔ 커밋.
//! - 경로는 저장소 맨 위 기준 `/` 구분이다. 저장소 밖으로 나가는 경로는 `outside-root`다.
//! - 없는 쪽(새 파일의 옛 쪽, 지운 파일의 새 쪽)은 `null`이다. 이름이 바뀐 파일은 옛 경로의 내용을 `old`에 넣는다.
//! - 응답의 `root`는 저장소 맨 위 절대 경로(`rev-parse --show-toplevel`)다.
//! - 이진(앞 8000바이트에 NUL)이면 `binary: true`, 10MiB를 넘으면 `tooLarge: true`이고 둘 다 `old`·`new`는 `null`이다.

use std::path::{Component, Path};

use serde::Serialize;

use crate::error::{AppError, AppResult, OUTSIDE_ROOT};

use super::history;
use super::repo::Repo;
use super::run;

pub const MAX_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Versions {
    /// 저장소 맨 위 폴더(절대 경로). diff 메모가 워크스페이스 기준 경로를 셈할 때 쓴다.
    pub root: String,
    pub old: Option<String>,
    pub new: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub too_large: bool,
}

enum Side {
    Missing,
    Big,
    Data(Vec<u8>),
}

fn check_path(path: &str) -> AppResult<()> {
    let p = Path::new(path);
    let ok = !path.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)));
    if ok {
        Ok(())
    } else {
        Err(AppError::new(OUTSIDE_ROOT, "저장소 밖 경로다"))
    }
}

/// git 객체(`<스펙>`: `HEAD:경로`, `:0:경로`, `<해시>:경로`) 하나를 읽는다. 없으면 `Missing`.
async fn blob(repo: &Repo, spec: &str) -> AppResult<Side> {
    let size = run::run(&repo.top, &["cat-file", "-s", spec]).await?;
    if !size.success() {
        return Ok(Side::Missing);
    }
    let n: u64 = size.text().trim().parse().unwrap_or(0);
    if n > MAX_BYTES {
        return Ok(Side::Big);
    }
    let out = run::run(&repo.top, &["cat-file", "blob", spec]).await?;
    Ok(if out.success() {
        Side::Data(out.stdout)
    } else {
        Side::Missing
    })
}

/// 작업 트리의 파일 하나를 읽는다. 링크는 가리키는 글을 내용으로 본다(git이 그렇게 저장한다).
fn work_file(repo: &Repo, path: &str) -> AppResult<Side> {
    let full = repo.top.join(path);
    let meta = match std::fs::symlink_metadata(&full) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Side::Missing),
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(&full)?;
        return Ok(Side::Data(
            target.to_string_lossy().into_owned().into_bytes(),
        ));
    }
    if !meta.is_file() {
        return Ok(Side::Missing);
    }
    if meta.len() > MAX_BYTES {
        return Ok(Side::Big);
    }
    Ok(Side::Data(std::fs::read(&full)?))
}

/// 이름 바뀜을 찾는다: `diff-tree`·`diff --cached`의 이름 바뀜 목록에서 새 경로가 `path`인 항목의 옛 경로.
async fn renamed_from(repo: &Repo, args: &[&str], path: &str) -> AppResult<Option<String>> {
    let out = run::run(&repo.top, args).await?;
    if !out.success() {
        return Ok(None);
    }
    Ok(history::parse_name_status(&out.stdout)
        .into_iter()
        .find(|c| c.path == path && c.orig_path.is_some())
        .and_then(|c| c.orig_path))
}

pub async fn file_versions(
    repo: &Repo,
    path: &str,
    source: &str,
    sha: Option<&str>,
) -> AppResult<Versions> {
    check_path(path)?;
    let (old, new) = match source {
        "worktree" => (
            blob(repo, &format!(":0:{path}")).await?,
            work_file(repo, path)?,
        ),
        "staged" => {
            let old_path = renamed_from(
                repo,
                &["diff", "--cached", "-M", "-z", "--name-status"],
                path,
            )
            .await?
            .unwrap_or_else(|| path.to_string());
            check_path(&old_path)?;
            (
                blob(repo, &format!("HEAD:{old_path}")).await?,
                blob(repo, &format!(":0:{path}")).await?,
            )
        }
        "commit" => {
            let sha = sha.ok_or_else(|| AppError::invalid("커밋 해시가 필요하다"))?;
            history::check_rev(sha)?;
            let parent = history::first_parent(repo, sha).await?;
            let old = match parent {
                None => Side::Missing,
                Some(p) => {
                    let old_path = renamed_from(
                        repo,
                        &[
                            "diff-tree",
                            "-r",
                            "-M",
                            "-z",
                            "--no-commit-id",
                            "--name-status",
                            &p,
                            sha,
                        ],
                        path,
                    )
                    .await?
                    .unwrap_or_else(|| path.to_string());
                    check_path(&old_path)?;
                    blob(repo, &format!("{p}:{old_path}")).await?
                }
            };
            (old, blob(repo, &format!("{sha}:{path}")).await?)
        }
        _ => {
            return Err(AppError::invalid(
                "source는 worktree · staged · commit 중 하나다",
            ));
        }
    };
    let mut v = finish(old, new);
    v.root = repo.top.to_string_lossy().into_owned();
    Ok(v)
}

fn finish(old: Side, new: Side) -> Versions {
    if matches!(old, Side::Big) || matches!(new, Side::Big) {
        return Versions {
            too_large: true,
            ..Versions::default()
        };
    }
    let binary = |s: &Side| matches!(s, Side::Data(b) if b.iter().take(8000).any(|x| *x == 0));
    if binary(&old) || binary(&new) {
        return Versions {
            binary: true,
            ..Versions::default()
        };
    }
    let text = |s: Side| match s {
        Side::Data(b) => Some(String::from_utf8_lossy(&b).into_owned()),
        _ => None,
    };
    Versions {
        old: text(old),
        new: text(new),
        ..Versions::default()
    }
}
