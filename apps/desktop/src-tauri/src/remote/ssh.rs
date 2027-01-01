//! 시스템 `ssh` 다루기(spec/03 14.1절): 호스트마다 마스터 연결 하나, 그 위에 얹는 원격 명령과 포워딩.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use ergane_platform::process::{Launch, Prepare};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};

use super::askpass;
use crate::env::ShellEnv;
use crate::error::{AppError, AppResult, IO, UNAVAILABLE};

const STDERR_LIMIT: u64 = 64 * 1024;

/// `ssh`를 부르는 방법.
#[derive(Clone)]
pub struct Program {
    pub exe: PathBuf,
    /// `-F`로 줄 설정 파일(개발 · 시험). 없으면 `ssh`가 사용자의 것을 읽는다.
    pub config: Option<PathBuf>,
    /// 없으면 로그인 셸의 환경을 쓴다.
    pub env: Option<Arc<ShellEnv>>,
    /// `ssh`가 물음에 부를 프로그램(이 앱의 실행 파일).
    pub askpass: PathBuf,
}

/// 호스트 하나의 소켓 폴더. 앱이 끝나거나 호스트를 놓을 때 지운다. Unix 소켓 경로는 104바이트를 넘지 못해 짧은 곳에 둔다.
pub struct SocketDir(PathBuf);

impl SocketDir {
    pub fn new() -> std::io::Result<SocketDir> {
        let dir = crate::platform::process::short_temp_dir()
            .join(format!("ab-{}", ergane_platform::random::hex(6)?));
        ergane_platform::fs::private_dir(&dir)?;
        Ok(SocketDir(dir))
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for SocketDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 도는 마스터 연결. 버리면 `ssh`를 죽인다.
pub struct Master {
    exe: PathBuf,
    env: Arc<ShellEnv>,
    host: String,
    control: PathBuf,
    child: Child,
    stderr: tokio::task::JoinHandle<String>,
}

/// 마스터가 붙지 못한 이유(표준 오류).
pub struct Refused(pub String);

impl Master {
    /// 붙을 때까지 기다린다(사용자가 비밀번호를 넣는 시간도 든다).
    pub async fn start(
        program: &Program,
        host: &str,
        dir: &SocketDir,
    ) -> AppResult<Result<Master, Refused>> {
        let env = match &program.env {
            Some(e) => e.clone(),
            None => crate::env::shell_env().await,
        };
        let control = dir.path("c");
        let _ = std::fs::remove_file(&control);
        let mut c = Command::new(&program.exe);
        if let Some(f) = &program.config {
            c.arg("-F").arg(f);
        }
        c.args(["-N", "-M", "-S"]).arg(&control);
        for o in [
            "ControlPersist=no",
            "ConnectTimeout=15",
            "ServerAliveInterval=5",
            "ServerAliveCountMax=3",
            "StrictHostKeyChecking=ask",
            // 사용자가 터미널용으로 적어 둔 것이 이 연결을 막거나 겹치지 않게 한다.
            "RemoteCommand=none",
            "RequestTTY=no",
            "PermitLocalCommand=no",
            "ClearAllForwardings=yes",
        ] {
            c.args(["-o", o]);
        }
        c.args(["--", host])
            .env_clear()
            .envs(env.iter())
            .env("LC_ALL", "C")
            .env("SSH_ASKPASS", &program.askpass)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env(askpass::ENV, dir.path("a"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .prepare(Launch::Child)
            .kill_on_drop(true);
        let mut child = c.spawn()?;
        let err = child.stderr.take();
        let stderr = tokio::spawn(async move {
            let mut buf = vec![];
            if let Some(mut e) = err {
                let _ = (&mut e).take(STDERR_LIMIT).read_to_end(&mut buf).await;
                // 뒤를 계속 비워 `ssh`가 막히지 않게 한다.
                let _ = tokio::io::copy(&mut e, &mut tokio::io::sink()).await;
            }
            String::from_utf8_lossy(&buf).into_owned()
        });
        loop {
            if control.exists() {
                break;
            }
            if child.try_wait()?.is_some() {
                return Ok(Err(Refused(stderr.await.unwrap_or_default())));
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        Ok(Ok(Master {
            exe: program.exe.clone(),
            env,
            host: host.to_owned(),
            control,
            child,
            stderr,
        }))
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    pub fn has_ended(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// 마스터에 얹는 `ssh`. 사용자의 설정은 다시 읽지 않는다(설정의 포워딩이 거듭 걸리지 않게).
    fn mux(&self, args: &[&str]) -> Command {
        let mut c = Command::new(&self.exe);
        c.args(["-F", "/dev/null", "-S"])
            .arg(&self.control)
            .args(["-o", "BatchMode=yes"])
            .args(args)
            .env_clear()
            .envs(self.env.iter())
            .env("LC_ALL", "C")
            .prepare(Launch::Child)
            .kill_on_drop(true);
        c
    }

    /// 원격에서 sh 스크립트를 돌린다. 사용자의 셸 문법을 타지 않게 표준 입력으로 넘긴다. `(성공, 표준 출력, 표준 오류)`.
    pub async fn sh(&self, script: &str) -> AppResult<(bool, String, String)> {
        let mut child = self
            .mux(&["--", &self.host, "/bin/sh", "-s"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut i) = child.stdin.take() {
            i.write_all(script.as_bytes()).await?;
        }
        let out = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output())
            .await
            .map_err(|_| AppError::new(UNAVAILABLE, "원격 명령이 끝나지 않는다"))??;
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        Ok((out.status.success(), text(&out.stdout), text(&out.stderr)))
    }

    /// 이 기기의 `from`을 원격의 `to`로 잇는다(소켓 경로나 `호스트:포트`).
    pub async fn forward(&self, from: &str, to: &str) -> AppResult<()> {
        self.control_forward("forward", from, to).await
    }

    pub async fn unforward(&self, from: &str, to: &str) -> AppResult<()> {
        self.control_forward("cancel", from, to).await
    }

    async fn control_forward(&self, op: &str, from: &str, to: &str) -> AppResult<()> {
        let spec = format!("{from}:{to}");
        let out = self
            .mux(&["-O", op, "-L", &spec, "--", &self.host])
            .stdin(Stdio::null())
            .output()
            .await?;
        if out.status.success() {
            return Ok(());
        }
        let e = String::from_utf8_lossy(&out.stderr).into_owned();
        Err(AppError::new(IO, format!("포워딩하지 못했다: {e}")))
    }
}

impl Drop for Master {
    fn drop(&mut self) {
        self.stderr.abort();
        let _ = std::fs::remove_file(&self.control);
    }
}

/// 기본 설정 파일 자리.
pub fn user_config(home: &Path) -> PathBuf {
    home.join(".ssh/config")
}
