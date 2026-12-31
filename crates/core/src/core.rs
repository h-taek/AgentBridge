//! `Core`: 도는 core 하나의 상태. 모듈들이 이것으로 경로·쓰기 줄·설정·다른 모듈의 구현을 얻고 이벤트를 보낸다.
//!
//! 수명(spec/03 2.1·2.2절)은 한 잠금 아래의 상태 하나(`Life`)다: 단계(Running → Closing → Stopped), 붙은 화면,
//! 유예 세대, 수락된 작업 수, 세션 기동 예약 수, 읽기 전용 사유. 화면 붙기·유예 판정·교체 판정·작업 수락이 모두 이
//! 잠금 안에서 일어나므로 경계에서 `hello` 성공과 `closing` 중 하나만 보인다.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use tokio::sync::{Notify, mpsc, watch};

use crate::contracts::fake;
use crate::contracts::{
    CompactionTrigger, PtyHost, RunningSessions, SessionDirectory, SessionLifecycle, SessionNames,
    SubagentOps, TurnEvents, UsageView, ViewerLookup,
};
use crate::error::{CoreError, ErrorKind};
use crate::harness::Harness;
use crate::paths::{HomeEnv, Paths};
use crate::protocol::codec::encode_event;
use crate::protocol::{
    App, CloseReason, CoreClosingParams, Event, NoticeButton, NoticeEvent, NoticeKind, Text,
    WorkspaceRef,
};
use crate::queues::Queues;
use crate::registry::{
    BoxFuture, CliEntry, HostFn, HostOverflowFn, HostWorkspacesFn, NoticeActionFn, Registry,
    RequestEntry, ServiceSlots, ShutdownFn, StartupFn, WorkspaceFn, WorkspaceRegistered,
    WorkspaceRegisteredFn,
};
use crate::server::conn::ConnShared;
use crate::settings;
use crate::single_instance::InstanceLock;

/// 화면 연결 id(`hello`의 `hostId`).
pub type HostId = String;

/// 워크스페이스를 지우기 전에 다른 화면이 저장하고 닫기를 기다리는 상한(단계마다).
pub const RELEASE_LIMIT: Duration = Duration::from_secs(20);
/// 내려갈 때 수락한 작업을 기다리는 상한.
pub const DRAIN_LIMIT: Duration = Duration::from_secs(10);
/// 내려갈 때 연결마다 남은 줄을 다 쓰기를 기다리는 상한.
const FLUSH_LIMIT: Duration = Duration::from_secs(1);

// ─── 수명 상태 ───

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Running,
    Closing,
    Stopped,
}

/// 다른 기기에서 SSH로 붙은 화면의 신원(`hello`의 `remote` · `clientId`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Remote {
    pub client_id: Option<String>,
}

struct HostEntry {
    app: Option<App>,
    remote: Option<Remote>,
    conn: Arc<ConnShared>,
    attached_seq: u64,
    focus_seq: u64,
    workspaces: Vec<String>,
}

/// 붙은 화면 하나의 정보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub host_id: HostId,
    pub app: Option<App>,
    /// 다른 기기에서 SSH로 붙었다. 세션과 core의 수명을 정할 때 세지 않는다(spec/03 2.1 · 7.4절).
    pub remote: bool,
    /// 붙은 순서(작을수록 먼저).
    pub attached_seq: u64,
    /// 마지막 `host.focus` 순서. 0이면 초점을 받은 적이 없다.
    pub focus_seq: u64,
    /// `host.workspaces.set`이 알린 워크스페이스 id.
    pub workspaces: Vec<String>,
}

/// 수명 상태. 모든 전이는 `Core`의 한 잠금 아래에서 한다.
pub(crate) struct Life {
    phase: Phase,
    hosts: BTreeMap<HostId, HostEntry>,
    seq: u64,
    idle_generation: u64,
    ops: u64,
    spawn_reservations: u32,
    /// 도는 세션 수(`SpawnReservation::commit`이 올리고 `RunningGuard`가 내린다).
    running_sessions: u32,
    readonly: Option<String>,
    /// 내려가기로 정한 이유. Closing으로 넘어가는 전이가 같은 잠금 안에서 적는다(Running이면 없다).
    close_reason: Option<CloseReason>,
}

impl Life {
    fn new() -> Life {
        Life {
            phase: Phase::Running,
            hosts: BTreeMap::new(),
            seq: 0,
            idle_generation: 0,
            ops: 0,
            spawn_reservations: 0,
            running_sessions: 0,
            readonly: None,
            close_reason: None,
        }
    }

    fn running(&self) -> Result<(), CoreError> {
        match self.phase {
            Phase::Running => Ok(()),
            // 수락을 거절하는 `closing`에도 이유를 싣는다 — 화면이 일반 종료를 교체로 오해하지 않게(spec/03 5.1절).
            _ => {
                let mut e = CoreError::closing();
                e.close_reason = self.close_reason;
                Err(e)
            }
        }
    }

    /// 붙인다. 같은 `clientId`로 먼저 붙어 있던 `remote` 화면이 있으면 그 연결도 돌려준다(부른 쪽이 닫는다).
    fn attach_host(
        &mut self,
        app: Option<App>,
        remote: Option<Remote>,
        conn: Arc<ConnShared>,
    ) -> Result<(HostId, Option<Arc<ConnShared>>), CoreError> {
        self.running()?;
        let replaced = remote
            .as_ref()
            .filter(|r| r.client_id.is_some())
            .and_then(|r| self.hosts.values().find(|e| e.remote.as_ref() == Some(r)))
            .map(|e| e.conn.clone());
        // 이 기기의 화면이 붙을 때만 걸려 있던 유예를 무른다.
        if remote.is_none() {
            self.idle_generation += 1;
        }
        self.seq += 1;
        let host_id = format!("host-{}", self.seq);
        self.hosts.insert(
            host_id.clone(),
            HostEntry {
                app,
                remote,
                conn,
                attached_seq: self.seq,
                focus_seq: 0,
                workspaces: vec![],
            },
        );
        Ok((host_id, replaced))
    }

    /// 이 기기의 화면(`remote`가 아닌 것)이 붙어 있다.
    fn has_local_host(&self) -> bool {
        self.hosts.values().any(|e| e.remote.is_none())
    }

    /// 뺐으면 참.
    fn detach_host(&mut self, host_id: &str) -> bool {
        self.hosts.remove(host_id).is_some()
    }

    /// 이 기기의 화면이 없고 Running이면 유예 세대를 열어 돌려준다.
    fn arm_idle(&mut self) -> Option<u64> {
        if self.phase != Phase::Running || self.has_local_host() {
            return None;
        }
        self.idle_generation += 1;
        Some(self.idle_generation)
    }

    /// 유예가 끝났다. 그사이 화면이 붙지 않았으면 Closing으로 넘어가고 참.
    fn idle_fire(&mut self, generation: u64) -> bool {
        if self.phase == Phase::Running
            && !self.has_local_host()
            && self.idle_generation == generation
        {
            self.phase = Phase::Closing;
            self.close_reason = Some(CloseReason::Idle);
            return true;
        }
        false
    }

    fn begin_op(&mut self, mutating: bool) -> Result<(), CoreError> {
        self.running()?;
        if mutating && let Some(r) = &self.readonly {
            return Err(readonly_error(r));
        }
        self.ops += 1;
        Ok(())
    }

