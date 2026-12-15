//! `Core`: 도는 core 하나의 상태. 모듈들이 이것으로 경로·쓰기 줄·설정·다른 모듈의 구현을 얻고 이벤트를 보낸다.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use tokio::sync::{Notify, watch};

use crate::contracts::fake;
use crate::contracts::{
    CompactionTrigger, PtyHost, RunningSessions, SessionDirectory, SessionNames, SubagentOps, TurnEvents, UsageView,
    ViewerLookup,
};
use crate::harness::Harness;
use crate::paths::{HomeEnv, Paths};
use crate::protocol::{App, CloseReason, CoreClosingParams, Event, NoticeButton, NoticeEvent, NoticeKind};
use crate::queues::Queues;
use crate::registry::{
    CliFn, HostFn, NoticeActionFn, Registry, RequestEntry, ServiceSlots, ShutdownFn, WorkspaceRegistered,
    WorkspaceRegisteredFn,
};
use crate::settings;
use crate::single_instance::InstanceLock;

/// 화면 연결 id(`hello`의 `hostId`).
pub type HostId = String;

/// 화면 하나의 보낼 줄 상한(spec/03 7.3절).
pub const HOST_QUEUE_LIMIT: usize = 4 * 1024 * 1024;

// ─── 보낼 줄 ───

#[derive(Default)]
struct OutboxState {
    replies: VecDeque<Vec<u8>>,
    /// (비울 수 있는가 = `session.output`, 줄)
    events: VecDeque<(bool, Vec<u8>)>,
    event_bytes: usize,
    closed: bool,
}

/// 연결 하나의 보낼 줄. 답은 이벤트보다 먼저 나가고 비우지 않는다.
#[derive(Default)]
pub(crate) struct Outbox {
    state: Mutex<OutboxState>,
    notify: Notify,
}

impl Outbox {
    pub(crate) fn push_reply(&self, line: Vec<u8>) {
        let mut s = self.state.lock().expect("outbox");
        if s.closed {
            return;
        }
        s.replies.push_back(line);
        drop(s);
        self.notify.notify_one();
    }

    /// 넘쳤으면 `session.output`을 모두 비우고(이번 것 포함) 참을 돌려준다.
    pub(crate) fn push_event(&self, line: Vec<u8>, droppable: bool) -> bool {
        let mut s = self.state.lock().expect("outbox");
        if s.closed {
            return false;
        }
        if s.event_bytes + line.len() > HOST_QUEUE_LIMIT && droppable {
            s.events.retain(|(d, _)| !d);
            s.event_bytes = s.events.iter().map(|(_, l)| l.len()).sum();
            return true;
        }
        s.event_bytes += line.len();
        s.events.push_back((droppable, line));
        drop(s);
        self.notify.notify_one();
        false
    }

    /// 다음에 쓸 줄. 닫혔고 비었으면 `None`.
    pub(crate) async fn next(&self) -> Option<Vec<u8>> {
        loop {
            {
                let mut s = self.state.lock().expect("outbox");
                if let Some(l) = s.replies.pop_front() {
                    return Some(l);
                }
                if let Some((_, l)) = s.events.pop_front() {
                    s.event_bytes -= l.len();
                    return Some(l);
                }
                if s.closed {
                    return None;
                }
            }
            self.notify.notified().await;
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        let s = self.state.lock().expect("outbox");
        s.replies.is_empty() && s.events.is_empty()
    }

    /// 남은 줄은 보내고 더는 받지 않는다.
    pub(crate) fn close(&self) {
        self.state.lock().expect("outbox").closed = true;
        self.notify.notify_one();
    }
}

// ─── 붙은 화면 ───

struct HostEntry {
    app: Option<App>,
    outbox: Arc<Outbox>,
    attached_seq: u64,
    focus_seq: u64,
    workspaces: Vec<String>,
}

/// 붙은 화면 하나의 정보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub host_id: HostId,
    pub app: Option<App>,
    /// 붙은 순서(작을수록 먼저).
    pub attached_seq: u64,
    /// 마지막 `host.focus` 순서. 0이면 초점을 받은 적이 없다.
    pub focus_seq: u64,
    /// `host.workspaces.set`이 알린 워크스페이스 id.
    pub workspaces: Vec<String>,
}

// ─── 알림 ───

