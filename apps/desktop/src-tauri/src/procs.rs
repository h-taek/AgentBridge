//! 앱이 띄운 외부 명령(`git`·`gh`)의 추적과 종료 처리.
//!
//! 두 실행기는 명령의 future가 버려질 때 자식 하나만 죽이는 `kill_on_drop`을 쓴다. 앱이 끝날 때는 future가 버려지지 않고 런타임이 그냥
//! 사라져서, 커밋 훅이나 PR Checkout이 앱이 사라진 뒤에도 저장소를 바꿀 수 있다. 그래서 자식을 새 프로세스 그룹으로 띄우고(`process_group(0)`)
//! 여기에 등록해 두었다가, 앱을 끝낼 때 그룹째 끝낸다.
//!
//! - 읽기 명령은 남기는 것이 없으니 바로 그룹을 끝낸다.
//! - 쓰기 명령(커밋·체크아웃·병합·푸시 등)은 끝날 때까지 짧게(`WRITE_GRACE`) 기다린다. 그 안에 못 끝나면 SIGTERM, 잠깐 뒤 SIGKILL이다.
//! - 끝내기 시작한 뒤에 띄운 명령은 등록하는 순간 그룹이 끝난다.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// 앱을 끝낼 때 쓰기 명령이 끝나길 기다리는 시간.
pub const WRITE_GRACE: Duration = Duration::from_secs(5);
/// SIGTERM을 보낸 뒤 SIGKILL을 보내기까지.
const TERM_GRACE: Duration = Duration::from_millis(500);
const POLL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy)]
struct Entry {
    pgid: i32,
    write: bool,
}

#[derive(Default)]
struct Table {
    running: HashMap<u64, Entry>,
    closing: bool,
}

#[derive(Default)]
pub struct Procs {
    table: Mutex<Table>,
    next: AtomicU64,
}

/// 등록한 명령이 끝나면(또는 future가 버려지면) 버려져 표에서 지운다.
pub struct Tracked<'a> {
    procs: &'a Procs,
    id: Option<u64>,
}

impl Drop for Tracked<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.procs.table.lock().unwrap().running.remove(&id);
        }
    }
}

/// 앱 전체가 쓰는 표.
pub static PROCS: std::sync::LazyLock<Procs> = std::sync::LazyLock::new(Procs::default);

impl Procs {
    /// 새 프로세스 그룹으로 띄운 자식(`pid` = 그룹 번호)을 등록한다. 앱을 끝내는 중이면 그 자리에서 그룹을 끝낸다.
    pub fn track(&self, pid: Option<u32>, write: bool) -> Tracked<'_> {
        let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()) else {
            return Tracked {
                procs: self,
                id: None,
            };
        };
        let mut table = self.table.lock().unwrap();
        if table.closing {
            drop(table);
            signal_group(pid, libc::SIGKILL);
            return Tracked {
                procs: self,
                id: None,
            };
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        table.running.insert(id, Entry { pgid: pid, write });
        Tracked {
            procs: self,
            id: Some(id),
        }
    }

    fn snapshot(&self, write: Option<bool>) -> Vec<i32> {
        let table = self.table.lock().unwrap();
        table
            .running
            .values()
            .filter(|e| write.is_none_or(|w| e.write == w))
            .map(|e| e.pgid)
            .collect()
    }

    /// 앱을 끝낼 때 부른다: 읽기 명령은 바로 끝내고, 쓰기 명령은 `write_grace`까지 기다린 뒤 끝낸다.
    pub async fn finish(&self, write_grace: Duration) {
        self.table.lock().unwrap().closing = true;
        for pgid in self.snapshot(Some(false)) {
            signal_group(pgid, libc::SIGKILL);
        }
        let deadline = Instant::now() + write_grace;
        while !self.snapshot(Some(true)).is_empty() && Instant::now() < deadline {
            tokio::time::sleep(POLL).await;
        }
        let rest = self.snapshot(None);
        if rest.is_empty() {
            return;
        }
        tracing::warn!(
            "앱을 끝내며 끝나지 않은 git·gh 명령 {}개를 끝낸다",
            rest.len()
        );
        for pgid in &rest {
            signal_group(*pgid, libc::SIGTERM);
        }
        let deadline = Instant::now() + TERM_GRACE;
        while !self.snapshot(None).is_empty() && Instant::now() < deadline {
            tokio::time::sleep(POLL).await;
        }
        for pgid in self.snapshot(None) {
            signal_group(pgid, libc::SIGKILL);
        }
    }
}

pub(crate) fn signal_group(pgid: i32, signal: i32) {
    // 음수 pid는 프로세스 그룹이다. 이미 끝난 그룹이면 ESRCH라 무시한다.
    unsafe {
        libc::kill(-pgid, signal);
    }
}

/// 앱이 끝날 때 한 번 부른다(`lib.rs`).
pub fn on_exit() {
    tauri::async_runtime::block_on(PROCS.finish(WRITE_GRACE));
}

/// git 하위 명령이 저장소·인덱스·설정을 바꿀 수 있나. 읽기로 확인된 것만 읽기이고 모르는 것은 쓰기로 본다(종료 때 조금 더 기다릴 뿐이다).
pub fn git_writes(args: &[&str]) -> bool {
    match args.first().copied() {
        Some(
            "status" | "diff" | "log" | "show" | "rev-parse" | "rev-list" | "ls-files" | "ls-tree"
            | "cat-file" | "for-each-ref" | "show-ref" | "symbolic-ref" | "merge-base"
            | "check-ref-format" | "remote",
        ) => args
            .iter()
            .skip(1)
            .any(|a| matches!(*a, "add" | "remove" | "rm" | "set-url")),
        Some("worktree") => args.get(1) != Some(&"list"),
        _ => true,
    }
}

