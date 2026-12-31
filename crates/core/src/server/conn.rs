//! 연결 하나의 보낼 줄과 생존 상태.
//!
//! - `session.output` 넘침 기준은 4MiB다(spec/03 7.3절). 답·이벤트·쓰는 중인 줄을 모두 세어 4MiB를 넘게 되면
//!   쌓인 `session.output`을 버리고 넘침을 시작한다. 4MiB를 넘는 출력 한 줄은 넘침으로 치지 않고 그 줄만 버린다.
//! - 넘침마다 세대 번호(epoch)를 매긴다. 넘친 동안 오는 `session.output`은 버린다.
//! - 넘침은 그 세대의 스냅숏 답이 줄에 들어가는 순간에만 풀린다(`push_reply_and_resume`, 같은 잠금 안). 세대가 다르면
//!   (앞 넘침의 늦은 완료) 답만 넣고 풀지 않는다. `session.resync`가 쓰였다는 것만으로는 풀지 않는다.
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
    /// 이번에 세대 `epoch`의 넘침이 시작됐다. 넘침 처리를 한 번 띄운다. 답·제어 이벤트면 그 줄은 들어갔고, 출력이면 버렸다.
    OverflowStarted(u64),
    /// 담을 수 없어 연결을 닫아야 하거나 이미 닫혔다.
    Closed,
}

enum Item {
    /// `session.output`(버릴 수 있다).
    Output(Vec<u8>),
    Control(Vec<u8>),
}

#[derive(Default)]
struct State {
    replies: VecDeque<Vec<u8>>,
    events: VecDeque<Item>,
    queued: usize,
    writing: usize,
    /// 넘친 상태면 그 세대.
    overflow: Option<u64>,
    last_epoch: u64,
    /// 더 받지 않고 남은 줄만 보낸다.
    draining: bool,
}

impl State {
    fn total(&self) -> usize {
        self.queued + self.writing
    }

    /// 쌓인 출력을 버린다. 버린 것이 있으면 참.
    fn drop_outputs(&mut self) -> bool {
        let before = self.events.len();
        let mut freed = 0;
        self.events.retain(|i| match i {
            Item::Output(l) => {
                freed += l.len();
                false
            }
            Item::Control(_) => true,
        });
        self.queued -= freed;
        self.events.len() != before
    }

