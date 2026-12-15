//! 처리기 등록. 모듈마다 `pub fn register(r: &mut Registry)`가 자기 요청·명령·알림 단추·연결 이벤트를 걸고,
//! 다른 모듈이 쓸 trait 구현을 `provide_*`로 넘긴다. `lib.rs`의 `register_all`이 모든 모듈의 `register`를 부른다.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::contracts::{
    CompactionTrigger, PtyHost, RunningSessions, SessionDirectory, SessionNames, SubagentOps, TurnEvents, UsageView,
    ViewerLookup,
};
use crate::core::{Core, HostId};
use crate::error::CoreError;
use crate::harness::Harness;
use crate::protocol::{App, CliRunResult, ClientKind, CloseReason, Method, NoticeKind};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 요청 하나를 처리하는 동안 쓰는 연결 정보.
#[derive(Clone)]
pub struct Ctx {
    pub core: Core,
    pub conn: ConnInfo,
    after_reply: Arc<Mutex<Vec<BoxFuture<'static, ()>>>>,
}

impl Ctx {
    pub(crate) fn new(core: Core, conn: ConnInfo) -> Ctx {
        Ctx { core, conn, after_reply: Arc::default() }
    }

    /// 답을 보낼 줄에 넣은 뒤에 돌릴 일. (`core.replace`가 답을 보낸 뒤 내려가기를 시작할 때 쓴다.)
    pub fn after_reply(&self, f: impl Future<Output = ()> + Send + 'static) {
        self.after_reply.lock().expect("after_reply").push(Box::pin(f));
    }

    pub(crate) fn take_after_reply(&self) -> Vec<BoxFuture<'static, ()>> {
        std::mem::take(&mut *self.after_reply.lock().expect("after_reply"))
    }
}

/// 연결 정보. `host`면 `host_id`가, `cli`·`hook`이면 `session`이 있다.
#[derive(Debug, Clone)]
pub struct ConnInfo {
    pub conn_id: u64,
    pub kind: ClientKind,
    pub host_id: Option<HostId>,
    pub app: Option<App>,
    pub session: Option<SessionIdentity>,
}

/// CLI·훅 연결의 세션 신원(환경 변수에서 온 것).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionIdentity {
    /// `AGENTBRIDGE_WS_DIR`.
    pub workspace_dir: PathBuf,
    pub workspace_id: String,
    /// `AGENTBRIDGE_WS_SESSION`. 비었으면 없다.
    pub session_id: Option<String>,
}

/// CLI 명령 처리기가 받는 것.
#[derive(Clone)]
pub struct CliCtx {
    pub core: Core,
    pub session: SessionIdentity,
    /// 명령 전체(명령 이름 포함).
    pub argv: Vec<String>,
}

/// 알림 단추를 눌렀을 때 처리기가 받는 것.
#[derive(Debug, Clone)]
pub struct NoticeActionCtx {
    pub notice_id: String,
    pub action_id: String,
    pub kind: NoticeKind,
    pub harness: Option<Harness>,
    /// 단추를 누른 화면.
    pub host_id: Option<HostId>,
}

/// 워크스페이스가 core 수명 동안 처음 등록됐다.
#[derive(Debug, Clone)]
pub struct WorkspaceRegistered {
    pub workspace_id: String,
    /// 정규화한 폴더 경로.
    pub workspace_path: PathBuf,
}

pub(crate) type RequestFn = Arc<dyn Fn(Ctx, Value) -> BoxFuture<'static, Result<Value, CoreError>> + Send + Sync>;
pub(crate) type CliFn = Arc<dyn Fn(CliCtx, Vec<String>) -> BoxFuture<'static, CliRunResult> + Send + Sync>;
pub(crate) type NoticeActionFn =
    Arc<dyn Fn(Core, NoticeActionCtx) -> BoxFuture<'static, Result<(), CoreError>> + Send + Sync>;
pub(crate) type WorkspaceRegisteredFn = Arc<dyn Fn(Core, WorkspaceRegistered) -> BoxFuture<'static, ()> + Send + Sync>;
pub(crate) type HostFn = Arc<dyn Fn(Core, HostId) -> BoxFuture<'static, ()> + Send + Sync>;
pub(crate) type ShutdownFn = Arc<dyn Fn(Core, CloseReason) -> BoxFuture<'static, ()> + Send + Sync>;

