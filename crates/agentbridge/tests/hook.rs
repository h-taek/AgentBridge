//! `agentbridge hook`: core 없음·TTY stdin·끝나지 않는 stdin(spec/03 10.3절).

mod common;

use std::io::Write;
use std::os::fd::{FromRawFd, OwnedFd};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agentbridge_core::Core;
use agentbridge_core::contracts::fake::FakeSessionDirectory;
use agentbridge_core::protocol::{HookOutput, methods};

/// 받은 stdin을 적어 두고 `{"decision":"seen"}`으로 답하는 core.
async fn recording_core(home: &std::path::Path) -> (Core, Arc<Mutex<Vec<String>>>) {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let s2 = seen.clone();
    let core = Core::start_in_process_with(home, false, move |r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
        r.handle::<methods::HookEvent, _, _>(move |_ctx, p| {
            let s = s2.clone();
            async move {
                s.lock().unwrap().push(p.stdin);
                Ok(HookOutput { decision: Some("seen".into()), ..Default::default() })
            }
        });
    })
    .await
    .unwrap();
    (core, seen)
}

fn hook_cmd(home: &std::path::Path) -> std::process::Command {
    let mut c = common::command(home);
    c.args(["hook", "--agent", "claude", "--event", "Stop"])
        .env("AGENTBRIDGE_WS_DIR", home.join("agentbridge/workspaces/app-1a2b"))
        .env("AGENTBRIDGE_WS_SESSION", "s1");
    c
}

// 잡는 결함: core가 없을 때 헬퍼가 오류 글을 내거나 0이 아닌 코드로 끝나 하니스가 턴을 실패로 본다.
#[test]
fn no_core_gives_empty_response() {
    let home = common::temp_home();
    let out = hook_cmd(home.path()).stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), r#"{"suppressOutput":true}"#);
}

// 잡는 결함: 사람이 터미널에서 헬퍼를 부르면 stdin을 기다리며 멈춘다.
#[tokio::test(flavor = "multi_thread")]
async fn tty_stdin_is_empty() {
    let home = common::temp_home();
    let (_core, seen) = recording_core(home.path()).await;
    let (mut master, mut slave) = (0, 0);
    // SAFETY: openpty는 넘긴 두 정수에 새 fd를 쓴다.
    let rc = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
    assert_eq!(rc, 0);
    // SAFETY: openpty가 돌려준 fd를 하나씩 소유한다.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    // TTY를 알아보지 못하면 읽기가 끝나지 않는다. 5초 뒤 단말을 닫아 시간 단언으로 실패하게 한다.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        drop(master);
    });
    let mut cmd = hook_cmd(home.path());
    let started = Instant::now();
    let out = tokio::task::spawn_blocking(move || cmd.stdin(Stdio::from(slave)).output().unwrap()).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), r#"{"decision":"seen"}"#);
    assert_eq!(*seen.lock().unwrap(), vec![String::new()]);
}

// 잡는 결함: 하니스가 stdin을 닫지 않으면 헬퍼가 끝없이 기다려 턴이 멈춘다.
#[tokio::test(flavor = "multi_thread")]
async fn open_stdin_is_cut_at_200ms() {
    let home = common::temp_home();
    let (_core, seen) = recording_core(home.path()).await;
    let mut child = hook_cmd(home.path()).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(br#"{"session_id":"x"}"#).unwrap();
    stdin.flush().unwrap();
    // 200ms에서 끊지 않으면 끝나지 않는다. 5초 뒤 닫아 시간 단언으로 실패하게 한다.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        drop(stdin);
    });
    let started = Instant::now();
    let out = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap()).await.unwrap();
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(150) && took < Duration::from_secs(3), "걸린 시간 {took:?}");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(*seen.lock().unwrap(), vec![r#"{"session_id":"x"}"#.to_owned()]);
}
