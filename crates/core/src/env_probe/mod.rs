//! Login shell environment and absolute paths for harness subprocesses.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use tokio::process::Command;
use tokio::sync::Mutex;

use crate::{harness::Harness, proc, registry::Registry};

pub type ShellEnv = BTreeMap<String, String>;

const LIMIT: Duration = Duration::from_secs(5);
/// 자식에 넘기지 않는 변수. API 키·지시 덮어쓰기 넷과 `CLAUDE_CODE_ENTRYPOINT`다 — claude 화면은 물려받은 값을 바꾸지 않아,
/// `claude -p`에서 온 `sdk-cli`가 남으면 그 세션의 훅 신호를 모두 버린다.
const KEEP_OUT: [&str; 5] = [
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GEMINI_SYSTEM_MD",
    "CLAUDE_CODE_ENTRYPOINT",
];
/// 읽은 로그인 셸 환경을 다시 쓰는 시간(spec/03 3.1절). 셸 설정을 바꾼 뒤 core를 내리지 않아도 반영된다.
const ENV_TTL: Duration = Duration::from_secs(60);
/// 탭이 아닌 실행(정제·모델 조회·토큰 갱신·이름 바꾸기)의 자식에서 뺄 세션 신원 변수. 하니스 훅이 이것을 물려받으면
/// 헤드리스 실행의 턴 신호가 그 세션의 것으로 기록된다.
const HEADLESS_DROP: [&str; 5] = [
    "ERGANE_WS_DIR",
    "ERGANE_WS_SESSION",
    "ERGANE_CLI",
    "CODEX_THREAD_ID",
    "ANTIGRAVITY_CONVERSATION_ID",
];
static SHELL_ENV: LazyLock<EnvCache> = LazyLock::new(EnvCache::default);

/// 로그인 셸 환경 한 벌과 읽은 시각. 읽는 동안 다른 호출은 기다렸다가 같은 결과를 쓴다.
#[derive(Default)]
struct EnvCache {
    slot: Mutex<Option<(Instant, Arc<ShellEnv>)>>,
}

impl EnvCache {
    async fn get<F, Fut>(&self, now: impl Fn() -> Instant, fetch: F) -> Arc<ShellEnv>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = ShellEnv>,
    {
        let mut slot = self.slot.lock().await;
        if let Some((at, env)) = slot.as_ref()
            && now().saturating_duration_since(*at) < ENV_TTL
        {
            return env.clone();
        }
        let env = Arc::new(fetch().await);
        *slot = Some((now(), env.clone()));
        env
    }
}

async fn raw_env() -> Arc<ShellEnv> {
    SHELL_ENV.get(Instant::now, capture_login_env).await
}

pub fn register(_r: &mut Registry) {}

fn login_shell() -> Command {
    Command::new(
        std::env::var_os("SHELL")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "zsh".into()),
    )
}

fn parse_env(output: &str) -> ShellEnv {
    output
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            (!key.is_empty()).then(|| (key.into(), value.into()))
        })
        .collect()
}

fn child_env(mut env: ShellEnv) -> ShellEnv {
    for key in KEEP_OUT {
        env.remove(key);
    }
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("COLORTERM".into(), "truecolor".into());
    env
}

/// 세션 신원 변수를 뺀다.
pub(crate) fn headless_env(mut env: ShellEnv) -> ShellEnv {
    for key in HEADLESS_DROP {
        env.remove(key);
    }
    env
}

async fn capture_login_env() -> ShellEnv {
    match proc::capture(login_shell().args(["-i", "-l", "-c", "env"]), LIMIT).await {
        Ok(out) if out.status.success() => parse_env(&String::from_utf8_lossy(&out.stdout)),
        _ => {
            tracing::warn!("로그인 셸 환경을 읽지 못해 core 환경을 사용한다");
            std::env::vars_os()
                .filter_map(|(key, value)| {
                    Some((key.into_string().ok()?, value.into_string().ok()?))
                })
                .collect()
        }
    }
}

pub async fn shell_env() -> ShellEnv {
    child_env((*raw_env().await).clone())
}

/// Finds the executable using shell initialization, so PATH changes and shell
/// wrappers can be detected. Only an executable filesystem path is accepted.
pub async fn resolve(harness: Harness) -> Option<PathBuf> {
    let raw_env = raw_env().await;
    let out = proc::capture(
        login_shell().env_clear().envs(raw_env.iter()).args([
            "-i",
            "-l",
            "-c",
            &format!("which {harness}"),
        ]),
        LIMIT,
    )
    .await
    .ok()?;
    if !out.status.success() {
        return None;
    }
    absolute_executable(last_absolute_line(&String::from_utf8_lossy(&out.stdout))?)
}

