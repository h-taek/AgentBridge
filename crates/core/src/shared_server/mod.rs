//! 화면과 서버가 다른 프로세스인 하니스의 공유 서버를 쓰지 않을 때 끄기(spec/03 7.7절).
//!
//! 사용자의 하니스와 같은 서버라, 끄기 전에 Ergane 밖의 화면이 붙어 있는지 본다. 하니스마다 다른 것(끄는 명령, 도는
//! 대화 묻기)은 부르는 쪽이 갖는다.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::{Mutex, MutexGuard};

use crate::proc;

/// 마지막으로 쓴 뒤 끄기까지. 탭을 바로 다시 열 때 서버를 껐다 켜지 않는다.
pub(crate) const IDLE_WAIT: Duration = Duration::from_secs(30);
const LSOF_LIMIT: Duration = Duration::from_secs(5);

/// 서버를 쓰는 쪽과 끄는 쪽의 순서를 세운다. 쓰는 쪽은 붙거나 켜는 동안 `enter`를 쥐고, 끄는 쪽은 그 뒤로 아무도 쓰지
/// 않았을 때만 잠금을 쥔 채 끈다. 그래서 붙은 직후의 서버를 끄지 않는다.
pub(crate) struct Gate {
    /// 쓰거나 끄기를 예약할 때마다 하나씩 는다.
    turns: AtomicU64,
    lock: Mutex<()>,
}

impl Gate {
    pub const fn new() -> Gate {
        Gate {
            turns: AtomicU64::new(0),
            lock: Mutex::const_new(()),
        }
    }

    pub async fn enter(&self) -> MutexGuard<'_, ()> {
        let guard = self.lock.lock().await;
        self.turns.fetch_add(1, Ordering::SeqCst);
        guard
    }

    /// 이 프로세스가 서버를 쓴 적이 있는가.
    pub fn used(&self) -> bool {
        self.turns.load(Ordering::SeqCst) > 0
    }

    /// `wait` 동안 아무도 쓰지 않으면 `stop`을 돌린다. 그 사이 다시 부르면 앞의 것은 끄지 않는다.
    pub async fn stop_after(&self, wait: Duration, stop: impl AsyncFnOnce()) {
        let seen = self.turns.fetch_add(1, Ordering::SeqCst) + 1;
        tokio::time::sleep(wait).await;
        let _guard = self.lock.lock().await;
        if self.turns.load(Ordering::SeqCst) == seen {
            stop().await;
        }
    }
}

/// 서버 포트에 붙은 다른 프로세스가 있는가. 화면은 쉬는 동안에도 연결을 유지한다. 알아내지 못하면 `None`이다.
pub(crate) async fn has_clients(server_pid: u32, port: u16) -> Option<bool> {
    let mut command = Command::new("lsof");
    command.args(["-nP", &format!("-iTCP:{port}"), "-FpT"]);
    let out = proc::capture(&mut command, LSOF_LIMIT).await.ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (mut pid, mut listening, mut clients) = (0, false, false);
    for line in text.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.parse().ok()?;
        } else if line == "TST=LISTEN" {
            listening |= pid == server_pid;
        } else if line == "TST=ESTABLISHED" {
            clients |= pid != server_pid && pid != std::process::id();
        }
    }
    // 듣는 서버가 보이지 않으면 조회가 틀린 것이다. '붙은 화면이 없다'로 읽지 않는다.
    listening.then_some(clients)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;

    // 잡는 결함: 기다리는 동안 새 탭이 붙은 서버를 끈다. 탭을 열 때 재기 시작한 시간으로, 닫자마자 끈다.
    #[tokio::test]
    async fn only_the_latest_wait_without_a_use_stops() {
        let wait = Duration::from_millis(200);
        for (used, waited, want) in [
            (false, false, true),
            (true, false, false),
            (false, true, false),
        ] {
            let gate = Gate::new();
            let mut stopped = false;
            tokio::join!(gate.stop_after(wait, async || stopped = true), async {
                tokio::time::sleep(wait / 4).await;
                if used {
                    drop(gate.enter().await);
                }
                if waited {
                    gate.stop_after(wait, async || {}).await;
                }
            });
            assert_eq!(stopped, want);
        }
    }

    // 잡는 결함: Ergane 밖에서 연 화면이 붙어 있는데 없다고 본다. 우리 연결을 남의 화면으로 세어 영영 끄지 않는다.
    #[tokio::test]
    async fn only_other_processes_count_as_clients() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let me = std::process::id();
        let _ours = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let _ours_accepted = listener.accept().await.unwrap();
        assert_eq!(has_clients(me, port).await, Some(false));

        let _screen = Command::new("nc")
            .args(["127.0.0.1", &port.to_string()])
            .stdin(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let _screen_accepted = listener.accept().await.unwrap();
        assert_eq!(has_clients(me, port).await, Some(true));

        drop(listener);
        assert_eq!(has_clients(me, port).await, None);
    }
}
