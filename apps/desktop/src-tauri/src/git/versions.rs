//! `git_file_versions`: diff 탭이 두 쪽의 내용을 받는 명령(계획 D6.1 → D6.2).
//!
//! - `worktree`: 인덱스 ↔ 작업 파일, `staged`: HEAD ↔ 인덱스, `commit`: 첫 부모 ↔ 커밋.
//! - 경로는 저장소 맨 위 기준 `/` 구분이다. 저장소 밖으로 나가는 경로는 `outside-root`다.
//! - 없는 쪽(새 파일의 옛 쪽, 지운 파일의 새 쪽)은 `null`이다. 이름이 바뀐 파일은 옛 경로의 내용을 `old`에 넣는다.
//! - 응답의 `root`는 저장소 맨 위 절대 경로(`rev-parse --show-toplevel`)다.
//! - 서브모듈(gitlink)은 `git diff`처럼 `Subproject commit <해시>` 한 줄이고, 작업 트리 쪽이 더러우면 `-dirty`가 붙는다.
//! - 작업 파일은 실제 경로(중간 링크 포함)가 저장소 안일 때만 읽는다. 파일 자체가 링크면 가리키는 글이 내용이다.
//! - 이진(앞 8000바이트에 NUL)이면 `binary`, 한쪽이 큰 파일 확인 기준(500MiB)을 넘으면 `too_large`다(`force`면 크기를 보지 않는다).
//!   그 밖에는 크기로 거절하지 않는다. 큰 내용은 메모리가 아니라 임시 파일에 꺼내고 줄 비교는 `compare`가 한다.

use std::path::{Component, Path, PathBuf};

use crate::compare::{Content, IN_MEMORY, Versions, is_binary};
use crate::error::{AppError, AppResult, OUTSIDE_ROOT};
use crate::fs::MAX_READ_BYTES as MAX_BYTES;

use super::history;
use super::repo::Repo;
use super::run;
use crate::platform::git::blob as blob_args;

/// 한쪽이 있는 곳. 내용은 아직 읽지 않았다.
enum Side {
    Missing,
    /// 서브모듈 줄 · 링크가 가리키는 글.
    Text(Vec<u8>),
    /// git 객체.
    Blob {
        sha: String,
        /// 저장소 안 경로.
        path: String,
        size: u64,
    },
    /// 작업 트리의 파일.
    File {
        path: PathBuf,
        meta: std::fs::Metadata,
    },
}

impl Side {
    fn size(&self) -> u64 {
        match self {
            Side::Missing => 0,
            Side::Text(b) => b.len() as u64,
            Side::Blob { size, .. } => *size,
            Side::File { meta, .. } => meta.len(),
        }
    }

    /// 같으면 내용도 같은 글.
    fn stamp(&self) -> String {
        match self {
            Side::Missing => "-".into(),
            Side::Text(b) => String::from_utf8_lossy(b).into_owned(),
            Side::Blob { sha, .. } => sha.clone(),
            Side::File { path, meta } => {
                let now = ergane_platform::fs::stat(path).ok();
                format!("{:x}.{:?}.{now:?}", meta.len(), meta.modified().ok())
            }
        }
    }

    /// 이진 파일인지 볼 앞부분. 큰 객체도 앞만 읽고 그만둔다.
    async fn head(&self, repo: &Repo) -> AppResult<Vec<u8>> {
        Ok(match self {
            Side::Missing => Vec::new(),
            Side::Text(b) => b.clone(),
            Side::Blob { sha, path, .. } => {
                run::blob_head(&repo.top, &blob_args(sha, path), 8000).await?
            }
            Side::File { path, .. } => {
                use std::io::Read;
                let mut head = Vec::new();
                std::fs::File::open(path)?
                    .take(8000)
                    .read_to_end(&mut head)?;
                head
            }
        })
    }

