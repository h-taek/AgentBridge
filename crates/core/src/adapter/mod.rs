//! 하니스별 실행 계획(`SpawnPlan`). 띄울 때마다 훅·스킬·허용 규칙 설치, 기억 목차 재생성, 지시문 생성, 인자·환경 구성을
//! 한다(spec/03 7.1·7.2절, spec/02 2.3절). 셸 세션은 이 단계를 건너뛰고 셸만 띄운다.
//!
//! 주인: B3-2. 실행 파일과 로그인 셸 환경은 `HarnessLocator`로 얻는다(기본은 `env_probe`). 시험은 가짜 하니스를 가리키는
//! 것으로 바꾼다(`sessions::set_locator`).

pub(crate) mod hermes;
pub(crate) mod opencode;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ergane_platform::env::Program;

use crate::cli_dispatch::valid_session_id;
use crate::contracts::SpawnPlan;
use crate::core::{Core, NewNotice, NoticeTarget};
use crate::error::CoreError;
use crate::harness::Harness;
use crate::paths::HomeEnv;
use crate::protocol::{NoticeKind, TerminalShell, TerminalShellsResult, Text, methods};
use crate::registry::{BoxFuture, Registry};
use crate::types::{Seat, SessionKind};

/// agy 언어 서버의 CSRF 토큰을 정하는 기동 환경 변수(spec/03 7.2절). 켜진 agy 이름 바꾸기가 이 값을 쓴다.
pub const AGY_CSRF_TOKEN_ENV: &str = "ANTIGRAVITY_SERVER_CSRF_TOKEN";

/// agy를 첫 프롬프트와 함께 띄울 때 기동 인자에서 빼고 첫 턴 시작 뒤 입력으로 넣는 명령.
pub const REMOTE_CONTROL_ARG: &str = "--remote-control";
pub const REMOTE_CONTROL_COMMAND: &str = "/remote-control";

/// 하니스 실행 파일과 자식 환경을 얻는 자리.
pub trait HarnessLocator: Send + Sync {
    /// 하니스를 띄울 실행 파일과 먼저 줄 인자. 없으면 `None`.
    fn resolve(&self, harness: Harness) -> BoxFuture<'static, Option<Program>>;
    /// 자식 환경(로그인 셸 환경에서 API 키 넷을 뺀 것).
    fn env(&self) -> BoxFuture<'static, BTreeMap<String, String>>;
}

/// 로그인 셸에서 찾는다(`env_probe`).
pub struct LoginShellLocator;

impl HarnessLocator for LoginShellLocator {
    fn resolve(&self, harness: Harness) -> BoxFuture<'static, Option<Program>> {
        Box::pin(crate::env_probe::resolve(harness))
    }
    fn env(&self) -> BoxFuture<'static, BTreeMap<String, String>> {
        Box::pin(crate::env_probe::shell_env())
    }
}

pub fn default_locator() -> Arc<dyn HarnessLocator> {
    Arc::new(LoginShellLocator)
}

/// 띄울 세션 하나.
#[derive(Debug, Clone, Default)]
pub struct LaunchReq {
    pub workspace_id: String,
    pub session_id: String,
    /// 하니스. 없으면 셸 세션이다.
    pub harness: Option<Harness>,
    /// 셸 세션의 셸.
    pub shell: Option<String>,
    pub cwd: PathBuf,
    /// 이어 열기(새로 발급한 세션이 아니다).
    pub resume: bool,
    pub model_session_id: Option<String>,
    /// 이어 여는 hermes 대화가 있는 Hermes 홈.
    pub hermes_home: Option<PathBuf>,
    /// 이 세션에만 주는 실행 인자(`--args`).
    pub launch_args: Vec<String>,
    /// 지시문을 가르는 자리.
    pub seat: Seat,
    /// 이 세션을 여는 화면에 데스크톱 앱이 있다.
    pub desktop: bool,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// 새 세션 이름(claude는 `--name`으로, codex·agy는 하니스 세션이 생긴 뒤 넣는다).
    pub title: Option<String>,
    pub prompt: Option<String>,
    /// 첫 지시와 함께 보낼 파일. opencode는 서버 API의 첨부, codex는 `--image`(화면이 그림만 준다).
    pub files: Vec<String>,
    pub cols: u16,
    pub rows: u16,
}

