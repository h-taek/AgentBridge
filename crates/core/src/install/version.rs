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
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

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

/// `--version` 조회 시한.
const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// `--version` 출력 상한(바이트). 넘으면 실패로 본다.
const VERSION_PROBE_OUTPUT_LIMIT: usize = 64 * 1024;

/// 실행 파일에 `--version`을 불러 버전 한 줄을 얻는다. 시한(5초)과 출력 상한(64 KiB)이 있다.
pub fn read_binary_version(exe: &Path) -> Result<String, CoreError> {
    read_binary_version_with(exe, VERSION_PROBE_TIMEOUT, VERSION_PROBE_OUTPUT_LIMIT)
}

fn read_binary_version_with(
    exe: &Path,
    timeout: Duration,
    output_limit: usize,
) -> Result<String, CoreError> {
    let fail = |what: String| CoreError::failed(format!("{what} ({})", exe.display()));
    let mut child = Command::new(exe)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| fail(format!("실행 파일 버전을 확인하지 못했다: {e}")))?;
    let mut stdout = child.stdout.take().expect("piped stdout");
    // 읽기 스레드는 자식의 손자가 파이프를 쥐고 있어도 막히지 않게 떼어 둔다.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let res = (&mut stdout)
            .take(output_limit as u64 + 1)
            .read_to_end(&mut buf)
            .map(|_| buf);
        let _ = tx.send(res);
    });

    let deadline = Instant::now() + timeout;
    let outcome = loop {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(res) => break Some(res),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if Instant::now() >= deadline {
                    break None;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break None,
        }
    };
    let Some(read) = outcome else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(fail(format!(
            "실행 파일 --version이 {}초 안에 끝나지 않았다",
            timeout.as_secs_f32()
        )));
    };
    let out = match read {
        Ok(b) => b,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(fail(format!("실행 파일 --version 출력을 읽지 못했다: {e}")));
        }
    };
    if out.len() > output_limit {
        let _ = child.kill();
        let _ = child.wait();
        return Err(fail(format!(
            "실행 파일 --version 출력이 {output_limit}바이트를 넘었다"
        )));
    }
    // 출력이 닫혔으므로 곧 끝난다. 끝나지 않으면 시한까지만 기다린다.
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fail("실행 파일 --version이 끝나지 않았다".into()));
            }
        }
    };
    if !status.success() {
        return Err(fail(format!(
            "실행 파일 --version이 실패했다: {:?}",
            status.code()
        )));
    }
    let ver = String::from_utf8_lossy(&out).trim().to_owned();
    if ver.is_empty() || parse_version(&ver).is_none() {
        return Err(fail(format!(
            "실행 파일 --version 출력이 올바르지 않다: {ver:?}"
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

    #[test]
    fn hanging_version_probe_times_out_and_oversized_output_is_rejected() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("hang");
        std::fs::write(&exe, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = std::time::Instant::now();
        let res = read_binary_version_with(&exe, Duration::from_millis(300), 4096);
        assert!(res.is_err());
        assert!(started.elapsed() < Duration::from_secs(5));

        let big = tmp.path().join("big");
        std::fs::write(&big, "#!/bin/sh\nyes 0.12.2 | head -c 100000\n").unwrap();
        std::fs::set_permissions(&big, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(read_binary_version_with(&big, Duration::from_secs(5), 4096).is_err());
    }
}