    async fn content(self, repo: &Repo) -> AppResult<Option<Content>> {
        Ok(Some(match self {
            Side::Missing => return Ok(None),
            Side::Text(b) => Content::Memory(b),
            Side::Blob { sha, path, size } if size <= IN_MEMORY => {
                let args = blob_args(&sha, &path);
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                Content::Memory(run::run_ok(&repo.top, &args).await?.stdout)
            }
            Side::Blob { sha, path, size } => {
                let args = blob_args(&sha, &path);
                let (to, file) = Content::temp()?;
                let done = run::blob_to(&repo.top, &args, file, size).await;
                Content::spooled(&to, done)?
            }
            Side::File { path, meta } => {
                tauri::async_runtime::spawn_blocking(move || Content::of_file(&path, meta.len()))
                    .await
                    .map_err(|e| AppError::external(crate::error::IO, e.to_string()))??
            }
        }))
    }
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
    Side::Text(
        format!(
            "Subproject commit {sha}{}\n",
            if dirty { "-dirty" } else { "" }
        )
        .into_bytes(),
    )
}

/// 인덱스나 트리에서 찾은 항목: 모드(`160000` 서브모듈 · `120000` 링크 · `040000` 폴더 · 그 밖은 파일)와 객체 해시.
struct Entry {
    mode: String,
    sha: String,
}

/// 인덱스(`rev`가 없을 때, 충돌 중이 아닌 0단계)나 `rev` 트리의 `path` 항목. 없으면 `None`.
/// 서브모듈은 객체가 상위 저장소에 있든 없든 모드로 알아본다.
async fn entry(repo: &Repo, rev: Option<&str>, path: &str) -> AppResult<Option<Entry>> {
    let out = match rev {
        None => run::run(&repo.top, &["ls-files", "-s", "-z", "--", path]).await?,
        Some(r) => run::run(&repo.top, &["ls-tree", "-z", r, "--", path]).await?,
    };
    if !out.success() {
        return Ok(None);
    }
    for rec in String::from_utf8_lossy(&out.stdout).split('\0') {
        // ls-files -s: `<모드> <해시> <단계>\t<경로>`, ls-tree: `<모드> <종류> <해시>\t<경로>`
        let Some((meta, name)) = rec.split_once('\t') else {
            continue;
        };
        if name != path {
            continue;
        }
        let f: Vec<&str> = meta.split(' ').collect();
        let [mode, second, third] = f[..] else {
            continue;
        };
        if rev.is_none() {
            if third == "0" {
                return Ok(Some(Entry {
                    mode: mode.into(),
                    sha: second.into(),
                }));
            }
        } else {
            return Ok(Some(Entry {
                mode: mode.into(),
                sha: third.into(),
            }));
        }
    }
    Ok(None)
}

/// git 객체 한쪽을 읽는다: 인덱스(`rev` 없음)나 `rev` 트리의 `path`. 없으면 `Missing`, 서브모듈이면 `Subproject commit` 줄.
async fn blob(repo: &Repo, rev: Option<&str>, path: &str) -> AppResult<Side> {
    let Some(e) = entry(repo, rev, path).await? else {
        return Ok(Side::Missing);
    };
    match e.mode.as_str() {
        "160000" => return Ok(subproject(&e.sha, false)),
        "040000" => return Ok(Side::Missing),
        _ => {}
    }
    let size = run::run(&repo.top, &["cat-file", "-s", &e.sha]).await?;
    if !size.success() {
        return Ok(Side::Missing);
    }
    Ok(Side::Blob {
        size: size.text().trim().parse().unwrap_or(0),
        sha: e.sha,
        path: path.into(),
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
        return Ok(Side::Text(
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
        return Ok(match entry(repo, None, path).await? {
            Some(e) if e.mode == "160000" => subproject(&e.sha, false),
            _ => Side::Missing,
        });
    }
    if !meta.is_file() {
        return Ok(Side::Missing);
    }
    Ok(Side::File { path: real, meta })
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
    force: bool,
    known: Option<&str>,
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
    let mut v = Versions {
        root: repo.top.to_string_lossy().into_owned(),
        stamp: format!("{}|{}", old.stamp(), new.stamp()),
        ..Versions::default()
    };
    if known == Some(v.stamp.as_str()) {
        v.unchanged = true;
    } else if is_binary(&old.head(repo).await?) || is_binary(&new.head(repo).await?) {
        v.binary = true;
    } else if old.size().max(new.size()) > MAX_BYTES && !force {
        v.too_large = true;
    } else {
        v.old = old.content(repo).await?;
        v.new = new.content(repo).await?;
    }
    Ok(v)
}