    /// 넘친 상태가 아니면 새 세대를 시작하고 그 번호.
    fn start_overflow(&mut self) -> Option<u64> {
        if self.overflow.is_some() {
            return None;
        }
        self.last_epoch += 1;
        self.overflow = Some(self.last_epoch);
        Some(self.last_epoch)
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

    /// 답·제어 이벤트를 잠금 안에서 넣는다.
    fn push_control_locked(&self, s: &mut State, line: Vec<u8>, reply: bool) -> Push {
        if s.draining {
            return Push::Closed;
        }
        let mut started = None;
        if s.total() + line.len() > self.conn_limit {
            if s.drop_outputs() {
                started = s.start_overflow();
            }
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
        started.map_or(Push::Queued, Push::OverflowStarted)
    }

    fn push_control(&self, line: Vec<u8>, reply: bool) -> Push {
        let p = {
            let mut s = self.state.lock().expect("outbox");
            self.push_control_locked(&mut s, line, reply)
        };
        self.notify.notify_one();
        p
    }

    pub(crate) fn push_reply(&self, line: Vec<u8>) -> Push {
        self.push_control(line, true)
    }

    /// 답을 넣고, 넘친 세대가 `epoch`이면 같은 잠금 안에서 넘침을 푼다. (넣은 결과, 풀었는가).
    pub(crate) fn push_reply_and_resume(&self, line: Vec<u8>, epoch: u64) -> (Push, bool) {
        let r = {
            let mut s = self.state.lock().expect("outbox");
            let p = self.push_control_locked(&mut s, line, true);
            let resume = matches!(p, Push::Queued) && s.overflow == Some(epoch);
            if resume {
                s.overflow = None;
            }
            (p, resume)
        };
        self.notify.notify_one();
        r
    }

    /// 지금 넘친 세대.
    pub(crate) fn overflow_epoch(&self) -> Option<u64> {
        self.state.lock().expect("outbox").overflow
    }

    pub(crate) fn push_event(&self, line: Vec<u8>, droppable: bool) -> Push {
        if !droppable {
            return self.push_control(line, false);
        }
        let mut s = self.state.lock().expect("outbox");
        if s.draining {
            return Push::Closed;
        }
        if s.overflow.is_some() || line.len() > self.output_limit {
            return Push::Dropped;
        }
        if s.total() + line.len() > self.output_limit {
            s.drop_outputs();
            let e = s.start_overflow().expect("넘친 상태가 아니었다");
            return Push::OverflowStarted(e);
        }
        s.queued += line.len();
        s.events.push_back(Item::Output(line));
        drop(s);
        self.notify.notify_one();
        Push::Queued
    }

    /// 다음에 쓸 줄. 꺼낸 줄은 `done_writing` 전까지 상한에 든다. 다 보냈고 더 받지 않으면 `None`.
    pub(crate) async fn next(&self) -> Option<Vec<u8>> {
        loop {
            {
                let mut s = self.state.lock().expect("outbox");
                let line = s.replies.pop_front().or_else(|| {
                    s.events.pop_front().map(|i| match i {
                        Item::Output(l) | Item::Control(l) => l,
                    })
                });
                if let Some(l) = line {
                    s.queued -= l.len();
                    s.writing += l.len();
                    return Some(l);
                }
                if s.draining {
                    return None;
                }
            }
            self.notify.notified().await;
        }
    }

    /// 꺼낸 줄을 다 썼다.
    pub(crate) fn done_writing(&self, len: usize) {
        self.state.lock().expect("outbox").writing -= len;
    }

    /// 마지막 넘침 세대가 `epoch`이면 더 받지 않게 하고 참. 비교와 닫기를 같은 잠금 안에서 해, 그 사이 다음 세대가
    /// 시작되지 못한다.
    fn drain_if_last_epoch(&self, epoch: u64) -> bool {
        let close = {
            let mut s = self.state.lock().expect("outbox");
            let close = s.last_epoch == epoch;
            if close {
                s.draining = true;
            }
            close
        };
        if close {
            self.notify.notify_one();
        }
        close
    }

    /// 더 받지 않고 남은 줄만 보낸다.
    pub(crate) fn drain(&self) {
        self.state.lock().expect("outbox").draining = true;
        self.notify.notify_one();
    }
}

/// 답·제어 줄을 넣은 결과가 '줄에 들어갔다'인가(`OverflowStarted`도 그 줄은 들어갔다).
fn queued(p: Push) -> bool {
    matches!(p, Push::Queued | Push::OverflowStarted(_))
}

type OverflowHook = Box<dyn Fn(u64) + Send + Sync>;

/// 연결 하나의 공유 상태.
pub(crate) struct ConnShared {
    pub id: u64,
    pub outbox: Outbox,
    killed: watch::Sender<bool>,
    writer_done: watch::Sender<bool>,
    inflight: AtomicUsize,
    /// 화면 연결이면 넘침이 시작될 때 부를 것(`Core::conn_overflow_started`). 인자는 세대.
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

    /// 마지막 넘침 세대가 아직 `epoch`일 때만 연결을 닫는다(세대 비교와 닫기가 한 잠금 안이다). 닫았으면 참.
    pub(crate) fn kill_if_epoch(&self, epoch: u64) -> bool {
        if !self.outbox.drain_if_last_epoch(epoch) {
            return false;
        }
        self.killed.send_replace(true);
        true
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
            Push::OverflowStarted(epoch) => match self.on_overflow.get() {
                Some(f) => f(epoch),
                // 넘침을 처리할 화면이 아니다(붙기 전). 닫는다.
                None => self.kill(),
            },
            Push::Closed => {
                if !self.is_killed() {
                    self.kill();
                }
            }
        }
    }

    /// 답을 넣는다. 자리가 없으면 연결을 닫는다. 답이 보낼 줄에 들어갔으면 참(닫혔거나 닫는 중이면 거짓).
    pub(crate) fn reply(&self, line: Vec<u8>) -> bool {
        let p = self.outbox.push_reply(line);
        self.after_push(p);
        queued(p)
    }

    /// 답을 넣고 세대 `epoch`의 넘침을 푼다(같은 잠금 안). (답이 들어갔는가, 풀었는가).
    pub(crate) fn reply_and_resume(&self, line: Vec<u8>, epoch: u64) -> (bool, bool) {
        let (p, resumed) = self.outbox.push_reply_and_resume(line, epoch);
        self.after_push(p);
        (queued(p), resumed)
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

    // 잡는 결함(검토 2, 2차 재검토 1): 쓰는 중인 줄을 세지 않거나, 넘침을 출력마다 다시 알리거나,
    // 앞 넘침의 늦은 완료가 다음 넘침을 푼다.
    #[tokio::test]
    async fn outbox_counts_everything_and_resumes_by_epoch() {
        let o = Outbox::with_limits(100, 200);
        assert_eq!(o.push_event(vec![b'o'; 40], true), Push::Queued);
        let first = o.next().await.unwrap(); // 쓰는 중: 40
        assert_eq!(o.push_reply(vec![b'r'; 40]), Push::Queued); // 80
        assert_eq!(o.push_event(vec![b'o'; 30], true), Push::OverflowStarted(1));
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
        // 줄을 다 써도 풀리지 않는다.
        o.done_writing(first.len());
        for _ in 0..2 {
            let l = o.next().await.unwrap();
            o.done_writing(l.len());
        }
        assert_eq!(o.push_event(vec![b'o'; 1], true), Push::Dropped);
        // 그 세대의 스냅숏 답과 함께 풀린다.
        assert_eq!(
            o.push_reply_and_resume(vec![b's'; 5], 1),
            (Push::Queued, true)
        );
        assert_eq!(o.push_event(vec![b'o'; 10], true), Push::Queued);
        // 둘째 넘침은 첫 세대의 늦은 완료로 풀리지 않는다.
        assert_eq!(
            o.push_event(vec![b'o'; 100], true),
            Push::OverflowStarted(2)
        );
        assert_eq!(
            o.push_reply_and_resume(vec![b's'; 5], 1),
            (Push::Queued, false)
        );
        assert_eq!(o.push_event(vec![b'o'; 1], true), Push::Dropped);
        assert_eq!(o.overflow_epoch(), Some(2));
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
            Push::OverflowStarted(1)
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
            Push::OverflowStarted(1)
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
