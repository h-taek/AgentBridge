//! core 실행 파일 다루기(spec/03 2.1·2.2·12.1절): 경로 계산, 버전 읽기·비교, self-install, serve 띄우기.
//! 익스텐션 `apps/extension/src/core/coreInstall.ts`를 옮겼다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use ergane_platform::env::{HOME_VAR, home as user_home, isolated};
use ergane_platform::process::{Launch, Prepare};
use tokio::process::Command;
use tokio::sync::oneshot;

use crate::env::ShellEnv;

/// core 실행 파일의 이름.
pub const EXE: &str = if std::env::consts::EXE_SUFFIX.is_empty() {
    "ergane"
} else {
    "ergane.exe"
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallOutcome {
    Installed,
    Unchanged,
    CoreRunning,
    NewerInstalled,
    OldWindows,
}

/// core 자리. 개발 빌드는 개발 HOME의 `ergane/dev`를 쓰고 core를 `serve --dev`로 띄운다(익스텐션 F5 창과 같은 core).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// core를 띄울 때 줄 HOME.
    pub home: PathBuf,
    pub dev: bool,
    /// 저장 루트 — 설치본 `~/ergane`, 개발 `~/ergane/dev`.
    pub root: PathBuf,
    pub sock: PathBuf,
    /// 설치본 실행 파일 `~/ergane/bin/ergane`.
    pub installed_exe: PathBuf,
    /// 앱이 싣고 온 실행 파일.
    pub bundled_exe: PathBuf,
}

pub fn location(home: PathBuf, dev: bool, bundled_exe: PathBuf) -> Location {
    let installed_root = home.join("ergane");
    let root = if dev {
        installed_root.join("dev")
    } else {
        installed_root.clone()
    };
    Location {
        sock: root.join("core.sock"),
        installed_exe: installed_root.join("bin").join(EXE),
        home,
        dev,
        root,
        bundled_exe,
    }
}

/// 개발 HOME. `ERGANE_DEV_HOME`이 있으면 그것이고, 없으면 홈 폴더의 `ergane-devhome`이다(`scripts/dev-home.mjs`와 같은 규칙).
pub fn dev_home() -> Option<PathBuf> {
    dev_home_from(std::env::var_os("ERGANE_DEV_HOME"), user_home())
}

fn dev_home_from(dev_home: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    dev_home
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(home?.join("ergane-devhome")))
}

// ─── 실행 파일 부르기 ───

async fn run(
    exe: &Path,
    args: &[&str],
    env: &ShellEnv,
    limit: Duration,
) -> Result<(i32, String, String), String> {
    let what = format!("{} {}", exe.display(), args.join(" "));
    let child = Command::new(exe)
        .args(args)
        .env_clear()
        .envs(env.iter())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .prepare(Launch::Child)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("{what} 실행 실패: {e}"))?;
    let out = tokio::time::timeout(limit, child.wait_with_output())
        .await
        .map_err(|_| format!("{what}이(가) {}초 안에 끝나지 않았다", limit.as_secs()))?
        .map_err(|e| format!("{what} 실행 실패: {e}"))?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

/// 실행 파일의 `--version` 한 줄. hello에 싣는 화면 버전이다.
pub async fn read_version(exe: &Path, env: &ShellEnv) -> Result<String, String> {
    let (code, stdout, stderr) = run(exe, &["--version"], env, Duration::from_secs(5)).await?;
    let v = stdout.trim();
    if code != 0 || v.is_empty() {
        return Err(format!(
            "{} --version이 버전을 내지 않았다: {}",
            exe.display(),
            stderr.trim()
        ));
    }
    Ok(v.to_owned())
}

/// 싣고 온 실행 파일의 `self-install`(spec/03 12.1절).
pub async fn self_install(exe: &Path, env: &ShellEnv) -> Result<InstallOutcome, String> {
    let (code, stdout, stderr) = run(exe, &["self-install"], env, Duration::from_secs(60)).await?;
    match stdout.trim().lines().last().map(str::trim) {
        Some("installed") => Ok(InstallOutcome::Installed),
        Some("unchanged") => Ok(InstallOutcome::Unchanged),
        Some("core-running") => Ok(InstallOutcome::CoreRunning),
        Some("newer-installed") => Ok(InstallOutcome::NewerInstalled),
        Some("old-windows") => Ok(InstallOutcome::OldWindows),
        _ => Err(format!(
            "self-install 실패(종료 코드 {code}): {}",
            if stderr.trim().is_empty() {
                stdout.trim()
            } else {
                stderr.trim()
            }
        )),
    }
}

