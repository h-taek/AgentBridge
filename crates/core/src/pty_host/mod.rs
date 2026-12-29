//! `PtyHost`·`PtyHandle` 구현: PTY 띄우기, 출력 → `replay.log`·가상 터미널·seq, 입력, 크기, 종료 순서(spec/03 3.4·7.4절).
//!
//! 주인: B3-1.
//!
//! 스레드 넷이 PTY 하나를 맡는다.
//! - 읽기: master fd 복제본을 `poll`로 읽어 제어 문자열·UTF-8 경계로 자른 덩어리(`chunker`)를 `replay.log` 기록 대기열·
//!   seq를 매긴 가상 터미널·구독자에 차례로 넣는다. 덜 끝난 꼬리는 다음 읽기와 합치고, 50ms 안에 다음 읽기가 없으면 그대로 넘긴다.
//! - 기록: 대기열의 덩어리를 받은 순서대로 `replay.log`에 쓴다. 디스크가 느려도 읽기가 막히지 않게 따로 돌고, 대기열이
//!   한도(`REPLAY_BUFFER_LIMIT`)를 넘으면 그때만 읽기가 기다린다.
//! - 쓰기: 입력을 받은 순서대로 PTY에 쓴다. 자식이 입력을 안 읽어 PTY 입력 버퍼가 차도 부른 쪽은 막히지 않는다.
//!   portable-pty의 writer는 버릴 때 자식에게 줄바꿈과 EOF를 보내므로 쓰지 않고 fd에 직접 쓴다.
//! - 기다림: 자식이 끝나기를 회수 없이 기다린 뒤, 신호 잠금 안에서 회수한다. 신호는 같은 잠금 안에서 회수 전에만 보내므로
//!   회수된 pid(다른 프로세스가 다시 받을 수 있는 번호)에 신호가 가지 않는다.
//! - 종료 알림(`wait`)은 회수와 출력 읽기 끝(남은 출력을 다 읽고 구독을 닫음)이 둘 다 된 뒤에 나간다. 그래서 `wait` 뒤의
//!   `close_replay`·`session.exit`가 마지막 출력보다 앞서지 않는다.
//!
//! 끝내기는 portable-pty의 `kill()`(SIGHUP)을 쓰지 않고 자식 pid에 SIGTERM → 3초 → SIGKILL을 보낸다(plan 2절).
//! core가 비정상으로 죽으면 master fd가 닫혀 커널이 자식에게 SIGHUP을 보낸다.

mod chunker;

use std::collections::VecDeque;
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime};

use portable_pty::{CommandBuilder, MasterPty, PtySize};
use tokio::sync::watch;

use crate::contracts::{
    ExitInfo, OutputChunk, OutputSender, OutputSubscription, PtyHandle, PtyHost, PtySnapshot,
    SUBSCRIPTION_CHUNKS, SpawnPlan,
};
use crate::error::CoreError;
use crate::registry::{BoxFuture, Registry};
use crate::screen::{self, REPLAY_LOG, VirtualTerminal};

use chunker::Chunker;

pub fn register(r: &mut Registry) {
    r.provide_pty_host(Arc::new(PortablePtyHost));
}

/// 덜 끝난 꼬리를 그대로 넘기기까지 기다리는 시간(마지막 읽기부터).
const FLUSH_AFTER: Duration = Duration::from_millis(50);
/// 끝나지 않는 제어 문자열(깨진 출력)이 쌓이는 상한. 넘으면 그대로 넘긴다.
const MAX_PENDING: usize = 64 * 1024;
/// 자식이 끝난 뒤 남은 출력을 기다리는 조용한 시간. 손주 프로세스가 PTY를 쥐고 있어도 읽기가 끝나게 한다.
const EXIT_DRAIN: Duration = Duration::from_millis(100);
/// 자식이 끝난 뒤 남은 출력을 읽는 상한. 손주가 쉬지 않고 써도 `wait`가 풀리게 한다.
const EXIT_DRAIN_MAX: Duration = Duration::from_secs(1);
/// 할 일이 없을 때 읽기 스레드가 멈춤 표시를 보는 간격.
const IDLE_POLL: Duration = Duration::from_millis(200);
/// SIGTERM 뒤 SIGKILL까지(spec/03 7.4절).
const TERM_GRACE: Duration = Duration::from_secs(3);
/// `close_replay`가 기록 대기열을 다 쓰고 fsync하기를 기다리는 상한. 디스크가 멈춰도 세션 종료(SIGTERM)가 이만큼보다 늦어지지 않는다.
const REPLAY_CLOSE_WAIT: Duration = Duration::from_secs(3);
/// 새 구독이 따라잡을 수 있게 들고 있는 지난 덩어리 수.
const BACKLOG_CHUNKS: usize = SUBSCRIPTION_CHUNKS;
/// `replay.log` 기록 대기열이 들고 있는 바이트 상한. 디스크가 막힌 동안 이만큼은 읽기가 기다리지 않고, 넘으면 기록이 따라올 때까지 기다린다.
const REPLAY_BUFFER_LIMIT: usize = 4 * 1024 * 1024;
/// 띄우기 직전에 지우는 턴 시작 표시(spec/03 7.1절 3단계). 새 PTY는 턴이 진행 중이지 않은 상태에서 시작한다.
const TURN_START: &str = "turn-start.json";

/// portable-pty로 `/bin/zsh -lc "exec <program> <args>"`를 띄운다.
pub struct PortablePtyHost;

impl PtyHost for PortablePtyHost {
    fn spawn(&self, plan: SpawnPlan) -> Result<Arc<dyn PtyHandle>, CoreError> {
        Ok(PtyProcess::spawn(plan)?)
    }

    fn screen_text_from_replay(&self, replay_dir: &Path) -> Result<String, CoreError> {
        Ok(screen::render_replay(replay_dir)?
            .map(|s| s.text)
            .unwrap_or_default())
    }
}

/// 출력 쪽 상태. 덩어리 하나를 넣는 일(seq·가상 터미널·지난 덩어리·구독자)과 스냅숏·구독 시작이 이 잠금
/// 하나로 줄을 서므로, 스냅숏의 seq와 내용이 늘 맞고 구독은 빈틈·겹침 없이 이어진다.
struct OutState {
    seq: u64,
    term: VirtualTerminal,
    size: (u16, u16),
    backlog: VecDeque<OutputChunk>,
    subscribers: Vec<OutputSender>,
    last_output_at: Option<SystemTime>,
    /// 읽기가 끝나 더 오지 않는다.
    closed: bool,
}