    /// 끝났고 남은 작업이 없으면 참.
    fn end_op(&mut self) -> bool {
        self.ops -= 1;
        self.ops == 0
    }

    fn reserve_spawn(&mut self) -> Result<(), CoreError> {
        self.running()?;
        if let Some(r) = &self.readonly {
            return Err(readonly_error(r));
        }
        self.spawn_reservations += 1;
        self.ops += 1; // 예약이 함께 쥐는 수락 작업
        Ok(())
    }

    /// 도는 세션 + 기동 예약.
    fn session_count(&self) -> u32 {
        self.running_sessions + self.spawn_reservations
    }

    /// `core.replace`: 도는 세션 + 기동 예약이 `expected`와 같으면 Closing으로 넘어간다.
    fn try_replace(&mut self, expected: u32) -> Result<(), CoreError> {
        self.running()?;
        let total = self.session_count();
        if total != expected {
            return Err(
                CoreError::new(ErrorKind::SessionsChanged, "도는 세션 수가 바뀌었다")
                    .with_running_sessions(total),
            );
        }
        self.phase = Phase::Closing;
        self.close_reason = Some(CloseReason::Replace);
        Ok(())
    }

    /// Running이면 Closing으로 넘어가고 참.
    fn begin_close(&mut self, reason: CloseReason) -> bool {
        if self.phase == Phase::Running {
            self.phase = Phase::Closing;
            self.close_reason = Some(reason);
            return true;
        }
        false
    }

    fn info(id: &str, e: &HostEntry) -> HostInfo {
        HostInfo {
            host_id: id.to_owned(),
            app: e.app,
            remote: e.remote.is_some(),
            attached_seq: e.attached_seq,
            focus_seq: e.focus_seq,
            workspaces: e.workspaces.clone(),
        }
    }
}

fn readonly_error(reason: &str) -> CoreError {
    CoreError::failed(format!("복구 실패: {reason}, core.log 참고"))
        .with_text("recovery.failed", [])
}

/// 수락된 작업. 떨어지면 수가 준다. core는 내려갈 때 이것이 모두 떨어질 때까지(최대 10초) 기다린다.
pub struct OpGuard {
    core: WeakCore,
}

impl Drop for OpGuard {
    fn drop(&mut self) {
        if let Some(core) = self.core.upgrade() {
            let idle = core.0.life.lock().expect("life").end_op();
            if idle {
                core.0.ops_idle.notify_waiters();
            }
        }
    }
}

/// 세션 기동 예약. 기동에 성공하면 `commit`으로 도는 세션으로 바꾸고, 실패하면 떨어뜨린다.
///
/// 예약은 수락된 작업(`OpGuard`) 하나를 함께 쥔다. 그래서 요청 밖(백그라운드)에서 기동해도 core는 내려갈 때 이 예약이
/// `commit`되거나 떨어질 때까지(최대 10초) 기다린다.
///
/// 잠금 순서: `commit`과 돌려받은 `OpGuard`를 떨어뜨리는 일은 `Core`의 수명 잠금을 잡는다. 그래서 둘 다 자기 맵 잠금
/// (세션 맵·뷰어 맵) 밖에서 부른다(`Core::if_host_alive`는 수명 잠금 안에서 자기 맵 잠금을 잡는 순서다).
pub struct SpawnReservation {
    core: Option<WeakCore>,
    op: Option<OpGuard>,
}

impl SpawnReservation {
    /// 예약을 같은 수명 잠금 안에서 도는 세션 하나로 바꾼다. 돌려받은 `RunningGuard`는 세션이 끝날 때 떨어뜨린다.
    /// 그 사이 `core.replace`가 세는 수(도는 세션 + 예약)는 변하지 않는다. 함께 쥐던 수락 작업(`OpGuard`)도 돌려준다 —
    /// 부른 쪽은 세션 맵 등록(`on_shutdown`이 정리할 목록에 넣기)을 마친 뒤 그것을 떨어뜨린다.
    pub fn commit(mut self) -> (RunningGuard, OpGuard) {
        let core = self.core.take().expect("예약은 한 번만 바꾼다");
        let op = self.op.take().expect("예약은 한 번만 바꾼다");
        if let Some(c) = core.upgrade() {
            let mut life = c.0.life.lock().expect("life");
            life.spawn_reservations -= 1;
            life.running_sessions += 1;
        }
        (RunningGuard { core }, op)
    }
}

impl Drop for SpawnReservation {
    fn drop(&mut self) {
        if let Some(core) = self.core.take().and_then(|w| w.upgrade()) {
            core.0.life.lock().expect("life").spawn_reservations -= 1;
        }
    }
}

/// 도는 세션 하나. 세션 프로세스가 끝나면 떨어뜨린다.
pub struct RunningGuard {
    core: WeakCore,
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        if let Some(core) = self.core.upgrade() {
            core.0.life.lock().expect("life").running_sessions -= 1;
        }
    }
}

// ─── 알림 ───

/// 보낼 알림. `noticeId`는 core가 붙인다.
#[derive(Debug, Clone, PartialEq)]
pub struct NewNotice {
    pub kind: NoticeKind,
    pub harness: Option<Harness>,
    pub message: String,
    pub text: Text,
    pub actions: Vec<NoticeButton>,
}

/// 알림을 받을 화면.
#[derive(Debug, Clone, PartialEq)]
pub enum NoticeTarget {
    All,
    Host(HostId),
    WorkspaceHosts(String),
}

#[derive(Default)]
struct Notices {
    next: u64,
    issued: HashMap<String, (NoticeKind, Option<Harness>)>,
    /// 조건이 이어지는 동안 새로 붙는 화면에도 보이는 알림(예: 깨진 설정 파일).
    standing: BTreeMap<String, NoticeEvent>,
}

/// 열린 연결. `closed`가 서면(내려가며 연결을 닫은 뒤) 새로 들어온 연결은 바로 닫는다.
#[derive(Default)]
struct Conns {
    map: HashMap<u64, Arc<ConnShared>>,
    closed: bool,
}

// ─── 세션별 작업 줄 ───

/// 세션마다 수락 순서대로 하나씩 도는 작업 줄(`Registry::handle_session_ordered`).
#[derive(Default)]
pub(crate) struct SessionJobs {
    lanes: Mutex<HashMap<String, mpsc::UnboundedSender<BoxFuture<'static, ()>>>>,
}

impl SessionJobs {
    /// 그 세션의 줄 끝에 넣는다. 일이 없는 줄의 작업자는 끝나고, 다음 일이 오면 새로 뜬다.
    pub(crate) fn enqueue(self: &Arc<Self>, session_id: String, job: BoxFuture<'static, ()>) {
        let mut lanes = self.lanes.lock().expect("session jobs");
        let job = match lanes.get(&session_id) {
            Some(tx) => match tx.send(job) {
                Ok(()) => return,
                Err(e) => e.0,
            },
            None => job,
        };
        let (tx, mut rx) = mpsc::unbounded_channel::<BoxFuture<'static, ()>>();
        let _ = tx.send(job);
        lanes.insert(session_id.clone(), tx);
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let next = {
                    let mut lanes = me.lanes.lock().expect("session jobs");
                    match rx.try_recv() {
                        Ok(j) => Some(j),
                        Err(_) => {
                            lanes.remove(&session_id);
                            None
                        }
                    }
                };
                match next {
                    // 따로 띄워 기다린다. 일 하나가 패닉해도 작업자는 다음 일로 간다.
                    Some(j) => {
                        let _ = tokio::spawn(j).await;
                    }
                    None => break,
                }
            }
        });
    }
}

