//! 소켓 서버(spec/03 2·5절): 수락(`0600`), 줄 자르기, `hello`, 연결 종류별 허용 요청, 요청 분배, 이벤트 보내기,
//! 붙은 화면 목록과 `host.focus`, 마지막 화면이 떠나면 내리기, `core.replace`·`core.ping`, `notice.action` 분배.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};

use crate::core::{Core, HostId, Outbox};
use crate::error::{CoreError, ErrorKind};
use crate::paths::Paths;
use crate::protocol::methods;
use crate::protocol::{
    ClientKind, CloseReason, Empty, Event, HelloParams, HelloResult, MAX_LINE_BYTES, Method, PROTOCOL, RpcError,
};
use crate::registry::{ConnInfo, Ctx, NoticeActionCtx, Registry, SessionIdentity};

const READ_CHUNK: usize = 64 * 1024;

/// 소켓을 열고 권한을 `0600`으로 맞춘다.
pub(crate) fn bind(paths: &Paths) -> std::io::Result<UnixListener> {
    let sock = paths.core_sock();
    if let Some(p) = sock.parent() {
        std::fs::create_dir_all(p)?;
    }
    let listener = UnixListener::bind(&sock)?;
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// 수락 고리를 띄운다.
pub(crate) fn spawn_accept(core: &Core, listener: UnixListener) {
    static NEXT_CONN: AtomicU64 = AtomicU64::new(1);
    let weak = core.downgrade();
    let task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let Some(core) = weak.upgrade() else { break };
            let conn_id = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
            tokio::spawn(serve_conn(core, stream, conn_id));
        }
    });
    *core.0.accept_task.lock().expect("accept") = Some(task);
}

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
    id: u64,
    outbox: Arc<Outbox>,
    state: State,
    app: Option<crate::protocol::App>,
}

async fn serve_conn(core: Core, stream: UnixStream, conn_id: u64) {
    let (mut rd, mut wr) = stream.into_split();
    let outbox = Arc::new(Outbox::default());
    let writer_box = outbox.clone();
    let writer = tokio::spawn(async move {
        while let Some(line) = writer_box.next().await {
            if wr.write_all(&line).await.is_err() {
                break;
            }
        }
        let _ = wr.shutdown().await;
    });
    let mut conn = Conn { core, id: conn_id, outbox: outbox.clone(), state: State::AwaitHello, app: None };
    let mut buf: Vec<u8> = Vec::with_capacity(READ_CHUNK);
    let mut chunk = vec![0u8; READ_CHUNK];
    let mut scan_from = 0usize;
    'read: loop {
        let n = match rd.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        buf.extend_from_slice(&chunk[..n]);
        while let Some(i) = buf[scan_from..].iter().position(|b| *b == b'\n') {
            let end = scan_from + i;
            let mut line: Vec<u8> = buf.drain(..=end).collect();
            scan_from = 0;
            line.pop();
            if line.len() > MAX_LINE_BYTES {
                break 'read;
            }
            conn.handle_line(&line).await;
        }
        scan_from = buf.len();
        if buf.len() > MAX_LINE_BYTES {
            break;
        }
    }
    outbox.close();
    if let State::Host(h) = &conn.state {
        conn.core.detach_host(h);
    }
    let _ = writer.await;
}

fn reply_line(id: &Value, result: Result<Value, RpcError>) -> Vec<u8> {
    let v = match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
    };
    let mut line = serde_json::to_vec(&v).expect("reply serializes");
    line.push(b'\n');
    line
}

impl Conn {
    fn reply(&self, id: &Option<Value>, result: Result<Value, RpcError>) {
        if let Some(id) = id {
            self.outbox.push_reply(reply_line(id, result));
        }
    }

    fn info(&self) -> ConnInfo {
        let (kind, host_id, session) = match &self.state {
            State::Host(h) => (ClientKind::Host, Some(h.clone()), None),
            State::Cli(s) => (ClientKind::Cli, None, Some(s.clone())),
            State::Hook(s) => (ClientKind::Hook, None, Some(s.clone())),
            _ => (ClientKind::Host, None, None),
        };
        ConnInfo { conn_id: self.id, kind, host_id, app: self.app, session }
    }

    async fn handle_line(&mut self, line: &[u8]) {
        if line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let msg: Value = match serde_json::from_slice(line) {
            Ok(v) => v,
            Err(e) => {
                self.reply(&Some(Value::Null), Err(RpcError::parse_error(e.to_string())));
                return;
            }
        };
        let id = msg.get("id").cloned();
        let Some(method) = msg.get("method").and_then(Value::as_str).map(str::to_owned) else {
            self.reply(&id.or(Some(Value::Null)), Err(RpcError::invalid_request("method가 없다")));
            return;
        };
        let params = match msg.get("params") {
            None | Some(Value::Null) => Value::Object(Map::new()),
            Some(p) => p.clone(),
        };
        if method == methods::Hello::NAME {
            let r = self.hello(params).await.map_err(|e| RpcError::from(&e));
            self.reply(&id, r);
            if let State::Host(h) = &self.state {
                for n in self.core.standing_notices() {
                    self.core.emit_to(h, Event::Notice(n));
                }
            }
            return;
        }
        if let Err(e) = self.check_allowed(&method) {
            self.reply(&id, Err(RpcError::from(&e)));
            return;
        }
        let Some(entry) = self.core.0.handlers.requests.get(method.as_str()) else {
            self.reply(&id, Err(RpcError::method_not_found(&method)));
            return;
        };
        let (ordered, f) = (entry.ordered, entry.f.clone());
        if let State::Cli(s) | State::Hook(s) = &self.state
            && let Some(sid) = &s.session_id
            && !self.core.session_directory().exists(self.core.clone(), s.workspace_id.clone(), sid.clone()).await
        {
            let e = CoreError::not_found(format!("저장소에 없는 세션이다: {sid}"));
            self.reply(&id, Err(RpcError::from(&e)));
            return;
        }
        let ctx = Ctx::new(self.core.clone(), self.info());
        let outbox = self.outbox.clone();
        let run = async move {
            let r = f(ctx.clone(), params).await.map_err(|e| RpcError::from(&e));
            if let Some(id) = id {
                outbox.push_reply(reply_line(&id, r));
            }
            for after in ctx.take_after_reply() {
                tokio::spawn(after);
            }
        };
        if ordered {
            run.await;
        } else {
            tokio::spawn(run);
        }
    }

