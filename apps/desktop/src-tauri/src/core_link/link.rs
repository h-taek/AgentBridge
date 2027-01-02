//! core 연결(spec/03 2.1~2.3·5·7.3절, 계획 3.2절). 앱 하나가 core 연결 하나다. 익스텐션 `coreClient.ts`의 흐름을 옮겼다.
//!   - 붙기: 소켓에 붙어 보고, 없으면 self-install → serve 띄우기 → 재시도 간격으로 한도까지 다시 붙기.
//!   - hello로 버전을 맞추고, 다르면 2.2절 교체 흐름(질문 → core.replace → 새 core)을 밟는다.
//!   - 끊기면 답을 못 받은 요청을 실패시키고 같은 길로 다시 붙는다. 다시 붙으면 마지막 워크스페이스 목록을 보낸다.
//!   - 화면의 요청은 준비(ready) 전이면 기다렸다가 보낸다. 시한(기본 30초, 느린 요청 120초)은 기다린 시간을 포함한다.
//!     기다리는 요청과 소켓에 다 쓰지 못한 줄에는 상한이 있다. 시한이 지나도록 쓰지 못한 줄은 쓰지 않는다.
//!   - 메인 웹뷰가 문서를 새로 불러올 때마다 문서 세대를 올린다. 화면의 명령은 자기 문서의 세대를 싣고 오고, 지난 세대의 것은 버린다.
//!     새 세대의 문서가 채널을 걸면 새로 붙고 앞 연결은 떠난다. core는 마지막 화면이 떠난 세션을 끝내므로, 앞 연결은 새 문서가 그
//!     세션들을 다시 연 뒤에(늦어도 `leave_limit` 뒤에) 닫는다. 새 문서가 다시 열지 않은 세션만 끝난다.
//!   - 시한으로 끝난 session.open·create가 core에서 늦게 성공하면, 그 세션에 붙은 화면이 없을 때 그 연결에서 뗀다.
//!
//! 화면에 가는 것(답·오류·이벤트·상태)은 모두 채널 하나로 간다. 소켓에서 읽은 줄은 잠금 안에서 줄 순서대로 채널에 넣으므로
//! `session.open` 답(snapshot)과 그 뒤 출력의 순서가 경계에서 바뀌지 않는다.

use std::collections::{HashMap, HashSet, VecDeque};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use ergane_platform::ipc::{self, Endpoint};
use ergane_shared::relay::BoxPipe;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::runtime::Handle;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use super::install::{InstallOutcome, ServeHandle};
use crate::error::{self, AppError, AppResult};

/// hello에 싣는 메시지 규약 번호(`packages/ui/src/protocol/methods.ts`의 `PROTOCOL`).
const PROTOCOL: u64 = 1;
/// 한 줄의 상한(개행 뺀 바이트, spec/03 5.1절). 받는 줄이 넘으면 그 연결을 닫고, 보내는 줄이 넘으면 그 요청만 실패시킨다.
pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
/// 하니스를 띄우거나(경로 조회·콜드 스타트) 실행하는(정제 60초 + 기록) 요청처럼 오래 걸리는 것. 긴 시한을 쓴다.
const SLOW_METHODS: [&str; 4] = [
    "session.create",
    "session.open",
    "context.refine",
    // 다른 화면이 저장하고 닫기를 기다리고(단계마다 20초), 세션을 하나씩 지운다.
    "workspace.delete",
];
/// 화면이 그리지 않은(ack 안 된) 세션 출력의 상한. 넘으면 그 세션 출력을 버리고 화면에 `resync`를 보낸다.
pub const UNDRAWN_LIMIT: usize = 4 * 1024 * 1024;
/// 붙기를 기다리는 요청의 상한(건수·바이트). 넘는 요청은 바로 `unavailable`이다.
const MAX_WAITERS: usize = 1024;
const MAX_WAITING_BYTES: usize = 64 * 1024 * 1024;
/// 소켓에 다 쓰지 못한 줄의 상한(core가 읽지 않을 때). 넘는 요청은 바로 `unavailable`이다.
const MAX_QUEUED_BYTES: usize = 64 * 1024 * 1024;
/// 보내고 답을 기다리는 화면 요청의 상한. 넘는 요청은 바로 `unavailable`이다.
const MAX_PENDING: usize = 1024;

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
    /// 다시 불러온 문서가 앞 문서의 세션을 다시 열 때까지 앞 연결을 두는 한도.
    pub leave_limit: Duration,
    /// 버전이 다른 core가 스스로 내려가기를 기다리는 한도. 지나면 업데이트를 안내하거나 교체를 묻는다.
    /// core의 유예(5초, spec/03 2.1절)보다 길어야 한다.
    pub handover_limit: Duration,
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
            leave_limit: Duration::from_secs(30),
            handover_limit: Duration::from_secs(7),
        }
    }
}

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// 실행 파일 다루기. 시험은 가짜로 바꿔 끼운다.
pub trait LinkHost: Send + Sync + 'static {
    /// core에 붙는다. 떠 있지 않으면 오류다.
    fn connect(&self) -> BoxFuture<std::io::Result<BoxPipe>>;
    /// 싣고 온 실행 파일의 버전(hello에 싣는다).
    fn version(&self) -> BoxFuture<Result<String, String>>;
    /// 데스크톱 앱 버전(hello `appVersion`, spec/03 5.2절).
    fn app_version(&self) -> String;
    /// 싣고 온 실행 파일을 정식 위치에 둔다. 개발 빌드는 설치하지 않고 `Unchanged`다.
    fn install(&self) -> BoxFuture<Result<InstallOutcome, String>>;
    fn spawn_serve(&self) -> ServeHandle;
    /// 다른 기기의 core면 이 앱의 `clientId`(spec/03 14.1절). 그 core를 설치하거나 띄우거나 바꾸지 않고, 붙을 때까지 다시 붙어 보기만 한다.
    fn remote(&self) -> Option<String> {
        None
    }
}

/// 이 기기의 통로에 붙는다.
pub fn connect(to: std::io::Result<Endpoint>) -> BoxFuture<std::io::Result<BoxPipe>> {
    Box::pin(async move { Ok(Box::new(ipc::connect(&to?).await?) as BoxPipe) })
}

/// 채널에 메시지 하나를 넣는다(계획 3.2절의 채널 메시지). 거짓이면 채널이 죽었다.
pub type Sink = Arc<dyn Fn(Value) -> bool + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// 화면이 아직 채널을 걸지 않았다.
    Idle,
    Connecting,
    ConfirmReplace,
    WaitingReplace,
    /// 옛 이름(AgentBridge)의 창이 남아 데이터를 옮기지 못했다. 없어질 때까지 다시 해 본다(spec/03 12.3절).
    OldWindows,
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
            Phase::OldWindows => "old-windows",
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

/// 답을 보낼 곳.
enum Target {
    /// 화면의 요청. 답은 채널의 `reply`·`error`로 간다.
    Front {
        page: u64,
        req_id: u64,
        session: Option<String>,
    },
    /// 백엔드 자신의 요청(hello·host.workspaces.set·core.replace·알림 단추 등).
    Internal(oneshot::Sender<AppResult<Value>>),
    /// 화면에는 시한 실패로 알린 session.open·create. core에서 끝날 때까지 쥐고, 늦게 성공하면 붙은 화면이 없을 때 뗀다.
    Late { session: Option<String> },
}

struct Pending {
    method: String,
    /// 없으면 시한 없이 답이나 끊김까지 기다린다(워크스페이스 목록 갱신 — 끝을 놓치면 순서가 뒤집힌다).
    deadline: Option<Instant>,
    timer: Option<AbortHandle>,
    to: Target,
}