// ─── 모듈 사이 구현 ───

pub(crate) struct Services {
    pub pty_host: Arc<dyn PtyHost>,
    pub turn_events: Arc<dyn TurnEvents>,
    pub compaction_trigger: Arc<dyn CompactionTrigger>,
    pub subagent_ops: Arc<dyn SubagentOps>,
    pub running_sessions: Arc<dyn RunningSessions>,
    pub usage_view: Arc<dyn UsageView>,
    pub session_directory: Arc<dyn SessionDirectory>,
    pub viewer_lookup: Arc<dyn ViewerLookup>,
    pub session_names: Arc<dyn SessionNames>,
    pub session_lifecycle: Arc<dyn SessionLifecycle>,
}

impl Services {
    fn fill(s: ServiceSlots) -> Services {
        Services {
            pty_host: s
                .pty_host
                .unwrap_or_else(|| Arc::new(fake::FakePtyHost::default())),
            turn_events: s
                .turn_events
                .unwrap_or_else(|| Arc::new(fake::FakeTurnEvents::default())),
            compaction_trigger: s
                .compaction_trigger
                .unwrap_or_else(|| Arc::new(fake::FakeCompactionTrigger::default())),
            subagent_ops: s
                .subagent_ops
                .unwrap_or_else(|| Arc::new(fake::FakeSubagentOps::default())),
            running_sessions: s
                .running_sessions
                .unwrap_or_else(|| Arc::new(fake::FakeRunningSessions::default())),
            usage_view: s
                .usage_view
                .unwrap_or_else(|| Arc::new(fake::FakeUsageView::default())),
            session_directory: s
                .session_directory
                .unwrap_or_else(|| Arc::new(fake::FakeSessionDirectory::default())),
            viewer_lookup: s
                .viewer_lookup
                .unwrap_or_else(|| Arc::new(fake::FakeViewerLookup::default())),
            session_names: s
                .session_names
                .unwrap_or_else(|| Arc::new(fake::FakeSessionNames::default())),
            session_lifecycle: s
                .session_lifecycle
                .unwrap_or_else(|| Arc::new(fake::FakeSessionLifecycle::default())),
        }
    }
}

pub(crate) struct Handlers {
    pub requests: HashMap<&'static str, RequestEntry>,
    pub cli: BTreeMap<String, CliEntry>,
    pub notice_actions: HashMap<NoticeKind, NoticeActionFn>,
    pub workspace_registered: Vec<WorkspaceRegisteredFn>,
    pub host_workspaces: Vec<HostWorkspacesFn>,
    pub host_detached: Vec<HostFn>,
    pub host_overflow: Option<HostOverflowFn>,
    pub cli_max_words: usize,
    pub shutdown: Vec<ShutdownFn>,
    pub startup: Vec<StartupFn>,
    pub sessions_changed: Vec<WorkspaceFn>,
}

/// `Core::begin_workspace_delete`의 표시.
pub struct DeletingWorkspace(Core, String);

impl Drop for DeletingWorkspace {
    fn drop(&mut self) {
        self.0
            .0
            .deleting_workspaces
            .lock()
            .expect("deleting")
            .remove(&self.1);
    }
}

pub fn deleting_error() -> CoreError {
    CoreError::busy("지우는 중인 프로젝트다").with_text("workspace.deleting", [])
}

// ─── Core ───

pub(crate) struct CoreInner {
    pub home: HomeEnv,
    pub paths: Paths,
    pub version: String,
    pub env: BTreeMap<String, String>,
    pub idle_grace: Duration,
    pub queues: Queues,
    pub handlers: Handlers,
    pub services: Services,
    pub(crate) life: Mutex<Life>,
    ops_idle: Notify,
    conns: Mutex<Conns>,
    pub(crate) session_jobs: Arc<SessionJobs>,
    notices: Mutex<Notices>,
    settings: Mutex<settings::Loaded>,
    graph: Arc<crate::graph::jobs::Jobs>,
    monitors: crate::monitor::Items,
    /// 워크스페이스마다 성공한 최초 초기화 처리기 번호.
    registered_workspaces: Mutex<HashMap<String, HashSet<usize>>>,
    /// 지우는 중인 워크스페이스(`workspace.delete`).
    deleting_workspaces: Mutex<HashSet<String>>,
    /// 지우기 전에 다른 화면의 답을 기다리는 상한.
    release_limit: Mutex<Duration>,
    closing_tx: watch::Sender<bool>,
    stopped_tx: watch::Sender<bool>,
    pub(crate) lock: Mutex<Option<InstanceLock>>,
    pub(crate) accept_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    pub(crate) watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

/// 도는 core. 복제는 같은 core를 가리킨다.
#[derive(Clone)]
pub struct Core(pub(crate) Arc<CoreInner>);

/// 백그라운드 작업이 core를 붙잡지 않게 쥐는 약한 참조.
#[derive(Clone)]
pub struct WeakCore(Weak<CoreInner>);

impl WeakCore {
    pub fn upgrade(&self) -> Option<Core> {
        self.0.upgrade().map(Core)
    }
}

impl Core {
    pub(crate) fn new(
        home: HomeEnv,
        paths: Paths,
        version: String,
        env: BTreeMap<String, String>,
        idle_grace: Duration,
        registry: Registry,
    ) -> Core {
        let Registry {
            requests,
            cli,
            cli_max_words,
            notice_actions,
            workspace_registered,
            host_workspaces,
            host_detached,
            host_overflow,
            shutdown,
            startup,
            sessions_changed,
            services,
            ..
        } = registry;
        let loaded = settings::load(&paths.settings_json());
        Core(Arc::new(CoreInner {
            home,
            paths,
            version,
            env,
            idle_grace,
            queues: Queues::new(),
            handlers: Handlers {
                requests,
                cli,
                cli_max_words,
                notice_actions,
                workspace_registered,
                host_workspaces,
                host_detached,
                host_overflow,
                shutdown,
                startup,
                sessions_changed,
            },
            services: Services::fill(services),
            life: Mutex::new(Life::new()),
            ops_idle: Notify::new(),
            conns: Mutex::default(),
            session_jobs: Arc::default(),
            notices: Mutex::default(),
            settings: Mutex::new(loaded),
            graph: Arc::default(),
            monitors: Default::default(),
            registered_workspaces: Mutex::default(),
            deleting_workspaces: Mutex::default(),
            release_limit: Mutex::new(RELEASE_LIMIT),
            closing_tx: watch::channel(false).0,
            stopped_tx: watch::channel(false).0,
            lock: Mutex::new(None),
            accept_task: Mutex::new(None),
            watcher: Mutex::new(None),
        }))
    }

    pub fn downgrade(&self) -> WeakCore {
        WeakCore(Arc::downgrade(&self.0))
    }

    // ─── 환경 ───

