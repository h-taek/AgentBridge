//! 시스템 git 실행. 인자 배열로만 부르고 셸은 거치지 않는다(계획 D6.1).
//!
//! - 프롬프트가 뜨면 멈추므로 `GIT_TERMINAL_PROMPT=0`, 편집기는 `GIT_EDITOR=true`, 파싱은 `LC_ALL=C`다.
//! - 읽기 명령이 인덱스를 다시 쓰면 감시가 그것을 변경으로 보고 다시 읽는 고리가 생기므로 `GIT_OPTIONAL_LOCKS=0`이다.
//! - 경로 인자는 패턴이 아니라 글자 그대로 읽는다(`GIT_LITERAL_PATHSPECS=1`).
//! - 로그인 셸 환경(PATH)으로 실행한다(`env::tool`). 시험은 앱 환경의 `git`을 쓰고 사용자 git 설정을 읽지 않는다.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use ergane_platform::process::{GIT_ARGS, Launch, Prepare};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::error::{AppError, AppResult, IO, TIMEOUT};

/// 읽기·인덱스 조작의 시한.
pub const SHORT: Duration = Duration::from_secs(30);
/// 푸시·끌어오기 같은 네트워크 명령의 시한.
pub const NETWORK: Duration = Duration::from_secs(180);
/// 커밋(훅이 오래 걸릴 수 있다)의 시한.
pub const COMMIT: Duration = Duration::from_secs(600);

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
    /// 실패하면 git의 오류 글을 `io` 오류로 돌려준다.
    pub fn ok(self, args: &[&str]) -> AppResult<Out> {
        if self.success() {
            return Ok(self);
        }
        let mut message = self.stderr.trim().to_string();
        if message.is_empty() {
            message = String::from_utf8_lossy(&self.stdout).trim().to_string();
        }
        if message.is_empty() {
            message = format!(
                "git {} 실패 ({})",
                args.first().copied().unwrap_or(""),
                self.code
            );
        }
        Err(AppError::external(IO, message).with_data(json!({ "code": self.code })))
    }
}

async fn base() -> AppResult<Command> {
    #[cfg(test)]
    {
        let mut c = Command::new("git");
        c.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com");
        Ok(c)
    }
    #[cfg(not(test))]
    {
        crate::env::tool("git").await
    }
}

/// `cwd`에서 git을 실행한다. 종료 코드가 0이 아니어도 `Out`으로 돌려준다(호출한 쪽이 판단한다).
pub async fn run_with(
    cwd: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
    limit: Duration,
) -> AppResult<Out> {
    let mut cmd = base().await?;
    cmd.current_dir(cwd)
        .args(GIT_ARGS)
        .args(["-c", "color.ui=false", "-c", "core.quotepath=off"])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .env("GIT_EDITOR", "true")
        .env("GIT_MERGE_AUTOEDIT", "no")
        .env("GCM_INTERACTIVE", "never")
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        // 새 프로세스 그룹: 앱을 끝낼 때 자식이 띄운 훅·하위 명령까지 그룹째 끝낸다(`procs`).
        .prepare(Launch::Group);
    finish(cmd, args, stdin, limit).await
}

/// 띄우고 끝나기를 기다린다. 시한을 넘기면 끝낸다.
async fn finish(
    mut cmd: Command,
    args: &[&str],
    stdin: Option<&[u8]>,
    limit: Duration,
) -> AppResult<Out> {
    let mut child = cmd.spawn().map_err(AppError::from)?;
    let _tracked = crate::procs::PROCS.track(child.id(), crate::procs::git_writes(args));
    if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let bytes = bytes.to_vec();
        tokio::spawn(async move {
            let _ = pipe.write_all(&bytes).await;
            let _ = pipe.shutdown().await;
        });
    }
    let waited = tokio::time::timeout(limit, child.wait_with_output()).await;
    match waited {
        Err(_) => Err(AppError::new(
            TIMEOUT,
            format!(
                "git {}이(가) 시한을 넘겼다",
                args.first().copied().unwrap_or("")
            ),
        )
        .with_text(
            "tool.timeout",
            [(
                "command",
                format!("git {}", args.first().copied().unwrap_or("")),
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

/// 크기를 아는 내용을 다룰 때의 시한. 느린 디스크에서도 큰 파일이 시한에 걸리지 않게 크기만큼 더 준다.
pub fn for_size(bytes: u64) -> Duration {
    SHORT + Duration::from_secs(bytes / 5_000_000)
}

/// `args`가 내는 내용(blob)의 앞 `most` 바이트. 나머지는 읽지 않고 끝낸다.
pub async fn blob_head(cwd: &Path, args: &[String], most: u64) -> AppResult<Vec<u8>> {
    let mut cmd = base().await?;
    cmd.current_dir(cwd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .prepare(Launch::Group);
    let mut child = cmd.spawn().map_err(AppError::from)?;
    let mut head = Vec::new();
    if let Some(out) = child.stdout.take() {
        out.take(most).read_to_end(&mut head).await?;
    }
    let _ = child.start_kill();
    let _ = child.wait().await;
    Ok(head)
}

/// `args`가 내는 내용(blob) 하나를 파일로 꺼낸다. 메모리에 올리지 않는다.
pub async fn blob_to(cwd: &Path, args: &[String], to: std::fs::File, size: u64) -> AppResult<()> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut cmd = base().await?;
    cmd.current_dir(cwd)
        .args(&args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::from(to))
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .prepare(Launch::Group);
    finish(cmd, &args, None, for_size(size)).await?.ok(&args)?;
    Ok(())
}

pub async fn run(cwd: &Path, args: &[&str]) -> AppResult<Out> {
    run_with(cwd, args, None, SHORT).await
}

/// 실행해서 성공이어야 하는 명령.
pub async fn run_ok(cwd: &Path, args: &[&str]) -> AppResult<Out> {
    run(cwd, args).await?.ok(args)
}