struct Shared {
    pid: libc::pid_t,
    out: Mutex<OutState>,
    /// `replay.log` 기록. 쓰기는 기록 스레드가 하므로 디스크가 느려도 읽기와 `out` 잠금(스냅숏·구독·크기)이 막히지 않는다.
    /// 넣는 쪽은 읽기 스레드 하나라 순서는 그대로이고, 닫으면(`close_replay`) 이후 출력은 기록하지 않는다. 기록이 없으면 비어 있다.
    replay: Option<ReplayLog>,
    exit_tx: watch::Sender<Option<ExitInfo>>,
    /// 회수했으면 참. 신호는 이 잠금 안에서 회수 전에만 보낸다.
    reaped: Mutex<bool>,
    /// 자식이 끝났다(회수 전에도 참이 될 수 있다).
    exited: AtomicBool,
    /// 종료 알림의 두 조건: 회수한 종료 코드와 출력 읽기 끝.
    finish: Mutex<Finish>,
}

#[derive(Default)]
struct Finish {
    code: Option<i32>,
    output_done: bool,
}

impl Shared {
    fn deliver(&self, data: Vec<u8>) {
        if let Some(log) = &self.replay {
            log.push(&data);
        }
        let mut s = self.out_state();
        s.seq += 1;
        let chunk = OutputChunk { seq: s.seq, data };
        s.term.feed(&chunk.data);
        s.last_output_at = Some(SystemTime::now());
        s.subscribers.retain(|tx| tx.send(chunk.clone()));
        if s.backlog.len() == BACKLOG_CHUNKS {
            s.backlog.pop_front();
        }
        s.backlog.push_back(chunk);
    }

    fn new(pid: libc::pid_t, cols: u16, rows: u16, replay: Option<(File, PathBuf)>) -> Shared {
        let (exit_tx, _) = watch::channel(None);
        Shared {
            pid,
            out: Mutex::new(OutState {
                seq: 0,
                term: VirtualTerminal::new(cols, rows),
                size: (cols, rows),
                backlog: VecDeque::new(),
                subscribers: Vec::new(),
                last_output_at: None,
                closed: false,
            }),
            replay: replay
                .and_then(|(f, path)| ReplayLog::start_for(&path, f, REPLAY_BUFFER_LIMIT, pid)),
            exit_tx,
            reaped: Mutex::new(false),
            exited: AtomicBool::new(false),
            finish: Mutex::new(Finish::default()),
        }
    }

    /// 출력 쪽 상태. 읽기 스레드가 가상 터미널 안에서 패닉해 잠금이 오염돼도 다른 호출과 출력 끝 알림이 이어서 패닉하지 않게
    /// 오염을 무시하고 연다.
    fn out_state(&self) -> MutexGuard<'_, OutState> {
        self.out.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 읽기 스레드가 끝날 때: 구독을 닫고 종료 알림의 한 조건을 채운다.
    fn output_ended(&self) {
        {
            let mut s = self.out_state();
            s.closed = true;
            // 보내는 쪽을 버리면 받는 쪽은 남은 것을 다 받은 뒤 `Closed`를 받는다.
            s.subscribers.clear();
        }
        self.finish(|f| f.output_done = true);
    }

    /// 기다림 스레드가 자식을 회수했을 때.
    fn child_reaped(&self, code: i32) {
        self.finish(|f| f.code = Some(code));
    }

    /// 종료 알림은 자식을 회수했고 출력 읽기도 끝나(구독자에게 마지막 덩어리가 들어가고 구독이 닫힌 뒤) 둘 다일 때 낸다.
    /// 그래야 `wait` 뒤의 `close_replay`·`session.exit`가 마지막 출력보다 앞서지 않는다.
    fn finish(&self, update: impl FnOnce(&mut Finish)) {
        let mut f = self.finish.lock().unwrap_or_else(PoisonError::into_inner);
        update(&mut f);
        if let (Some(code), true) = (f.code, f.output_done) {
            self.exit_tx.send_replace(Some(ExitInfo { code }));
        }
    }

    /// 아직 회수하지 않았을 때만 신호를 보낸다.
    fn signal(&self, sig: libc::c_int) {
        let reaped = self.reaped.lock().expect("pty reap");
        if !*reaped {
            // SAFETY: 회수 전이라 pid는 아직 우리 자식(또는 좀비)이다.
            unsafe { libc::kill(self.pid, sig) };
        }
    }

    fn exit_info(&self) -> Option<ExitInfo> {
        *self.exit_tx.borrow()
    }

    fn wait_exit(&self) -> BoxFuture<'static, ExitInfo> {
        let mut rx = self.exit_tx.subscribe();
        Box::pin(async move {
            loop {
                if let Some(e) = *rx.borrow_and_update() {
                    return e;
                }
                if rx.changed().await.is_err() {
                    // 기다림 스레드가 사라졌다(있을 수 없는 일). 끝난 것으로 본다.
                    return ExitInfo { code: 1 };
                }
            }
        })
    }
}

/// `replay.log`에 쓰는 대상. 시험이 막히는 쓰기를 흉내 낼 수 있게 `File`에서 떼어 둔다.
trait ReplaySink: std::io::Write + Send + 'static {
    /// 디스크에 다 썼다는 보장까지.
    fn sync(&mut self) -> std::io::Result<()>;
}

impl ReplaySink for File {
    fn sync(&mut self) -> std::io::Result<()> {
        self.sync_data()
    }
}

/// `replay.log` 기록: 읽기 스레드가 넣은 덩어리를 받은 순서대로 기록 스레드가 쓴다. 대기열은 바이트 상한이 있다.
struct ReplayLog {
    inner: Arc<ReplayInner>,
}

struct ReplayInner {
    state: Mutex<ReplayState>,
    /// 기록 스레드가 끝났다(참). 닫는 쪽이 실행기 스레드를 막지 않고 기다리는 데 쓴다.
    done: watch::Sender<bool>,
    /// 대기열·종료·끝남이 바뀔 때마다 알린다(기록 스레드와 넣는 쪽, 닫는 쪽이 같이 쓴다).
    changed: Condvar,
    limit: usize,
}

#[derive(Default)]
struct ReplayState {
    queue: VecDeque<Vec<u8>>,
    /// 대기열 바이트와 지금 쓰는 덩어리의 바이트(다 쓴 뒤에 뺀다).
    queued: usize,
    /// 더 받지 않는다(닫았거나 쓰기가 실패했다).
    closed: bool,
    /// 기록 스레드가 남은 것을 다 쓰고 fsync까지 마쳤다.
    finished: bool,
    sync_error: Option<String>,
}

