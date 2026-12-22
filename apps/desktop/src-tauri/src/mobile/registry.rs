//! 도는 화면 스트림의 표(탭마다 하나)와 그 작업들의 끝 기다리기.
//!
//! 스트림 번호는 백엔드가 매겨 `mobile_stream_start`가 돌려준다. 웹뷰는 그 번호로만 자기 스트림을 멈춘다(`mobile_stream_stop`). 웹뷰가 다시
//! 로드돼 앞 문서의 기억이 사라져도 새 시작은 늘 받아들여지고, 같은 탭의 앞 스트림은 멈춘다(앞 문서의 채널은 이미 죽어 있다).
//!
//! 멈춘 스트림도 서버·adb 포트 연결을 치우는 데 시간이 걸린다. 같은 탭이나 같은 기기의 새 시작은 그 정리가 끝난 뒤에 시작해야 한다
//! (`Admission::wait_for`). 정리가 끝나면 스트림 작업이 `DoneGuard`를 버려 알린다.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{Notify, watch};

struct Running {
    id: u64,
    device: String,
    stop: watch::Sender<bool>,
    finished: watch::Receiver<bool>,
}

/// 멈추라는 신호를 받았지만 아직 정리 중인 스트림.
struct Winding {
    tab: String,
    device: String,
    finished: watch::Receiver<bool>,
}

#[derive(Default)]
struct Table {
    running: HashMap<String, Running>,
    winding: Vec<Winding>,
}

impl Table {
    fn wind_down(&mut self, tab: &str, running: Running) {
        let _ = running.stop.send(true);
        self.winding.push(Winding {
            tab: tab.to_string(),
            device: running.device,
            finished: running.finished,
        });
    }
}

#[derive(Default)]
pub struct Streams {
    table: Mutex<Table>,
    next_id: AtomicU64,
}

/// 스트림 작업이 끝나면(정리까지) 버려져 '끝남'을 알린다. 작업이 패닉해도 알린다.
pub struct DoneGuard(watch::Sender<bool>);

impl Drop for DoneGuard {
    fn drop(&mut self) {
        let _ = self.0.send(true);
    }
}

/// 받아들인 시작.
pub struct Admission {
    /// 백엔드가 매긴 스트림 번호. 웹뷰가 멈출 때 쓴다.
    pub id: u64,
    pub stop: watch::Receiver<bool>,
    pub done: DoneGuard,
    /// 시작하기 전에 끝나길 기다릴 앞 스트림들의 정리(같은 탭이나 같은 기기).
    pub wait_for: Vec<watch::Receiver<bool>>,
}

impl Streams {
    /// 시작을 받아들인다. 같은 탭의 앞 스트림은 멈춘다. `device`는 기기 식별 글이다(같은 기기의 정리도 기다리게 한다).
    pub fn admit(&self, tab: &str, device: &str) -> Admission {
        let mut table = self.table.lock().unwrap();
        if let Some(old) = table.running.remove(tab) {
            table.wind_down(tab, old);
        }
        table.winding.retain(|w| !*w.finished.borrow());
        let wait_for = table
            .winding
            .iter()
            .filter(|w| w.tab == tab || w.device == device)
            .map(|w| w.finished.clone())
            .collect();
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let (stop_tx, stop) = watch::channel(false);
        let (done_tx, finished) = watch::channel(false);
        table.running.insert(
            tab.to_string(),
            Running {
                id,
                device: device.to_string(),
                stop: stop_tx,
                finished,
            },
        );
        Admission {
            id,
            stop,
            done: DoneGuard(done_tx),
            wait_for,
        }
    }

    /// 번호가 `id`인 스트림을 멈춘다. 그 탭에서 이미 다른 스트림으로 바뀌었으면 아무것도 하지 않는다.
    pub fn stop(&self, tab: &str, id: u64) {
        let mut table = self.table.lock().unwrap();
        if table.running.get(tab).is_some_and(|r| r.id == id)
            && let Some(running) = table.running.remove(tab)
        {
            table.wind_down(tab, running);
        }
    }

