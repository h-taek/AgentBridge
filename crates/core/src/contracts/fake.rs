//! 시험용 가짜 구현. 아무도 넘기지 않은 자리를 core가 뜰 때 이것들의 빈 값으로 채운다.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use tokio::sync::watch;

use super::*;

// ─── PTY ───

/// 띄운 계획을 적어 두고 `FakePtyHandle`을 돌려준다.
#[derive(Default)]
pub struct FakePtyHost {
    pub spawns: Mutex<Vec<SpawnPlan>>,
    pub handles: Mutex<Vec<Arc<FakePtyHandle>>>,
    /// 참이면 `spawn`이 실패한다.
    pub fail_spawn: Mutex<bool>,
    /// `screen_text_from_replay`가 돌려줄 글.
    pub replay_screen: Mutex<String>,
}

impl PtyHost for FakePtyHost {
    fn spawn(&self, plan: SpawnPlan) -> Result<Arc<dyn PtyHandle>, CoreError> {
        if *self.fail_spawn.lock().expect("fake") {
            return Err(CoreError::failed("가짜 PTY 띄우기 실패"));
        }
        let h = Arc::new(FakePtyHandle::new(plan.cols, plan.rows));
        self.spawns.lock().expect("fake").push(plan);
        self.handles.lock().expect("fake").push(h.clone());
        Ok(h)
    }

    fn screen_text_from_replay(&self, _replay_dir: &Path) -> Result<String, CoreError> {
        Ok(self.replay_screen.lock().expect("fake").clone())
    }
}

struct FakePtyState {
    seq: u64,
    /// 지금까지의 출력 전부(가짜 snapshot).
    screen: Vec<u8>,
    backlog: Vec<OutputChunk>,
    written: Vec<u8>,
    size: (u16, u16),
    subscribers: Vec<OutputSender>,
    last_output_at: Option<SystemTime>,
    terminated: bool,
    replay_closed: bool,
}

/// 시험이 `emit`으로 출력을 흘리고 `exit`로 끝낸다. 쓴 입력은 `written`으로 본다.
pub struct FakePtyHandle {
    state: Mutex<FakePtyState>,
    exit_tx: watch::Sender<Option<ExitInfo>>,
    pid: u32,
}

impl FakePtyHandle {
    pub fn new(cols: u16, rows: u16) -> FakePtyHandle {
        static NEXT_PID: AtomicU32 = AtomicU32::new(90_000);
        let (exit_tx, _) = watch::channel(None);
        FakePtyHandle {
            state: Mutex::new(FakePtyState {
                seq: 0,
                screen: vec![],
                backlog: vec![],
                written: vec![],
                size: (cols, rows),
                subscribers: vec![],
                last_output_at: None,
                terminated: false,
                replay_closed: false,
            }),
            exit_tx,
            pid: NEXT_PID.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// 출력 한 덩어리를 흘린다. 붙은 구독자 모두가 받는다.
    pub fn emit(&self, data: &[u8]) -> u64 {
        let mut s = self.state.lock().expect("fake");
        s.seq += 1;
        let chunk = OutputChunk {
            seq: s.seq,
            data: data.to_vec(),
        };
        s.screen.extend_from_slice(data);
        s.backlog.push(chunk.clone());
        s.last_output_at = Some(SystemTime::now());
        s.subscribers.retain(|tx| tx.send(chunk.clone()));
        s.seq
    }

    /// 프로세스가 스스로 끝난다.
    /// 프로세스가 스스로 끝난다. 기다리는 쪽이 없어도 종료 상태는 남는다.
    pub fn exit(&self, code: i32) {
        // 종료 상태와 구독자 비우기를 같은 잠금 안에서 한다(`subscribe`가 그 사이에 끼지 않게).
        let mut s = self.state.lock().expect("fake");
        self.exit_tx.send_if_modified(|v| {
            if v.is_none() {
                *v = Some(ExitInfo { code });
                true
            } else {
                false
            }
        });
        s.subscribers.clear();
    }

    pub fn was_replay_closed(&self) -> bool {
        self.state.lock().expect("fake").replay_closed
    }

    pub fn written(&self) -> Vec<u8> {
        self.state.lock().expect("fake").written.clone()
    }

    pub fn was_terminated(&self) -> bool {
        self.state.lock().expect("fake").terminated
    }

    fn wait_exit(&self) -> BoxFuture<'static, ExitInfo> {
        let mut rx = self.exit_tx.subscribe();
        Box::pin(async move {
            loop {
                if let Some(e) = *rx.borrow_and_update() {
                    return e;
                }
                if rx.changed().await.is_err() {
                    return ExitInfo { code: 1 };
                }
            }
        })
    }
}

impl PtyHandle for FakePtyHandle {
    fn pid(&self) -> u32 {
        self.pid
    }
    fn write(&self, data: &[u8]) -> Result<(), CoreError> {
        self.state
            .lock()
            .expect("fake")
            .written
            .extend_from_slice(data);
        Ok(())
    }
    fn resize(&self, cols: u16, rows: u16) -> Result<(), CoreError> {
        self.state.lock().expect("fake").size = (cols, rows);
        Ok(())
    }
    fn size(&self) -> (u16, u16) {
        self.state.lock().expect("fake").size
    }
    fn snapshot(&self) -> PtySnapshot {
        let s = self.state.lock().expect("fake");
        PtySnapshot {
            seq: s.seq,
            data: s.screen.clone(),
        }
    }
    fn subscribe(&self, from_seq: u64) -> Result<OutputSubscription, CoreError> {
        let (tx, rx) = OutputSubscription::channel(SUBSCRIPTION_CHUNKS);
        let mut s = self.state.lock().expect("fake");
        let alive = s
            .backlog
            .iter()
            .filter(|c| c.seq > from_seq)
            .all(|c| tx.send(c.clone()));
        if alive && self.exit_tx.borrow().is_none() {
            s.subscribers.push(tx);
        }
        Ok(rx)
    }
    fn close_replay(&self) -> BoxFuture<'static, Result<(), CoreError>> {
        self.state.lock().expect("fake").replay_closed = true;
        Box::pin(async { Ok(()) })
    }
    fn terminate(&self) -> BoxFuture<'static, ExitInfo> {
        let wait = self.wait_exit();
        self.state.lock().expect("fake").terminated = true;
        self.exit(128 + libc::SIGTERM);
        wait
    }
    fn wait(&self) -> BoxFuture<'static, ExitInfo> {
        self.wait_exit()
    }
    fn screen_text(&self) -> String {
        String::from_utf8_lossy(&self.state.lock().expect("fake").screen).into_owned()
    }
    fn last_output_at(&self) -> Option<SystemTime> {
        self.state.lock().expect("fake").last_output_at
    }
}