/// 띄운 serve. 그 serve가 끝나면 `exited`가 풀린다. 잠금을 못 잡은 serve는 바로 끝난다.
pub struct ServeHandle {
    pub exited: oneshot::Receiver<()>,
    /// 아직 프로세스를 띄우지 않았으면 기동을 취소한다(앱이 끝날 때). 띄운 뒤에는 기다리기만 그만둔다.
    pub cancel: Option<tokio::task::AbortHandle>,
}

/// 실행 파일에 줄 환경: 사용자의 환경(화면에서 띄운 앱도 PATH가 맞게)에 core 자리의 홈을 얹는다. 개발 빌드는 홈 아래에 두는 앱 데이터 폴더도
/// 함께 옮긴다.
pub fn child_env(user: &ShellEnv, home: &Path, dev: bool) -> ShellEnv {
    let mut env = user.clone();
    env.insert(HOME_VAR.into(), home.to_string_lossy().into_owned());
    if dev {
        for (name, dir) in isolated(home) {
            env.insert(name.into(), dir.to_string_lossy().into_owned());
        }
    }
    env
}

/// core 서버를 떼어(새 프로세스 묶음) 띄운다. 앱이 끝나도 core는 붙은 화면이 모두 떠난 뒤 스스로 내려간다(spec/03 2.1절).
pub fn spawn_serve(
    exe: PathBuf,
    dev: bool,
    env: impl Future<Output = ShellEnv> + Send + 'static,
) -> ServeHandle {
    let (tx, exited) = oneshot::channel();
    let task = tauri::async_runtime::spawn(async move {
        let env = env.await;
        let child = Command::new(&exe)
            .args(if dev {
                &["serve", "--dev"][..]
            } else {
                &["serve"][..]
            })
            .env_clear()
            .envs(env.iter())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .prepare(Launch::Group)
            .spawn();
        match child {
            Ok(mut child) => {
                let _ = child.wait().await;
            }
            Err(e) => tracing::warn!("core를 띄우지 못했다({}): {e}", exe.display()),
        }
        let _ = tx.send(());
    });
    ServeHandle {
        exited,
        cancel: Some(task.inner().abort_handle()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 개발 앱이 F5 창과 다른 core 루트(설치본 ~/ergane 등)에 붙거나, 개발 core가 설치본 실행 파일 자리를 쓴다.
    #[test]
    fn dev_location_shares_the_extension_dev_core() {
        let home = dev_home_from(None, Some("/Users/x".into())).unwrap();
        let loc = location(home, true, "/app/bin/ergane".into());
        assert_eq!(
            loc.sock,
            Path::new("/Users/x/ergane-devhome/ergane/dev/core.sock")
        );
        assert_eq!(
            loc.installed_exe,
            Path::new("/Users/x/ergane-devhome/ergane/bin").join(EXE)
        );
        let release = location("/Users/x".into(), false, "/app/bin/ergane".into());
        assert_eq!(release.sock, Path::new("/Users/x/ergane/core.sock"));
    }

    // 잡는 결함: 개발 HOME 규칙이 개발 실행 · 검사 CLI(`scripts/dev-home.mjs`)와 달라 앱과 CLI가 서로 다른 core를 본다.
    #[test]
    fn dev_home_follows_the_shared_rule() {
        let home = || Some(PathBuf::from("/Users/x"));
        for (given, want) in [
            (Some("/dev/home"), "/dev/home"),
            (Some(""), "/Users/x/ergane-devhome"),
            (None, "/Users/x/ergane-devhome"),
        ] {
            assert_eq!(
                dev_home_from(given.map(Into::into), home()),
                Some(want.into())
            );
        }
        assert_eq!(dev_home_from(None, None), None);
    }

    // 잡는 결함: 로그인 셸이 HOME을 바꾸면(셸 설정의 export HOME) self-install·serve가 앱이 붙는 소켓과 다른 HOME에 core를
    // 깔고 띄워, 앱은 영영 붙지 못한다.
    #[test]
    fn child_processes_get_the_core_home_and_the_shell_path() {
        let shell = ShellEnv::from([
            (HOME_VAR.into(), "/from/shell".into()),
            ("PATH".into(), "/opt/homebrew/bin:/usr/bin".into()),
        ]);
        let env = child_env(&shell, Path::new("/Users/x"), false);
        assert_eq!(env[HOME_VAR], "/Users/x");
        assert_eq!(env["PATH"], "/opt/homebrew/bin:/usr/bin");
    }
}