enum Push {
    Queued,
    /// 상한 때문에 지금은 못 넣는다.
    Full,
    /// 닫혀서 받지 않는다.
    Stopped,
}

impl ReplayLog {
    /// 같은 `replay.log`를 쓰던 앞 기록 스레드가 아직 살아 있으면(시한 안에 못 닫고 남은 것) 그것이 끝난 뒤에야 쓰기 시작한다.
    /// 그렇지 않으면 막혔던 옛 쓰기가 뒤늦게 풀릴 때 새 기록 사이에 끼어든다. 기다리는 동안 출력은 새 대기열에 쌓인다.
    fn start_for(
        path: &Path,
        sink: impl ReplaySink,
        limit: usize,
        pid: libc::pid_t,
    ) -> Option<ReplayLog> {
        static WRITERS: Mutex<Vec<(PathBuf, Weak<ReplayInner>)>> = Mutex::new(Vec::new());
        let mut writers = WRITERS.lock().unwrap_or_else(PoisonError::into_inner);
        // 이미 끝난 기록 스레드는 기록에서 뺀다. 스레드는 끝날 때까지 자기 `Arc`를 쥐고 있다.
        writers.retain(|(_, w)| w.strong_count() > 0);
        let predecessor = writers
            .iter()
            .position(|(p, _)| p == path)
            .and_then(|i| writers.swap_remove(i).1.upgrade());
        let log = Self::start(sink, limit, pid, predecessor)?;
        writers.push((path.to_owned(), Arc::downgrade(&log.inner)));
        Some(log)
    }

    /// 기록 스레드를 띄운다. 못 띄우면 기록 없이 간다(화면은 뜬다).
    fn start(
        sink: impl ReplaySink,
        limit: usize,
        pid: libc::pid_t,
        predecessor: Option<Arc<ReplayInner>>,
    ) -> Option<ReplayLog> {
        let inner = Arc::new(ReplayInner {
            state: Mutex::default(),
            done: watch::channel(false).0,
            changed: Condvar::new(),
            limit,
        });
        let writer = inner.clone();
        std::thread::Builder::new()
            .name(format!("pty-replay-{pid}"))
            .spawn(move || {
                if let Some(previous) = predecessor {
                    previous.wait_finished();
                }
                writer.run(sink, pid);
            })
            .map_err(|e| {
                tracing::warn!(
                    pid,
                    "replay.log 기록 스레드를 띄우지 못해 기록 없이 간다: {e}"
                )
            })
            .ok()?;
        Some(ReplayLog { inner })
    }

