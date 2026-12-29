//! 브랜치와 상태 읽기. `status --porcelain=v2 -z --branch`를 파싱해 '스테이징된 변경'과 '변경' 두 묶음으로 나눈다.
//! `--ignored=matching`으로 무시 패턴에 걸린 경로도 받는다(파일 트리가 흐리게 그린다). 무시된 폴더는 `dir/` 하나로 오고 안은 나열되지
//! 않는다(`traditional`은 무시된 폴더 안을 전부 나열해 이 저장소에서 31만 줄·2.5초였다).
//! 줄 수(+/−)는 `diff --numstat`으로 붙인다. 경로는 모두 저장소 맨 위 기준이다.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use crate::error::AppResult;

use super::repo::Repo;
use super::run;

/// 변경 줄 하나. `status`: `M` 고침 · `A` 새로 더함 · `D` 지움 · `R` 이름 바꿈 · `C` 복사 · `T` 종류 바뀜 ·
/// `U` 추적하지 않는 새 파일 · `!` 충돌.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orig_path: Option<String>,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Branch {
    /// 브랜치 이름. 분리된 HEAD면 없다.
    pub head: Option<String>,
    /// 지금 커밋. 아직 커밋이 없으면 없다.
    pub oid: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub root: String,
    /// 상태를 읽은 폴더가 `root`에서 안쪽으로 얼마나 들어가는지(`pkg/` · 맨 위면 빈 글자). 링크로 닿은 폴더도 실제 위치다.
    pub prefix: String,
    pub branch: Branch,
    pub staged: Vec<Change>,
    pub changes: Vec<Change>,
    /// 진행 중인 작업: `merge` · `rebase` · `cherry-pick` · `revert`.
    pub operation: Option<String>,
    /// 병합이 안 된(충돌) 파일 수.
    pub conflicts: usize,
    /// 무시 패턴에 걸린 경로. 폴더는 `/`로 끝나고 그 아래가 모두 무시된다.
    pub ignored: Vec<String>,
}

fn change(path: &str, status: &str) -> Change {
    Change {
        path: path.to_string(),
        orig_path: None,
        status: status.to_string(),
        added: None,
        deleted: None,
    }
}

/// 인덱스 쪽(X)·작업 트리 쪽(Y) 글자를 변경 줄의 상태로 바꾼다.
fn letter(c: char) -> Option<&'static str> {
    match c {
        'M' => Some("M"),
        'A' => Some("A"),
        'D' => Some("D"),
        'R' => Some("R"),
        'C' => Some("C"),
        'T' => Some("T"),
        _ => None,
    }
}

/// `status --porcelain=v2 -z --branch` 출력.
pub fn parse_status(raw: &[u8]) -> (Branch, Vec<Change>, Vec<Change>, usize) {
    let mut branch = Branch::default();
    let (mut staged, mut changes, mut conflicts) = (Vec::new(), Vec::new(), 0usize);
    let text = String::from_utf8_lossy(raw);
    let mut records = text.split('\0');
    while let Some(rec) = records.next() {
        if rec.is_empty() {
            continue;
        }
        if let Some(h) = rec.strip_prefix("# ") {
            if let Some(v) = h.strip_prefix("branch.oid ") {
                branch.oid = (v != "(initial)").then(|| v.to_string());
            } else if let Some(v) = h.strip_prefix("branch.head ") {
                branch.head = (v != "(detached)").then(|| v.to_string());
            } else if let Some(v) = h.strip_prefix("branch.upstream ") {
                branch.upstream = Some(v.to_string());
            } else if let Some(v) = h.strip_prefix("branch.ab ") {
                let mut it = v.split(' ');
                branch.ahead = it
                    .next()
                    .and_then(|s| s.trim_start_matches('+').parse().ok())
                    .unwrap_or(0);
                branch.behind = it
                    .next()
                    .and_then(|s| s.trim_start_matches('-').parse().ok())
                    .unwrap_or(0);
            }
            continue;
        }
        let kind = rec.as_bytes()[0];
        match kind {
            b'1' | b'2' => {
                // 1 XY sub mH mI mW hH hI path        2 XY sub mH mI mW hH hI Xscore path \0 origPath
                let skip = if kind == b'1' { 8 } else { 9 };
                let mut parts = rec.splitn(skip + 1, ' ');
                let xy: Vec<char> = parts.nth(1).unwrap_or("..").chars().collect();
                let path = parts.nth(skip - 2).unwrap_or("");
                let orig = (kind == b'2').then(|| records.next().unwrap_or("").to_string());
                let (x, y) = (
                    xy.first().copied().unwrap_or('.'),
                    xy.get(1).copied().unwrap_or('.'),
                );
                if let Some(s) = letter(x) {
                    let mut c = change(path, s);
                    c.orig_path = orig.clone();
                    staged.push(c);
                }
                if let Some(s) = letter(y) {
                    let mut c = change(path, s);
                    c.orig_path = None;
                    changes.push(c);
                }
            }
            b'u' => {
                // u XY sub m1 m2 m3 mW h1 h2 h3 path
                let path = rec.splitn(11, ' ').nth(10).unwrap_or("");
                conflicts += 1;
                changes.push(change(path, "!"));
            }
            b'?' => {
                let path = rec.strip_prefix("? ").unwrap_or("");
                changes.push(change(path, "U"));
            }
            _ => {}
        }
    }
    staged.sort_by(|a, b| a.path.cmp(&b.path));
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    (branch, staged, changes, conflicts)
}

