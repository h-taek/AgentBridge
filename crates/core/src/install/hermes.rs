//! Hermes 플러그인과 설정의 설치·조회·제거(spec/03 10.5·12.2절). 설정 파일은 직접 고치지 않고 `hermes config`로 바꾼다.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ergane_platform::env::Program;

use serde_json::{Value, json};

use super::hooks::{is_real_file, write_if_changed};
use crate::env_probe::{self, ShellEnv};
use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::hermes_gateway::{REFINE_PREFIX, command};
use crate::paths::HomeEnv;
use crate::proc;
use crate::refine::SYSTEM_PROMPT;

const PLUGIN_YAML: &str = include_str!("hermes/plugin.yaml");
const PLUGIN_PY: &str = include_str!("hermes/plugin.py");
const MARK: &str = "# @ergane-plugin";
const NAME: &str = "ergane";
/// 화면이 gateway로 넘겨도 되는 우리 환경 변수. 여기 없는 이름은 Hermes가 버린다.
const PASSED_ENV: [&str; 3] = ["ERGANE_WS_DIR", "ERGANE_WS_SESSION", "ERGANE_CLI"];
const COMMAND_LIMIT: Duration = Duration::from_secs(20);

const ENABLED: &str = "plugins.enabled";
const DISABLED: &str = "plugins.disabled";
const PASSTHROUGH: &str = "terminal.client_env_passthrough";

fn plugin_dir(hermes: &Path) -> PathBuf {
    hermes.join("plugins").join(NAME)
}

/// 지금 쓰는 Hermes 홈의 플러그인 본문.
pub fn plugin_path(home: &HomeEnv) -> PathBuf {
    plugin_dir(&home.hermes_dir()).join("__init__.py")
}

fn bodies(home: &HomeEnv, hermes: &Path) -> [(PathBuf, String); 2] {
    // JSON 문자열과 배열은 그대로 Python 표현이다.
    let py = |v: Value| v.to_string();
    let roots = [home.installed_root(), home.dev_root()]
        .map(|r| ergane_platform::path::stored(&r.join("workspaces")));
    let dir = plugin_dir(hermes);
    [
        (dir.join("plugin.yaml"), PLUGIN_YAML.to_owned()),
        (
            dir.join("__init__.py"),
            PLUGIN_PY
                .replace("__ROOTS__", &py(json!(roots)))
                .replace(
                    "__CLI__",
                    &py(json!(ergane_platform::path::stored(&home.installed_exe()))),
                )
                .replace("__REFINE_PREFIX__", &py(json!(REFINE_PREFIX)))
                .replace("__REFINE_SYSTEM__", &py(json!(SYSTEM_PROMPT))),
        ),
    ]
}

/// Hermes 홈 `hermes`에 플러그인 파일을 쓴다.
pub(super) fn write_plugin(home: &HomeEnv, hermes: &Path) -> Result<bool, CoreError> {
    let bodies = bodies(home, hermes);
    // 같은 이름의 사용자 플러그인은 덮지 않는다.
    for (path, _) in &bodies {
        if std::fs::symlink_metadata(path).is_ok() && !is_ours(path) {
            return Err(CoreError::failed(format!(
                "Ergane가 만들지 않은 플러그인이 있다: {}",
                path.display()
            ))
            .with_text(
                "hook.plugin-exists",
                [("path", ergane_platform::path::stored(path))],
            ));
        }
    }
    let mut changed = false;
    for (path, body) in bodies {
        changed |= write_if_changed(&path, &body)?;
    }
    Ok(changed)
}

pub(super) fn is_installed(home: &HomeEnv) -> bool {
    bodies(home, &home.hermes_dir())
        .iter()
        .all(|(path, body)| std::fs::read_to_string(path).is_ok_and(|now| now == *body))
}

fn is_ours(path: &Path) -> bool {
    is_real_file(path) && std::fs::read_to_string(path).is_ok_and(|text| text.starts_with(MARK))
}

/// 설치한 홈 목록에 적는다. 제거는 여기 적힌 홈을 모두 걷는다. `current`면 마지막 줄(지금 쓰는 홈)이 되고, 아니면
/// 마지막 줄을 바꾸지 않는다.
pub(super) fn remember_home(home: &HomeEnv, hermes: &Path, current: bool) -> std::io::Result<()> {
    let mut homes = home.hermes_homes();
    if current {
        if homes.last().is_some_and(|last| last == hermes) {
            return Ok(());
        }
        homes.retain(|h| h != hermes);
        homes.push(hermes.to_path_buf());
    } else {
        if homes.iter().any(|h| h == hermes) {
            return Ok(());
        }
        // 적힌 홈이 없으면 지금 쓰는 홈은 기본 홈이다.
        let default = home.hermes_dir();
        if homes.is_empty() && default != hermes {
            homes.push(default);
        }
        homes.insert(homes.len().saturating_sub(1), hermes.to_path_buf());
    }
    let lines: String = homes
        .iter()
        .map(|h| format!("{}\n", ergane_platform::path::stored(h)))
        .collect();
    atomic_write(&home.hermes_homes_file(), lines.as_bytes())
}

