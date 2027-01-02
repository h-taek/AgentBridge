//! 홈 자체와 하니스 전역 폴더를 워크스페이스로 쓰지 못하게 막는다(spec/03 3.3절).

use std::path::{Component, Path};

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}

const BLOCKED_GLOBAL_DIRS: [&str; 7] = [
    ".codex",
    ".agents",
    ".gemini",
    ".claude",
    ".antigravity",
    ".antigravity-ide",
    ".antigravitycli",
];

/// Node `path.normalize`처럼 `.`·`..`·겹슬래시를 글자만으로 정리한다(심링크는 풀지 않는다).
fn normalize(p: &Path) -> std::path::PathBuf {
    let mut out = std::path::PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// 홈 자체이거나 홈 아래 하니스 전역 폴더(와 그 하위)면 사유(`~` 또는 `~/.codex` …), 허용이면 `None`.
pub fn find_blocked_global_cli_config_dir(p: &Path, home: &Path) -> Option<String> {
    let home = normalize(home);
    let target = normalize(p);
    if target == home {
        return Some("~".to_owned());
    }
    let rel = target.strip_prefix(&home).ok()?;
    match rel.components().next() {
        Some(Component::Normal(first)) => {
            let first = first.to_string_lossy();
            BLOCKED_GLOBAL_DIRS
                .iter()
                .find(|b| **b == first)
                .map(|b| format!("~/{b}"))
        }
        _ => None,
    }
}

/// 입력 경로와 심링크를 푼 경로 중 하나라도 막힌 폴더면 사유.
pub fn blocked_reason(raw: &Path, canonical: &Path, home: &Path) -> Option<String> {
    let canonical_home = ergane_platform::path::real(home).unwrap_or_else(|_| home.to_path_buf());
    find_blocked_global_cli_config_dir(raw, home)
        .or_else(|| find_blocked_global_cli_config_dir(canonical, &canonical_home))
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 하니스 전역 폴더가 워크스페이스로 잡혀 전역 훅 파일을 덮어쓴다.
    #[test]
    fn blocks_home_and_global_dirs_only() {
        let h = Path::new("/Users/x");
        let b = |p: &str| find_blocked_global_cli_config_dir(Path::new(p), h);
        assert_eq!(b("/Users/x").as_deref(), Some("~"));
        assert_eq!(b("/Users/x/").as_deref(), Some("~"));
        assert_eq!(b("/Users/x/.codex").as_deref(), Some("~/.codex"));
        assert_eq!(
            b("/Users/x/.claude/projects/a").as_deref(),
            Some("~/.claude")
        );
        assert_eq!(
            b("/Users/x/.antigravity-ide/x").as_deref(),
            Some("~/.antigravity-ide")
        );
        assert_eq!(
            b("/Users/x/.antigravitycli").as_deref(),
            Some("~/.antigravitycli")
        );
        assert_eq!(b("/Users/x/proj"), None);
        assert_eq!(b("/Users/x/.codexish"), None);
        assert_eq!(b("/Users/xx/.codex"), None);
        assert_eq!(b("/elsewhere/.codex"), None);
    }
}
