//! 처리기 등록. 모듈마다 `pub fn register(r: &mut Registry)`가 자기 요청·명령·알림 단추·연결 이벤트를 걸고,
//! 다른 모듈이 쓸 trait 구현을 `provide_*`로 넘긴다. `lib.rs`의 `register_all`이 모든 모듈의 `register`를 부른다.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::contracts::{
    CompactionTrigger, PtyHost, RunningSessions, SessionDirectory, SessionLifecycle, SessionNames,
    SubagentOps, TurnEvents, UsageView, ViewerLookup,
};
use crate::core::{Core, HostId};
use crate::error::CoreError;
use crate::harness::Harness;
use crate::protocol::{App, CliRunResult, ClientKind, CloseReason, Method, NoticeKind};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

enum AfterReply {
    Pending(Vec<BoxFuture<'static, ()>>),
    /// 성공 답을 넣었다. 이후 등록은 바로 띄운다.
    Sent,
    /// 처리기가 실패했다(오류 답·패닉). 걸었던 일과 이후 등록은 돌리지 않는다.
    Discarded,
}

/// 요청의 답 자리: 요청 id와 연결. 답은 한 번만 넣는다 — 처리기(`Core::reply_snapshot_and_resume`)든 서버든
/// 먼저 `claim`한 쪽이 넣는다.
pub(crate) struct ReplySlot {
    pub id: Value,
    pub conn: Arc<crate::server::conn::ConnShared>,
    pub sent: std::sync::atomic::AtomicBool,
}

impl ReplySlot {
    /// 답할 권리를 잡는다. 이미 누가 답했으면 거짓.
    pub(crate) fn claim(&self) -> bool {
        !self.sent.swap(true, std::sync::atomic::Ordering::SeqCst)
    }
}

/// 요청 하나를 처리하는 동안 쓰는 연결 정보.
#[derive(Clone)]
pub struct Ctx {
    pub core: Core,
    pub conn: ConnInfo,
    after_reply: Arc<Mutex<AfterReply>>,
    pub(crate) reply: Option<Arc<ReplySlot>>,
}

impl Ctx {
    pub(crate) fn new(core: Core, conn: ConnInfo, reply: Option<Arc<ReplySlot>>) -> Ctx {
        Ctx {
            core,
            conn,
            after_reply: Arc::new(Mutex::new(AfterReply::Pending(vec![]))),
            reply,
        }
    }

    /// 성공 답을 보낼 줄에 넣은 뒤에 돌릴 일. 처리기가 실패하면(오류 답·패닉) 돌리지 않는다 — 실패해도 꼭 해야 할
    /// 정리는 여기에 걸지 않고 처리기 안에서 한다. 성공 답을 넣은 뒤(처리기가 띄운 다른 작업에서) 부르면 바로 띄운다.
    /// 처리기가 쥔 쓰기 줄은 물려받지 않는다. 다음 요청보다 먼저 끝난다는 보장은 없다.
    pub fn after_reply(&self, f: impl Future<Output = ()> + Send + 'static) {
        let mut a = self.after_reply.lock().expect("after_reply");
        match &mut *a {
            AfterReply::Pending(v) => v.push(Box::pin(f)),
            AfterReply::Sent => {
                tokio::spawn(f);
            }
            AfterReply::Discarded => {}
        }
    }

    /// 답을 넣은 뒤 부른다. 성공이면 걸린 일을 돌려주고, 실패면 버린다. 이미 정해졌으면(처리기가 직접 답했다) 그대로 둔다.
    pub(crate) fn finish_after_reply(&self, ok: bool) -> Vec<BoxFuture<'static, ()>> {
        let mut a = self.after_reply.lock().expect("after_reply");
        if !matches!(*a, AfterReply::Pending(_)) {
            return vec![];
        }
        let next = if ok {
            AfterReply::Sent
        } else {
            AfterReply::Discarded
        };
        match std::mem::replace(&mut *a, next) {
            AfterReply::Pending(v) if ok => v,
            _ => vec![],
        }
    }