    /// 끝난 스트림을 표에서 뺀다(그사이 같은 탭에 새 스트림이 들어왔으면 그대로 둔다).
    pub fn forget(&self, tab: &str, id: u64) {
        let mut table = self.table.lock().unwrap();
        if table.running.get(tab).is_some_and(|r| r.id == id) {
            table.running.remove(tab);
        }
    }

    /// 이름이 `prefix`로 시작하는 탭의 스트림을 모두 멈춘다.
    pub fn stop_prefix(&self, prefix: &str) {
        let mut table = self.table.lock().unwrap();
        let (mine, rest): (HashMap<_, _>, HashMap<_, _>) = table
            .running
            .drain()
            .partition(|(tab, _)| tab.starts_with(prefix));
        table.running = rest;
        for (tab, running) in mine {
            table.wind_down(&tab, running);
        }
    }

    pub fn stop_all(&self) {
        let mut table = self.table.lock().unwrap();
        let all: Vec<(String, Running)> = table.running.drain().collect();
        for (tab, running) in all {
            table.wind_down(&tab, running);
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

    // 잡는 결함: 웹뷰를 다시 불러온 뒤(앞 문서의 기억이 사라짐) 같은 탭의 새 시작이 앞 문서가 남긴 스트림이나 멈춘 기록 때문에 조용히 버려진다.
    #[test]
    fn a_reloaded_webview_can_always_start_its_tab_again() {
        let streams = Streams::default();
        let first = streams.admit("tab", "ios|U1");
        streams.stop("tab", first.id);
        let second = streams.admit("tab", "ios|U1");
        // 다시 불러온 문서는 앞 스트림을 멈추지 못했다(채널이 죽었을 뿐 표에는 남아 있다). 새 시작이 그것을 밀어낸다.
        let third = streams.admit("tab", "ios|U1");
        assert!(
            *second.stop.borrow(),
            "새 시작이 남은 앞 스트림을 멈추지 않았다"
        );
        assert!(!*third.stop.borrow());
        assert!(third.id > second.id && second.id > first.id);
    }

    // 잡는 결함: 옛 스트림의 번호로 늦게 온 멈춤이 같은 탭의 새 스트림까지 멈추거나, 옛 스트림의 끝 정리가 새 스트림을 표에서 지운다.
    #[test]
    fn a_stale_stop_or_forget_leaves_the_newer_stream_alone() {
        let streams = Streams::default();
        let old = streams.admit("tab", "ios|U1");
        let new = streams.admit("tab", "ios|U1");
        streams.stop("tab", old.id);
        streams.forget("tab", old.id);
        assert!(!*new.stop.borrow());
        streams.stop("tab", new.id);
        assert!(*new.stop.borrow());
    }

    // 잡는 결함: 멈춘 스트림이 서버·포트 연결을 치우는 중인데 같은 탭(또는 같은 기기)의 새 시작이 겹쳐 시작한다. 다른 탭·다른 기기는 기다리지 않는다.
    #[test]
    fn a_new_start_waits_for_the_cleanup_of_the_same_tab_or_device_only() {
        let streams = Streams::default();
        let a = streams.admit("tab1", "android|Pixel_8");
        let other = streams.admit("tab2", "ios|U1");
        streams.stop("tab1", a.id);
        streams.stop("tab2", other.id);
        let same_tab = streams.admit("tab1", "android|Pixel_9");
        assert_eq!(same_tab.wait_for.len(), 1);
        let same_device = streams.admit("tab3", "android|Pixel_8");
        assert_eq!(same_device.wait_for.len(), 1);
        assert!(!*same_device.wait_for[0].borrow());
        drop(a.done);
        assert!(
            *same_device.wait_for[0].borrow(),
            "정리가 끝났다는 알림이 안 갔다"
        );
        // 끝난 정리는 다음 시작이 기다리지 않는다.
        assert!(streams.admit("tab4", "android|Pixel_8").wait_for.is_empty());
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