/// 셸 시작 배너가 앞에 찍혀도 `which`의 답(마지막 절대 경로 줄)만 얻는다.
fn last_absolute_line(text: &str) -> Option<&str> {
    text.lines()
        .map(str::trim)
        .rfind(|line| line.starts_with('/'))
}

fn absolute_executable(text: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let path = PathBuf::from(text);
    let valid = path.is_absolute()
        && path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    valid.then_some(path)
}

/// A harness command for headless runs: the login environment without the `KEEP_OUT` variables and
/// without the session identity variables.
pub async fn command(harness: Harness) -> Result<Command, crate::error::CoreError> {
    let path = resolve(harness).await.ok_or_else(|| {
        crate::error::CoreError::not_found(format!("{harness} CLI를 찾을 수 없다"))
            .with_text("cli.not-found", [("harness", harness.to_string())])
    })?;
    let mut command = Command::new(path);
    command.env_clear().envs(headless_env(shell_env().await));
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_environment_filters_keys_and_keeps_values_with_equals() {
        let env = child_env(parse_env(
            "a banner\n=bad\nPATH=/bin:/usr/bin\nCUSTOM=a=b\nTERM=dumb\nOPENAI_API_KEY=one\nGEMINI_API_KEY=two\nGOOGLE_API_KEY=three\nGEMINI_SYSTEM_MD=four\nCLAUDE_CODE_ENTRYPOINT=sdk-cli\n",
        ));
        assert_eq!(
            env,
            BTreeMap::from([
                ("PATH".into(), "/bin:/usr/bin".into()),
                ("CUSTOM".into(), "a=b".into()),
                ("TERM".into(), "xterm-256color".into()),
                ("COLORTERM".into(), "truecolor".into()),
            ])
        );
    }

    // 잡는 결함: 훅이 물려받은 세션 신원 때문에 정제·모델 조회 같은 탭이 아닌 실행이 그 세션의 턴 신호를 쓴다.
    #[test]
    fn headless_environment_drops_session_identity() {
        let env = headless_env(child_env(parse_env(
            "ERGANE_WS_DIR=/x\nERGANE_WS_SESSION=s\nERGANE_CLI=/c\nCODEX_THREAD_ID=t\nANTIGRAVITY_CONVERSATION_ID=a\nERGANE_OTHER=keep\nPATH=/bin\n",
        )));
        assert_eq!(
            env.keys().map(String::as_str).collect::<Vec<_>>(),
            ["COLORTERM", "ERGANE_OTHER", "PATH", "TERM"]
        );
    }

    // 잡는 결함: 로그인 셸 환경을 core 수명 동안 한 번만 읽어, 셸 설정(PATH 등)을 바꿔도 core를 내리기 전까지 반영되지 않는다.
    #[tokio::test]
    async fn login_env_is_reread_after_sixty_seconds() {
        let cache = EnvCache::default();
        let start = Instant::now();
        let reads = std::cell::Cell::new(0);
        let fetch = || {
            reads.set(reads.get() + 1);
            let n = reads.get();
            async move { BTreeMap::from([("N".to_string(), n.to_string())]) }
        };
        let at = |secs: u64| move || start + Duration::from_secs(secs);
        assert_eq!(cache.get(at(0), fetch).await["N"], "1");
        assert_eq!(cache.get(at(59), fetch).await["N"], "1");
        assert_eq!(reads.get(), 1, "60초 안에는 다시 읽지 않는다");
        assert_eq!(cache.get(at(61), fetch).await["N"], "2");
        assert_eq!(reads.get(), 2);
    }

    // 잡는 결함: which 출력 전체를 한 덩어리로 보아, 셸 시작 배너가 stdout에 찍히면 하니스를 못 찾는다.
    #[test]
    fn which_takes_last_absolute_path_line() {
        assert_eq!(
            last_absolute_line("Welcome back\nlast login: x\n/usr/local/bin/claude\n"),
            Some("/usr/local/bin/claude")
        );
        assert_eq!(last_absolute_line("banner only\nclaude not found\n"), None);
    }

    #[test]
    fn which_result_must_be_an_absolute_executable() {
        assert_eq!(
            absolute_executable("/bin/sh"),
            Some(PathBuf::from("/bin/sh"))
        );
        assert_eq!(absolute_executable("sh"), None);
        assert_eq!(absolute_executable("/bin"), None);
    }
}
