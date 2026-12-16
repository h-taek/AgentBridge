//! 파일 이름 찾기(spec/02 6.4절 •2.3). 워크스페이스의 작업 공간 뿌리 전부를 걷고, `.gitignore`가 빼는 파일과 VS Code 기본
//! `files.exclude`는 찾지 않는다. 점으로 시작하는 파일은 찾는다(VS Code 빠른 열기와 같음). 링크는 따라가지 않는다
//! (뿌리 밖을 걷지 않게).
//!
//! 맞추기는 대소문자를 가리지 않는다. 검색어에 `/`가 있으면 뿌리 폴더 이름부터 적은 경로에, 없으면 파일 이름에 맞춘다.
//! 순서: 이름이 같음 → 앞이 같음 → 안에 들어 있음 → 글자 순서만 맞음. 같은 등급은 짧은 경로가 먼저다.

use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use serde::Serialize;

use super::access::{Root, is_excluded_name};

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub path: PathBuf,
    /// 찾은 뿌리(화면이 알린 경로).
    pub root: PathBuf,
    /// 뿌리 폴더 이름부터 적은 경로(`01_AgentBridge/apps/x.ts`).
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

pub fn find(roots: &[Root], query: &str, limit: usize) -> Vec<Found> {
    let query = query.trim().to_lowercase();
    if query.is_empty() || limit == 0 {
        return Vec::new();
    }
    let by_path = query.contains('/');
    let mut hits: Vec<(u8, Found)> = Vec::new();
    for root in roots {
        let base = root_name(&root.given);
        let walk = WalkBuilder::new(&root.given)
            .hidden(false)
            .follow_links(false)
            // git 레포가 아니어도 .gitignore를 따른다.
            .require_git(false)
            .filter_entry(|e| !is_excluded_name(e.file_name()))
            .build();
        for entry in walk.flatten() {
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let Ok(rest) = entry.path().strip_prefix(&root.given) else {
                continue;
            };
            let relative = format!("{base}/{}", rest.to_string_lossy());
            let target = if by_path {
                relative.to_lowercase()
            } else {
                entry.file_name().to_string_lossy().to_lowercase()
            };
            if let Some(r) = rank(&target, &query) {
                hits.push((
                    r,
                    Found {
                        path: entry.path().to_path_buf(),
                        root: root.given.clone(),
                        relative,
                    },
                ));
            }
        }
    }
    hits.sort_by(|a, b| {
        (a.0, a.1.relative.len(), &a.1.relative).cmp(&(b.0, b.1.relative.len(), &b.1.relative))
    });
    hits.into_iter().take(limit).map(|(_, f)| f).collect()
}