    /// 답할 권리를 잡는다. 이미 누가 답했으면 거짓.
    pub(crate) fn claim_reply(&self) -> bool {
        self.reply.as_ref().is_none_or(|r| r.claim())
    }

    /// 누가(처리기가 직접) 이미 답했는가.
    pub(crate) fn replied(&self) -> bool {
        self.reply
            .as_ref()
            .is_some_and(|r| r.sent.load(std::sync::atomic::Ordering::SeqCst))
    }
}

/// 연결 정보. `host`면 `host_id`가, `cli`·`hook`이면 `session`이 있다.
#[derive(Debug, Clone)]
pub struct ConnInfo {
    pub conn_id: u64,
    pub kind: ClientKind,
    pub host_id: Option<HostId>,
    pub app: Option<App>,
    /// `host` 연결의 제품 버전(hello `appVersion`, spec/03 5.2절). 옛 화면은 싣지 않는다.
    pub app_version: Option<String>,
    pub session: Option<SessionIdentity>,
}

/// CLI·훅 연결의 세션 신원(환경 변수에서 온 것).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionIdentity {
    /// `AGENTBRIDGE_WS_DIR`.
    pub workspace_dir: PathBuf,
    pub workspace_id: String,
    /// `AGENTBRIDGE_WS_SESSION`. 비었으면 없다. 있으면 경로 구분자가 없다(서버가 확인했다).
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

/// 워크스페이스가 등록됐다.
#[derive(Debug, Clone)]
pub struct WorkspaceRegistered {
    pub workspace_id: String,
    /// 정규화한 폴더 경로.
    pub workspace_path: PathBuf,
}

pub(crate) type RequestFn =
    Arc<dyn Fn(Ctx, Value) -> BoxFuture<'static, Result<Value, CoreError>> + Send + Sync>;
pub(crate) type SessionKeyFn = Arc<dyn Fn(&Value) -> Option<String> + Send + Sync>;
pub(crate) type CliFn =
    Arc<dyn Fn(CliCtx, Vec<String>) -> BoxFuture<'static, CliRunResult> + Send + Sync>;
pub(crate) type NoticeActionFn =
    Arc<dyn Fn(Core, NoticeActionCtx) -> BoxFuture<'static, Result<(), CoreError>> + Send + Sync>;
pub(crate) type WorkspaceRegisteredFn = Arc<
    dyn Fn(Core, WorkspaceRegistered) -> BoxFuture<'static, Result<(), CoreError>> + Send + Sync,
>;
pub(crate) type HostFn = Arc<dyn Fn(Core, HostId) -> BoxFuture<'static, ()> + Send + Sync>;
pub(crate) type HostOverflowFn =
    Arc<dyn Fn(Core, HostId, u64) -> BoxFuture<'static, Result<(), CoreError>> + Send + Sync>;
pub(crate) type HostWorkspacesFn =
    Arc<dyn Fn(Core, HostId, Vec<String>) -> BoxFuture<'static, ()> + Send + Sync>;
pub(crate) type ShutdownFn = Arc<dyn Fn(Core, CloseReason) -> BoxFuture<'static, ()> + Send + Sync>;
pub(crate) type StartupFn =
    Arc<dyn Fn(Core) -> BoxFuture<'static, Result<(), CoreError>> + Send + Sync>;
pub(crate) type WorkspaceFn = Arc<dyn Fn(Core, String) -> BoxFuture<'static, ()> + Send + Sync>;

pub(crate) struct RequestEntry {
    /// 저장소를 바꾸는 요청(`protocol::methods::is_mutating`).
    pub mutating: bool,
    /// 있으면 그 세션의 작업 줄에서 수락 순서대로 처리한다.
    pub session_key: Option<SessionKeyFn>,
    pub f: RequestFn,
}

pub(crate) struct CliEntry {
    /// 참이면 저장소를 바꾼다. 읽기 전용 core(복구 실패)에서 거절된다.
    pub mutating: bool,
    pub f: CliFn,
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
    pub session_lifecycle: Option<Arc<dyn SessionLifecycle>>,
}

