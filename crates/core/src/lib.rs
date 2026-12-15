//! AgentBridge core 라이브러리. 에이전트 연결 로직 전부(spec/03 3절).
//!
//! 모듈마다 `register(r: &mut Registry)`로 요청·명령·알림 단추·연결 이벤트와 다른 모듈이 쓸 구현을 건다.
//! `register_all`이 모두 부르고, `start`가 기동 순서대로 core를 띄운다.

// ─── 공통 ───
pub mod codex_app_server;
pub mod env_probe;
pub mod harness;
pub mod paths;
pub mod proc;
pub mod settings;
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
pub mod cli;
pub mod monitor;
pub mod search;
pub mod viewer;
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

use std::path::Path;
use std::time::Duration;

pub use crate::core::{Core, HostId, HostInfo, NewNotice, NoticeTarget, WeakCore};
pub use crate::error::{CoreError, ErrorKind};
pub use crate::fsutil::atomic_write;
pub use crate::paths::{HomeEnv, Paths};
pub use crate::queues::{Lane, Queues};
pub use crate::registry::Registry;

/// 이 빌드의 버전. 배포본은 `<semver>`, 개발 빌드는 `<semver>+dev.<빌드 시각>`(spec/03 2.2절).
pub const VERSION: &str = env!("AGENTBRIDGE_VERSION");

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
    cli_dispatch::register(r);
    // 저장소와 신원
    workspace_id::register(r);
    workspace_store::register(r);
    takeover::register(r);
    git_remote::register(r);
    guard_dirs::register(r);
    legacy::register(r);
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
    search::register(r);
    monitor::register(r);
    cli::register(r);
}

/// core를 띄우는 설정.
#[derive(Debug, Clone)]
pub struct StartOptions {
    pub home: HomeEnv,
    /// 참이면 `~/agentbridge/dev`를 루트로 쓴다.
    pub dev: bool,
    pub idle_grace: Duration,
    /// 참이면 `logs/core.log`를 프로세스 전역 로그로 건다(`serve`).
    pub init_log: bool,
}

impl StartOptions {
    pub fn new(home: HomeEnv, dev: bool) -> StartOptions {
        StartOptions { home, dev, idle_grace: IDLE_GRACE, init_log: false }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// 다른 core가 뜨는 중이거나 설치 중이다. `serve`는 조용히 끝난다.
    #[error("다른 core가 core.lock을 쥐고 있다")]
    AlreadyRunning,
    #[error("core를 띄우지 못했다: {0}")]
    Io(#[from] std::io::Error),
}

/// 기동 순서(spec/03 2.1·2.3절): 잠금·남은 소켓 정리 → `harness_delete::recover` → `compaction::recover` →
/// `sessions::recover` → 소켓 열기·`core.json` → `transcript::catch_up`(비동기). 소켓을 열기 전 단계가 끝나야 요청을 받는다.
pub async fn start(opts: StartOptions) -> Result<Core, StartError> {
    start_with(opts, |_| {}).await
}

/// `start`와 같고, `configure`가 `register_all` 뒤에 처리기·구현을 덮어쓸 수 있다(시험용).
pub async fn start_with(opts: StartOptions, configure: impl FnOnce(&mut Registry)) -> Result<Core, StartError> {
    let paths = Paths::new(&opts.home, opts.dev);
    std::fs::create_dir_all(paths.root())?;
    let lock = single_instance::InstanceLock::try_acquire(&paths.core_lock())?.ok_or(StartError::AlreadyRunning)?;
    if opts.init_log {
        log::init(&paths)?;
    }
    single_instance::remove_stale_socket(&paths)?;

    let mut registry = Registry::new();
    register_all(&mut registry);
    registry.allow_override = true;
    configure(&mut registry);

    let core = Core::new(opts.home, paths, VERSION.to_owned(), opts.idle_grace, registry);
    *core.0.lock.lock().expect("lock") = Some(lock);

    if let Err(e) = harness_delete::recover(&core).await {
        tracing::error!("삭제 복구 실패: {e}");
    }
    if let Err(e) = compaction::recover(&core).await {
        tracing::error!("압축 복구 실패: {e}");
    }
    if let Err(e) = sessions::recover(&core).await {
        tracing::error!("세션 복구 실패: {e}");
    }

    let listener = server::bind(core.paths())?;
    single_instance::write_core_json(core.paths(), core.version())?;
    settings::initial(&core);
    match settings::start_watch(&core) {
        Ok(w) => *core.0.watcher.lock().expect("watcher") = Some(w),
        Err(e) => tracing::warn!("{e}"),
    }
    server::spawn_accept(&core, listener);
    tokio::spawn(transcript::catch_up(core.clone()));
    core.arm_idle_timer();
    tracing::info!(version = core.version(), root = %core.paths().root().display(), "core started");
    Ok(core)
}

impl Core {
    /// 시험용: 이 프로세스 안에서 `home`을 HOME으로 삼는 core를 띄운다(하니스 폴더 덮어쓰기 없음).
    pub async fn start_in_process(home: &Path, dev: bool) -> Result<Core, StartError> {
        start(StartOptions::new(HomeEnv::isolated(home), dev)).await
    }

    /// 시험용: `configure`로 처리기·구현을 가짜로 바꿔 띄운다.
    pub async fn start_in_process_with(
        home: &Path,
        dev: bool,
        configure: impl FnOnce(&mut Registry),
    ) -> Result<Core, StartError> {
        start_with(StartOptions::new(HomeEnv::isolated(home), dev), configure).await
    }
}