pub(crate) struct RequestEntry {
    /// 참이면 연결의 읽기 순서대로 하나씩 처리한다(그 처리가 끝나야 그 연결의 다음 메시지를 읽는다).
    pub ordered: bool,
    pub f: RequestFn,
}

/// 모듈 사이 trait 구현 자리. 비어 있는 자리는 core가 뜰 때 `contracts::fake`로 채운다.
#[derive(Default, Clone)]
pub(crate) struct ServiceSlots {
    pub pty_host: Option<Arc<dyn PtyHost>>,
    pub turn_events: Option<Arc<dyn TurnEvents>>,
    pub compaction_trigger: Option<Arc<dyn CompactionTrigger>>,
    pub subagent_ops: Option<Arc<dyn SubagentOps>>,
    pub running_sessions: Option<Arc<dyn RunningSessions>>,
    pub usage_view: Option<Arc<dyn UsageView>>,
    pub session_directory: Option<Arc<dyn SessionDirectory>>,
    pub viewer_lookup: Option<Arc<dyn ViewerLookup>>,
    pub session_names: Option<Arc<dyn SessionNames>>,
}

#[derive(Default)]
pub struct Registry {
    pub(crate) requests: HashMap<&'static str, RequestEntry>,
    pub(crate) cli: BTreeMap<String, CliFn>,
    pub(crate) notice_actions: HashMap<NoticeKind, NoticeActionFn>,
    pub(crate) workspace_registered: Vec<WorkspaceRegisteredFn>,
    pub(crate) host_detached: Vec<HostFn>,
    pub(crate) host_overflow: Vec<HostFn>,
    pub(crate) shutdown: Vec<ShutdownFn>,
    pub(crate) services: ServiceSlots,
    /// 시험이 실제 처리기를 가짜로 바꿀 때만 참이다. 거짓이면 같은 자리를 두 번 채울 때 패닉한다.
    pub(crate) allow_override: bool,
}

fn dup(what: &str) -> ! {
    panic!("같은 자리를 두 번 등록했다: {what}")
}

impl Registry {
    pub fn new() -> Registry {
        Registry::default()
    }

    fn put_request(&mut self, name: &'static str, entry: RequestEntry) {
        if self.requests.insert(name, entry).is_some() && !self.allow_override {
            dup(name);
        }
    }

    fn wrap<M, F, Fut>(f: F) -> RequestFn
    where
        M: Method,
        F: Fn(Ctx, M::Params) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<M::Result, CoreError>> + Send + 'static,
    {
        Arc::new(move |ctx, raw| {
            let params: Result<M::Params, _> = serde_json::from_value(raw);
            match params {
                Err(e) => Box::pin(async move { Err(CoreError::invalid(format!("{} 인자가 틀렸다: {e}", M::NAME))) }),
                Ok(p) => {
                    let fut = f(ctx, p);
                    Box::pin(async move {
                        let r = fut.await?;
                        serde_json::to_value(r).map_err(CoreError::from)
                    })
                }
            }
        })
    }

    /// 요청 처리기. 요청마다 따로 돌아 오래 걸리는 처리가 같은 연결의 다른 요청을 막지 않는다.
    pub fn handle<M, F, Fut>(&mut self, f: F)
    where
        M: Method,
        F: Fn(Ctx, M::Params) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<M::Result, CoreError>> + Send + 'static,
    {
        self.put_request(M::NAME, RequestEntry { ordered: false, f: Self::wrap::<M, F, Fut>(f) });
    }

    /// 받은 순서를 지켜야 하는 요청 처리기(`session.input` 등). 처리가 끝나야 그 연결의 다음 메시지를 읽으므로 짧게 끝낸다.
    pub fn handle_ordered<M, F, Fut>(&mut self, f: F)
    where
        M: Method,
        F: Fn(Ctx, M::Params) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<M::Result, CoreError>> + Send + 'static,
    {
        self.put_request(M::NAME, RequestEntry { ordered: true, f: Self::wrap::<M, F, Fut>(f) });
    }

