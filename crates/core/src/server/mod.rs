//! 소켓 서버(spec/03 2·5절): 수락(`0600`), 줄 자르기, `hello`, 연결 종류별 허용 요청, 요청 분배, 이벤트 보내기,
//! 붙은 화면 목록과 `host.focus`, 마지막 화면이 떠나면 내리기, `core.replace`·`core.ping`, `notice.action` 분배.
//!
//! 연결 하나는 읽기 작업과 쓰기 작업 둘이다. 어느 쪽이 끝나도(EOF, 쓰기 실패, 상한 넘침, core 종료) 연결 상태가
//! 죽음으로 바뀌고 다른 쪽도 멈춘다. 요청은 읽은 자리에서 수락만 하고 따로 돌린다. 읽기는 처리기를 기다리지 않는다.

pub(crate) mod conn;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use ergane_platform::ipc::{Listener, Stream};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::core::{Core, HostId};
use crate::error::{CoreError, ErrorKind};
use crate::paths::Paths;
use crate::protocol::codec::{LineSplitter, encode_reply, parse_request};
use crate::protocol::methods;
use crate::protocol::{
    CliRunParams, ClientKind, CloseReason, Empty, Event, HelloParams, HelloResult, Method,
    PROTOCOL, Platform, RpcError,
};
use crate::registry::{
    ConnInfo, Ctx, NoticeActionCtx, Registry, ReplySlot, RequestFn, SessionIdentity,
};
use conn::ConnShared;

const READ_CHUNK: usize = 64 * 1024;
/// 읽기가 끝난 연결의 남은 줄을 다 쓰기를 기다리는 상한.
const LINGER: Duration = Duration::from_secs(1);

/// 화면에 보낼 오류. `closing`이면 이유(`replace`·`idle`)를 싣는다 — 어느 경로의 `closing`이든 화면이 교체와 일반 종료를
/// 가릴 수 있게(spec/03 5.1절). 이미 이유가 있으면 그대로 둔다.
fn rpc_error(core: &Core, e: &CoreError) -> RpcError {
    if e.kind == ErrorKind::Closing
        && e.close_reason.is_none()
        && let Some(reason) = core.close_reason()
    {
        return RpcError::from(&e.clone().with_close_reason(reason));
    }
    RpcError::from(e)
}

/// 현재 사용자만 붙을 수 있는 통로를 연다.
pub(crate) fn bind(paths: &Paths) -> std::io::Result<Listener> {
    let sock = paths.core_sock();
    if let Some(p) = sock.parent() {
        std::fs::create_dir_all(p)?;
    }
    Listener::bind(&sock)
}

/// 수락 고리를 띄운다.
pub(crate) fn spawn_accept(core: &Core, mut listener: Listener) {
    static NEXT_CONN: AtomicU64 = AtomicU64::new(1);
    let weak = core.downgrade();
    let task = tokio::spawn(async move {
        loop {
            let Ok(stream) = listener.accept().await else {
                continue;
            };
            let Some(core) = weak.upgrade() else { break };
            let conn_id = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
            tokio::spawn(serve_conn(core, stream, conn_id));
        }
    });
    *core.0.accept_task.lock().expect("accept") = Some(task);
}

#[derive(Clone)]
enum State {
    AwaitHello,
    Host(HostId),
    /// 버전이 다른 화면: `core.replace`만 받는다.
    Mismatched,
    /// `protocol`이 다른 CLI·훅: 아무 요청도 받지 않는다.
    Rejected,
    Cli(SessionIdentity),
    Hook(SessionIdentity),
}

struct Conn {
    core: Core,
    shared: Arc<ConnShared>,
    state: State,
    app: Option<crate::protocol::App>,
    /// hello의 `appVersion`(화면 제품 버전).
    app_version: Option<String>,
}

