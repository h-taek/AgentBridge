//! core 연결(spec/03 2.1~2.3·5·7.3절, 계획 3.2절). 앱 하나가 core 연결 하나다. 익스텐션 `coreClient.ts`의 흐름을 옮겼다.
//!   - 붙기: 소켓에 붙어 보고, 없으면 self-install → serve 띄우기 → 재시도 간격으로 한도까지 다시 붙기.
//!   - hello로 버전을 맞추고, 다르면 2.2절 교체 흐름(질문 → core.replace → 새 core)을 밟는다.
//!   - 끊기면 답을 못 받은 요청을 실패시키고 같은 길로 다시 붙는다. 다시 붙으면 마지막 워크스페이스 목록을 보낸다.
//!   - 화면의 요청은 준비(ready) 전이면 기다렸다가 보낸다. 시한(기본 30초, 느린 요청 120초)은 기다린 시간을 포함한다.
//!
//! 화면에 가는 것(답·오류·이벤트·상태)은 모두 채널 하나로 간다. 소켓에서 읽은 줄은 잠금 안에서 줄 순서대로 채널에 넣으므로
//! `session.open` 답(snapshot)과 그 뒤 출력의 순서가 경계에서 바뀌지 않는다.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use super::install::{InstallOutcome, ServeHandle, compare_versions};
use crate::error::{self, AppError, AppResult};

/// hello에 싣는 메시지 규약 번호(`packages/ui/src/protocol/methods.ts`의 `PROTOCOL`).
const PROTOCOL: u64 = 1;
/// 한 줄의 상한(개행 뺀 바이트, spec/03 5.1절). 받는 줄이 넘으면 그 연결을 닫고, 보내는 줄이 넘으면 그 요청만 실패시킨다.
pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
/// 하니스를 띄우거나(경로 조회·콜드 스타트) 실행하는(정제 60초 + 기록) 요청. 긴 시한을 쓴다.
const SLOW_METHODS: [&str; 3] = ["session.create", "session.open", "context.refine"];
/// 화면이 그리지 않은(ack 안 된) 세션 출력의 상한. 넘으면 그 세션 출력을 버리고 화면에 `resync`를 보낸다.
pub const UNDRAWN_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// 붙기 재시도 간격.
    pub retry: Duration,
    /// serve를 띄운 뒤 붙기를 기다리는 한도. 교체 알림 뒤 새 core를 기다리는 한도이기도 하다.
    pub connect_limit: Duration,
    /// 띄운 serve가 바로 끝났을 때 다시 띄우기까지.
    pub respawn_delay: Duration,
    /// self-install이 core-running이면 붙기부터 다시 하기까지.
    pub core_running_retry: Duration,
    pub request_timeout: Duration,
    pub slow_request_timeout: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            retry: Duration::from_millis(200),
            connect_limit: Duration::from_secs(10),
            respawn_delay: Duration::from_secs(1),
            core_running_retry: Duration::from_secs(1),
            request_timeout: Duration::from_secs(30),
            slow_request_timeout: Duration::from_secs(120),
        }
    }
}

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// 실행 파일 다루기. 시험은 가짜로 바꿔 끼운다.
pub trait LinkHost: Send + Sync + 'static {
    fn sock_path(&self) -> PathBuf;
    /// 싣고 온 실행 파일의 버전(hello에 싣는다).
    fn version(&self) -> BoxFuture<Result<String, String>>;
    /// 싣고 온 실행 파일을 정식 위치에 둔다. 개발 빌드는 설치하지 않고 `Unchanged`다.
    fn install(&self) -> BoxFuture<Result<InstallOutcome, String>>;
    fn spawn_serve(&self) -> ServeHandle;
}

/// 채널에 메시지 하나를 넣는다(계획 3.2절의 채널 메시지).
pub type Sink = Arc<dyn Fn(Value) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// 화면이 아직 채널을 걸지 않았다.
    Idle,
    Connecting,
    ConfirmReplace,
    WaitingReplace,
    Ready,
    UpdateNeeded,
    Failed,
    Disposed,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Phase::Idle | Phase::Connecting | Phase::Disposed => "connecting",
            Phase::ConfirmReplace => "confirm-replace",
            Phase::WaitingReplace => "waiting-replace",
            Phase::Ready => "ready",
            Phase::UpdateNeeded => "update-needed",
            Phase::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Ready,
    Retry,
    Stop,
}

enum Pending {
    /// 화면의 요청. 답은 채널의 `reply`·`error`로 간다.
    Front {
        page: u64,
        req_id: u64,
        method: String,
        session: Option<String>,
        deadline: Instant,
    },
    /// 백엔드 자신의 요청(hello·host.workspaces.set·core.replace·알림 단추 등).
    Internal {
        method: &'static str,
        tx: oneshot::Sender<AppResult<Value>>,
        deadline: Instant,
    },
}

impl Pending {
    fn deadline(&self) -> Instant {
        match self {
            Pending::Front { deadline, .. } | Pending::Internal { deadline, .. } => *deadline,
        }
    }

    fn method(&self) -> &str {
        match self {
            Pending::Front { method, .. } => method,
            Pending::Internal { method, .. } => method,
        }
    }
}

struct ConnSlot {
    serial: u64,
    writer: mpsc::UnboundedSender<Vec<u8>>,
    next_id: u64,
    pending: HashMap<u64, Pending>,
    closed: bool,
    /// 이 연결로 교체(`core.replace`)로 내려간다는 것을 알았다 — 다른 화면이 core를 바꾸고 새 core를 띄운다(spec/03 2.2절).
    /// `core.closing {reason: 'replace'}` 이벤트나 어느 요청이든 `reason: 'replace'`인 `closing` 오류 답으로 안다.
    replaced: bool,
    closed_tx: watch::Sender<bool>,
    tasks: [AbortHandle; 2],
}

