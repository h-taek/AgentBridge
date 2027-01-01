//! Ergane core 라이브러리. 에이전트 연결 로직 전부(spec/03 3절).
//!
//! 모듈마다 `register(r: &mut Registry)`로 요청·명령·알림 단추·연결 이벤트와 다른 모듈이 쓸 구현을 건다.
//! `register_all`이 모두 부르고, `start`가 기동 순서대로 core를 띄운다.

// ─── 공통 ───
pub mod codex_app_server;
pub mod env_probe;
pub mod harness;
pub mod hermes_gateway;
pub mod opencode_server;
pub mod paths;
pub mod proc;
pub mod settings;
pub(crate) mod shared_server;
pub mod shell;
pub mod types;
// ─── 서버와 연결 ───
pub mod protocol;
pub mod server;
pub mod single_instance;
// ─── 저장소와 신원 ───
pub mod attachments;
pub mod git_remote;
pub mod guard_dirs;
pub mod legacy;
pub mod takeover;
pub mod workspace_id;
pub mod workspace_store;
// ─── 세션과 PTY ───
pub mod adapter;
pub mod board;
pub mod capture;
pub mod harness_delete;
pub mod harness_name;
pub mod launch_args;
pub mod pty_host;
pub mod replay_retention;
pub mod screen;
pub mod sessions;
pub mod views;
// ─── 턴 기록과 요약 ───
pub mod compaction;
pub mod ir;
pub mod refine;
pub mod transcript;
pub mod turns;
// ─── 장기 기억 ───
pub mod memory;
// ─── 서브에이전트와 모델 ───
pub mod git;
pub mod models;
pub mod subagents;
pub mod trust;
// ─── 사용량 ───
pub mod usage;
// ─── 설치 ───
pub mod install;
pub mod templates;
// ─── 뷰어·검색·모니터·CLI ───
pub mod browser;
mod chat_server;
pub mod cli;
pub mod graph;
pub mod monitor;
pub mod search;
pub mod viewer;
pub mod whats_new;
// ─── 기반 ───
pub mod assets;
pub mod cli_dispatch;
pub mod contracts;
pub mod core;
pub mod error;
pub mod fsutil;
pub mod log;
pub mod queues;
pub mod registry;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use ergane_platform::process::{Launch, Prepare as _};

pub use crate::core::{
    Core, HostId, HostInfo, NewNotice, NoticeTarget, OpGuard, Phase, RunningGuard,
    SpawnReservation, WeakCore,
};
pub use crate::error::{CoreError, ErrorKind};
pub use crate::fsutil::atomic_write;
pub use crate::paths::{HomeEnv, Paths};
pub use crate::queues::{Lane, LockCtx, Queues};
pub use crate::registry::Registry;

/// 이 빌드의 버전. 배포본은 `<semver>`, 개발 빌드는 `<semver>+dev.<빌드 시각>`(spec/03 2.2절).
pub const VERSION: &str = env!("ERGANE_VERSION");

/// 마지막 화면이 떠난 뒤 내려가기까지 기다리는 시간(spec/03 2.1절).
pub const IDLE_GRACE: Duration = Duration::from_secs(5);

/// 모든 모듈의 처리기를 건다.
pub fn register_all(r: &mut Registry) {
    // 공통
    harness::register(r);
    types::register(r);
    shell::register(r);
    paths::register(r);
    env_probe::register(r);
    proc::register(r);
    codex_app_server::register(r);
    settings::register(r);
    // 서버와 연결
    server::register(r);
    protocol::register(r);
    single_instance::register(r);
    log::register(r);
    // 저장소와 신원
    workspace_id::register(r);
    workspace_store::register(r);
    takeover::register(r);
    git_remote::register(r);
    guard_dirs::register(r);
    attachments::register(r);
    // 세션과 PTY
    adapter::register(r);
    launch_args::register(r);
    pty_host::register(r);
    views::register(r);
    sessions::register(r);
    harness_name::register(r);
    harness_delete::register(r);
    capture::register(r);
    screen::register(r);
    replay_retention::register(r);
    board::register(r);
    // 턴 기록과 요약
    transcript::register(r);
    turns::register(r);
    ir::register(r);
    compaction::register(r);
    refine::register(r);
    // 장기 기억
    memory::register(r);
    // 서브에이전트와 모델
    subagents::register(r);
    git::register(r);
    trust::register(r);
    models::register(r);
    // 사용량
    usage::register(r);
    // 설치
    install::register(r);
    templates::register(r);
    // 뷰어·검색·모니터·CLI
    viewer::register(r);
    whats_new::register(r);
    search::register(r);
    monitor::register(r);
    browser::register(r);
    graph::register(r);
    cli::register(r);
}