async fn serve_conn(core: Core, stream: Stream, conn_id: u64) {
    let shared = Arc::new(ConnShared::new(conn_id));
    if !core.register_conn(shared.clone()) {
        // 내려가며 연결을 다 닫은 뒤에 들어왔다.
        shared.kill();
    }
    let (mut rd, mut wr) = stream.into_split();
    let w = shared.clone();
    let writer = tokio::spawn(async move {
        loop {
            let line = tokio::select! {
                l = w.outbox.next() => l,
                _ = w.killed() => None,
            };
            let Some(line) = line else { break };
            let ok = tokio::select! {
                r = wr.write_all(&line) => r.is_ok(),
                _ = w.killed() => false,
            };
            w.outbox.done_writing(line.len());
            if !ok {
                break;
            }
        }
        let _ = wr.shutdown().await;
        w.mark_writer_done();
        w.kill();
    });

    let mut conn = Conn {
        core: core.clone(),
        shared: shared.clone(),
        state: State::AwaitHello,
        app: None,
        app_version: None,
    };
    let mut splitter = LineSplitter::new();
    let mut chunk = vec![0u8; READ_CHUNK];
    'read: loop {
        let n = tokio::select! {
            r = rd.read(&mut chunk) => match r {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            },
            _ = shared.killed() => break,
        };
        let Ok(lines) = splitter.feed(&chunk[..n]) else {
            break;
        };
        for line in lines {
            if shared.is_killed() {
                break 'read;
            }
            conn.handle_line(&line);
        }
    }
    shared.outbox.drain();
    if let State::Host(h) = &conn.state {
        core.detach_host(h);
    }
    if tokio::time::timeout(LINGER, shared.writer_finished())
        .await
        .is_err()
    {
        shared.kill();
    }
    let _ = writer.await;
    core.unregister_conn(conn_id);
}

impl Conn {
    fn reply(&self, id: &Value, result: Result<Value, RpcError>) {
        let _ = self.shared.reply(encode_reply(id, result));
    }

    fn info(&self) -> ConnInfo {
        let (kind, host_id, session) = match &self.state {
            State::Host(h) => (ClientKind::Host, Some(h.clone()), None),
            State::Cli(s) => (ClientKind::Cli, None, Some(s.clone())),
            State::Hook(s) => (ClientKind::Hook, None, Some(s.clone())),
            _ => (ClientKind::Host, None, None),
        };
        ConnInfo {
            conn_id: self.shared.id,
            kind,
            host_id,
            app: self.app,
            app_version: self.app_version.clone(),
            session,
        }
    }

