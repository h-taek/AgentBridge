use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;

use super::{Env, Program};

pub const HOME_VAR: &str = "HOME";

/// 시한을 넘긴 셸에 SIGTERM을 보낸 뒤 SIGKILL까지.
const STOP_GRACE: Duration = Duration::from_secs(1);

pub fn key(name: &str) -> String {
    name.to_owned()
}

pub async fn read(limit: Duration) -> Option<Env> {
    let shell = std::env::var_os("SHELL")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| OsString::from("zsh"));
    login_env(&shell, limit).await
}

async fn login_env(shell: &OsStr, limit: Duration) -> Option<Env> {
    let mut child = Command::new(shell)
        .args(["-i", "-l", "-c", "env"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let mut out = Vec::new();
    let done = tokio::time::timeout(limit, async {
        stdout.read_to_end(&mut out).await?;
        child.wait().await
    })
    .await;
    let Ok(done) = done else {
        tokio::spawn(async move { crate::process::stop(&mut child, STOP_GRACE).await });
        return None;
    };
    done.ok()?
        .success()
        .then(|| parse(&String::from_utf8_lossy(&out)))
}

/// `이름=값` 줄만 취하고(첫 `=`에서만 가른다) 셸 시작 배너 같은 줄은 버린다.
fn parse(output: &str) -> Env {
    output
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| !key.is_empty())
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

pub fn find(name: &str, path: &str, _env: &Env) -> Option<PathBuf> {
    path.split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(name))
        .find(|file| {
            file.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

pub fn resolve(file: &Path, _env: &Env) -> Program {
    Program {
        exe: file.to_path_buf(),
        lead: Vec::new(),
    }
}

pub fn isolated(home: &Path) -> Vec<(&'static str, PathBuf)> {
    vec![("HOME", home.to_path_buf())]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// 인자(-i -l -c env)를 무시하고 `body`를 실행하는 가짜 셸.
    fn fake_shell(dir: &Path, body: &str) -> OsString {
        let path = dir.join("fake-shell");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.into()
    }

    // 잡는 결함: 셸 설정이 깨졌거나(비정상 종료) 멈췄을(시한 초과) 때 그 출력을 환경으로 쓰거나 오래 멈춘다.
    #[tokio::test]
    async fn a_failing_or_hanging_shell_gives_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let failing = fake_shell(dir.path(), "echo PATH=/from/shell\nexit 3");
        assert_eq!(login_env(&failing, Duration::from_secs(5)).await, None);

        let hanging = fake_shell(dir.path(), "exec sleep 30");
        let started = Instant::now();
        assert_eq!(login_env(&hanging, Duration::from_millis(200)).await, None);
        assert!(started.elapsed() < Duration::from_secs(5));

        let missing = dir.path().join("no-such-shell");
        assert_eq!(
            login_env(missing.as_os_str(), Duration::from_secs(5)).await,
            None
        );
    }

    // 잡는 결함: 셸이 정상이어도 배너 줄이나 `=`가 든 값 때문에 환경이 틀리게 읽힌다.
    #[tokio::test]
    async fn login_shell_output_becomes_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        let shell = fake_shell(
            dir.path(),
            "echo 'Welcome back'\necho PATH=/opt/homebrew/bin:/usr/bin\necho OPTS=a=b\necho =bad",
        );
        assert_eq!(
            login_env(&shell, Duration::from_secs(5)).await,
            Some(Env::from([
                ("PATH".into(), "/opt/homebrew/bin:/usr/bin".into()),
                ("OPTS".into(), "a=b".into()),
            ]))
        );
    }

    // 잡는 결함: 값이 UTF-8이 아닌 환경 변수가 하나만 있어도 이 프로세스의 환경을 읽다가 패닉한다.
    #[test]
    fn process_environment_tolerates_non_utf8_values() {
        use std::os::unix::ffi::OsStringExt;
        let odd = (OsString::from("ODD"), OsString::from_vec(vec![b'a', 0xff]));
        let env = super::super::process_env([odd].into_iter());
        assert_eq!(env["ODD"], "a\u{fffd}");
    }

    // 잡는 결함: 실행 권한 없는 파일이나 폴더를 도구로 잡거나, PATH 앞쪽 폴더를 건너뛴다.
    #[test]
    fn lookup_takes_the_first_executable_file_on_path() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        std::fs::write(first.path().join("gh"), "").unwrap();
        std::fs::create_dir(first.path().join("git")).unwrap();
        let exe = second.path().join("gh");
        std::fs::write(&exe, "").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}::{}", first.path().display(), second.path().display());
        let env = Env::from([("PATH".into(), path)]);

        let found = |name| super::super::find(name, &env).map(|p| p.exe);
        assert_eq!(found("gh"), Some(exe));
        assert_eq!(found("git"), None);
        assert_eq!(found("adb"), None);
    }
}
