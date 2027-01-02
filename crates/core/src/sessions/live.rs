//! 도는 세션 하나: PTY 손잡이, 붙은 화면 상태, 출력 흘리기, 끝내기(spec/03 7.3·7.4절).
//!
//! 잠금 순서: `Live::out`(화면 상태) → PTY 손잡이 안 잠금(스냅숏·크기) → `Core`의 수명 잠금(`emit_to` 안). 그래서
//! `Core::if_host_alive`의 닫힘 안에서는 `out`을 잡지 않는다. 출력 보내기와 스냅숏 답(`session.open`)은 같은 `out` 잠금
//! 안에서 해 `seq <= N`은 스냅숏에, `seq > N`은 출력으로 간다. PTY 크기 바꾸기도 이 잠금 안에서 해 스냅숏을 뜬 크기와
//! 답의 크기가 늘 맞는다.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use base64::Engine;

use crate::chat_server::ServerKey;
use crate::contracts::{PtyHandle, SubscriptionEvent, TurnTarget};
use crate::core::{Core, HostId, RunningGuard, WeakCore};
use crate::harness::Harness;
use crate::protocol::{
    Event, SessionExitParams, SessionOutputParams, SessionRef, SessionSizeParams,
};
use crate::types::SessionActivity;
use crate::views::{Resize, ViewState};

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
    /// 대화가 있는 서버(opencode · hermes).
    pub server: Option<ServerKey>,
    pub last_activity: Mutex<Option<SessionActivity>>,
    /// codex rollout 실패 감시가 읽은 자리: (턴 id, 다음 읽을 위치)(capture `watch_codex_failures`).
    pub codex_rollout_read: Mutex<Option<(String, u64)>>,
    /// 출력 흘리기(`pump`)가 끝났다(구독이 닫혀 남은 출력을 다 보냈다).
    pumped: tokio::sync::watch::Sender<bool>,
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
    pub server: Option<ServerKey>,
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
            server: i.server,
            last_activity: Mutex::new(None),
            codex_rollout_read: Mutex::new(None),
            pumped: tokio::sync::watch::Sender::new(false),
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

    /// 출력 흘리기가 남은 출력을 다 보낼 때까지 기다린다(최대 `limit`).
    pub async fn wait_pumped(&self, limit: std::time::Duration) {
        let mut rx = self.pumped.subscribe();
        let _ = tokio::time::timeout(limit, rx.wait_for(|done| *done)).await;
    }

    /// PTY 크기를 바꾸고, 성공하면 화면 상태에 기록하고 붙은 화면 모두에 `session.size`를 보낸다. `out` 잠금 안에서 부른다.
    pub fn apply_resize(&self, core: &Core, out: &mut ViewState, size: Resize) {
        let Some((cols, rows)) = size else { return };
        if let Err(e) = self.handle.resize(cols, rows) {
            tracing::warn!(session = self.sid, "PTY 크기를 바꾸지 못했다: {e}");
            return;
        }
        out.sized((cols, rows));
        for h in out.viewers() {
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

    /// 크기 요청(`session.resize`·`session.focus`)의 결과를 알린다. 바꿨으면 모든 화면에, 바꾸지 않았으면 보낸 화면에만 지금
    /// 크기를 보낸다 — 자기가 주인이라 여겨 창 크기로 먼저 그린 화면이 틀렸으면 이것으로 돌아온다(spec/03 7.3절).
    pub fn answer_size(&self, core: &Core, out: &mut ViewState, host: &str, size: Resize) {
        let before = out.size();
        self.apply_resize(core, out, size);
        if out.size() != before {
            return;
        }
        let (cols, rows) = out.size();
        core.emit_to(
            host,
            Event::SessionSize(SessionSizeParams {
                session_id: self.sid.clone(),
                cols,
                rows,
            }),
        );
    }

    /// 끝난 뒤 붙었던 화면에 `session.exit`을 보낸다.
    pub fn emit_exit(&self, core: &Core, viewers: &[HostId], code: i32, spontaneous: bool) {
        for h in viewers {
            core.emit_to(
                h,
                Event::SessionExit(SessionExitParams {
                    session_id: self.sid.clone(),
                    code,
                    spontaneous,
                }),
            );
        }
    }
}

/// PTY 출력을 붙은 화면에 흘린다. 이 구독이 밀려 끊기면 놓친 자리부터 다시 받고, 그 자리를 더는 들고 있지 않으면
/// 붙은 화면 모두에 `session.resync`를 보내고 지금 자리부터 받는다. 다시 받기가 실패하면 세션이 끝날 때까지 다시 해 본다.
/// 구독이 닫히면(프로세스가 끝나 남은 출력을 다 받았다) 멈추고 끝났다고 알린다(`wait_pumped`).
pub(crate) async fn pump(core: WeakCore, live: Arc<Live>) {
    struct Done(Arc<Live>);
    impl Drop for Done {
        fn drop(&mut self) {
            self.0.pumped.send_replace(true);
        }
    }
    let _done = Done(live.clone());
    let mut from = 0u64;
    loop {
        let mut sub = match live.handle.subscribe(from) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(session = live.sid, "출력을 이어 받지 못했다: {e}");
                if live.is_ended() {
                    return;
                }
                let Some(c) = core.upgrade() else { return };
                live.resync_all(&c);
                from = live.handle.snapshot().seq;
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                continue;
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
