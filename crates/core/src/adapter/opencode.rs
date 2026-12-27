//! opencode 세션 띄우기·끝내기에서 서버와 하는 일과, 쓰지 않는 서버 끄기(spec/03 7.7절).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::{ApiPrompt, HarnessLocator, LaunchReq};
use crate::core::{Core, NewNotice, NoticeTarget};
use crate::env_probe;
use crate::error::{CoreError, ErrorKind};
use crate::harness::Harness;
use crate::opencode_server::{self, ModelRef, Server};
use crate::protocol::{NoticeKind, Text};
use crate::shared_server::{Gate, IDLE_WAIT};

const CLI_CONFIG_ENV: &str = "OPENCODE_CLI_CONFIG_CONTENT";
/// 화면이 대화를 열 때까지 첫 지시를 미루는 시한.
const SCREEN_LIMIT: Duration = Duration::from_secs(15);
/// 끝낼 때 중단 요청의 시한.
const INTERRUPT_LIMIT: Duration = Duration::from_secs(2);
/// core가 내려갈 때 서버를 확인하고 끄는 데 쓰는 시한.
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

static GATE: Gate = Gate::new();

/// 새 대화 id.
pub fn new_conversation_id() -> String {
    format!("ses_{}", uuid::Uuid::new_v4().simple())
}

/// 모델 표의 `<프로바이더>/<모델>`과 추론 강도. 모델 이름에도 `/`가 있을 수 있다.
pub(crate) fn model_ref(model: Option<&str>, effort: Option<&str>) -> Option<ModelRef> {
    let (provider, id) = model?.split_once('/')?;
    Some(ModelRef {
        provider: provider.to_owned(),
        id: id.to_owned(),
        variant: effort.filter(|e| !e.is_empty()).map(str::to_owned),
    })
}

/// opencode 자체 탭을 끈다. 사용자가 같은 변수를 쓰고 있으면 그 JSON에 합친다.
pub(super) fn disable_own_tabs(env: &mut BTreeMap<String, String>) {
    let mut config = env
        .get(CLI_CONFIG_ENV)
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    config["tabs"] = json!({ "mode": "off" });
    env.insert(CLI_CONFIG_ENV.into(), config.to_string());
}

/// 떠 있으면 붙고, 없으면 켠다. 켰으면 서버가 꺼져 있는 동안 읽지 못한 턴을 따라잡는다.
async fn server(
    core: &Core,
    program: &Path,
    env: &BTreeMap<String, String>,
) -> Result<Server, CoreError> {
    let _using = GATE.enter().await;
    stop_later(core);
    if let Some(server) = opencode_server::connected(core.home()).await {
        sweep_once(&server);
        return Ok(server);
    }
    let env = env_probe::headless_env(env.clone());
    let server = opencode_server::ensure(core.home(), program, &env).await?;
    sweep_once(&server);
    tokio::spawn(crate::transcript::catch_up_opencode(core.clone()));
    Ok(server)
}

/// 세션을 띄우는 것 말고 서버가 필요한 일(이름·삭제·모델 목록·요약)이 붙는 자리. 떠 있지 않으면 켠다.
pub(crate) async fn attach(core: &Core, locator: &dyn HarnessLocator) -> Result<Server, CoreError> {
    {
        let _using = GATE.enter().await;
        if let Some(server) = opencode_server::connected(core.home()).await {
            stop_later(core);
            sweep_once(&server);
            return Ok(server);
        }
    }
    let program = locator.resolve(Harness::Opencode).await.ok_or_else(|| {
        CoreError::not_found("opencode 실행 파일을 찾지 못했다")
            .with_text("cli.not-found", [("harness", "opencode".to_owned())])
    })?;
    server(core, &program, &locator.env().await).await
}

/// 30초 동안 아무도 쓰지 않고, 도는 탭과 요약도, Ergane 밖의 화면도 없으면 서버를 끈다. 탭이나 요약이 끝날 때와 서버에
/// 붙을 때마다 부른다.
pub(crate) fn stop_later(core: &Core) {
    let core = core.downgrade();
    tokio::spawn(GATE.stop_after(IDLE_WAIT, async move || {
        if let Some(core) = core.upgrade()
            && !core.is_closing()
        {
            stop_if_unused(&core).await;
        }
    }));
}

