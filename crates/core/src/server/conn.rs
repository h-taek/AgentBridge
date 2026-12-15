//! 연결 하나의 보낼 줄과 생존 상태.
//!
//! - `session.output` 넘침 기준은 4MiB다(spec/03 7.3절). 답·이벤트·쓰는 중인 줄을 모두 세어 4MiB를 넘게 되면
//!   쌓인 `session.output`을 버리고 넘침을 한 번 알린다. 4MiB를 넘는 출력 한 줄은 넘침으로 치지 않고 그 줄만 버린다.
//! - 넘친 동안 오는 `session.output`은 버린다. 넘침은 화면에 `session.resync`를 다 쓴 뒤에만 풀린다:
//!   `Core::host_resynced`가 줄 끝에 표지를 넣고, 쓰기 작업이 앞의 줄을 다 쓰고 그 표지를 꺼낼 때 푼다.
//! - 연결 전체 상한은 32MiB(16MiB 답 하나 + 여유)다. 답·제어 이벤트를 넣을 자리가 모자라면 먼저 쌓인 `session.output`을
//!   버리고(넘침 시작) 다시 잰다. 그래도 모자라면 연결을 닫는다.
//! - 연결마다 진행 중인 요청은 256개까지다(`InflightGuard`).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use tokio::sync::{Notify, watch};

/// `session.output` 넘침 기준(spec/03 7.3절).
pub const OUTPUT_LIMIT: usize = 4 * 1024 * 1024;
/// 연결 하나의 보낼 줄 전체 상한.
pub const CONN_LIMIT: usize = 32 * 1024 * 1024;
/// 연결 하나에서 동시에 진행 중인 요청 상한.
pub const MAX_INFLIGHT: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Push {
    Queued,
    /// `session.output`을 버렸다(넘친 상태이거나 한 줄이 4MiB를 넘는다).
    Dropped,
    /// 이번에 넘침이 시작됐다. 넘침 처리를 한 번 띄운다. 답·제어 이벤트면 그 줄은 들어갔고, 출력이면 버렸다.
    OverflowStarted,
    /// 담을 수 없어 연결을 닫아야 하거나 이미 닫혔다.
    Closed,
}

enum Item {
    /// `session.output`(버릴 수 있다).
    Output(Vec<u8>),
    Control(Vec<u8>),
    /// 여기까지 다 쓰면 넘침을 푼다.
    ResyncMark,
}

#[derive(Default)]
struct State {
    replies: VecDeque<Vec<u8>>,
    events: VecDeque<Item>,
    queued: usize,
    writing: usize,
    overflowed: bool,
    /// 더 받지 않고 남은 줄만 보낸다.
    draining: bool,
}

impl State {
    fn total(&self) -> usize {
        self.queued + self.writing
    }

    /// 쌓인 출력을 버린다. 버린 것이 있고 이미 넘친 상태가 아니면 넘침을 시작하고 참.
    fn drop_outputs(&mut self) -> bool {
        let before = self.events.len();
        let mut freed = 0;
        self.events.retain(|i| match i {
            Item::Output(l) => {
                freed += l.len();
                false
            }
            _ => true,
        });
        self.queued -= freed;
        let started = self.events.len() != before && !self.overflowed;
        if self.events.len() != before {
            self.overflowed = true;
        }
        started
    }
}

/// 연결 하나의 보낼 줄.
pub(crate) struct Outbox {
    state: Mutex<State>,
    notify: Notify,
    output_limit: usize,
    conn_limit: usize,
}

impl Default for Outbox {
    fn default() -> Self {
        Outbox::with_limits(OUTPUT_LIMIT, CONN_LIMIT)
    }
}

impl Outbox {
    pub(crate) fn with_limits(output_limit: usize, conn_limit: usize) -> Outbox {
        Outbox {
            state: Mutex::default(),
            notify: Notify::new(),
            output_limit,
            conn_limit,
        }
    }

    /// 답·제어 이벤트를 넣는다.
    fn push_control(&self, line: Vec<u8>, reply: bool) -> Push {
        let mut s = self.state.lock().expect("outbox");
        if s.draining {
            return Push::Closed;
        }
        let mut started = false;
        if s.total() + line.len() > self.conn_limit {
            started = s.drop_outputs();
            if s.total() + line.len() > self.conn_limit {
                return Push::Closed;
            }
        }
        s.queued += line.len();
        if reply {
            s.replies.push_back(line);
        } else {
            s.events.push_back(Item::Control(line));
        }
        drop(s);
        self.notify.notify_one();
        if started {
            Push::OverflowStarted
        } else {
            Push::Queued
        }
    }

    pub(crate) fn push_reply(&self, line: Vec<u8>) -> Push {
        self.push_control(line, true)
    }