    pub fn home(&self) -> &HomeEnv {
        &self.0.home
    }
    pub fn paths(&self) -> &Paths {
        &self.0.paths
    }
    pub fn version(&self) -> &str {
        &self.0.version
    }
    pub fn is_dev(&self) -> bool {
        self.0.paths.is_dev()
    }
    pub fn queues(&self) -> &Queues {
        &self.0.queues
    }
    /// core가 뜰 때의 환경 변수. 자식 프로세스 환경은 `std::env`가 아니라 이것에서 만든다(시험이 값으로 넣는다).
    pub fn process_env(&self) -> &BTreeMap<String, String> {
        &self.0.env
    }
    /// 이 core의 실행 파일 경로(지시문의 `ERGANE_CLI`). 개발 core는 개발 빌드 실행 파일이다.
    pub fn exe_path(&self) -> PathBuf {
        std::env::current_exe().unwrap_or_else(|_| self.0.home.installed_exe())
    }

    // ─── 설정 ───

    /// 지금 설정 값(틀린 키는 기본값으로 채운 것).
    pub fn settings(&self) -> settings::SettingsValues {
        self.0.settings.lock().expect("settings").values.clone()
    }
    pub(crate) fn settings_loaded(&self) -> settings::Loaded {
        self.0.settings.lock().expect("settings").clone()
    }
    /// 바뀌었으면 참.
    pub(crate) fn replace_settings(&self, l: settings::Loaded) -> bool {
        let mut s = self.0.settings.lock().expect("settings");
        if *s == l {
            return false;
        }
        *s = l;
        true
    }

    pub(crate) fn graph(&self) -> &Arc<crate::graph::jobs::Jobs> {
        &self.0.graph
    }

    pub(crate) fn monitors(&self) -> &crate::monitor::Items {
        &self.0.monitors
    }

    // ─── 다른 모듈의 구현 ───

    pub fn pty_host(&self) -> Arc<dyn PtyHost> {
        self.0.services.pty_host.clone()
    }
    pub fn turn_events(&self) -> Arc<dyn TurnEvents> {
        self.0.services.turn_events.clone()
    }
    pub fn compaction_trigger(&self) -> Arc<dyn CompactionTrigger> {
        self.0.services.compaction_trigger.clone()
    }
    pub fn subagent_ops(&self) -> Arc<dyn SubagentOps> {
        self.0.services.subagent_ops.clone()
    }
    pub fn running_sessions(&self) -> Arc<dyn RunningSessions> {
        self.0.services.running_sessions.clone()
    }
    pub fn usage_view(&self) -> Arc<dyn UsageView> {
        self.0.services.usage_view.clone()
    }
    pub fn session_directory(&self) -> Arc<dyn SessionDirectory> {
        self.0.services.session_directory.clone()
    }
    pub fn viewer_lookup(&self) -> Arc<dyn ViewerLookup> {
        self.0.services.viewer_lookup.clone()
    }
    pub fn session_names(&self) -> Arc<dyn SessionNames> {
        self.0.services.session_names.clone()
    }
    pub fn session_lifecycle(&self) -> Arc<dyn SessionLifecycle> {
        self.0.services.session_lifecycle.clone()
    }

    // ─── 수명 ───

    pub fn phase(&self) -> Phase {
        self.0.life.lock().expect("life").phase
    }

    /// core가 내려가는 중이거나 내려갔다. 새 요청은 `closing`으로 거절된다.
    pub fn is_closing(&self) -> bool {
        self.phase() != Phase::Running
    }

    /// 내려가는 중이거나 내려갔으면 그 이유(Running이면 없다). `hello`가 `closing`에 싣는다.
    pub fn close_reason(&self) -> Option<CloseReason> {
        self.0.life.lock().expect("life").close_reason
    }

    /// 복구가 실패해 저장소를 바꾸는 요청을 거절하는 중이면 그 사유.
    pub fn readonly_reason(&self) -> Option<String> {
        self.0.life.lock().expect("life").readonly.clone()
    }

    pub(crate) fn set_readonly(&self, reason: String) {
        self.0.life.lock().expect("life").readonly = Some(reason);
    }

    /// 요청 하나를 수락한다. 내려가는 중이면 `closing`, 읽기 전용인데 `mutating`이면 `failed`.
    pub(crate) fn begin_op(&self, mutating: bool) -> Result<OpGuard, CoreError> {
        self.0.life.lock().expect("life").begin_op(mutating)?;
        Ok(OpGuard {
            core: self.downgrade(),
        })
    }

    /// 세션 기동 예약(B3-2가 PTY를 띄우기 전에 잡는다). 기동에 성공하면 `SpawnReservation::commit`으로
    /// 도는 세션으로 바꾸고, 실패하면 떨어뜨린다. `core.replace`는 도는 세션 수와 이 예약 수를 함께 본다.
    /// 내려가는 중이면 `closing`, 읽기 전용이면 `failed`.
    pub fn reserve_spawn(&self) -> Result<SpawnReservation, CoreError> {
        self.0.life.lock().expect("life").reserve_spawn()?;
        Ok(SpawnReservation {
            core: Some(self.downgrade()),
            op: Some(OpGuard {
                core: self.downgrade(),
            }),
        })
    }

    /// 도는 세션 수 + 기동 예약 수(`hello`의 `runningSessions`, `core.replace`가 견주는 수).
    pub fn session_count(&self) -> u32 {
        self.0.life.lock().expect("life").session_count()
    }

    /// `core.replace`의 판정. 수명 잠금 안의 수(도는 세션 + 예약)만 본다. 맞으면 Closing으로 넘어간다.
    pub(crate) fn try_replace(&self, expected: u32) -> Result<(), CoreError> {
        self.0.life.lock().expect("life").try_replace(expected)
    }

    /// 내려가기를 시작할 때까지 기다린다. 기다리기만 하는 요청은 이때 끝낸다 — 그 요청이 내려가기를 늦추지 않게(spec/03 2.1절).
    pub(crate) async fn closing(&self) {
        let mut rx = self.0.closing_tx.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }

    // ─── 연결 ───

    /// 연결을 목록에 넣는다. 이미 연결을 닫은 뒤(내려가는 중)면 넣지 않고 거짓 — 부른 쪽이 그 연결을 닫는다.
    pub(crate) fn register_conn(&self, conn: Arc<ConnShared>) -> bool {
        let mut c = self.0.conns.lock().expect("conns");
        if c.closed {
            return false;
        }
        c.map.insert(conn.id, conn);
        true
    }

    pub(crate) fn unregister_conn(&self, id: u64) {
        self.0.conns.lock().expect("conns").map.remove(&id);
    }

    // ─── 붙은 화면 ───

    pub(crate) fn attach_host(
        &self,
        app: Option<App>,
        remote: Option<Remote>,
        conn: Arc<ConnShared>,
    ) -> Result<HostId, CoreError> {
        let (id, replaced) = self
            .0
            .life
            .lock()
            .expect("life")
            .attach_host(app, remote, conn)?;
        if let Some(old) = replaced {
            old.kill();
        }
        Ok(id)
    }

    /// 이 기기의 데스크톱 앱. 여럿이면 먼저 붙은 것.
    pub fn local_desktop(&self) -> Option<HostId> {
        self.hosts()
            .into_iter()
            .filter(|h| h.app == Some(App::Desktop) && !h.remote)
            .min_by_key(|h| h.attached_seq)
            .map(|h| h.host_id)
    }

