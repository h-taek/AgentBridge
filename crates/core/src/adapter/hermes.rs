//! Hermes 세션을 띄우기 전에 gateway와 하는 일(spec/03 7.8절). gateway를 끄는 것은 플러그인이다(10.5절).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use super::{HarnessLocator, LaunchReq};
use crate::core::Core;
use crate::env_probe::{self, ShellEnv};
use crate::error::{CoreError, ErrorKind};
use crate::harness::Harness;
use crate::hermes_gateway::{self, Gateway, NewChat};
use crate::install;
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

/// 떠 있으면 붙고, 없으면 켠다. 켰으면 gateway가 꺼져 있는 동안 읽지 못한 턴을 따라잡는다.
async fn open(
    core: &Core,
    home: &Path,
    program: &Path,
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

/// 세션을 띄우는 것 말고 gateway가 필요한 일(이름·삭제·모델 목록)이 붙는 자리. `home`이 없으면 사용자가 지금 쓰는
/// 프로필이다.
pub(crate) async fn attach(
    core: &Core,
    locator: &dyn HarnessLocator,
    home: Option<&Path>,
) -> Result<Gateway, CoreError> {
    let (program, env, home) = locate(locator, home).await?;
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
    let (program, env, home) = locate(locator, home).await?;
    let mut gateway = ready(core, &home, &program, &env).await?;
    if !SWEPT.swap(true, Ordering::SeqCst)
        && let Err(e) = crate::refine::sweep_hermes(&mut gateway).await
    {
        SWEPT.store(false, Ordering::SeqCst);
        tracing::warn!("남은 요약용 Hermes 대화를 정리하지 못했다: {e}");
    }
    Ok(gateway)
}

async fn locate(
    locator: &dyn HarnessLocator,
    home: Option<&Path>,
) -> Result<(PathBuf, ShellEnv, PathBuf), CoreError> {
    let program = locator.resolve(Harness::Hermes).await.ok_or_else(|| {
        CoreError::not_found("hermes 실행 파일을 찾지 못했다")
            .with_text("cli.not-found", [("harness", "hermes".to_owned())])
    })?;
    let env = env_probe::headless_env(locator.env().await);
    let home = match home {
        Some(home) => home.to_path_buf(),
        None => hermes_gateway::home(&program, &env).await?,
    };
    Ok((program, env, home))
}

/// 플러그인과 gateway를 준비한다. 설치에 실패해도 세션은 뜬다(훅 상태에 남는다).
async fn ready(
    core: &Core,
    home: &Path,
    program: &Path,
    env: &ShellEnv,
) -> Result<Gateway, CoreError> {
    let (changed, gateway) = tokio::join!(
        install::prepare_hermes(core, home, program, env),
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
    program: &Path,
    shell: &ShellEnv,
    env: &ShellEnv,
    req: &LaunchReq,
) -> Result<Chat, CoreError> {
    let shell = env_probe::headless_env(shell.clone());
    let home = match &req.hermes_home {
        Some(home) => home.clone(),
        None => hermes_gateway::home(program, &shell).await?,
    };
    let mut gateway = ready(core, &home, program, &shell).await?;
    if let Some(id) = req.model_session_id.clone().filter(|_| req.resume) {
        match gateway.info(&id).await {
            // 없는 대화면 Hermes 화면이 알린다.
            Err(e) if e.kind == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
            Ok(chat) => {
                // 프로젝트 폴더를 옮겼으면 대화도 새 폴더로 옮긴다.
                let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                if let Some(cwd) = chat["info"]["cwd"].as_str()
                    && real(Path::new(cwd)) != real(&req.cwd)
                {
                    gateway.move_to(&id, &req.cwd).await?;
                }
            }
        }
        return Ok(Chat { id, home });
    }
    let bound = ["ERGANE_WS_DIR", "ERGANE_WS_SESSION", "ERGANE_CLI", "PATH"]
        .into_iter()
        .filter_map(|key| Some((key.to_owned(), env.get(key)?.clone())))
        .collect();
    // 제목은 만든 뒤에 넣는다. 같은 제목의 대화가 있으면 gateway가 새로 만들지 않고 그 대화를 준다.
    let id = gateway
        .create(&NewChat {
            request_id: &format!("ergane-{}", req.session_id),
            cwd: &req.cwd,
            env: &bound,
            title: None,
            model: model_ref(req.model.as_deref()),
            reasoning: req.effort.as_deref().filter(|e| !e.is_empty()),
        })
        .await?;
    Ok(Chat { id, home })
}