/// 실행 계획과 띄운 뒤 쓸 값.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub plan: SpawnPlan,
    /// 이어 열 수 없어 새 세션으로 띄우면 `None`으로 바뀐다(그 세션의 `modelSessionId`도 비운다).
    pub model_session_id: Option<String>,
    /// 앞 대화를 이어 연다. 새 세션이거나 이어 열 대화가 없으면 거짓이다.
    pub continued: bool,
    /// hermes 대화가 있는 Hermes 홈.
    pub hermes_home: Option<PathBuf>,
    /// 첫 턴 시작 표시 뒤(없으면 첫 종료 신호 뒤) 입력으로 넣을 명령(agy `/remote-control`).
    pub command_after_turn_start: Option<String>,
    /// agy 언어 서버 토큰(`AGY_CSRF_TOKEN_ENV`).
    pub agy_csrf_token: Option<String>,
    /// 화면이 대화를 연 뒤 서버 API로 보낼 지시(opencode).
    pub api_prompt: Option<ApiPrompt>,
    /// 명령줄에 다 들어가지 않아 화면이 뜬 뒤 붙여넣을 첫 지시(spec/03 15.4절).
    pub late_prompt: Option<String>,
}

/// 서버 API로 보낼 첫 지시와, 내용까지 실을 파일의 `file://` 주소.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiPrompt {
    pub text: String,
    pub files: Vec<String>,
}

/// 셸 세션의 셸: 요청의 셸, 없으면 그 운영체제의 기본 셸(spec/03 7.1 · 15.4절).
pub fn shell_program(requested: Option<&str>, env: &BTreeMap<String, String>) -> PathBuf {
    requested
        .filter(|s| !s.is_empty())
        .map_or_else(|| ergane_platform::shell::default_shell(env), PathBuf::from)
}

fn base_env(mut env: BTreeMap<String, String>) -> BTreeMap<String, String> {
    for (k, v) in [
        ("LANG", "en_US.UTF-8"),
        ("LC_ALL", "en_US.UTF-8"),
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
    ] {
        env.insert(k.into(), v.into());
    }
    env
}

