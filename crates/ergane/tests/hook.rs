//! `ergane hook`: core 없음·TTY stdin·끝나지 않는 stdin(spec/03 10.3절).

mod common;

use std::collections::BTreeMap;
use std::io::Write;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ergane_core::Core;
use ergane_core::contracts::fake::FakeSessionDirectory;
use ergane_core::contracts::{PtyHost, SpawnPlan};
use ergane_core::protocol::{HookOutput, methods};
use ergane_core::pty_host::SystemPtyHost;
use ergane_core::types::SessionKind;

/// 받은 stdin을 적어 두고 `{"decision":"seen"}`으로 답하는 core. 헬퍼가 `CLAUDE_CODE_ENTRYPOINT`를 실어 보내면 그 값으로 답한다.
async fn recording_core(home: &std::path::Path) -> (Core, Arc<Mutex<Vec<String>>>) {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let s2 = seen.clone();
    let core = Core::start_in_process_with(home, false, move |r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
        r.handle::<methods::HookEvent, _, _>(move |_ctx, p| {
            let s = s2.clone();
            async move {
                s.lock().unwrap().push(p.stdin);
                Ok(HookOutput {
                    decision: Some(p.env.claude_code_entrypoint.unwrap_or("seen".into())),
                    ..Default::default()
                })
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
        .env("ERGANE_WS_DIR", home.join("ergane/workspaces/app-1a2b"))
        .env("ERGANE_WS_SESSION", "s1");
    c
}

// 잡는 결함: core가 없을 때 헬퍼가 오류 글을 내거나 0이 아닌 코드로 끝나 하니스가 턴을 실패로 본다.
#[test]
fn no_core_gives_empty_response() {
    let home = common::temp_home();
    let out = hook_cmd(home.path()).stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        r#"{"suppressOutput":true}"#
    );
}

// 잡는 결함: 사람이 터미널에서 헬퍼를 부르면 stdin을 기다리며 멈춘다. 헬퍼가 `CLAUDE_CODE_ENTRYPOINT`를 싣지 않아 core가
// `claude -p`의 신호를 가르지 못한다.
#[tokio::test(flavor = "multi_thread")]
async fn tty_stdin_is_empty() {
    let home = common::temp_home();
    let (_core, seen) = recording_core(home.path()).await;
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    env.retain(|k, _| !k.starts_with("ERGANE_") && !common::CLEARED_ENV.contains(&k.as_str()));
    let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
    for (k, v) in ergane_platform::env::isolated(home.path()) {
        env.insert(k.to_owned(), text(&v));
    }
    let ws = home.path().join("ergane/workspaces/app-1a2b");
    env.extend([
        ("ERGANE_WS_DIR".to_owned(), text(&ws)),
        ("ERGANE_WS_SESSION".to_owned(), "s1".to_owned()),
        ("CLAUDE_CODE_ENTRYPOINT".to_owned(), "sdk-cli".to_owned()),
    ]);
    let args = ["hook", "--agent", "claude", "--event", "Stop"];
    let terminal = SystemPtyHost
        .spawn(SpawnPlan {
            program: common::BIN.into(),
            args: args.map(str::to_owned).into(),
            env,
            cwd: home.path().to_owned(),
            cols: 80,
            rows: 24,
            kind: SessionKind::Shell,
            replay_dir: home.path().join("session"),
        })
        .unwrap();
    // 단말에 입력 한 줄을 미리 넣는다. TTY를 알아보지 못하면 이것을 읽어 core에 보낸다.
    terminal.write(b"typed\n").unwrap();
    tokio::time::timeout(Duration::from_secs(20), terminal.wait())
        .await
        .expect("표준 입력을 기다리며 멈췄다");
    let screen = terminal.screen_text();
    assert!(screen.contains(r#"{"decision":"sdk-cli"}"#), "{screen}");
    assert_eq!(*seen.lock().unwrap(), vec![String::new()]);
}

// 잡는 결함: 하니스가 stdin을 닫지 않으면 헬퍼가 끝없이 기다려 턴이 멈춘다.
#[tokio::test(flavor = "multi_thread")]
async fn open_stdin_is_cut_at_200ms() {
    let home = common::temp_home();
    let (_core, seen) = recording_core(home.path()).await;
    let mut child = hook_cmd(home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(br#"{"session_id":"x"}"#).unwrap();
    stdin.flush().unwrap();
    // 200ms에서 끊지 않으면 끝나지 않는다. 5초 뒤 닫아 시간 단언으로 실패하게 한다.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        drop(stdin);
    });
    let started = Instant::now();
    let out = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap())
        .await
        .unwrap();
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(190) && took < Duration::from_millis(1500),
        "걸린 시간 {took:?}"
    );
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        *seen.lock().unwrap(),
        vec![r#"{"session_id":"x"}"#.to_owned()]
    );
}

/// stdin 파이프에 `data`를 넣고 헬퍼를 돌린 뒤, 헬퍼가 끝났을 때 파이프에 남은 것을 돌려준다(헬퍼가 읽지 않았으면 그대로).
fn left_in_stdin(mut cmd: std::process::Command, data: &[u8]) -> (String, Vec<u8>) {
    let (mut reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(data).unwrap();
    let out = cmd
        .stdin(Stdio::from(reader.try_clone().unwrap()))
        .output()
        .unwrap();
    drop(writer); // 남은 것을 읽을 수 있게 쓰는 쪽을 닫는다.
    let mut left = Vec::new();
    std::io::Read::read_to_end(&mut reader, &mut left).unwrap();
    (String::from_utf8(out.stdout).unwrap(), left)
}

// 잡는 결함(검토 13): 우리 앱 밖 세션의 훅도 stdin을 기다려 하니스 턴마다 200ms를 더 쓴다.
#[test]
fn no_identity_skips_stdin() {
    let home = common::temp_home();
    let mut cmd = common::command(home.path());
    cmd.args(["hook", "--agent", "codex", "--event", "Stop"]);
    let (out, left) = left_in_stdin(cmd, b"{}");
    assert_eq!(out.trim(), r#"{"suppressOutput":true}"#);
    assert_eq!(left, b"{}", "신원이 없으면 stdin을 읽지 않아야 한다");
}

// 잡는 결함(재검토 8): 저장소 루트 밖 ERGANE_WS_DIR여도 stdin을 먼저 읽고 기다린다.
#[test]
fn outside_root_skips_stdin() {
    let home = common::temp_home();
    let mut cmd = common::command(home.path());
    cmd.args(["hook", "--agent", "codex", "--event", "Stop"])
        .env("ERGANE_WS_DIR", "/tmp/elsewhere/workspaces/app-1a2b")
        .env("ERGANE_WS_SESSION", "s1");
    let (out, left) = left_in_stdin(cmd, b"{}");
    assert_eq!(out.trim(), r#"{"suppressOutput":true}"#);
    assert_eq!(left, b"{}", "루트 밖이면 stdin을 읽지 않아야 한다");
}

// 잡는 결함(검토 13): 훅 stdin을 크기 제한 없이 모아 core에 그대로 보낸다.
#[tokio::test(flavor = "multi_thread")]
async fn stdin_is_capped_at_1mib() {
    let home = common::temp_home();
    let (_core, seen) = recording_core(home.path()).await;
    let mut child = hook_cmd(home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    std::thread::spawn(move || {
        let chunk = vec![b'a'; 64 * 1024];
        for _ in 0..48 {
            if stdin.write_all(&chunk).is_err() {
                break;
            }
        }
    });
    let out = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap())
        .await
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let got = seen.lock().unwrap()[0].len();
    assert_eq!(got, 1024 * 1024, "stdin은 정확히 1MiB까지 읽어야 한다");
}