    fn check_allowed(&self, method: &str) -> Result<(), CoreError> {
        let kind_ok = match &self.state {
            State::AwaitHello => return Err(CoreError::invalid("첫 메시지는 hello다")),
            State::Rejected => return Err(CoreError::not_allowed("protocol이 맞지 않는 연결이다")),
            State::Mismatched => method == methods::CoreReplace::NAME,
            State::Cli(_) => method == methods::CliRun::NAME,
            State::Hook(_) => method == methods::HookEvent::NAME,
            State::Host(_) => method != methods::CliRun::NAME && method != methods::HookEvent::NAME,
        };
        if !kind_ok {
            return Err(CoreError::not_allowed(format!("이 연결은 {method}를 부를 수 없다")));
        }
        if self.core.is_closing() && method != methods::CorePing::NAME {
            return Err(CoreError::closing());
        }
        Ok(())
    }

    async fn hello(&mut self, params: Value) -> Result<Value, CoreError> {
        if !matches!(self.state, State::AwaitHello) {
            return Err(CoreError::invalid("hello를 두 번 보냈다"));
        }
        let p: HelloParams =
            serde_json::from_value(params).map_err(|e| CoreError::invalid(format!("hello 인자가 틀렸다: {e}")))?;
        if self.core.is_closing() {
            return Err(CoreError::closing());
        }
        let core = &self.core;
        let running = core.running_sessions().count();
        let result = |host_id: Option<String>| HelloResult {
            core_version: core.version().to_owned(),
            protocol: PROTOCOL,
            host_id,
            running_sessions: running,
        };
        match p.client {
            ClientKind::Host => {
                if p.version != core.version() {
                    self.state = State::Mismatched;
                    return Err(CoreError::new(ErrorKind::VersionMismatch, "화면과 core의 버전이 다르다")
                        .with_core_version(core.version())
                        .with_running_sessions(running));
                }
                self.app = p.app;
                let host_id = core.attach_host(p.app, self.outbox.clone());
                core.cancel_idle_timer();
                self.state = State::Host(host_id.clone());
                Ok(serde_json::to_value(result(Some(host_id)))?)
            }
            ClientKind::Cli | ClientKind::Hook => {
                if p.protocol != PROTOCOL {
                    self.state = State::Rejected;
                    return Err(CoreError::new(ErrorKind::ProtocolMismatch, "CLI와 core의 protocol이 다르다")
                        .with_core_version(core.version()));
                }
                let s = p.session.ok_or_else(|| CoreError::invalid("CLI·훅 연결은 session을 싣는다"))?;
                let ws_dir = PathBuf::from(&s.workspace_dir);
                let workspace_id = match Paths::from_ws_dir(core.home(), &ws_dir) {
                    Some((paths, id)) if paths.root() == core.paths().root() => id,
                    _ => return Err(CoreError::invalid("AGENTBRIDGE_WS_DIR가 이 core의 저장소 루트 밖을 가리킨다")),
                };
                let ident = SessionIdentity {
                    workspace_dir: ws_dir,
                    workspace_id,
                    session_id: s.session_id.filter(|v| !v.is_empty()),
                };
                self.state = if p.client == ClientKind::Cli { State::Cli(ident) } else { State::Hook(ident) };
                Ok(serde_json::to_value(result(None))?)
            }
        }
    }
}

// ─── core.*, host.focus, notice.action ───

pub fn register(r: &mut Registry) {
    r.handle::<methods::CorePing, _, _>(|_ctx, _p| async move { Ok(Empty {}) });
    r.handle_ordered::<methods::CoreReplace, _, _>(|ctx, p| async move {
        let n = ctx.core.running_sessions().count();
        if n != p.expected_sessions {
            return Err(CoreError::new(ErrorKind::SessionsChanged, "도는 세션 수가 바뀌었다").with_running_sessions(n));
        }
        ctx.core.begin_closing();
        let core = ctx.core.clone();
        ctx.after_reply(async move { core.shutdown(CloseReason::Replace).await });
        Ok(Empty {})
    });
    r.handle::<methods::HostFocus, _, _>(|ctx, _p| async move {
        if let Some(h) = &ctx.conn.host_id {
            ctx.core.record_focus(h);
        }
        Ok(Empty {})
    });
    r.handle::<methods::NoticeAction, _, _>(|ctx, p| async move {
        let (kind, harness) =
            ctx.core.notice_kind(&p.notice_id).ok_or_else(|| CoreError::not_found("모르는 알림이다"))?;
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
            NoticeActionCtx { notice_id: p.notice_id, action_id: p.action_id, kind, harness, host_id: ctx.conn.host_id },
        )
        .await?;
        Ok(Empty {})
    });
}
