//! 실행 파일 버전 조회와 새것·옛것 비교(spec/03 2.2·12.1절).
//!
//! 형식:
//! - 배포 빌드: `<major>.<minor>.<patch>`
//! - 빌드 스크립트 개발 빌드: `<major>.<minor>.<patch>+dev.<빌드 시각>.<난수>`
//! - 로컬 개발 빌드: `<major>.<minor>.<patch>+dev.local`
//!
//! 동등 판정은 문자열 일치이고, 새것·옛것 판정은 semver 부분으로 먼저 가리고
//! 같은 semver 안에서는 배포 < `+dev.local` < `+dev.<빌드 시각>`(시각 오름차순) 순으로 가린다.

use std::cmp::Ordering;
use std::path::Path;
use std::process::Command;

use crate::error::CoreError;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedVersion {
    semver: (u64, u64, u64),
    dev: DevRank,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum DevRank {
    Release,
    DevLocal,
    DevStamped(u128),
}

fn parse_version(raw: &str) -> Option<ParsedVersion> {
    let trimmed = raw.trim();
    let (core_part, build_meta) = match trimmed.split_once('+') {
        Some((c, m)) => (c, Some(m)),
        None => (trimmed, None),
    };
    // pre-release(`-alpha` 등)가 붙어 있으면 앞의 세 숫자만 읽는다.
    let semver_str = core_part.split('-').next().unwrap_or(core_part);
    let mut nums = semver_str.split('.');
    let major = nums.next()?.parse::<u64>().ok()?;
    let minor = nums.next()?.parse::<u64>().ok()?;
    let patch = nums.next()?.parse::<u64>().ok()?;
    if nums.next().is_some() {
        return None;
    }

    let dev = match build_meta {
        None => DevRank::Release,
        Some(meta) => {
            if let Some(rest) = meta.strip_prefix("dev.") {
                let first_seg = rest.split('.').next().unwrap_or("");
                if !first_seg.is_empty() && first_seg.bytes().all(|b| b.is_ascii_digit()) {
                    if let Ok(ts) = first_seg.parse::<u128>() {
                        DevRank::DevStamped(ts)
                    } else {
                        DevRank::DevLocal
                    }
                } else {
                    DevRank::DevLocal
                }
            } else {
                DevRank::DevLocal
            }
        }
    };

    Some(ParsedVersion {
        semver: (major, minor, patch),
        dev,
    })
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

/// 실행 파일에 `--version`을 불러 버전 한 줄을 얻는다.
pub fn read_binary_version(exe: &Path) -> Result<String, CoreError> {
    let out = Command::new(exe).arg("--version").output().map_err(|e| {
        CoreError::failed(format!(
            "실행 파일 버전을 확인하지 못했다 ({}): {e}",
            exe.display()
        ))
    })?;
    if !out.status.success() {
        return Err(CoreError::failed(format!(
            "실행 파일 --version이 실패했다 ({}): {:?}",
            exe.display(),
            out.status.code()
        )));
    }
    let ver = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if ver.is_empty() || parse_version(&ver).is_none() {
        return Err(CoreError::failed(format!(
            "실행 파일 --version 출력이 올바르지 않다 ({}): {:?}",
            exe.display(),
            ver
        )));
    }
    Ok(ver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_and_dev_timestamps() {
        assert_eq!(compare_versions("0.12.2", "0.12.2"), Ordering::Equal);
        assert_eq!(compare_versions("0.13.0", "0.12.9"), Ordering::Greater);
        assert_eq!(compare_versions("0.12.1", "0.12.2"), Ordering::Less);
        assert_eq!(
            compare_versions("0.13.0", "0.12.2+dev.20261216060000000.a1b2"),
            Ordering::Greater
        );
        assert_eq!(
            compare_versions(
                "0.12.2+dev.20261216060000001.aaaa",
                "0.12.2+dev.20261216060000000.bbbb"
            ),
            Ordering::Greater
        );
        assert_eq!(
            compare_versions(
                "0.12.2+dev.20261216060000000.bbbb",
                "0.12.2+dev.20261216060000001.aaaa"
            ),
            Ordering::Less
        );
        assert_eq!(
            compare_versions("0.12.2+dev.20261216060000000.aaaa", "0.12.2"),
            Ordering::Greater
        );
        assert_eq!(
            compare_versions(
                "0.12.2+dev.20261216060000000.aaaa",
                "0.12.2+dev.20261216060000000.bbbb"
            ),
            Ordering::Greater
        );
    }
}
