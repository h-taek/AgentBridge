//! The user's environment and absolute paths for harness subprocesses.

use ergane_platform::env::{self, Program};
use tokio::process::Command;

use crate::{harness::Harness, registry::Registry};

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

pub type ShellEnv = env::Env;

/// 자식에 넘기지 않는 변수. API 키·지시 덮어쓰기 넷과 `CLAUDE_CODE_ENTRYPOINT`다 — claude 화면은 물려받은 값을 바꾸지 않아,
/// `claude -p`에서 온 `sdk-cli`가 남으면 그 세션의 훅 신호를 모두 버린다.
const KEEP_OUT: [&str; 5] = [
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GEMINI_SYSTEM_MD",
    "CLAUDE_CODE_ENTRYPOINT",
];
/// 탭이 아닌 실행(정제·모델 조회·토큰 갱신·이름 바꾸기)의 자식에서 뺄 세션 신원 변수. 하니스 훅이 이것을 물려받으면
/// 헤드리스 실행의 턴 신호가 그 세션의 것으로 기록된다.
const HEADLESS_DROP: [&str; 5] = [
    "ERGANE_WS_DIR",
    "ERGANE_WS_SESSION",
    "ERGANE_CLI",
    "CODEX_THREAD_ID",
    "ANTIGRAVITY_CONVERSATION_ID",
];

pub fn register(_r: &mut Registry) {}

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

pub async fn shell_env() -> ShellEnv {
    child_env((*env::user_env().await).clone())
}

/// 하니스의 실행 파일.
pub async fn resolve(harness: Harness) -> Option<Program> {
    imp::find(harness).await
}

/// A harness command for headless runs: the login environment without the `KEEP_OUT` variables and
/// without the session identity variables.
pub async fn command(harness: Harness) -> Result<Command, crate::error::CoreError> {
    let program = resolve(harness).await.ok_or_else(|| {
        crate::error::CoreError::not_found(format!("{harness} CLI를 찾을 수 없다"))
            .with_text("cli.not-found", [("harness", harness.to_string())])
    })?;
    let mut command = Command::from(program.command());
    command.env_clear().envs(headless_env(shell_env().await));
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(lines: &str) -> ShellEnv {
        lines
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
    }

    #[test]
    fn child_environment_drops_keys_and_sets_the_terminal() {
        let env = child_env(env_of(
            "PATH=/bin:/usr/bin\nCUSTOM=a=b\nTERM=dumb\nOPENAI_API_KEY=one\nGEMINI_API_KEY=two\nGOOGLE_API_KEY=three\nGEMINI_SYSTEM_MD=four\nCLAUDE_CODE_ENTRYPOINT=sdk-cli\n",
        ));
        assert_eq!(
            env,
            ShellEnv::from([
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
        let env = headless_env(child_env(env_of(
            "ERGANE_WS_DIR=/x\nERGANE_WS_SESSION=s\nERGANE_CLI=/c\nCODEX_THREAD_ID=t\nANTIGRAVITY_CONVERSATION_ID=a\nERGANE_OTHER=keep\nPATH=/bin\n",
        )));
        assert_eq!(
            env.keys().map(String::as_str).collect::<Vec<_>>(),
            ["COLORTERM", "ERGANE_OTHER", "PATH", "TERM"]
        );
    }
}
