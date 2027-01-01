//! 시스템 `ssh` 다루기(spec/03 14.1절): 호스트마다 하나를 띄워 원격의 `ergane relay`를 돌리고, 그 표준 입출력에 통로를 싣는다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ergane_platform::ipc::Endpoint;
use ergane_platform::process::{Launch, Prepare};
use ergane_shared::relay::{Greeting, Hello, Mux, greeting};
use tokio::io::{AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::watch;

use super::askpass;
use crate::env::ShellEnv;
use crate::error::{AppError, AppResult, UNAVAILABLE};
use crate::platform::process::{askpass_env, terminate};

const STDERR_LIMIT: u64 = 64 * 1024;

/// `ssh`를 부르는 방법.
#[derive(Clone)]
pub struct Program {
    pub exe: PathBuf,
    /// 맨 앞에 둘 인자(개발 · 시험의 설정 파일).
    pub args: Vec<OsString>,
    /// 없으면 로그인 셸의 환경을 쓴다.
    pub env: Option<Arc<ShellEnv>>,
    /// `ssh`가 물음에 부를 프로그램(이 앱의 실행 파일).
    pub askpass: PathBuf,
}

/// 중계와 이어진 `ssh`. 버리면 끝낸다.
pub struct Ssh {
    pub mux: Mux,
    child: Mutex<Child>,
}

/// 중계와 이어지지 못한 이유.
pub enum Failed {
    /// `ssh`가 붙지 못했다(표준 오류).
    Ssh(String),
    /// 그 명령이 원격에 없다.
    NoCommand,
    /// 중계 규약이 다르거나 중계가 없는 버전이다.
    Version,
}

impl Ssh {
    /// 원격에서 `command`를 돌리고 첫 줄을 받는다. `limit`은 첫 줄을 기다리는 시간이고, 답을 기다리는 물음(`asking`)이 있는 동안은
    /// 세지 않는다.
    pub async fn start(
        program: &Program,
        host: &str,
        command: &str,
        asks: &Endpoint,
        asking: watch::Receiver<usize>,
        limit: Duration,
    ) -> AppResult<Result<(Ssh, Hello), Failed>> {
        let env = match &program.env {
            Some(e) => e.clone(),
            None => crate::env::shell_env().await,
        };
        let mut c = Command::new(&program.exe);
        c.args(&program.args).arg("-T");
        for o in [
            "ConnectTimeout=15",
            "ServerAliveInterval=5",
            "ServerAliveCountMax=3",
            "StrictHostKeyChecking=ask",
            // 사용자가 터미널용으로 적어 둔 것이 이 연결을 막거나 겹치지 않게 한다.
            "ControlMaster=no",
            "ControlPath=none",
            "RemoteCommand=none",
            "PermitLocalCommand=no",
            "ClearAllForwardings=yes",
        ] {
            c.args(["-o", o]);
        }
        c.args(["--", host, command])
            .env_clear()
            .envs(env.iter())
            .envs(askpass_env(
                &program.askpass,
                env.get("PATH").map(String::as_str),
            ))
            .env("LC_ALL", "C")
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env(askpass::ENV, asks.name())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .prepare(Launch::Child)
            .kill_on_drop(true);
        let mut child = c.spawn()?;
        let (Some(to), Some(from), Some(mut err)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(AppError::new(UNAVAILABLE, "ssh의 입출력이 없다"));
        };
        let stderr = tokio::spawn(async move {
            let mut buf = vec![];
            let _ = (&mut err).take(STDERR_LIMIT).read_to_end(&mut buf).await;
            // 뒤를 계속 비워 `ssh`가 막히지 않게 한다.
            let _ = tokio::io::copy(&mut err, &mut tokio::io::sink()).await;
            String::from_utf8_lossy(&buf).into_owned()
        });
        let mut from = BufReader::new(from);
        let first = tokio::select! {
            r = greeting(&mut from) => r?,
            () = unanswered(asking, limit) => {
                return Ok(Err(Failed::Ssh("원격이 답하지 않는다".into())));
            }
        };
        match first {
            Some(Greeting::Hello(hello)) => {
                let ssh = Ssh {
                    mux: Mux::attach(from, to),
                    child: Mutex::new(child),
                };
                Ok(Ok((ssh, hello)))
            }
            Some(Greeting::Other) => Ok(Err(Failed::Version)),
            None => Ok(Err(match child.wait().await?.code() {
                Some(0) => Failed::Version,
                Some(255) | None => Failed::Ssh(stderr.await.unwrap_or_default()),
                Some(_) => Failed::NoCommand,
            })),
        }
    }
}

/// 물음 없이 `limit`이 지날 때까지 기다린다.
async fn unanswered(mut asking: watch::Receiver<usize>, limit: Duration) {
    loop {
        let _ = asking.wait_for(|n| *n == 0).await;
        tokio::select! {
            () = tokio::time::sleep(limit) => return,
            Ok(_) = asking.wait_for(|n| *n > 0) => {}
        }
    }
}

impl Ssh {
    /// 끝낸다. 통로도 모두 닫힌다.
    pub fn end(&self) {
        self.mux.close();
        let mut child = self.child.lock().expect("ssh");
        // 이미 끝난 것이면 그 번호는 다른 프로세스의 것일 수 있다.
        if let (Ok(None), Some(pid)) = (child.try_wait(), child.id()) {
            terminate(pid);
        }
    }
}

impl Drop for Ssh {
    fn drop(&mut self) {
        self.end();
    }
}

/// 기본 설정 파일 자리.
pub fn user_config(home: &Path) -> PathBuf {
    home.join(".ssh/config")
}