/// `status --porcelain=v2 -z --ignored=matching` 출력의 무시 경로(`! <경로>`).
pub fn parse_ignored(raw: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(raw)
        .split('\0')
        .filter_map(|rec| rec.strip_prefix("! "))
        .map(str::to_string)
        .collect()
}

/// `diff --numstat -z` 출력(이름 바꿈 포함). 새 경로 → (+, −). 이진은 줄 수가 없다(`-`).
pub fn parse_numstat(raw: &[u8]) -> HashMap<String, (Option<u32>, Option<u32>)> {
    let text = String::from_utf8_lossy(raw);
    let mut out = HashMap::new();
    let mut records = text.split('\0');
    while let Some(rec) = records.next() {
        if rec.is_empty() {
            continue;
        }
        let mut f = rec.splitn(3, '\t');
        let (Some(a), Some(d), Some(p)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        let path = if p.is_empty() {
            // 이름 바꿈: 다음 두 칸이 옛 경로, 새 경로다.
            let _old = records.next();
            records.next().unwrap_or("").to_string()
        } else {
            p.to_string()
        };
        out.insert(path, (a.parse().ok(), d.parse().ok()));
    }
    out
}

/// 추적하지 않는 파일의 줄 수. 1MiB를 넘거나 이진이면 없다.
fn count_lines(path: &Path) -> Option<u32> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 1 << 20 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return None;
    }
    let n = bytes.iter().filter(|b| **b == b'\n').count()
        + usize::from(!bytes.is_empty() && !bytes.ends_with(b"\n"));
    u32::try_from(n).ok()
}

/// 진행 중인 작업을 git 디렉터리의 표시 파일로 알아낸다.
pub fn operation_of(git_dir: &Path) -> Option<String> {
    let has = |n: &str| git_dir.join(n).exists();
    if has("rebase-merge") || has("rebase-apply") {
        Some("rebase".into())
    } else if has("MERGE_HEAD") {
        Some("merge".into())
    } else if has("CHERRY_PICK_HEAD") {
        Some("cherry-pick".into())
    } else if has("REVERT_HEAD") {
        Some("revert".into())
    } else {
        None
    }
}

pub async fn read(repo: &Repo) -> AppResult<Status> {
    let status_args = [
        "status",
        "--porcelain=v2",
        "-z",
        "--branch",
        "--untracked-files=all",
        "--ignored=matching",
    ];
    let unstaged = ["diff", "--numstat", "-z", "--no-renames"];
    let cached = ["diff", "--cached", "--numstat", "-z", "-M"];
    let (status, unstaged, cached) = tokio::try_join!(
        run::run_ok(&repo.top, &status_args),
        run::run(&repo.top, &unstaged),
        run::run(&repo.top, &cached),
    )?;
    let (branch, mut staged, mut changes, conflicts) = parse_status(&status.stdout);
    let un = parse_numstat(&unstaged.stdout);
    let ca = parse_numstat(&cached.stdout);
    for c in &mut staged {
        if let Some((a, d)) = ca.get(&c.path) {
            c.added = *a;
            c.deleted = *d;
        }
    }
    for c in &mut changes {
        if c.status == "U" {
            c.added = count_lines(&repo.top.join(&c.path));
        } else if let Some((a, d)) = un.get(&c.path) {
            c.added = *a;
            c.deleted = *d;
        }
    }
    Ok(Status {
        root: repo.top.to_string_lossy().into_owned(),
        prefix: repo.prefix.clone(),
        branch,
        staged,
        changes,
        operation: operation_of(&repo.git_dir),
        conflicts,
        ignored: parse_ignored(&status.stdout),
    })
}