    pub(crate) fn push_event(&self, line: Vec<u8>, droppable: bool) -> Push {
        if !droppable {
            return self.push_control(line, false);
        }
        let mut s = self.state.lock().expect("outbox");
        if s.draining {
            return Push::Closed;
        }
        if s.overflowed || line.len() > self.output_limit {
            return Push::Dropped;
        }
        if s.total() + line.len() > self.output_limit {
            s.drop_outputs();
            s.overflowed = true;
            return Push::OverflowStarted;
        }
        s.queued += line.len();
        s.events.push_back(Item::Output(line));
        drop(s);
        self.notify.notify_one();
        Push::Queued
    }

    /// 넘침을 풀 표지를 줄 끝에 넣는다(`session.resync`를 넣은 뒤). 넘친 상태가 아니면 아무것도 하지 않는다.
    pub(crate) fn push_resync_mark(&self) {
        let mut s = self.state.lock().expect("outbox");
        if !s.overflowed || s.draining {
            return;
        }
        s.events.push_back(Item::ResyncMark);
        drop(s);
        self.notify.notify_one();
    }

    /// 다음에 쓸 줄. 꺼낸 줄은 `done_writing` 전까지 상한에 든다. 다 보냈고 더 받지 않으면 `None`.
    /// 표지를 꺼내면(앞의 줄을 모두 다 썼다) 넘침을 푼다.
    pub(crate) async fn next(&self) -> Option<Vec<u8>> {
        loop {
            {
                let mut s = self.state.lock().expect("outbox");
                loop {
                    let line = match s.replies.pop_front() {
                        Some(l) => Some(l),
                        None => match s.events.pop_front() {
                            Some(Item::Output(l) | Item::Control(l)) => Some(l),
                            Some(Item::ResyncMark) => {
                                if s.writing == 0 {
                                    s.overflowed = false;
                                } else {
                                    // 쓰는 중인 줄이 끝나야 한다. 표지를 앞에 되돌리고 기다린다.
                                    s.events.push_front(Item::ResyncMark);
                                    break;
                                }
                                continue;
                            }
                            None => None,
                        },
                    };
                    if let Some(l) = line {
                        s.queued -= l.len();
                        s.writing += l.len();
                        return Some(l);
                    }
                    if s.draining {
                        return None;
                    }
                    break;
                }
            }
            self.notify.notified().await;
        }
    }

    /// 꺼낸 줄을 다 썼다.
    pub(crate) fn done_writing(&self, len: usize) {
        self.state.lock().expect("outbox").writing -= len;
        self.notify.notify_one();
    }

    /// 더 받지 않고 남은 줄만 보낸다.
    pub(crate) fn drain(&self) {
        self.state.lock().expect("outbox").draining = true;
        self.notify.notify_one();
    }
}

type OverflowHook = Box<dyn Fn() + Send + Sync>;

/// 연결 하나의 공유 상태.
pub(crate) struct ConnShared {
    pub id: u64,
    pub outbox: Outbox,
    killed: watch::Sender<bool>,
    writer_done: watch::Sender<bool>,
    inflight: AtomicUsize,
    /// 화면 연결이면 넘침이 시작될 때 부를 것(`Core::host_overflow_started`).
    on_overflow: OnceLock<OverflowHook>,
}

/// 진행 중인 요청 하나. 떨어지면(답을 넣었거나 처리기가 패닉했거나) 수가 준다.
pub(crate) struct InflightGuard(Arc<ConnShared>);

impl Drop for InflightGuard {
    fn drop(&mut self) {
        self.0.inflight.fetch_sub(1, Ordering::SeqCst);
    }
}

impl ConnShared {
    pub(crate) fn new(id: u64) -> ConnShared {
        ConnShared {
            id,
            outbox: Outbox::default(),
            killed: watch::channel(false).0,
            writer_done: watch::channel(false).0,
            inflight: AtomicUsize::new(0),
            on_overflow: OnceLock::new(),
        }
    }

    pub(crate) fn set_overflow_hook(&self, f: OverflowHook) {
        let _ = self.on_overflow.set(f);
    }

    /// 연결을 닫는다(읽기·쓰기 작업 모두 멈춘다).
    pub(crate) fn kill(&self) {
        self.killed.send_replace(true);
        self.outbox.drain();
    }

    pub(crate) fn is_killed(&self) -> bool {
        *self.killed.borrow()
    }

    pub(crate) async fn killed(&self) {
        let mut rx = self.killed.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }

    pub(crate) fn mark_writer_done(&self) {
        self.writer_done.send_replace(true);
    }

    /// 쓰기 작업이 끝날 때까지(남은 줄을 다 썼거나 닫혔을 때).
    pub(crate) async fn writer_finished(&self) {
        let mut rx = self.writer_done.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }

