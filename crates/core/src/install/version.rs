//! 실행 파일의 버전 조회(spec/03 12.1절).

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ergane_platform::process::{Launch, Prepare as _};

use ergane_shared::version::is_version;

use crate::error::CoreError;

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
        .prepare(Launch::Child)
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
    if ver.is_empty() || !is_version(&ver) {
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
