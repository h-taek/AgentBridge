//! 시스템 `gh` 실행. 인자 배열로만 부르고 셸은 거치지 않는다(계획 D7).
//!
//! - 프롬프트가 뜨면 멈추므로 `GH_PROMPT_DISABLED=1`이다. 색·진행 표시·업데이트 알림·페이저는 끈다.
//! - 로그인 셸 환경(PATH)으로 실행한다(`env::tool`). 시험은 `Gh::with_bin`으로 가짜 실행 파일을 넣는다.
//! - 인증은 사용자의 `gh` 로그인을 그대로 쓴다. 이 모듈은 토큰을 읽지도 저장하지도 않는다.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use ergane_platform::process::{Launch, Prepare};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::error::{AppError, AppResult, IO, TIMEOUT};

/// 읽기의 시한.
pub const SHORT: Duration = Duration::from_secs(30);
/// 병합·체크아웃처럼 네트워크와 git을 함께 쓰는 명령의 시한.
pub const LONG: Duration = Duration::from_secs(180);

pub struct Out {
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub code: i32,
}

impl Out {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn success(&self) -> bool {
        self.code == 0
    }

    /// 실패하면 `gh`의 오류 글을 `io` 오류로 돌려준다.
    pub fn ok(self, args: &[&str]) -> AppResult<Out> {
        if self.success() {
            return Ok(self);
        }
        Err(self.failure(args))
    }

    pub fn failure(&self, args: &[&str]) -> AppError {
        let mut message = self.stderr.trim().to_string();
        if message.is_empty() {
            message = String::from_utf8_lossy(&self.stdout).trim().to_string();
        }
        if message.is_empty() {
            message = format!(
                "gh {} 실패 ({})",
                args.first().copied().unwrap_or(""),
                self.code
            );
        }
        AppError::external(IO, message).with_data(serde_json::json!({ "code": self.code }))
    }
}

#[derive(Clone, Default)]
pub struct Gh {
    /// 시험이 넣는 실행 파일. 없으면 로그인 셸 환경에서 `gh`를 찾는다.
    bin: Option<PathBuf>,
}

impl Gh {
    pub fn system() -> Self {
        Self::default()
    }

    /// 부르는 시험은 macOS에서만 돈다.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn with_bin(bin: PathBuf) -> Self {
        Self { bin: Some(bin) }
    }

    async fn command(&self) -> AppResult<Command> {
        match &self.bin {
            Some(bin) => Ok(Command::new(bin)),
            None => crate::env::tool("gh").await,
        }
    }

    /// `gh`를 실행한다. 종료 코드가 0이 아니어도 `Out`으로 돌려준다(호출한 쪽이 판단한다).
    pub async fn run_with(
        &self,
        args: &[&str],
        stdin: Option<&[u8]>,
        limit: Duration,
    ) -> AppResult<Out> {
        self.run_in(None, args, stdin, limit).await
    }

    /// `cwd`에서 실행한다. `gh`가 그 폴더에서 git을 돌리는 명령(체크아웃)용이다.
    pub async fn run_in(
        &self,
        cwd: Option<&str>,
        args: &[&str],
        stdin: Option<&[u8]>,
        limit: Duration,
    ) -> AppResult<Out> {
        let mut cmd = self.command().await?;
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        cmd.args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GH_SPINNER_DISABLED", "1")
            .env("GH_PAGER", "cat")
            .env("NO_COLOR", "1")
            .env("CLICOLOR", "0")
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            // 새 프로세스 그룹: 앱을 끝낼 때 `gh`가 띄운 git까지 그룹째 끝낸다(`procs`).
            .prepare(Launch::Group);
        let mut child = cmd.spawn().map_err(AppError::from)?;
        let _tracked = crate::procs::PROCS.track(child.id(), crate::procs::gh_writes(args));
        if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
            let bytes = bytes.to_vec();
            tokio::spawn(async move {
                let _ = pipe.write_all(&bytes).await;
                let _ = pipe.shutdown().await;
            });
        }
        match tokio::time::timeout(limit, child.wait_with_output()).await {
            Err(_) => Err(AppError::new(
                TIMEOUT,
                format!(
                    "gh {}이(가) 시한을 넘겼다",
                    args.first().copied().unwrap_or("")
                ),
            )
            .with_text(
                "tool.timeout",
                [(
                    "command",
                    format!("gh {}", args.first().copied().unwrap_or("")),
                )],
            )),
            Ok(Err(e)) => Err(AppError::from(e)),
            Ok(Ok(o)) => Ok(Out {
                stdout: o.stdout,
                stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
                code: o.status.code().unwrap_or(-1),
            }),
        }
    }

    pub async fn run(&self, args: &[&str]) -> AppResult<Out> {
        self.run_with(args, None, SHORT).await
    }
}