/// 보낼 알림. `noticeId`는 core가 붙인다.
#[derive(Debug, Clone, PartialEq)]
pub struct NewNotice {
    pub kind: NoticeKind,
    pub harness: Option<Harness>,
    pub message: String,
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
}

impl Services {
    fn fill(s: ServiceSlots) -> Services {
        Services {
            pty_host: s.pty_host.unwrap_or_else(|| Arc::new(fake::FakePtyHost::default())),
            turn_events: s.turn_events.unwrap_or_else(|| Arc::new(fake::FakeTurnEvents::default())),
            compaction_trigger: s.compaction_trigger.unwrap_or_else(|| Arc::new(fake::FakeCompactionTrigger::default())),
            subagent_ops: s.subagent_ops.unwrap_or_else(|| Arc::new(fake::FakeSubagentOps::default())),
            running_sessions: s.running_sessions.unwrap_or_else(|| Arc::new(fake::FakeRunningSessions::default())),
            usage_view: s.usage_view.unwrap_or_else(|| Arc::new(fake::FakeUsageView::default())),
            session_directory: s.session_directory.unwrap_or_else(|| Arc::new(fake::FakeSessionDirectory::default())),
            viewer_lookup: s.viewer_lookup.unwrap_or_else(|| Arc::new(fake::FakeViewerLookup::default())),
            session_names: s.session_names.unwrap_or_else(|| Arc::new(fake::FakeSessionNames::default())),
        }
    }
}

pub(crate) struct Handlers {
    pub requests: HashMap<&'static str, RequestEntry>,
    pub cli: BTreeMap<String, CliFn>,
    pub notice_actions: HashMap<NoticeKind, NoticeActionFn>,
    pub workspace_registered: Vec<WorkspaceRegisteredFn>,
    pub host_detached: Vec<HostFn>,
    pub host_overflow: Vec<HostFn>,
    pub shutdown: Vec<ShutdownFn>,
}

// ─── Core ───

