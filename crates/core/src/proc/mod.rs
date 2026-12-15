//! Bounded child process execution and line-oriented protocols.

use std::io;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::error::CoreError;
use crate::registry::{BoxFuture, Registry};

pub fn register(_r: &mut Registry) {}

#[derive(Clone, Copy)]
pub enum TimeoutSignal {
    Terminate,
    Kill,
}

async fn stop(mut child: Child, signal: TimeoutSignal) {
    if matches!(signal, TimeoutSignal::Terminate) {
        if let Some(pid) = child.id() {
            // SAFETY: the owned, unreaped child supplies the PID.
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
        }
        if tokio::time::timeout(Duration::from_secs(1), child.wait())
            .await
            .is_ok()
        {
            return;
        }
    }
    let _ = child.kill().await;
}

pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub async fn capture(command: &mut Command, limit: Duration) -> Result<Output, CoreError> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let mut out = Vec::new();
    let mut err = Vec::new();
    use tokio::io::AsyncReadExt;
    match tokio::time::timeout(limit, async {
        let (status, _, _) = tokio::try_join!(
            child.wait(),
            stdout.read_to_end(&mut out),
            stderr.read_to_end(&mut err)
        )?;
        Ok::<_, io::Error>(Output {
            status,
            stdout: out,
            stderr: err,
        })
    })
    .await
    {
        Ok(result) => Ok(result?),
        Err(_) => {
            tokio::spawn(stop(child, TimeoutSignal::Terminate));
            Err(timeout_error(limit))
        }
    }
}

pub struct LineIo {
    input: Option<ChildStdin>,
    output: Lines<BufReader<ChildStdout>>,
}

impl LineIo {
    pub async fn send_json(&mut self, value: &Value) -> Result<(), CoreError> {
        let input = self
            .input
            .as_mut()
            .ok_or_else(|| CoreError::failed("표준 입력이 닫혔다"))?;
        let mut bytes = serde_json::to_vec(value)?;
        bytes.push(b'\n');
        input.write_all(&bytes).await?;
        Ok(())
    }

    pub fn close_input(&mut self) {
        self.input = None;
    }

    pub async fn next_line(&mut self) -> Result<Option<String>, CoreError> {
        Ok(self.output.next_line().await?)
    }
}

pub async fn line_session<T>(
    command: &mut Command,
    limit: Duration,
    exchange: impl for<'a> FnOnce(&'a mut LineIo) -> BoxFuture<'a, Result<T, CoreError>>,
) -> Result<T, CoreError> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut lines = LineIo {
        input: child.stdin.take(),
        output: BufReader::new(child.stdout.take().expect("piped stdout")).lines(),
    };
    let result = tokio::time::timeout(limit, exchange(&mut lines)).await;
    drop(lines);
    tokio::spawn(async move {
        if let Ok(Ok(_)) = tokio::time::timeout(Duration::from_millis(300), child.wait()).await {
            return;
        }
        stop(child, TimeoutSignal::Terminate).await;
    });
    result.map_err(|_| timeout_error(limit))?
}

/// Discards output, including any credentials a child might print.
pub async fn run_quiet(
    command: &mut Command,
    input: Option<&Value>,
    limit: Duration,
    signal: TimeoutSignal,
) -> Result<(), CoreError> {
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let result = tokio::time::timeout(limit, async {
        if let Some(value) = input {
            let mut stdin = child.stdin.take().expect("piped stdin");
            let mut bytes = serde_json::to_vec(value)?;
            bytes.push(b'\n');
            stdin.write_all(&bytes).await?;
        }
        let status = child.wait().await?;
        if !status.success() {
            return Err(CoreError::failed(format!("명령 실패 ({status})")));
        }
        Ok(())
    })
    .await;
    match result {
        Ok(result) => result,
        Err(_) => {
            stop(child, signal).await;
            Err(timeout_error(limit))
        }
    }
}

pub(crate) fn timeout_error(limit: Duration) -> CoreError {
    CoreError::failed(format!("{}초 시간 초과", limit.as_secs()))
}