/// 준비 전에 들어와 기다리는 요청.
struct Waiter {
    id: u64,
    /// 이 연결로만 보낸다(알림 단추). 그 연결이 끝나면 버린다.
    conn: Option<u64>,
    out: Outgoing,
}

enum Outgoing {
    Front {
        page: u64,
        req_id: u64,
        method: String,
        params: Value,
        deadline: Instant,
    },
    Fire {
        method: &'static str,
        params: Value,
        deadline: Instant,
    },
}

/// 열린 워크스페이스 목록. 한 번에 하나씩 보내고, 보내는 동안 들어온 목록은 마지막 것만 이어 보낸다.
#[derive(Default)]
struct Workspaces {
    latest: Vec<String>,
    /// `latest`의 세대. 목록이 들어올 때마다 1씩 는다.
    generation: u64,
    /// 지금 연결에서 답을 받은 세대.
    answered: u64,
    in_flight: bool,
    /// 세대와 그 목록을 보낸 명령. 그 세대 이상의 답이 오면 그 답으로 끝난다.
    waiters: Vec<(u64, oneshot::Sender<AppResult<Value>>)>,
}

/// 세션 하나에서 화면이 그리지 않은 출력.
#[derive(Default)]
struct Undrawn {
    entries: VecDeque<(u64, usize)>,
    bytes: usize,
    /// 넘쳐서 `resync`를 보냈다. 그 세션의 `session.open` 답까지 출력을 버린다.
    dropping: bool,
}

struct State {
    phase: Phase,
    version: Option<String>,
    conn: Option<ConnSlot>,
    /// 연결마다 1씩 는다. 채널의 `epoch`.
    epoch: u64,
    loop_running: bool,
    /// 다른 화면이 교체 중이라 띄우지 않고 다시 붙어 보기만 하는 한도.
    passive_until: Option<Instant>,
    /// 이 화면이 띄운 serve(기동 한도를 넘겨도 살아 있으면 다시 띄우지 않는다).
    serve: Option<u64>,
    serve_count: u64,
    serve_exited_at: Option<Instant>,
    waiters: Vec<Waiter>,
    waiter_count: u64,
    core_version: Option<String>,
    running_sessions: Option<u64>,
    question: Option<(String, oneshot::Sender<bool>)>,
    question_count: u64,
    read_only: Option<String>,
    error: Option<String>,
    sink: Option<Sink>,
    /// 채널을 걸 때마다 1씩 는다. 앞 페이지(다시 불러오기 전)의 요청 답은 새 채널에 보내지 않는다.
    page: u64,
    workspaces: Workspaces,
    undrawn: HashMap<String, Undrawn>,
    focused: bool,
    last_state: Option<Value>,
}

impl State {
    fn emit(&self, msg: Value) {
        if let Some(sink) = &self.sink {
            sink(msg);
        }
    }

    fn emit_front(&self, page: u64, req_id: u64, r: AppResult<Value>) {
        if page != self.page {
            return;
        }
        self.emit(match r {
            Ok(result) => json!({ "type": "reply", "reqId": req_id, "result": result }),
            Err(error) => json!({ "type": "error", "reqId": req_id, "error": error }),
        });
    }

    /// 상태가 바뀌었으면 채널에 알린다.
    fn publish(&mut self) {
        let mut msg = json!({ "type": "state", "epoch": self.epoch, "state": self.phase.name() });
        if let Some(r) = &self.read_only {
            msg["readOnly"] = json!(r);
        }
        if matches!(self.phase, Phase::ConfirmReplace | Phase::WaitingReplace) {
            msg["runningSessions"] = json!(self.running_sessions);
        }
        if matches!(self.phase, Phase::Ready | Phase::UpdateNeeded)
            && let Some(v) = &self.core_version
        {
            msg["coreVersion"] = json!(v);
        }
        if let (Phase::ConfirmReplace, Some((q, _))) = (self.phase, &self.question) {
            msg["questionId"] = json!(q);
        }
        if let (Phase::Failed, Some(e)) = (self.phase, &self.error) {
            msg["error"] = json!(e);
        }
        if self.last_state.as_ref() != Some(&msg) {
            self.last_state = Some(msg.clone());
            self.emit(msg);
        }
    }

    fn live_conn(&mut self) -> Option<&mut ConnSlot> {
        self.conn.as_mut().filter(|c| !c.closed)
    }

    fn resolve_workspaces(&mut self, generation: u64, r: &AppResult<Value>) {
        let (done, rest) = std::mem::take(&mut self.workspaces.waiters)
            .into_iter()
            .partition(|(g, _)| *g <= generation);
        self.workspaces.waiters = rest;
        for (_, tx) in done {
            let _ = tx.send(r.clone());
        }
    }

    fn fail_waiters(&mut self, e: AppError) {
        for w in std::mem::take(&mut self.waiters) {
            if let Outgoing::Front { page, req_id, .. } = w.out {
                self.emit_front(page, req_id, Err(e.clone()));
            }
        }
        for (_, tx) in std::mem::take(&mut self.workspaces.waiters) {
            let _ = tx.send(Err(e.clone()));
        }
    }
}

fn disconnected() -> AppError {
    AppError::new(error::DISCONNECTED, "core 연결이 끊겼다")
}

fn unavailable(message: impl Into<String>) -> AppError {
    AppError::new(error::UNAVAILABLE, message)
}

fn timed_out(method: &str) -> AppError {
    AppError::new(
        error::TIMEOUT,
        format!("{method}: core가 시한 안에 답하지 않았다"),
    )
}

/// 다시 붙기로 넘어갈 오류(내려가는 중·끊김·무응답).
fn transient(e: &AppError) -> bool {
    matches!(
        e.kind.as_str(),
        "closing" | error::DISCONNECTED | error::TIMEOUT
    )
}

