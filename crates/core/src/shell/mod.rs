//! 셸 인자 인용. 훅 커맨드 · 스킬 실행 줄 · PTY 기동 줄이 모두 이것을 쓴다(spec/03 3.1 · 15.5절).

use crate::registry::Registry;

/// POSIX 셸. 안전한 글자만 있으면 그대로, 아니면 작은따옴표로 감싸고 안의 `'`는 `'"'"'`로 바꾼다.
pub fn quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_owned();
    }
    let safe = s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_./:@%+-".contains(c));
    if safe {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

/// PowerShell. 작은따옴표 안에서는 따옴표만 두 번 적는다. 휘어진 작은따옴표도 따옴표로 읽는다.
pub fn quote_powershell(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}'..='\u{201B}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// 인자 목록을 인용해 공백으로 잇는다.
pub fn quote_command_line<S: AsRef<str>>(parts: &[S]) -> String {
    parts
        .iter()
        .map(|p| quote(p.as_ref()))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::quote;

    // 잡는 결함: 인용이 틀리면 훅 커맨드·PTY 기동 줄이 셸에서 다른 인자로 쪼개진다.
    // 기대값 출처: 지금 TS `quoteArg`의 규칙(안전 글자 집합, `'"'"'` 치환)을 손으로 적용한 값.
    #[test]
    fn quotes_like_posix_single_quote() {
        assert_eq!(quote(""), "''");
        assert_eq!(
            quote("/Users/a/ergane/bin/ergane"),
            "/Users/a/ergane/bin/ergane"
        );
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("it's"), "'it'\"'\"'s'");
        assert_eq!(quote("k=v"), "'k=v'");
    }
}