pub(crate) struct CoreInner {
    pub home: HomeEnv,
    pub paths: Paths,
    pub version: String,
    pub idle_grace: Duration,
    pub queues: Queues,
    pub handlers: Handlers,
    pub services: Services,
    hosts: Mutex<BTreeMap<HostId, HostEntry>>,
    host_seq: AtomicU64,
    notices: Mutex<Notices>,
    settings: Mutex<settings::Loaded>,
    registered_workspaces: Mutex<HashSet<String>>,
    closing: AtomicBool,
    shutdown_started: AtomicBool,
    idle_generation: AtomicU64,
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
    pub(crate) fn new(home: HomeEnv, paths: Paths, version: String, idle_grace: Duration, registry: Registry) -> Core {
        let Registry {
            requests,
            cli,
            notice_actions,
            workspace_registered,
            host_detached,
            host_overflow,
            shutdown,
            services,
            ..
        } = registry;
        let loaded = settings::load(&paths.settings_json());
        let (stopped_tx, _) = watch::channel(false);
        Core(Arc::new(CoreInner {
            home,
            paths,
            version,
            idle_grace,
            queues: Queues::new(),
            handlers: Handlers {
                requests,
                cli,
                notice_actions,
                workspace_registered,
                host_detached,
                host_overflow,
                shutdown,
            },
            services: Services::fill(services),
            hosts: Mutex::default(),
            host_seq: AtomicU64::new(0),
            notices: Mutex::default(),
            settings: Mutex::new(loaded),
            registered_workspaces: Mutex::default(),
            closing: AtomicBool::new(false),
            shutdown_started: AtomicBool::new(false),
            idle_generation: AtomicU64::new(0),
            stopped_tx,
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
    /// 이 core의 실행 파일 경로(지시문의 `AGENTBRIDGE_CLI`). 개발 core는 개발 빌드 실행 파일이다.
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

    // ─── 붙은 화면 ───

    pub(crate) fn attach_host(&self, app: Option<App>, outbox: Arc<Outbox>) -> HostId {
        let n = self.0.host_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let host_id = format!("host-{n}");
        self.0.hosts.lock().expect("hosts").insert(
            host_id.clone(),
            HostEntry { app, outbox, attached_seq: n, focus_seq: 0, workspaces: vec![] },
        );
        host_id
    }

    /// 연결이 끊긴 화면을 뺀다. 마지막 화면이었으면 내려가기 대기를 건다.
    pub(crate) fn detach_host(&self, host_id: &HostId) {
        let removed = self.0.hosts.lock().expect("hosts").remove(host_id).is_some();
        if !removed {
            return;
        }
        for f in self.0.handlers.host_detached.clone() {
            let core = self.clone();
            let h = host_id.clone();
            tokio::spawn(async move { f(core, h).await });
        }
        self.arm_idle_timer();
    }

    /// 붙은 화면이 없으면 `idle_grace` 뒤에 내려간다. 그사이 화면이 붙으면 취소된다.
    pub(crate) fn arm_idle_timer(&self) {
        if self.host_count() > 0 {
            return;
        }
        let generation = self.0.idle_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let weak = self.downgrade();
        let grace = self.0.idle_grace;
        tokio::spawn(async move {
            tokio::time::sleep(grace).await;
            let Some(core) = weak.upgrade() else { return };
            if core.host_count() == 0 && core.0.idle_generation.load(Ordering::SeqCst) == generation {
                core.shutdown(CloseReason::Idle).await;
            }
        });
    }

    pub(crate) fn cancel_idle_timer(&self) {
        self.0.idle_generation.fetch_add(1, Ordering::SeqCst);
    }

    pub(crate) fn host_overflowed(&self, host_id: &HostId) {
        for f in self.0.handlers.host_overflow.clone() {
            let core = self.clone();
            let h = host_id.clone();
            tokio::spawn(async move { f(core, h).await });
        }
    }

    pub fn host_count(&self) -> usize {
        self.0.hosts.lock().expect("hosts").len()
    }

    pub fn hosts(&self) -> Vec<HostInfo> {
        self.0
            .hosts
            .lock()
            .expect("hosts")
            .iter()
            .map(|(id, e)| HostInfo {
                host_id: id.clone(),
                app: e.app,
                attached_seq: e.attached_seq,
                focus_seq: e.focus_seq,
                workspaces: e.workspaces.clone(),
            })
            .collect()
    }

    pub fn host(&self, host_id: &str) -> Option<HostInfo> {
        self.hosts().into_iter().find(|h| h.host_id == host_id)
    }

    /// `host.focus` 기록.
    pub(crate) fn record_focus(&self, host_id: &HostId) {
        let n = self.0.host_seq.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(e) = self.0.hosts.lock().expect("hosts").get_mut(host_id) {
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

    /// `host.workspaces.set`(B2-1)이 그 화면이 연 워크스페이스 id를 알린다.
    pub fn set_host_workspaces(&self, host_id: &str, workspace_ids: Vec<String>) {
        if let Some(e) = self.0.hosts.lock().expect("hosts").get_mut(host_id) {
            e.workspaces = workspace_ids;
        }
    }

    /// 그 워크스페이스를 연 화면.
    pub fn workspace_hosts(&self, workspace_id: &str) -> Vec<HostId> {
        self.hosts().into_iter().filter(|h| h.workspaces.iter().any(|w| w == workspace_id)).map(|h| h.host_id).collect()
    }

    // ─── 이벤트 ───

    fn send_to(&self, host_id: &str, line: &[u8], droppable: bool) -> bool {
        let outbox = self.0.hosts.lock().expect("hosts").get(host_id).map(|e| e.outbox.clone());
        let Some(outbox) = outbox else { return false };
        if outbox.push_event(line.to_vec(), droppable) {
            self.host_overflowed(&host_id.to_owned());
        }
        true
    }

    fn droppable(ev: &Event) -> bool {
        matches!(ev, Event::SessionOutput(_))
    }

    /// 화면 하나에. 그 화면이 없으면 거짓.
    pub fn emit_to(&self, host_id: &str, ev: Event) -> bool {
        self.send_to(host_id, &ev.to_line(), Self::droppable(&ev))
    }

    /// 붙은 화면 모두에.
    pub fn emit_all(&self, ev: Event) {
        let line = ev.to_line();
        let d = Self::droppable(&ev);
        for h in self.hosts() {
            self.send_to(&h.host_id, &line, d);
        }
    }

    /// 그 세션에 붙은 화면에(`ViewerLookup`).
    pub fn emit_to_viewers(&self, session_id: &str, ev: Event) {
        let line = ev.to_line();
        let d = Self::droppable(&ev);
        for h in self.0.services.viewer_lookup.viewers(session_id) {
            self.send_to(&h, &line, d);
        }
    }

    /// 그 워크스페이스를 연 화면에.
    pub fn emit_to_workspace_hosts(&self, workspace_id: &str, ev: Event) {
        let line = ev.to_line();
        let d = Self::droppable(&ev);
        for h in self.workspace_hosts(workspace_id) {
            self.send_to(&h, &line, d);
        }
    }

    // ─── 알림 ───

    fn issue(&self, n: NewNotice) -> NoticeEvent {
        let mut notices = self.0.notices.lock().expect("notices");
        notices.next += 1;
        let notice_id = format!("notice-{}", notices.next);
        notices.issued.insert(notice_id.clone(), (n.kind, n.harness));
        NoticeEvent {
            notice_id,
            kind: n.kind,
            harness: n.harness,
            message: n.message,
            actions: if n.actions.is_empty() { None } else { Some(n.actions) },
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
        self.0.notices.lock().expect("notices").standing.insert(key.to_owned(), ev.clone());
        self.emit_all(Event::Notice(ev));
    }

    pub(crate) fn standing_notices(&self) -> Vec<NoticeEvent> {
        self.0.notices.lock().expect("notices").standing.values().cloned().collect()
    }

    pub(crate) fn notice_kind(&self, notice_id: &str) -> Option<(NoticeKind, Option<Harness>)> {
        self.0.notices.lock().expect("notices").issued.get(notice_id).copied()
    }

    // ─── 워크스페이스 등록 ───

    /// `host.workspaces.set`(B2-1)이 워크스페이스마다 그 워크스페이스 줄 안에서 부른다.
    /// 등록 뒤 할 일(`Registry::on_workspace_registered`)을 core 수명 동안 한 번만 돌린다. 처음이면 참.
    pub async fn workspace_registered(&self, workspace_id: &str, workspace_path: &Path) -> bool {
        if !self.0.registered_workspaces.lock().expect("registered").insert(workspace_id.to_owned()) {
            return false;
        }
        for f in self.0.handlers.workspace_registered.clone() {
            f(
                self.clone(),
                WorkspaceRegistered {
                    workspace_id: workspace_id.to_owned(),
                    workspace_path: workspace_path.to_path_buf(),
                },
            )
            .await;
        }
        true
    }

    // ─── 내려가기 ───

    /// core가 내려가는 중이다(`core.replace` 수락 뒤, 마지막 화면이 떠난 뒤). 새 요청은 `closing`으로 거절된다.
    pub fn is_closing(&self) -> bool {
        self.0.closing.load(Ordering::SeqCst)
    }

    pub(crate) fn begin_closing(&self) {
        self.0.closing.store(true, Ordering::SeqCst);
    }

    /// 내려간다: 화면에 `core.closing` → 내려갈 때 할 일(`on_shutdown`, PTY 끝내기·턴 기록·`closedAt`) →
    /// 소켓·`core.json` 삭제 → 잠금 놓기. 두 번 불러도 한 번만 한다.
    pub async fn shutdown(&self, reason: CloseReason) {
        if self.0.shutdown_started.swap(true, Ordering::SeqCst) {
            return;
        }
        self.begin_closing();
        self.emit_all(Event::CoreClosing(CoreClosingParams { reason }));
        for f in self.0.handlers.shutdown.clone() {
            f(self.clone(), reason).await;
        }
        if let Some(t) = self.0.accept_task.lock().expect("accept").take() {
            t.abort();
        }
        let _ = std::fs::remove_file(self.0.paths.core_sock());
        let _ = std::fs::remove_file(self.0.paths.core_json());
        self.0.watcher.lock().expect("watcher").take();
        // 남은 줄(core.closing 등)을 1초까지 보낸 뒤 연결을 닫는다.
        let outboxes: Vec<Arc<Outbox>> =
            self.0.hosts.lock().expect("hosts").values().map(|e| e.outbox.clone()).collect();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        while outboxes.iter().any(|o| !o.is_empty()) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        for o in outboxes {
            o.close();
        }
        if let Some(l) = self.0.lock.lock().expect("lock").take() {
            l.release();
        }
        tracing::info!(?reason, "core stopped");
        self.0.stopped_tx.send_replace(true);
    }

    /// 내려갈 때까지 기다린다.
    pub async fn wait_stopped(&self) {
        let mut rx = self.0.stopped_tx.subscribe();
        while !*rx.borrow_and_update() {
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    pub fn is_stopped(&self) -> bool {
        *self.0.stopped_tx.borrow()
    }
}
