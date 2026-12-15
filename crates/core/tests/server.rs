//! 서버 통합 시험(plan 4절 B1 완료 기준): 연결 종류·버전, 줄 자르기, 화면별 보낼 줄 상한, 마지막 화면이 떠난 뒤
//! 내려가기, `core.replace`, CLI 분배.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentbridge_core::contracts::fake::{FakeRunningSessions, FakeSessionDirectory};
use agentbridge_core::protocol::{CliRunResult, Event, MAX_LINE_BYTES, PROTOCOL, SessionOutputParams};
use agentbridge_core::{VERSION, protocol::methods};
use common::{Client, TestCore, kind};
use serde_json::{Value, json};

// 잡는 결함: 연결 종류별 허용 요청·버전 판정이 틀려, 옛 화면이 새 core를 쓰거나 CLI가 화면 요청을 부른다.
#[tokio::test]
async fn hello_and_connection_kinds() {
    let t = TestCore::start_with(|r| {
        r.provide_running_sessions(Arc::new(FakeRunningSessions::with_count(1)));
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
    })
    .await;

    // host 둘·cli 하나가 붙는다.
    let a = t.host().await;
    let b = t.host().await;
    assert_ne!(a.host_id, b.host_id);
    let mut cli = Client::connect(&t.sock()).await;
    let r = cli.hello_cli(&t.ws_dir("app-1a2b"), "s1").await.unwrap();
    assert_eq!(r["protocol"], json!(PROTOCOL));
    assert!(r.get("hostId").is_none());

    // cli가 화면 요청을 부르면 not-allowed.
    let e = cli.request("core.ping", json!({})).await.unwrap_err();
    assert_eq!(kind(&e), "not-allowed");

    // 버전이 다른 host: version-mismatch + 도는 세션 수, 그 뒤 core.replace 말고는 not-allowed.
    let mut old = Client::connect(&t.sock()).await;
    let e = old.hello(json!({ "client": "host", "version": "0.0.1", "protocol": PROTOCOL })).await.unwrap_err();
    assert_eq!(kind(&e), "version-mismatch");
    assert_eq!(e["data"]["runningSessions"], json!(1));
    assert_eq!(e["data"]["coreVersion"], json!(VERSION));
    assert_eq!(kind(&old.request("session.list", json!({ "workspaceId": "w" })).await.unwrap_err()), "not-allowed");
    // core.replace는 받는다(세션 수가 달라 sessions-changed로 답한다).
    let e = old.request("core.replace", json!({ "expectedSessions": 0 })).await.unwrap_err();
    assert_eq!(kind(&e), "sessions-changed");

    // protocol이 다른 cli: protocol-mismatch.
    let mut cli2 = Client::connect(&t.sock()).await;
    let e = cli2
        .hello(json!({
            "client": "cli", "version": VERSION, "protocol": PROTOCOL + 1,
            "session": { "workspaceDir": t.ws_dir("app-1a2b"), "sessionId": "s1" },
        }))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "protocol-mismatch");
}

// 잡는 결함: 저장소에 없는 세션의 CLI·훅 요청이 그대로 처리된다(spec/03 5.1절).
#[tokio::test]
async fn unknown_session_is_not_found() {
    let t = TestCore::start().await; // 세션 명부가 비었다.
    let mut cli = Client::connect(&t.sock()).await;
    cli.hello_cli(&t.ws_dir("app-1a2b"), "ghost").await.unwrap();
    let e = cli.request("cli.run", json!({ "argv": ["context"] })).await.unwrap_err();
    assert_eq!(kind(&e), "not-found");
}