/// gh 명령이 GitHub나 로컬 저장소를 바꿀 수 있나. 모르는 것은 쓰기로 본다.
pub fn gh_writes(args: &[&str]) -> bool {
    match (args.first().copied(), args.get(1).copied()) {
        (Some("pr"), Some("view" | "list" | "checks" | "diff" | "status")) => false,
        (Some("issue"), Some("view" | "list")) => false,
        (Some("api"), _) => args.iter().any(|a| {
            matches!(
                *a,
                "-X" | "--method" | "-f" | "-F" | "--field" | "--raw-field" | "--input"
            )
        }),
        (Some("auth"), Some("status")) => false,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{ExitStatus, Stdio};
    use std::sync::Arc;
    use tokio::process::Command;
    use tokio::task::JoinHandle;

    /// 새 프로세스 그룹으로 `script`를 띄우고 `Procs`에 등록한다. 끝나면 등록을 지운다(실행기와 같다).
    fn run(procs: &Arc<Procs>, script: &str, write: bool) -> JoinHandle<ExitStatus> {
        let mut child = Command::new("sh")
            .args(["-c", script])
            .process_group(0)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let procs = Arc::clone(procs);
        // 등록이 끝난 뒤에 돌려준다(`finish`가 먼저 보면 등록이 없어 아무것도 안 끝낸다).
        let tracked = procs.track(child.id(), write);
        let id = tracked.id;
        std::mem::forget(tracked);
        tokio::spawn(async move {
            let status = child.wait().await.unwrap();
            if let Some(id) = id {
                procs.table.lock().unwrap().running.remove(&id);
            }
            status
        })
    }

    fn alive(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    // 잡는 결함: 앱을 끝내도 읽기 명령(자식·손자)이 남아 계속 돈다. 읽기를 쓰기처럼 기다려 종료가 늦어진다.
    #[tokio::test]
    async fn a_read_command_group_is_ended_at_once() {
        let procs = Arc::new(Procs::default());
        let job = run(&procs, "sleep 30 & wait", false);
        let started = Instant::now();
        procs.finish(Duration::from_secs(5)).await;
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "읽기를 기다렸다"
        );
        assert!(!job.await.unwrap().success());
    }

    // 잡는 결함: 쓰기 명령을 앱이 끝난다고 바로 죽여 커밋·체크아웃이 반쯤 된 채 저장소가 남는다. 짧은 시간 안에 끝나는 것은 기다린다.
    #[tokio::test]
    async fn a_write_command_that_finishes_within_the_grace_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("done");
        let procs = Arc::new(Procs::default());
        let job = run(
            &procs,
            &format!("sleep 0.3; echo ok > {}", marker.display()),
            true,
        );
        procs.finish(Duration::from_secs(5)).await;
        assert!(job.await.unwrap().success());
        assert!(marker.exists());
    }

    // 잡는 결함: 시한 안에 안 끝나는 쓰기 명령이 앱이 사라진 뒤에도 돈다. 자식만 죽이면 그 자식이 띄운 손자(커밋 훅 등)가 남는다.
    #[tokio::test]
    async fn a_write_command_past_the_grace_is_ended_with_its_children() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("grandchild");
        let procs = Arc::new(Procs::default());
        let job = run(
            &procs,
            &format!("sleep 30 & echo $! > {}; wait", pidfile.display()),
            true,
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        let grandchild: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(alive(grandchild));
        procs.finish(Duration::from_millis(200)).await;
        assert!(!job.await.unwrap().success());
        for _ in 0..40 {
            if !alive(grandchild) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("손자 프로세스가 남았다");
    }

    // 잡는 결함: 끝내기 시작한 뒤에 들어온 명령(닫히는 창이 마지막으로 보낸 요청)이 앱이 사라진 뒤에도 돈다.
    #[tokio::test]
    async fn a_command_started_after_finish_is_ended_when_tracked() {
        let procs = Arc::new(Procs::default());
        procs.finish(Duration::ZERO).await;
        let job = run(&procs, "sleep 30", true);
        let status = tokio::time::timeout(Duration::from_secs(3), job)
            .await
            .unwrap()
            .unwrap();
        assert!(!status.success());
    }

    // 잡는 결함: 쓰기 명령을 읽기로 가려 종료 때 기다리지 않고 죽이거나(반쯤 쓴 저장소), 읽기를 쓰기로 가려 종료를 늦춘다. 모르는 명령은 쓰기다.
    #[test]
    fn classifies_what_can_change_a_repository() {
        for write in [
            vec!["commit", "-m", "x"],
            vec!["switch", "main"],
            vec!["push"],
            vec!["add", "--", "a"],
            vec!["worktree", "add", "x"],
            vec!["somethingnew"],
        ] {
            assert!(git_writes(&write), "git {write:?}");
        }
        for read in [
            vec!["status", "--porcelain"],
            vec!["worktree", "list"],
            vec!["remote"],
            vec!["rev-parse", "HEAD"],
        ] {
            assert!(!git_writes(&read), "git {read:?}");
        }
        for write in [
            vec!["pr", "merge", "1"],
            vec!["pr", "checkout", "1"],
            vec!["pr", "review", "1"],
            vec!["api", "x", "--method", "POST"],
        ] {
            assert!(gh_writes(&write), "gh {write:?}");
        }
        for read in [
            vec!["pr", "view", "1"],
            vec!["api", "--paginate", "repos/a/b/pulls"],
            vec!["issue", "list"],
        ] {
            assert!(!gh_writes(&read), "gh {read:?}");
        }
    }
}