/// 쓰기 대기열의 줄 하나. 시한이 지나도록 쓰지 못했으면 쓰지 않는다(화면에는 이미 시한 실패로 알렸다).
struct Line {
    bytes: Vec<u8>,
    deadline: Option<Instant>,
}

struct ConnSlot {
    serial: u64,
    writer: mpsc::UnboundedSender<Line>,
    /// 쓰기 대기열에 있거나 쓰는 중인 바이트.
    queued: Arc<AtomicUsize>,
    next_id: u64,
    pending: HashMap<u64, Pending>,
    closed: bool,
    /// 이 연결로 교체(`core.replace`)로 내려간다는 것을 알았다 — 다른 화면이 core를 바꾸고 새 core를 띄운다(spec/03 2.2절).
    /// `core.closing {reason: 'replace'}` 이벤트나 어느 요청이든 `reason: 'replace'`인 `closing` 오류 답으로 안다.
    replaced: bool,
    closed_tx: watch::Sender<bool>,
    tasks: [AbortHandle; 2],
    /// 쓰기 대기열에서 줄 하나가 빠질 때마다 알린다(대기열이 차서 못 보낸 목록 갱신이 기다린다).
    room: Arc<Notify>,
    /// 이 연결에서 화면이 붙은 세션(open·create 답을 받고 아직 detach하지 않음).
    attached: HashSet<String>,
    /// 늦게 성공한 open으로 core에 붙었지만, 같은 세션의 open이 가 있어 알리기를 미룬 세션과 그 붙기 번호.
    /// 그 open이 실패하면 화면에 알린다(`late`).
    stray: HashMap<String, u64>,
    /// 세션마다 이 연결에서 마지막으로 core에 붙은 open·create(늦은 성공 포함)의 붙기 번호.
    open_gens: HashMap<String, u64>,
}

/// 앞 문서가 쓰던 연결. 소켓만 열어 두고 받은 줄은 버린다. 버리면 소켓이 닫힌다.
struct Leaving {
    serial: u64,
    /// 새 문서가 아직 다시 열지 않은 세션.
    sessions: HashSet<String>,
    tasks: [AbortHandle; 2],
    /// 쓰기 작업이 끝나 소켓이 닫히지 않게 쥔다.
    _writer: mpsc::UnboundedSender<Line>,
}

impl Drop for Leaving {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// 준비 전에 들어와 기다리는 요청.
struct Waiter {
    id: u64,
    /// 이 연결로만 보낸다(알림 단추). 다른 연결에서는 버린다.
    conn: Option<u64>,
    bytes: usize,
    timer: AbortHandle,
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
    /// 화면이 이미 프로젝트로 아는 워크스페이스 id(화면이 준 것과 `latest`의 답이 준 것). `latest`와 함께 보낸다 — 다시
    /// 붙어 목록을 또 보낼 때 그사이 지운 프로젝트를 core가 다시 만들지 않는다.
    known: Vec<String>,
    /// `latest`의 세대. 목록이 들어올 때마다 1씩 는다.
    generation: u64,
    /// 지금 연결에서 답을 받은 세대.
    answered: u64,
    /// core에 가 있는 갱신의 연결. 그 답(또는 그 연결의 끝)까지 같은 연결로 다음 목록을 보내지 않는다.
    in_flight: Option<u64>,
    /// 쓰기 대기열이 차서 못 보낸 갱신이 자리가 나기를 기다린다.
    room_wait: bool,
    waiters: Vec<WorkspacesWaiter>,
    waiter_count: u64,
}

/// 목록을 보낸 명령. 그 세대 이상의 답이 오면 그 답으로 끝난다.
struct WorkspacesWaiter {
    id: u64,
    generation: u64,
    tx: oneshot::Sender<AppResult<Value>>,
}

/// 세션 하나에서 화면이 그리지 않은 출력.
#[derive(Default)]
struct Undrawn {
    /// 지금 붙기(그 세션의 마지막 open·create 답)의 번호. 다른 붙기의 ack는 적용하지 않는다.
    open_gen: u64,
    entries: VecDeque<(u64, usize)>,
    bytes: usize,
    /// 넘쳐서 `resync`를 보냈다. 그 세션의 `session.open` 답까지 출력을 버린다.
    dropping: bool,
}

struct State {
    phase: Phase,
    version: Option<String>,
    conn: Option<ConnSlot>,
    leaving: Vec<Leaving>,
    /// 연결마다 1씩 는다. 채널의 `epoch`.
    epoch: u64,
    loop_running: bool,
    /// 다른 화면이 교체 중이라 띄우지 않고 다시 붙어 보기만 하는 한도.
    passive_until: Option<Instant>,
    /// 버전이 다른 core를 처음 만난 때부터 `handover_limit` 뒤. 그 core가 없어지거나 붙으면 지운다.
    handover_until: Option<Instant>,
    /// 이 화면이 띄운 serve(기동 한도를 넘겨도 살아 있으면 다시 띄우지 않는다).
    serve: Option<u64>,
    serve_count: u64,
    serve_exited_at: Option<Instant>,
    /// 아직 프로세스를 띄우지 않았을 수 있는 serve 기동 작업. dispose가 취소한다.
    serve_cancel: Option<AbortHandle>,
    waiters: Vec<Waiter>,
    waiter_count: u64,
    waiting_bytes: usize,
    core_version: Option<String>,
    /// hello가 준 '폴더 없음' 워크스페이스 폴더(spec/02 2.9절).
    scratchpad_path: Option<String>,
    /// hello가 준 core의 운영체제. 화면에 그대로 넘긴다.
    platform: Option<Value>,
    running_sessions: Option<u64>,
    question: Option<(String, oneshot::Sender<bool>)>,
    question_count: u64,
    read_only: Option<String>,
    error: Option<AppError>,
    sink: Option<Sink>,
    /// 채널을 건 문서의 세대. 다른 세대가 채널을 걸면 다시 불러온 것이다.
    doc: Option<u64>,
    /// 문서 세대. 메인 웹뷰가 문서를 불러오기 시작할 때마다 1씩 는다. 지난 세대의 명령·답은 버린다.
    page: u64,
    workspaces: Workspaces,
    undrawn: HashMap<String, Undrawn>,
    open_count: u64,
    focused: bool,
    last_state: Option<Value>,
}

impl State {
    fn emit(&mut self, msg: Value) {
        if self.sink.as_ref().is_none_or(|sink| sink(msg)) {
            return;
        }
        // 채널이 죽었다. 등록을 풀고 그 채널의 대기 요청을 끝낸다. 화면의 다음 명령이 등록 없음으로 실패해 다시 건다.
        self.sink = None;
        self.last_state = None;
        self.drop_front_waiters(None);
    }

    /// 화면 요청의 대기를 지운다(`keep` 세대의 것은 둔다).
    fn drop_front_waiters(&mut self, keep: Option<u64>) {
        let mut i = 0;
        while i < self.waiters.len() {
            match &self.waiters[i].out {
                Outgoing::Front { page, .. } if Some(*page) != keep => drop(self.take_waiter(i)),
                _ => i += 1,
            }
        }
    }