    /// 연결이 끊긴 화면을 뺀다. 마지막 화면이었으면 내려가기 유예를 건다.
    /// 내려가는 중이면 끊김 처리를 띄우지 않는다(`on_shutdown`이 모두 정리한다).
    /// 끊김 처리기마다 수락 작업(`OpGuard`)을 Running 확인과 같은 잠금 안에서 잡고, 처리기가 끝날 때까지 쥔다.
    /// 그래서 내려가기는 끊김 처리가 끝난 뒤에 `on_shutdown`으로 간다. 처리기 호출은 잠금 밖이다.
    pub(crate) fn detach_host(&self, host_id: &HostId) {
        let handlers = self.0.handlers.host_detached.clone();
        let (removed, generation, guards) = {
            let mut life = self.0.life.lock().expect("life");
            let removed = life.detach_host(host_id) && life.phase == Phase::Running;
            // 가드는 수를 올리는 잠금 안에서 처리기 수만큼 미리 만든다(떨어뜨리는 일은 잠금 밖).
            let guards: Vec<OpGuard> = if removed {
                life.ops += handlers.len() as u64;
                (0..handlers.len())
                    .map(|_| OpGuard {
                        core: self.downgrade(),
                    })
                    .collect()
            } else {
                vec![]
            };
            (
                removed,
                if removed { life.arm_idle() } else { None },
                guards,
            )
        };
        if !removed {
            return;
        }
        for (f, guard) in handlers.into_iter().zip(guards) {
            let core = self.clone();
            let h = host_id.clone();
            tokio::spawn(async move {
                let _guard = guard;
                f(core, h).await
            });
        }
        if let Some(g) = generation {
            self.spawn_idle_timer(g);
        }
    }

    /// 화면이 없으면 유예를 건다(기동 직후).
    pub(crate) fn arm_idle_timer(&self) {
        let g = self.0.life.lock().expect("life").arm_idle();
        if let Some(g) = g {
            self.spawn_idle_timer(g);
        }
    }

    fn spawn_idle_timer(&self, generation: u64) {
        let weak = self.downgrade();
        let grace = self.0.idle_grace;
        tokio::spawn(async move {
            tokio::time::sleep(grace).await;
            let Some(core) = weak.upgrade() else { return };
            let fire = core.0.life.lock().expect("life").idle_fire(generation);
            if fire {
                core.finish_shutdown(CloseReason::Idle).await;
            }
        });
    }

    pub fn host_count(&self) -> usize {
        self.0.life.lock().expect("life").hosts.len()
    }

    pub fn hosts(&self) -> Vec<HostInfo> {
        self.0
            .life
            .lock()
            .expect("life")
            .hosts
            .iter()
            .map(|(id, e)| Life::info(id, e))
            .collect()
    }

    pub fn host(&self, host_id: &str) -> Option<HostInfo> {
        self.0
            .life
            .lock()
            .expect("life")
            .hosts
            .get(host_id)
            .map(|e| Life::info(host_id, e))
    }

    /// 화면이 아직 붙어 있으면 `f`를 수명 잠금 안에서 돌리고 결과를 준다. 이미 떨어졌으면 `None`.
    /// 화면에 딸린 자원(뷰어 서버, 세션에 붙은 화면)을 등록할 때 쓴다: `Some`이면 끊김 처리(`on_host_detached`)가
    /// 이 등록 뒤에 불린다. `None`이면 처리기가 만든 자원을 스스로 치운다. `f`는 짧게 끝내고 Core를 부르지 않는다.
    pub fn if_host_alive<T>(&self, host_id: &str, f: impl FnOnce() -> T) -> Option<T> {
        let life = self.0.life.lock().expect("life");
        life.hosts.contains_key(host_id).then(f)
    }

    /// `host.focus` 기록(서버가 받은 순서대로 부른다).
    pub(crate) fn record_focus(&self, host_id: &HostId) {
        let mut life = self.0.life.lock().expect("life");
        life.seq += 1;
        let n = life.seq;
        if let Some(e) = life.hosts.get_mut(host_id) {
            e.focus_seq = n;
        }
    }

    /// 조건에 맞는 화면 중 마지막으로 초점을 받은 화면.
    pub fn last_focused_host(&self, filter: impl Fn(&HostInfo) -> bool) -> Option<HostId> {
        self.hosts()
            .into_iter()
            .filter(|h| h.focus_seq > 0 && filter(h))
            .max_by_key(|h| h.focus_seq)
            .map(|h| h.host_id)
    }

    /// `host.workspaces.set`(B2-1)이 그 화면이 연 워크스페이스 id를 알린다. 화면 목록을 고친 뒤
    /// `Registry::on_host_workspaces` 처리기를 등록 순서대로 기다린다. 쓰기 줄을 쥐지 않은 채 부른다.
    /// 읽기 전용 core면 화면 목록만 고치고 처리기는 부르지 않는다.
    pub async fn set_host_workspaces(&self, host_id: &str, workspace_ids: Vec<String>) {
        let run_handlers = {
            let mut life = self.0.life.lock().expect("life");
            let readonly = life.readonly.is_some();
            match life.hosts.get_mut(host_id) {
                Some(e) => {
                    e.workspaces = workspace_ids.clone();
                    !readonly
                }
                None => false,
            }
        };
        if !run_handlers {
            return;
        }
        for f in self.0.handlers.host_workspaces.clone() {
            f(self.clone(), host_id.to_owned(), workspace_ids.clone()).await;
        }
    }

    /// 워크스페이스를 지운 뒤(`workspace.delete`) 최초 초기화 기록을 지운다. 같은 폴더를 다시 열면 처리기가 다시 돈다.
    pub fn forget_workspace_registration(&self, workspace_id: &str) {
        self.0
            .registered_workspaces
            .lock()
            .expect("registered")
            .remove(workspace_id);
    }

    /// 지우는 중으로 표시한다. 놓일 때 푼다. 이미 지우는 중이면 `busy`.
    pub fn begin_workspace_delete(
        &self,
        workspace_id: &str,
    ) -> Result<DeletingWorkspace, CoreError> {
        let mut set = self.0.deleting_workspaces.lock().expect("deleting");
        if !set.insert(workspace_id.to_owned()) {
            return Err(deleting_error());
        }
        Ok(DeletingWorkspace(self.clone(), workspace_id.to_owned()))
    }

    /// 지우는 중인 워크스페이스에는 새 자료를 만들지 않는다.
    pub fn workspace_deleting(&self, workspace_id: &str) -> bool {
        self.0
            .deleting_workspaces
            .lock()
            .expect("deleting")
            .contains(workspace_id)
    }

    pub fn release_limit(&self) -> Duration {
        *self.0.release_limit.lock().expect("release limit")
    }

    /// 시험 전용: 응답 없는 화면을 짧게 기다린다.
    #[doc(hidden)]
    pub fn set_release_limit(&self, limit: Duration) {
        *self.0.release_limit.lock().expect("release limit") = limit;
    }

    /// 그 워크스페이스를 연 화면.
    pub fn workspace_hosts(&self, workspace_id: &str) -> Vec<HostId> {
        self.hosts()
            .into_iter()
            .filter(|h| h.workspaces.iter().any(|w| w == workspace_id))
            .map(|h| h.host_id)
            .collect()
    }

