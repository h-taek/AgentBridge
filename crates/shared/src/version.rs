//! core 버전의 새것·옛것 비교(spec/03 2.2·12.1절).
//!
//! 형식:
//! - 배포 빌드: `<major>.<minor>.<patch>`
//! - 발행 전 미리 빌드: `<major>.<minor>.<patch>-dev.<번호>`
//! - 빌드 스크립트 개발 빌드: `<major>.<minor>.<patch>+dev.<빌드 시각>.<난수>`
//! - 로컬 개발 빌드: `<major>.<minor>.<patch>+dev.local`
//!
//! 동등 판정은 문자열 일치이고, 새것·옛것 판정은 semver 부분으로 먼저 가리고
//! 같은 semver 안에서는 미리 빌드(번호 오름차순) < 배포 < `+dev.local` < `+dev.<빌드 시각>`(시각 오름차순) 순으로 가린다.

use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedVersion {
    semver: (u64, u64, u64),
    dev: DevRank,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum DevRank {
    Pre(u64),
    Release,
    DevLocal,
    DevStamped(u128),
}

/// 읽을 수 있는 버전 글인가.
pub fn is_version(raw: &str) -> bool {
    parse_version(raw).is_some()
}

fn parse_version(raw: &str) -> Option<ParsedVersion> {
    let trimmed = raw.trim();
    let (core_part, build_meta) = match trimmed.split_once('+') {
        Some((c, m)) => (c, Some(m)),
        None => (trimmed, None),
    };
    let (semver_str, pre) = match core_part.split_once('-') {
        Some((s, p)) => (s, Some(p)),
        None => (core_part, None),
    };
    let mut nums = semver_str.split('.');
    let major = number(nums.next()?)?;
    let minor = number(nums.next()?)?;
    let patch = number(nums.next()?)?;
    if nums.next().is_some() {
        return None;
    }

    let dev = match build_meta {
        // `-dev.<번호>`가 아닌 pre-release는 번호 0으로 본다.
        None => match pre {
            Some(p) => DevRank::Pre(p.strip_prefix("dev.").and_then(number).unwrap_or(0)),
            None => DevRank::Release,
        },
        Some(meta) => meta
            .strip_prefix("dev.")
            .and_then(|rest| number(rest.split('.').next()?))
            .map_or(DevRank::DevLocal, DevRank::DevStamped),
    };

    Some(ParsedVersion {
        semver: (major, minor, patch),
        dev,
    })
}

/// 숫자로만 된 글. 표준 `parse`는 앞의 `+`도 받는다.
fn number<T: std::str::FromStr>(text: &str) -> Option<T> {
    text.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| text.parse().ok())?
}

/// 두 버전 문자열의 선후를 가린다(spec/03 2.2절).
/// 글자가 완전히 같을 때만 `Ordering::Equal`을 돌려준다.
/// 같은 semver·같은 밀리초 시각에 난수만 다른 두 개발 빌드는 후보(`a`)를 새것(`Greater`)으로 본다.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let a = a.trim();
    let b = b.trim();
    if a == b {
        return Ordering::Equal;
    }
    match (parse_version(a), parse_version(b)) {
        (Some(pa), Some(pb)) => match pa.semver.cmp(&pb.semver) {
            Ordering::Equal => match pa.dev.cmp(&pb.dev) {
                Ordering::Equal => Ordering::Greater,
                other => other,
            },
            other => other,
        },
        // 한쪽이 파싱되지 않으면 파싱되는 쪽을 새것으로 본다.
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => Ordering::Greater,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 견본 표는 이 구현과 익스텐션(coreInstall.ts)이 함께 읽는다. 둘이 갈라지면 같은 두 버전을 두고
    // 한쪽은 core를 바꾸고 한쪽은 화면 업데이트를 안내한다.
    #[test]
    fn compares_versions_as_the_shared_case_table() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../packages/ui/test/fixtures/version-cases.json"
        ))
        .unwrap();
        for c in cases {
            let (a, b) = (c["a"].as_str().unwrap(), c["b"].as_str().unwrap());
            let want = match c["expected"].as_i64().unwrap() {
                -1 => Ordering::Less,
                0 => Ordering::Equal,
                _ => Ordering::Greater,
            };
            assert_eq!(compare_versions(a, b), want, "{a:?} vs {b:?}");
        }
    }
}
