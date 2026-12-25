//! 파일 이름 찾기(spec/02 6.4절 •2.3). 워크스페이스의 작업 공간 뿌리 전부를 걷고, `.gitignore`가 빼는 파일과 VS Code 기본
//! `files.exclude`는 찾지 않는다. 점으로 시작하는 파일은 찾는다(VS Code 빠른 열기와 같음). 링크는 따라가지 않는다
//! (뿌리 밖을 걷지 않게). 뿌리도 등록 때 푼 실제 경로에서 걷고 화면이 아는 경로로 옮겨 돌려준다(뿌리 링크가 그 뒤 바뀌어도).
//!
//! 뿌리 위 폴더의 `.gitignore`는 Git 저장소 안에서만 저장소 맨 위까지 따른다. Git 밖 폴더는 그 폴더 안의 `.gitignore`만 본다.
//! 걷는 동안 상위 `limit`개만 쥐고, 새 찾기가 오면(`cancelled`) 멈춘다.
//!
//! 맞추기는 대소문자를 가리지 않는다. 검색어에 `/`가 있으면 뿌리 폴더 이름부터 적은 경로에, 없으면 파일 이름에 맞춘다.
//! 순서: 이름이 같음 → 앞이 같음 → 안에 들어 있음 → 글자 순서만 맞음. 같은 등급은 짧은 경로가 먼저다.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use serde::Serialize;
use serde_json::json;

use super::access::{Root, is_excluded_name};
use crate::error::{AppError, AppResult, UNAVAILABLE};

/// 이만큼 걸을 때마다 새 찾기가 왔는지 본다.
const CANCEL_EVERY: usize = 256;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub path: PathBuf,
    /// 찾은 뿌리(화면이 알린 경로).
    pub root: PathBuf,
    /// 뿌리 폴더 이름부터 적은 경로(`01_Ergane/apps/x.ts`).
    pub relative: String,
}

fn subsequence(hay: &str, needle: &str) -> bool {
    let mut it = hay.chars();
    needle.chars().all(|c| it.any(|h| h == c))
}

/// 낮을수록 앞. 맞지 않으면 `None`.
fn rank(target: &str, query: &str) -> Option<u8> {
    if target == query {
        Some(0)
    } else if target.starts_with(query) {
        Some(1)
    } else if target.contains(query) {
        Some(2)
    } else if subsequence(target, query) {
        Some(3)
    } else {
        None
    }
}

fn root_name(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string())
}

/// 찾은 것 하나와 순서 열쇠(등급, 경로 길이, 경로). 작을수록 앞이다.
struct Hit {
    rank: u8,
    found: Found,
}

impl Hit {
    fn key(&self) -> (u8, usize, &str) {
        (self.rank, self.found.relative.len(), &self.found.relative)
    }
}