// ─── 턴 기록 ───

/// 부른 순서대로 `"started <sid>"`·`"ended <sid> <event>"`·`"session_ended <sid>"`를 적는다.
#[derive(Default)]
pub struct FakeTurnEvents {
    pub calls: Mutex<Vec<String>>,
}

impl TurnEvents for FakeTurnEvents {
    fn turn_started(
        &self,
        _core: Core,
        t: TurnTarget,
    ) -> BoxFuture<'static, Result<(), CoreError>> {
        self.calls
            .lock()
            .expect("fake")
            .push(format!("started {}", t.session_id));
        Box::pin(async { Ok(()) })
    }
    fn turn_ended(
        &self,
        _core: Core,
        t: TurnTarget,
        s: TurnSignal,
    ) -> BoxFuture<'static, Result<(), CoreError>> {
        self.calls
            .lock()
            .expect("fake")
            .push(format!("ended {} {}", t.session_id, s.event));
        Box::pin(async { Ok(()) })
    }
    fn session_ended(
        &self,
        _core: Core,
        t: TurnTarget,
    ) -> BoxFuture<'static, Result<(), CoreError>> {
        self.calls
            .lock()
            .expect("fake")
            .push(format!("session_ended {}", t.session_id));
        Box::pin(async { Ok(()) })
    }
}

// ─── 압축 ───

#[derive(Default)]
pub struct FakeCompactionTrigger {
    pub checked: Mutex<Vec<String>>,
}

impl CompactionTrigger for FakeCompactionTrigger {
    fn check(&self, _core: Core, workspace_id: String) {
        self.checked.lock().expect("fake").push(workspace_id);
    }
}

// ─── 서브 ───

#[derive(Default)]
pub struct FakeSubagentOps {
    /// 메인 세션 id → 서브 id들.
    pub subs: Mutex<HashMap<String, Vec<String>>>,
    pub cleaned: Mutex<Vec<String>>,
}

impl SubagentOps for FakeSubagentOps {
    fn cleanup(
        &self,
        _core: Core,
        _ws: String,
        session_id: String,
    ) -> BoxFuture<'static, Result<Vec<crate::protocol::SubReceipt>, CoreError>> {
        self.cleaned.lock().expect("fake").push(session_id.clone());
        Box::pin(async move {
            Ok(vec![crate::protocol::SubReceipt {
                name: session_id.clone(),
                isolated: false,
                ok: true,
                text: format!("{session_id}을 정리했다."),
                branch: None,
                sha: None,
            }])
        })
    }
    fn subs_of(
        &self,
        _core: Core,
        _ws: String,
        main: String,
    ) -> BoxFuture<'static, Result<Vec<String>, CoreError>> {
        let v = self
            .subs
            .lock()
            .expect("fake")
            .get(&main)
            .cloned()
            .unwrap_or_default();
        Box::pin(async move { Ok(v) })
    }
}