// 잡는 결함: 한 번 읽기를 한 메시지로 가정하거나 UTF-8 글자 가운데에서 잘린 조각을 따로 해석한다. 16MB 상한이 없다.
#[tokio::test]
async fn line_framing() {
    let t = TestCore::start().await;
    let mut c = t.host().await;

    // 한 번 쓰기에 두 메시지.
    c.send_raw(b"{\"jsonrpc\":\"2.0\",\"id\":101,\"method\":\"core.ping\"}\n{\"jsonrpc\":\"2.0\",\"id\":102,\"method\":\"core.ping\"}\n")
        .await
        .unwrap();
    assert!(c.wait_reply(101).await.is_ok());
    assert!(c.wait_reply(102).await.is_ok());

    // 메시지 하나를 세 번에 나눠 씀. 둘째 자름은 '한'(3바이트)의 가운데다.
    let msg = "{\"jsonrpc\":\"2.0\",\"id\":103,\"method\":\"settings.set\",\"params\":{\"patch\":{\"launchArgs.claude\":[\"--name\",\"한글\"]}}}\n".as_bytes();
    let han = msg.windows(3).position(|w| w == "한".as_bytes()).unwrap();
    let cuts = [20, han + 1, msg.len()];
    let mut from = 0;
    for to in cuts {
        c.send_raw(&msg[from..to]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        from = to;
    }
    c.wait_reply(103).await.unwrap();
    let got = c.request("settings.get", json!({})).await.unwrap();
    assert_eq!(got["values"]["launchArgs.claude"], json!(["--name", "한글"]));

    // 개행 없는 16MB+1 → 연결이 닫힌다.
    let big = vec![b'a'; MAX_LINE_BYTES + 1];
    let _ = c.send_raw(&big).await;
    let closed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if c.read_line().await.is_none() {
                break;
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "16MB를 넘는 줄 뒤에 연결이 닫히지 않았다");
}

// 잡는 결함: 느린 화면 하나 때문에 core 메모리가 끝없이 늘거나, 다른 화면까지 출력을 잃는다.
#[tokio::test]
async fn slow_host_overflow_is_isolated() {
    let overflowed: Arc<Mutex<Vec<String>>> = Arc::default();
    let o2 = overflowed.clone();
    let t = TestCore::start_with(move |r| {
        r.on_host_overflow(move |_core, h| {
            let o = o2.clone();
            async move { o.lock().unwrap().push(h) }
        });
    })
    .await;
    let slow = t.host().await; // 읽지 않는다.
    let mut fast = t.host().await;
    let fast_id = fast.host_id.clone().unwrap();
    let slow_id = slow.host_id.clone().unwrap();

    const N: usize = 100;
    let reader = tokio::spawn(async move {
        let mut seen = 0;
        while seen < N {
            match fast.next_event(Duration::from_secs(10)).await {
                Some(v) if v["method"] == "session.output" => seen += 1,
                Some(_) => {}
                None => break,
            }
        }
        seen
    });
    let chunk = "x".repeat(64 * 1024);
    for seq in 1..=N as u64 {
        t.core.emit_all(Event::SessionOutput(SessionOutputParams {
            session_id: "s1".into(),
            seq,
            data_base64: chunk.clone(),
        }));
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(reader.await.unwrap(), N, "읽는 화면은 출력을 모두 받아야 한다");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let o = overflowed.lock().unwrap().clone();
    assert!(o.contains(&slow_id), "읽지 않는 화면은 줄 비움 신호를 받아야 한다");
    assert!(!o.contains(&fast_id), "읽는 화면은 줄 비움 신호를 받지 않아야 한다");
    drop(slow);
}

// 잡는 결함: 창 다시 불러오기처럼 잠깐 떨어졌다 붙어도 core가 내려가거나, 화면이 모두 떠나도 내려가지 않는다.
#[tokio::test]
async fn idle_shutdown_after_last_host() {
    let t = TestCore::start().await;
    let c = t.host().await;
    drop(c);
    tokio::time::sleep(Duration::from_secs(4)).await;
    let c = t.host().await; // 4초 뒤 다시 붙음.
    tokio::time::sleep(Duration::from_secs(2)).await; // 처음 떠난 지 6초.
    assert!(!t.core.is_stopped(), "다시 붙은 뒤에는 내려가지 않아야 한다");
    drop(c);
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(t.core.is_stopped(), "마지막 화면이 떠나고 6초면 내려가야 한다");
    assert!(!t.core.paths().core_json().exists());
    assert!(!t.sock().exists());
}

// 잡는 결함: 화면이 물어본 뒤 세션이 새로 떴는데도 교체가 진행돼 그 세션이 말없이 끝난다(spec/03 2.2절).
#[tokio::test]
async fn replace_checks_running_sessions_and_shuts_down() {
    let t = TestCore::start_with(|r| r.provide_running_sessions(Arc::new(FakeRunningSessions::with_count(1)))).await;
    let mut other = t.host().await;
    let mut newer = Client::connect(&t.sock()).await;
    let e = newer.hello(json!({ "client": "host", "version": "9.9.9", "protocol": PROTOCOL })).await.unwrap_err();
    assert_eq!(kind(&e), "version-mismatch");

    let e = newer.request("core.replace", json!({ "expectedSessions": 0 })).await.unwrap_err();
    assert_eq!(kind(&e), "sessions-changed");
    assert_eq!(e["data"]["runningSessions"], json!(1));
    assert!(!t.core.is_closing());

    newer.request("core.replace", json!({ "expectedSessions": 1 })).await.unwrap();
    let ev = other.next_event_named("core.closing", Duration::from_secs(5)).await.expect("core.closing");
    assert_eq!(ev["params"]["reason"], "replace");
    tokio::time::timeout(Duration::from_secs(5), t.core.wait_stopped()).await.unwrap();
    assert!(!t.sock().exists());
    assert!(!t.core.paths().core_json().exists());
}

// 잡는 결함: `agent start`처럼 두 낱말 명령이 첫 낱말로만 분배되거나, 모르는 명령이 조용히 성공한다.
#[tokio::test]
async fn cli_run_dispatch() {
    let calls: Arc<Mutex<Vec<String>>> = Arc::default();
    let (c1, c2) = (calls.clone(), calls.clone());
    let t = TestCore::start_with(move |r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
        r.cli("agent start", move |_ctx, args| {
            let c = c1.clone();
            async move {
                c.lock().unwrap().push(format!("agent start {}", args.join(" ")));
                CliRunResult::ok("started\n")
            }
        });
        r.cli("context", move |_ctx, args| {
            let c = c2.clone();
            async move {
                c.lock().unwrap().push(format!("context {}", args.join(" ")));
                CliRunResult::ok("ctx\n")
            }
        });
    })
    .await;
    let mut cli = Client::connect(&t.sock()).await;
    cli.hello_cli(&t.ws_dir("app-1a2b"), "s1").await.unwrap();
    let run = async |cli: &mut Client, argv: Value| cli.request(methods_cli_run(), json!({ "argv": argv })).await.unwrap();

    assert_eq!(run(&mut cli, json!(["agent", "start", "--title", "t"])).await["stdout"], "started\n");
    assert_eq!(run(&mut cli, json!(["context", "--x"])).await["stdout"], "ctx\n");
    let r = run(&mut cli, json!(["agent", "foo"])).await;
    assert_eq!(r["exitCode"], 2);
    assert!(r["stderr"].as_str().unwrap().contains("사용법: agentbridge <명령>"));
    assert_eq!(*calls.lock().unwrap(), vec!["agent start --title t".to_owned(), "context --x".to_owned()]);
}

fn methods_cli_run() -> &'static str {
    <methods::CliRun as agentbridge_core::protocol::Method>::NAME
}