    // ─── 이벤트 ───

    fn send_to(&self, host_id: &str, line: &[u8], droppable: bool) -> bool {
        let conn = self
            .0
            .life
            .lock()
            .expect("life")
            .hosts
            .get(host_id)
            .map(|e| e.conn.clone());
        let Some(conn) = conn else { return false };
        conn.event(line.to_vec(), droppable);
        true
    }

    /// 연결 `conn_id`의 `session.output`이 넘치기 시작했다(세대 `epoch`, 연결이 부른다). 넘침 처리기 하나를 띄운다.
    /// 화면 연결이 아니거나 처리기가 없으면 그 연결을 닫는다(화면은 다시 붙는다). 처리기는 수락 작업을 끝까지 쥐고,
    /// 실패(오류·패닉)하면 그 연결의 마지막 세대가 아직 `epoch`일 때만 닫는다. 내려가는 중이면 아무것도 하지 않는다.
    pub(crate) fn conn_overflow_started(&self, conn_id: u64, epoch: u64) {
        let handler = self.0.handlers.host_overflow.clone();
        // Running 확인과 수락 작업 등록(또는 연결 닫기)을 같은 잠금에서 한다. 내려가는 중이면 처리기를 띄우지도, 연결을
        // 닫지도 않는다(종료가 `core.closing`과 남은 줄을 쓰는 중이다). 닫기도 이 잠금 안에서 해, 확인 뒤 내려가기가 시작돼
        // 종료 전송을 끊는 일이 없다. 닫기는 연결 상태만 바꾸고 Core를 부르지 않는다.
        let found = {
            let mut life = self.0.life.lock().expect("life");
            if life.phase != Phase::Running {
                return;
            }
            let host = life
                .hosts
                .iter()
                .find(|(_, e)| e.conn.id == conn_id)
                .map(|(h, e)| (h.clone(), e.conn.clone()));
            match (host, handler) {
                (Some((h, c)), Some(f)) => {
                    life.ops += 1;
                    Some((
                        h,
                        c,
                        f,
                        OpGuard {
                            core: self.downgrade(),
                        },
                    ))
                }
                _ => {
                    if let Some(c) = self.0.conns.lock().expect("conns").map.get(&conn_id) {
                        c.kill();
                    }
                    None
                }
            }
        };
        let Some((host_id, conn, f, guard)) = found else {
            return;
        };
        let core = self.clone();
        tokio::spawn(async move {
            let _guard = guard;
            let c2 = core.clone();
            let h = host_id.clone();
            let r = tokio::spawn(async move { f(c2, h, epoch).await }).await;
            let failed = match r {
                Ok(Ok(())) => false,
                Ok(Err(e)) => {
                    tracing::error!(host_id, epoch, "넘침 처리 실패: {e}");
                    true
                }
                Err(e) => {
                    tracing::error!(host_id, epoch, "넘침 처리기가 멈췄다: {e}");
                    true
                }
            };
            // 그 사이 다음 세대가 시작됐으면 그 처리기에 맡긴다(앞 세대의 늦은 실패로 닫지 않는다). 세대 비교와 닫기는 보낼 줄의
            // 같은 잠금 안이라 비교 뒤에 다음 세대가 끼어들지 못한다.
            // 내려가는 중이면 닫지 않는다(종료가 `core.closing`과 남은 줄을 쓰는 중이다). Running 확인과 닫기는 수명 잠금 안에서.
            if failed {
                let life = core.0.life.lock().expect("life");
                if life.phase == Phase::Running {
                    conn.kill_if_epoch(epoch);
                }
            }
        });
    }

    /// 그 화면이 지금 넘친 세대. 넘치지 않았거나 화면이 없으면 `None`.
    pub fn host_overflow_epoch(&self, host_id: &str) -> Option<u64> {
        let conn = self
            .0
            .life
            .lock()
            .expect("life")
            .hosts
            .get(host_id)
            .map(|e| e.conn.clone());
        conn.and_then(|c| c.outbox.overflow_epoch())
    }

    /// `session.open`(B3-2)이 스냅숏 답을 직접 넣는다. 답을 줄에 넣는 일과, 그 연결이 세대 `epoch`로 넘친 상태면
    /// 출력을 다시 흐르게 하는 일을 같은 잠금 안에서 한다. 풀었으면 `Ok(true)`. `epoch`가 `None`(넘치지 않았다)이거나
    /// 세대가 다르면(앞 넘침의 늦은 완료) 답만 넣고 풀지 않는다(`Ok(false)`).
    ///
    /// - 성공 답이 보낼 줄에 들어가는 순간 요청은 성공으로 정해진다. `after_reply`는 이때 돌고, 처리기가 뒤에 실패·패닉해도
    ///   돈다(로그만 남는다). 서버는 다시 답하지 않고, 처리기가 돌려주는 값은 직렬화하지 않는다.
    /// - 연결이 닫혔거나 닫는 중이라 답이 줄에 들어가지 못하면 `Err(failed)`이고 `after_reply`는 버린다. 부른 쪽은 답을 전제로
    ///   한 일(화면 붙이기)을 하지 않는다.
    /// - 답이 16MiB를 넘으면 `failed`('답이 너무 크다') 답만 넣고 풀지 않으며 `Err`를 돌려준다(`after_reply`는 버린다).
    /// - 이미 답한 요청이면 `Err(failed)`이고 아무것도 넣지 않는다.
    ///
    /// 계약(B3-2): `epoch`는 스냅숏을 뜨기 전에 `host_overflow_epoch`로 읽는다. 스냅숏 `seq = N`을 뜨는 일부터 이
    /// 호출까지를 그 세션의 출력 보내기(`emit_*`)와 같은 잠금으로 직렬화한다. 그러면 `seq <= N`은 스냅숏에 들고,
    /// 이 호출 뒤에 보내는 `seq > N` 출력은 버려지지 않는다.
    pub fn reply_snapshot_and_resume<T: serde::Serialize>(
        &self,
        ctx: &crate::registry::Ctx,
        epoch: Option<u64>,
        result: &T,
    ) -> Result<bool, CoreError> {
        let slot = ctx
            .reply
            .as_ref()
            .ok_or_else(|| CoreError::invalid("답을 넣을 요청이 없다"))?;
        let value = serde_json::to_value(result)?;
        if !slot.claim() {
            return Err(CoreError::failed("이 요청에는 이미 답했다"));
        }
        match crate::protocol::codec::encode_ok_reply(&slot.id, value) {
            Ok(line) => {
                let (queued, resumed) = match epoch {
                    Some(e) => slot.conn.reply_and_resume(line, e),
                    None => (slot.conn.reply(line), false),
                };
                let after = ctx.finish_after_reply(queued);
                if !queued {
                    return Err(CoreError::failed("답을 보낼 연결이 닫혔다"));
                }
                for after in after {
                    tokio::spawn(after);
                }
                Ok(resumed)
            }
            Err(failed_line) => {
                let _ = slot.conn.reply(failed_line);
                ctx.finish_after_reply(false);
                Err(crate::protocol::codec::reply_too_large())
            }
        }
    }