#[derive(Default)]
pub struct Registry {
    pub(crate) requests: HashMap<&'static str, RequestEntry>,
    pub(crate) cli: BTreeMap<String, CliEntry>,
    /// 등록된 CLI 명령 이름의 가장 많은 낱말 수.
    pub(crate) cli_max_words: usize,
    pub(crate) notice_actions: HashMap<NoticeKind, NoticeActionFn>,
    pub(crate) workspace_registered: Vec<WorkspaceRegisteredFn>,
    pub(crate) host_workspaces: Vec<HostWorkspacesFn>,
    pub(crate) host_detached: Vec<HostFn>,
    pub(crate) host_overflow: Option<HostOverflowFn>,
    pub(crate) shutdown: Vec<ShutdownFn>,
    pub(crate) startup: Vec<StartupFn>,
    pub(crate) sessions_changed: Vec<WorkspaceFn>,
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
                Err(e) => Box::pin(async move {
                    Err(CoreError::invalid(format!(
                        "{} 인자가 틀렸다: {e}",
                        M::NAME
                    )))
                }),
                Ok(p) => {
                    let check = ctx.clone();
                    let fut = f(ctx, p);
                    Box::pin(async move {
                        let r = fut.await?;
                        // 처리기가 직접 답했으면 돌려준 값은 쓰지 않는다(다시 직렬화하지 않는다).
                        if check.replied() {
                            return Ok(Value::Null);
                        }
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
        self.put_request(
            M::NAME,
            RequestEntry {
                mutating: crate::protocol::methods::is_mutating(M::NAME),
                session_key: None,
                f: Self::wrap::<M, F, Fut>(f),
            },
        );
    }

    /// 세션 순서가 필요한 요청(spec/03 7.3절의 입력·초점·크기). 서버가 메시지를 읽은 자리에서 순번을 매겨
    /// `session_of`가 고른 세션의 작업 줄에 넣는다. 그 세션의 이런 요청은 화면이 여럿이어도 받은 순서대로 하나씩 돈다.
    /// 연결 읽기는 막지 않는다. 인자를 읽지 못하면 줄에 넣지 않고 `invalid`로 답한다.
    pub fn handle_session_ordered<M, K, F, Fut>(&mut self, session_of: K, f: F)
    where
        M: Method,
        K: Fn(&M::Params) -> String + Send + Sync + 'static,
        F: Fn(Ctx, M::Params) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<M::Result, CoreError>> + Send + 'static,
    {
        let key: SessionKeyFn = Arc::new(move |v| {
            serde_json::from_value::<M::Params>(v.clone())
                .ok()
                .map(|p| session_of(&p))
        });
        self.put_request(
            M::NAME,
            RequestEntry {
                mutating: crate::protocol::methods::is_mutating(M::NAME),
                session_key: Some(key),
                f: Self::wrap::<M, F, Fut>(f),
            },
        );
    }

    fn put_cli(&mut self, name: &str, mutating: bool, f: CliFn) {
        assert!(
            !name.is_empty() && name.split(' ').all(|w| !w.is_empty()),
            "CLI 명령 이름은 빈칸 하나로 나뉜 낱말들이다: {name}"
        );
        self.cli_max_words = self.cli_max_words.max(name.split(' ').count());
        if self
            .cli
            .insert(name.to_owned(), CliEntry { mutating, f })
            .is_some()
            && !self.allow_override
        {
            dup(name);
        }
    }

    /// 저장소를 바꾸는 CLI 명령. `name`은 낱말 하나 이상(`context`, `agent start`, `agent models set`)이고, 분배는
    /// 가장 길게 맞는 이름을 고른다. 처리기는 이름 뒤 인자를 받는다.
    /// `agent …`·`session new`는 세션 id가 있어야 불린다(분배기가 확인한다).
    pub fn cli<F, Fut>(&mut self, name: &str, f: F)
    where
        F: Fn(CliCtx, Vec<String>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = CliRunResult> + Send + 'static,
    {
        self.put_cli(
            name,
            true,
            Arc::new(move |ctx, args| Box::pin(f(ctx, args))),
        );
    }

    /// 저장소를 바꾸지 않는 CLI 명령(읽기 전용 core에서도 돈다).
    pub fn cli_read<F, Fut>(&mut self, name: &str, f: F)
    where
        F: Fn(CliCtx, Vec<String>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = CliRunResult> + Send + 'static,
    {
        self.put_cli(
            name,
            false,
            Arc::new(move |ctx, args| Box::pin(f(ctx, args))),
        );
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

    /// 워크스페이스 최초 초기화. `Core::workspace_registered`가 그 워크스페이스 줄 안에서 부른다.
    /// 처리기마다 성공할 때까지: 실패하면 그 처리기만 다음 등록 때 다시 불린다. 처리기는 그 워크스페이스 줄을 다시 잡지 않는다
    /// (기억·모델표·설정 줄은 잡을 수 있다).
    pub fn on_workspace_registered<F, Fut>(&mut self, f: F)
    where
        F: Fn(Core, WorkspaceRegistered) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), CoreError>> + Send + 'static,
    {
        self.workspace_registered
            .push(Arc::new(move |core, w| Box::pin(f(core, w))));
    }

    /// 화면이 연 워크스페이스를 알릴 때마다(`Core::set_host_workspaces`). 그 화면과 워크스페이스 id 전부를 받는다.
    pub fn on_host_workspaces<F, Fut>(&mut self, f: F)
    where
        F: Fn(Core, HostId, Vec<String>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.host_workspaces
            .push(Arc::new(move |core, h, w| Box::pin(f(core, h, w))));
    }

    /// 화면 연결이 끊겼다. 끊긴 화면은 이미 목록에서 빠졌다(`Core::if_host_alive`가 그 화면에 거짓을 준다).
    pub fn on_host_detached<F, Fut>(&mut self, f: F)
    where
        F: Fn(Core, HostId) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.host_detached
            .push(Arc::new(move |core, h| Box::pin(f(core, h))));
    }

    /// 화면 하나의 보낼 줄이 4MiB를 넘어 `session.output`을 버리기 시작했다(B3-2). 넘침 하나(세대 `epoch`)에 한 번 불린다.
    /// 등록자는 하나뿐이다(둘째 등록은 패닉). 처리기는 그 화면이 보는 세션마다 `session.resync`를 넣는다.
    /// 출력은 화면이 다시 연 세션의 스냅숏 답이 줄에 들어갈 때 다시 흐른다(`Core::reply_snapshot_and_resume`).
    /// 처리기가 없거나 실패(오류·패닉)하면 그 연결을 닫는다(화면은 다시 붙는다).
    pub fn on_host_overflow<F, Fut>(&mut self, f: F)
    where
        F: Fn(Core, HostId, u64) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), CoreError>> + Send + 'static,
    {
        let f: HostOverflowFn = Arc::new(move |core, h, e| Box::pin(f(core, h, e)));
        if self.host_overflow.replace(f).is_some() && !self.allow_override {
            dup("on_host_overflow");
        }
    }

    /// 시험용: 넘침 처리기를 뗀다(처리기가 없는 core). 시험의 `configure`(덮어쓰기 허용)에서만 부른다.
    #[doc(hidden)]
    pub fn clear_host_overflow(&mut self) {
        assert!(
            self.allow_override,
            "시험의 configure에서만 넘침 처리기를 뗀다"
        );
        self.host_overflow = None;
    }

    /// core가 내려간다. 수락한 요청이 끝난(또는 10초가 지난) 뒤, 연결을 닫기 전에 등록 순서대로 끝까지 기다린다.
    pub fn on_shutdown<F, Fut>(&mut self, f: F)
    where
        F: Fn(Core, CloseReason) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.shutdown
            .push(Arc::new(move |core, r| Box::pin(f(core, r))));
    }

    /// 소켓을 열기 전 기동 할 일. 세 복구 함수 뒤 등록 순서대로 부른다. 실패를 돌려주면 core는 읽기 전용으로 뜬다.
    /// 치명적이지 않은 실패는 처리기가 로그로 남기고 `Ok`를 돌려준다.
    pub fn on_startup<F, Fut>(&mut self, f: F)
    where
        F: Fn(Core) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), CoreError>> + Send + 'static,
    {
        self.startup.push(Arc::new(move |core| Box::pin(f(core))));
    }