    /// 대기열에 넣는다. 상한을 넘게 되면 기록이 따라올 때까지 기다린다(그때만 읽기가 멈춘다).
    fn push(&self, data: &[u8]) {
        let mut st = self.inner.lock();
        loop {
            match self.inner.try_push_locked(&mut st, data) {
                Push::Queued | Push::Stopped => return,
                Push::Full => {
                    st = self
                        .inner
                        .changed
                        .wait(st)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }

    #[cfg(test)]
    fn try_push(&self, data: &[u8]) -> Push {
        self.inner.try_push_locked(&mut self.inner.lock(), data)
    }

    /// 이후 출력을 받지 않는다. 기다리지 않는다.
    fn begin_close(&self) {
        self.inner.lock().closed = true;
        self.inner.changed.notify_all();
    }

    /// 대기열을 다 쓰고 fsync할 때까지 기다린다. `begin_close` 뒤에 부른다. 실행기 스레드를 막지 않는다.
    async fn wait_closed(&self) -> Result<(), String> {
        let mut done = self.inner.done.subscribe();
        // 보내는 쪽이 `inner`에 있고 우리가 `inner`를 쥐고 있어 채널이 먼저 닫히지 않는다.
        let _ = done.wait_for(|finished| *finished).await;
        self.inner.lock().sync_error.take().map_or(Ok(()), Err)
    }
}

impl Drop for ReplayLog {
    /// 닫지 않고 버려져도 기록 스레드가 남은 것을 쓰고 끝나게 한다(기다리지 않는다).
    fn drop(&mut self) {
        self.begin_close();
    }
}

impl ReplayInner {
    fn lock(&self) -> MutexGuard<'_, ReplayState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 기록 스레드가 끝날 때까지 이 스레드를 막는다(다음 기록 스레드가 쓴다).
    fn wait_finished(&self) {
        let mut st = self.lock();
        while !st.finished {
            st = self
                .changed
                .wait(st)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn try_push_locked(&self, st: &mut ReplayState, data: &[u8]) -> Push {
        if st.closed {
            return Push::Stopped;
        }
        // 덩어리 하나가 상한보다 커도 대기열이 비었으면 받는다.
        if st.queued > 0 && st.queued + data.len() > self.limit {
            return Push::Full;
        }
        st.queued += data.len();
        st.queue.push_back(data.to_vec());
        self.changed.notify_all();
        Push::Queued
    }

    /// 기록 스레드 본체. 대기열이 비고 닫힐 때까지 받은 순서대로 쓰고, 끝에서 fsync한다. 패닉으로 풀려도 끝났음을 알린다.
    fn run(&self, mut sink: impl ReplaySink, pid: libc::pid_t) {
        struct Finish<'a>(&'a ReplayInner, Option<String>);
        impl Drop for Finish<'_> {
            fn drop(&mut self) {
                let mut st = self.0.lock();
                st.finished = true;
                st.sync_error = self.1.take();
                drop(st);
                self.0.done.send_replace(true);
                self.0.changed.notify_all();
            }
        }
        let mut finish = Finish(self, None);
        let mut failed = false;
        loop {
            let chunk = {
                let mut st = self.lock();
                loop {
                    if let Some(c) = st.queue.pop_front() {
                        break Some(c);
                    }
                    if st.closed {
                        break None;
                    }
                    st = self
                        .changed
                        .wait(st)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            let Some(chunk) = chunk else { break };
            if let Err(e) = sink.write_all(&chunk) {
                tracing::warn!(pid, "replay.log 쓰기 실패, 이 세션의 기록을 멈춘다: {e}");
                failed = true;
                // 닫는 쪽이 성공으로 오해하지 않게 결과로 남긴다(쓰다 만 기록은 뒤가 잘렸다).
                finish.1 = Some(format!("쓰기 실패로 기록이 중간에 멈췄다: {e}"));
            }
            let mut st = self.lock();
            st.queued -= chunk.len();
            if failed {
                // 더 쓰지 않는다. 기다리는 넣는 쪽이 풀리고 이후 출력은 버려진다.
                st.closed = true;
                st.queue.clear();
                st.queued = 0;
            }
            drop(st);
            self.changed.notify_all();
        }
        if !failed {
            finish.1 = sink.sync().err().map(|e| e.to_string());
        }
    }
}

/// 도는 PTY 하나.
pub struct PtyProcess {
    shared: Arc<Shared>,
    /// 크기 바꾸기를 이 잠금으로 줄 세운다(PTY 크기와 가상 터미널 크기가 같은 순서로 바뀌게).
    master: Mutex<Box<dyn MasterPty + Send>>,
    input: Mutex<Option<std::sync::mpsc::Sender<Vec<u8>>>>,
    stop: Arc<AtomicBool>,
    replay_dir: PathBuf,
}

impl PtyProcess {
    fn spawn(plan: SpawnPlan) -> Result<Arc<PtyProcess>, CoreError> {
        if plan.cols == 0 || plan.rows == 0 {
            return Err(CoreError::invalid("PTY 크기는 1 이상이다"));
        }
        if !plan.cwd.is_dir() {
            return Err(
                CoreError::failed(format!("작업 폴더가 없다: {}", plan.cwd.display())).with_text(
                    "session.no-folder",
                    [("path", plan.cwd.display().to_string())],
                ),
            );
        }
        // 띄우기 직전(spec/03 7.1절 3단계): 새 PTY는 턴이 진행 중이지 않은 상태에서 시작한다.
        match std::fs::remove_file(plan.replay_dir.join(TURN_START)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!("turn-start.json을 지우지 못했다: {e}"),
        }

        let pty = portable_pty::native_pty_system()
            .openpty(PtySize {
                rows: plan.rows,
                cols: plan.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| {
                CoreError::failed(format!("PTY를 열지 못했다: {e}"))
                    .with_text("session.start-failed", [("detail", e.to_string())])
            })?;
        let child = pty.slave.spawn_command(command(&plan)).map_err(|e| {
            CoreError::failed(format!("하니스를 띄우지 못했다: {e}"))
                .with_text("session.start-failed", [("detail", e.to_string())])
        })?;
        drop(pty.slave);
        let Some(pid) = child
            .process_id()
            .and_then(|p| libc::pid_t::try_from(p).ok())
        else {
            return Err(CoreError::failed("띄운 프로세스의 pid가 없다"));
        };
        // std `Child`는 버려도 기다리거나 죽이지 않는다. 회수는 아래 기다림 스레드가 한다.
        drop(child);

        // 여기부터 실패하면 띄운 자식을 죽이고 회수한 뒤 돌려준다.
        let fds = pty
            .master
            .as_raw_fd()
            .ok_or_else(|| std::io::Error::other("master fd가 없다"))
            .and_then(|fd| Ok((dup_fd(fd)?, dup_fd(fd)?)));
        let (read_fd, write_fd) = match fds {
            Ok(fds) => fds,
            Err(e) => {
                kill_and_reap(pid);
                return Err(CoreError::failed(format!("PTY fd를 복제하지 못했다: {e}")));
            }
        };
        let replay = open_replay(&plan);

        let shared = Arc::new(Shared::new(pid, plan.cols, plan.rows, replay));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_err =
            |e: std::io::Error| CoreError::failed(format!("스레드를 띄우지 못했다: {e}"));

        {
            let shared = shared.clone();
            if let Err(e) = std::thread::Builder::new()
                .name(format!("pty-wait-{pid}"))
                .spawn(move || wait_child(&shared))
            {
                kill_and_reap(pid);
                return Err(thread_err(e));
            }
        }
        // 기다림 스레드가 떴으니, 이 뒤의 실패는 SIGKILL만 보내면 그 스레드가 회수한다.
        {
            let reader = shared.clone();
            let stop = stop.clone();
            if let Err(e) = std::thread::Builder::new()
                .name(format!("pty-read-{pid}"))
                .spawn(move || {
                    read_output(&read_fd, &reader, &stop, |data| reader.deliver(data));
                })
            {
                shared.signal(libc::SIGKILL);
                return Err(thread_err(e));
            }
        }
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        if let Err(e) = std::thread::Builder::new()
            .name(format!("pty-write-{pid}"))
            .spawn(move || {
                for data in rx {
                    if let Err(e) = write_all_fd(write_fd.as_raw_fd(), &data) {
                        tracing::debug!(pid, "PTY 입력 쓰기 실패, 입력을 멈춘다: {e}");
                        break;
                    }
                }
            })
        {
            stop.store(true, Ordering::SeqCst);
            shared.signal(libc::SIGKILL);
            return Err(thread_err(e));
        }

        Ok(Arc::new(PtyProcess {
            shared,
            master: Mutex::new(pty.master),
            input: Mutex::new(Some(tx)),
            stop,
            replay_dir: plan.replay_dir,
        }))
    }
}

impl Drop for PtyProcess {
    fn drop(&mut self) {
        // 읽기·쓰기 스레드가 자기 fd를 닫고 끝나게 한다. master가 모두 닫히면 남은 프로세스는 SIGHUP을 받는다.
        self.stop.store(true, Ordering::SeqCst);
        self.input.lock().expect("pty input").take();
    }
}

impl PtyHandle for PtyProcess {
    fn pid(&self) -> u32 {
        u32::try_from(self.shared.pid).unwrap_or_default()
    }

    fn write(&self, data: &[u8]) -> Result<(), CoreError> {
        let input = self.input.lock().expect("pty input");
        let ok = input
            .as_ref()
            .is_some_and(|tx| tx.send(data.to_vec()).is_ok());
        if ok {
            Ok(())
        } else {
            Err(CoreError::failed("PTY가 끝나 입력을 받지 않는다"))
        }
    }

    fn resize(&self, cols: u16, rows: u16) -> Result<(), CoreError> {
        if cols == 0 || rows == 0 {
            return Err(CoreError::invalid("PTY 크기는 1 이상이다"));
        }
        let master = self.master.lock().expect("pty master");
        master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| CoreError::failed(format!("PTY 크기를 바꾸지 못했다: {e}")))?;
        {
            let mut s = self.shared.out_state();
            s.term.resize(cols, rows);
            s.size = (cols, rows);
        }
        if let Err(e) = screen::write_replay_size(&self.replay_dir, cols, rows) {
            tracing::warn!(pid = self.shared.pid, "replay-size.json 쓰기 실패: {e}");
        }
        Ok(())
    }

    fn size(&self) -> (u16, u16) {
        self.shared.out_state().size
    }

    fn snapshot(&self) -> PtySnapshot {
        let s = self.shared.out_state();
        PtySnapshot {
            seq: s.seq,
            data: s.term.snapshot(),
        }
    }

    fn subscribe(&self, from_seq: u64) -> Result<OutputSubscription, CoreError> {
        let mut s = self.shared.out_state();
        if from_seq > s.seq {
            return Err(CoreError::invalid(format!(
                "아직 없는 seq다: {from_seq} > {}",
                s.seq
            )));
        }
        let oldest = s.backlog.front().map_or(s.seq + 1, |c| c.seq);
        if from_seq + 1 < oldest {
            return Err(CoreError::failed(format!(
                "seq {}부터는 더 들고 있지 않다(가장 오래된 것 {oldest})",
                from_seq + 1
            )));
        }
        let (tx, rx) = OutputSubscription::channel(SUBSCRIPTION_CHUNKS);
        let alive = s
            .backlog
            .iter()
            .filter(|c| c.seq > from_seq)
            .all(|c| tx.send(c.clone()));
        if alive && !s.closed {
            s.subscribers.push(tx);
        }
        Ok(rx)
    }

    fn close_replay(&self) -> BoxFuture<'static, Result<(), CoreError>> {
        // 지금부터 이후 출력은 기록하지 않는다(대기열에 이미 든 것은 다 쓴다). 기록이 끝나기를 기다리는 일은 디스크를 기다리지만
        // 기록 스레드의 끝 알림을 비동기로 받으므로 실행기 스레드도, 대기용 스레드도 막지 않는다.
        if let Some(log) = &self.shared.replay {
            log.begin_close();
        }
        let shared = self.shared.clone();
        Box::pin(async move {
            let Some(log) = &shared.replay else {
                return Ok(());
            };
            // 디스크가 멈춘 채면 기록 스레드가 끝나지 않는다. 시한이 지나면 기다리기를 멈추고(기록 스레드는 남은 것을 계속 쓰고,
            // 같은 세션을 다시 열면 새 기록은 그것이 끝난 뒤에야 쓴다) 호출자가 다음 단계(SIGTERM)로 간다.
            match tokio::time::timeout(REPLAY_CLOSE_WAIT, log.wait_closed()).await {
                Ok(r) => r.map_err(|e| {
                    CoreError::failed(format!("replay.log를 디스크에 쓰지 못했다: {e}"))
                }),
                Err(_) => Err(CoreError::failed(format!(
                    "replay.log를 {}초 안에 디스크에 쓰지 못했다(디스크가 멈춘 듯하다) — 기다리지 않고 끝낸다",
                    REPLAY_CLOSE_WAIT.as_secs()
                ))),
            }
        })
    }

    fn terminate(&self) -> BoxFuture<'static, ExitInfo> {
        let shared = self.shared.clone();
        Box::pin(async move {
            if let Some(e) = shared.exit_info() {
                return e;
            }
            shared.signal(libc::SIGTERM);
            match tokio::time::timeout(TERM_GRACE, shared.wait_exit()).await {
                Ok(e) => e,
                Err(_) => {
                    shared.signal(libc::SIGKILL);
                    shared.wait_exit().await
                }
            }
        })
    }

    fn wait(&self) -> BoxFuture<'static, ExitInfo> {
        self.shared.wait_exit()
    }

    fn screen_text(&self) -> String {
        self.shared.out_state().term.text()
    }

    fn last_output_at(&self) -> Option<SystemTime> {
        self.shared.out_state().last_output_at
    }
}

/// 띄운 뒤: 세션 폴더를 만들고 `replay-size.json`을 쓰고 `replay.log`를 덧붙이기로 연다.
/// 기록을 못 열어도 PTY는 그대로 둔다(화면은 뜬다).
fn open_replay(plan: &SpawnPlan) -> Option<(File, PathBuf)> {
    if let Err(e) = std::fs::create_dir_all(&plan.replay_dir) {
        tracing::warn!("세션 폴더를 만들지 못해 화면 기록 없이 띄운다: {e}");
        return None;
    }
    if let Err(e) = screen::write_replay_size(&plan.replay_dir, plan.cols, plan.rows) {
        tracing::warn!("replay-size.json 쓰기 실패: {e}");
    }
    let path = plan.replay_dir.join(REPLAY_LOG);
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| tracing::warn!("replay.log를 열지 못해 화면 기록 없이 띄운다: {e}"))
        .ok()
        .map(|file| (file, path))
}

/// 띄우기 뒤 단계가 실패했을 때: 자식을 죽이고 회수한다(좀비를 남기지 않는다).
fn kill_and_reap(pid: libc::pid_t) {
    // SAFETY: 아직 회수하지 않은 우리 자식이다.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    let mut status: libc::c_int = 0;
    // SAFETY: status는 쓸 수 있는 자리다.
    while unsafe { libc::waitpid(pid, &mut status, 0) } < 0
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
    {}
}

/// `/bin/zsh -lc "exec <program> <args>"`. 환경은 계획의 값으로 비우고 채운 뒤 글자·터미널 값을 덮는다(spec/03 7.1절).
fn command(plan: &SpawnPlan) -> CommandBuilder {
    let mut parts = vec![plan.program.to_string_lossy().into_owned()];
    parts.extend(plan.args.iter().cloned());
    let mut cmd = CommandBuilder::new("/bin/zsh");
    cmd.arg("-lc");
    cmd.arg(format!("exec {}", crate::shell::quote_command_line(&parts)));
    cmd.env_clear();
    for (k, v) in &plan.env {
        cmd.env(k, v);
    }
    for (k, v) in [
        ("LANG", "en_US.UTF-8"),
        ("LC_ALL", "en_US.UTF-8"),
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
    ] {
        cmd.env(k, v);
    }
    cmd.cwd(&plan.cwd);
    cmd
}

fn dup_fd(fd: RawFd) -> std::io::Result<OwnedFd> {
    // SAFETY: fd는 살아 있는 master fd다. 복제본은 close-on-exec로 연다(자식에 새지 않게).
    let new = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    if new < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: 방금 만든 fd라 다른 주인이 없다.
    Ok(unsafe { OwnedFd::from_raw_fd(new) })
}

/// 자식이 끝나기를 회수 없이 기다린 뒤, 신호 잠금 안에서 회수한다. 종료 알림은 읽기도 끝난 뒤에 나간다(`Shared::finish`).
fn wait_child(shared: &Shared) {
    let pid = shared.pid;
    loop {
        // SAFETY: 0으로 채운 siginfo_t는 올바른 값이다.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: info는 쓸 수 있는 자리다.
        let r = unsafe {
            libc::waitid(
                libc::P_PID,
                libc::id_t::try_from(pid).unwrap_or_default(),
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if r == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            break;
        }
    }
    shared.exited.store(true, Ordering::SeqCst);
    let code = {
        let mut reaped = shared.reaped.lock().expect("pty reap");
        let mut status: libc::c_int = 0;
        let r = loop {
            // SAFETY: status는 쓸 수 있는 자리다.
            let r = unsafe { libc::waitpid(pid, &mut status, 0) };
            if r >= 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                break r;
            }
        };
        *reaped = true;
        if r == pid {
            exit_code(status)
        } else {
            tracing::warn!(pid, "자식 종료 상태를 얻지 못했다");
            1
        }
    };
    shared.child_reaped(code);
}

/// 신호로 끝났으면 128 + 신호 번호.
fn exit_code(status: libc::c_int) -> i32 {
    if libc::WIFSIGNALED(status) {
        128 + libc::WTERMSIG(status)
    } else {
        libc::WEXITSTATUS(status)
    }
}

/// fd를 읽어 경계로 자른 덩어리를 `sink`에 넘긴다. 읽기가 끝나거나(EOF·EIO), 자식이 끝난 뒤 조용해지거나, `stop`이면 끝난다.
fn pump(fd: &OwnedFd, exited: &AtomicBool, stop: &AtomicBool, mut sink: impl FnMut(Vec<u8>)) {
    let mut chunker = Chunker::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut last_read = Instant::now();
    let mut exited_at: Option<Instant> = None;
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if exited.load(Ordering::SeqCst)
            && exited_at.get_or_insert_with(Instant::now).elapsed() >= EXIT_DRAIN_MAX
        {
            break;
        }
        let pending = chunker.pending_len() > 0;
        let timeout = if pending {
            FLUSH_AFTER.saturating_sub(last_read.elapsed())
        } else if exited.load(Ordering::SeqCst) {
            EXIT_DRAIN
        } else {
            IDLE_POLL
        };
        match poll_readable(fd.as_raw_fd(), timeout) {
            Ok(true) => {
                // SAFETY: buf는 쓸 수 있는 자리다.
                let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                if n < 0 {
                    let err = std::io::Error::last_os_error();
                    if matches!(err.raw_os_error(), Some(libc::EINTR | libc::EAGAIN)) {
                        continue;
                    }
                    // EIO: 자식 쪽이 모두 닫혔다.
                    break;
                }
                if n == 0 {
                    break;
                }
                last_read = Instant::now();
                let n = usize::try_from(n).unwrap_or_default();
                if let Some(unit) = chunker.push(&buf[..n]) {
                    sink(unit);
                }
                if chunker.pending_len() > MAX_PENDING
                    && let Some(rest) = chunker.take_pending()
                {
                    sink(rest);
                }
            }
            Ok(false) => {
                if pending {
                    if last_read.elapsed() >= FLUSH_AFTER
                        && let Some(rest) = chunker.take_pending()
                    {
                        sink(rest);
                    }
                } else if exited.load(Ordering::SeqCst) {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    if let Some(rest) = chunker.take_pending() {
        sink(rest);
    }
}

/// 읽기 스레드 본체: 출력을 다 읽고 나면 출력 끝을 알린다. 패닉으로 풀려도 알린다 — 안 그러면 `wait`가 영영 풀리지 않는다.
fn read_output(fd: &OwnedFd, shared: &Shared, stop: &AtomicBool, deliver: impl FnMut(Vec<u8>)) {
    struct EndGuard<'a>(&'a Shared);
    impl Drop for EndGuard<'_> {
        fn drop(&mut self) {
            self.0.output_ended();
        }
    }
    let _end = EndGuard(shared);
    pump(fd, &shared.exited, stop, deliver);
}

/// 읽을 것이 있거나 끊겼으면 참, 시간이 다 되면 거짓.
fn poll_readable(fd: RawFd, timeout: Duration) -> std::io::Result<bool> {
    let ms = libc::c_int::try_from(timeout.as_micros().div_ceil(1000).min(60_000)).unwrap_or(0);
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: pfd는 살아 있는 구조체 하나다.
        let r = unsafe { libc::poll(&mut pfd, 1, ms) };
        if r > 0 {
            return Ok(true);
        }
        if r == 0 {
            return Ok(false);
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::EINTR) {
            return Err(err);
        }
    }
}

fn write_all_fd(fd: RawFd, mut data: &[u8]) -> std::io::Result<()> {
    while !data.is_empty() {
        // SAFETY: data는 읽을 수 있는 자리다.
        let n = unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
        if n >= 0 {
            data = &data[usize::try_from(n).unwrap_or_default()..];
            continue;
        }
        let err = std::io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::EINTR) => {}
            Some(libc::EAGAIN) => {
                let mut pfd = libc::pollfd {
                    fd,
                    events: libc::POLLOUT,
                    revents: 0,
                };
                // SAFETY: pfd는 살아 있는 구조체 하나다.
                unsafe { libc::poll(&mut pfd, 1, 100) };
            }
            _ => return Err(err),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::SubscriptionEvent;

    // 잡는 결함: PTY 출력을 바이트 아무 자리에서 끊어 그 사이에 스냅숏을 뜨면, 제어 문자열·UTF-8 글자 가운데서 끊긴
    //   경우 늦게 붙은 화면이 처음부터 본 화면과 어긋난다(research/04: 픽스처 19바이트 지점에서 실측).
    // 기존 시험이 못 잡는 이유: screen의 스냅숏 시험은 잘린 자리를 손으로 고른다. 여기는 읽기가 어디서 끊기든 덩어리
    //   경계만 스냅숏 자리가 되는지 본다.
    // 기대값 출처: 같은 바이트를 처음부터 쓴 가상 터미널.
    // 경우: 읽기 둘로 나뉘는 모든 자리 × 그때 생기는 모든 덩어리 경계. 입력은 TS 픽스처 + OSC(BEL·ST 끝)·DCS·한글·
    //   이모지·저장 커서·대체 화면.
    #[test]
    fn every_chunk_boundary_is_a_safe_snapshot_point() {
        let mut stream = include_bytes!("../screen/testdata/replay.fixture").to_vec();
        stream.extend_from_slice(
            "\x1b]0;제목\x07\x1b]2;title\x1b\\\x1bP1$r0m\x1b\\가나다😀\x1b[38;2;10;20;30mrgb\x1b[m\r\n\x1b7\x1b[?1049h\x1b[2;2Halt\x1b8x\x1b(B\x1b[?1049l끝"
                .as_bytes(),
        );
        let replay = |prefix: &[u8], rest: &[u8]| {
            let mut head = VirtualTerminal::new(30, 8);
            head.feed(prefix);
            let mut joined = VirtualTerminal::new(30, 8);
            joined.feed(&head.snapshot());
            joined.feed(rest);
            joined
        };
        let mut whole = VirtualTerminal::new(30, 8);
        whole.feed(&stream);
        let want = crate::screen::tests::dump(whole_screen(&whole));
        for split in 0..=stream.len() {
            let mut c = Chunker::new();
            let mut boundaries = Vec::new();
            let mut at = 0;
            for read in [&stream[..split], &stream[split..]] {
                if let Some(unit) = c.push(read) {
                    at += unit.len();
                    boundaries.push(at);
                }
            }
            for b in boundaries {
                let got = replay(&stream[..b], &stream[b..]);
                assert_eq!(
                    crate::screen::tests::dump(whole_screen(&got)),
                    want,
                    "읽기를 {split}에서 나눴을 때 경계 {b}"
                );
            }
        }
    }

    fn whole_screen(t: &VirtualTerminal) -> &vt100::Screen {
        t.screen()
    }

    // 잡는 결함: 덜 끝난 꼬리(제어 문자열 앞부분)를 다음 읽기가 올 때까지 쥐고만 있으면, 자식이 그 뒤로 조용할 때 화면
    //   끝 글자가 영영 안 보인다.
    // 기존 시험이 못 잡는 이유: 위 시험은 자르기만 보고 시간은 보지 않는다.
    // 기대값 출처: plan 3.1절 결과(50ms 안에 다음 읽기가 없으면 그대로 넘긴다).
    // 경우: 끝난 부분은 바로, 꼬리는 50ms 뒤에 따로 나온다.
    #[test]
    fn incomplete_tail_is_flushed_after_quiet_period() {
        let mut fds = [0; 2];
        // SAFETY: fds는 두 칸짜리 배열이다.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        // SAFETY: 방금 만든 fd라 다른 주인이 없다.
        let (r, w) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        let stop = AtomicBool::new(false);
        let exited = AtomicBool::new(false);
        let got: Mutex<Vec<(Instant, Vec<u8>)>> = Mutex::default();
        let mut written = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| {
                pump(&r, &exited, &stop, |d| {
                    got.lock().unwrap().push((Instant::now(), d))
                })
            });
            // 읽기는 쓴 뒤에 일어나므로 '쓰기 직전 + 50ms'는 꼬리가 나올 수 있는 가장 이른 때다.
            written = Instant::now();
            write_all_fd(w.as_raw_fd(), b"done\x1b[1").unwrap();
            // 파이프를 열어 둔 채 기다린다 — 닫으면 끝에서 꼬리를 내주므로 타이머로 나왔는지 가릴 수 없다.
            let deadline = Instant::now() + Duration::from_secs(2);
            while got.lock().unwrap().len() < 2 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            drop(w);
        });
        let got = got.into_inner().unwrap();
        assert_eq!(
            got.iter().map(|(_, d)| d.as_slice()).collect::<Vec<_>>(),
            vec![b"done".as_slice(), b"\x1b[1".as_slice()]
        );
        let tail = got[1].0.duration_since(written);
        assert!(
            tail >= FLUSH_AFTER && tail < Duration::from_secs(1),
            "꼬리는 파이프가 열린 채 50ms 조용한 뒤에 나온다: 쓰기부터 {tail:?}"
        );
    }

    // 잡는 결함: 하니스가 스스로 끝날 때 `wait`가 출력 읽기보다 먼저 풀려, 세션이 `close_replay`·`session.exit`를 마지막 출력
    //   앞에 해 replay.log와 화면에서 끝 출력이 잘린다(검토 #9).
    // 기존 시험이 못 잡는 이유: 실제 자식으로는 macOS가 세션 리더 종료 때 터미널을 회수해 읽기가 `waitid`보다 먼저 끝나는 일이
    //   거의 늘이라, 같은 순서를 실제 PTY로는 재현하지 못했다(고치기 전 코드로 11번 모두 통과). 그래서 두 스레드가 부르는
    //   자리를 순서를 정해 직접 부른다.
    // 기대값 출처: `PtyHandle::wait` 약속(출력 읽기가 끝나 구독자에게 마지막 덩어리가 들어간 뒤 풀림).
    // 경우: 회수가 먼저, 마지막 덩어리와 읽기 끝이 나중.
    #[tokio::test]
    async fn wait_resolves_only_after_output_ends() {
        let shared = Shared::new(-1, 20, 5, None);
        let (tx, mut sub) = OutputSubscription::channel(16);
        shared.out.lock().unwrap().subscribers.push(tx);
        let mut wait = shared.wait_exit();

        shared.child_reaped(0);
        assert!(
            tokio::time::timeout(Duration::ZERO, &mut wait)
                .await
                .is_err(),
            "읽기가 끝나기 전에 wait가 풀렸다"
        );

        shared.deliver(b"LAST".to_vec());
        shared.output_ended();
        let exit = tokio::time::timeout(Duration::ZERO, &mut wait)
            .await
            .expect("읽기가 끝났는데 wait가 안 풀린다");
        assert_eq!(exit.code, 0);
        assert_eq!(
            sub.recv().await,
            SubscriptionEvent::Chunk(OutputChunk {
                seq: 1,
                data: b"LAST".to_vec()
            })
        );
        assert_eq!(
            tokio::time::timeout(Duration::ZERO, sub.recv()).await,
            Ok(SubscriptionEvent::Closed),
            "wait가 풀린 때 구독은 이미 닫혔다"
        );
    }

    // 잡는 결함: 읽기 스레드가 패닉하거나 비정상으로 끝나면 출력 끝이 알려지지 않아, 자식이 회수돼도 `wait`가 영영 풀리지
    //   않는다(세션 정리·core 종료가 멈춤, 재검토 3-1 #1).
    // 기존 시험이 못 잡는 이유: `wait_resolves_only_after_output_ends`는 읽기가 정상으로 끝나는 길만 본다.
    // 기대값 출처: 재검토 지시(읽기가 비정상으로 끝나도 출력 종료 상태가 전달된다).
    // 경우: 덩어리를 넘기다 패닉.
    #[tokio::test]
    async fn wait_resolves_even_if_reader_panics() {
        let shared = Arc::new(Shared::new(-1, 20, 5, None));
        let wait = shared.wait_exit();
        let mut fds = [0; 2];
        // SAFETY: fds는 두 칸짜리 배열이다.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        // SAFETY: 방금 만든 fd라 다른 주인이 없다.
        let (r, w) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        write_all_fd(w.as_raw_fd(), b"x").unwrap();
        let reader = shared.clone();
        let t = std::thread::spawn(move || {
            let stop = AtomicBool::new(false);
            read_output(&r, &reader, &stop, |_| {
                panic!("가상 터미널이 패닉했다고 친다")
            });
        });
        assert!(t.join().is_err(), "읽기 스레드가 패닉해야 한다");

        shared.child_reaped(0);
        let exit = tokio::time::timeout(Duration::from_secs(1), wait)
            .await
            .expect("읽기 스레드가 패닉한 뒤 wait가 풀리지 않는다");
        assert_eq!(exit.code, 0);
        drop(w);
    }

    /// 쓰기를 열어 줄 때까지 막히고, 쓴 것을 모으는 기록 대상.
    struct GatedSink {
        gate: std::sync::mpsc::Receiver<()>,
        written: Arc<Mutex<Vec<u8>>>,
        synced: Arc<AtomicBool>,
    }

    impl std::io::Write for GatedSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.gate.recv().expect("gate");
            self.written.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl ReplaySink for GatedSink {
        fn sync(&mut self) -> std::io::Result<()> {
            self.synced.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    // 잡는 결함(F2-3): 기록이 막힌 동안 대기열이 한도 없이 커져 메모리가 끝없이 쌓인다(또는 한도에 닿아도 읽기가 안 멈춘다).
    //   함께: 닫으면 대기열에 든 것이 받은 순서대로 다 써지고 fsync된 뒤에야 닫기가 끝난다.
    // 기존 시험이 못 잡는 이유: 통합 시험은 한도 안의 출력만 낸다. 한도 경계는 쓰기를 한 덩어리씩 열어 주는 기록 대상이 있어야 정확히 볼 수 있다.
    // 기대값 출처: 손으로 정한 한도 250바이트와 100바이트 덩어리(쓰는 중인 덩어리도 한도에 센다 → 둘까지 들어가고 셋째는 찬다).
    // 경우: 막힌 채 셋째가 찬다 → 쓰기 하나를 열면 셋째가 들어간다 → 닫기는 남은 것을 순서대로 쓰고 fsync한 뒤 끝난다.
    #[tokio::test]
    async fn replay_queue_is_bounded_and_close_writes_everything_in_order() {
        let (open, gate) = std::sync::mpsc::channel();
        let written = Arc::new(Mutex::new(Vec::new()));
        let synced = Arc::new(AtomicBool::new(false));
        let log = ReplayLog::start(
            GatedSink {
                gate,
                written: written.clone(),
                synced: synced.clone(),
            },
            250,
            -1,
            None,
        )
        .unwrap();

        assert!(matches!(log.try_push(&[1; 100]), Push::Queued));
        assert!(matches!(log.try_push(&[2; 100]), Push::Queued));
        assert!(
            matches!(log.try_push(&[3; 100]), Push::Full),
            "한도(250)를 넘겨 셋째는 못 들어간다"
        );

        open.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !matches!(log.try_push(&[3; 100]), Push::Queued) {
            assert!(
                Instant::now() < deadline,
                "쓰기가 하나 끝났는데 자리가 안 난다"
            );
            std::thread::yield_now();
        }

        log.begin_close();
        assert!(matches!(log.try_push(&[4; 100]), Push::Stopped));
        for _ in 0..2 {
            open.send(()).unwrap();
        }
        log.wait_closed().await.unwrap();

        let want: Vec<u8> = [[1u8; 100], [2; 100], [3; 100]].concat();
        assert_eq!(*written.lock().unwrap(), want);
        assert!(synced.load(Ordering::SeqCst), "닫기는 fsync 뒤에 끝난다");
    }

    /// 막히지 않고 같은 곳(`written`)에 모으는 기록 대상.
    struct OpenSink(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for OpenSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl ReplaySink for OpenSink {
        fn sync(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    // 잡는 결함(G3-1, 라운드 3): 시한 안에 못 닫힌 옛 기록 스레드가 막힌 쓰기를 쥔 채 남고, 같은 세션을 다시 열면 새 기록이 같은 `replay.log`에
    //   먼저 쓴다. 옛 쓰기가 뒤늦게 풀리면 옛 꼬리가 새 기록 사이에 끼어 화면 다시 그리기가 깨진다.
    // 기존 시험이 못 잡는 이유: FIFO 시험은 닫기 시한만 보고 다시 열기를 하지 않는다. 같은 경로를 두 번 여는 일은 기록 대상이 둘 있어야 만든다.
    // 기대값 출처: 손으로 정한 순서. 옛 기록(OLD1·OLD2)이 모두 풀린 뒤에 새 기록(NEW)이 와야 한다.
    // 경우: 옛 기록이 첫 쓰기에서 막힌 채 닫힘 → 같은 경로를 다시 열어 NEW를 넣는다 → 새 쪽이 쓸 기회를 준 뒤 옛 쓰기를 푼다.
    #[tokio::test]
    async fn reopened_replay_writes_only_after_the_stuck_previous_writer_ends() {
        let path = PathBuf::from("/reopen-order-test/replay.log");
        let written = Arc::new(Mutex::new(Vec::new()));
        let (open, gate) = std::sync::mpsc::channel();
        let old = ReplayLog::start_for(
            &path,
            GatedSink {
                gate,
                written: written.clone(),
                synced: Arc::default(),
            },
            1000,
            -1,
        )
        .unwrap();
        old.try_push(b"OLD1");
        old.try_push(b"OLD2");
        old.begin_close();

        let new = ReplayLog::start_for(&path, OpenSink(written.clone()), 1000, -1).unwrap();
        new.try_push(b"NEW");
        new.begin_close();
        // 앞 기록을 기다리지 않는 구현이면 새 기록이 곧바로 쓴다. 그 기회를 준다.
        let deadline = Instant::now() + Duration::from_millis(300);
        while new.inner.lock().queued > 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }

        for _ in 0..2 {
            open.send(()).unwrap();
        }
        old.wait_closed().await.unwrap();
        new.wait_closed().await.unwrap();
        assert_eq!(*written.lock().unwrap(), b"OLD1OLD2NEW");
    }
}