/// core를 띄우는 설정.
#[derive(Debug, Clone)]
pub struct StartOptions {
    pub home: HomeEnv,
    /// 참이면 `~/ergane/dev`를 루트로 쓴다.
    pub dev: bool,
    pub idle_grace: Duration,
    /// 참이면 `logs/core.log`를 프로세스 전역 로그로 건다(`serve`).
    pub init_log: bool,
    /// core가 쓸 환경 변수(`Core::process_env`). 자식 프로세스 환경은 이것에서 만든다.
    pub env: BTreeMap<String, String>,
    /// 있으면 잠금을 잡은 뒤 이 실행 파일이 설치본(`HomeEnv::installed_exe`)이고 설치본의 `--version`이 이 버전과
    /// 같은지 본다. 아니면 잠금을 놓고 `NotInstalled`(설치 중 옛 실행 파일이 core로 뜨는 것을 막는다). 개발 core는 없음.
    pub require_installed: Option<std::path::PathBuf>,
}

impl StartOptions {
    /// 이 프로세스의 환경 변수를 그대로 쓴다(`serve`).
    pub fn new(home: HomeEnv, dev: bool) -> StartOptions {
        StartOptions::with_env(home, dev, std::env::vars().collect())
    }

    /// 환경 변수를 값으로 준다(시험).
    pub fn with_env(home: HomeEnv, dev: bool, env: BTreeMap<String, String>) -> StartOptions {
        StartOptions {
            home,
            dev,
            idle_grace: IDLE_GRACE,
            init_log: false,
            env,
            require_installed: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// 다른 core가 뜨는 중이거나 설치 중이다. `serve`는 조용히 끝난다.
    #[error("다른 core가 core.lock을 쥐고 있다")]
    AlreadyRunning,
    /// 이 실행 파일이 설치본이 아니거나 설치본이 다른 버전이다. `serve`는 0으로 끝난다(화면이 다시 띄운다).
    #[error("설치본이 아닌 실행 파일이다: {0}")]
    NotInstalled(String),
    #[error("core를 띄우지 못했다: {0}")]
    Io(#[from] std::io::Error),
}

/// 기동 순서(spec/03 2.1·2.3절): 잠금·남은 소켓 정리 → `harness_delete::recover` → `compaction::recover` →
/// `sessions::recover` → 기동 할 일(`Registry::on_startup`) → 소켓 열기·`core.json` → `transcript::catch_up`(비동기,
/// 읽기 전용이면 띄우지 않는다).
/// 소켓을 열기 전 단계가 끝나야 요청을 받는다.
///
/// 복구나 기동 할 일이 실패하면 소켓은 열되 저장소를 바꾸는 요청을 `failed`('복구 실패: <사유>, core.log 참고')로
/// 거절하는 읽기 전용으로 뜨고, `recovery-failed` 알림을 붙은 화면 모두에 둔다.
///
/// 소켓을 연 뒤 실패하면 잠금을 쥔 채 이번 기동이 만든 소켓·`core.json`을 지우고 오류를 돌려준다.
pub async fn start(opts: StartOptions) -> Result<Core, StartError> {
    start_with(opts, |_| {}).await
}

/// `start`와 같고, `configure`가 `register_all` 뒤에 처리기·구현을 덮어쓸 수 있다(시험용).
pub async fn start_with(
    opts: StartOptions,
    configure: impl FnOnce(&mut Registry),
) -> Result<Core, StartError> {
    let paths = Paths::new(&opts.home, opts.dev);
    std::fs::create_dir_all(paths.root())?;
    let lock = single_instance::InstanceLock::try_acquire(&paths.core_lock())?
        .ok_or(StartError::AlreadyRunning)?;
    if let Some(exe) = &opts.require_installed
        && let Err(why) = check_installed(&opts.home, exe)
    {
        lock.release();
        return Err(StartError::NotInstalled(why));
    }
    if opts.init_log {
        log::init(&paths)?;
    }
    single_instance::remove_stale_socket(&paths)?;

    let mut registry = Registry::new();
    register_all(&mut registry);
    registry.allow_override = true;
    configure(&mut registry);

    let core = Core::new(
        opts.home,
        paths,
        VERSION.to_owned(),
        opts.env,
        opts.idle_grace,
        registry,
    );
    *core.0.lock.lock().expect("lock") = Some(lock);

    let recoveries = [
        ("삭제 복구", harness_delete::recover(&core).await),
        ("압축 복구", compaction::recover(&core).await),
        ("세션 복구", sessions::recover(&core).await),
    ];
    run_startup_steps(&core, recoveries).await;

    let listener = server::bind(core.paths())?;
    let written =
        single_instance::write_core_json(core.paths(), core.version(), listener.endpoint());
    if let Err(e) = written {
        drop(listener);
        let _ = std::fs::remove_file(core.paths().core_sock());
        let _ = std::fs::remove_file(core.paths().core_json());
        if let Some(l) = core.0.lock.lock().expect("lock").take() {
            l.release();
        }
        return Err(e.into());
    }
    settings::initial(&core);
    match settings::start_watch(&core) {
        Ok(w) => *core.0.watcher.lock().expect("watcher") = Some(w),
        Err(e) => tracing::warn!("{e}"),
    }
    server::spawn_accept(&core, listener);
    // 읽기 전용(복구 실패)이면 원문 따라잡기(턴 기록·커서 쓰기)를 하지 않는다.
    if core.readonly_reason().is_none() {
        tokio::spawn(transcript::catch_up(core.clone()));
    }
    core.arm_idle_timer();
    tracing::info!(version = core.version(), root = %core.paths().root().display(), "core started");
    Ok(core)
}

/// 실행 파일 `exe`가 설치본이고, 설치본의 `--version`이 이 버전과 같은가. 아니면 사유.
fn check_installed(home: &HomeEnv, exe: &Path) -> Result<(), String> {
    let installed = home.installed_exe();
    let same = match (
        ergane_platform::path::real(exe),
        ergane_platform::path::real(&installed),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if !same {
        return Err(format!(
            "{} (설치본 {})",
            exe.display(),
            installed.display()
        ));
    }
    let out = std::process::Command::new(&installed)
        .arg("--version")
        .prepare(Launch::Child)
        .output()
        .map_err(|e| format!("설치본 --version을 부르지 못했다: {e}"))?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if v != VERSION {
        return Err(format!("설치본 버전 {v}, 이 실행 파일 {VERSION}"));
    }
    Ok(())
}

/// 복구 실패 알림의 standing 키.
pub const RECOVERY_FAILED_KEY: &str = "recovery-failed";

fn test_env() -> BTreeMap<String, String> {
    BTreeMap::from([
        (usage::LOOKUP_ENV.to_owned(), "off".to_owned()),
        // 이 프로세스의 실행 파일은 시험이라 색인하지 못한다.
        (
            graph::jobs::INDEXER_ENV.to_owned(),
            "/usr/bin/false".to_owned(),
        ),
    ])
}

impl Core {
    /// 시험용: 이 프로세스 안에서 `home`을 HOME으로 삼는 core를 띄운다(하니스 폴더 덮어쓰기 없음).
    /// 환경 변수는 사용량 조회와 코드 색인 끔(`test_env`)뿐이다(이 프로세스의 환경을 읽지 않는다).
    pub async fn start_in_process(home: &Path, dev: bool) -> Result<Core, StartError> {
        start(StartOptions::with_env(
            HomeEnv::isolated(home),
            dev,
            test_env(),
        ))
        .await
    }

    /// 시험용: `configure`로 처리기·구현을 가짜로 바꿔 띄운다.
    pub async fn start_in_process_with(
        home: &Path,
        dev: bool,
        configure: impl FnOnce(&mut Registry),
    ) -> Result<Core, StartError> {
        start_with(
            StartOptions::with_env(HomeEnv::isolated(home), dev, test_env()),
            configure,
        )
        .await
    }
}

/// 복구 결과를 모으고 기동 할 일(`Registry::on_startup`)을 돌린다. 실패가 있으면 읽기 전용으로 만든다.
pub(crate) async fn run_startup_steps(
    core: &Core,
    recoveries: impl IntoIterator<Item = (&'static str, Result<(), CoreError>)>,
) {
    let mut failures: Vec<String> = Vec::new();
    for (what, r) in recoveries {
        if let Err(e) = r {
            tracing::error!("{what} 실패: {e}");
            failures.push(format!("{what} — {}", e.message));
        }
    }
    // 복구 실패가 확정되면 기동 할 일이 돌기 전에 읽기 전용부터 켠다(기동 할 일이 `readonly_reason()`으로 쓰기를 건너뛴다).
    if !failures.is_empty() {
        core.set_readonly(failures.join("; "));
    }
    for f in core.0.handlers.startup.clone() {
        if let Err(e) = f(core.clone()).await {
            tracing::error!("기동 할 일 실패: {e}");
            failures.push(e.message);
        }
    }
    if !failures.is_empty() {
        let reason = failures.join("; ");
        core.set_readonly(reason.clone());
        core.set_standing_notice(
            RECOVERY_FAILED_KEY,
            Some(NewNotice {
                kind: protocol::NoticeKind::RecoveryFailed,
                harness: None,
                message: format!(
                    "복구 실패: {reason}, core.log 참고. 저장소를 바꾸는 요청은 받지 않는다."
                ),
                text: protocol::Text::new("recovery.failed", []),
                actions: vec![],
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// 설치본 자리에 `--version`으로 `version`을 내는 스크립트를 둔다.
    fn fake_installed(home: &Path, version: &str) -> std::path::PathBuf {
        let exe = HomeEnv::isolated(home).installed_exe();
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        exe
    }

    // 잡는 결함(검토 2-1): 복구 실패가 확정되기 전에 기동 할 일(표지 채우기·첨부 정리·기억 이전)이 읽기 전용 검사를 통과해 저장소를 쓴다.
    #[tokio::test]
    async fn recovery_failure_turns_readonly_before_startup_handlers() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
        let s2 = seen.clone();
        let mut r = Registry::new();
        r.on_startup(move |core| {
            let s = s2.clone();
            async move {
                *s.lock().unwrap() = Some(core.readonly_reason());
                Ok(())
            }
        });
        let home = tempfile::tempdir().unwrap();
        let he = HomeEnv::isolated(home.path());
        let core = Core::new(
            he.clone(),
            Paths::new(&he, false),
            VERSION.to_owned(),
            BTreeMap::new(),
            IDLE_GRACE,
            r,
        );
        run_startup_steps(&core, [("세션 복구", Err(CoreError::failed("망가졌다")))]).await;
        let at_handler = seen.lock().unwrap().clone().expect("처리기가 불렸다");
        assert!(
            at_handler.is_some_and(|w| w.contains("세션 복구")),
            "처리기가 돌 때 이미 읽기 전용이어야 한다"
        );
        assert!(core.readonly_reason().is_some());
    }

    // 잡는 결함(재검토 10, 검토 15): 설치본 자리에서 돌지만 설치본이 그사이 다른 버전으로 바뀌었는데 core로 뜬다.
    #[test]
    fn installed_path_with_other_version_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let exe = fake_installed(home.path(), "9.9.9");
        let why = check_installed(&HomeEnv::isolated(home.path()), &exe).unwrap_err();
        assert!(why.contains("9.9.9"), "{why}");
        let exe = fake_installed(home.path(), VERSION);
        check_installed(&HomeEnv::isolated(home.path()), &exe).unwrap();
    }
}
