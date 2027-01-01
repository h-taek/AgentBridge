//! Hermes 홈 찾기와 gateway 켜기.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use ergane_platform::env::Program;

use ergane_platform::process::{Launch, Prepare};
use tokio::process::Command;

use super::{Found, Gateway, find, unreachable};
use crate::env_probe::ShellEnv;
use crate::error::CoreError;
use crate::proc;

const COMMAND_LIMIT: Duration = Duration::from_secs(20);
/// gateway가 준비될 때까지의 시한.
const START_LIMIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(100);
/// 켜지 못했을 때 다시 켜기까지. 앞 gateway가 꺼지는 중이면 새 gateway는 바로 끝난다.
const RETRY_WAIT: Duration = Duration::from_millis(500);
const TRIES: usize = 3;
/// 켜지 못한 이유로 보일 출력의 마지막 줄 수.
const REPORT_LINES: usize = 15;

/// `profile`의 Hermes 홈. 없으면 사용자가 지금 쓰는 프로필이다. 없는 프로필은 Hermes가 알린 글로 거절한다.
pub async fn home(
    exe: &Program,
    env: &ShellEnv,
    profile: Option<&str>,
) -> Result<PathBuf, CoreError> {
    let mut command = Command::from(exe.command());
    command.env_clear().envs(env);
    if let Some(profile) = profile {
        command.args(["--profile", profile]);
    }
    command.args(["config", "path"]);
    let out = proc::capture(&mut command, COMMAND_LIMIT).await?;
    let file = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    match file.parent() {
        Some(home) if out.status.success() && file.is_absolute() => {
            Ok(ergane_platform::path::normal(home))
        }
        _ => Err(CoreError::failed(format!(
            "Hermes 설정 폴더를 찾지 못했다: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))),
    }
}

/// 이름 붙인 프로필의 홈이면 기본 프로필의 홈.
pub(super) fn default_of(home: &Path) -> Option<&Path> {
    home.parent()
        .filter(|dir| dir.ends_with("profiles"))
        .and_then(Path::parent)
}

/// 떠 있으면 붙고, 없으면 켠 뒤 붙는다. 이름 붙인 프로필은 자기 gateway를 먼저 켜 보고, 안 되면 기본 프로필의 gateway를
/// 켠다(Hermes는 따로 도는 설정의 프로필에만 자기 gateway를 켜 준다). `env`에는 세션 신원 변수가 없어야 한다(gateway는
/// 모든 대화가 함께 쓴다). `log`는 켠 gateway의 출력을 적을 파일이다.
pub async fn ensure(
    home: &Path,
    exe: &Program,
    env: &ShellEnv,
    log: &Path,
) -> Result<Gateway, CoreError> {
    let begun = tokio::time::Instant::now();
    let mut child: Option<tokio::process::Child> = None;
    let mut tries = 0;
    while begun.elapsed() < START_LIMIT {
        match find(home).await? {
            // 붙는 사이 스스로 꺼졌을 수 있다. 아직 떠 있는데 붙지 못하면 그 오류로 끝낸다.
            Found::Ready(endpoint) => match Gateway::open(&endpoint).await {
                Ok(gateway) => return Ok(gateway),
                Err(err) if matches!(find(home).await?, Found::Ready(_)) => return Err(err),
                Err(_) => continue,
            },
            Found::Busy => {}
            Found::Absent => {
                let ended = match &mut child {
                    None => true,
                    Some(running) => running.try_wait()?.is_some(),
                };
                if ended {
                    if tries == TRIES {
                        return Err(CoreError::failed(report(log)));
                    }
                    if tries > 0 {
                        tokio::time::sleep(RETRY_WAIT).await;
                    }
                    let host = default_of(home).filter(|_| tries > 0).unwrap_or(home);
                    child = Some(start(host, exe, env, log)?);
                    tries += 1;
                }
            }
        }
        tokio::time::sleep(POLL).await;
    }
    Err(unreachable("시한 안에 준비되지 않았다"))
}

pub(crate) fn home_env(home: &Path) -> (&'static str, String) {
    (
        "HERMES_HOME",
        ergane_platform::path::native(home)
            .to_string_lossy()
            .into_owned(),
    )
}

/// 이 홈의 프로필을 고르는 인자. 정해 주지 않으면 `HERMES_HOME`이 있어도 사용자가 마지막에 고른 프로필로 돈다. 이름 붙인
/// 프로필은 홈만으로 정해진다.
pub(crate) fn profile_args(home: &Path) -> Vec<String> {
    if default_of(home).is_some() {
        return vec![];
    }
    vec!["--profile".into(), "default".into()]
}

/// 이 홈의 프로필로 도는 hermes 명령.
pub(crate) fn command(home: &Path, exe: &Program, env: &ShellEnv) -> Command {
    let mut command = Command::from(exe.command());
    let (key, value) = home_env(home);
    command.env_clear().envs(env).env(key, value);
    command.args(profile_args(home));
    command
}

/// core가 내려가도 남는 프로세스로 켠다. 쓰는 화면과 할 일이 없으면 스스로 꺼진다(`--idle-exit`). `ERGANE_GATEWAY`는
/// 플러그인이 Ergane가 켠 gateway를 알아보는 표시다.
fn start(
    home: &Path,
    exe: &Program,
    env: &ShellEnv,
    log: &Path,
) -> Result<tokio::process::Child, CoreError> {
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let output = ergane_platform::fs::private(
        std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true),
    )
    .open(log)?;
    Ok(command(home, exe, env)
        .args(["gateway", "run", "--quiet", "--idle-exit"])
        .env("ERGANE_GATEWAY", "1")
        .current_dir(home)
        .prepare(Launch::Group)
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output)
        .spawn()?)
}

fn report(log: &Path) -> String {
    let text = std::fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(REPORT_LINES)..].join("\n");
    format!("Hermes gateway를 켜지 못했다\n{tail}")
}