    /// CLI 명령. `name`은 낱말 하나(`context`)나 둘(`agent start`)이다. 처리기는 이름 뒤 인자를 받는다.
    pub fn cli<F, Fut>(&mut self, name: &str, f: F)
    where
        F: Fn(CliCtx, Vec<String>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = CliRunResult> + Send + 'static,
    {
        assert!(!name.is_empty() && name.split(' ').count() <= 2, "CLI 명령 이름은 낱말 한두 개다: {name}");
        let f: CliFn = Arc::new(move |ctx, args| Box::pin(f(ctx, args)));
        if self.cli.insert(name.to_owned(), f).is_some() && !self.allow_override {
            dup(name);
        }
    }

    /// 알림 단추 처리기. 종류마다 하나다.
    pub fn notice_action<F, Fut>(&mut self, kind: NoticeKind, f: F)
    where
        F: Fn(Core, NoticeActionCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), CoreError>> + Send + 'static,
    {
        let f: NoticeActionFn = Arc::new(move |core, a| Box::pin(f(core, a)));
        if self.notice_actions.insert(kind, f).is_some() && !self.allow_override {
            dup("notice action");
        }
    }

    /// 워크스페이스 등록 뒤 할 일. `Core::workspace_registered`가 그 워크스페이스 줄 안에서, core 수명 동안
    /// 워크스페이스마다 한 번 등록 순서대로 부른다. 처리기는 그 워크스페이스 줄을 다시 잡지 않는다.
    pub fn on_workspace_registered<F, Fut>(&mut self, f: F)
    where
        F: Fn(Core, WorkspaceRegistered) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.workspace_registered.push(Arc::new(move |core, w| Box::pin(f(core, w))));
    }

    /// 화면 연결이 끊겼다.
    pub fn on_host_detached<F, Fut>(&mut self, f: F)
    where
        F: Fn(Core, HostId) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.host_detached.push(Arc::new(move |core, h| Box::pin(f(core, h))));
    }

    /// 화면 하나의 보낼 줄이 4MB를 넘어 `session.output`을 비웠다.
    pub fn on_host_overflow<F, Fut>(&mut self, f: F)
    where
        F: Fn(Core, HostId) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.host_overflow.push(Arc::new(move |core, h| Box::pin(f(core, h))));
    }

    /// core가 내려간다. 소켓을 닫기 전에 등록 순서대로 끝까지 기다린다.
    pub fn on_shutdown<F, Fut>(&mut self, f: F)
    where
        F: Fn(Core, CloseReason) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.shutdown.push(Arc::new(move |core, r| Box::pin(f(core, r))));
    }

    fn put<T: ?Sized>(slot: &mut Option<Arc<T>>, v: Arc<T>, allow_override: bool, what: &str) {
        if slot.replace(v).is_some() && !allow_override {
            dup(what);
        }
    }

    /// B3-1.
    pub fn provide_pty_host(&mut self, v: Arc<dyn PtyHost>) {
        Self::put(&mut self.services.pty_host, v, self.allow_override, "PtyHost");
    }
    /// B2-2.
    pub fn provide_turn_events(&mut self, v: Arc<dyn TurnEvents>) {
        Self::put(&mut self.services.turn_events, v, self.allow_override, "TurnEvents");
    }
    /// B3-3.
    pub fn provide_compaction_trigger(&mut self, v: Arc<dyn CompactionTrigger>) {
        Self::put(&mut self.services.compaction_trigger, v, self.allow_override, "CompactionTrigger");
    }
    /// B4-1.
    pub fn provide_subagent_ops(&mut self, v: Arc<dyn SubagentOps>) {
        Self::put(&mut self.services.subagent_ops, v, self.allow_override, "SubagentOps");
    }
    /// B3-2.
    pub fn provide_running_sessions(&mut self, v: Arc<dyn RunningSessions>) {
        Self::put(&mut self.services.running_sessions, v, self.allow_override, "RunningSessions");
    }
    /// B2-5.
    pub fn provide_usage_view(&mut self, v: Arc<dyn UsageView>) {
        Self::put(&mut self.services.usage_view, v, self.allow_override, "UsageView");
    }
    /// B2-1.
    pub fn provide_session_directory(&mut self, v: Arc<dyn SessionDirectory>) {
        Self::put(&mut self.services.session_directory, v, self.allow_override, "SessionDirectory");
    }
    /// B3-2.
    pub fn provide_viewer_lookup(&mut self, v: Arc<dyn ViewerLookup>) {
        Self::put(&mut self.services.viewer_lookup, v, self.allow_override, "ViewerLookup");
    }
    /// B3-2(`harness_name`).
    pub fn provide_session_names(&mut self, v: Arc<dyn SessionNames>) {
        Self::put(&mut self.services.session_names, v, self.allow_override, "SessionNames");
    }
}
