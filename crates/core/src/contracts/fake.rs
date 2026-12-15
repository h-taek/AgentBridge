//! 시험용 가짜 구현. 아무도 넘기지 않은 자리를 core가 뜰 때 이것들의 빈 값으로 채운다.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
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
    subscribers: Vec<UnboundedSender<OutputChunk>>,
    last_output_at: Option<SystemTime>,
    terminated: bool,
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
            }),
            exit_tx,
            pid: NEXT_PID.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// 출력 한 덩어리를 흘린다. 붙은 구독자 모두가 받는다.
    pub fn emit(&self, data: &[u8]) -> u64 {
        let mut s = self.state.lock().expect("fake");
        s.seq += 1;
        let chunk = OutputChunk { seq: s.seq, data: data.to_vec() };
        s.screen.extend_from_slice(data);
        s.backlog.push(chunk.clone());
        s.last_output_at = Some(SystemTime::now());
        s.subscribers.retain(|tx| tx.send(chunk.clone()).is_ok());
        s.seq
    }

    /// 프로세스가 스스로 끝난다.
    pub fn exit(&self, code: i32) {
        self.state.lock().expect("fake").subscribers.clear();
        let _ = self.exit_tx.send(Some(ExitInfo { code }));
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
        self.state.lock().expect("fake").written.extend_from_slice(data);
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
        PtySnapshot { seq: s.seq, data: s.screen.clone() }
    }
    fn subscribe(&self, from_seq: u64) -> Result<UnboundedReceiver<OutputChunk>, CoreError> {
        let (tx, rx) = unbounded_channel();
        let mut s = self.state.lock().expect("fake");
        for c in s.backlog.iter().filter(|c| c.seq > from_seq) {
            let _ = tx.send(c.clone());
        }
        if self.exit_tx.borrow().is_none() {
            s.subscribers.push(tx);
        }
        Ok(rx)
    }
    fn terminate(&self) -> BoxFuture<'static, ExitInfo> {
        self.state.lock().expect("fake").terminated = true;
        if self.exit_tx.borrow().is_none() {
            self.exit(128 + libc::SIGTERM);
        }
        self.wait_exit()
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
    fn turn_started(&self, _core: Core, t: TurnTarget) -> BoxFuture<'static, Result<(), CoreError>> {
        self.calls.lock().expect("fake").push(format!("started {}", t.session_id));
        Box::pin(async { Ok(()) })
    }
    fn turn_ended(&self, _core: Core, t: TurnTarget, s: TurnSignal) -> BoxFuture<'static, Result<(), CoreError>> {
        self.calls.lock().expect("fake").push(format!("ended {} {}", t.session_id, s.event));
        Box::pin(async { Ok(()) })
    }
    fn session_ended(&self, _core: Core, t: TurnTarget) -> BoxFuture<'static, Result<(), CoreError>> {
        self.calls.lock().expect("fake").push(format!("session_ended {}", t.session_id));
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
    fn cleanup(&self, _core: Core, _ws: String, session_id: String) -> BoxFuture<'static, Result<(), CoreError>> {
        self.cleaned.lock().expect("fake").push(session_id);
        Box::pin(async { Ok(()) })
    }
    fn subs_of(&self, _core: Core, _ws: String, main: String) -> BoxFuture<'static, Result<Vec<String>, CoreError>> {
        let v = self.subs.lock().expect("fake").get(&main).cloned().unwrap_or_default();
        Box::pin(async move { Ok(v) })
    }
}

// ─── 도는 세션 ───

#[derive(Default)]
pub struct FakeRunningSessions {
    pub sessions: Mutex<Vec<RunningSession>>,
}

impl FakeRunningSessions {
    /// 도는 세션 `n`개(이름은 `s1`…).
    pub fn with_count(n: u32) -> FakeRunningSessions {
        let v = (1..=n).map(|i| RunningSession { workspace_id: "ws".into(), session_id: format!("s{i}") }).collect();
        FakeRunningSessions { sessions: Mutex::new(v) }
    }
}

impl RunningSessions for FakeRunningSessions {
    fn count(&self) -> u32 {
        self.sessions.lock().expect("fake").len() as u32
    }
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
        FakeSessionDirectory { all: true, known: Mutex::default() }
    }
}

impl SessionDirectory for FakeSessionDirectory {
    fn exists(&self, _core: Core, workspace_id: String, session_id: String) -> BoxFuture<'static, bool> {
        let yes = self.all || self.known.lock().expect("fake").contains(&(workspace_id, session_id));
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
        self.viewers.lock().expect("fake").get(session_id).cloned().unwrap_or_default()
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