    /// 한 줄을 수락한다. 처리기는 따로 돌리고 기다리지 않는다.
    fn handle_line(&mut self, line: &[u8]) {
        if line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let req = match parse_request(line) {
            Ok(r) => r,
            Err(rejected) => {
                let (id, e) = *rejected;
                self.reply(&id, Err(e));
                return;
            }
        };
        let (id, method, mut params) = (req.id, req.method, req.params);
        if method == methods::Hello::NAME {
            let r = self.hello(params).map_err(|e| rpc_error(&self.core, &e));
            let ok = r.is_ok();
            self.reply(&id, r);
            if ok && let State::Host(h) = &self.state {
                for n in self.core.standing_notices() {
                    self.core.emit_to(h, Event::Notice(n));
                }
            }
            return;
        }
        if let Err(e) = self.check_kind(&method) {
            self.reply(&id, Err(rpc_error(&self.core, &e)));
            return;
        }
        if method == methods::HostFocus::NAME {
            // 받은 순서대로 기록한다(spec/03 7.3절).
            let r = match (&self.state, self.core.is_closing()) {
                (_, true) => Err(rpc_error(&self.core, &CoreError::closing())),
                (State::Host(h), false) => {
                    self.core.record_focus(h);
                    Ok(serde_json::json!({}))
                }
                _ => Ok(serde_json::json!({})),
            };
            self.reply(&id, r);
            return;
        }
        // 진행 중 상한(모든 요청). 아래 인자 읽기·명령 찾기도 이 상한 안에서 한다.
        let Some(inflight) = self.shared.begin_request() else {
            let e = CoreError::busy("이 연결에 진행 중인 요청이 너무 많다");
            self.reply(&id, Err(rpc_error(&self.core, &e)));
            return;
        };
        // 처리기·세션 줄·읽기 전용 판정. `cli.run`은 여기서 명령을 한 번 찾아 판정과 실행에 함께 쓴다.
        let (f, session_key, mutating): (RequestFn, Option<String>, bool) =
            if let (State::Cli(_), methods::CliRun::NAME) = (&self.state, method.as_str()) {
                let argv = match serde_json::from_value::<CliRunParams>(std::mem::take(&mut params))
                {
                    Ok(p) => p.argv,
                    Err(e) => {
                        let e = CoreError::invalid(format!("cli.run 인자가 틀렸다: {e}"));
                        self.reply(&id, Err(rpc_error(&self.core, &e)));
                        return;
                    }
                };
                let found = crate::cli_dispatch::find(&self.core, &argv);
                let mutating = found.as_ref().is_some_and(|m| m.mutating);
                // 한 번만 불리는 처리기라 (argv, 찾은 명령)을 옮겨 쓴다(복제하지 않는다).
                let job = Arc::new(std::sync::Mutex::new(Some((argv, found))));
                let f: RequestFn = Arc::new(move |ctx, _params| {
                    let job = job.lock().expect("cli job").take();
                    Box::pin(async move {
                        let (argv, found) =
                            job.ok_or_else(|| CoreError::failed("cli.run을 두 번 돌렸다"))?;
                        let r = crate::cli_dispatch::run(ctx, argv, found).await?;
                        serde_json::to_value(r).map_err(CoreError::from)
                    })
                });
                (f, None, mutating)
            } else {
                let Some(entry) = self.core.0.handlers.requests.get(method.as_str()) else {
                    self.reply(&id, Err(RpcError::method_not_found(&method)));
                    return;
                };
                let session_key = match &entry.session_key {
                    None => None,
                    Some(k) => match k(&params) {
                        Some(s) => Some(s),
                        None => {
                            let e = CoreError::invalid(format!("{method} 인자가 틀렸다"));
                            self.reply(&id, Err(rpc_error(&self.core, &e)));
                            return;
                        }
                    },
                };
                let mutating = match method.as_str() {
                    "notice.action" => methods::notice_action_is_mutating(
                        params
                            .get("actionId")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                    ),
                    _ => entry.mutating,
                };
                (entry.f.clone(), session_key, mutating)
            };
        // 수락: 수명(내려가는 중·읽기 전용). `core.replace`는 내려가기를 시작하는 요청이라, `core.ping`은 내려가는 중에도 답해야 해서 수락 작업에 넣지 않는다.
        let op = match method.as_str() {
            "core.ping" | "core.replace" => None,
            _ => match self.core.begin_op(mutating) {
                Ok(g) => Some(g),
                Err(e) => {
                    self.reply(&id, Err(rpc_error(&self.core, &e)));
                    return;
                }
            },
        };
        let shared = self.shared.clone();
        let slot = Arc::new(ReplySlot {
            id: id.clone(),
            conn: shared.clone(),
            sent: AtomicBool::new(false),
        });
        let ctx = Ctx::new(self.core.clone(), self.info(), Some(slot));
        let identity = match &self.state {
            State::Cli(s) | State::Hook(s) => Some(s.clone()),
            _ => None,
        };
        let run = async move {
            // 세션 확인부터 처리기 생성·실행까지 한 작업으로 띄운다. 어디서 패닉해도 그 요청에 `failed`로 답한다.
            let c2 = ctx.clone();
            let work = tokio::spawn(async move {
                check_session_exists(&c2.core, identity).await?;
                f(c2, params).await
            });
            let r = match work.await {
                Ok(r) => r,
                Err(e) => {
                    tracing::error!(method, "처리기가 멈췄다: {e}");
                    Err(CoreError::failed("처리기가 멈췄다"))
                }
            };
            // 문구가 없는 실패는 화면이 '로그를 확인하세요'로 보인다.
            if let Err(e) = &r
                && e.kind == ErrorKind::Failed
                && e.text.is_none()
            {
                tracing::warn!(method, "요청이 실패했다: {e}");
            }
            // 답할 권리를 잡은 쪽만 답한다. 처리기가 이미 직접 답했으면 그때 성패가 정해졌다.
            // 성공 답이 실제로 보낼 줄에 들어갔을 때만 성공으로 정한다(연결이 닫혀 못 넣었으면 after_reply를 버린다).
            if ctx.claim_reply() {
                let ok = r.is_ok();
                let queued =
                    shared.reply(encode_reply(&id, r.map_err(|e| rpc_error(&ctx.core, &e))));
                for after in ctx.finish_after_reply(ok && queued) {
                    tokio::spawn(after);
                }
            } else if let Err(e) = r {
                tracing::error!(method, "답을 넣은 뒤 처리기가 실패했다: {e}");
            }
            drop(op);
            drop(inflight);
        };
        match session_key {
            Some(s) => self.core.0.session_jobs.enqueue(s, Box::pin(run)),
            None => {
                tokio::spawn(run);
            }
        }
    }