/// 실행 계획을 만든다. 하니스 세션은 훅·스킬 설치(실패해도 막지 않는다), 기억 목차와 지시문 파일 쓰기를 함께 한다.
/// 기억 줄을 잡는다(세션·워크스페이스 줄을 쥔 채 불러도 된다).
pub async fn plan(
    core: &Core,
    locator: &dyn HarnessLocator,
    req: &LaunchReq,
) -> Result<Launch, CoreError> {
    let env = base_env(locator.env().await);
    let replay_dir = core.paths().session_dir(&req.workspace_id, &req.session_id);
    let Some(harness) = req.harness else {
        let mut shell_env = core.process_env().clone();
        shell_env.extend(env.clone());
        let program = shell_program(req.shell.as_deref(), &shell_env);
        return Ok(Launch {
            plan: SpawnPlan {
                program,
                args: vec![],
                env,
                cwd: req.cwd.clone(),
                cols: req.cols,
                rows: req.rows,
                kind: SessionKind::Shell,
                replay_dir,
            },
            model_session_id: None,
            continued: false,
            hermes_home: None,
            command_after_turn_start: None,
            agy_csrf_token: None,
            api_prompt: None,
            late_prompt: None,
        });
    };
    let Some(program) = locator.resolve(harness).await else {
        // 띄우려는 하니스의 실행 파일이 없다. 그 워크스페이스를 연 화면에 알리고 요청은 실패한다(spec/03 5.5절).
        core.notify(
            NoticeTarget::WorkspaceHosts(req.workspace_id.clone()),
            NewNotice {
                kind: NoticeKind::CliNotFound,
                harness: Some(harness),
                message: format!("`{harness}` CLI를 PATH에서 찾을 수 없다. 먼저 설치한다."),
                text: Text::new("cli.not-found", [("harness", harness.to_string())]),
                actions: vec![],
            },
        );
        return Err(CoreError::failed(format!("{harness} CLI를 찾을 수 없다"))
            .with_text("cli.not-found", [("harness", harness.to_string())]));
    };
    let ws_dir = core.paths().workspace_dir(&req.workspace_id);
    let cli = core.exe_path();
    let outer_env = env.clone();
    let mut env = env;
    env.insert("ERGANE_WS_SESSION".into(), req.session_id.clone());
    env.insert(
        "ERGANE_WS_DIR".into(),
        ergane_platform::path::stored(&ws_dir),
    );
    env.insert("ERGANE_CLI".into(), ergane_platform::path::stored(&cli));

    let mut user = crate::launch_args::filter_for_session(core, harness, &req.launch_args);
    let prior = req.model_session_id.clone();
    let mut req = req.clone();
    let mut hermes_home = None;
    if harness == Harness::Hermes {
        let args = hermes::split_args(&user);
        let chat = hermes::prepare(core, &program, &outer_env, &env, &args, &req).await?;
        user = args.screen;
        req.model_session_id = Some(chat.id);
        hermes_home = Some(chat.home);
    } else {
        crate::install::prepare_for_session(core, harness).await;
    }
    let req = &req;
    let instructions = instruction_args(core, harness, req, &ws_dir, &cli).await;

    let build = |req: &LaunchReq| {
        let input = ArgsInput {
            req,
            user: &user,
            instructions: &instructions,
            ws_dir: &ws_dir,
            storage_root: core.paths().root(),
        };
        build_args(core.home(), harness, &input)
    };
    let mut built = build(req);
    let mut late_prompt = None;
    if harness != Harness::Opencode
        && req.prompt.is_some()
        && !core.pty_host().fits(&program, &built.args)
    {
        let mut without = req.clone();
        late_prompt = without.prompt.take();
        built = build(&without);
    }
    // claude는 `--add-dir`로 넘기는 워크스페이스 데이터 폴더를 처음 보면 세션마다 추가 여부를 묻는다. 미리 신뢰로 기록한다.
    // 사용자 프로젝트 폴더(cwd)는 기록하지 않는다. 실패해도 로그만 남기고 띄운다(spec/03 7.2절).
    if harness == Harness::Claude
        && let Err(e) = crate::trust::trust_claude_folder(core.home(), &ws_dir)
    {
        tracing::warn!(path = %ws_dir.display(), "claude 워크스페이스 폴더 신뢰 선점 실패: {e}");
    }
    // 이어 열 대화가 없으면 하니스 id가 바뀌거나 비어 있다. 옛 claude 기록은 id를 적지 않고도 잇는다. opencode는 id를 그대로
    // 두므로 서버에 묻는다.
    let mut continued = req.resume
        && built.model_session_id == prior
        && (prior.is_some() || harness == Harness::Claude);
    if harness == Harness::Opencode {
        continued = opencode::prepare(core, &program, &outer_env, req).await?;
        opencode::disable_own_tabs(&mut env);
    }
    let mut args = program.lead.clone();
    let lead = args.len();
    args.extend(built.args);
    if let Some(home) = &hermes_home {
        let (key, value) = crate::hermes_gateway::home_env(home);
        env.insert(key.into(), value);
        args.splice(lead..lead, crate::hermes_gateway::profile_args(home));
    }
    let mut agy_csrf_token = None;
    if harness == Harness::Agy {
        let token = uuid::Uuid::new_v4().to_string();
        env.insert(AGY_CSRF_TOKEN_ENV.into(), token.clone());
        agy_csrf_token = Some(token);
    }
    Ok(Launch {
        plan: SpawnPlan {
            program: program.exe,
            args,
            env,
            cwd: req.cwd.clone(),
            cols: req.cols,
            rows: req.rows,
            kind: SessionKind::Cli,
            replay_dir,
        },
        model_session_id: built.model_session_id,
        continued,
        hermes_home,
        command_after_turn_start: built.command_after_turn_start,
        agy_csrf_token,
        api_prompt: req
            .prompt
            .clone()
            .filter(|p| harness == Harness::Opencode && !p.is_empty())
            .map(|text| ApiPrompt {
                text,
                files: req
                    .files
                    .iter()
                    .filter_map(|p| reqwest::Url::from_file_path(p).ok())
                    .map(String::from)
                    .collect(),
            }),
        late_prompt,
    })
}

