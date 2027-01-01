//! 도구(`xcrun`·`adb`·`emulator`) 실행. 인자 배열로만 부르고 셸은 거치지 않는다. 로그인 셸 환경(`env::shell_env`)으로 돌린다.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use ergane_platform::process::{Launch, Prepare};
use tokio::process::Command;

use crate::error::{AppError, AppResult, IO, TIMEOUT};

pub const SHORT: Duration = Duration::from_secs(15);
pub const LONG: Duration = Duration::from_secs(90);

pub struct Out {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

impl Out {
    pub fn success(&self) -> bool {
        self.code == 0
    }

    /// 실패하면 도구의 오류 글을 `io` 오류로 돌려준다.
    pub fn ok(self, what: &str) -> AppResult<Out> {
        if self.success() {
            return Ok(self);
        }
        let mut message = self.stderr.trim().to_string();
        if message.is_empty() {
            message = self.stdout.trim().to_string();
        }
        if message.is_empty() {
            message = format!("{what} 실패 ({})", self.code);
        }
        Err(AppError::external(IO, message))
    }
}

/// 도구를 돌릴 환경: 로그인 셸의 환경이다. 시험은 로그인 셸을 띄우지 않고 시험 프로세스의 환경을 쓴다.
pub async fn env() -> std::sync::Arc<crate::env::ShellEnv> {
    #[cfg(test)]
    {
        std::sync::Arc::new(std::env::vars().collect())
    }
    #[cfg(not(test))]
    {
        crate::env::shell_env().await
    }
}

/// 실행 파일(경로)을 로그인 셸 환경으로 한 번 돌려 끝나길 기다린다. 시한을 넘기면 죽이고 `timeout` 오류다.
pub async fn run(program: &Path, args: &[&str], limit: Duration) -> AppResult<Out> {
    let env = env().await;
    let mut command = Command::new(program);
    command
        .prepare(Launch::Child)
        .env_clear()
        .envs(env.iter())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = command.spawn()?;
    let output = tokio::time::timeout(limit, child.wait_with_output())
        .await
        .map_err(|_| {
            AppError::new(
                TIMEOUT,
                format!(
                    "{} 시간 초과",
                    program
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
                ),
            )
            .with_text(
                "tool.timeout",
                [(
                    "command",
                    program
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                )],
            )
        })??;
    Ok(Out {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code().unwrap_or(-1),
    })
}

/// 로그인 셸의 `PATH`에서 실행 파일을 찾는다. 못 찾으면 `tool-missing`이다.
pub async fn which(name: &str) -> AppResult<std::path::PathBuf> {
    let command = crate::env::tool(name).await?;
    Ok(command.as_std().get_program().into())
}