    fn check_kind(&self, method: &str) -> Result<(), CoreError> {
        let kind_ok = match &self.state {
            State::AwaitHello => return Err(CoreError::invalid("첫 메시지는 hello다")),
            State::Rejected => return Err(CoreError::not_allowed("protocol이 맞지 않는 연결이다")),
            State::Mismatched => method == methods::CoreReplace::NAME,
            State::Cli(_) => method == methods::CliRun::NAME,
            State::Hook(_) => method == methods::HookEvent::NAME,
            State::Host(_) => method != methods::CliRun::NAME && method != methods::HookEvent::NAME,
        };
        if !kind_ok {
            return Err(CoreError::not_allowed(format!(
                "이 연결은 {method}를 부를 수 없다"
            )));
        }
        Ok(())
    }

    fn hello(&mut self, params: Value) -> Result<Value, CoreError> {
        if !matches!(self.state, State::AwaitHello) {
            return Err(CoreError::invalid("hello를 두 번 보냈다"));
        }
        let p: HelloParams = serde_json::from_value(params)
            .map_err(|e| CoreError::invalid(format!("hello 인자가 틀렸다: {e}")))?;
        let core = self.core.clone();
        // 내려가는 중이면 이유(교체·일반 종료)를 싣는다 — 화면은 교체일 때만 새 core를 기다린다(spec/03 2.2절).
        if let Some(reason) = core.close_reason() {
            return Err(CoreError::closing().with_close_reason(reason));
        }
        let running = core.session_count();
        let result = HelloResult {
            core_version: core.version().to_owned(),
            protocol: PROTOCOL,
            host_id: None,
            scratchpad_path: None,
            running_sessions: running,
            platform: None,
        };
        match p.client {
            ClientKind::Host => {
                // 화면이 실은 core가 더 새것이면 화면이 바꾸고, 세대(`protocol`)가 다르면 옛 화면이 업데이트를 안내한다.
                // 같거나 옛것이고 세대가 같으면 붙인다(spec/03 2.2 · 5.2절).
                let newer =
                    ergane_shared::version::compare_versions(&p.version, core.version()).is_gt();
                if newer || p.protocol != PROTOCOL {
                    self.state = State::Mismatched;
                    return Err(CoreError::new(
                        ErrorKind::VersionMismatch,
                        "화면과 core의 버전이 다르다",
                    )
                    .with_core_version(core.version())
                    .with_running_sessions(running));
                }
                self.app = p.app;
                self.app_version = p.app_version.clone();
                // 넘침 처리는 붙기 전에 건다(붙은 직후의 넘침도 처리기로 가게).
                let weak = core.downgrade();
                let cid = self.shared.id;
                self.shared.set_overflow_hook(Box::new(move |epoch| {
                    if let Some(c) = weak.upgrade() {
                        c.conn_overflow_started(cid, epoch);
                    }
                }));
                let remote = p.remote.unwrap_or(false).then(|| crate::core::Remote {
                    client_id: p.client_id.clone(),
                });
                let host_id = core.attach_host(p.app, remote, self.shared.clone())?;
                self.state = State::Host(host_id.clone());
                // '폴더 없음' 워크스페이스의 폴더(spec/02 2.9절). 만들지 못하면 알리지 않는다(화면은 그 기능을 끈다).
                // 읽기 전용 core는 디스크를 바꾸지 않으므로 만들지 않고 경로만 알린다(세션도 만들지 않는다).
                let scratchpad = core.paths().scratchpad_dir();
                let made = if core.readonly_reason().is_some() {
                    Ok(())
                } else {
                    std::fs::create_dir_all(&scratchpad)
                };
                // 워크스페이스가 저장되는 경로와 같은 모양으로 알린다(실경로 · NFC). 글자 그대로 주면 디스크의 대소문자가 다르거나
                // 심링크가 낀 홈에서 화면이 같은 폴더를 두 경로로 등록해 중복으로 거절된다.
                let scratchpad_path = match made {
                    Ok(()) => Some(crate::workspace_id::canonical_workspace_path(&scratchpad)),
                    Err(e) => {
                        tracing::warn!("scratchpad 폴더를 만들지 못했다: {e}");
                        None
                    }
                };
                Ok(serde_json::to_value(HelloResult {
                    host_id: Some(host_id),
                    scratchpad_path,
                    platform: Some(Platform::here()),
                    ..result
                })?)
            }
            ClientKind::Cli | ClientKind::Hook => {
                if p.protocol != PROTOCOL {
                    self.state = State::Rejected;
                    return Err(CoreError::new(
                        ErrorKind::ProtocolMismatch,
                        "CLI와 core의 protocol이 다르다",
                    )
                    .with_core_version(core.version()));
                }
                let s = p
                    .session
                    .ok_or_else(|| CoreError::invalid("CLI·훅 연결은 session을 싣는다"))?;
                let mut ws_dir = PathBuf::from(&s.workspace_dir);
                let mut workspace_id = match Paths::from_ws_dir(core.home(), &ws_dir) {
                    Some((paths, id)) if paths.root() == core.paths().root() => id,
                    _ => {
                        return Err(CoreError::invalid(
                            "ERGANE_WS_DIR가 이 core의 저장소 루트 밖을 가리킨다",
                        ));
                    }
                };
                let session_id = s.session_id.filter(|v| !v.is_empty());
                if let Some(sid) = &session_id
                    && !crate::cli_dispatch::valid_session_id(sid)
                {
                    return Err(CoreError::invalid(format!("세션 id 형식이 틀렸다: {sid}")));
                }
                // hermes는 대화를 만들 때의 환경을 고정한다. 프로젝트 폴더를 옮기면 그 값은 없는 워크스페이스를 가리킨다.
                if let Some(sid) = &session_id
                    && !core.paths().workspace_json(&workspace_id).exists()
                    && let Some(now) = core.paths().workspace_of_session(sid)
                {
                    ws_dir = core.paths().workspace_dir(&now);
                    workspace_id = now;
                }
                let ident = SessionIdentity {
                    workspace_dir: ws_dir,
                    workspace_id,
                    session_id,
                };
                self.state = if p.client == ClientKind::Cli {
                    State::Cli(ident)
                } else {
                    State::Hook(ident)
                };
                Ok(serde_json::to_value(result)?)
            }
        }
    }
}