    /// 진행 중인 요청을 하나 더한다. 상한이면 `None`.
    pub(crate) fn begin_request(self: &Arc<Self>) -> Option<InflightGuard> {
        self.inflight
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < MAX_INFLIGHT).then_some(n + 1)
            })
            .ok()
            .map(|_| InflightGuard(self.clone()))
    }

    fn after_push(&self, p: Push) {
        match p {
            Push::Queued | Push::Dropped => {}
            Push::OverflowStarted => {
                if let Some(f) = self.on_overflow.get() {
                    f();
                }
            }
            Push::Closed => {
                if !self.is_killed() {
                    self.kill();
                }
            }
        }
    }

    /// 답을 넣는다. 자리가 없으면 연결을 닫는다.
    pub(crate) fn reply(&self, line: Vec<u8>) {
        let p = self.outbox.push_reply(line);
        self.after_push(p);
    }

    /// 이벤트를 넣는다. 넘침이 시작되면 넘침 처리를, 자리가 없으면 연결을 닫는다.
    pub(crate) fn event(&self, line: Vec<u8>, droppable: bool) {
        let p = self.outbox.push_event(line, droppable);
        self.after_push(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함(검토 2): 쓰는 중인 줄을 세지 않아 상한을 넘거나, 넘침을 출력마다 다시 알리거나, 제어 줄이 끝없이 쌓인다.
    #[tokio::test]
    async fn outbox_counts_everything_and_signals_once() {
        let o = Outbox::with_limits(100, 200);
        assert_eq!(o.push_event(vec![b'o'; 40], true), Push::Queued);
        let first = o.next().await.unwrap(); // 쓰는 중: 40
        assert_eq!(o.push_reply(vec![b'r'; 40]), Push::Queued); // 80
        assert_eq!(o.push_event(vec![b'o'; 30], true), Push::OverflowStarted);
        assert_eq!(
            o.push_event(vec![b'o'; 1], true),
            Push::Dropped,
            "넘친 동안은 다시 알리지 않는다"
        );
        assert_eq!(o.push_event(vec![b'c'; 100], false), Push::Queued); // 180
        assert_eq!(
            o.push_reply(vec![b'r'; 30]),
            Push::Closed,
            "버릴 출력이 없고 자리가 모자라면 닫는다"
        );
        // resync 표지: 앞의 줄을 다 쓴 뒤에만 풀린다.
        o.push_resync_mark();
        o.done_writing(first.len());
        for _ in 0..2 {
            let l = o.next().await.unwrap();
            assert_eq!(o.push_event(vec![b'o'; 1], true), Push::Dropped);
            o.done_writing(l.len());
        }
        let woke = tokio::time::timeout(std::time::Duration::from_millis(50), o.next()).await;
        assert!(woke.is_err(), "표지는 쓰지 않는다");
        assert_eq!(
            o.push_event(vec![b'o'; 10], true),
            Push::Queued,
            "resync를 다 쓴 뒤에는 다시 받는다"
        );
    }

    const MIB: usize = 1024 * 1024;

    // 잡는 결함(재검토 2): 16MiB까지 허용된 답이 4MiB 상한에 걸려 빈 연결이 닫힌다.
    #[test]
    fn large_reply_fits_on_empty_connection() {
        let o = Outbox::default();
        assert_eq!(o.push_reply(vec![b'r'; 5 * MIB]), Push::Queued);
    }

    // 잡는 결함(재검토 2): 출력이 4MiB 가까이 쌓인 화면에 제어 이벤트·답이 오면 출력을 비우지 않고 연결을 닫는다.
    #[test]
    fn control_after_output_drops_output_first() {
        let o = Outbox::default();
        assert_eq!(
            o.push_event(vec![b'o'; 4 * MIB - 10 * 1024], true),
            Push::Queued
        );
        assert_eq!(o.push_event(vec![b'c'; 64 * 1024], false), Push::Queued);
        assert_eq!(o.push_reply(vec![b'r'; 100]), Push::Queued);
        // 연결 전체 상한에 걸리면 출력을 먼저 버리고(넘침 시작) 제어 줄은 넣는다.
        assert_eq!(
            o.push_event(vec![b'c'; 28 * MIB], false),
            Push::OverflowStarted
        );
        assert_eq!(o.push_reply(vec![b'r'; 100]), Push::Queued);
    }

    // 잡는 결함(재검토 6): 넘친 뒤 쓰는 중이던 줄 하나를 다 쓰면(resync를 넣기도 전에) 넘침이 풀린다.
    #[tokio::test]
    async fn overflow_not_released_by_writing_alone() {
        let o = Outbox::default();
        assert_eq!(o.push_event(vec![b'o'; 3 * MIB], true), Push::Queued);
        let w = o.next().await.unwrap();
        assert_eq!(
            o.push_event(vec![b'o'; 2 * MIB], true),
            Push::OverflowStarted
        );
        o.done_writing(w.len());
        assert_eq!(o.push_event(vec![b'o'; 10], true), Push::Dropped);
    }

    // 잡는 결함(재검토 6): 4MiB를 넘는 출력 한 줄이 넘침을 시작해, 아무것도 쓰이지 않으면 이후 출력이 영영 버려진다.
    #[test]
    fn single_huge_output_is_dropped_alone() {
        let o = Outbox::default();
        assert_eq!(o.push_event(vec![b'o'; 4 * MIB + 1], true), Push::Dropped);
        assert_eq!(o.push_event(vec![b'o'; 10], true), Push::Queued);
    }
}