/// core가 내려간다. 기다릴 수 없어 지금 보고 끈다. 이 core가 쓰지 않은 서버는 건드리지 않는다.
pub(crate) async fn stop_on_close(core: &Core) {
    if !GATE.used() {
        return;
    }
    let stop = async {
        // 도는 요약은 내려가는 것을 보고 스스로 멈춘다. 그 대화를 지운 뒤에 끈다.
        while crate::refine::opencode_running() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        GATE.stop_after(Duration::ZERO, async || stop_if_unused(core).await)
            .await;
    };
    if tokio::time::timeout(CLOSE_LIMIT, stop).await.is_err() {
        tracing::warn!("내려가는 동안 opencode 서버를 확인하지 못했다");
    }
}

async fn stop_if_unused(core: &Core) {
    let Some(hub) = crate::sessions::hub_of(core) else {
        return;
    };
    let running = hub
        .all()
        .iter()
        .any(|l| l.harness == Some(Harness::Opencode) && !l.is_ended());
    if running || crate::refine::opencode_running() {
        return;
    }
    let Some(server) = opencode_server::connected(core.home()).await else {
        return;
    };
    let locator = hub.locator();
    let Some(program) = locator.resolve(Harness::Opencode).await else {
        return;
    };
    let env = env_probe::headless_env(locator.env().await);
    // 끄기 바로 앞에서 본다. 실행 파일을 찾는 데 1초쯤 걸린다.
    if !server.is_unused().await {
        return;
    }
    match opencode_server::stop(core.home(), &program, &env).await {
        Ok(()) => tracing::info!("쓰지 않는 opencode 서버를 껐다"),
        Err(e) => tracing::warn!("opencode 서버를 끄지 못했다: {e}"),
    }
}

/// 앞 core가 남긴 요약용 대화를 이 프로세스에서 처음 붙을 때 한 번 지운다. 기다리지 않는다.
fn sweep_once(server: &Server) {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    let server = server.clone();
    tokio::spawn(async move {
        if let Err(e) = crate::refine::sweep_opencode(&server).await {
            DONE.store(false, Ordering::SeqCst);
            tracing::warn!("남은 요약용 opencode 대화를 정리하지 못했다: {e}");
        }
    });
}

/// 화면을 띄우기 전에 서버와 대화를 준비한다.
pub(super) async fn prepare(
    core: &Core,
    program: &Path,
    env: &BTreeMap<String, String>,
    req: &LaunchReq,
) -> Result<(), CoreError> {
    let server = server(core, program, env).await.inspect_err(|e| {
        if e.message == opencode_server::TOO_OLD {
            core.notify(
                NoticeTarget::WorkspaceHosts(req.workspace_id.clone()),
                NewNotice {
                    kind: NoticeKind::CliNotFound,
                    harness: Some(Harness::Opencode),
                    message: e.message.clone(),
                    text: Text::new("opencode.too-old", []),
                    actions: vec![],
                },
            );
        }
    })?;
    let Some(id) = &req.model_session_id else {
        return Ok(());
    };
    if req.resume {
        // 프로젝트 폴더를 옮겼으면 대화도 새 폴더로 옮긴다. 첫 입력 전에 닫은 대화는 아직 서버에 없다.
        return match server.info(id).await {
            Err(e) if e.kind == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
            Ok(info) => {
                let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                let known = info["location"]["directory"].as_str().map(PathBuf::from);
                match known {
                    Some(dir) if real(&dir) != real(&req.cwd) => server.move_to(id, &req.cwd).await,
                    _ => Ok(()),
                }
            }
        };
    }
    let model = model_ref(req.model.as_deref(), req.effort.as_deref());
    let prompt = req.prompt.as_deref().is_some_and(|p| !p.is_empty());
    if prompt || model.is_some() {
        let title = req.title.as_deref().filter(|t| !t.is_empty());
        server.create(id, &req.cwd, model.as_ref(), title).await?;
    }
    Ok(())
}