// ─── 도는 세션 ───

#[derive(Default)]
pub struct FakeRunningSessions {
    pub sessions: Mutex<Vec<RunningSession>>,
}

impl RunningSessions for FakeRunningSessions {
    fn list(&self) -> Vec<RunningSession> {
        self.sessions.lock().expect("fake").clone()
    }
}

// ─── 사용량 ───

#[derive(Default)]
pub struct FakeUsageView {
    pub exhausted: Mutex<HashSet<Harness>>,
}

impl UsageView for FakeUsageView {
    fn is_exhausted(&self, harness: Harness, _now: SystemTime) -> bool {
        self.exhausted.lock().expect("fake").contains(&harness)
    }
}

// ─── 세션 명부 ───

/// `all`이면 모든 세션이 있다고 답한다. 아니면 `known`에 든 (워크스페이스, 세션)만.
#[derive(Default)]
pub struct FakeSessionDirectory {
    pub all: bool,
    pub known: Mutex<HashSet<(String, String)>>,
}

impl FakeSessionDirectory {
    pub fn all_exist() -> FakeSessionDirectory {
        FakeSessionDirectory {
            all: true,
            known: Mutex::default(),
        }
    }
}

impl SessionDirectory for FakeSessionDirectory {
    fn exists(
        &self,
        _core: Core,
        workspace_id: String,
        session_id: String,
    ) -> BoxFuture<'static, bool> {
        let yes = self.all
            || self
                .known
                .lock()
                .expect("fake")
                .contains(&(workspace_id, session_id));
        Box::pin(async move { yes })
    }
}

// ─── 붙은 화면 ───

#[derive(Default)]
pub struct FakeViewerLookup {
    pub viewers: Mutex<HashMap<String, Vec<HostId>>>,
}

impl ViewerLookup for FakeViewerLookup {
    fn viewers(&self, session_id: &str) -> Vec<HostId> {
        self.viewers
            .lock()
            .expect("fake")
            .get(session_id)
            .cloned()
            .unwrap_or_default()
    }
}

// ─── 세션 수명 ───

/// 만든 세션을 `s1`·`s2`…로 적어 두고, 끝낸 세션과 붙을 화면 예약을 기록한다.
#[derive(Default)]
pub struct FakeSessionLifecycle {
    pub created: Mutex<Vec<NewSession>>,
    pub closed: Mutex<Vec<String>>,
    pub reserved: Mutex<Vec<(String, Vec<HostId>)>>,
}

impl SessionLifecycle for FakeSessionLifecycle {
    fn create(
        &self,
        _core: Core,
        req: NewSession,
    ) -> BoxFuture<'static, Result<CreatedSession, CoreError>> {
        let mut c = self.created.lock().expect("fake");
        c.push(req);
        let id = format!("s{}", c.len());
        Box::pin(async move {
            Ok(CreatedSession {
                session_id: id,
                model_session_id: None,
            })
        })
    }
    fn reopen(
        &self,
        _core: Core,
        _session_id: String,
        _prompt: String,
        _hosts: Vec<HostId>,
    ) -> BoxFuture<'static, Result<Reopened, CoreError>> {
        Box::pin(async { Ok(Reopened::Continued) })
    }
    fn close(&self, _core: Core, session_id: String) -> BoxFuture<'static, Result<(), CoreError>> {
        self.closed.lock().expect("fake").push(session_id);
        Box::pin(async { Ok(()) })
    }
    fn close_in_lane(
        &self,
        core: Core,
        session_id: String,
    ) -> BoxFuture<'static, Result<(), CoreError>> {
        self.close(core, session_id)
    }
    fn reserve_viewers(&self, _core: Core, session_id: String, hosts: Vec<HostId>) {
        self.reserved
            .lock()
            .expect("fake")
            .push((session_id, hosts));
    }
    fn size_of(&self, _session_id: &str) -> Option<(u16, u16)> {
        None
    }
}

// ─── 세션 이름 ───

#[derive(Default)]
pub struct FakeSessionNames {
    pub refreshed: Mutex<Vec<String>>,
}

impl SessionNames for FakeSessionNames {
    fn refresh(&self, _core: Core, _ws: String, session_id: String) -> BoxFuture<'static, ()> {
        self.refreshed.lock().expect("fake").push(session_id);
        Box::pin(async {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함(검토 11): 구독자가 없을 때 끝난 종료 상태를 잃어, 뒤늦게 기다리는 쪽이 멈춘다.
    #[tokio::test]
    async fn exit_is_kept_without_waiters() {
        let h = FakePtyHandle::new(80, 24);
        h.exit(3);
        let e = tokio::time::timeout(std::time::Duration::from_secs(1), h.wait())
            .await
            .expect("wait가 멈췄다");
        assert_eq!(e.code, 3);
    }
}
