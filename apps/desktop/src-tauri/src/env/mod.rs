//! 사용자의 실행 환경으로 도구를 부르기(spec/03 15.4절). 화면에서 띄운 앱은 셸 설정의 PATH를 물려받지 못해 `git`·`gh`·`xcrun`·`adb`를 못 찾는다.
//! 환경을 읽고 실행 파일을 찾는 방법은 `ergane_platform::env`에 있다.

use std::sync::Arc;

use ergane_platform::env;
use ergane_platform::process::{Launch, Prepare};
use tauri::{AppHandle, Runtime, ipc::Invoke};
use tokio::process::Command;

use crate::error::{AppError, AppResult};

pub use ergane_platform::env::{Env as ShellEnv, user_env as shell_env};

/// 이름이나 경로로 적힌 도구를 그 환경으로 실행할 명령으로 만든다. 못 찾으면 `tool-missing`이다.
pub fn command(name: &str, env: &Arc<ShellEnv>) -> AppResult<Command> {
    let program = env::find(name, env).ok_or_else(|| AppError::tool_missing(name))?;
    let mut command = Command::from(program.command());
    command.env_clear().envs(env.iter()).prepare(Launch::Child);
    Ok(command)
}

/// `git`·`gh`·`xcrun`·`adb` 같은 도구를 사용자의 환경으로 실행할 명령.
pub async fn tool(name: &str) -> AppResult<Command> {
    command(name, &shell_env().await)
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![]
}

pub fn init<R: Runtime>(_app: &AppHandle<R>) -> AppResult<()> {
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}