    /// 세션 메타가 바뀌었다(`Core::session_meta_changed`). B3-2가 `board.changed`를 모아 보낼 때 쓴다.
    pub fn on_sessions_changed<F, Fut>(&mut self, f: F)
    where
        F: Fn(Core, String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.sessions_changed
            .push(Arc::new(move |core, w| Box::pin(f(core, w))));
    }

    fn put<T: ?Sized>(slot: &mut Option<Arc<T>>, v: Arc<T>, allow_override: bool, what: &str) {
        if slot.replace(v).is_some() && !allow_override {
            dup(what);
        }
    }

    /// B3-1.
    pub fn provide_pty_host(&mut self, v: Arc<dyn PtyHost>) {
        Self::put(
            &mut self.services.pty_host,
            v,
            self.allow_override,
            "PtyHost",
        );
    }
    /// B2-2.
    pub fn provide_turn_events(&mut self, v: Arc<dyn TurnEvents>) {
        Self::put(
            &mut self.services.turn_events,
            v,
            self.allow_override,
            "TurnEvents",
        );
    }
    /// B3-3.
    pub fn provide_compaction_trigger(&mut self, v: Arc<dyn CompactionTrigger>) {
        Self::put(
            &mut self.services.compaction_trigger,
            v,
            self.allow_override,
            "CompactionTrigger",
        );
    }
    /// B4-1.
    pub fn provide_subagent_ops(&mut self, v: Arc<dyn SubagentOps>) {
        Self::put(
            &mut self.services.subagent_ops,
            v,
            self.allow_override,
            "SubagentOps",
        );
    }
    /// B3-2.
    pub fn provide_running_sessions(&mut self, v: Arc<dyn RunningSessions>) {
        Self::put(
            &mut self.services.running_sessions,
            v,
            self.allow_override,
            "RunningSessions",
        );
    }
    /// B2-5.
    pub fn provide_usage_view(&mut self, v: Arc<dyn UsageView>) {
        Self::put(
            &mut self.services.usage_view,
            v,
            self.allow_override,
            "UsageView",
        );
    }
    /// B2-1.
    pub fn provide_session_directory(&mut self, v: Arc<dyn SessionDirectory>) {
        Self::put(
            &mut self.services.session_directory,
            v,
            self.allow_override,
            "SessionDirectory",
        );
    }
    /// B3-2.
    pub fn provide_viewer_lookup(&mut self, v: Arc<dyn ViewerLookup>) {
        Self::put(
            &mut self.services.viewer_lookup,
            v,
            self.allow_override,
            "ViewerLookup",
        );
    }
    /// B3-2(`harness_name`).
    pub fn provide_session_names(&mut self, v: Arc<dyn SessionNames>) {
        Self::put(
            &mut self.services.session_names,
            v,
            self.allow_override,
            "SessionNames",
        );
    }
    /// B3-2(`sessions`).
    pub fn provide_session_lifecycle(&mut self, v: Arc<dyn SessionLifecycle>) {
        Self::put(
            &mut self.services.session_lifecycle,
            v,
            self.allow_override,
            "SessionLifecycle",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함(3차 재검토 1): 넘침 처리기가 둘 등록돼 넘침 하나에 처리가 둘 뜬다.
    #[test]
    #[should_panic(expected = "on_host_overflow")]
    fn second_overflow_handler_panics() {
        let mut r = Registry::new();
        r.on_host_overflow(|_c, _h, _e| async { Ok(()) });
        r.on_host_overflow(|_c, _h, _e| async { Ok(()) });
    }
}