    /// 화면 요청의 답·오류. 앞 문서의 요청은 부르는 쪽(`deliver`·`send_front`)이 거르고, 앞 문서의 대기 요청은 문서가 바뀔 때 지운다.
    fn emit_front(&mut self, req_id: u64, r: AppResult<Value>, open_gen: Option<u64>) {
        self.emit(match r {
            Ok(result) => {
                let mut m = json!({ "type": "reply", "reqId": req_id, "result": result });
                if let Some(g) = open_gen {
                    m["openGen"] = json!(g);
                }
                m
            }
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
        if matches!(self.phase, Phase::Ready)
            && let Some(p) = &self.scratchpad_path
        {
            msg["scratchpadPath"] = json!(p);
        }
        if matches!(self.phase, Phase::Ready)
            && let Some(p) = &self.platform
        {
            msg["platform"] = p.clone();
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

    /// 화면이 지금 연결에서 그 세션을 원한다: 붙어 있거나 그 세션의 open이 가 있다.
    fn wanted(&mut self, session: &str) -> bool {
        self.live_conn().is_some_and(|c| {
            c.attached.contains(session)
                || c.pending.values().any(|p| {
                    p.method == "session.open"
                        && matches!(&p.to, Target::Front { session: Some(s), .. } if s == session)
                })
        })
    }

    fn take_waiter(&mut self, i: usize) -> Waiter {
        let w = self.waiters.remove(i);
        w.timer.abort();
        self.waiting_bytes -= w.bytes;
        w
    }

    fn resolve_workspaces(&mut self, generation: u64, r: &AppResult<Value>) {
        let (done, rest) = std::mem::take(&mut self.workspaces.waiters)
            .into_iter()
            .partition(|w| w.generation <= generation);
        self.workspaces.waiters = rest;
        for w in done {
            let _ = w.tx.send(r.clone());
        }
    }

    fn fail_waiters(&mut self, e: AppError) {
        while !self.waiters.is_empty() {
            if let Outgoing::Front { req_id, .. } = self.take_waiter(0).out {
                self.emit_front(req_id, Err(e.clone()), None);
            }
        }
        for w in std::mem::take(&mut self.workspaces.waiters) {
            let _ = w.tx.send(Err(e.clone()));
        }
    }
}

/// 지난 문서 세대의 명령. 화면은 세대를 다시 받아 한 번 다시 건다(`data.reason: 'generation'`).
fn stale_generation() -> AppError {
    unavailable("지난 문서 세대다").with_data(json!({ "reason": "generation" }))
}

fn disconnected() -> AppError {
    AppError::new(error::DISCONNECTED, "core 연결이 끊겼다").with_text("kind.disconnected", [])
}

fn unavailable(message: impl Into<String>) -> AppError {
    AppError::new(error::UNAVAILABLE, message)
}

fn timed_out(method: &str) -> AppError {
    AppError::new(
        error::TIMEOUT,
        format!("{method}: core가 시한 안에 답하지 않았다"),
    )
    .with_text("core.unresponsive", [])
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
    let mut e = AppError::new(kind, message);
    e.text = data
        .as_ref()
        .and_then(|d| serde_json::from_value(d.get("text")?.clone()).ok());
    match data {
        Some(d) => e.with_data(d),
        None => e,
    }
}

/// base64 글자 수에서 디코딩한 바이트 수(끝 패딩 제외).
fn decoded_len(b64: &str) -> usize {
    let pad = b64.bytes().rev().take(2).filter(|b| *b == b'=').count();
    (b64.len() / 4 * 3).saturating_sub(pad)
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
                leaving: Vec::new(),
                epoch: 0,
                loop_running: false,
                passive_until: None,
                handover_until: None,
                serve: None,
                serve_count: 0,
                serve_exited_at: None,
                serve_cancel: None,
                waiters: Vec::new(),
                waiter_count: 0,
                waiting_bytes: 0,
                core_version: None,
                scratchpad_path: None,
                platform: None,
                running_sessions: None,
                question: None,
                question_count: 0,
                read_only: None,
                error: None,
                sink: None,
                doc: None,
                page: 0,
                workspaces: Workspaces::default(),
                undrawn: HashMap::new(),
                open_count: 0,
                focused: false,
                last_state: None,
            }),
            host,
            timing,
            rt,
            disposed: watch::channel(false).0,
        })
    }

    /// 시험용: 이 세션을 아직 추적하는가(붙음·붙기 번호·늦은 붙기·그리지 않은 출력).
    #[cfg(test)]
    pub(super) fn tracks_session(&self, session: &str) -> bool {
        let mut st = self.lock();
        st.undrawn.contains_key(session)
            || st.live_conn().is_some_and(|c| {
                c.attached.contains(session)
                    || c.open_gens.contains_key(session)
                    || c.stray.contains_key(session)
            })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_disposed(&self) -> bool {
        *self.disposed.borrow()
    }

    fn limit(&self, method: &str) -> Duration {
        if SLOW_METHODS.contains(&method) {
            self.timing.slow_request_timeout
        } else {
            self.timing.request_timeout
        }
    }

    // ─── 화면 쪽 명령 ───

    /// 메인 웹뷰가 문서를 불러오기 시작했다(탐색·다시 불러오기). 새 문서 세대를 돌려준다.
    pub fn page_loading(&self) -> u64 {
        let mut st = self.lock();
        st.page += 1;
        st.page
    }

    /// 지금 문서 세대. 문서는 로드된 뒤 이것을 받아 모든 명령에 싣는다.
    pub fn generation(&self) -> u64 {
        self.lock().page
    }

    /// 문서 세대 `generation`의 문서가 채널을 건다. 지금 상태를 곧바로 보낸다(못 보내면 등록 오류). 처음 걸 때 붙기를 시작한다
    /// (그 전에 온 알림을 잃지 않게). 같은 세대가 다시 걸면(등록 재시도) 채널만 바꾼다. 새 세대가 걸면(다시 불러오기) 새로 붙고
    /// 앞 연결은 떠난다(`leave_conn`) — core는 새 문서가 다시 열지 않은 세션을 화면이 떠난 것으로 보고 끝낸다(spec/03 7.4절).
    pub fn subscribe(self: &Arc<Self>, generation: u64, sink: Sink) -> AppResult<()> {
        let mut st = self.lock();
        if generation != st.page {
            return Err(stale_generation());
        }
        let reload = st.doc.is_some_and(|d| d != generation);
        st.doc = Some(generation);
        st.sink = Some(sink);
        if reload {
            st.drop_front_waiters(Some(generation));
            self.leave_conn(&mut st);
            // 닫은 연결로 보내지 않게 같은 잠금 안에서 준비 상태를 내린다. 그 사이 새 문서의 요청은 다음 연결을 기다린다.
            if st.phase == Phase::Ready {
                st.phase = Phase::Connecting;
            }
        }
        st.last_state = None;
        st.publish();
        if st.sink.is_none() {
            return Err(unavailable("채널에 상태를 보내지 못했다"));
        }
        if st.phase == Phase::Idle
            || (reload && matches!(st.phase, Phase::Failed | Phase::UpdateNeeded))
        {
            self.kick(&mut st);
        }
        Ok(())
    }

    /// 그 세대의 문서가 건 채널이 살아 있다.
    fn registered(st: &State, generation: u64) -> AppResult<()> {
        if generation != st.page {
            return Err(stale_generation());
        }
        if st.doc == Some(generation) && st.sink.is_some() {
            Ok(())
        } else {
            Err(unavailable("이 문서의 채널이 걸려 있지 않다"))
        }
    }

    /// 요청 하나. 답·오류는 채널로 간다. 준비 전이면 시한 안에서 기다렸다가 보낸다.
    /// 그 문서의 채널이 걸려 있지 않으면(지난 문서, 채널이 죽음) 받지 않고 오류다 — 화면은 채널을 다시 건다.
    pub fn request(
        self: &Arc<Self>,
        generation: u64,
        req_id: u64,
        method: String,
        params: Value,
    ) -> AppResult<()> {
        let mut st = self.lock();
        Self::registered(&st, generation)?;
        let page = generation;
        let deadline = Instant::now() + self.limit(&method);
        match st.phase {
            Phase::Disposed => st.emit_front(req_id, Err(disconnected()), None),
            Phase::UpdateNeeded => st.emit_front(
                req_id,
                Err(unavailable("화면을 업데이트해야 core에 붙는다")),
                None,
            ),
            Phase::Ready => self.send_front(&mut st, page, req_id, method, params, deadline),
            phase => {
                let bytes = method.len() + params.to_string().len();
                let out = Outgoing::Front {
                    page,
                    req_id,
                    method,
                    params,
                    deadline,
                };
                if let Err(e) = self.wait(&mut st, None, out, deadline, bytes) {
                    st.emit_front(req_id, Err(e), None);
                    return Ok(());
                }
                if phase == Phase::Failed {
                    self.kick(&mut st);
                }
            }
        }
        Ok(())
    }

    /// 교체 질문의 답. 지난 질문·지난 문서 세대의 답은 버린다.
    pub fn answer(&self, generation: u64, question_id: &str, accept: bool) {
        let mut st = self.lock();
        if generation == st.page
            && st.question.as_ref().is_some_and(|(q, _)| q == question_id)
            && let Some((_, tx)) = st.question.take()
        {
            let _ = tx.send(accept);
        }
    }

    /// 열린 워크스페이스 목록. 이 목록(또는 그 뒤에 들어온 목록)의 `host.workspaces.set` 답으로 끝난다.
    /// 붙지 않았으면 붙을 때 보내고, 시한(기본 시한) 안에 답이 없으면 `timeout`이다. 지난 문서 세대의 목록은 받지 않는다.
    /// 기다리는 쪽(명령)이 취소되면 그 기다림을 바로 지운다.
    pub fn set_workspaces(
        self: &Arc<Self>,
        generation: u64,
        paths: Vec<String>,
        known: Vec<String>,
    ) -> impl Future<Output = AppResult<Value>> + Send + 'static + use<> {
        let (tx, rx) = oneshot::channel();
        let mut id = 0;
        {
            let mut st = self.lock();
            match st.phase {
                _ if generation != st.page => {
                    let _ = tx.send(Err(stale_generation()));
                }
                Phase::Disposed => {
                    let _ = tx.send(Err(disconnected()));
                }
                phase => {
                    let ws = &mut st.workspaces;
                    ws.latest = paths;
                    ws.known = known;
                    ws.generation += 1;
                    // 지금은 보낼 수 없다. 목록은 두었다가 core가 바뀌어 붙으면 보낸다.
                    if phase == Phase::UpdateNeeded {
                        let _ = tx.send(Err(unavailable("화면을 업데이트해야 core에 붙는다")));
                    } else {
                        ws.waiter_count += 1;
                        id = ws.waiter_count;
                        let generation = ws.generation;
                        ws.waiters.push(WorkspacesWaiter { id, generation, tx });
                    }
                    if phase == Phase::Failed {
                        self.kick(&mut st);
                    }
                    self.pump_workspaces(&mut st);
                }
            }
        }
        struct Forget(Arc<Link>, u64);
        impl Drop for Forget {
            fn drop(&mut self) {
                self.0.lock().workspaces.waiters.retain(|w| w.id != self.1);
            }
        }
        let (forget, limit) = (Forget(Arc::clone(self), id), self.timing.request_timeout);
        async move {
            let _forget = forget;
            match tokio::time::timeout(limit, rx).await {
                Ok(Ok(r)) => r,
                Ok(Err(_)) => Err(disconnected()),
                Err(_) => Err(timed_out("host.workspaces.set")),
            }
        }
    }

