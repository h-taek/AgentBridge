//! 도는 세션 하나: PTY 손잡이, 붙은 화면 상태, 출력 흘리기, 끝내기(spec/03 7.3·7.4절).
//!
//! 잠금 순서: `Live::out`(화면 상태) → `Core`의 수명 잠금(`emit_to` 안). 그래서 `Core::if_host_alive`의 닫힘 안에서는
//! `out`을 잡지 않는다. 출력 보내기와 스냅숏 답(`session.open`)은 같은 `out` 잠금 안에서 해 `seq <= N`은 스냅숏에,
//! `seq > N`은 출력으로 간다.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use base64::Engine;

use crate::contracts::{PtyHandle, SubscriptionEvent, TurnTarget};
use crate::core::{Core, HostId, RunningGuard, WeakCore};
use crate::harness::Harness;
use crate::protocol::{
    Event, SessionExitParams, SessionOutputParams, SessionRef, SessionSizeParams,
};
use crate::types::SessionActivity;
use crate::views::ViewState;

pub(crate) const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// 도는 세션 하나.
pub(crate) struct Live {
    pub ws: String,
    pub sid: String,
    /// 셸 세션이면 없다.
    pub harness: Option<Harness>,
    pub parent: Option<String>,
    pub cwd: PathBuf,
    pub handle: Arc<dyn PtyHandle>,
    /// 붙은 화면 상태. 출력 보내기와 스냅숏 답도 이 잠금 안에서 한다.
    pub out: Mutex<ViewState>,
    running: Mutex<Option<RunningGuard>>,
    ended: AtomicBool,
    /// 프롬프트 보내기 줄(앞 프롬프트의 `\r` 시각).
    pub prompt: tokio::sync::Mutex<Option<Instant>>,
    /// 첫 턴 시작 뒤 넣을 명령.
    pub after_start: Mutex<Option<String>>,
    pub agy_csrf_token: Option<String>,
    pub model_session_id: Mutex<Option<String>>,
    pub last_activity: Mutex<Option<SessionActivity>>,
}

pub(crate) struct LiveInit {
    pub ws: String,
    pub sid: String,
    pub harness: Option<Harness>,
    pub parent: Option<String>,
    pub cwd: PathBuf,
    pub handle: Arc<dyn PtyHandle>,
    pub after_start: Option<String>,
    pub agy_csrf_token: Option<String>,
    pub model_session_id: Option<String>,
}

impl Live {
    pub fn new(i: LiveInit, guard: RunningGuard) -> Live {
        let size = i.handle.size();
        Live {
            ws: i.ws,
            sid: i.sid,
            harness: i.harness,
            parent: i.parent,
            cwd: i.cwd,
            handle: i.handle,
            out: Mutex::new(ViewState::new(size)),
            running: Mutex::new(Some(guard)),
            ended: AtomicBool::new(false),
            prompt: tokio::sync::Mutex::new(None),
            after_start: Mutex::new(i.after_start),
            agy_csrf_token: i.agy_csrf_token,
            model_session_id: Mutex::new(i.model_session_id),
            last_activity: Mutex::new(None),
        }
    }

    pub fn is_ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// 끝내기를 맡는다. 이미 누가 맡았으면 거짓.
    pub fn claim_end(&self) -> bool {
        !self.ended.swap(true, Ordering::SeqCst)
    }

    /// 도는 세션 수에서 뺀다(맵 잠금 밖에서 부른다).
    pub fn release_running(&self) {
        let g = self.running.lock().expect("running").take();
        drop(g);
    }

    pub fn viewers(&self) -> Vec<HostId> {
        self.out.lock().expect("out").viewers()
    }

    pub fn target(&self, harness: Harness) -> TurnTarget {
        TurnTarget {
            workspace_id: self.ws.clone(),
            session_id: self.sid.clone(),
            harness,
            model_session_id: self.model_session_id.lock().expect("msid").clone(),
            parent_session_id: self.parent.clone(),
            cwd: self.cwd.clone(),
        }
    }

    /// 출력 한 덩어리를 붙은 화면 중 그 `seq`를 아직 받지 않은 화면에 보낸다.
    fn emit_chunk(&self, core: &Core, seq: u64, data: &[u8]) {
        let out = self.out.lock().expect("out");
        let mut encoded: Option<String> = None;
        for (host, since) in out.outputs() {
            if seq <= since {
                continue;
            }
            let b64 = encoded.get_or_insert_with(|| B64.encode(data)).clone();
            core.emit_to(
                host,
                Event::SessionOutput(SessionOutputParams {
                    session_id: self.sid.clone(),
                    seq,
                    data_base64: b64,
                }),
            );
        }
    }

    /// 붙은 화면 모두에 `session.resync`(출력을 놓쳤다).
    fn resync_all(&self, core: &Core) {
        for h in self.viewers() {
            core.emit_to(
                &h,
                Event::SessionResync(SessionRef {
                    session_id: self.sid.clone(),
                }),
            );
        }
    }

    /// PTY 크기를 바꾸고 붙은 화면 모두에 `session.size`를 보낸다.
    pub fn apply_resize(&self, core: &Core, size: Option<(u16, u16)>) {
        let Some((cols, rows)) = size else { return };
        if let Err(e) = self.handle.resize(cols, rows) {
            tracing::warn!(session = self.sid, "PTY 크기를 바꾸지 못했다: {e}");
            return;
        }
        for h in self.viewers() {
            core.emit_to(
                &h,
                Event::SessionSize(SessionSizeParams {
                    session_id: self.sid.clone(),
                    cols,
                    rows,
                }),
            );
        }
    }

    /// 끝난 뒤 붙었던 화면에 `session.exit`을 보낸다.
    pub fn emit_exit(&self, core: &Core, viewers: &[HostId], code: i32) {
        for h in viewers {
            core.emit_to(
                h,
                Event::SessionExit(SessionExitParams {
                    session_id: self.sid.clone(),
                    code,
                }),
            );
        }
    }
}

/// PTY 출력을 붙은 화면에 흘린다. 이 구독이 밀려 끊기면 놓친 자리부터 다시 받고, 그 자리를 더는 들고 있지 않으면
/// 붙은 화면 모두에 `session.resync`를 보내고 지금 자리부터 받는다. 프로세스가 끝나면 멈춘다.
pub(crate) async fn pump(core: WeakCore, live: Arc<Live>) {
    let mut from = 0u64;
    loop {
        let mut sub = match live.handle.subscribe(from) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(session = live.sid, "출력을 이어 받지 못했다: {e}");
                let Some(c) = core.upgrade() else { return };
                live.resync_all(&c);
                from = live.handle.snapshot().seq;
                match live.handle.subscribe(from) {
                    Ok(s) => s,
                    Err(_) => return,
                }
            }
        };
        loop {
            match sub.recv().await {
                SubscriptionEvent::Chunk(chunk) => {
                    from = chunk.seq;
                    let Some(c) = core.upgrade() else { return };
                    live.emit_chunk(&c, chunk.seq, &chunk.data);
                }
                SubscriptionEvent::Lagged => break,
                SubscriptionEvent::Closed => return,
            }
        }
        if live.is_ended() {
            return;
        }
    }
}