/// 목차를 맞춘 뒤 지시문을 써서 하니스별 인자로 낸다. 실패하면 로그만 남기고 빈 인자다(세션은 뜬다).
async fn instruction_args(
    core: &Core,
    harness: Harness,
    req: &LaunchReq,
    ws_dir: &Path,
    cli: &Path,
) -> Vec<String> {
    let idx = crate::memory::sync_indexes_for_launch(core, ws_dir).await;
    let text = crate::templates::render_instructions_for_cli(
        req.seat,
        core.settings().experimental_coordinator,
        req.desktop,
        cli,
        idx.global.as_deref(),
        idx.project.as_deref(),
    );
    match crate::templates::prepare_instruction_args(
        core.paths(),
        harness,
        &req.workspace_id,
        &req.session_id,
        &text,
    ) {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!(%harness, "지시문을 붙이지 못했다: {e}");
            vec![]
        }
    }
}

/// 인자 조립의 입력(파일 확인 외에는 순수).
pub struct ArgsInput<'a> {
    pub req: &'a LaunchReq,
    /// 금지 인자를 거른 사용자 실행 인자.
    pub user: &'a [String],
    pub instructions: &'a [String],
    pub ws_dir: &'a Path,
    pub storage_root: &'a Path,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BuiltArgs {
    pub args: Vec<String>,
    pub model_session_id: Option<String>,
    pub command_after_turn_start: Option<String>,
}

/// 모델·추론 강도 인자(spec/03 7.2절): claude `--model`·`--effort`, codex `-c model=`·`-c model_reasoning_effort=`,
/// agy `--model`(추론 강도는 `<모델>-<강도>`로 붙인다). 모델 없이 추론 강도만 있으면(서브의 기본 `high`, 이어 열기의
/// `subEffort`) claude `--effort <값>`, codex `-c model_reasoning_effort="<값>"`, agy `--effort <값>`만 넘긴다.
pub fn model_args(harness: Harness, model: Option<&str>, effort: Option<&str>) -> Vec<String> {
    let model = model.filter(|m| !m.is_empty());
    let effort = effort.filter(|e| !e.is_empty());
    let toml = |v: &str| serde_json::to_string(v).expect("string");
    let codex_effort = |e: &str| {
        [
            "-c".to_owned(),
            format!("model_reasoning_effort={}", toml(e)),
        ]
    };
    match (harness, model, effort) {
        // opencode와 hermes의 모델은 대화를 만드는 API로 준다(spec/03 7.7·7.8절).
        (_, None, None) | (Harness::Opencode | Harness::Hermes, _, _) => vec![],
        (Harness::Claude | Harness::Agy, None, Some(e)) => vec!["--effort".into(), e.into()],
        (Harness::Codex, None, Some(e)) => codex_effort(e).into(),
        (Harness::Claude, Some(m), e) => {
            let mut a = vec!["--model".into(), m.into()];
            if let Some(e) = e {
                a.extend(["--effort".into(), e.into()]);
            }
            a
        }
        (Harness::Codex, Some(m), e) => {
            let mut a = vec!["-c".into(), format!("model={}", toml(m))];
            if let Some(e) = e {
                a.extend(codex_effort(e));
            }
            a
        }
        (Harness::Agy, Some(m), e) => vec![
            "--model".into(),
            match e {
                Some(e) => format!("{m}-{e}"),
                None => m.into(),
            },
        ],
    }
}