    /// 화면이 그 세션 출력을 `seq`까지 그렸다. `open_gen`은 그 화면이 붙은 open·create 답의 번호다. 지난 문서 세대의 것은 버린다.
    pub fn ack(&self, generation: u64, session_id: &str, seq: u64, open_gen: u64) {
        let mut st = self.lock();
        if generation != st.page {
            return;
        }
        if let Some(u) = st.undrawn.get_mut(session_id)
            && u.open_gen == open_gen
        {
            while let Some((_, n)) = u.entries.front().copied().filter(|(s, _)| *s <= seq) {
                u.entries.pop_front();
                u.bytes -= n;
            }
        }
    }

    /// 알림 단추. 알림을 낸 연결(`epoch`)에만 보낸다. 그 연결이 끝났거나 준비 전에 끝나면 버린다. 지난 문서 세대의 것도 버린다.
    pub fn notice_action(
        self: &Arc<Self>,
        generation: u64,
        epoch: u64,
        notice_id: String,
        action_id: String,
    ) {
        let mut st = self.lock();
        if generation != st.page
            || st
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
            let _ = self.wait(&mut st, Some(epoch), out, deadline, 0);
        }
    }

    /// 창 초점. 초점을 얻으면 `host.focus`를 보낸다(보드에서 연 세션을 어느 화면에 보낼지 core가 고르는 근거).
    pub fn is_focused(&self) -> bool {
        self.lock().focused
    }

    pub fn set_focused(self: &Arc<Self>, focused: bool) {
        let mut st = self.lock();
        st.focused = focused;
        if focused && st.phase == Phase::Ready {
            self.fire(&mut st, "host.focus", json!({}));
        }
    }

    /// 연결·재시도를 모두 닫는다. 그 뒤로는 serve를 띄우지 않는다(아직 띄우지 않은 기동은 취소한다).
    pub fn dispose(self: &Arc<Self>) {
        // 구독자가 없어도 값이 남게 바꿔 넣는다(뒤에 구독하는 기다림이 종료를 본다).
        self.disposed.send_replace(true);
        let mut st = self.lock();
        st.phase = Phase::Disposed;
        st.question = None;
        if let Some(cancel) = st.serve_cancel.take() {
            cancel.abort();
        }
        if let Some(serial) = st.conn.as_ref().map(|c| c.serial) {
            self.close_conn(&mut st, serial);
        }
        st.leaving.clear();
        st.fail_waiters(disconnected());
    }

    // ─── 보내기 ───

    /// 준비를 기다린다. 대기열이 넘치면 `unavailable`이다.
    fn wait(
        self: &Arc<Self>,
        st: &mut State,
        conn: Option<u64>,
        out: Outgoing,
        deadline: Instant,
        bytes: usize,
    ) -> AppResult<()> {
        if st.waiters.len() >= MAX_WAITERS || st.waiting_bytes + bytes > MAX_WAITING_BYTES {
            return Err(unavailable("core에 붙기를 기다리는 요청이 너무 많다"));
        }
        st.waiter_count += 1;
        let id = st.waiter_count;
        let me = Arc::clone(self);
        let timer = self.rt.spawn(async move {
            tokio::time::sleep_until(deadline).await;
            let mut st = me.lock();
            let Some(i) = st.waiters.iter().position(|w| w.id == id) else {
                return;
            };
            if let Outgoing::Front { req_id, method, .. } = st.take_waiter(i).out {
                let e = AppError::new(
                    error::TIMEOUT,
                    format!(
                        "{method}: core가 {}초 안에 답하지 않았다",
                        me.limit(&method).as_secs_f32()
                    ),
                )
                .with_text("core.unresponsive", []);
                st.emit_front(req_id, Err(e), None);
            }
        });
        st.waiting_bytes += bytes;
        st.waiters.push(Waiter {
            id,
            conn,
            bytes,
            timer: timer.abort_handle(),
            out,
        });
        Ok(())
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
                let _ = self.send_internal(st, method, params, Some(deadline));
            }
        }
    }

    /// 지금 연결에 줄 하나를 쓰고 기다림 목록에 넣는다.
    fn write(
        self: &Arc<Self>,
        st: &mut State,
        method: &str,
        params: &Value,
        deadline: Option<Instant>,
        to: Target,
    ) -> AppResult<()> {
        let conn = st.live_conn().ok_or_else(disconnected)?;
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(timed_out(method));
        }
        if matches!(to, Target::Front { .. }) && conn.pending.len() >= MAX_PENDING {
            return Err(unavailable("core가 답하지 않은 요청이 너무 많다"));
        }
        let id = conn.next_id;
        let mut bytes = serde_json::to_vec(
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        )?;
        // core는 상한을 넘는 줄을 받으면 연결을 닫는다(spec/03 5.1절). 이 앱의 모든 세션이 떨어지지 않게 그 요청만 실패시킨다.
        if bytes.len() > MAX_LINE_BYTES {
            return Err(
                AppError::invalid(format!("{method}: 요청이 너무 크다(한 줄 16MiB 상한)"))
                    .with_text("core.too-large", []),
            );
        }
        bytes.push(b'\n');
        if conn.queued.load(Ordering::SeqCst) + bytes.len() > MAX_QUEUED_BYTES {
            return Err(unavailable("core가 줄을 읽지 않아 보낼 줄이 밀려 있다"));
        }
        conn.next_id += 1;
        conn.queued.fetch_add(bytes.len(), Ordering::SeqCst);
        let serial = conn.serial;
        let timer = deadline.map(|deadline| {
            let me = Arc::clone(self);
            self.rt
                .spawn(async move {
                    tokio::time::sleep_until(deadline).await;
                    let mut st = me.lock();
                    let Some(p) = st
                        .conn
                        .as_mut()
                        .filter(|c| c.serial == serial)
                        .and_then(|c| c.pending.remove(&id))
                    else {
                        return;
                    };
                    me.expire(&mut st, serial, id, p, None);
                })
                .abort_handle()
        });
        let pending = Pending {
            method: method.to_owned(),
            deadline,
            timer,
            to,
        };
        let conn = st.live_conn().ok_or_else(disconnected)?;
        conn.pending.insert(id, pending);
        let _ = conn.writer.send(Line { bytes, deadline });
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
            if let Some(c) = st.live_conn() {
                c.attached.remove(s);
                c.stray.remove(s);
                c.open_gens.remove(s);
            }
        }
        let to = Target::Front {
            page,
            req_id,
            session,
        };
        if let Err(e) = self.write(st, &method, &params, Some(deadline), to) {
            st.emit_front(req_id, Err(e), None);
        }
    }

    fn send_internal(
        self: &Arc<Self>,
        st: &mut State,
        method: &'static str,
        params: Value,
        deadline: Option<Instant>,
    ) -> AppResult<oneshot::Receiver<AppResult<Value>>> {
        let (tx, rx) = oneshot::channel();
        self.write(st, method, &params, deadline, Target::Internal(tx))?;
        Ok(rx)
    }

    /// 답을 기다리지 않는 요청.
    fn fire(self: &Arc<Self>, st: &mut State, method: &'static str, params: Value) {
        let deadline = Instant::now() + self.timing.request_timeout;
        let _ = self.send_internal(st, method, params, Some(deadline));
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
            self.send_internal(&mut st, method, params, Some(deadline))?
        };
        rx.await.unwrap_or_else(|_| Err(disconnected()))
    }

    fn deliver(self: &Arc<Self>, st: &mut State, p: Pending, r: AppResult<Value>) {
        if let Some(timer) = &p.timer {
            timer.abort();
        }
        match p.to {
            Target::Internal(tx) => {
                let _ = tx.send(r);
            }
            Target::Late { session } => self.late(st, session, r),
            Target::Front {
                page,
                req_id,
                session,
            } => {
                // 앞 문서의 늦은 답은 새 상태(그리지 않은 출력 등)를 바꾸지 않는다.
                if page != st.page {
                    return;
                }
                let mut open_gen = None;
                if let Ok(result) = &r {
                    // snapshot을 받았다. 그 앞 출력은 snapshot에 들어 있으므로 그리지 않은 출력을 새로 센다.
                    let opened = match p.method.as_str() {
                        "session.open" => session,
                        "session.create" => result
                            .get("sessionId")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        _ => None,
                    };
                    if let Some(s) = opened {
                        st.open_count += 1;
                        open_gen = Some(st.open_count);
                        let open_gen = st.open_count;
                        if let Some(c) = st.live_conn() {
                            c.attached.insert(s.clone());
                            c.stray.remove(&s);
                            c.open_gens.insert(s.clone(), open_gen);
                        }
                        st.leaving.retain_mut(|l| {
                            l.sessions.remove(&s);
                            !l.sessions.is_empty()
                        });
                        st.undrawn.insert(
                            s,
                            Undrawn {
                                open_gen: st.open_count,
                                ..Undrawn::default()
                            },
                        );
                    }
                } else if p.method == "session.open"
                    && let Some(s) = &session
                {
                    self.settle(st, s);
                }
                st.emit_front(req_id, r, open_gen);
            }
        }
    }

    /// 시한이 지난 요청을 화면에 시한 실패로 알린다. session.open·create는 core에서 끝날 때까지 쥔다 — 이미 답(`reply`)을
    /// 받았으면 그 답으로, 아직이면 그 연결의 기다림 목록에 남겨 늦은 답으로 정리한다.
    fn expire(
        self: &Arc<Self>,
        st: &mut State,
        serial: u64,
        id: u64,
        p: Pending,
        reply: Option<AppResult<Value>>,
    ) {
        let session = match &p.to {
            Target::Front { session, .. }
                if matches!(p.method.as_str(), "session.open" | "session.create") =>
            {
                Some(session.clone())
            }
            _ => None,
        };
        let method = p.method.clone();
        self.deliver(st, p, Err(timed_out(&method)));
        let Some(session) = session else {
            return;
        };
        match reply {
            Some(r) => self.late(st, session, r),
            None => {
                if let Some(c) = st.conn.as_mut().filter(|c| c.serial == serial && !c.closed) {
                    let to = Target::Late { session };
                    let (deadline, timer) = (None, None);
                    c.pending.insert(
                        id,
                        Pending {
                            method,
                            deadline,
                            timer,
                            to,
                        },
                    );
                }
            }
        }
    }

    /// 시한으로 끝난 open·create의 늦은 답. 성공했으면 그 붙기에 번호를 주고, 화면이 그 세션을 원하지 않으면 화면에 알린다
    /// (`late`). 화면은 그 세션의 차례에서 붙은 화면이 없으면 `detach_late`로 떼 달라고 한다. 같은 세션의 open이 가 있으면
    /// 그 결과를 기다린다(그 open이 실패하면 `settle`이 알린다).
    fn late(self: &Arc<Self>, st: &mut State, session: Option<String>, r: AppResult<Value>) {
        let Ok(result) = r else {
            return;
        };
        let Some(s) = session.or_else(|| {
            result
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_owned)
        }) else {
            return;
        };
        let wanted = st.wanted(&s);
        st.open_count += 1;
        let open_gen = st.open_count;
        let Some(c) = st.live_conn() else {
            return;
        };
        if c.attached.contains(&s) {
            return;
        }
        c.open_gens.insert(s.clone(), open_gen);
        if wanted {
            c.stray.insert(s, open_gen);
        } else {
            let epoch = c.serial;
            st.emit(json!({ "type": "late", "epoch": epoch, "sessionId": s, "openGen": open_gen }));
        }
    }

    /// 그 세션의 open이 실패로 끝났다. 늦게 붙은 채 알리기를 미뤘고 이제 원하는 화면이 없으면 화면에 알린다.
    fn settle(&self, st: &mut State, session: &str) {
        if st.wanted(session) {
            return;
        }
        let Some(c) = st.live_conn() else {
            return;
        };
        let epoch = c.serial;
        if let Some(open_gen) = c.stray.remove(session) {
            st.emit(json!({ "type": "late", "epoch": epoch, "sessionId": session, "openGen": open_gen }));
        }
    }

    /// 화면이 늦게 성공한 붙기(`late`)를 떼 달라고 한다. 그 연결(`epoch`)이 지금 연결이고, 그 세션의 마지막 붙기가 그 붙기
    /// (`open_gen`)이며, 화면이 붙어 있지 않을 때만 뗀다 — 그 사이 새 탭이 연 붙기를 떼지 않게. core가 뗀 뒤에 끝난다.
    pub fn detach_late(
        self: &Arc<Self>,
        generation: u64,
        epoch: u64,
        session_id: String,
        open_gen: u64,
    ) -> impl Future<Output = AppResult<()>> + Send + 'static + use<> {
        let rx = {
            let mut st = self.lock();
            let current = generation == st.page
                && st.live_conn().is_some_and(|c| {
                    c.serial == epoch
                        && c.open_gens.get(&session_id) == Some(&open_gen)
                        && !c.attached.contains(&session_id)
                });
            if current {
                if let Some(c) = st.live_conn() {
                    c.open_gens.remove(&session_id);
                    c.stray.remove(&session_id);
                }
                st.undrawn.remove(&session_id);
                let deadline = Instant::now() + self.timing.request_timeout;
                let params = json!({ "sessionId": session_id });
                self.send_internal(&mut st, "session.detach", params, Some(deadline))
                    .ok()
            } else {
                None
            }
        };
        async move {
            match rx {
                Some(rx) => rx.await.unwrap_or_else(|_| Err(disconnected())).map(drop),
                None => Ok(()),
            }
        }
    }

    // ─── 워크스페이스 목록 ───

    fn pump_workspaces(self: &Arc<Self>, st: &mut State) {
        if st.phase != Phase::Ready {
            return;
        }
        let Some(serial) = st.live_conn().map(|c| c.serial) else {
            return;
        };
        let ws = &st.workspaces;
        if ws.in_flight == Some(serial) || ws.generation <= ws.answered {
            return;
        }
        let generation = ws.generation;
        let params = json!({ "workspaces": ws.latest, "known": ws.known });
        // 시한 없이 답(또는 연결의 끝)까지 쫓는다. 시한으로 끝을 놓치고 다음 목록을 보내면 core에서 순서가 뒤집힐 수 있다.
        let rx = match self.send_internal(st, "host.workspaces.set", params, None) {
            Ok(rx) => rx,
            Err(e) if e.kind == error::UNAVAILABLE => return self.wait_for_room(st),
            Err(e) => {
                // 보낼 수 없는 목록(한 줄 상한 초과). 이 목록을 기다리는 명령에 바로 알리고 다시 보내지 않는다.
                st.workspaces.answered = generation;
                st.resolve_workspaces(generation, &Err(e));
                return;
            }
        };
        // 갱신은 소켓을 닫지 않는다. 다시 붙으면 core는 이 화면이 떠난 것으로 보고 이 화면만 보던 셸을 끝낸다.
        // 답을 기다리는 동안 들어온 목록은 마지막 것만 이 답 뒤에 보낸다.
        st.workspaces.in_flight = Some(serial);
        let me = Arc::clone(self);
        self.rt.spawn(async move {
            let r = rx.await.unwrap_or_else(|_| Err(disconnected()));
            let mut st = me.lock();
            if st.workspaces.in_flight == Some(serial) {
                st.workspaces.in_flight = None;
            }
            // 끊긴 연결의 답은 버린다. 다시 붙으면 handshake가 마지막 목록을 보낸다.
            let current = st
                .conn
                .as_ref()
                .is_some_and(|c| c.serial == serial && !c.closed);
            if current && !matches!(&r, Err(e) if transient(e)) {
                me.workspaces_answered(&mut st, serial, generation, r);
            }
            me.pump_workspaces(&mut st);
        });
    }

    /// 쓰기 대기열이 차서 목록 갱신을 못 보냈다. 줄이 빠지면(또는 그 연결이 끝나면) 마지막 목록을 다시 보내 본다.
    fn wait_for_room(self: &Arc<Self>, st: &mut State) {
        if st.workspaces.room_wait {
            return;
        }
        let Some((room, mut closed)) = st
            .live_conn()
            .map(|c| (Arc::clone(&c.room), c.closed_tx.subscribe()))
        else {
            return;
        };
        st.workspaces.room_wait = true;
        let me = Arc::clone(self);
        self.rt.spawn(async move {
            tokio::select! {
                _ = room.notified() => {}
                _ = closed.wait_for(|c| *c) => {}
            }
            let mut st = me.lock();
            st.workspaces.room_wait = false;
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
            let answered = result["workspaces"].as_array().into_iter().flatten();
            for id in answered.filter_map(|w| w["workspaceId"].as_str()) {
                if !st.workspaces.known.iter().any(|k| k == id) {
                    st.workspaces.known.push(id.to_owned());
                }
            }
            st.emit(json!({ "type": "workspaces", "epoch": serial, "result": result }));
        }
        st.resolve_workspaces(generation, &r);
    }

    // ─── 연결 하나: 줄 단위 JSON-RPC ───

    /// 소켓을 지금 연결로 둔다. 그 사이 dispose됐으면 두지 않는다.
    fn install_conn(self: &Arc<Self>, st: &mut State, stream: BoxPipe) -> Option<u64> {
        if st.phase == Phase::Disposed {
            return None;
        }
        st.epoch += 1;
        let serial = st.epoch;
        st.read_only = None;
        st.undrawn.clear();
        let (rd, wr) = tokio::io::split(stream);
        let (writer, rx) = mpsc::unbounded_channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let room = Arc::new(Notify::new());
        let write_task = self
            .rt
            .spawn(write_loop(wr, rx, Arc::clone(&queued), Arc::clone(&room)))
            .abort_handle();
        let read_task = self
            .rt
            .spawn(Arc::clone(self).read_loop(serial, rd))
            .abort_handle();
        st.conn = Some(ConnSlot {
            serial,
            writer,
            queued,
            next_id: 1,
            pending: HashMap::new(),
            closed: false,
            replaced: false,
            closed_tx: watch::channel(false).0,
            tasks: [write_task, read_task],
            room,
            attached: HashSet::new(),
            stray: HashMap::new(),
            open_gens: HashMap::new(),
        });
        Some(serial)
    }

    /// 앞 문서의 연결을 더 쓰지 않는다. 붙은 세션이 있으면 소켓은 새 문서가 그 세션들을 다시 열 때까지 둔다 — 먼저 닫으면 core가
    /// 마지막 화면이 떠난 것으로 보고 도는 하니스와 셸을 끝낸다.
    fn leave_conn(self: &Arc<Self>, st: &mut State) {
        let Some(conn) = st.live_conn() else {
            return;
        };
        let serial = conn.serial;
        let sessions: HashSet<String> = conn.open_gens.keys().cloned().collect();
        if sessions.is_empty() {
            return self.close_conn(st, serial);
        }
        let leaving = Leaving {
            serial,
            sessions,
            tasks: conn.tasks.clone(),
            _writer: conn.writer.clone(),
        };
        st.leaving.push(leaving);
        self.retire_conn(st, serial);
        let me = Arc::clone(self);
        self.rt.spawn(async move {
            tokio::time::sleep(me.timing.leave_limit).await;
            me.lock().leaving.retain(|l| l.serial != serial);
        });
    }

    /// 그 연결을 닫고 답을 못 받은 요청을 끊김으로 실패시킨다. 이미 닫혔으면 아무것도 하지 않는다.
    fn close_conn(self: &Arc<Self>, st: &mut State, serial: u64) {
        let Some(conn) = st.conn.as_ref().filter(|c| c.serial == serial && !c.closed) else {
            return;
        };
        for t in &conn.tasks {
            t.abort();
        }
        self.retire_conn(st, serial);
    }

    /// 그 연결을 닫힌 것으로 치고 답을 못 받은 요청을 끊김으로 실패시킨다. 소켓은 건드리지 않는다.
    fn retire_conn(self: &Arc<Self>, st: &mut State, serial: u64) {
        let Some(conn) = st.conn.as_mut().filter(|c| c.serial == serial && !c.closed) else {
            return;
        };
        conn.closed = true;
        let pending: Vec<Pending> = conn.pending.drain().map(|(_, p)| p).collect();
        // 구독자가 없어도 값이 남게 바꿔 넣는다(닫힌 뒤 기다리기 시작한 쪽도 닫힘을 본다).
        conn.closed_tx.send_replace(true);
        for p in pending {
            self.deliver(st, p, Err(disconnected()));
        }
    }

    fn close(self: &Arc<Self>, serial: u64) {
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

    async fn read_loop(self: Arc<Self>, serial: u64, mut rd: ReadHalf<BoxPipe>) {
        // 아직 개행이 오지 않은 앞 조각.
        let mut partial: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        'read: loop {
            let n = match rd.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let data = &chunk[..n];
            // 이 연결을 더 쓰지 않는다. 떠나는 중이면(`Leaving`) 참이다.
            let leaving = 'lines: {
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
                        break 'lines st.leaving.iter().any(|l| l.serial == serial);
                    }
                }
                partial.extend_from_slice(&data[start..]);
                if partial.len() > MAX_LINE_BYTES {
                    break 'read;
                }
                continue 'read;
            };
            // 떠나는 연결은 core의 보낼 줄이 막히지 않게 읽어 버린다. `Leaving`이 버려지면 이 작업도 끝난다.
            while leaving && matches!(rd.read(&mut chunk).await, Ok(n) if n > 0) {}
            return;
        }
        self.close(serial);
    }

    // 한 줄씩 잠금 안에서 처리한다 — 답이 그 뒤 줄의 이벤트보다 먼저 채널에 들어간다.
    fn handle_line(self: &Arc<Self>, st: &mut State, serial: u64, line: &[u8], now: Instant) {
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
            // 시한 타이머보다 답이 먼저 처리되는 경우: 시한이 지났으면 시한 실패로 알리고 답은 늦은 답으로 정리한다.
            if p.deadline.is_some_and(|d| now >= d) {
                self.expire(st, serial, id, p, Some(r));
                return;
            }
            self.deliver(st, p, r);
            return;
        }
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            return;
        };
        let params = msg.get("params");
        let param = |key: &str| params.and_then(|p| p.get(key));
        match method {
            "core.closing" => {
                if param("reason") == Some(&json!("replace")) {
                    conn.replaced = true;
                }
                // core가 내려간다. 소켓이 닫히기 전 지금 끊김을 알리고, 그 사이 요청은 다음 연결을 기다린다.
                if st.phase == Phase::Ready {
                    self.set_phase(st, Phase::Connecting);
                }
            }
            "session.removed" => {
                // 지워진 세션은 화면이 core에 떼지 않고 놓는다(release). 이 연결의 추적도 지운다.
                if let Some(sid) = param("sessionId").and_then(Value::as_str) {
                    conn.attached.remove(sid);
                    conn.stray.remove(sid);
                    conn.open_gens.remove(sid);
                    st.undrawn.remove(sid);
                }
            }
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
                // 그리지 않은 출력은 지금 붙어 있는 세션의 것만 센다(지워진·뗀 세션의 늦은 출력이 추적을 되살리지 않게).
                if conn.attached.contains(sid) {
                    let bytes = param("dataBase64")
                        .and_then(Value::as_str)
                        .map_or(0, decoded_len);
                    let u = st.undrawn.entry(sid.to_owned()).or_default();
                    if u.dropping {
                        return;
                    }
                    u.entries.push_back((seq, bytes));
                    u.bytes += bytes;
                    if u.bytes > UNDRAWN_LIMIT {
                        u.entries.clear();
                        u.bytes = 0;
                        u.dropping = true;
                        st.emit(json!({ "type": "resync", "sessionId": sid }));
                        return;
                    }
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

    fn fail(&self, st: &mut State, e: AppError) {
        if st.phase == Phase::Disposed {
            return;
        }
        tracing::warn!("core 연결 실패: {}", e.message);
        st.error = Some(e.clone());
        self.set_phase(st, Phase::Failed);
        st.fail_waiters(AppError {
            kind: error::UNAVAILABLE.into(),
            ..e
        });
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

    async fn open(&self) -> Option<BoxPipe> {
        if self.is_disposed() {
            return None;
        }
        let s = self.host.connect().await.ok()?;
        (!self.is_disposed()).then_some(s)
    }

    async fn run(self: &Arc<Self>) {
        if self.lock().version.is_none() {
            match self.host.version().await {
                Ok(v) => self.lock().version = Some(v),
                Err(e) => {
                    let mut st = self.lock();
                    self.fail(
                        &mut st,
                        unavailable(format!("싣고 온 실행 파일을 읽지 못했다: {e}"))
                            .with_text("core.start-failed", []),
                    );
                    return;
                }
            }
        }
        while !self.is_disposed() {
            {
                let mut st = self.lock();
                // 옛 창을 기다리는 동안에는 다시 해 볼 때마다 상태를 바꾸지 않는다.
                if st.phase != Phase::OldWindows {
                    self.set_phase(&mut st, Phase::Connecting);
                }
            }
            let mut stream = self.open().await;
            if self.is_disposed() {
                return;
            }
            if stream.is_none() {
                self.lock().handover_until = None;
            }
            if stream.is_none() && self.host.remote().is_some() {
                self.sleep(self.timing.retry).await;
                continue;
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
            let Some(serial) = ({
                let mut st = self.lock();
                self.install_conn(&mut st, stream)
            }) else {
                return;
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
    async fn bring_up(self: &Arc<Self>) -> Result<BoxPipe, Outcome> {
        let outcome = self.host.install().await;
        if self.is_disposed() {
            return Err(Outcome::Stop);
        }
        match outcome {
            Err(e) => {
                let mut st = self.lock();
                self.fail(&mut st, unavailable(e).with_text("core.start-failed", []));
                return Err(Outcome::Stop);
            }
            Ok(InstallOutcome::CoreRunning) => {
                self.sleep(self.timing.core_running_retry).await;
                return Err(Outcome::Retry);
            }
            Ok(InstallOutcome::OldWindows) => {
                self.set_phase(&mut self.lock(), Phase::OldWindows);
                self.sleep(self.timing.core_running_retry).await;
                return Err(Outcome::Retry);
            }
            // 설치본이 더 새것이면(`NewerInstalled`) 그것을 띄워 붙어 본다. 붙을지는 hello가 정한다(spec/03 12.1절).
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
            unavailable(format!(
                "core를 {}초 안에 띄우지 못했다",
                self.timing.connect_limit.as_secs_f32()
            ))
            .with_text(
                "core.start-timeout",
                [(
                    "seconds",
                    self.timing.connect_limit.as_secs_f32().to_string(),
                )],
            ),
        );
        Err(Outcome::Stop)
    }

    /// serve를 띄우고 끝날 때까지 쥔다. 잠금을 못 잡아 바로 끝난 serve는 respawn_delay 뒤 다시 띄운다(spec/03 2.1절).
    /// dispose된 뒤에는 띄우지 않는다.
    fn spawn(self: &Arc<Self>, st: &mut State) {
        if st.phase == Phase::Disposed {
            return;
        }
        let h = self.host.spawn_serve();
        st.serve_count += 1;
        let n = st.serve_count;
        st.serve = Some(n);
        st.serve_exited_at = None;
        st.serve_cancel = h.cancel;
        let exited = h.exited;
        let me = Arc::clone(self);
        self.rt.spawn(async move {
            let _ = exited.await;
            let mut st = me.lock();
            if st.serve == Some(n) {
                st.serve = None;
                st.serve_exited_at = Some(Instant::now());
            }
        });
    }

    async fn handshake(self: &Arc<Self>, serial: u64) -> Outcome {
        let version = self.lock().version.clone().unwrap_or_default();
        let mut params = json!({ "client": "host", "app": "desktop", "version": version, "protocol": PROTOCOL, "appVersion": self.host.app_version() });
        let remote = self.host.remote();
        if let Some(id) = &remote {
            params["remote"] = json!(true);
            params["clientId"] = json!(id);
        }
        let hello = self.call(serial, "hello", params).await;
        let hello = match hello {
            Ok(h) => h,
            // 원격 core는 그 기기의 앱이 바꾼다. 바뀔 때까지 다시 붙어 본다.
            Err(e) if e.kind == "version-mismatch" && remote.is_some() => {
                self.close(serial);
                return Outcome::Retry;
            }
            Err(e) if e.kind == "version-mismatch" => return self.replace(serial, e.data).await,
            Err(e) => {
                // 교체로 내려가는 core는 다른 화면이 새 core를 띄운다 — 연결이 그 이유를 알아(`replaced`) 새 core를 기다린다.
                // 일반 종료(idle)로 내려가는 core는 기다릴 새 core가 없으니 이 화면이 2.1절대로 띄운다.
                self.close(serial);
                if transient(&e) {
                    return Outcome::Retry;
                }
                let mut st = self.lock();
                self.fail(&mut st, e);
                return Outcome::Stop;
            }
        };

        let (paths, known, generation) = {
            let st = self.lock();
            let ws = &st.workspaces;
            (ws.latest.clone(), ws.known.clone(), ws.generation)
        };
        // 연 폴더가 없으면 보내지 않는다(익스텐션과 같다). 화면은 빈 목록 결과를 받는다.
        let workspaces = if paths.is_empty() {
            Ok(json!({ "workspaces": [] }))
        } else {
            let r = self
                .call(
                    serial,
                    "host.workspaces.set",
                    json!({ "workspaces": paths, "known": known }),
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
        st.handover_until = None;
        st.core_version = hello
            .get("coreVersion")
            .and_then(Value::as_str)
            .map(str::to_owned);
        st.scratchpad_path = hello
            .get("scratchpadPath")
            .and_then(Value::as_str)
            .map(str::to_owned);
        st.platform = hello.get("platform").cloned();
        tracing::info!("core {}에 붙었다", st.core_version.as_deref().unwrap_or(""));
        self.set_phase(&mut st, Phase::Ready);
        self.workspaces_answered(&mut st, serial, generation, workspaces);
        while !st.waiters.is_empty() {
            let w = st.take_waiter(0);
            // 이 연결로만 보내기로 한 대기 요청(알림 단추)이 지난 연결의 것이면 버린다.
            if w.conn.is_none_or(|c| c == serial) {
                self.send_out(&mut st, w.out);
            }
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
        let older = core_version
            .as_ref()
            .is_some_and(|cv| ergane_shared::version::compare_versions(&mine, cv).is_lt());
        let mut running = field("runningSessions")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        // 앱을 껐다가 바로 켜면 앞 앱이 쓰던 core가 아직 내려가지 않았을 수 있다(2.1절의 유예, 앞 세션 끝내기).
        // 사용자를 부를 일이면 그 core가 스스로 내려갈 시간을 먼저 준다. 이 화면이 띄운 core라면 다시 띄워도 같으므로 바로 간다.
        let (own, waiting) = {
            let mut st = self.lock();
            let until = *st
                .handover_until
                .get_or_insert_with(|| Instant::now() + self.timing.handover_limit);
            let own = st.serve.is_some();
            (own, !own && Instant::now() < until)
        };
        if waiting && (older || running > 0) {
            self.close(serial);
            return Outcome::Retry;
        }
        if older {
            {
                let mut st = self.lock();
                self.need_update(&mut st, core_version);
            }
            if own {
                self.close(serial);
                return Outcome::Stop;
            }
            // 다른 화면이 붙들고 있다. 그 core가 내려가면 이 연결이 닫히고 처음부터 다시 붙는다(spec/03 2.2절).
            self.wait_closed(serial).await;
            return Outcome::Retry;
        }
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
                    self.fail(&mut st, e);
                    return Outcome::Stop;
                }
            }
        }
    }
}

async fn write_loop(
    mut wr: WriteHalf<BoxPipe>,
    mut rx: mpsc::UnboundedReceiver<Line>,
    queued: Arc<AtomicUsize>,
    room: Arc<Notify>,
) {
    while let Some(line) = rx.recv().await {
        let stale = line.deadline.is_some_and(|d| Instant::now() >= d);
        let written = stale || wr.write_all(&line.bytes).await.is_ok();
        queued.fetch_sub(line.bytes.len(), Ordering::SeqCst);
        room.notify_one();
        if !written {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoHost;

    impl LinkHost for NoHost {
        fn connect(&self) -> BoxFuture<std::io::Result<BoxPipe>> {
            connect(Err(std::io::ErrorKind::NotFound.into()))
        }
        fn version(&self) -> BoxFuture<Result<String, String>> {
            Box::pin(async { Err("없음".into()) })
        }
        fn app_version(&self) -> String {
            String::new()
        }
        fn install(&self) -> BoxFuture<Result<InstallOutcome, String>> {
            Box::pin(async { Err("없음".into()) })
        }
        fn spawn_serve(&self) -> ServeHandle {
            ServeHandle {
                exited: oneshot::channel().1,
                cancel: None,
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
        let (sock, _peer) = ipc::pair().await.unwrap();
        let mut st = link.lock();
        st.sink = Some(Arc::new(move |m| {
            s.lock().unwrap().push(m);
            true
        }));
        st.phase = Phase::Ready;
        let serial = link.install_conn(&mut st, Box::new(sock)).unwrap();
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
        let output = br#"{"jsonrpc":"2.0","method":"session.output","params":{"sessionId":"s1","seq":6,"dataBase64":""}}"#;
        link.handle_line(&mut st, serial, reply, now + Duration::from_millis(100));
        link.handle_line(&mut st, serial, output, now + Duration::from_millis(100));
        drop(st);

        // 늦은 답은 시한 실패와 늦은 성공 알림(late)으로만 가고 snapshot은 넘기지 않는다. 바로 뒤 출력은 이벤트로 간다
        // (화면은 시한 실패를 받은 순간 그 세션 출력을 막는다).
        let seen = seen.lock().unwrap();
        let kinds: Vec<&str> = seen.iter().map(|m| m["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["error", "late", "event"]);
        assert_eq!(seen[0]["reqId"], 7);
        assert_eq!(seen[0]["error"]["kind"], "timeout");
    }
}
