//! 로그인 셸 환경(계획 4.6절). Finder로 띄운 앱은 셸 설정의 PATH를 물려받지 못해 `git`·`gh`·`xcrun`·`adb`를 못 찾는다.
//! 그래서 처음 쓸 때 로그인 셸(`$SHELL -i -l -c env`, 없으면 zsh, 5초 시한)에서 환경을 읽어 그 도구들의 실행에 쓴다.
//! 셸이 실패하거나 시한을 넘기면 앱 자신의 환경으로 돌린다. 읽은 환경은 60초 동안 다시 쓰고 그 뒤 필요할 때 다시 읽는다.
//! core의 `env_probe`와 같은 규칙이지만 코드는 공유하지 않는다.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Runtime, ipc::Invoke};
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::error::{AppError, AppResult};

pub type ShellEnv = BTreeMap<String, String>;

const SHELL_LIMIT: Duration = Duration::from_secs(5);
const REUSE_FOR: Duration = Duration::from_secs(60);

static CACHE: LazyLock<EnvCache> = LazyLock::new(EnvCache::default);

/// 읽은 환경. `from_shell`이 거짓이면 로그인 셸에서 못 읽어 앱 환경으로 돌린 것이다.
struct Fetched {
    env: ShellEnv,
    from_shell: bool,
}

/// 읽은 환경과 읽은 시각. 읽는 동안 들어온 다른 호출은 기다렸다가 같은 결과를 받는다.
/// 셸에서 읽은 것만 60초 쓴다 — 앱 환경으로 돌린 것을 담아 두면 셸이 나아진 뒤에도 한참 PATH 없이 지낸다.
#[derive(Default)]
struct EnvCache {
    entry: Mutex<Option<(Instant, Arc<ShellEnv>)>>,
}

impl EnvCache {
    async fn get<Fut: Future<Output = Fetched>>(
        &self,
        now: impl Fn() -> Instant,
        read: impl FnOnce() -> Fut,
    ) -> Arc<ShellEnv> {
        let mut entry = self.entry.lock().await;
        if let Some((read_at, env)) = entry.as_ref()
            && now().saturating_duration_since(*read_at) < REUSE_FOR
        {
            return Arc::clone(env);
        }
        let fetched = read().await;
        let env = Arc::new(fetched.env);
        *entry = fetched.from_shell.then(|| (now(), Arc::clone(&env)));
        env
    }
}

/// `env` 출력을 읽는다. `이름=값` 줄만 취하고(값에 `=`가 있어도 첫 `=`에서만 가른다) 셸 시작 배너 같은 줄은 버린다.
fn parse_env(output: &str) -> ShellEnv {
    output
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| !key.is_empty())
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

/// 값이 UTF-8이 아닌 변수가 있어도 패닉하지 않게 깨진 글자를 바꿔 읽는다.
fn env_from(vars: impl Iterator<Item = (OsString, OsString)>) -> ShellEnv {
    vars.map(|(key, value)| {
        (
            key.to_string_lossy().into_owned(),
            value.to_string_lossy().into_owned(),
        )
    })
    .collect()
}

fn app_env() -> ShellEnv {
    env_from(std::env::vars_os())
}

