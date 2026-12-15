//! 프로젝트 기억 키(정규화한 git origin, 없으면 폴더 경로)와 경로 키 → origin 키 폴더 이전(spec/03 3.3절).
//!
//! 지금 TS(`packages/core/src/gitRemote.ts`)와 같은 키가 나와야 한다(golden).

use std::path::Path;
use std::time::Duration;

use crate::registry::Registry;
use crate::workspace_id::{canonical_workspace_path, digest_hex};

const GIT_TIMEOUT: Duration = Duration::from_secs(3);
const PROFILE_DIGEST_LEN: usize = 8;
const MAX_NAME_LEN: usize = 48;

pub fn register(_r: &mut Registry) {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyedBy {
    Remote,
    Path,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectProfileKey {
    pub id: String,
    pub keyed_by: KeyedBy,
}

/// 같은 저장소를 가리키는 여러 표기를 한 형태로 모은다(`git@github.com:o/R.git` → `github.com/o/r`).
pub fn normalize_remote_url(raw: &str) -> String {
    let mut s = raw.trim().to_owned();
    if s.is_empty() {
        return String::new();
    }
    // scheme://
    if let Some(i) = s.find("://") {
        let scheme = &s[..i];
        let mut cs = scheme.chars();
        let ok = cs.next().is_some_and(|c| c.is_ascii_alphabetic())
            && cs.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
        if ok {
            s = s[i + 3..].to_owned();
        }
    }
    // user@ (처음 `@` 앞에 `@`·`/`가 없을 때만)
    if let Some(i) = s.find(['@', '/'])
        && i > 0
        && s.as_bytes()[i] == b'@'
    {
        s = s[i + 1..].to_owned();
    }
    // ssh 포트 `:22/` 하나만
    if let Some(i) = find_port(&s) {
        s.replace_range(i.0..i.1, "/");
    }
    // scp 표기의 첫 `:`
    if let Some(i) = s.find(':') {
        s.replace_range(i..i + 1, "/");
    }
    let mut s = s.trim_end_matches('/').to_owned();
    // 바이트로 검사한다: 끝에서 4바이트 앞이 문자 경계가 아닐 수 있다(한글). ASCII 4바이트가 맞으면 거기가 경계다.
    let b = s.as_bytes();
    if b.len() >= 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".git") {
        s.truncate(b.len() - 4);
    }
    let s = s.trim_end_matches('/');
    let mut out = String::with_capacity(s.len());
    let mut prev_slash = false;
    for c in s.chars() {
        if c == '/' {
            if !prev_slash {
                out.push(c);
            }
            prev_slash = true;
        } else {
            out.push(c);
            prev_slash = false;
        }
    }
    out.to_lowercase()
}

/// 첫 `:<숫자>/`의 범위(`:`부터 `/`까지).
fn find_port(s: &str) -> Option<(usize, usize)> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b':' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && j < b.len() && b[j] == b'/' {
                return Some((i, j + 1));
            }
        }
        i += 1;
    }
    None
}

fn clean_profile_name(raw: &str, fallback: &str) -> String {
    let mut s = String::new();
    let mut in_bad = false;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            s.push(c);
            in_bad = false;
        } else {
            if !in_bad {
                s.push('-');
            }
            in_bad = true;
        }
    }
    let s = s
        .trim_start_matches(['.', '-'])
        .trim_end_matches(['.', '-']);
    let s: String = s.chars().take(MAX_NAME_LEN).collect();
    if s.is_empty() { fallback.to_owned() } else { s }
}

/// 정규화한 remote → 프로필 id(`<이름>-<다이제스트 8자>`).
pub fn profile_id_for_remote(normalized: &str) -> String {
    let digest = digest_hex(normalized, PROFILE_DIGEST_LEN);
    let segs: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    let tail = segs[segs.len().saturating_sub(2)..].join("-");
    format!("{}-{digest}", clean_profile_name(&tail, "repo"))
}

/// 경로를 키로 쓸 때의 id.
pub fn profile_id_for_path(folder: &Path) -> String {
    let canonical = canonical_workspace_path(folder);
    let digest = digest_hex(&canonical, PROFILE_DIGEST_LEN);
    let last = canonical.split('/').rfind(|s| !s.is_empty()).unwrap_or("");
    format!("{}-{digest}", clean_profile_name(last, "project"))
}

/// origin URL(읽은 결과)과 폴더로 키를 정한다.
pub fn key_from_origin(cwd: &Path, origin: Option<&str>) -> ProjectProfileKey {
    let normalized = origin.map(normalize_remote_url).unwrap_or_default();
    if normalized.is_empty() {
        ProjectProfileKey {
            id: profile_id_for_path(cwd),
            keyed_by: KeyedBy::Path,
        }
    } else {
        ProjectProfileKey {
            id: profile_id_for_remote(&normalized),
            keyed_by: KeyedBy::Remote,
        }
    }
}

/// `git config --get remote.origin.url`. git이 없거나 저장소가 아니거나 remote가 없으면 `None`. 3초 안에 못 끝내면 `None`.
pub async fn read_origin_url(cwd: &Path) -> Option<String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(["config", "--get", "remote.origin.url"])
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(GIT_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if v.is_empty() { None } else { Some(v) }
}