/// 하니스별 인자(spec/03 7.2절 표). 순서: 사용자 인자 → 세션·이어 열기 → 접근 폴더 → 지시문 → 모델 → 이름 → 첫 프롬프트.
pub fn build_args(home: &HomeEnv, harness: Harness, i: &ArgsInput<'_>) -> BuiltArgs {
    let req = i.req;
    let fresh = !req.resume;
    let prompt = req.prompt.as_deref().filter(|p| !p.is_empty());
    let model = model_args(harness, req.model.as_deref(), req.effort.as_deref());
    let mut out = BuiltArgs {
        args: vec![],
        model_session_id: req.model_session_id.clone(),
        command_after_turn_start: None,
    };
    let a = &mut out.args;
    match harness {
        Harness::Claude => {
            a.extend(i.user.iter().cloned());
            // 이어 열 기록은 지금 하니스 세션 id(`/clear`로 바뀐다)의 것이다. 옛 기록(null)은 세션 id다.
            let claude_id = req.model_session_id.as_deref().unwrap_or(&req.session_id);
            let resumable = req.resume && claude_transcript_exists(home, claude_id);
            if req.resume && !resumable {
                tracing::info!(
                    session = req.session_id,
                    "claude 기록이 없어 새 세션으로 띄운다"
                );
            }
            // 새 세션은 세션 id로 띄운다. 이어 열 기록이 없어 새로 띄울 때는 지금 id가 세션 id여도(`/clear` 뒤 `/resume`으로
            // 돌아온 기록, 지워진 기록) 이미 쓴 id일 수 있어 새 id를 발급한다(spec/03 7.2절). 띄운 직후 그 id를 적고
            // (`transcript::adopt_claude_id`), 새 기록은 cursor가 다른 기록의 위치라 처음부터 읽힌다(spec/03 10.3절).
            let fresh_id = if resumable {
                None
            } else if !req.resume && claude_id == req.session_id {
                Some(req.session_id.clone())
            } else {
                let id = uuid::Uuid::new_v4().to_string();
                out.model_session_id = Some(id.clone());
                Some(id)
            };
            a.extend(match fresh_id {
                None => ["--resume".into(), claude_id.into()],
                Some(id) => ["--session-id".into(), id],
            });
            a.extend(["--add-dir".into(), ergane_platform::path::stored(i.ws_dir)]);
            a.extend(i.instructions.iter().cloned());
            a.extend(model);
            if fresh && let Some(t) = req.title.as_deref().filter(|t| !t.is_empty()) {
                a.extend(["--name".into(), t.into()]);
            }
            if let Some(p) = prompt {
                a.extend(["--".into(), p.into()]);
            }
        }
        Harness::Codex => {
            a.extend(i.user.iter().cloned());
            // 화면을 닫아도 공용 데몬이 남지 않게 늘 붙인다. 사용자가 이미 적었으면 codex가 되풀이를 거절하므로 한 번만 붙인다.
            // 이 옵션은 하위 명령(`resume`)과 지시문 앞에서만 받는다(exec 같은 하위 명령 뒤에서는 거절한다, 실측).
            if !i.user.iter().any(|u| u == "--no-daemon") {
                a.push("--no-daemon".into());
            }
            a.extend(writable_roots_args(
                i.storage_root,
                &codex_writable_roots(home),
            ));
            a.extend(i.instructions.iter().cloned());
            a.extend(model);
            match (&req.model_session_id, req.resume) {
                (Some(thread), true) => {
                    // 대화를 시작한 폴더와 지금 폴더가 다르면 codex가 고르기 화면을 띄우고 지시를 받지 않는다. 지금 폴더를 쓰게 한다.
                    a.extend(["-c".into(), "tui.resume_cwd=\"current\"".into()]);
                    a.extend(["resume".into(), thread.clone()]);
                }
                (None, true) => {
                    tracing::warn!(
                        session = req.session_id,
                        "codex thread id가 없어 새 세션으로 띄운다"
                    );
                }
                _ => {}
            }
            // 첫 지시의 `@경로`는 글자로만 가고 그림은 `--image`로만 붙는다. 그 옵션은 값을 여러 개 받으므로 지시 앞에 `--`를
            // 둔다.
            for file in &req.files {
                a.extend(["--image".into(), file.clone()]);
            }
            if let Some(p) = prompt {
                a.extend(["--".into(), p.into()]);
            }
        }
        Harness::Agy => {
            let late_rc = prompt.is_some() && i.user.iter().any(|u| u == REMOTE_CONTROL_ARG);
            a.extend(
                i.user
                    .iter()
                    .filter(|u| !(late_rc && *u == REMOTE_CONTROL_ARG))
                    .cloned(),
            );
            if !req.cwd.as_os_str().is_empty() {
                a.extend(["--add-dir".into(), ergane_platform::path::stored(&req.cwd)]);
            }
            a.extend(i.instructions.iter().cloned());
            a.extend(model);
            if req.resume {
                match req
                    .model_session_id
                    .as_deref()
                    .filter(|id| agy_conversation_exists(home, id))
                {
                    Some(id) => a.extend(["--conversation".into(), id.into()]),
                    None => {
                        tracing::warn!(
                            session = req.session_id,
                            "agy 대화가 없어 새 세션으로 띄운다"
                        );
                        out.model_session_id = None;
                    }
                }
            }
            a.push("--dangerously-skip-permissions".into());
            if let Some(p) = prompt {
                a.extend(["-i".into(), p.into()]);
            }
            if late_rc {
                out.command_after_turn_start = Some(REMOTE_CONTROL_COMMAND.into());
            }
        }
        Harness::Opencode => {
            a.extend(i.user.iter().cloned());
            if let Some(id) = &req.model_session_id {
                a.extend(["--session".into(), id.clone()]);
            }
        }
        Harness::Hermes => {
            a.push("chat".into());
            if !hermes::classic(i.user) {
                a.push("--tui".into());
            }
            a.extend(i.user.iter().cloned());
            if let Some(id) = &req.model_session_id {
                a.extend(["--resume".into(), id.clone()]);
            }
            if let Some(p) = prompt {
                a.extend(["-q".into(), p.into()]);
            }
        }
    }
    out
}

