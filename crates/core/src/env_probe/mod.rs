//! Login shell environment and absolute paths for harness subprocesses.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::OnceCell;

use crate::{harness::Harness, proc, registry::Registry};

pub type ShellEnv = BTreeMap<String, String>;

const LIMIT: Duration = Duration::from_secs(5);
const KEEP_OUT: [&str; 4] = [
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GEMINI_SYSTEM_MD",
];
static SHELL_ENV: OnceCell<ShellEnv> = OnceCell::const_new();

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
    child_env(SHELL_ENV.get_or_init(capture_login_env).await.clone())
}

/// Finds the executable using shell initialization, so PATH changes and shell
/// wrappers can be detected. Only an executable filesystem path is accepted.
pub async fn resolve(harness: Harness) -> Option<PathBuf> {
    let raw_env = SHELL_ENV.get_or_init(capture_login_env).await;
    let out = proc::capture(
        login_shell().env_clear().envs(raw_env).args([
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
    absolute_executable(String::from_utf8_lossy(&out.stdout).trim())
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

/// A harness command with the login environment and the four overrides removed.
pub async fn command(harness: Harness) -> Result<Command, crate::error::CoreError> {
    let path = resolve(harness).await.ok_or_else(|| {
        crate::error::CoreError::not_found(format!("{harness} CLI를 찾을 수 없다"))
    })?;
    let mut command = Command::new(path);
    command.env_clear().envs(shell_env().await);
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_environment_filters_keys_and_keeps_values_with_equals() {
        let env = child_env(parse_env(
            "a banner\n=bad\nPATH=/bin:/usr/bin\nCUSTOM=a=b\nTERM=dumb\nOPENAI_API_KEY=one\nGEMINI_API_KEY=two\nGOOGLE_API_KEY=three\nGEMINI_SYSTEM_MD=four\n",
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
