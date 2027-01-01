//! 기억 쓰기 입력 검사(spec/02 4.4절). 길이는 UTF-16 단위(JS `length`)이고 값은 JS `trim`한 뒤 본다.
//! 거절 문구는 지금 TS(`globalValidate.ts`)와 같다.

use std::sync::LazyLock;

use regex::Regex;

use super::format::{MEMORY_TYPES, parse_type, type_str};
use crate::error::CoreError;
use crate::transcript::js;
use crate::types::{MemoryType, memory_cap};

/// 이름은 식별자이자 파일 이름이다. 소문자·한글 등 글자와 숫자를 하이픈으로 잇는다.
static NAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[\p{Ll}\p{Lo}\p{N}]+(?:-[\p{Ll}\p{Lo}\p{N}]+)*$").expect("name regex")
});

fn refuse(msg: impl Into<String>) -> CoreError {
    CoreError::invalid(msg)
}

pub fn name(v: &str) -> Result<String, CoreError> {
    let v = js::trim(v);
    if v.is_empty() {
        return Err(refuse("--name이 비어 있다"));
    }
    if js::len16(v) > memory_cap::NAME {
        return Err(refuse(format!("--name은 {}자 이하다", memory_cap::NAME)));
    }
    if !NAME_RE.is_match(v) {
        return Err(refuse(
            "--name은 소문자·한글·숫자를 하이픈으로 이은 것이다 (예: release-flow)",
        ));
    }
    if ergane_platform::path::name_error(v).is_some() {
        return Err(refuse(format!(
            "{v}은(는) Windows가 파일 이름으로 받지 않는다"
        )));
    }
    Ok(v.to_owned())
}

pub fn memory_type(v: Option<&str>) -> Result<MemoryType, CoreError> {
    v.and_then(parse_type).ok_or_else(|| {
        let all: Vec<&str> = MEMORY_TYPES.iter().map(|t| type_str(*t)).collect();
        refuse(format!("--type은 다음 중 하나다: {}", all.join(", ")))
    })
}

pub fn description(v: &str) -> Result<String, CoreError> {
    let v = js::trim(v);
    if v.is_empty() {
        return Err(refuse("--description이 비어 있다"));
    }
    if v.contains(['\r', '\n']) {
        return Err(refuse("--description은 한 줄이다"));
    }
    if js::len16(v) > memory_cap::DESCRIPTION {
        return Err(refuse(format!(
            "--description은 {}자 이하다",
            memory_cap::DESCRIPTION
        )));
    }
    Ok(v.to_owned())
}

pub fn body(v: &str) -> Result<String, CoreError> {
    let v = js::trim(v);
    if v.is_empty() {
        return Err(refuse("--body가 비어 있다"));
    }
    if js::len16(v) > memory_cap::BODY {
        return Err(refuse(format!("--body는 {}자 이하다", memory_cap::BODY)));
    }
    Ok(v.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 길이를 바이트·글자 수로 세어 한글·이모지 경계에서 TS와 다르게 받거나 거절한다.
    #[test]
    fn lengths_are_utf16_units() {
        assert!(name(&"ㄱ".repeat(60)).is_ok());
        assert!(name(&"ㄱ".repeat(61)).is_err());
        assert!(description(&"😀".repeat(75)).is_ok());
        assert!(description(&format!("{}a", "😀".repeat(75))).is_err());
        assert!(body(&"가".repeat(20_000)).is_ok());
        assert!(body(&"가".repeat(20_001)).is_err());
    }

    // 잡는 결함: 경로를 벗어나는 이름·대문자·빈 칸을 받아 엉뚱한 파일을 쓴다.
    #[test]
    fn name_shape() {
        for bad in ["../escape", "Release", "a--b", "-a", "a-", "a b", "a/b", ""] {
            assert!(name(bad).is_err(), "{bad}");
        }
        assert_eq!(name("  release-flow2 ").unwrap(), "release-flow2");
        assert_eq!(name("배포-흐름").unwrap(), "배포-흐름");
    }
}