/// 프로필 id와 키가 remote 기반인지 경로 기반인지.
pub async fn resolve_project_profile_key(cwd: &Path) -> ProjectProfileKey {
    let url = read_origin_url(cwd).await;
    key_from_origin(cwd, url.as_deref())
}

pub async fn resolve_project_profile_id(cwd: &Path) -> String {
    resolve_project_profile_key(cwd).await.id
}

/// 로컬로 쌓다가 remote가 생겨 키가 바뀌면 경로 키 폴더를 remote 키 자리로 한 번 옮긴다. 옮겼으면 참.
/// remote 키 자리가 이미 있거나 경로 키 폴더가 없으면 아무것도 하지 않는다. 기억 줄을 쥔 채 부른다(2-3이 호출).
pub fn adopt_path_keyed_project(projects_dir: &Path, cwd: &Path, resolved_id: &str) -> bool {
    let path_id = profile_id_for_path(cwd);
    if resolved_id == path_id {
        return false;
    }
    let from = projects_dir.join(&path_id);
    let to = projects_dir.join(resolved_id);
    if !from.exists() || to.exists() {
        return false;
    }
    match std::fs::rename(&from, &to) {
        Ok(()) => {
            tracing::info!(
                "git_remote: 경로 키 프로젝트 지식을 remote 키로 옮겼다 — {path_id} -> {resolved_id}"
            );
            true
        }
        Err(e) => {
            tracing::warn!("git_remote: 프로젝트 지식 이전 실패 — {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 같은 저장소의 표기 차이(ssh·https·.git·대소문자·포트)가 다른 프로젝트 기억이 된다.
    #[test]
    fn normalizes_equivalent_notations() {
        let n = normalize_remote_url;
        assert_eq!(
            n("git@github.com:h-taek/AgentBridge.git"),
            "github.com/h-taek/agentbridge"
        );
        assert_eq!(
            n("https://github.com/h-taek/AgentBridge"),
            "github.com/h-taek/agentbridge"
        );
        assert_eq!(
            n("ssh://git@github.com:22/h-taek/Agent.git"),
            "github.com/h-taek/agent"
        );
        assert_eq!(n("https://github.com/o/r.git/"), "github.com/o/r");
        assert_eq!(n("  "), "");
        assert_eq!(n("https://github.com//o///r"), "github.com/o/r");
    }

    // 잡는 결함(검토 2-1): `.git` 접미사를 끝에서 4바이트 앞으로 잘라 검사해, 한글로 끝나는 origin에서 문자 경계가 아니라 패닉한다.
    #[test]
    fn korean_ending_origin_does_not_panic() {
        let n = normalize_remote_url;
        assert_eq!(n("https://github.com/o/한글"), "github.com/o/한글");
        assert_eq!(n("https://github.com/o/저장소.git"), "github.com/o/저장소");
        assert_eq!(n("git@github.com:o/한.GIT"), "github.com/o/한");
        assert_eq!(n("https://x.com/a.gi"), "x.com/a.gi");
        assert_eq!(n("https://x.com/é.g"), "x.com/é.g");
    }

    // 잡는 결함: remote가 없을 때 경로 키와 remote 키가 섞이거나 id 모양이 어긋난다.
    #[test]
    fn key_kinds() {
        let k = key_from_origin(Path::new("/nonexistent-zz/My App"), None);
        assert_eq!(k.keyed_by, KeyedBy::Path);
        assert!(k.id.starts_with("My-App-"), "{}", k.id);
        assert_eq!(k.id.len(), "My-App-".len() + 8);
        let k = key_from_origin(Path::new("/x"), Some("git@github.com:o/Repo.git"));
        assert_eq!(k.keyed_by, KeyedBy::Remote);
        assert!(k.id.starts_with("o-repo-"), "{}", k.id);
    }

    // 잡는 결함: 경로 키 폴더 이전이 새 자리를 덮어쓰거나 없는 폴더에서 실패한다.
    #[test]
    fn adopt_moves_once_and_never_overwrites() {
        let d = tempfile::tempdir().unwrap();
        let cwd = Path::new("/nonexistent-zz/proj");
        let pid = profile_id_for_path(cwd);
        let projects = d.path();
        assert!(!adopt_path_keyed_project(projects, cwd, "remote-1"));
        std::fs::create_dir(projects.join(&pid)).unwrap();
        std::fs::write(projects.join(&pid).join("x"), "1").unwrap();
        assert!(!adopt_path_keyed_project(projects, cwd, &pid));
        assert!(adopt_path_keyed_project(projects, cwd, "remote-1"));
        assert!(projects.join("remote-1/x").exists() && !projects.join(&pid).exists());
        std::fs::create_dir(projects.join(&pid)).unwrap();
        assert!(!adopt_path_keyed_project(projects, cwd, "remote-1"));
        assert!(projects.join(&pid).exists());
    }

    // 잡는 결함: git이 없는/저장소가 아닌 폴더에서 origin 조회가 멈추거나 값을 지어낸다.
    #[tokio::test]
    async fn origin_none_outside_repo() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read_origin_url(d.path()).await, None);
    }
}
