//! `PtyHost`·`PtyHandle` 구현: PTY 띄우기, 출력 → `replay.log`·가상 터미널·seq, 입력, 크기, 종료 순서(spec/03 3.4·7.4절).
//!
//! 주인: B3-1.
//!
//! 스레드 셋이 PTY 하나를 맡는다.
//! - 읽기: master fd 복제본을 `poll`로 읽어 제어 문자열·UTF-8 경계로 자른 덩어리(`chunker`)를 seq를 매겨 `replay.log`·
//!   가상 터미널·구독자에 차례로 넣는다. 덜 끝난 꼬리는 다음 읽기와 합치고, 50ms 안에 다음 읽기가 없으면 그대로 넘긴다.
//! - 쓰기: 입력을 받은 순서대로 PTY에 쓴다. 자식이 입력을 안 읽어 PTY 입력 버퍼가 차도 부른 쪽은 막히지 않는다.
//!   portable-pty의 writer는 버릴 때 자식에게 줄바꿈과 EOF를 보내므로 쓰지 않고 fd에 직접 쓴다.
//! - 기다림: 자식이 끝나기를 회수 없이 기다린 뒤, 신호 잠금 안에서 회수한다. 신호는 같은 잠금 안에서 회수 전에만 보내므로
//!   회수된 pid(다른 프로세스가 다시 받을 수 있는 번호)에 신호가 가지 않는다.
//!
//! 끝내기는 portable-pty의 `kill()`(SIGHUP)을 쓰지 않고 자식 pid에 SIGTERM → 3초 → SIGKILL을 보낸다(plan 2절).
//! core가 비정상으로 죽으면 master fd가 닫혀 커널이 자식에게 SIGHUP을 보낸다.

mod chunker;

use std::collections::VecDeque;
use std::fs::File;
use std::io::Write as _;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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
/// 할 일이 없을 때 읽기 스레드가 멈춤 표시를 보는 간격.
const IDLE_POLL: Duration = Duration::from_millis(200);
/// SIGTERM 뒤 SIGKILL까지(spec/03 7.4절).
const TERM_GRACE: Duration = Duration::from_secs(3);
/// 새 구독이 따라잡을 수 있게 들고 있는 지난 덩어리 수.
const BACKLOG_CHUNKS: usize = SUBSCRIPTION_CHUNKS;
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

/// 출력 쪽 상태. 덩어리 하나를 넣는 일(seq·`replay.log`·가상 터미널·지난 덩어리·구독자)과 스냅숏·구독 시작이 이 잠금
/// 하나로 줄을 서므로, 스냅숏의 seq와 내용이 늘 맞고 구독은 빈틈·겹침 없이 이어진다.
struct OutState {
    seq: u64,
    term: VirtualTerminal,
    size: (u16, u16),
    backlog: VecDeque<OutputChunk>,
    subscribers: Vec<OutputSender>,
    replay: Option<File>,
    last_output_at: Option<SystemTime>,
    /// 읽기가 끝나 더 오지 않는다.
    closed: bool,
}

struct Shared {
    pid: libc::pid_t,
    out: Mutex<OutState>,
    exit_tx: watch::Sender<Option<ExitInfo>>,
    /// 회수했으면 참. 신호는 이 잠금 안에서 회수 전에만 보낸다.
    reaped: Mutex<bool>,
    /// 자식이 끝났다(회수 전에도 참이 될 수 있다).
    exited: AtomicBool,
}

impl Shared {
    fn deliver(&self, data: Vec<u8>) {
        let mut s = self.out.lock().expect("pty out");
        s.seq += 1;
        let chunk = OutputChunk { seq: s.seq, data };
        if let Some(f) = s.replay.as_mut()
            && let Err(e) = f.write_all(&chunk.data)
        {
            tracing::warn!(
                pid = self.pid,
                "replay.log 쓰기 실패, 이 세션의 기록을 멈춘다: {e}"
            );
            s.replay = None;
        }
        s.term.feed(&chunk.data);
        s.last_output_at = Some(SystemTime::now());
        s.subscribers.retain(|tx| tx.send(chunk.clone()));
        if s.backlog.len() == BACKLOG_CHUNKS {
            s.backlog.pop_front();
        }
        s.backlog.push_back(chunk);
    }

