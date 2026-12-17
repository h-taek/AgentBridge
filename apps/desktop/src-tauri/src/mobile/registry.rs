//! 도는 화면 스트림의 표(탭마다 하나)와 그 작업들의 끝 기다리기.
//!
//! 웹뷰가 보내는 `시작`·`멈춤`은 서로 다른 명령이라 백엔드에 닿는 순서가 뒤집힐 수 있다. 그래서 스트림마다 웹뷰가 매긴 순번(`seq`, 탭 안에서
//! 늘어난다)을 받아, 이미 멈춘 순번의 늦게 온 시작이나 더 새 스트림이 돌고 있을 때의 옛 시작은 버린다. 그렇지 않으면 탭이 없는데 스트림이 남는다.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{Notify, watch};

struct Running {
    generation: u64,
    seq: u64,
    stop: watch::Sender<bool>,
}

#[derive(Default)]
struct Table {
    running: HashMap<String, Running>,
    /// 탭마다 멈춘 순번의 최댓값. 이 이하의 시작은 늦게 온 것이다.
    stopped_up_to: HashMap<String, u64>,
}

#[derive(Default)]
pub struct Streams {
    table: Mutex<Table>,
    generation: AtomicU64,
}

impl Streams {
    /// 시작을 받아들인다. 받아들이면 세대 번호와 멈춤 신호를 돌려준다(같은 탭의 앞 스트림은 멈춘다). 이미 멈춘 순번이거나 더 새
    /// 스트림이 돌고 있으면 `None`이다.
    pub fn admit(&self, tab: &str, seq: u64) -> Option<(u64, watch::Receiver<bool>)> {
        let mut table = self.table.lock().unwrap();
        if table.stopped_up_to.get(tab).is_some_and(|&s| seq <= s) {
            return None;
        }
        if table.running.get(tab).is_some_and(|r| r.seq >= seq) {
            return None;
        }
        if let Some(old) = table.running.remove(tab) {
            let _ = old.stop.send(true);
        }
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let (stop, rx) = watch::channel(false);
        table.running.insert(
            tab.to_string(),
            Running {
                generation,
                seq,
                stop,
            },
        );
        Some((generation, rx))
    }

    /// `seq`까지의 스트림을 멈춘다. 그 순번 이하의 시작이 나중에 닿으면 버린다.
    pub fn stop(&self, tab: &str, seq: u64) {
        let mut table = self.table.lock().unwrap();
        let floor = table.stopped_up_to.entry(tab.to_string()).or_insert(0);
        *floor = (*floor).max(seq);
        if table.running.get(tab).is_some_and(|r| r.seq <= seq)
            && let Some(running) = table.running.remove(tab)
        {
            let _ = running.stop.send(true);
        }
    }

    /// 끝난 스트림을 표에서 뺀다(그사이 같은 탭에 새 스트림이 들어왔으면 그대로 둔다).
    pub fn forget(&self, tab: &str, generation: u64) {
        let mut table = self.table.lock().unwrap();
        if table
            .running
            .get(tab)
            .is_some_and(|r| r.generation == generation)
        {
            table.running.remove(tab);
        }
    }

    pub fn stop_all(&self) {
        for (_, running) in self.table.lock().unwrap().running.drain() {
            let _ = running.stop.send(true);
        }
    }
}

/// 스트림 작업이 몇 개 도는지. 앱이 끝날 때 정리(포트 제거·서버 죽이기)가 끝나길 기다리는 데 쓴다.
#[derive(Default)]
pub struct Tasks {
    count: AtomicUsize,
    changed: Notify,
}

/// 작업이 도는 동안 쥔다. 버려지면 센 수가 줄어 기다리는 쪽을 깨운다.
pub struct TaskGuard(Arc<Tasks>);

impl Tasks {
    pub fn enter(self: &Arc<Self>) -> TaskGuard {
        self.count.fetch_add(1, Ordering::SeqCst);
        TaskGuard(self.clone())
    }

    /// 도는 작업이 모두 끝나길 `limit`까지 기다린다. 다 끝났으면 `true`다.
    pub async fn wait_idle(&self, limit: Duration) -> bool {
        tokio::time::timeout(limit, async {
            loop {
                let notified = self.changed.notified();
                if self.count.load(Ordering::SeqCst) == 0 {
                    return;
                }
                notified.await;
            }
        })
        .await
        .is_ok()
    }
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        self.0.count.fetch_sub(1, Ordering::SeqCst);
        self.0.changed.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 탭을 닫아 보낸 멈춤이 시작보다 먼저 닿은 뒤 늦게 온 시작이 스트림을 띄워, 탭이 없는데 스트림이 남는다.
    #[test]
    fn a_start_that_arrives_after_its_own_stop_is_dropped() {
        let streams = Streams::default();
        streams.stop("tab", 5);
        assert!(streams.admit("tab", 5).is_none());
        assert!(streams.admit("tab", 4).is_none());
        assert!(streams.admit("tab", 6).is_some());
    }

    // 잡는 결함: 같은 탭에서 더 새 스트림이 이미 돌고 있는데 늦게 온 옛 시작이 그것을 밀어내거나, 새 시작이 옛 스트림을 안 멈춘다. 옛 스트림의
    // 끝 정리가 새 스트림을 표에서 지워 멈출 수 없게 되는 것도 막는다.
    #[test]
    fn newer_start_replaces_older_and_older_cannot_replace_newer() {
        let streams = Streams::default();
        let (g7, old_rx) = streams.admit("tab", 7).unwrap();
        assert!(streams.admit("tab", 6).is_none());
        let (_g8, _rx) = streams.admit("tab", 8).unwrap();
        assert!(*old_rx.borrow(), "새 시작이 옛 스트림을 멈추지 않았다");
        streams.forget("tab", g7);
        // 옛 스트림의 정리가 새 스트림을 지우지 않았으므로 멈춤이 새 스트림에 닿는다.
        streams.stop("tab", 8);
        assert!(streams.admit("tab", 8).is_none());
    }

    // 잡는 결함: 앱이 끝날 때 스트림 작업의 정리(포트 제거·서버 종료)를 기다리지 않아 adb 포트 연결이 남는다.
    #[tokio::test]
    async fn waiting_idle_returns_only_after_the_task_guard_is_dropped() {
        let tasks = Arc::new(Tasks::default());
        let guard = tasks.enter();
        assert!(!tasks.wait_idle(Duration::from_millis(50)).await);
        let waiter = {
            let tasks = tasks.clone();
            tokio::spawn(async move { tasks.wait_idle(Duration::from_secs(2)).await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(guard);
        assert!(waiter.await.unwrap());
    }
}
