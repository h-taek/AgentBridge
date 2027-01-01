//! Hermes 세션을 띄우기 전에 gateway와 하는 일(spec/03 7.8절). gateway를 끄는 것은 플러그인이다(10.5절).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ergane_platform::env::Program;

use serde_json::{Map, Value, json};

use super::{HarnessLocator, LaunchReq};
use crate::core::Core;
use crate::env_probe::{self, ShellEnv};
use crate::error::{CoreError, ErrorKind};
use crate::harness::Harness;
use crate::hermes_gateway::{self, Gateway, NewChat};
use crate::install;
use crate::launch_args;
use crate::types::HookIssueKind;

/// 화면이 열 대화.
pub(super) struct Chat {
    pub id: String,
    pub home: PathBuf,
}

/// 모델 표의 `<프로바이더>/<모델>`. 모델 이름에도 `/`가 있을 수 있다.
pub(crate) fn model_ref(model: Option<&str>) -> Option<(&str, &str)> {
    model?.split_once('/')
}

/// 사용자 인자를 쓰는 자리로 가른 것.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct UserArgs {
    /// `-p`로 고른 프로필. 대화를 만들 홈이 된다.
    pub profile: Option<String>,
    /// `session.create`에 싣는 값.
    pub create: Map<String, Value>,
    /// 화면에 붙이는 인자.
    pub screen: Vec<String>,
}