/// 설정의 목록 하나. 정해지지 않았으면 빈 목록이다. 값을 믿을 수 없으면 오류다.
async fn read_list(
    hermes: &Path,
    exe: &Program,
    env: &ShellEnv,
    key: &str,
) -> Result<Vec<Value>, CoreError> {
    let mut get = command(hermes, exe, env);
    let out = proc::capture(get.args(["config", "get", key, "--json"]), COMMAND_LIMIT).await?;
    let err = String::from_utf8_lossy(&out.stderr);
    let refuse = |why: &str| CoreError::failed(format!("Hermes 설정 {key}를 읽지 못했다: {why}"));
    if !out.status.success() {
        return if err.contains("not set") {
            Ok(vec![])
        } else {
            Err(refuse(err.trim()))
        };
    }
    // 설정 파일이 깨져 있으면 Hermes는 마지막 정상값을 준다. 그 값을 되쓰면 사용자가 고치던 것을 덮는다.
    if err.contains("settings file") {
        return Err(refuse(err.trim()));
    }
    match serde_json::from_slice(&out.stdout) {
        Ok(Value::Array(list)) => Ok(list),
        _ => Err(refuse("목록이 아니다")),
    }
}

async fn write_list(
    hermes: &Path,
    exe: &Program,
    env: &ShellEnv,
    key: &str,
    list: Vec<Value>,
) -> Result<(), CoreError> {
    let mut set = command(hermes, exe, env);
    let value = Value::Array(list).to_string();
    let out = proc::capture(set.args(["config", "set", key, &value]), COMMAND_LIMIT).await?;
    if out.status.success() {
        return Ok(());
    }
    Err(CoreError::failed(format!(
        "Hermes 설정 {key}를 쓰지 못했다: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    )))
}

/// 플러그인을 켜고 우리 환경 변수를 통과시킨다. 이미 그렇게 되어 있으면 쓰지 않는다. 바꿨으면 참이다.
pub(super) async fn enable(
    hermes: &Path,
    exe: &Program,
    env: &ShellEnv,
) -> Result<bool, CoreError> {
    let read = |key| read_list(hermes, exe, env, key);
    let (enabled, disabled, passed) =
        tokio::join!(read(ENABLED), read(DISABLED), read(PASSTHROUGH));
    if disabled?.contains(&json!(NAME)) {
        return Err(CoreError::failed(
            "Hermes 설정의 plugins.disabled에 ergane이 있어 플러그인을 켜지 않았다",
        )
        .with_text("hook.hermes-disabled", []));
    }
    let mut changed = false;
    for (key, now, ours) in [
        (ENABLED, enabled?, &[NAME][..]),
        (PASSTHROUGH, passed?, &PASSED_ENV[..]),
    ] {
        let mut next = now.clone();
        for name in ours {
            if !next.contains(&json!(name)) {
                next.push(json!(name));
            }
        }
        if next != now {
            write_list(hermes, exe, env, key, next).await?;
            changed = true;
        }
    }
    Ok(changed)
}

/// 설정에서 우리 항목만 뺀다.
async fn disable(hermes: &Path, exe: &Program, env: &ShellEnv) -> Result<(), CoreError> {
    for (key, ours) in [(ENABLED, &[NAME][..]), (PASSTHROUGH, &PASSED_ENV[..])] {
        let now = read_list(hermes, exe, env, key).await?;
        let mut next = now.clone();
        next.retain(|v| !ours.iter().any(|name| v == name));
        if next != now {
            write_list(hermes, exe, env, key, next).await?;
        }
    }
    Ok(())
}

fn block_on(work: impl Future<Output = ()> + Send) {
    // 부른 쪽이 이미 비동기 안일 수 있어 따로 돌린다.
    std::thread::scope(|scope| {
        scope.spawn(|| {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                rt.block_on(work);
            }
        });
    });
}

/// 설치한 적이 있는 홈마다 설정의 우리 항목과 플러그인 파일을 걷는다. 설정을 고치지 못해도 파일은 지운다(없는 플러그인
/// 이름은 Hermes가 건너뛴다).
pub(super) fn uninstall(home: &HomeEnv) -> Result<Vec<PathBuf>, CoreError> {
    let homes: Vec<PathBuf> = home
        .hermes_homes()
        .into_iter()
        .filter(|h| h.is_dir())
        .collect();
    if !homes.is_empty() {
        disable_all(&homes);
    }
    let mut dirs = homes;
    if !dirs.contains(&home.hermes_dir()) {
        dirs.push(home.hermes_dir());
    }
    let mut removed = vec![];
    for hermes in &dirs {
        for (path, _) in bodies(home, hermes) {
            if is_ours(&path) {
                std::fs::remove_file(&path)?;
                removed.push(path);
            }
        }
        let dir = plugin_dir(hermes);
        if !dir.join("__init__.py").exists() {
            let _ = std::fs::remove_dir_all(dir.join("__pycache__"));
        }
        let _ = std::fs::remove_dir(&dir);
    }
    let _ = std::fs::remove_file(home.hermes_homes_file());
    Ok(removed)
}

fn disable_all(homes: &[PathBuf]) {
    block_on(async {
        let (env, exe) = tokio::join!(env_probe::shell_env(), env_probe::resolve(Harness::Hermes));
        let Some(exe) = exe else { return };
        for hermes in homes {
            if let Err(e) = disable(hermes, &exe, &env).await {
                tracing::warn!("{} 설정에서 우리 항목을 빼지 못했다: {e}", hermes.display());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    // 잡는 결함: `--args`의 `-p`로 띄운 세션이 지금 쓰는 프로필을 바꾸거나, 그 홈이 목록에 남지 않아 제거가 걷지 못한다.
    // 기대값 출처: spec/03 12.2절.
    #[test]
    fn a_home_opened_by_args_is_listed_but_not_current() {
        let dir = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(dir.path());
        let default = home.hermes_dir();
        let [caged, work] = ["caged", "work"].map(|n| dir.path().join(n));
        remember_home(&home, &caged, false).unwrap();
        assert_eq!(home.hermes_homes(), [caged.clone(), default.clone()]);
        remember_home(&home, &work, true).unwrap();
        remember_home(&home, &caged, false).unwrap();
        assert_eq!(home.hermes_homes(), [caged, default, work]);
    }

    /// 키마다 파일 하나를 설정으로 쓰는 가짜 `hermes`.
    fn fake(dir: &Path) -> Program {
        let exe = dir.join("hermes");
        let body = r#"#!/bin/sh
f="$HERMES_HOME/$5"
case "$4" in
get) [ -f "$HERMES_HOME/broken" ] && echo "Your settings file has a formatting error" >&2
     if [ -f "$f" ]; then cat "$f"; else echo "Config key not set: $5" >&2; exit 1; fi ;;
set) printf '%s' "$6" > "$f" ;;
esac
"#;
        std::fs::write(&exe, body).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        exe.into()
    }

    // 잡는 결함: `set`은 목록을 통째로 바꾸므로 사용자가 켜 둔 다른 플러그인과 변수 이름이 사라진다. 설정 파일이 깨진 동안
    // Hermes가 준 옛 값을 되써서 사용자가 고치던 내용을 덮는다.
    #[tokio::test]
    async fn user_entries_survive_install_and_uninstall() {
        let tmp = tempfile::tempdir().unwrap();
        let hermes = tmp.path().join("home");
        std::fs::create_dir(&hermes).unwrap();
        let exe = fake(tmp.path());
        let env = ShellEnv::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())]);
        let value = |key: &str| -> Value {
            serde_json::from_str(&std::fs::read_to_string(hermes.join(key)).unwrap()).unwrap()
        };
        std::fs::write(hermes.join(ENABLED), r#"["mine"]"#).unwrap();
        std::fs::write(hermes.join(PASSTHROUGH), r#"["MY_VAR"]"#).unwrap();

        std::fs::write(hermes.join("broken"), "").unwrap();
        assert!(enable(&hermes, &exe, &env).await.is_err());
        assert_eq!(value(ENABLED), json!(["mine"]));
        std::fs::remove_file(hermes.join("broken")).unwrap();

        assert!(enable(&hermes, &exe, &env).await.unwrap());
        assert_eq!(value(ENABLED), json!(["mine", "ergane"]));
        assert_eq!(
            value(PASSTHROUGH),
            json!(["MY_VAR", "ERGANE_WS_DIR", "ERGANE_WS_SESSION", "ERGANE_CLI"])
        );
        assert!(!enable(&hermes, &exe, &env).await.unwrap());

        disable(&hermes, &exe, &env).await.unwrap();
        assert_eq!(value(ENABLED), json!(["mine"]));
        assert_eq!(value(PASSTHROUGH), json!(["MY_VAR"]));
    }
}