/// 띄우지 못한 새 세션의 대화를 지운다.
pub(crate) async fn discard(core: &Core, id: &str) {
    if let Some(server) = opencode_server::connected(core.home()).await
        && let Err(e) = server.delete(id).await
        && e.kind != ErrorKind::NotFound
    {
        tracing::warn!("띄우지 못한 opencode 대화를 지우지 못했다({id}): {e}");
    }
}

/// 첫 지시를 보낸다. 화면이 그 대화를 연 뒤여야 턴 시작 신호와 셸의 세션 환경이 빠지지 않는다. 화면 플러그인은 대화를
/// 열면 `opencode-tabs/<대화 id>`를 쓴다. 시한까지 쓰지 않으면 지시문이 빠지지 않게 여기서 쓰고 보낸다.
pub(crate) async fn send_first_prompt(
    core: &Core,
    id: &str,
    prompt: &ApiPrompt,
    instructions: &Path,
    ended: impl Fn() -> bool,
) -> Result<(), CoreError> {
    let link = core.home().opencode_tabs_dir().join(id);
    let begun = tokio::time::Instant::now();
    while !link.exists() && begun.elapsed() < SCREEN_LIMIT {
        if ended() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if !link.exists() {
        tracing::warn!("opencode 화면이 대화를 열었다는 표시가 없다({id}). 첫 지시는 보낸다");
        std::fs::create_dir_all(core.home().opencode_tabs_dir())?;
        std::fs::write(&link, instructions.to_string_lossy().as_bytes())?;
    }
    opencode_server::connected(core.home())
        .await
        .ok_or_else(|| {
            CoreError::failed("opencode 서버에 붙지 못했다").with_text("opencode.unreachable", [])
        })?
        .prompt(id, &prompt.text, &prompt.files)
        .await
}

/// 대화에 아직 아무 줄도 없는가. 첫 지시를 보내다 난 오류가 '닿지 않았음'인지 '답을 못 받았음'인지 가른다. 서버에
/// 물어보지 못하면 거짓이다.
pub(crate) async fn is_blank(core: &Core, id: &str) -> bool {
    let Some(server) = opencode_server::connected(core.home()).await else {
        return false;
    };
    server
        .records(id, None)
        .await
        .is_ok_and(|r| r.done.is_empty() && r.tail.is_empty())
}

/// 도는 턴을 멈춘다. 화면을 닫아도 서버에서는 턴이 계속 돌기 때문이다. 서버가 떠 있지 않으면 아무것도 하지 않는다.
pub(crate) async fn interrupt(core: &Core, id: &str) {
    let Some(server) = opencode_server::connected(core.home()).await else {
        return;
    };
    match tokio::time::timeout(INTERRUPT_LIMIT, server.interrupt(id)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) if e.kind == ErrorKind::NotFound => {}
        Ok(Err(e)) => tracing::warn!("opencode 턴을 멈추지 못했다({id}): {e}"),
        Err(_) => tracing::warn!("opencode 턴 중단이 시한을 넘겼다({id})"),
    }
}

/// 이 세션의 지시문을 가리키는 대화 연결을 지운다. 다른 탭이 같은 대화를 열어 바꿔 쓴 것은 둔다.
pub(crate) fn unlink<'a>(
    core: &Core,
    workspace_id: &str,
    session_id: &str,
    ids: impl IntoIterator<Item = &'a String>,
) {
    let mine = core
        .paths()
        .claude_instructions_md(workspace_id, session_id)
        .to_string_lossy()
        .into_owned();
    for id in ids {
        let link = core.home().opencode_tabs_dir().join(id);
        if std::fs::read_to_string(&link).is_ok_and(|text| text == mine) {
            let _ = std::fs::remove_file(&link);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 사용자가 정해 둔 opencode 화면 설정을 지운다.
    #[test]
    fn own_tabs_are_disabled_without_losing_user_config() {
        let mut env = BTreeMap::from([(
            CLI_CONFIG_ENV.to_owned(),
            r#"{"theme":"x","tabs":{"mode":"on"}}"#.to_owned(),
        )]);
        disable_own_tabs(&mut env);
        let got: Value = serde_json::from_str(&env[CLI_CONFIG_ENV]).unwrap();
        assert_eq!(got, json!({ "theme": "x", "tabs": { "mode": "off" } }));
    }
}
