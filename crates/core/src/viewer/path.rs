//! 요청 경로 판정(spec/02 5.4절, TS `viewerServer.resolveServePath`와 같은 판정).
//! 경로는 `Uri` 원문을 한 번만 디코딩한다. 디코딩은 `decodeURIComponent`와 같다(잘못된 `%`·UTF-8은 거절).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// JS `decodeURIComponent`와 같은 디코딩. 잘못된 `%XX`나 UTF-8이 아니면 `None`.
pub fn decode_uri_component(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = *bytes.get(i + 1)?;
            let lo = *bytes.get(i + 2)?;
            out.push((hex(hi)? << 4) | hex(lo)?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// JS `encodeURIComponent`와 같은 인코딩(조각 한 칸용). 대문자 16진수.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `path.posix.normalize`의 상대 경로 판정용 부분: `.`·빈 칸을 걷고 `..`를 접는다. 결과가 비면 `.`.
pub fn posix_normalize(p: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if matches!(out.last(), Some(last) if *last != "..") {
                    out.pop();
                } else {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    if joined.is_empty() {
        ".".to_owned()
    } else {
        joined
    }
}

/// 요청 URL 경로를 서빙 루트 기준 절대 경로로 푼다. 루트 밖, 숨김 세그먼트, `node_modules`, 잘못된 인코딩은 `None`.
/// 질의(`?`)와 조각(`#`)은 떼고 본다. 심볼릭 링크 검사는 서버가 realpath로 한다.
pub fn resolve_serve_path(root: &Path, url_path: &str) -> Option<PathBuf> {
    let clean = url_path.split(['?', '#']).next().unwrap_or("");
    let decoded = decode_uri_component(clean)?;
    if decoded.contains('\0') {
        return None;
    }
    let rel = decoded.trim_start_matches('/');
    let norm = posix_normalize(rel);
    if norm == ".." || norm.starts_with("../") {
        return None;
    }
    for seg in norm.split('/') {
        if seg == "." || seg.is_empty() {
            continue;
        }
        // Windows에서는 이름 안의 `\`나 `:`가 다른 자리를 가리킨다.
        if seg.starts_with('.')
            || seg == "node_modules"
            || ergane_platform::path::name_error(seg).is_some()
        {
            return None;
        }
    }
    let mut target = root.to_path_buf();
    for seg in norm.split('/') {
        if seg == "." || seg.is_empty() {
            continue;
        }
        target.push(seg);
    }
    Some(target)
}

/// 짚기 스크립트가 알린 페이지 주소를 풀어, 서버가 실제로 내보낸 HTML일 때만 절대 경로를 돌려준다.
pub fn resolve_served_page(
    root: &Path,
    url_path: &str,
    served: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    let target = resolve_serve_path(root, url_path.split(['?', '#']).next().unwrap_or(""))?;
    let is_html = target
        .extension()
        .is_some_and(|e| e.to_string_lossy().to_ascii_lowercase() == "html");
    if !is_html || !served.contains(&target) {
        return None;
    }
    Some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_rejects_malformed_percent_and_bad_utf8() {
        assert_eq!(decode_uri_component("%ED%95%9C").as_deref(), Some("한"));
        assert_eq!(decode_uri_component("%ZZ"), None);
        assert_eq!(decode_uri_component("%C3%28"), None);
        assert_eq!(decode_uri_component("a%"), None);
    }

    #[test]
    fn normalize_folds_dots() {
        assert_eq!(posix_normalize("x/./y/../z.css"), "x/z.css");
        assert_eq!(posix_normalize("../a"), "../a");
        assert_eq!(posix_normalize(""), ".");
    }
}