fn rpc_error(err: &Value) -> AppError {
    let data = err.get("data").cloned().filter(Value::is_object);
    let kind = data
        .as_ref()
        .and_then(|d| d.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("failed");
    let message = err
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("core 오류");
    let e = AppError::new(kind, message);
    match data {
        Some(d) => e.with_data(d),
        None => e,
    }
}

pub struct Link {
    st: Mutex<State>,
    host: Box<dyn LinkHost>,
    timing: Timing,
    rt: Handle,
    disposed: watch::Sender<bool>,
}

impl Link {
    pub fn new(host: Box<dyn LinkHost>, timing: Timing, rt: Handle) -> Arc<Self> {
        Arc::new(Self {
            st: Mutex::new(State {
                phase: Phase::Idle,
                version: None,
                conn: None,
                epoch: 0,
                loop_running: false,
                passive_until: None,
                serve: None,
                serve_count: 0,
                serve_exited_at: None,
                waiters: Vec::new(),
                waiter_count: 0,
                core_version: None,
                running_sessions: None,
                question: None,
                question_count: 0,
                read_only: None,
                error: None,
                sink: None,
                page: 0,
                workspaces: Workspaces::default(),
                undrawn: HashMap::new(),
                focused: false,
                last_state: None,
            }),
            host,
            timing,
            rt,
            disposed: watch::channel(false).0,
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_disposed(&self) -> bool {
        *self.disposed.borrow()
    }

    // ─── 화면 쪽 명령 ───

    /// 채널을 건다. 지금 상태를 곧바로 보낸다. 처음 걸 때 붙기를 시작한다(그 전에 온 알림을 잃지 않게).
    pub fn subscribe(self: &Arc<Self>, sink: Sink) {
        let mut st = self.lock();
        // 다시 건 채널(페이지 다시 불러오기)이면 앞 페이지의 요청은 버린다. 처음 걸기 전에 들어온 요청은 이 채널의 것이다.
        if st.sink.replace(sink).is_some() {
            st.page += 1;
        }
        let page = st.page;
        st.waiters.retain(|w| match &w.out {
            Outgoing::Front { page: p, .. } => *p == page,
            Outgoing::Fire { .. } => true,
        });
        st.last_state = None;
        st.publish();
        if st.phase == Phase::Idle {
            self.kick(&mut st);
        }
    }

    /// 요청 하나. 답·오류는 채널로 간다. 준비 전이면 시한 안에서 기다렸다가 보낸다.
    pub fn request(self: &Arc<Self>, req_id: u64, method: String, params: Value) {
        let mut st = self.lock();
        let page = st.page;
        match st.phase {
            Phase::Disposed => st.emit_front(page, req_id, Err(disconnected())),
            Phase::UpdateNeeded => st.emit_front(
                page,
                req_id,
                Err(unavailable("화면을 업데이트해야 core에 붙는다")),
            ),
            phase => {
                let limit = if SLOW_METHODS.contains(&method.as_str()) {
                    self.timing.slow_request_timeout
                } else {
                    self.timing.request_timeout
                };
                let deadline = Instant::now() + limit;
                if phase == Phase::Ready {
                    self.send_front(&mut st, page, req_id, method, params, deadline);
                    return;
                }
                let out = Outgoing::Front {
                    page,
                    req_id,
                    method,
                    params,
                    deadline,
                };
                self.wait(&mut st, None, out, deadline);
                if phase == Phase::Failed {
                    self.kick(&mut st);
                }
            }
        }
    }

    /// 교체 질문의 답. 지난 질문의 답은 버린다.
    pub fn answer(&self, question_id: &str, accept: bool) {
        let mut st = self.lock();
        if st.question.as_ref().is_some_and(|(q, _)| q == question_id)
            && let Some((_, tx)) = st.question.take()
        {
            let _ = tx.send(accept);
        }
    }

    /// 열린 워크스페이스 목록. 이 목록(또는 그 뒤에 들어온 목록)의 `host.workspaces.set` 답으로 끝난다.
    /// 붙지 않았으면 붙을 때 보내고, 시한(기본 시한) 안에 답이 없으면 `timeout`이다.
    pub fn set_workspaces(
        self: &Arc<Self>,
        paths: Vec<String>,
    ) -> impl Future<Output = AppResult<Value>> + Send + 'static {
        let (tx, rx) = oneshot::channel();
        {
            let mut st = self.lock();
            match st.phase {
                Phase::Disposed => {
                    let _ = tx.send(Err(disconnected()));
                }
                Phase::UpdateNeeded => {
                    let _ = tx.send(Err(unavailable("화면을 업데이트해야 core에 붙는다")));
                }
                phase => {
                    st.workspaces.latest = paths;
                    st.workspaces.generation += 1;
                    let generation = st.workspaces.generation;
                    st.workspaces.waiters.push((generation, tx));
                    if phase == Phase::Failed {
                        self.kick(&mut st);
                    }
                    self.pump_workspaces(&mut st);
                }
            }
        }
        let limit = self.timing.request_timeout;
        async move {
            match tokio::time::timeout(limit, rx).await {
                Ok(Ok(r)) => r,
                Ok(Err(_)) => Err(disconnected()),
                Err(_) => Err(timed_out("host.workspaces.set")),
            }
        }
    }

    /// 화면이 그 세션 출력을 `seq`까지 그렸다.
    pub fn ack(&self, session_id: &str, seq: u64) {
        let mut st = self.lock();
        if let Some(u) = st.undrawn.get_mut(session_id) {
            while u.entries.front().is_some_and(|(s, _)| *s <= seq) {
                let (_, n) = u.entries.pop_front().unwrap_or_default();
                u.bytes -= n;
            }
        }
    }

    /// 알림 단추. 알림을 낸 연결(`epoch`)에만 보낸다. 그 연결이 끝났거나 준비 전에 끝나면 버린다.
    pub fn notice_action(self: &Arc<Self>, epoch: u64, notice_id: String, action_id: String) {
        let mut st = self.lock();
        if st
            .conn
            .as_ref()
            .is_none_or(|c| c.closed || c.serial != epoch)
        {
            return;
        }
        let deadline = Instant::now() + self.timing.request_timeout;
        let out = Outgoing::Fire {
            method: "notice.action",
            params: json!({ "noticeId": notice_id, "actionId": action_id }),
            deadline,
        };
        if st.phase == Phase::Ready {
            self.send_out(&mut st, out);
        } else {
            self.wait(&mut st, Some(epoch), out, deadline);
        }
    }

    /// 창 초점. 초점을 얻으면 `host.focus`를 보낸다(보드에서 연 세션을 어느 화면에 보낼지 core가 고르는 근거).
    pub fn set_focused(self: &Arc<Self>, focused: bool) {
        let mut st = self.lock();
        st.focused = focused;
        if focused && st.phase == Phase::Ready {
            self.fire(&mut st, "host.focus", json!({}));
        }
    }

    /// 연결·재시도를 모두 닫는다. 그 뒤로는 serve를 띄우지 않는다.
    pub fn dispose(&self) {
        let _ = self.disposed.send(true);
        let mut st = self.lock();
        st.phase = Phase::Disposed;
        st.question = None;
        if let Some(serial) = st.conn.as_ref().map(|c| c.serial) {
            self.close_conn(&mut st, serial);
        }
        st.fail_waiters(disconnected());
    }

    // ─── 보내기 ───

    fn wait(self: &Arc<Self>, st: &mut State, conn: Option<u64>, out: Outgoing, deadline: Instant) {
        st.waiter_count += 1;
        let id = st.waiter_count;
        st.waiters.push(Waiter { id, conn, out });
        let me = Arc::clone(self);
        self.rt.spawn(async move {
            tokio::time::sleep_until(deadline).await;
            let mut st = me.lock();
            let Some(i) = st.waiters.iter().position(|w| w.id == id) else {
                return;
            };
            if let Outgoing::Front {
                page,
                req_id,
                method,
                ..
            } = st.waiters.remove(i).out
            {
                let limit = if SLOW_METHODS.contains(&method.as_str()) {
                    me.timing.slow_request_timeout
                } else {
                    me.timing.request_timeout
                };
                let e = AppError::new(
                    error::TIMEOUT,
                    format!(
                        "{method}: core가 {}초 안에 답하지 않았다",
                        limit.as_secs_f32()
                    ),
                );
                st.emit_front(page, req_id, Err(e));
            }
        });
    }

    fn send_out(self: &Arc<Self>, st: &mut State, out: Outgoing) {
        match out {
            Outgoing::Front {
                page,
                req_id,
                method,
                params,
                deadline,
            } => self.send_front(st, page, req_id, method, params, deadline),
            Outgoing::Fire {
                method,
                params,
                deadline,
            } => {
                let _ = self.send_internal(st, method, params, deadline);
            }
        }
    }

    /// 지금 연결에 줄 하나를 쓰고 기다림 목록에 넣는다. 줄 번호를 돌려준다.
    fn write(
        self: &Arc<Self>,
        st: &mut State,
        method: &str,
        params: &Value,
        deadline: Instant,
        pending: impl FnOnce() -> Pending,
    ) -> AppResult<()> {
        let conn = st.live_conn().ok_or_else(disconnected)?;
        if Instant::now() >= deadline {
            return Err(timed_out(method));
        }
        let id = conn.next_id;
        let mut line = serde_json::to_vec(
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        )?;
        // core는 상한을 넘는 줄을 받으면 연결을 닫는다(spec/03 5.1절). 이 앱의 모든 세션이 떨어지지 않게 그 요청만 실패시킨다.
        if line.len() > MAX_LINE_BYTES {
            return Err(AppError::invalid(format!(
                "{method}: 요청이 너무 크다(한 줄 16MiB 상한)"
            )));
        }
        line.push(b'\n');
        conn.next_id += 1;
        conn.pending.insert(id, pending());
        let _ = conn.writer.send(line);
        let serial = conn.serial;
        let me = Arc::clone(self);
        self.rt.spawn(async move {
            tokio::time::sleep_until(deadline).await;
            let mut st = me.lock();
            let Some(conn) = st.conn.as_mut().filter(|c| c.serial == serial) else {
                return;
            };
            if let Some(p) = conn.pending.remove(&id) {
                let e = timed_out(p.method());
                me.deliver(&mut st, p, Err(e));
            }
        });
        Ok(())
    }

    fn send_front(
        self: &Arc<Self>,
        st: &mut State,
        page: u64,
        req_id: u64,
        method: String,
        params: Value,
        deadline: Instant,
    ) {
        if page != st.page {
            return;
        }
        let session = params
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if method == "session.detach"
            && let Some(s) = &session
        {
            st.undrawn.remove(s);
        }
        let m = method.clone();
        let r = self.write(st, &method, &params, deadline, move || Pending::Front {
            page,
            req_id,
            method: m,
            session,
            deadline,
        });
        if let Err(e) = r {
            st.emit_front(page, req_id, Err(e));
        }
    }

    fn send_internal(
        self: &Arc<Self>,
        st: &mut State,
        method: &'static str,
        params: Value,
        deadline: Instant,
    ) -> AppResult<oneshot::Receiver<AppResult<Value>>> {
        let (tx, rx) = oneshot::channel();
        self.write(st, method, &params, deadline, move || Pending::Internal {
            method,
            tx,
            deadline,
        })?;
        Ok(rx)
    }

    /// 답을 기다리지 않는 요청.
    fn fire(self: &Arc<Self>, st: &mut State, method: &'static str, params: Value) {
        let deadline = Instant::now() + self.timing.request_timeout;
        let _ = self.send_internal(st, method, params, deadline);
    }

    /// `serial` 연결로 요청 하나를 보내고 답을 기다린다.
    async fn call(
        self: &Arc<Self>,
        serial: u64,
        method: &'static str,
        params: Value,
    ) -> AppResult<Value> {
        let deadline = Instant::now() + self.timing.request_timeout;
        let rx = {
            let mut st = self.lock();
            if st.conn.as_ref().is_none_or(|c| c.serial != serial) {
                return Err(disconnected());
            }
            self.send_internal(&mut st, method, params, deadline)?
        };
        rx.await.unwrap_or_else(|_| Err(disconnected()))
    }

    fn deliver(&self, st: &mut State, p: Pending, r: AppResult<Value>) {
        match p {
            Pending::Internal { tx, .. } => {
                let _ = tx.send(r);
            }
            Pending::Front {
                page,
                req_id,
                method,
                session,
                ..
            } => {
                if let Ok(result) = &r {
                    // snapshot을 받았다. 그 앞 출력은 snapshot에 들어 있으므로 그리지 않은 출력을 새로 센다.
                    let opened = match method.as_str() {
                        "session.open" => session,
                        "session.create" => result
                            .get("sessionId")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        _ => None,
                    };
                    if let Some(s) = opened {
                        st.undrawn.insert(s, Undrawn::default());
                    }
                }
                st.emit_front(page, req_id, r);
            }
        }
    }

    // ─── 워크스페이스 목록 ───

    fn pump_workspaces(self: &Arc<Self>, st: &mut State) {
        let ws = &st.workspaces;
        if st.phase != Phase::Ready || ws.in_flight || ws.generation <= ws.answered {
            return;
        }
        let Some(serial) = st.live_conn().map(|c| c.serial) else {
            return;
        };
        let generation = st.workspaces.generation;
        let params = json!({ "workspaces": st.workspaces.latest });
        let deadline = Instant::now() + self.timing.request_timeout;
        let Ok(rx) = self.send_internal(st, "host.workspaces.set", params, deadline) else {
            return;
        };
        st.workspaces.in_flight = true;
        let me = Arc::clone(self);
        self.rt.spawn(async move {
            let r = rx.await.unwrap_or_else(|_| Err(disconnected()));
            let mut st = me.lock();
            st.workspaces.in_flight = false;
            // 끊김·무응답이면 다시 붙을 때 handshake가 마지막 목록을 보낸다.
            if !matches!(&r, Err(e) if transient(e)) {
                me.workspaces_answered(&mut st, serial, generation, r);
            }
            me.pump_workspaces(&mut st);
        });
    }

    fn workspaces_answered(
        &self,
        st: &mut State,
        serial: u64,
        generation: u64,
        r: AppResult<Value>,
    ) {
        st.workspaces.answered = generation;
        // 보내는 사이 새 목록이 들어왔으면 이 답은 낡았다. 새 목록의 답으로 함께 끝낸다.
        if st.workspaces.generation != generation {
            return;
        }
        if let Ok(result) = &r {
            st.emit(json!({ "type": "workspaces", "epoch": serial, "result": result }));
        }
        st.resolve_workspaces(generation, &r);
    }

    // ─── 연결 하나: 줄 단위 JSON-RPC ───

    fn install_conn(self: &Arc<Self>, st: &mut State, stream: UnixStream) -> u64 {
        st.epoch += 1;
        let serial = st.epoch;
        st.read_only = None;
        st.undrawn.clear();
        let (rd, wr) = stream.into_split();
        let (writer, rx) = mpsc::unbounded_channel();
        let write_task = self.rt.spawn(write_loop(wr, rx)).abort_handle();
        let read_task = self
            .rt
            .spawn(Arc::clone(self).read_loop(serial, rd))
            .abort_handle();
        st.conn = Some(ConnSlot {
            serial,
            writer,
            next_id: 1,
            pending: HashMap::new(),
            closed: false,
            replaced: false,
            closed_tx: watch::channel(false).0,
            tasks: [write_task, read_task],
        });
        serial
    }

    /// 그 연결을 닫고 답을 못 받은 요청을 끊김으로 실패시킨다. 이미 닫혔으면 아무것도 하지 않는다.
    fn close_conn(&self, st: &mut State, serial: u64) {
        let Some(conn) = st.conn.as_mut().filter(|c| c.serial == serial && !c.closed) else {
            return;
        };
        conn.closed = true;
        for t in &conn.tasks {
            t.abort();
        }
        let pending: Vec<Pending> = conn.pending.drain().map(|(_, p)| p).collect();
        let _ = conn.closed_tx.send(true);
        for p in pending {
            self.deliver(st, p, Err(disconnected()));
        }
    }

    fn close(&self, serial: u64) {
        let mut st = self.lock();
        self.close_conn(&mut st, serial);
    }

    async fn wait_closed(&self, serial: u64) {
        let rx = self
            .lock()
            .conn
            .as_ref()
            .filter(|c| c.serial == serial)
            .map(|c| c.closed_tx.subscribe());
        if let Some(mut rx) = rx {
            let _ = rx.wait_for(|closed| *closed).await;
        }
    }

    async fn read_loop(self: Arc<Self>, serial: u64, mut rd: OwnedReadHalf) {
        // 아직 개행이 오지 않은 앞 조각.
        let mut partial: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        'read: loop {
            let n = match rd.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let data = &chunk[..n];
            let mut st = self.lock();
            let mut start = 0;
            while let Some(i) = data[start..].iter().position(|b| *b == b'\n') {
                let end = start + i;
                if partial.len() + (end - start) > MAX_LINE_BYTES {
                    break 'read;
                }
                let line = if partial.is_empty() {
                    &data[start..end]
                } else {
                    partial.extend_from_slice(&data[start..end]);
                    &partial[..]
                };
                if !line.is_empty() {
                    self.handle_line(&mut st, serial, line, Instant::now());
                }
                partial.clear();
                start = end + 1;
                if st
                    .conn
                    .as_ref()
                    .is_none_or(|c| c.serial != serial || c.closed)
                {
                    return;
                }
            }
            partial.extend_from_slice(&data[start..]);
            if partial.len() > MAX_LINE_BYTES {
                break;
            }
        }
        self.close(serial);
    }

    // 한 줄씩 잠금 안에서 처리한다 — 답이 그 뒤 줄의 이벤트보다 먼저 채널에 들어간다.
    fn handle_line(&self, st: &mut State, serial: u64, line: &[u8], now: Instant) {
        let Ok(msg) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let Some(conn) = st.conn.as_mut().filter(|c| c.serial == serial && !c.closed) else {
            return;
        };
        if let Some(id) = msg.get("id").and_then(Value::as_u64) {
            let Some(p) = conn.pending.remove(&id) else {
                return;
            };
            // 시한 타이머보다 답이 먼저 처리되는 경우: 시한이 지났으면 답을 버린다.
            if now >= p.deadline() {
                let e = timed_out(p.method());
                self.deliver(st, p, Err(e));
                return;
            }
            let r = match msg.get("error") {
                Some(err) => {
                    let e = rpc_error(err);
                    if e.kind == "closing"
                        && e.data.as_ref().and_then(|d| d.get("reason")) == Some(&json!("replace"))
                    {
                        conn.replaced = true;
                    }
                    Err(e)
                }
                None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
            };
            self.deliver(st, p, r);
            return;
        }
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            return;
        };
        let params = msg.get("params");
        let param = |key: &str| params.and_then(|p| p.get(key));
        match method {
            "core.closing" if param("reason") == Some(&json!("replace")) => conn.replaced = true,
            "notice" if param("kind") == Some(&json!("recovery-failed")) => {
                st.read_only = param("message").and_then(Value::as_str).map(str::to_owned);
                st.publish();
            }
            "session.output" => {
                let (Some(sid), Some(seq)) = (
                    param("sessionId").and_then(Value::as_str),
                    param("seq").and_then(Value::as_u64),
                ) else {
                    return;
                };
                let bytes = param("dataBase64")
                    .and_then(Value::as_str)
                    .map_or(0, |d| d.len() / 4 * 3);
                let u = st.undrawn.entry(sid.to_owned()).or_default();
                if u.dropping {
                    return;
                }
                u.entries.push_back((seq, bytes));
                u.bytes += bytes;
                if u.bytes > UNDRAWN_LIMIT {
                    *u = Undrawn {
                        dropping: true,
                        ..Undrawn::default()
                    };
                    st.emit(json!({ "type": "resync", "sessionId": sid }));
                    return;
                }
            }
            _ => {}
        }
        let mut event = json!({ "type": "event", "epoch": serial, "method": method });
        if let Some(p) = params {
            event["params"] = p.clone();
        }
        st.emit(event);
    }

    // ─── 붙기·교체·다시 붙기 ───

    fn set_phase(&self, st: &mut State, phase: Phase) {
        if st.phase == Phase::Disposed {
            return;
        }
        st.phase = phase;
        if phase == Phase::Connecting {
            st.question = None;
        }
        st.publish();
    }

    fn fail(&self, st: &mut State, message: String) {
        if st.phase == Phase::Disposed {
            return;
        }
        tracing::warn!("core 연결 실패: {message}");
        st.error = Some(message.clone());
        self.set_phase(st, Phase::Failed);
        st.fail_waiters(unavailable(message));
    }

    fn need_update(&self, st: &mut State, core_version: Option<String>) {
        tracing::warn!(
            "화면이 core보다 옛 버전이다 (core {})",
            core_version.as_deref().unwrap_or("알 수 없음")
        );
        st.core_version = core_version;
        self.set_phase(st, Phase::UpdateNeeded);
        st.fail_waiters(unavailable("화면을 업데이트해야 core에 붙는다"));
    }

    fn kick(self: &Arc<Self>, st: &mut State) {
        if st.loop_running || st.phase == Phase::Disposed {
            return;
        }
        st.loop_running = true;
        let me = Arc::clone(self);
        self.rt.spawn(async move {
            me.run().await;
            let mut st = me.lock();
            st.loop_running = false;
            // 실패를 알리는 사이 들어온 요청이 있으면 다시 붙어 본다.
            if st.phase == Phase::Failed && !st.waiters.is_empty() {
                me.kick(&mut st);
            }
        });
    }

    async fn sleep(&self, d: Duration) {
        let mut disposed = self.disposed.subscribe();
        tokio::select! {
            _ = tokio::time::sleep(d) => {}
            _ = disposed.wait_for(|d| *d) => {}
        }
    }

    async fn open(&self) -> Option<UnixStream> {
        if self.is_disposed() {
            return None;
        }
        let s = UnixStream::connect(self.host.sock_path()).await.ok()?;
        (!self.is_disposed()).then_some(s)
    }

    async fn run(self: &Arc<Self>) {
        if self.lock().version.is_none() {
            match self.host.version().await {
                Ok(v) => self.lock().version = Some(v),
                Err(e) => {
                    let mut st = self.lock();
                    self.fail(&mut st, format!("싣고 온 실행 파일을 읽지 못했다: {e}"));
                    return;
                }
            }
        }
        while !self.is_disposed() {
            {
                let mut st = self.lock();
                self.set_phase(&mut st, Phase::Connecting);
            }
            let mut stream = self.open().await;
            if self.is_disposed() {
                return;
            }
            if stream.is_none() {
                // 다른 화면이 core를 바꾸는 중: 새 core는 그 화면이 띄우므로 설치도 띄우기도 하지 않고 다시 붙어 보기만 한다
                // (spec/03 2.2절 3단계). 한도 안에 못 붙으면 2.1절대로 띄운다.
                let passive = self
                    .lock()
                    .passive_until
                    .is_some_and(|t| Instant::now() < t);
                if passive {
                    self.sleep(self.timing.retry).await;
                    continue;
                }
                self.lock().passive_until = None;
                match self.bring_up().await {
                    Ok(s) => stream = Some(s),
                    Err(Outcome::Retry) => continue,
                    Err(_) => return,
                }
            }
            let Some(stream) = stream else { continue };
            let serial = {
                let mut st = self.lock();
                self.install_conn(&mut st, stream)
            };
            let result = self.handshake(serial).await;
            if result == Outcome::Stop {
                return;
            }
            if result == Outcome::Ready {
                self.wait_closed(serial).await;
            }
            {
                let mut st = self.lock();
                self.close_conn(&mut st, serial);
                let replaced = st.conn.take().is_some_and(|c| c.replaced);
                if self.is_disposed() {
                    return;
                }
                // 준비 중이든 ready 뒤든 이 연결로 교체 알림을 받았으면, 새 core는 바꾸는 화면이 띄운다(spec/03 2.2절 3단계).
                if replaced {
                    st.passive_until = Some(Instant::now() + self.timing.connect_limit);
                    tracing::info!("다른 화면이 core를 바꾼다. 새 core에 다시 붙어 본다");
                } else if result == Outcome::Ready {
                    tracing::info!("core 연결이 끊겼다. 다시 붙는다");
                }
            }
            if result != Outcome::Ready {
                self.sleep(self.timing.retry).await;
            }
        }
    }

    // core가 없을 때: self-install → serve 띄우기 → 붙을 때까지(spec/03 2.1·12.1절).
    async fn bring_up(self: &Arc<Self>) -> Result<UnixStream, Outcome> {
        let outcome = self.host.install().await;
        if self.is_disposed() {
            return Err(Outcome::Stop);
        }
        match outcome {
            Err(e) => {
                let mut st = self.lock();
                self.fail(&mut st, e);
                return Err(Outcome::Stop);
            }
            Ok(InstallOutcome::NewerInstalled) => {
                let mut st = self.lock();
                self.need_update(&mut st, None);
                return Err(Outcome::Stop);
            }
            Ok(InstallOutcome::CoreRunning) => {
                self.sleep(self.timing.core_running_retry).await;
                return Err(Outcome::Retry);
            }
            Ok(_) => {}
        }
        let deadline = Instant::now() + self.timing.connect_limit;
        {
            let mut st = self.lock();
            if st.serve.is_none() {
                self.spawn(&mut st);
            }
        }
        while Instant::now() < deadline {
            let s = self.open().await;
            if self.is_disposed() {
                return Err(Outcome::Stop);
            }
            if let Some(s) = s {
                return Ok(s);
            }
            {
                let mut st = self.lock();
                if st.serve.is_none()
                    && st
                        .serve_exited_at
                        .is_some_and(|t| t.elapsed() >= self.timing.respawn_delay)
                {
                    self.spawn(&mut st);
                }
            }
            self.sleep(self.timing.retry).await;
            if self.is_disposed() {
                return Err(Outcome::Stop);
            }
        }
        let mut st = self.lock();
        self.fail(
            &mut st,
            format!(
                "core를 {}초 안에 띄우지 못했다",
                self.timing.connect_limit.as_secs_f32()
            ),
        );
        Err(Outcome::Stop)
    }

    /// serve를 띄우고 끝날 때까지 쥔다. 잠금을 못 잡아 바로 끝난 serve는 respawn_delay 뒤 다시 띄운다(spec/03 2.1절).
    fn spawn(self: &Arc<Self>, st: &mut State) {
        let h = self.host.spawn_serve();
        st.serve_count += 1;
        let n = st.serve_count;
        st.serve = Some(n);
        st.serve_exited_at = None;
        let me = Arc::clone(self);
        self.rt.spawn(async move {
            let _ = h.exited.await;
            let mut st = me.lock();
            if st.serve == Some(n) {
                st.serve = None;
                st.serve_exited_at = Some(Instant::now());
            }
        });
    }

    async fn handshake(self: &Arc<Self>, serial: u64) -> Outcome {
        let version = self.lock().version.clone().unwrap_or_default();
        let hello = self
            .call(
                serial,
                "hello",
                json!({ "client": "host", "app": "desktop", "version": version, "protocol": PROTOCOL }),
            )
            .await;
        let hello = match hello {
            Ok(h) => h,
            Err(e) if e.kind == "version-mismatch" => return self.replace(serial, e.data).await,
            Err(e) => {
                // 교체로 내려가는 core는 다른 화면이 새 core를 띄운다 — 연결이 그 이유를 알아(`replaced`) 새 core를 기다린다.
                // 일반 종료(idle)로 내려가는 core는 기다릴 새 core가 없으니 이 화면이 2.1절대로 띄운다.
                self.close(serial);
                if transient(&e) {
                    return Outcome::Retry;
                }
                let mut st = self.lock();
                self.fail(&mut st, e.message);
                return Outcome::Stop;
            }
        };

        let (paths, generation) = {
            let st = self.lock();
            (st.workspaces.latest.clone(), st.workspaces.generation)
        };
        let workspaces = if paths.is_empty() {
            Ok(json!({ "workspaces": [] }))
        } else {
            let r = self
                .call(
                    serial,
                    "host.workspaces.set",
                    json!({ "workspaces": paths }),
                )
                .await;
            if let Err(e) = &r {
                if transient(e) {
                    self.close(serial);
                    return Outcome::Retry;
                }
                tracing::warn!("host.workspaces.set 실패: {e}");
            }
            r
        };

        let mut st = self.lock();
        if self.is_disposed() {
            self.close_conn(&mut st, serial);
            return Outcome::Stop;
        }
        // 준비 중 교체 알림을 받았으면 내려가는 core다. ready로 공개하지 않고 교체 대기(run)로 간다.
        if st.conn.as_ref().is_none_or(|c| c.replaced || c.closed) {
            self.close_conn(&mut st, serial);
            return Outcome::Retry;
        }
        st.passive_until = None;
        st.core_version = hello
            .get("coreVersion")
            .and_then(Value::as_str)
            .map(str::to_owned);
        tracing::info!("core {}에 붙었다", st.core_version.as_deref().unwrap_or(""));
        self.set_phase(&mut st, Phase::Ready);
        if paths.is_empty() {
            st.workspaces.answered = generation;
            st.resolve_workspaces(generation, &workspaces);
        } else {
            self.workspaces_answered(&mut st, serial, generation, workspaces);
        }
        // 이 연결로만 보내기로 한 대기 요청(알림 단추)이 지난 연결의 것이면 버린다.
        for w in std::mem::take(&mut st.waiters) {
            if w.conn.is_some_and(|c| c != serial) {
                continue;
            }
            self.send_out(&mut st, w.out);
        }
        if st.focused {
            self.fire(&mut st, "host.focus", json!({}));
        }
        self.pump_workspaces(&mut st);
        Outcome::Ready
    }

    // 버전이 다른 core(spec/03 2.2절). 이 연결에서는 core.replace만 받는다.
    async fn replace(self: &Arc<Self>, serial: u64, data: Option<Value>) -> Outcome {
        let field = |key: &str| data.as_ref().and_then(|d| d.get(key));
        let core_version = field("coreVersion")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mine = self.lock().version.clone().unwrap_or_default();
        if let Some(cv) = &core_version
            && compare_versions(&mine, cv).is_lt()
        {
            self.close(serial);
            let mut st = self.lock();
            self.need_update(&mut st, core_version);
            return Outcome::Stop;
        }
        let mut running = field("runningSessions")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        loop {
            if running > 0 {
                let rx = {
                    let mut st = self.lock();
                    let (tx, rx) = oneshot::channel();
                    st.question_count += 1;
                    st.question = Some((format!("q{}", st.question_count), tx));
                    st.running_sessions = Some(running);
                    self.set_phase(&mut st, Phase::ConfirmReplace);
                    rx
                };
                // 질문 창이 떠 있는 사이 연결이 닫히면(다른 화면이 교체를 끝냄) 답을 기다리지 않고 처음부터 한다.
                let answer = tokio::select! {
                    a = rx => a.ok(),
                    _ = self.wait_closed(serial) => None,
                };
                if self.is_disposed() {
                    self.close(serial);
                    return Outcome::Stop;
                }
                match answer {
                    None => {
                        tracing::info!("교체 질문 중 옛 core 연결이 닫혔다. 다시 붙는다");
                        return Outcome::Retry;
                    }
                    Some(false) => {
                        // 미루면 붙지 않고 기다린다. 옛 core가 내려가면 이 연결이 닫히고 처음부터 다시 한다.
                        {
                            let mut st = self.lock();
                            self.set_phase(&mut st, Phase::WaitingReplace);
                        }
                        self.wait_closed(serial).await;
                        return Outcome::Retry;
                    }
                    Some(true) => {
                        let mut st = self.lock();
                        self.set_phase(&mut st, Phase::Connecting);
                    }
                }
            }
            match self
                .call(
                    serial,
                    "core.replace",
                    json!({ "expectedSessions": running }),
                )
                .await
            {
                Ok(_) => {
                    tracing::info!("옛 core {}를 내렸다", core_version.as_deref().unwrap_or(""));
                    self.wait_closed(serial).await;
                    return Outcome::Retry;
                }
                Err(e) if e.kind == "sessions-changed" => {
                    running = e
                        .data
                        .as_ref()
                        .and_then(|d| d.get("runningSessions"))
                        .and_then(Value::as_u64)
                        .unwrap_or(running);
                }
                Err(e) => {
                    self.close(serial);
                    // 다른 화면이 먼저 바꿔 내려가는 중(closing)·끊김·무응답은 다시 붙기로, 그 밖의 오류는 실패로 끝낸다.
                    if transient(&e) {
                        return Outcome::Retry;
                    }
                    let mut st = self.lock();
                    self.fail(&mut st, e.message);
                    return Outcome::Stop;
                }
            }
        }
    }
}

async fn write_loop(mut wr: OwnedWriteHalf, mut rx: mpsc::UnboundedReceiver<Vec<u8>>) {
    while let Some(line) = rx.recv().await {
        if wr.write_all(&line).await.is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoHost;

    impl LinkHost for NoHost {
        fn sock_path(&self) -> PathBuf {
            PathBuf::new()
        }
        fn version(&self) -> BoxFuture<Result<String, String>> {
            Box::pin(async { Err("없음".into()) })
        }
        fn install(&self) -> BoxFuture<Result<InstallOutcome, String>> {
            Box::pin(async { Err("없음".into()) })
        }
        fn spawn_serve(&self) -> ServeHandle {
            ServeHandle {
                exited: oneshot::channel().1,
            }
        }
    }

    // 잡는 결함: 시한 타이머보다 먼저 읽힌, 그러나 시한이 지난 뒤 처리되는 session.open 답을 답으로 넘겨, 화면이 시한 실패와
    // 늦은 snapshot을 둘 다 받는다(익스텐션 시험 '시한이 지난 뒤 처리되는 session.open 답은 타이머보다 먼저 와도 시한 실패').
    #[tokio::test]
    async fn a_reply_handled_after_its_deadline_is_a_timeout_even_before_the_timer_fires() {
        let link = Link::new(Box::new(NoHost), Timing::default(), Handle::current());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = Arc::clone(&seen);
        let (sock, _peer) = UnixStream::pair().unwrap();
        let mut st = link.lock();
        st.sink = Some(Arc::new(move |m| s.lock().unwrap().push(m)));
        st.phase = Phase::Ready;
        let serial = link.install_conn(&mut st, sock);
        let now = Instant::now();
        let params = json!({ "sessionId": "s1", "cols": 80, "rows": 24 });
        link.send_front(
            &mut st,
            0,
            7,
            "session.open".into(),
            params,
            now + Duration::from_millis(60),
        );
        let reply = br#"{"jsonrpc":"2.0","id":1,"result":{"snapshot":{"seq":5,"dataBase64":""},"cols":80,"rows":24,"running":true}}"#;
        link.handle_line(&mut st, serial, reply, now + Duration::from_millis(100));
        drop(st);

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["type"], "error");
        assert_eq!(seen[0]["reqId"], 7);
        assert_eq!(seen[0]["error"]["kind"], "timeout");
    }
}