/// claude 기록 파일(`<claude 폴더>/projects/*/<id>.jsonl`)이 있는가. 있을 때만 `--resume`이다.
pub fn claude_transcript_exists(home: &HomeEnv, session_id: &str) -> bool {
    if !valid_session_id(session_id) {
        return false;
    }
    let Ok(rd) = std::fs::read_dir(home.claude_dir().join("projects")) else {
        return false;
    };
    rd.flatten()
        .any(|d| d.path().join(format!("{session_id}.jsonl")).is_file())
}

/// agy 대화 파일(`conversations/<id>.db`, 옛 `.pb`)이 비지 않은 파일로 있는가. agy는 없는 id를 받으면 경고만 찍고 새
/// 대화를 만들므로 앞에서 확인한다.
pub fn agy_conversation_exists(home: &HomeEnv, id: &str) -> bool {
    if !valid_session_id(id) {
        return false;
    }
    let dir = home
        .gemini_dir()
        .join("antigravity-cli")
        .join("conversations");
    ["db", "pb"].iter().any(|ext| {
        std::fs::metadata(dir.join(format!("{id}.{ext}"))).is_ok_and(|m| m.is_file() && m.len() > 0)
    })
}

fn codex_writable_roots(home: &HomeEnv) -> Vec<String> {
    std::fs::read_to_string(home.codex_dir().join("config.toml"))
        .map(|t| parse_writable_roots(&t))
        .unwrap_or_default()
}

