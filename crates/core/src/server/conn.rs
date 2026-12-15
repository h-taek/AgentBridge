//! 연결 하나의 보낼 줄과 생존 상태.
//!
//! - 보낼 줄 상한 4MiB는 답·이벤트·쓰는 중인 줄을 모두 센다(spec/03 7.3절).
//! - `session.output`이 넘치면 그 화면 몫만 버리고 넘침을 한 번만 알린다. 줄을 다 비우면(따라잡으면) 다시 알릴 수 있다.
//! - 답이나 제어 이벤트를 담을 자리가 없으면 그 연결을 닫는다.
//! - 연결마다 진행 중인 요청은 256개까지다.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::{Notify, watch};

/// 화면 하나의 보낼 줄 상한(spec/03 7.3절).
pub const QUEUE_LIMIT: usize = 4 * 1024 * 1024;
/// 연결 하나에서 동시에 진행 중인 요청 상한.
pub const MAX_INFLIGHT: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Push {
    Queued,
    /// `session.output`을 버렸다(이미 넘친 상태).
    Dropped,
    /// 이번에 처음 넘쳤다. 넘침 처리를 한 번 띄운다.
    OverflowStarted,
    /// 담을 수 없어 연결을 닫았거나 이미 닫혔다.
    Closed,
}

#[derive(Default)]
struct State {
    replies: VecDeque<Vec<u8>>,
    /// (비울 수 있는가 = `session.output`, 줄)
    events: VecDeque<(bool, Vec<u8>)>,
    queued: usize,
    writing: usize,
    overflowed: bool,
    /// 더 받지 않고 남은 줄만 보낸다.
    draining: bool,
}

/// 연결 하나의 보낼 줄.
pub(crate) struct Outbox {
    state: Mutex<State>,
    notify: Notify,
    limit: usize,
}

impl Default for Outbox {
    fn default() -> Self {
        Outbox::with_limit(QUEUE_LIMIT)
    }
}

impl Outbox {
    pub(crate) fn with_limit(limit: usize) -> Outbox {
        Outbox {
            state: Mutex::default(),
            notify: Notify::new(),
            limit,
        }
    }

    fn total(s: &State) -> usize {
        s.queued + s.writing
    }

    pub(crate) fn push_reply(&self, line: Vec<u8>) -> Push {
        let mut s = self.state.lock().expect("outbox");
        if s.draining {
            return Push::Closed;
        }
        if Self::total(&s) + line.len() > self.limit {
            return Push::Closed;
        }
        s.queued += line.len();
        s.replies.push_back(line);
        drop(s);
        self.notify.notify_one();
        Push::Queued
    }

    pub(crate) fn push_event(&self, line: Vec<u8>, droppable: bool) -> Push {
        let mut s = self.state.lock().expect("outbox");
        if s.draining {
            return Push::Closed;
        }
        if droppable && s.overflowed {
            return Push::Dropped;
        }
        if Self::total(&s) + line.len() > self.limit {
            if !droppable {
                return Push::Closed;
            }
            s.events.retain(|(d, _)| !d);
            s.queued = s.replies.iter().map(Vec::len).sum::<usize>()
                + s.events.iter().map(|(_, l)| l.len()).sum::<usize>();
            s.overflowed = true;
            return Push::OverflowStarted;
        }
        s.queued += line.len();
        s.events.push_back((droppable, line));
        drop(s);
        self.notify.notify_one();
        Push::Queued
    }

    /// 다음에 쓸 줄. 꺼낸 줄은 `done_writing` 전까지 상한에 든다. 다 보냈고 더 받지 않으면 `None`.
    pub(crate) async fn next(&self) -> Option<Vec<u8>> {
        loop {
            {
                let mut s = self.state.lock().expect("outbox");
                let line = s
                    .replies
                    .pop_front()
                    .or_else(|| s.events.pop_front().map(|(_, l)| l));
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

    /// 꺼낸 줄을 다 썼다. 줄이 다 비면 넘침 표시를 푼다.
    pub(crate) fn done_writing(&self, len: usize) {
        let mut s = self.state.lock().expect("outbox");
        s.writing -= len;
        if Self::total(&s) == 0 {
            s.overflowed = false;
        }
    }

    /// 더 받지 않고 남은 줄만 보낸다.
    pub(crate) fn drain(&self) {
        self.state.lock().expect("outbox").draining = true;
        self.notify.notify_one();
    }
}

/// 연결 하나의 공유 상태.
pub(crate) struct ConnShared {
    pub id: u64,
    pub outbox: Outbox,
    killed: watch::Sender<bool>,
    writer_done: watch::Sender<bool>,
    pub inflight: AtomicUsize,
}

impl ConnShared {
    pub(crate) fn new(id: u64) -> ConnShared {
        ConnShared {
            id,
            outbox: Outbox::default(),
            killed: watch::channel(false).0,
            writer_done: watch::channel(false).0,
            inflight: AtomicUsize::new(0),
        }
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

    /// 진행 중인 요청을 하나 더한다. 상한이면 거짓.
    pub(crate) fn try_begin_request(&self) -> bool {
        self.inflight
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < MAX_INFLIGHT).then_some(n + 1)
            })
            .is_ok()
    }

    pub(crate) fn end_request(&self) {
        self.inflight.fetch_sub(1, Ordering::SeqCst);
    }

    /// 답을 넣는다. 자리가 없으면 연결을 닫는다.
    pub(crate) fn reply(&self, line: Vec<u8>) {
        if self.outbox.push_reply(line) == Push::Closed && !self.is_killed() {
            self.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함(검토 2): 쓰는 중인 줄을 세지 않아 상한을 넘거나, 넘침을 출력마다 다시 알리거나, 답이 무한히 쌓인다.
    #[tokio::test]
    async fn outbox_counts_everything_and_signals_once() {
        let o = Outbox::with_limit(100);
        assert_eq!(o.push_event(vec![b'o'; 40], true), Push::Queued);
        let first = o.next().await.unwrap(); // 쓰는 중: 40
        assert_eq!(o.push_reply(vec![b'r'; 40]), Push::Queued); // 80
        assert_eq!(o.push_event(vec![b'o'; 30], true), Push::OverflowStarted);
        assert_eq!(
            o.push_event(vec![b'o'; 1], true),
            Push::Dropped,
            "넘친 동안은 다시 알리지 않는다"
        );
        assert_eq!(
            o.push_event(vec![b'c'; 30], false),
            Push::Closed,
            "제어 이벤트를 담을 자리가 없으면 닫는다"
        );
        assert_eq!(
            o.push_reply(vec![b'r'; 30]),
            Push::Closed,
            "답을 담을 자리가 없으면 닫는다"
        );
        o.done_writing(first.len());
        let r = o.next().await.unwrap();
        o.done_writing(r.len());
        assert_eq!(
            o.push_event(vec![b'o'; 10], true),
            Push::Queued,
            "따라잡은 뒤에는 다시 받는다"
        );
    }
}