/// CLI·훅 연결의 세션이 저장소에 있는가(B2-1 `SessionDirectory`).
async fn check_session_exists(
    core: &Core,
    identity: Option<SessionIdentity>,
) -> Result<(), CoreError> {
    let Some(s) = identity else { return Ok(()) };
    let Some(sid) = s.session_id else {
        return Ok(());
    };
    if core
        .session_directory()
        .exists(core.clone(), s.workspace_id, sid.clone())
        .await
    {
        Ok(())
    } else {
        Err(CoreError::not_found(format!(
            "저장소에 없는 세션이다: {sid}"
        )))
    }
}

// ─── core.*, notice.action ───

pub fn register(r: &mut Registry) {
    r.handle::<methods::CorePing, _, _>(|_ctx, _p| async move { Ok(Empty {}) });
    r.handle::<methods::CoreReplace, _, _>(|ctx, p| async move {
        ctx.core.try_replace(p.expected_sessions)?;
        // Closing으로 넘어간 순간부터 종료를 보장한다. 답을 먼저 넣고, 넣지 못했어도(연결이 끊겼거나 줄이 꽉 찼다) 내려간다
        // (after_reply는 답을 못 넣으면 버려지므로 쓰지 않는다).
        if let Err(e) = ctx.core.reply_now(&ctx, &Empty {}) {
            tracing::warn!("core.replace 답을 넣지 못했다: {e} — 그대로 내려간다");
        }
        let core = ctx.core.clone();
        tokio::spawn(async move { core.finish_shutdown(CloseReason::Replace).await });
        Ok(Empty {})
    });
    r.handle::<methods::NoticeAction, _, _>(|ctx, p| async move {
        let (kind, harness) = ctx
            .core
            .notice_kind(&p.notice_id)
            .ok_or_else(|| CoreError::not_found("모르는 알림이다"))?;
        let f = ctx
            .core
            .0
            .handlers
            .notice_actions
            .get(&kind)
            .cloned()
            .ok_or_else(|| CoreError::not_found("단추 처리기가 없는 알림이다"))?;
        f(
            ctx.core.clone(),
            NoticeActionCtx {
                notice_id: p.notice_id,
                action_id: p.action_id,
                kind,
                harness,
                host_id: ctx.conn.host_id,
            },
        )
        .await?;
        Ok(Empty {})
    });
}