    /// 처리기가 성공 답을 직접 넣는다(`reply_snapshot_and_resume`에서 넘침 풀기를 뺀 것). 답이 보낼 줄에 들어갔으면 `Ok`,
    /// 연결이 닫혀 못 넣었거나 이미 답했으면 `Err`. 답이 성패와 상관없이 해야 할 일(교체의 내려가기)을 답 뒤에 이어 갈 때 쓴다.
    pub fn reply_now<T: serde::Serialize>(
        &self,
        ctx: &crate::registry::Ctx,
        result: &T,
    ) -> Result<(), CoreError> {
        self.reply_snapshot_and_resume(ctx, None, result)
            .map(|_| ())
    }

    fn encode(ev: &Event) -> Option<(Vec<u8>, bool)> {
        let line = encode_event(ev);
        if line.is_none() {
            tracing::error!("16MiB를 넘는 이벤트를 보내지 않았다");
        }
        line.map(|l| (l, matches!(ev, Event::SessionOutput(_))))
    }

    /// 화면 하나에. 그 화면이 없으면 거짓.
    pub fn emit_to(&self, host_id: &str, ev: Event) -> bool {
        Self::encode(&ev).is_some_and(|(l, d)| self.send_to(host_id, &l, d))
    }

    /// 붙은 화면 모두에.
    pub fn emit_all(&self, ev: Event) {
        let Some((line, d)) = Self::encode(&ev) else {
            return;
        };
        for h in self.hosts() {
            self.send_to(&h.host_id, &line, d);
        }
    }

    /// 그 세션에 붙은 화면에(`ViewerLookup`).
    pub fn emit_to_viewers(&self, session_id: &str, ev: Event) {
        let Some((line, d)) = Self::encode(&ev) else {
            return;
        };
        for h in self.0.services.viewer_lookup.viewers(session_id) {
            self.send_to(&h, &line, d);
        }
    }

    /// 그 워크스페이스를 연 화면에.
    pub fn emit_to_workspace_hosts(&self, workspace_id: &str, ev: Event) {
        let Some((line, d)) = Self::encode(&ev) else {
            return;
        };
        for h in self.workspace_hosts(workspace_id) {
            self.send_to(&h, &line, d);
        }
    }

    /// 세션 메타(목록·이름·상태)가 바뀌었다. `sessions.changed`를 모든 화면에 보내고
    /// `Registry::on_sessions_changed` 처리기(B3-2의 보드 모으기)를 띄운다. 쓰기 줄을 쥔 채 불러도 된다.
    pub fn session_meta_changed(&self, workspace_id: &str) {
        self.emit_all(Event::SessionsChanged(WorkspaceRef {
            workspace_id: workspace_id.to_owned(),
        }));
        for f in self.0.handlers.sessions_changed.clone() {
            let core = self.clone();
            let w = workspace_id.to_owned();
            tokio::spawn(async move { f(core, w).await });
        }
    }

    // ─── 알림 ───

    fn issue(&self, n: NewNotice) -> NoticeEvent {
        let mut notices = self.0.notices.lock().expect("notices");
        notices.next += 1;
        let notice_id = format!("notice-{}", notices.next);
        notices
            .issued
            .insert(notice_id.clone(), (n.kind, n.harness));
        NoticeEvent {
            notice_id,
            kind: n.kind,
            harness: n.harness,
            message: n.message,
            text: Some(n.text),
            actions: if n.actions.is_empty() {
                None
            } else {
                Some(n.actions)
            },
        }
    }

    /// 알림을 보내고 `noticeId`를 돌려준다. 단추를 누르면 `Registry::notice_action`의 처리기가 받는다.
    pub fn notify(&self, target: NoticeTarget, n: NewNotice) -> String {
        let ev = self.issue(n);
        let id = ev.notice_id.clone();
        let ev = Event::Notice(ev);
        match target {
            NoticeTarget::All => self.emit_all(ev),
            NoticeTarget::Host(h) => {
                self.emit_to(&h, ev);
            }
            NoticeTarget::WorkspaceHosts(w) => self.emit_to_workspace_hosts(&w, ev),
        }
        id
    }

    /// 조건이 이어지는 동안의 알림. `Some`이면 지금 붙은 화면과 앞으로 붙는 화면에 보이고, `None`이면 거둔다.
    /// 같은 내용을 다시 걸면 아무것도 보내지 않는다.
    pub fn set_standing_notice(&self, key: &str, n: Option<NewNotice>) {
        let Some(n) = n else {
            self.0.notices.lock().expect("notices").standing.remove(key);
            return;
        };
        {
            let notices = self.0.notices.lock().expect("notices");
            if let Some(cur) = notices.standing.get(key)
                && cur.kind == n.kind
                && cur.harness == n.harness
                && cur.message == n.message
            {
                return;
            }
        }
        let ev = self.issue(n);
        self.0
            .notices
            .lock()
            .expect("notices")
            .standing
            .insert(key.to_owned(), ev.clone());
        self.emit_all(Event::Notice(ev));
    }

    pub(crate) fn standing_notices(&self) -> Vec<NoticeEvent> {
        self.0
            .notices
            .lock()
            .expect("notices")
            .standing
            .values()
            .cloned()
            .collect()
    }

    pub(crate) fn notice_kind(&self, notice_id: &str) -> Option<(NoticeKind, Option<Harness>)> {
        self.0
            .notices
            .lock()
            .expect("notices")
            .issued
            .get(notice_id)
            .copied()
    }

    // ─── 워크스페이스 등록 ───

