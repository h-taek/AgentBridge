//! Bounded child process execution and line-oriented protocols.

use std::io;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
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

const MAX_OUTPUT_BYTES: usize = 1024 * 1024;
const MAX_LINE_BYTES: usize = 1024 * 1024;

async fn read_capture(
    mut pipe: impl AsyncRead + Unpin,
    total: &AtomicUsize,
) -> Result<Vec<u8>, CoreError> {
    let mut output = Vec::new();
    let mut buffer = vec![0; 8192];
    loop {
        let read = pipe.read(&mut buffer).await?;
        if read == 0 {
            return Ok(output);
        }
        if total.fetch_add(read, Ordering::Relaxed) + read > MAX_OUTPUT_BYTES {
            return Err(output_limit());
        }
        output.extend_from_slice(&buffer[..read]);
    }
}

fn output_limit() -> CoreError {
    CoreError::failed("프로세스 출력이 1 MiB를 넘었다")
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
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let total = AtomicUsize::new(0);
    let result = tokio::time::timeout(limit, async {
        let wait = async { child.wait().await.map_err(CoreError::from) };
        let (status, stdout, stderr) = tokio::try_join!(
            wait,
            read_capture(stdout, &total),
            read_capture(stderr, &total)
        )?;
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    })
    .await
    .unwrap_or_else(|_| Err(timeout_error(limit)));
    if result.is_err() {
        tokio::spawn(stop(child, TimeoutSignal::Terminate));
    }
    result
}

pub struct LineIo {
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    line: Vec<u8>,
    remaining: usize,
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
        loop {
            let chunk = self.output.fill_buf().await?;
            if chunk.is_empty() {
                if self.line.is_empty() {
                    return Ok(None);
                }
                break;
            }
            let newline = chunk.iter().position(|byte| *byte == b'\n');
            let bytes = newline.map_or(chunk.len(), |position| position + 1);
            let content = newline.unwrap_or(bytes);
            if self.line.len() + content > MAX_LINE_BYTES {
                return Err(CoreError::failed("프로세스 출력 한 줄이 1 MiB를 넘었다"));
            }
            if bytes > self.remaining {
                return Err(output_limit());
            }
            self.remaining -= bytes;
            self.line.extend_from_slice(&chunk[..content]);
            std::pin::Pin::new(&mut self.output).consume(bytes);
            if newline.is_some() {
                if self.line.last() == Some(&b'\r') {
                    self.line.pop();
                }
                break;
            }
        }
        let line = String::from_utf8(std::mem::take(&mut self.line))
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.utf8_error()))?;
        Ok(Some(line))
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
        output: BufReader::new(child.stdout.take().expect("piped stdout")),
        line: Vec::new(),
        remaining: MAX_OUTPUT_BYTES,
    };
    let result = tokio::time::timeout(limit, exchange(&mut lines)).await;
    drop(lines);
    let result = result.unwrap_or_else(|_| Err(timeout_error(limit)));
    let clean = result.is_ok();
    tokio::spawn(async move {
        if clean
            && let Ok(Ok(_)) = tokio::time::timeout(Duration::from_millis(300), child.wait()).await
        {
            return;
        }
        stop(child, TimeoutSignal::Terminate).await;
    });
    result
}

pub(crate) enum QuietError {
    Spawn(io::Error),
    Failed(CoreError),
    TimedOut(Duration),
}

impl From<QuietError> for CoreError {
    fn from(error: QuietError) -> Self {
        match error {
            QuietError::Spawn(error) => error.into(),
            QuietError::Failed(error) => error,
            QuietError::TimedOut(limit) => timeout_error(limit),
        }
    }
}

/// Discards output, including any credentials a child might print.
pub async fn run_quiet(
    command: &mut Command,
    input: Option<&Value>,
    limit: Duration,
    signal: TimeoutSignal,
) -> Result<(), CoreError> {
    run_quiet_classified(command, input, limit, signal)
        .await
        .map_err(CoreError::from)
}

pub(crate) async fn run_quiet_classified(
    command: &mut Command,
    input: Option<&Value>,
    limit: Duration,
    signal: TimeoutSignal,
) -> Result<(), QuietError> {
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(QuietError::Spawn)?;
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
        Ok(result) => result.map_err(QuietError::Failed),
        Err(_) => {
            stop(child, signal).await;
            Err(QuietError::TimedOut(limit))
        }
    }
}

pub(crate) fn timeout_error(limit: Duration) -> CoreError {
    CoreError::failed(format!("{}초 시간 초과", limit.as_secs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: usize = 1024 * 1024;
    const LIMIT: Duration = Duration::from_secs(5);

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[tokio::test]
    async fn capture_bounds_combined_stdout_and_stderr() {
        for (extra, rejected) in [(0, false), (1, true)] {
            let script = format!(
                "/usr/bin/head -c {} /dev/zero; /usr/bin/head -c {} /dev/zero >&2",
                MIB / 2,
                MIB / 2 + extra
            );
            match capture(&mut shell(&script), LIMIT).await {
                Err(err) if rejected => assert!(err.message.contains("1 MiB"), "{err}"),
                Ok(output) if !rejected => {
                    assert_eq!(output.stdout.len() + output.stderr.len(), MIB)
                }
                Ok(_) => panic!("combined output crossed the 1 MiB cap"),
                Err(err) => panic!("{err}"),
            }
        }
    }

    #[tokio::test]
    async fn line_session_bounds_one_unterminated_line() {
        let script = format!("exec /usr/bin/head -c {} /dev/zero", MIB + 1);
        let result = line_session(&mut shell(&script), LIMIT, |io| Box::pin(io.next_line())).await;
        assert!(result.is_err_and(|err| err.message.contains("1 MiB")));
    }

    #[tokio::test]
    async fn line_session_bounds_total_bytes_across_lines() {
        let script = format!(
            "for i in 1 2; do /usr/bin/head -c {} /dev/zero; printf '\\n'; done; printf '\\n'",
            MIB / 2 - 1
        );
        let result = line_session(&mut shell(&script), LIMIT, |io| {
            Box::pin(async move {
                assert_eq!(io.next_line().await?.unwrap().len(), MIB / 2 - 1);
                assert_eq!(io.next_line().await?.unwrap().len(), MIB / 2 - 1);
                io.next_line().await
            })
        })
        .await;
        assert!(result.is_err_and(|err| err.message.contains("1 MiB")));
    }
}