impl PartialEq for Hit {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}
impl Eq for Hit {}
impl PartialOrd for Hit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Hit {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

fn in_git_repo(dir: &Path) -> bool {
    dir.ancestors().any(|a| a.join(".git").exists())
}

fn superseded() -> AppError {
    AppError::new(UNAVAILABLE, "새 찾기가 와서 멈췄다").with_data(json!({ "reason": "superseded" }))
}

pub fn find(
    roots: &[Root],
    files: &[PathBuf],
    query: &str,
    limit: usize,
    cancelled: &dyn Fn() -> bool,
) -> AppResult<Vec<Found>> {
    let query = query.trim().to_lowercase();
    if query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let by_path = query.contains('/');
    // 가장 나쁜 것이 맨 위인 더미. limit개를 넘으면 맨 위를 버린다.
    let mut best: BinaryHeap<Hit> = BinaryHeap::new();
    // 같은 실제 파일은 한 번만 낸다: 실제 경로가 같은 뿌리는 앞의 것만 걷고, 뿌리 안에 다른 뿌리가 있으면 그 폴더는 안쪽
    // 뿌리에서만 걷는다(가장 안쪽 뿌리 기준 경로로 나온다).
    let mut reals: Vec<&Path> = Vec::new();
    let roots: Vec<&Root> = roots
        .iter()
        .filter(|r| {
            let new = !reals.contains(&r.real.as_path());
            reals.push(&r.real);
            new
        })
        .collect();
    for root in &roots {
        let base = root_name(&root.given);
        // 이 뿌리를 품은 위 뿌리 기준의 경로 머리글. 안쪽 뿌리의 파일은 위 뿌리 기준으로 적은 경로(`outer/sub/x.rs`)로도 찾는다.
        let outer_bases: Vec<String> = roots
            .iter()
            .filter(|o| o.real != root.real && root.real.starts_with(&o.real))
            .map(|o| {
                let between = root.real.strip_prefix(&o.real).unwrap_or(Path::new(""));
                format!("{}/{}", root_name(&o.given), between.to_string_lossy())
            })
            .collect();
        let inner: Vec<PathBuf> = roots
            .iter()
            .filter(|o| o.real != root.real && o.real.starts_with(&root.real))
            .map(|o| o.real.clone())
            .collect();
        // Git 안이면 저장소 표시(.git)를 보며 위 폴더의 .gitignore를 저장소 맨 위까지만 따른다(ignore 크레이트는
        // `require_git`이 꺼져 있으면 저장소 표시를 보지 않아 경계 없이 끝까지 올라간다). Git 밖이면 위 폴더는 보지 않고
        // 뿌리 안의 .gitignore만 따른다.
        let in_git = in_git_repo(&root.real);
        let walk = WalkBuilder::new(&root.real)
            .hidden(false)
            .follow_links(false)
            .require_git(in_git)
            .parents(in_git)
            .filter_entry(move |e| {
                !is_excluded_name(e.file_name()) && !inner.iter().any(|i| i == e.path())
            })
            .build();
        for (i, entry) in walk.flatten().enumerate() {
            if i % CANCEL_EVERY == 0 && cancelled() {
                return Err(superseded());
            }
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let Ok(rest) = entry.path().strip_prefix(&root.real) else {
                continue;
            };
            let relative = format!("{base}/{}", rest.to_string_lossy());
            let rank = if by_path {
                std::iter::once(relative.clone())
                    .chain(
                        outer_bases
                            .iter()
                            .map(|b| format!("{b}/{}", rest.to_string_lossy())),
                    )
                    .filter_map(|p| rank(&p.to_lowercase(), &query))
                    .min()
            } else {
                rank(&entry.file_name().to_string_lossy().to_lowercase(), &query)
            };
            let Some(rank) = rank else {
                continue;
            };
            best.push(Hit {
                rank,
                found: Found {
                    path: root.given.join(rest),
                    root: root.given.clone(),
                    relative,
                },
            });
            if best.len() > limit {
                best.pop();
            }
        }
    }
    // 뿌리 밖에서 섹션에 넣은 파일. 뿌리는 그것이 든 폴더로 적는다.
    for path in files {
        let (Some(dir), Some(name), Ok(real)) =
            (path.parent(), path.file_name(), std::fs::canonicalize(path))
        else {
            continue;
        };
        if !real.is_file() || roots.iter().any(|r| real.starts_with(&r.real)) {
            continue;
        }
        let relative = format!("{}/{}", root_name(dir), name.to_string_lossy());
        let target = if by_path {
            relative.to_lowercase()
        } else {
            name.to_string_lossy().to_lowercase()
        };
        if let Some(rank) = rank(&target, &query) {
            best.push(Hit {
                rank,
                found: Found {
                    path: path.clone(),
                    root: dir.to_path_buf(),
                    relative,
                },
            });
            if best.len() > limit {
                best.pop();
            }
        }
    }
    Ok(best
        .into_sorted_vec()
        .into_iter()
        .map(|h| h.found)
        .collect())
}