async fn read_login_env(shell: &OsStr, limit: Duration) -> Option<ShellEnv> {
    let child = Command::new(shell)
        .args(["-i", "-l", "-c", "env"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    // 시한을 넘기면 기다리던 future와 함께 child가 버려지고, kill_on_drop이 셸을 죽인다.
    let output = tokio::time::timeout(limit, child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    // 0으로 끝나도 환경 목록이 아닐 수 있다(셸 시작 파일이 `env`를 가로채거나 배너만 찍는 경우). PATH가 없으면 실패로 본다.
    let env = parse_env(&String::from_utf8_lossy(&output.stdout));
    env.get("PATH")
        .is_some_and(|path| !path.is_empty())
        .then_some(env)
}

async fn fetch(shell: &OsStr, limit: Duration) -> Fetched {
    match read_login_env(shell, limit).await {
        Some(env) => Fetched {
            env,
            from_shell: true,
        },
        None => {
            tracing::warn!("로그인 셸 환경을 읽지 못해 앱 환경을 쓴다");
            Fetched {
                env: app_env(),
                from_shell: false,
            }
        }
    }
}

#[cfg(test)]
async fn login_env_or_app_env(shell: &OsStr, limit: Duration) -> ShellEnv {
    fetch(shell, limit).await.env
}

async fn fetch_default_shell() -> Fetched {
    fetch(&default_shell(), SHELL_LIMIT).await
}

fn default_shell() -> OsString {
    std::env::var_os("SHELL")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "zsh".into())
}

/// 도구 실행에 쓸 환경.
pub async fn shell_env() -> Arc<ShellEnv> {
    CACHE.get(Instant::now, fetch_default_shell).await
}

/// `PATH`의 앞 폴더부터 실행 가능한 파일을 찾는다.
pub(crate) fn find_in_path(name: &str, path: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    path.split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(name))
        .find(|candidate| {
            candidate
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// `git`·`gh`·`xcrun`·`adb` 같은 도구를 로그인 셸 환경으로 실행할 명령으로 만든다. 못 찾으면 `tool-missing`이다.
pub async fn tool(name: &str) -> AppResult<Command> {
    let env = shell_env().await;
    let path = env.get("PATH").map_or("", String::as_str);
    let exe = find_in_path(name, path).ok_or_else(|| AppError::tool_missing(name))?;
    let mut command = Command::new(exe);
    command.env_clear().envs(env.iter());
    Ok(command)
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![]
}

pub fn init<R: Runtime>(_app: &AppHandle<R>) -> AppResult<()> {
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// 인자(-i -l -c env)를 무시하고 `body`를 실행하는 가짜 셸.
    fn fake_shell(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("fake-shell");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    // 잡는 결함: 셸 설정이 깨졌거나(비정상 종료) 멈췄을(시한 초과) 때 앱이 PATH 없이 뜨거나 오래 멈춘다.
    #[tokio::test]
    async fn failing_or_hanging_shell_falls_back_to_the_app_environment() {
        let dir = tempfile::tempdir().unwrap();
        let failing = fake_shell(dir.path(), "echo PATH=/from/shell\nexit 3");
        assert_eq!(
            login_env_or_app_env(failing.as_os_str(), Duration::from_secs(5)).await,
            app_env()
        );

        let hanging = fake_shell(dir.path(), "exec sleep 30");
        let started = Instant::now();
        assert_eq!(
            login_env_or_app_env(hanging.as_os_str(), Duration::from_millis(200)).await,
            app_env()
        );
        assert!(started.elapsed() < Duration::from_secs(5));

        let missing = dir.path().join("no-such-shell");
        assert_eq!(
            login_env_or_app_env(missing.as_os_str(), Duration::from_secs(5)).await,
            app_env()
        );
    }

    // 잡는 결함: 셸이 0으로 끝났지만 PATH 없는 출력(배너뿐이거나 환경 목록이 아님)을 환경으로 받아 도구를 못 찾고, 그 결과를 60초 쓴다.
    #[tokio::test]
    async fn exit_zero_without_a_path_is_a_failure_and_is_not_cached() {
        let dir = tempfile::tempdir().unwrap();
        for body in ["echo 'Welcome back'", "echo FOO=bar", "echo PATH=", ":"] {
            let shell = fake_shell(dir.path(), body);
            assert_eq!(
                login_env_or_app_env(shell.as_os_str(), Duration::from_secs(5)).await,
                app_env(),
                "{body}"
            );
        }
    }

    // 잡는 결함: 셸 읽기가 실패해 돌려받은 앱 환경을 60초 캐시해, 셸이 나아진 뒤에도 한참 PATH 없이 도구를 못 찾는다.
    #[tokio::test]
    async fn a_failed_shell_read_is_read_again_on_the_next_call() {
        let cache = EnvCache::default();
        let reads = AtomicU32::new(0);
        let read = || async {
            reads.fetch_add(1, Ordering::SeqCst);
            Fetched {
                env: ShellEnv::new(),
                from_shell: false,
            }
        };

        cache.get(Instant::now, read).await;
        cache.get(Instant::now, read).await;

        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }

    // 잡는 결함: 값이 UTF-8이 아닌 환경 변수가 하나만 있어도 폴백 환경을 읽다가 앱이 패닉한다.
    #[test]
    fn app_environment_tolerates_non_utf8_values() {
        use std::os::unix::ffi::OsStringExt;
        let vars = [
            (OsString::from("PATH"), OsString::from("/usr/bin")),
            (OsString::from("ODD"), OsString::from_vec(vec![b'a', 0xff])),
        ];

        let env = env_from(vars.into_iter());

        assert_eq!(env["PATH"], "/usr/bin");
        assert_eq!(env["ODD"], "a\u{fffd}");
    }

    // 잡는 결함: 셸이 정상이어도 배너 줄이나 `=`가 든 값 때문에 환경이 틀리게 읽힌다.
    #[tokio::test]
    async fn login_shell_output_becomes_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        let shell = fake_shell(
            dir.path(),
            "echo 'Welcome back'\necho PATH=/opt/homebrew/bin:/usr/bin\necho OPTS=a=b\necho =bad",
        );

        let env = login_env_or_app_env(shell.as_os_str(), Duration::from_secs(5)).await;

        assert_eq!(
            env,
            ShellEnv::from([
                ("PATH".into(), "/opt/homebrew/bin:/usr/bin".into()),
                ("OPTS".into(), "a=b".into()),
            ])
        );
    }

    // 잡는 결함: 환경을 60초 안에 매번 다시 읽어 도구 실행마다 셸을 띄우거나, 60초가 지나도 옛 PATH를 계속 쓴다.
    #[tokio::test]
    async fn environment_is_reused_for_sixty_seconds_then_read_again() {
        let cache = EnvCache::default();
        let base = Instant::now();
        let elapsed = AtomicU32::new(0);
        let reads = AtomicU32::new(0);
        let now = || base + Duration::from_secs(elapsed.load(Ordering::SeqCst).into());
        let read = || async {
            Fetched {
                env: ShellEnv::from([(
                    "N".into(),
                    reads.fetch_add(1, Ordering::SeqCst).to_string(),
                )]),
                from_shell: true,
            }
        };

        let first = cache.get(now, read).await;
        elapsed.store(59, Ordering::SeqCst);
        let reused = cache.get(now, read).await;
        elapsed.store(61, Ordering::SeqCst);
        let again = cache.get(now, read).await;

        assert_eq!(first["N"], "0");
        assert_eq!(reused["N"], "0");
        assert_eq!(again["N"], "1");
    }

    // 잡는 결함: 실행 권한 없는 파일이나 폴더를 도구로 잡거나, PATH 앞쪽 폴더를 건너뛴다.
    #[test]
    fn tool_lookup_takes_the_first_executable_file_on_path() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let plain = first.path().join("gh");
        std::fs::write(&plain, "").unwrap();
        std::fs::create_dir(first.path().join("git")).unwrap();
        let exe = second.path().join("gh");
        std::fs::write(&exe, "").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}::{}", first.path().display(), second.path().display());

        assert_eq!(find_in_path("gh", &path), Some(exe));
        assert_eq!(find_in_path("git", &path), None);
        assert_eq!(find_in_path("adb", &path), None);
    }
}