/// 대화를 만들 때 정해지는 옵션은 화면에서 빼 낸다. 화면에 붙이면 클래식은 이어 열기를 거절하고 TUI는 따르지 않는다
/// (research/22). 값이 빠진 옵션은 화면에 남겨 Hermes가 알리게 한다.
pub(crate) fn split_args(user: &[String]) -> UserArgs {
    let mut out = UserArgs::default();
    let mut toolsets = None;
    let mut skills: Vec<String> = vec![];
    let list = |v: &str| {
        v.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    for unit in launch_args::units(Harness::Hermes, user) {
        let name = unit.name.as_deref().unwrap_or_default();
        match (name, unit.value()) {
            ("--profile", Some(v)) => out.profile = Some(v.to_owned()),
            ("--toolsets", Some(v)) => toolsets = Some(list(v)),
            ("--skills", Some(v)) => skills.extend(list(v)),
            // 수가 아니면 글 그대로 보내 Hermes가 거절하게 한다.
            ("--max-turns", Some(v)) => {
                let value = v.parse::<i64>().map_or_else(|_| json!(v), |n| json!(n));
                out.create.insert("max_turns".into(), value);
            }
            ("--run-budget", Some(v)) => {
                let value = v.parse::<f64>().map_or_else(|_| json!(v), |n| json!(n));
                out.create.insert("run_budget".into(), value);
            }
            (
                "--yolo" | "--checkpoints" | "--ignore-rules" | "--pass-session-id" | "--verbose"
                | "--accept-hooks",
                _,
            ) => {
                let key = name.trim_start_matches('-').replace('-', "_");
                out.create.insert(key, json!(true));
                // 값을 받지 않는 옵션 뒤의 원소는 화면에 남긴다.
                out.screen
                    .extend(unit.tokens.iter().skip(1).map(|t| (*t).to_owned()));
            }
            _ => out
                .screen
                .extend(unit.tokens.iter().map(|t| (*t).to_owned())),
        }
    }
    if let Some(toolsets) = toolsets {
        out.create.insert("toolsets".into(), json!(toolsets));
    }
    if !skills.is_empty() {
        out.create.insert("skills".into(), json!(skills));
    }
    out
}

/// 설정 `launchArgs.hermes`가 고른 프로필.
pub(crate) fn settings_profile(core: &Core) -> Option<String> {
    let settings = core.settings();
    let kept =
        launch_args::filter_launch_args(Harness::Hermes, settings.launch_args(Harness::Hermes));
    split_args(&kept.kept).profile
}

/// `--args`의 `-p`가 고른 프로필의 홈. `-p`가 없으면 `None`이고, 없는 프로필은 거절한다.
pub(crate) async fn args_home(
    core: &Core,
    session_args: &[String],
) -> Result<Option<PathBuf>, CoreError> {
    let Some(profile) = split_args(session_args).profile else {
        return Ok(None);
    };
    let locator = crate::sessions::hub_of(core)
        .map_or_else(crate::adapter::default_locator, |hub| hub.locator());
    let program = locator
        .resolve(Harness::Hermes)
        .await
        .ok_or_else(|| CoreError::failed("hermes 실행 파일을 찾지 못했다"))?;
    let env = env_probe::headless_env(locator.env().await);
    hermes_gateway::home(&program, &env, Some(&profile))
        .await
        .map(Some)
}

/// 사용자 인자가 클래식 화면을 골랐는가. 아니면 TUI로 띄운다.
pub(super) fn classic(user: &[String]) -> bool {
    user.iter().any(|arg| arg == "--cli")
}

/// 떠 있으면 붙고, 없으면 켠다. 켰으면 gateway가 꺼져 있는 동안 읽지 못한 턴을 따라잡는다.
async fn open(
    core: &Core,
    home: &Path,
    program: &Program,
    env: &ShellEnv,
) -> Result<Gateway, CoreError> {
    if let Some(gateway) = hermes_gateway::connected(home).await {
        return Ok(gateway);
    }
    let log = core.paths().logs_dir().join("hermes-gateway.log");
    let gateway = hermes_gateway::ensure(home, program, env, &log).await?;
    tokio::spawn(crate::transcript::catch_up_server(
        core.clone(),
        Harness::Hermes,
    ));
    Ok(gateway)
}

/// 세션을 띄우는 것 말고 gateway가 필요한 일(이름·삭제·모델 목록)이 붙는 자리. `home`이 없으면 설정의 `-p`, 그것도
/// 없으면 사용자가 지금 쓰는 프로필이다.
pub(crate) async fn attach(
    core: &Core,
    locator: &dyn HarnessLocator,
    home: Option<&Path>,
) -> Result<Gateway, CoreError> {
    let (program, env, home) = locate(core, locator, home).await?;
    open(core, &home, &program, &env).await
}

/// 요약이 붙는 자리. 요약용 대화의 시스템 프롬프트와 도구는 플러그인이 비우므로 플러그인까지 맞춘다. 앞 core가 남긴
/// 요약용 대화를 이 프로세스에서 처음 붙을 때 한 번 지운다.
pub(crate) async fn attach_for_refine(
    core: &Core,
    locator: &dyn HarnessLocator,
    home: Option<&Path>,
) -> Result<Gateway, CoreError> {
    static SWEPT: AtomicBool = AtomicBool::new(false);
    // 세션의 홈에 붙을 때는 지금 쓰는 홈을 바꾸지 않는다.
    let current = home.is_none();
    let (program, env, home) = locate(core, locator, home).await?;
    let mut gateway = ready(core, &home, &program, &env, current).await?;
    if !SWEPT.swap(true, Ordering::SeqCst)
        && let Err(e) = crate::refine::sweep_hermes(&mut gateway).await
    {
        SWEPT.store(false, Ordering::SeqCst);
        tracing::warn!("남은 요약용 Hermes 대화를 정리하지 못했다: {e}");
    }
    Ok(gateway)
}

async fn locate(
    core: &Core,
    locator: &dyn HarnessLocator,
    home: Option<&Path>,
) -> Result<(Program, ShellEnv, PathBuf), CoreError> {
    let program = locator.resolve(Harness::Hermes).await.ok_or_else(|| {
        CoreError::not_found("hermes 실행 파일을 찾지 못했다")
            .with_text("cli.not-found", [("harness", "hermes".to_owned())])
    })?;
    let env = env_probe::headless_env(locator.env().await);
    let home = match home {
        Some(home) => home.to_path_buf(),
        None => hermes_gateway::home(&program, &env, settings_profile(core).as_deref()).await?,
    };
    Ok((program, env, home))
}

/// 플러그인과 gateway를 준비한다. 설치에 실패해도 세션은 뜬다(훅 상태에 남는다). `current`면 이 홈을 지금 쓰는 홈으로
/// 적는다.
async fn ready(
    core: &Core,
    home: &Path,
    program: &Program,
    env: &ShellEnv,
    current: bool,
) -> Result<Gateway, CoreError> {
    let (changed, gateway) = tokio::join!(
        install::prepare_hermes(core, home, program, env, current),
        open(core, home, program, env),
    );
    let gateway = gateway?;
    if changed && let Err(e) = hermes_gateway::reload_plugins(home).await {
        let why = format!("Hermes가 플러그인을 다시 읽지 못했다: {}", e.message);
        install::record_hook_issue(core, Harness::Hermes, HookIssueKind::Runtime, why);
    }
    Ok(gateway)
}

/// 화면을 띄우기 전에 gateway와 대화를 준비한다. `shell`은 세션 신원이 없는 환경, `env`는 있는 환경이다.
pub(super) async fn prepare(
    core: &Core,
    program: &Program,
    shell: &ShellEnv,
    env: &ShellEnv,
    args: &UserArgs,
    req: &LaunchReq,
) -> Result<Chat, CoreError> {
    let shell = env_probe::headless_env(shell.clone());
    let home = match &req.hermes_home {
        Some(home) => home.clone(),
        None => hermes_gateway::home(program, &shell, args.profile.as_deref()).await?,
    };
    // `--args`의 `-p`로 고른 프로필은 지금 쓰는 홈을 바꾸지 않는다(spec/03 12.2절).
    let current = split_args(&req.launch_args).profile.is_none();
    let mut gateway = ready(core, &home, program, &shell, current).await?;
    let id = conversation(&mut gateway, env, args, req).await?;
    Ok(Chat { id, home })
}

/// 화면이 열 대화의 id. 새 세션이면 만든다.
async fn conversation(
    gateway: &mut Gateway,
    env: &ShellEnv,
    args: &UserArgs,
    req: &LaunchReq,
) -> Result<String, CoreError> {
    // 도중에 끊겨 다시 불러도 같은 대화가 오도록 세션 id로 정한다.
    let mut request_id = format!("ergane-{}", req.session_id);
    if let Some(id) = req.model_session_id.clone().filter(|_| req.resume) {
        match gateway.info(&id).await {
            Ok(chat) => {
                // 프로젝트 폴더를 옮겼으면 대화도 새 폴더로 옮긴다.
                let real =
                    |p: &Path| ergane_platform::path::real(p).unwrap_or_else(|_| p.to_path_buf());
                if let Some(cwd) = chat["info"]["cwd"].as_str()
                    && real(Path::new(cwd)) != real(&req.cwd)
                {
                    gateway.move_to(&id, &req.cwd).await?;
                }
                return Ok(id);
            }
            // Hermes 화면은 한 턴도 돌지 않은 대화를 닫을 때 지운다. 지운 대화의 요청 id로는 다시 만들 수 없다.
            Err(e) if e.kind == ErrorKind::NotFound => {
                tracing::warn!(
                    session = req.session_id,
                    "hermes 대화가 없어 새 대화로 띄운다"
                );
                request_id = format!("{request_id}-{id}");
            }
            Err(e) => return Err(e),
        }
    }
    let bound = ["ERGANE_WS_DIR", "ERGANE_WS_SESSION", "ERGANE_CLI", "PATH"]
        .into_iter()
        .filter_map(|key| Some((key.to_owned(), env.get(key)?.clone())))
        .collect();
    // 제목은 만든 뒤에 넣는다. 같은 제목의 대화가 있으면 gateway가 새로 만들지 않고 그 대화를 준다.
    gateway
        .create(&NewChat {
            request_id: &request_id,
            source: if classic(&args.screen) { "cli" } else { "tui" },
            cwd: &req.cwd,
            env: &bound,
            title: None,
            model: model_ref(req.model.as_deref()),
            reasoning: req.effort.as_deref().filter(|e| !e.is_empty()),
            options: &args.create,
        })
        .await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::hermes_gateway::tests::serve;

    // 잡는 결함: 한 턴도 돌지 않고 닫은 세션은 Hermes가 대화를 지워 다시 열리지 않는다. 지워진 대화의 요청 id로는 다시 만들 수 없다.
    #[tokio::test]
    async fn a_session_whose_conversation_is_gone_gets_a_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let answer = |call: &serde_json::Value| {
            let reused = call["params"]["request_id"] == "ergane-sid";
            if call["method"] == "session.create" && !reused {
                return json!({ "result": { "stored_session_id": "new" } });
            }
            json!({ "error": { "message": "not_found", "data": { "reason": "not_found" } } })
        };
        serve(&dir.path().join("gateway.sock"), &[dir.path()], answer).await;
        let mut gateway = hermes_gateway::connected(dir.path()).await.unwrap();
        let req = LaunchReq {
            session_id: "sid".into(),
            model_session_id: Some("gone".into()),
            resume: true,
            ..Default::default()
        };
        let args = UserArgs::default();
        let id = conversation(&mut gateway, &ShellEnv::default(), &args, &req).await;
        assert_eq!(id.unwrap(), "new");
    }

    // 잡는 결함: TUI로 여는 대화를 `cli`로 만들어 생각이 화면에 오지 않는다. `--cli`를 넣어도 TUI로 뜬다. 도구·스킬·승인
    // 인자가 대화를 만드는 요청에 실리지 않거나, 프로필과 함께 화면에 남아 클래식이 이어 열기를 거절한다.
    // 기대값 출처: spec/02 2.3절, research/22(session.create의 칸 이름).
    #[tokio::test]
    async fn the_conversation_is_made_for_the_screen_that_opens_it() {
        let dir = tempfile::tempdir().unwrap();
        let answer = |_: &serde_json::Value| json!({ "result": { "stored_session_id": "new" } });
        let calls = serve(&dir.path().join("gateway.sock"), &[dir.path()], answer).await;
        let mut gateway = hermes_gateway::connected(dir.path()).await.unwrap();
        let req = LaunchReq::default();
        let with_options = "-p caged -t terminal,web -s a -s b --yolo --max-turns 5 --cli";
        for (line, source, tui) in [("", "tui", true), (with_options, "cli", false)] {
            let line: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
            let split = split_args(&line);
            conversation(&mut gateway, &ShellEnv::default(), &split, &req)
                .await
                .unwrap();
            let made = calls.lock().unwrap().last().unwrap()["params"].clone();
            assert_eq!(made["source"], source);
            if !tui {
                assert_eq!(made["toolsets"], json!(["terminal", "web"]));
                assert_eq!(made["skills"], json!(["a", "b"]));
                assert_eq!(made["yolo"], json!(true));
                assert_eq!(made["max_turns"], json!(5));
                assert_eq!(split.profile.as_deref(), Some("caged"));
                assert_eq!(split.screen, ["--cli"]);
            }
            let user = split.screen;
            let input = super::super::ArgsInput {
                req: &req,
                user: &user,
                instructions: &[],
                ws_dir: dir.path(),
                storage_root: dir.path(),
            };
            let home = crate::paths::HomeEnv::isolated(dir.path());
            let args = super::super::build_args(&home, Harness::Hermes, &input).args;
            assert_eq!(args.contains(&"--tui".to_owned()), tui, "{args:?}");
        }
    }
}
