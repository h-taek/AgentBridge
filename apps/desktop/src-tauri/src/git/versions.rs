//! `git_file_versions`: diff 탭이 두 쪽의 내용을 받는 명령(계획 D6.1 → D6.2).
//!
//! - `worktree`: 인덱스 ↔ 작업 파일, `staged`: HEAD ↔ 인덱스, `commit`: 첫 부모 ↔ 커밋.
//! - 경로는 저장소 맨 위 기준 `/` 구분이다. 저장소 밖으로 나가는 경로는 `outside-root`다.
//! - 없는 쪽(새 파일의 옛 쪽, 지운 파일의 새 쪽)은 `null`이다. 이름이 바뀐 파일은 옛 경로의 내용을 `old`에 넣는다.
//! - 응답의 `root`는 저장소 맨 위 절대 경로(`rev-parse --show-toplevel`)다.
//! - 서브모듈(gitlink)은 `git diff`처럼 `Subproject commit <해시>` 한 줄이고, 작업 트리 쪽이 더러우면 `-dirty`가 붙는다.
//! - 작업 파일은 실제 경로(중간 링크 포함)가 저장소 안일 때만 읽는다. 파일 자체가 링크면 가리키는 글이 내용이다.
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

/// 서브모듈(gitlink)의 한 줄 내용. `git diff`가 보이는 것과 같다.
fn subproject(sha: &str, dirty: bool) -> Side {
    Side::Data(
        format!(
            "Subproject commit {sha}{}\n",
            if dirty { "-dirty" } else { "" }
        )
        .into_bytes(),
    )
}

/// 인덱스(`rev`가 없을 때)나 `rev` 트리의 `path`가 서브모듈이면 그 커밋 해시.
async fn gitlink_sha(repo: &Repo, rev: Option<&str>, path: &str) -> AppResult<Option<String>> {
    let out = match rev {
        None => run::run(&repo.top, &["ls-files", "-s", "--", path]).await?,
        Some(r) => run::run(&repo.top, &["ls-tree", r, "--", path]).await?,
    };
    if !out.success() {
        return Ok(None);
    }
    // ls-files -s: `160000 <sha> 0\t<path>`, ls-tree: `160000 commit <sha>\t<path>`
    let text = out.text();
    let Some(line) = text.lines().next() else {
        return Ok(None);
    };
    let mut f = line.split(['\t', ' ']);
    if f.next() != Some("160000") {
        return Ok(None);
    }
    let sha = if rev.is_none() { f.next() } else { f.nth(1) };
    Ok(sha.map(str::to_string))
}

/// git 객체 한쪽을 읽는다: 인덱스(`rev` 없음)나 `rev` 트리의 `path`. 없으면 `Missing`, 서브모듈이면 `Subproject commit` 줄.
async fn blob(repo: &Repo, rev: Option<&str>, path: &str) -> AppResult<Side> {
    let spec = match rev {
        None => format!(":0:{path}"),
        Some(r) => format!("{r}:{path}"),
    };
    let size = run::run(&repo.top, &["cat-file", "-s", &spec]).await?;
    if !size.success() {
        return Ok(match gitlink_sha(repo, rev, path).await? {
            Some(sha) => subproject(&sha, false),
            None => Side::Missing,
        });
    }
    let n: u64 = size.text().trim().parse().unwrap_or(0);
    if n > MAX_BYTES {
        return Ok(Side::Big);
    }
    let out = run::run(&repo.top, &["cat-file", "blob", &spec]).await?;
    Ok(if out.success() {
        Side::Data(out.stdout)
    } else {
        Side::Missing
    })
}

/// 작업 트리의 파일 하나를 읽는다. 링크는 가리키는 글을 내용으로 본다(git이 그렇게 저장한다). 경로의 중간 폴더가 링크라
/// 실제 위치가 저장소 밖이면 `outside-root`다. 서브모듈 폴더는 `Subproject commit` 줄(고친 것이 있으면 `-dirty`)이다.
async fn work_file(repo: &Repo, path: &str) -> AppResult<Side> {
    let full = repo.top.join(path);
    let (Some(parent), Some(name)) = (full.parent(), full.file_name()) else {
        return Ok(Side::Missing);
    };
    let real_parent = match parent.canonicalize() {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Side::Missing),
        Err(e) => return Err(e.into()),
    };
    if !real_parent.starts_with(repo.top.canonicalize()?) {
        return Err(AppError::new(OUTSIDE_ROOT, "저장소 밖 경로다"));
    }
    let real = real_parent.join(name);
    let meta = match std::fs::symlink_metadata(&real) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Side::Missing),
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(&real)?;
        return Ok(Side::Data(
            target.to_string_lossy().into_owned().into_bytes(),
        ));
    }
    if meta.is_dir() {
        if real.join(".git").exists() {
            let head = run::run(&real, &["rev-parse", "HEAD"]).await?;
            if head.success() {
                let dirty = run::run(&real, &["status", "--porcelain"]).await?;
                return Ok(subproject(
                    head.text().trim(),
                    dirty.success() && !dirty.stdout.is_empty(),
                ));
            }
        }
        // 아직 받지 않은 서브모듈 폴더는 인덱스가 가리키는 커밋 그대로다(바뀐 곳 없음).
        return Ok(match gitlink_sha(repo, None, path).await? {
            Some(sha) => subproject(&sha, false),
            None => Side::Missing,
        });
    }
    if !meta.is_file() {
        return Ok(Side::Missing);
    }
    if meta.len() > MAX_BYTES {
        return Ok(Side::Big);
    }
    Ok(Side::Data(std::fs::read(&real)?))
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
        "worktree" => (blob(repo, None, path).await?, work_file(repo, path).await?),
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
                blob(repo, Some("HEAD"), &old_path).await?,
                blob(repo, None, path).await?,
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
                    blob(repo, Some(&p), &old_path).await?
                }
            };
            (old, blob(repo, Some(sha), path).await?)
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
