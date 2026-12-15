//! 워크스페이스 id = `<폴더 이름>-<경로 다이제스트>`(spec/03 3.3절).
//!
//! 경로는 심링크를 풀고 NFC로 정규화하고, 다이제스트는 정규화 경로 sha256의 앞 4자다. 폴더 이름은 경로 구분자·제어문자·
//! 공백을 `-`로 바꾸고 앞의 `.`·`-`와 뒤의 `-`를 떼며 UTF-16 단위 64개로 자르고, 비면 `workspace`다.
//! 지금 TS(`packages/core/src/workspaceId.ts`)와 같은 값이 나와야 한다(golden).

use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::registry::Registry;

const MAX_NAME_UTF16: usize = 64;
const DIGEST_LEN: usize = 4;

pub fn register(_r: &mut Registry) {}

/// JS 정규식 `\s`와 같은 글자인가(Rust `char::is_whitespace`와 U+0085·U+FEFF가 다르다).
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// UTF-16 단위 `n`개까지 자른다(JS `slice(0, n)`). 쌍 서리게이트의 반쪽이 남으면 파일 이름으로 쓸 때와 같이 U+FFFD로 바꾼다.
pub(crate) fn utf16_prefix(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for c in s.chars() {
        let w = c.len_utf16();
        if used + w > n {
            if used < n && w == 2 {
                out.push('\u{FFFD}');
            }
            break;
        }
        out.push(c);
        used += w;
    }
    out
}

/// UTF-16 길이.
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// 폴더 이름 하나로 안전한가(`.`·`..`·구분자·NUL 없음).
pub fn is_safe_segment(v: &str) -> bool {
    !v.is_empty() && v != "." && v != ".." && !v.contains(['\\', '/', '\0'])
}

/// Node `path.resolve`와 같이 절대 경로로 만들고 `.`·`..`·겹슬래시를 정리한다(심링크는 풀지 않는다).
pub fn resolve_lexical(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(p)
    };
    let mut out = PathBuf::from("/");
    for c in abs.components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::ParentDir => {
                out.pop();
            }
            _ => {}
        }
    }
    out
}

/// 심링크를 풀고 NFC로 맞춘 경로. 폴더가 없으면 `resolve_lexical`만 한다(생성 전 호출 대비).
pub fn canonical_workspace_path(p: &Path) -> String {
    let canonical = std::fs::canonicalize(p).unwrap_or_else(|_| resolve_lexical(p));
    canonical.to_string_lossy().nfc().collect()
}

fn base_name(canonical: &str) -> &str {
    canonical
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
}

fn safe_name(canonical: &str) -> String {
    let raw = base_name(canonical);
    let replaced: String = raw
        .chars()
        .map(|c| {
            if c == '\\' || c == '/' || (c as u32) <= 0x1F {
                '-'
            } else {
                c
            }
        })
        .collect();
    // 공백 덩어리 하나를 `-` 하나로.
    let mut spaced = String::with_capacity(replaced.len());
    let mut prev_space = false;
    for c in replaced.chars() {
        if is_js_space(c) {
            if !prev_space {
                spaced.push('-');
            }
            prev_space = true;
        } else {
            spaced.push(c);
            prev_space = false;
        }
    }
    let cleaned = spaced.trim_start_matches(['.', '-']).trim_end_matches('-');
    if cleaned.is_empty() {
        return "workspace".to_owned();
    }
    utf16_prefix(cleaned, MAX_NAME_UTF16)
}

/// 정규화한 경로의 sha256 앞 `n`자(16진).
pub(crate) fn digest_hex(canonical: &str, n: usize) -> String {
    let h = Sha256::digest(canonical.as_bytes());
    let mut s = String::with_capacity(64);
    for b in h {
        s.push_str(&format!("{b:02x}"));
    }
    s.truncate(n);
    s
}

/// 경로 다이제스트 4자. 워크스페이스 id의 접미사이고 첨부 파일 이름이 프로젝트를 가르는 표식이다.
pub fn workspace_path_digest(folder: &Path) -> String {
    digest_hex(&canonical_workspace_path(folder), DIGEST_LEN)
}

/// 폴더 경로의 워크스페이스 id.
pub fn workspace_id(folder: &Path) -> String {
    let canonical = canonical_workspace_path(folder);
    format!(
        "{}-{}",
        safe_name(&canonical),
        digest_hex(&canonical, DIGEST_LEN)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 폴더 이름 정제가 TS와 어긋나 기존 워크스페이스 기록을 못 찾는다.
    #[test]
    fn name_cleaning_matches_rules() {
        let id = |p: &str| workspace_id(Path::new(p));
        assert!(id("/nonexistent-zz/my project").starts_with("my-project-"));
        assert!(id("/nonexistent-zz/.hidden--").starts_with("hidden-"));
        assert!(id("/nonexistent-zz/a\u{3000}\u{3000}b").starts_with("a-b-"));
        // 이름이 다 벗겨지면 workspace.
        assert!(id("/nonexistent-zz/...").starts_with("workspace-"));
        assert!(id("/").starts_with("workspace-"));
        assert_eq!(id("/nonexistent-zz/x").len(), "x-".len() + 4);
    }

    // 잡는 결함: 64자 자르기를 문자(코드 포인트) 수로 해서 이모지 이름의 id가 TS와 갈린다.
    #[test]
    fn name_is_cut_by_utf16_units() {
        let name = "😀".repeat(40);
        let id = workspace_id(Path::new(&format!("/nonexistent-zz/{name}")));
        let (n, _) = id.rsplit_once('-').unwrap();
        assert_eq!(utf16_len(n), 64);
        assert_eq!(n.chars().count(), 32);
        // 홀수 단위에서 잘리면 반쪽 서리게이트는 U+FFFD가 된다.
        assert_eq!(utf16_prefix("a😀", 2), "a\u{FFFD}");
    }

    // 잡는 결함: NFD로 전달된 한글 경로가 다른 id가 된다.
    #[test]
    fn nfd_and_nfc_give_same_id() {
        let nfc = "/nonexistent-zz/한글";
        let nfd: String = nfc.nfd().collect();
        assert_ne!(nfc, nfd);
        assert_eq!(workspace_id(Path::new(nfc)), workspace_id(Path::new(&nfd)));
    }

    // 잡는 결함: 심링크 경로와 원본이 다른 워크스페이스가 된다.
    #[test]
    fn symlink_resolves_to_same_id() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(workspace_id(&real), workspace_id(&link));
    }

    #[test]
    fn safe_segment() {
        assert!(is_safe_segment("a-1b2c"));
        assert!(!is_safe_segment(".."));
        assert!(!is_safe_segment("a/b"));
        assert!(!is_safe_segment(""));
    }
}