    fn close_output(&self) {
        let mut s = self.out.lock().expect("pty out");
        s.closed = true;
        // 보내는 쪽을 버리면 받는 쪽은 남은 것을 다 받은 뒤 `Closed`를 받는다.
        s.subscribers.clear();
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
        if !plan.cwd.is_dir() {
            return Err(CoreError::failed(format!(
                "작업 폴더가 없다: {}",
                plan.cwd.display()
            )));
        }
        let replay = prepare_replay_dir(&plan);

        let pty = portable_pty::native_pty_system()
            .openpty(PtySize {
                rows: plan.rows,
                cols: plan.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| CoreError::failed(format!("PTY를 열지 못했다: {e}")))?;
        let child = pty
            .slave
            .spawn_command(command(&plan))
            .map_err(|e| CoreError::failed(format!("하니스를 띄우지 못했다: {e}")))?;
        drop(pty.slave);
        let pid = child
            .process_id()
            .and_then(|p| libc::pid_t::try_from(p).ok())
            .ok_or_else(|| CoreError::failed("띄운 프로세스의 pid가 없다"))?;
        // std `Child`는 버려도 기다리거나 죽이지 않는다. 회수는 아래 기다림 스레드가 한다.
        drop(child);

        let master_fd = pty
            .master
            .as_raw_fd()
            .ok_or_else(|| CoreError::failed("PTY master fd가 없다"))?;
        let (read_fd, write_fd) = match (dup_fd(master_fd), dup_fd(master_fd)) {
            (Ok(r), Ok(w)) => (r, w),
            (Err(e), _) | (_, Err(e)) => {
                // SAFETY: 방금 띄운 우리 자식이다.
                unsafe { libc::kill(pid, libc::SIGKILL) };
                return Err(CoreError::failed(format!("PTY fd를 복제하지 못했다: {e}")));
            }
        };

        let (exit_tx, _) = watch::channel(None);
        let shared = Arc::new(Shared {
            pid,
            out: Mutex::new(OutState {
                seq: 0,
                term: VirtualTerminal::new(plan.cols, plan.rows),
                size: (plan.cols, plan.rows),
                backlog: VecDeque::new(),
                subscribers: Vec::new(),
                replay,
                last_output_at: None,
                closed: false,
            }),
            exit_tx,
            reaped: Mutex::new(false),
            exited: AtomicBool::new(false),
        });
        let stop = Arc::new(AtomicBool::new(false));

        {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name(format!("pty-wait-{pid}"))
                .spawn(move || wait_child(&shared))
                .map_err(|e| CoreError::failed(format!("스레드를 띄우지 못했다: {e}")))?;
        }
        {
            let shared = shared.clone();
            let stop = stop.clone();
            std::thread::Builder::new()
                .name(format!("pty-read-{pid}"))
                .spawn(move || {
                    let exited = &shared.exited;
                    pump(&read_fd, exited, &stop, |data| shared.deliver(data));
                    shared.close_output();
                })
                .map_err(|e| CoreError::failed(format!("스레드를 띄우지 못했다: {e}")))?;
        }
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::Builder::new()
            .name(format!("pty-write-{pid}"))
            .spawn(move || {
                for data in rx {
                    if let Err(e) = write_all_fd(write_fd.as_raw_fd(), &data) {
                        tracing::debug!(pid, "PTY 입력 쓰기 실패, 입력을 멈춘다: {e}");
                        break;
                    }
                }
            })
            .map_err(|e| CoreError::failed(format!("스레드를 띄우지 못했다: {e}")))?;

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
            let mut s = self.shared.out.lock().expect("pty out");
            s.term.resize(cols, rows);
            s.size = (cols, rows);
        }
        if let Err(e) = screen::write_replay_size(&self.replay_dir, cols, rows) {
            tracing::warn!(pid = self.shared.pid, "replay-size.json 쓰기 실패: {e}");
        }
        Ok(())
    }

    fn size(&self) -> (u16, u16) {
        self.shared.out.lock().expect("pty out").size
    }

    fn snapshot(&self) -> PtySnapshot {
        let s = self.shared.out.lock().expect("pty out");
        PtySnapshot {
            seq: s.seq,
            data: s.term.snapshot(),
        }
    }

    fn subscribe(&self, from_seq: u64) -> Result<OutputSubscription, CoreError> {
        let mut s = self.shared.out.lock().expect("pty out");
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
        let file = self.shared.out.lock().expect("pty out").replay.take();
        let result = match file {
            Some(f) => f
                .sync_data()
                .map_err(|e| CoreError::failed(format!("replay.log를 디스크에 쓰지 못했다: {e}"))),
            None => Ok(()),
        };
        Box::pin(async move { result })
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
        self.shared.out.lock().expect("pty out").term.text()
    }

    fn last_output_at(&self) -> Option<SystemTime> {
        self.shared.out.lock().expect("pty out").last_output_at
    }
}

/// 세션 폴더를 만들고, 턴 시작 표시를 지우고, `replay-size.json`을 쓰고, `replay.log`를 덧붙이기로 연다.
/// 기록을 못 열어도 PTY는 띄운다(화면은 뜬다).
fn prepare_replay_dir(plan: &SpawnPlan) -> Option<File> {
    if let Err(e) = std::fs::create_dir_all(&plan.replay_dir) {
        tracing::warn!("세션 폴더를 만들지 못해 화면 기록 없이 띄운다: {e}");
        return None;
    }
    match std::fs::remove_file(plan.replay_dir.join(TURN_START)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!("turn-start.json을 지우지 못했다: {e}"),
    }
    if let Err(e) = screen::write_replay_size(&plan.replay_dir, plan.cols, plan.rows) {
        tracing::warn!("replay-size.json 쓰기 실패: {e}");
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(plan.replay_dir.join(REPLAY_LOG))
        .map_err(|e| tracing::warn!("replay.log를 열지 못해 화면 기록 없이 띄운다: {e}"))
        .ok()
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

/// 자식이 끝나기를 회수 없이 기다린 뒤, 신호 잠금 안에서 회수하고 종료 코드를 알린다.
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
    shared.exit_tx.send_replace(Some(ExitInfo { code }));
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
    loop {
        if stop.load(Ordering::SeqCst) {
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
        let got: Mutex<Vec<(Duration, Vec<u8>)>> = Mutex::default();
        let start = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| {
                pump(&r, &exited, &stop, |d| {
                    got.lock().unwrap().push((start.elapsed(), d))
                })
            });
            write_all_fd(w.as_raw_fd(), b"done\x1b[1").unwrap();
            std::thread::sleep(Duration::from_millis(300));
            drop(w);
        });
        let got = got.into_inner().unwrap();
        assert_eq!(
            got.iter().map(|(_, d)| d.as_slice()).collect::<Vec<_>>(),
            vec![b"done".as_slice(), b"\x1b[1".as_slice()]
        );
        let (first, tail) = (got[0].0, got[1].0);
        assert!(
            tail >= first + FLUSH_AFTER && tail < first + Duration::from_millis(250),
            "꼬리는 50ms 조용한 뒤에 나온다: {first:?} → {tail:?}"
        );
    }
}
