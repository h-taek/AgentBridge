//! 로그인 셸의 `which`로 하니스를 찾는다.

use std::path::PathBuf;
use std::time::Duration;

use ergane_platform::env::Program;
use tokio::process::Command;

use crate::{harness::Harness, proc};

const LIMIT: Duration = Duration::from_secs(5);

/// Finds the executable using shell initialization, so PATH changes and shell
/// wrappers can be detected. Only an executable filesystem path is accepted.
pub async fn find(harness: Harness) -> Option<Program> {
    let env = ergane_platform::env::user_env().await;
    let shell = std::env::var_os("SHELL")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "zsh".into());
    let out = proc::capture(
        Command::new(shell).env_clear().envs(env.iter()).args([
            "-i",
            "-l",
            "-c",
            &format!("which {harness}"),
        ]),
        LIMIT,
    )
    .await
    .ok()?;
    if !out.status.success() {
        return None;
    }
    absolute_executable(last_absolute_line(&String::from_utf8_lossy(&out.stdout))?)
        .map(Program::from)
}

/// 셸 시작 배너가 앞에 찍혀도 `which`의 답(마지막 절대 경로 줄)만 얻는다.
fn last_absolute_line(text: &str) -> Option<&str> {
    text.lines()
        .map(str::trim)
        .rfind(|line| line.starts_with('/'))
}

fn absolute_executable(text: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let path = PathBuf::from(text);
    let valid = path.is_absolute()
        && path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    valid.then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: which 출력 전체를 한 덩어리로 보아, 셸 시작 배너가 stdout에 찍히면 하니스를 못 찾는다.
    #[test]
    fn which_takes_last_absolute_path_line() {
        assert_eq!(
            last_absolute_line("Welcome back\nlast login: x\n/usr/local/bin/claude\n"),
            Some("/usr/local/bin/claude")
        );
        assert_eq!(last_absolute_line("banner only\nclaude not found\n"), None);
    }

    #[test]
    fn which_result_must_be_an_absolute_executable() {
        assert_eq!(
            absolute_executable("/bin/sh"),
            Some(PathBuf::from("/bin/sh"))
        );
        assert_eq!(absolute_executable("sh"), None);
        assert_eq!(absolute_executable("/bin"), None);
    }
}