    /// `host.workspaces.set`(B2-1)이 워크스페이스마다 그 워크스페이스 줄 안에서 부른다.
    /// 최초 초기화 처리기(`Registry::on_workspace_registered`)를 아직 성공하지 못한 것만 등록 순서대로 돌리고,
    /// 성공한 것만 완료로 적는다. 실패한 처리기는 다음 등록 때 다시 불린다. 첫 실패를 돌려준다(나머지는 로그).
    pub async fn workspace_registered(
        &self,
        workspace_id: &str,
        workspace_path: &Path,
    ) -> Result<(), CoreError> {
        if self.readonly_reason().is_some() {
            return Ok(());
        }
        let done = self
            .0
            .registered_workspaces
            .lock()
            .expect("registered")
            .get(workspace_id)
            .cloned()
            .unwrap_or_default();
        let mut first_err = None;
        for (i, f) in self
            .0
            .handlers
            .workspace_registered
            .clone()
            .into_iter()
            .enumerate()
        {
            if done.contains(&i) {
                continue;
            }
            let w = WorkspaceRegistered {
                workspace_id: workspace_id.to_owned(),
                workspace_path: workspace_path.to_path_buf(),
            };
            match f(self.clone(), w).await {
                Ok(()) => {
                    self.0
                        .registered_workspaces
                        .lock()
                        .expect("registered")
                        .entry(workspace_id.to_owned())
                        .or_default()
                        .insert(i);
                }
                Err(e) => {
                    tracing::error!(workspace_id, "워크스페이스 초기화 실패: {e}");
                    first_err.get_or_insert(e);
                }
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    // ─── 내려가기 ───

    /// 내려간다(시험·교체 밖의 경로). 이미 내려가는 중이면 아무것도 하지 않는다.
    pub async fn shutdown(&self, reason: CloseReason) {
        let began = self.0.life.lock().expect("life").begin_close(reason);
        if began {
            self.finish_shutdown(reason).await;
        }
    }

    /// Closing으로 넘어간 뒤의 순서: 화면에 `core.closing` → 수락한 요청이 끝날 때까지(최대 10초) → 내려갈 때 할 일
    /// (`on_shutdown`) → 수락 멈춤 → 모든 연결의 남은 줄을 다 쓴 뒤(최대 1초) 소켓 닫기 → 소켓·`core.json` 삭제 →
    /// 잠금 놓기 → Stopped.
    pub(crate) async fn finish_shutdown(&self, reason: CloseReason) {
        self.emit_all(Event::CoreClosing(CoreClosingParams { reason }));
        self.0.closing_tx.send_replace(true);
        let drained = tokio::time::timeout(DRAIN_LIMIT, async {
            loop {
                // `Notified`는 만든 순간부터 `notify_waiters` 깨움을 받는다(tokio 1.54 sync/notify.rs 529줄).
                // 그래서 수를 보기 전에 만들어 두면 그 사이의 마지막 `end_op` 깨움을 놓치지 않는다.
                let wait = self.0.ops_idle.notified();
                if self.0.life.lock().expect("life").ops == 0 {
                    break;
                }
                wait.await;
            }
        })
        .await;
        if drained.is_err() {
            tracing::warn!("수락한 요청이 10초 안에 끝나지 않아 그대로 내려간다");
        }
        // 화면 목록을 비운다. 이후 끊기는 화면의 끊김 처리는 띄우지 않는다(`on_shutdown`이 모두 정리한다).
        self.0.life.lock().expect("life").hosts.clear();
        for f in self.0.handlers.shutdown.clone() {
            f(self.clone(), reason).await;
        }
        if let Some(t) = self.0.accept_task.lock().expect("accept").take() {
            t.abort();
        }
        let conns: Vec<Arc<ConnShared>> = {
            let mut c = self.0.conns.lock().expect("conns");
            c.closed = true;
            c.map.values().cloned().collect()
        };
        for c in &conns {
            c.outbox.drain();
        }
        let _ = tokio::time::timeout(FLUSH_LIMIT, async {
            for c in &conns {
                c.writer_finished().await;
            }
        })
        .await;
        for c in &conns {
            c.kill();
        }
        let _ = std::fs::remove_file(self.0.paths.core_sock());
        let _ = std::fs::remove_file(self.0.paths.core_json());
        self.0.watcher.lock().expect("watcher").take();
        self.0.life.lock().expect("life").phase = Phase::Stopped;
        if let Some(l) = self.0.lock.lock().expect("lock").take() {
            l.release();
        }
        tracing::info!(?reason, "core stopped");
        self.0.stopped_tx.send_replace(true);
    }

    /// 내려갈 때까지 기다린다.
    pub async fn wait_stopped(&self) {
        let mut rx = self.0.stopped_tx.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }

    pub fn is_stopped(&self) -> bool {
        *self.0.stopped_tx.borrow()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Arc<ConnShared> {
        Arc::new(ConnShared::new(1))
    }

    // 잡는 결함(검토 3): 유예 판정과 재접속이 따로 일어나, 다시 붙은 화면이 있는데 내려가거나 내려가는 중에 화면이 붙는다.
    #[test]
    fn idle_and_attach_are_one_transition() {
        let mut l = Life::new();
        let h = l.attach_host(None, None, conn()).unwrap().0;
        assert!(l.detach_host(&h));
        let g = l.arm_idle().unwrap();
        let h2 = l.attach_host(None, None, conn()).unwrap().0; // 유예 중에 다시 붙음
        assert!(!l.idle_fire(g), "다시 붙은 뒤의 옛 유예는 내려가지 않는다");
        assert!(l.detach_host(&h2));
        let g2 = l.arm_idle().unwrap();
        assert!(l.idle_fire(g2));
        assert_eq!(
            l.attach_host(None, None, conn())
                .map(|_| ())
                .unwrap_err()
                .kind,
            ErrorKind::Closing,
            "내려가기로 정한 뒤에는 붙지 못한다"
        );
    }

    // 잡는 결함: 이 기기의 화면이 다 꺼졌는데 다른 기기에서 붙은 화면 때문에 core가 남거나, 그 화면이 붙으면서 걸린 유예를 무른다.
    #[test]
    fn remote_hosts_do_not_keep_core_alive() {
        let remote = || {
            Some(Remote {
                client_id: Some("laptop".into()),
            })
        };
        let mut l = Life::new();
        let h = l.attach_host(None, None, conn()).unwrap().0;
        l.attach_host(None, remote(), conn()).unwrap();
        assert!(l.detach_host(&h));
        let g = l.arm_idle().expect("remote만 남으면 유예를 건다");
        l.attach_host(None, remote(), conn()).unwrap();
        assert!(l.idle_fire(g), "유예 중에 remote가 붙어도 내려간다");
    }

    // 잡는 결함(검토 1): 교체 판정이 기동 예약을 보지 않거나, 교체 뒤에 기동·작업 수락이 된다.
    #[test]
    fn replace_counts_reservations_and_blocks_new_work() {
        let mut l = Life::new();
        l.reserve_spawn().unwrap();
        let e = l.try_replace(0).unwrap_err();
        assert_eq!(
            (e.kind, e.running_sessions),
            (ErrorKind::SessionsChanged, Some(1))
        );
        l.try_replace(1).unwrap();
        assert_eq!(l.reserve_spawn().unwrap_err().kind, ErrorKind::Closing);
        assert_eq!(l.begin_op(false).unwrap_err().kind, ErrorKind::Closing);
    }

    // 잡는 결함: 내려가는 이유가 전이마다 적히지 않아 `hello`의 `closing`이 교체와 일반 종료를 가리지 못한다.
    #[test]
    fn every_transition_to_closing_records_its_reason() {
        let mut l = Life::new();
        assert_eq!(l.close_reason, None);
        assert!(l.begin_close(CloseReason::Idle));
        assert_eq!(l.close_reason, Some(CloseReason::Idle));

        let mut l = Life::new();
        l.try_replace(0).unwrap();
        assert_eq!(l.close_reason, Some(CloseReason::Replace));
        assert_eq!(
            l.begin_op(false).unwrap_err().close_reason,
            Some(CloseReason::Replace),
            "수락을 거절하는 closing도 이유를 싣는다"
        );

        let mut l = Life::new();
        let h = l.attach_host(None, None, conn()).unwrap().0;
        l.detach_host(&h);
        let g = l.arm_idle().unwrap();
        assert!(l.idle_fire(g));
        assert_eq!(l.close_reason, Some(CloseReason::Idle));
    }

    // 잡는 결함(검토 6): 복구가 실패한 저장소에 바꾸는 요청이 들어간다.
    #[test]
    fn readonly_refuses_mutations_only() {
        let mut l = Life::new();
        l.readonly = Some("삭제 복구 실패".into());
        l.begin_op(false).unwrap();
        let e = l.begin_op(true).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Failed);
        assert_eq!(e.message, "복구 실패: 삭제 복구 실패, core.log 참고");
        assert_eq!(l.reserve_spawn().unwrap_err().kind, ErrorKind::Failed);
    }
}