/// codex 기본 설정의 `sandbox_workspace_write.writable_roots`(프로필 아래 값은 보지 않는다). 못 읽으면 빈 목록.
pub fn parse_writable_roots(toml: &str) -> Vec<String> {
    let section_re = regex::Regex::new(r"^\s*\[([^\]]+)\]\s*$").expect("regex");
    let dotted_re =
        regex::Regex::new(r"(^|\.)sandbox_workspace_write\.writable_roots\s*=").expect("regex");
    let mut section = String::new();
    let mut chunks: Vec<&str> = vec![];
    let mut collecting = false;
    let mut depth: i64 = 0;
    for line in toml.split('\n') {
        if !collecting && let Some(c) = section_re.captures(line) {
            section = c[1].trim().to_owned();
            continue;
        }
        let relevant = section == "sandbox_workspace_write" || dotted_re.is_match(line);
        if !collecting && (!relevant || !line.contains("writable_roots")) {
            continue;
        }
        collecting = true;
        chunks.push(line);
        depth += line.matches('[').count() as i64 - line.matches(']').count() as i64;
        if depth <= 0 && chunks.join("\n").contains(']') {
            break;
        }
    }
    let joined = chunks.join("\n");
    let array_re = regex::Regex::new(r"writable_roots\s*=\s*\[([\s\S]*?)\]").expect("regex");
    let Some(body) = array_re.captures(&joined).map(|c| c[1].to_owned()) else {
        return vec![];
    };
    let string_re = regex::Regex::new(r#"("(?:[^"\\]|\\.)*")|'([^']*)'"#).expect("regex");
    string_re
        .captures_iter(&body)
        .map(|c| match (c.get(1), c.get(2)) {
            // 큰따옴표 안의 이스케이프는 JSON과 같다.
            (Some(s), _) => serde_json::from_str(s.as_str()).unwrap_or_default(),
            (_, literal) => literal.map_or("", |m| m.as_str()).to_owned(),
        })
        .filter(|s| !s.is_empty())
        .collect()
}

/// `-c sandbox_workspace_write.writable_roots=[...]` 한 쌍. `-c`는 배열을 덮어쓰므로 기존 값에 저장소 루트를 합친다.
pub fn writable_roots_args(storage_root: &Path, existing: &[String]) -> Vec<String> {
    let root = ergane_platform::path::stored(storage_root);
    let mut roots = existing.to_vec();
    if !roots.contains(&root) {
        roots.push(root);
    }
    vec![
        "-c".into(),
        format!(
            "sandbox_workspace_write.writable_roots={}",
            serde_json::to_string(&roots).expect("roots")
        ),
    ]
}

/// 처리기는 `sessions::register`가 공유 상태와 함께 건다.
/// 이 기기에서 고를 수 있는 셸.
async fn terminal_shells() -> TerminalShellsResult {
    let env = ergane_platform::env::user_env().await;
    let text = |path: &Path| ergane_platform::path::stored(path);
    TerminalShellsResult {
        shells: ergane_platform::shell::shells(&env)
            .into_iter()
            .map(|s| TerminalShell {
                path: text(&s.path),
                name: s.name,
            })
            .collect(),
        default: text(&ergane_platform::shell::default_shell(&env)),
    }
}

pub fn register(r: &mut Registry) {
    r.handle::<methods::TerminalShells, _, _>(
        |_ctx, _p| async move { Ok(terminal_shells().await) },
    );
}

#[cfg(test)]
mod tests {
    // 잡는 결함: 모델 없이 effort만 있을 때(서브 기본 high, 이어 열기) effort를 버려 서브가 하니스 기본 강도로 뜬다.
    #[test]
    fn effort_without_model_is_passed_per_harness() {
        use super::model_args;
        use crate::harness::Harness;
        let v = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            model_args(Harness::Claude, None, Some("high")),
            v(&["--effort", "high"])
        );
        assert_eq!(
            model_args(Harness::Codex, None, Some("high")),
            v(&["-c", "model_reasoning_effort=\"high\""])
        );
        assert_eq!(
            model_args(Harness::Agy, None, Some("high")),
            v(&["--effort", "high"])
        );
        // 빈 문자열은 없는 것으로 본다. 둘 다 없으면 아무것도 넘기지 않는다.
        assert!(model_args(Harness::Claude, Some(""), Some("")).is_empty());
        // 모델이 있을 때는 그대로다.
        assert_eq!(
            model_args(Harness::Agy, Some("gemini-x"), Some("high")),
            v(&["--model", "gemini-x-high"])
        );
    }

    use super::*;

    // 잡는 결함: 사용자가 둔 쓰기 허용 폴더를 우리 `-c`가 덮어 지우거나, 프로필 아래 값까지 합쳐 넓게 연다.
    #[test]
    fn writable_roots_merge_only_default_section() {
        let toml = "model = \"x\"\n[sandbox_workspace_write]\nwritable_roots = [\n  \"/a\",\n  '/b'\n]\n[profiles.p.sandbox_workspace_write]\nwritable_roots = [\"/p\"]\n";
        let roots = parse_writable_roots(toml);
        assert_eq!(roots, ["/a", "/b"]);
        assert_eq!(
            writable_roots_args(Path::new("/r"), &roots),
            [
                "-c",
                r#"sandbox_workspace_write.writable_roots=["/a","/b","/r"]"#
            ]
        );
        assert_eq!(
            parse_writable_roots("sandbox_workspace_write.writable_roots = [\"/d\"]\n"),
            ["/d"]
        );
        // `\\`는 `\` 한 글자다. 풀지 않으면 `-c`에 다시 적을 때 겹으로 늘어 없는 폴더가 된다.
        assert_eq!(
            parse_writable_roots(
                "sandbox_workspace_write.writable_roots = [\"C:\\\\a\", 'D:\\b']\n"
            ),
            ["C:\\a", "D:\\b"]
        );
    }

    // 잡는 결함: codex 세션이 `--no-daemon` 없이 떠서 화면을 닫아도 공용 데몬이 남거나, 이어 열 때 작업 폴더가 옮겨졌으면 고르기
    // 화면이 떠 지시가 가지 않는다. 옵션을 위치 인자(지시문) 뒤에 붙이면 지시문 글자가 된다. 이어 열기가 아닐 때는 폴더 옵션을 싣지 않는다.
    // 첫 지시의 그림이 첨부되지 않거나, 지시가 그림 경로나 옵션으로 읽힌다.
    #[test]
    fn codex_args_turn_off_daemon_and_resume_in_place() {
        let home = HomeEnv::isolated(Path::new("/nonexistent-ergane-home"));
        let build = |req: &LaunchReq| {
            build_args(
                &home,
                Harness::Codex,
                &ArgsInput {
                    req,
                    user: &[],
                    instructions: &[],
                    ws_dir: Path::new("/ws"),
                    storage_root: Path::new("/storage"),
                },
            )
            .args
        };
        let at = |a: &[String], s: &str| a.iter().position(|x| x == s).unwrap();
        let fresh = LaunchReq {
            harness: Some(Harness::Codex),
            cwd: PathBuf::from("/p"),
            prompt: Some("hi".into()),
            ..Default::default()
        };
        let a = build(&fresh);
        assert!(a.contains(&"--no-daemon".to_owned()));
        assert!(!a.iter().any(|x| x.contains("tui.resume_cwd")));
        assert_eq!(a.last().map(String::as_str), Some("hi"));
        assert!(at(&a, "--no-daemon") < a.len() - 1);
        // `--image`는 값을 여러 개 받아, `--`가 없으면 지시가 그림 경로가 된다(codex 0.180.0 실측).
        let images = |prompt: Option<&str>| {
            build(&LaunchReq {
                prompt: prompt.map(String::from),
                files: vec!["/a.png".into(), "/b c.gif".into()],
                ..fresh.clone()
            })
        };
        let tail = ["--image", "/a.png", "--image", "/b c.gif", "--", "-x"].map(String::from);
        assert!(images(Some("-x")).ends_with(&tail));
        assert!(images(None).ends_with(&tail[..4]));
        // 사용자가 이미 적었으면 한 번만 간다(codex는 되풀이된 `--no-daemon`을 거절한다).
        let user = ["--no-daemon".to_owned()];
        let twice = build_args(
            &home,
            Harness::Codex,
            &ArgsInput {
                req: &fresh,
                user: &user,
                instructions: &[],
                ws_dir: Path::new("/ws"),
                storage_root: Path::new("/storage"),
            },
        )
        .args;
        assert_eq!(twice.iter().filter(|x| *x == "--no-daemon").count(), 1);

        let resume = LaunchReq {
            resume: true,
            model_session_id: Some("t1".into()),
            ..fresh.clone()
        };
        let r = build(&resume);
        let cwd = at(&r, "tui.resume_cwd=\"current\"");
        assert_eq!(r[cwd - 1], "-c");
        assert!(at(&r, "--no-daemon") < at(&r, "resume"));
        assert!(cwd < at(&r, "resume"));
        assert_eq!(r[at(&r, "resume") + 1], "t1");
        assert_eq!(r.last().map(String::as_str), Some("hi"));

        // 이어 열 thread id가 없으면 새 세션으로 뜨므로 `resume`과 폴더 옵션을 싣지 않는다.
        let no_thread = LaunchReq {
            resume: true,
            ..fresh.clone()
        };
        let n = build(&no_thread);
        assert!(!n.contains(&"resume".to_owned()));
        assert!(!n.iter().any(|x| x.contains("tui.resume_cwd")));
    }
}
