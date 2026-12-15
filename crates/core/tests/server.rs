//! 서버 통합 시험(plan 4절 B1 완료 기준): 연결 종류·버전, 줄 자르기, 화면별 보낼 줄 상한, 마지막 화면이 떠난 뒤
//! 내려가기, `core.replace`, CLI 분배.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentbridge_core::contracts::fake::FakeSessionDirectory;
use agentbridge_core::protocol::{
    CliRunResult, Event, MAX_LINE_BYTES, PROTOCOL, SessionOutputParams,
};
use agentbridge_core::{VERSION, protocol::methods};
use common::{Client, TestCore, kind};
use serde_json::{Value, json};

// 잡는 결함: 연결 종류별 허용 요청·버전 판정이 틀려, 옛 화면이 새 core를 쓰거나 CLI가 화면 요청을 부른다.
#[tokio::test]
async fn hello_and_connection_kinds() {
    let t = TestCore::start_with(|r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
    })
    .await;
    let _running = t.core.reserve_spawn().unwrap().commit();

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
    let e = old
        .hello(json!({ "client": "host", "version": "0.0.1", "protocol": PROTOCOL }))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "version-mismatch");
    assert_eq!(e["data"]["runningSessions"], json!(1));
    assert_eq!(e["data"]["coreVersion"], json!(VERSION));
    assert_eq!(
        kind(
            &old.request("session.list", json!({ "workspaceId": "w" }))
                .await
                .unwrap_err()
        ),
        "not-allowed"
    );
    // core.replace는 받는다(세션 수가 달라 sessions-changed로 답한다).
    let e = old
        .request("core.replace", json!({ "expectedSessions": 0 }))
        .await
        .unwrap_err();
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
    let e = cli
        .request("cli.run", json!({ "argv": ["context"] }))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "not-found");
}

// 잡는 결함: 한 번 읽기에 온 두 메시지 중 하나를 버리거나, 16MB 상한이 없다. (조각 나눔은 codec 단위 시험이 본다.)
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

    // 읽는 화면은 덩어리마다 받은 뒤 다음을 보낸다(따라잡은 상태). 읽지 않는 화면은 6.4MB가 쌓인다.
    let chunk = "x".repeat(64 * 1024);
    for seq in 1..=100u64 {
        t.core.emit_all(Event::SessionOutput(SessionOutputParams {
            session_id: "s1".into(),
            seq,
            data_base64: chunk.clone(),
        }));
        let v = fast
            .next_event_named("session.output", Duration::from_secs(5))
            .await
            .expect("읽는 화면은 출력을 모두 받아야 한다");
        assert_eq!(v["params"]["seq"], seq);
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !overflowed.lock().unwrap().contains(&slow_id) {
        assert!(
            std::time::Instant::now() < deadline,
            "읽지 않는 화면은 줄 비움 신호를 받아야 한다"
        );
        tokio::task::yield_now().await;
    }
    let o = overflowed.lock().unwrap().clone();
    assert!(
        o.contains(&slow_id),
        "읽지 않는 화면은 줄 비움 신호를 받아야 한다"
    );
    assert!(
        !o.contains(&fast_id),
        "읽는 화면은 줄 비움 신호를 받지 않아야 한다"
    );
    drop(slow);
}

/// 화면 수가 `n`이 될 때까지(끊김 처리가 끝날 때까지) 기다린다.
async fn wait_hosts(t: &TestCore, n: usize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while t.core.host_count() != n {
        assert!(
            std::time::Instant::now() < deadline,
            "화면 수가 {n}이 되지 않았다"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

// 잡는 결함: 창 다시 불러오기처럼 잠깐 떨어졌다 붙어도 처음 떠난 때부터 5초에 내려가거나, 유예가 5초가 아니거나,
// 화면이 모두 떠나도 내려가지 않는다. 기대값 출처: spec/03 2.1절 '마지막 화면이 떠나고 5초'.
#[tokio::test]
async fn idle_shutdown_after_last_host() {
    let t = TestCore::start().await;
    let c = t.host().await;
    drop(c);
    wait_hosts(&t, 0).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let c = t.host().await; // 유예 중에 다시 붙음.
    tokio::time::sleep(Duration::from_millis(500)).await;
    drop(c);
    wait_hosts(&t, 0).await;
    let left = std::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(8), t.core.wait_stopped())
        .await
        .expect("마지막 화면이 떠나면 내려가야 한다");
    let took = left.elapsed();
    assert!(
        took >= Duration::from_millis(4800) && took < Duration::from_millis(7000),
        "마지막으로 떠난 때부터 5초에 내려가야 한다(걸린 시간 {took:?})"
    );
    assert!(!t.core.paths().core_json().exists());
    assert!(!t.sock().exists());
}

// 잡는 결함: 화면이 물어본 뒤 세션이 새로 떴는데도 교체가 진행돼 그 세션이 말없이 끝난다(spec/03 2.2절).
#[tokio::test]
async fn replace_checks_running_sessions_and_shuts_down() {
    let t = TestCore::start().await;
    let running = t.core.reserve_spawn().unwrap().commit();
    let mut other = t.host().await;
    let mut newer = Client::connect(&t.sock()).await;
    let e = newer
        .hello(json!({ "client": "host", "version": "9.9.9", "protocol": PROTOCOL }))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "version-mismatch");

    let e = newer
        .request("core.replace", json!({ "expectedSessions": 0 }))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "sessions-changed");
    assert_eq!(e["data"]["runningSessions"], json!(1));
    assert!(!t.core.is_closing());
    drop(running); // 세션이 끝났다.
    let e = newer
        .request("core.replace", json!({ "expectedSessions": 1 }))
        .await
        .unwrap_err();
    assert_eq!(e["data"]["runningSessions"], json!(0));

    newer
        .request("core.replace", json!({ "expectedSessions": 0 }))
        .await
        .unwrap();
    let ev = other
        .next_event_named("core.closing", Duration::from_secs(5))
        .await
        .expect("core.closing");
    assert_eq!(ev["params"]["reason"], "replace");
    tokio::time::timeout(Duration::from_secs(5), t.core.wait_stopped())
        .await
        .unwrap();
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
                c.lock()
                    .unwrap()
                    .push(format!("agent start {}", args.join(" ")));
                CliRunResult::ok("started\n")
            }
        });
        r.cli("context", move |_ctx, args| {
            let c = c2.clone();
            async move {
                c.lock()
                    .unwrap()
                    .push(format!("context {}", args.join(" ")));
                CliRunResult::ok("ctx\n")
            }
        });
    })
    .await;
    let mut cli = Client::connect(&t.sock()).await;
    cli.hello_cli(&t.ws_dir("app-1a2b"), "s1").await.unwrap();
    let run = async |cli: &mut Client, argv: Value| {
        cli.request(methods_cli_run(), json!({ "argv": argv }))
            .await
            .unwrap()
    };

    assert_eq!(
        run(&mut cli, json!(["agent", "start", "--title", "t"])).await["stdout"],
        "started\n"
    );
    assert_eq!(
        run(&mut cli, json!(["context", "--x"])).await["stdout"],
        "ctx\n"
    );
    let r = run(&mut cli, json!(["agent", "foo"])).await;
    assert_eq!(r["exitCode"], 2);
    assert!(
        r["stderr"]
            .as_str()
            .unwrap()
            .contains("사용법: agentbridge <명령>")
    );
    assert_eq!(
        *calls.lock().unwrap(),
        vec!["agent start --title t".to_owned(), "context --x".to_owned()]
    );
}

fn methods_cli_run() -> &'static str {
    <methods::CliRun as agentbridge_core::protocol::Method>::NAME
}

// ─── 묶음 검토 회귀 시험 ───

// 잡는 결함(검토 1): 교체를 수락한 뒤 이미 수락한 요청이 끝나기 전에 종료 처리(PTY 끝내기·잠금 해제)로 넘어간다.
#[tokio::test]
async fn replace_waits_for_accepted_work() {
    let order: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let (o1, o2, e1, r1) = (
        order.clone(),
        order.clone(),
        entered.clone(),
        release.clone(),
    );
    let t = TestCore::start_with(move |r| {
        r.handle::<methods::SessionRename, _, _>(move |_ctx, _p| {
            let (o, e, rl) = (o1.clone(), e1.clone(), r1.clone());
            async move {
                e.notify_one();
                rl.notified().await;
                o.lock().unwrap().push("rename done");
                Ok(agentbridge_core::protocol::Empty {})
            }
        });
        r.on_shutdown(move |_core, _reason| {
            let o = o2.clone();
            async move { o.lock().unwrap().push("shutdown hooks") }
        });
    })
    .await;
    let mut a = t.host().await;
    a.send_raw(b"{\"jsonrpc\":\"2.0\",\"id\":900,\"method\":\"session.rename\",\"params\":{\"sessionId\":\"s1\",\"title\":\"x\"}}\n")
        .await
        .unwrap();
    entered.notified().await; // 처리기가 돌고 있다(수락된 작업).
    let mut newer = Client::connect(&t.sock()).await;
    let _ = newer
        .hello(json!({ "client": "host", "version": "9.9.9", "protocol": PROTOCOL }))
        .await;
    newer
        .request("core.replace", json!({ "expectedSessions": 0 }))
        .await
        .unwrap();
    assert!(!t.core.is_stopped());
    assert!(
        order.lock().unwrap().is_empty(),
        "수락한 작업이 끝나기 전에 내려갈 때 할 일이 돌았다"
    );
    release.notify_one();
    let started = std::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(15), t.core.wait_stopped())
        .await
        .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "마지막 작업이 끝나면 바로 내려가야 한다(걸린 시간 {:?})",
        started.elapsed()
    );
    assert_eq!(
        *order.lock().unwrap(),
        vec!["rename done", "shutdown hooks"]
    );
}

// 잡는 결함(검토 2): 읽지 않는 화면에 제어 이벤트가 4MiB를 넘게 쌓여도 연결을 닫지 않아 core 메모리가 끝없이 는다.
#[tokio::test]
async fn control_event_overflow_closes_connection() {
    let t = TestCore::start().await;
    let mut slow = t.host().await;
    let host = slow.host_id.clone().unwrap();
    let big = "x".repeat(64 * 1024);
    // 32MiB(연결 전체 상한)를 넘는 제어 이벤트. 버릴 수 있는 출력이 없으니 연결을 닫아야 한다.
    for _ in 0..600 {
        t.core.emit_to(
            &host,
            Event::Notice(agentbridge_core::protocol::NoticeEvent {
                notice_id: "n".into(),
                kind: agentbridge_core::protocol::NoticeKind::RefineFailed,
                harness: None,
                message: big.clone(),
                actions: None,
            }),
        );
    }
    let eof = tokio::time::timeout(Duration::from_secs(10), async {
        while slow.read_line().await.is_some() {}
    })
    .await;
    assert!(eof.is_ok(), "소켓이 닫혀야 한다(시간 초과)");
    wait_hosts(&t, 0).await;
}

// 잡는 결함(검토 2): 넘침 처리가 PTY 출력마다 다시 떠 session.resync가 밀린 줄을 더 키운다.
#[tokio::test]
async fn overflow_signal_once_per_episode() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let t = TestCore::start_with(move |r| {
        r.on_host_overflow(move |_core, h| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(h);
            }
        });
    })
    .await;
    let slow = t.host().await; // 읽지 않는다.
    let slow_id = slow.host_id.clone().unwrap();
    let mut other = t.host().await;
    let chunk = "x".repeat(64 * 1024);
    let burst = |from: u64| {
        for seq in from..from + 200 {
            t.core.emit_to(
                &slow_id,
                Event::SessionOutput(SessionOutputParams {
                    session_id: "s1".into(),
                    seq,
                    data_base64: chunk.clone(),
                }),
            );
        }
    };
    burst(1);
    let first = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap();
    assert_eq!(first.as_deref(), Some(slow_id.as_str()));
    // resync를 넣었다고 알려도 화면이 그 줄을 다 읽기 전에는 넘침이 이어진다.
    t.core.host_resynced(&slow_id);
    burst(201);
    other.request("core.ping", json!({})).await.unwrap(); // 띄워진 처리기가 돌 틈.
    assert!(rx.try_recv().is_err(), "넘침 처리가 두 번 불렸다");
    drop(slow);
}

// 잡는 결함(검토 4): 종료 때 화면이 아닌 연결(교체를 요청한 옛 화면)의 소켓이 열린 채 남는다.
#[tokio::test]
async fn shutdown_closes_every_connection() {
    let t = TestCore::start().await;
    let mut newer = Client::connect(&t.sock()).await;
    let _ = newer
        .hello(json!({ "client": "host", "version": "9.9.9", "protocol": PROTOCOL }))
        .await;
    newer
        .request("core.replace", json!({ "expectedSessions": 0 }))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), t.core.wait_stopped())
        .await
        .unwrap();
    let eof = tokio::time::timeout(Duration::from_secs(3), newer.read_line()).await;
    assert!(matches!(eof, Ok(None)), "종료 뒤 모든 연결이 닫혀야 한다");
}

// 잡는 결함(검토 7): jsonrpc가 없거나 틀린 메시지도 분배한다.
#[tokio::test]
async fn envelope_without_jsonrpc_is_rejected() {
    let t = TestCore::start().await;
    let mut c = t.host().await;
    c.send_raw(b"{\"id\":501,\"method\":\"core.ping\"}\n")
        .await
        .unwrap();
    let e = c.wait_reply(501).await.unwrap_err();
    assert_eq!(e["code"], -32600);
}

// 잡는 결함(검토 7): id 없는 core.replace가 답 없이 실행돼 core가 내려간다.
#[tokio::test]
async fn request_without_id_is_rejected() {
    let t = TestCore::start().await;
    let mut newer = Client::connect(&t.sock()).await;
    let _ = newer
        .hello(json!({ "client": "host", "version": "9.9.9", "protocol": PROTOCOL }))
        .await;
    newer.send_raw(b"{\"jsonrpc\":\"2.0\",\"method\":\"core.replace\",\"params\":{\"expectedSessions\":0}}\n").await.unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(3), newer.read_line())
        .await
        .ok()
        .flatten();
    assert!(
        reply.is_some_and(|v| kind(&v["error"]) == "invalid"),
        "id 없는 요청은 invalid로 답해야 한다"
    );
    assert!(!t.core.is_closing());
}

// 잡는 결함(검토 14): 세션 id 없이 소켓으로 `agent …`를 보내면 서버가 그대로 처리기에 넘긴다.
#[tokio::test]
async fn agent_command_without_session_is_rejected() {
    let called: Arc<Mutex<bool>> = Arc::default();
    let c2 = called.clone();
    let t = TestCore::start_with(move |r| {
        r.cli("agent list", move |_ctx, _args| {
            let c = c2.clone();
            async move {
                *c.lock().unwrap() = true;
                CliRunResult::ok("")
            }
        });
    })
    .await;
    let mut cli = Client::connect(&t.sock()).await;
    cli.hello(json!({ "client": "cli", "version": VERSION, "protocol": PROTOCOL, "session": { "workspaceDir": t.ws_dir("app-1a2b") } }))
        .await
        .unwrap();
    let r = cli
        .request("cli.run", json!({ "argv": ["agent", "list"] }))
        .await
        .unwrap();
    assert_eq!(r["exitCode"], 2);
    assert!(
        r["stderr"]
            .as_str()
            .unwrap()
            .contains("이 세션의 신원을 알 수 없다")
    );
    assert!(!*called.lock().unwrap());
}

// 잡는 결함(검토 6): 소켓을 연 뒤 기동이 실패하면 소켓 파일이 남아 다음 화면이 죽은 소켓에 붙으려 한다.
#[tokio::test]
async fn failed_start_removes_socket() {
    let home = tempfile::Builder::new()
        .prefix("ab")
        .tempdir_in("/tmp")
        .unwrap();
    let root = home.path().join("agentbridge");
    // core.json 자리에 비지 않은 폴더를 두어 쓰기를 실패시킨다.
    std::fs::create_dir_all(root.join("core.json/x")).unwrap();
    let r = agentbridge_core::Core::start_in_process(home.path(), false).await;
    assert!(r.is_err());
    assert!(
        !root.join("core.sock").exists(),
        "기동 실패 뒤 소켓이 남으면 안 된다"
    );
}

// 잡는 결함(검토 16): cargo만으로 만든 개발 빌드가 배포와 같은 semver를 달아 버전 비교가 같은 것으로 본다.
#[test]
fn cargo_only_build_is_marked_local() {
    if option_env!("AGENTBRIDGE_BUILD_VERSION").is_none() {
        assert!(VERSION.ends_with("+dev.local"), "버전: {VERSION}");
    }
}

// 잡는 결함(검토 5): 같은 세션의 입력이 받은 순서와 다르게 처리되거나(앞 처리가 오래 걸릴 때), 막힌 처리가 연결 읽기·끊김을 막는다.
#[tokio::test]
async fn session_input_keeps_accept_order() {
    let got: Arc<Mutex<Vec<String>>> = Arc::default();
    let gate = Arc::new(tokio::sync::Notify::new());
    let (g2, gate2) = (got.clone(), gate.clone());
    let t = TestCore::start_with(move |r| {
        r.handle_session_ordered::<methods::SessionInput, _, _, _>(
            |p| p.session_id.clone(),
            move |_ctx, p| {
                let (g, gate) = (g2.clone(), gate2.clone());
                async move {
                    if p.data_base64 == "1" {
                        gate.notified().await; // 시험이 풀 때까지 막힌다.
                    }
                    g.lock().unwrap().push(p.data_base64);
                    Ok(agentbridge_core::protocol::Empty {})
                }
            },
        );
    })
    .await;
    let mut a = t.host().await;
    let mut b = t.host().await;
    let input = |id: u64, d: &str| {
        format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"session.input\",\"params\":{{\"sessionId\":\"s1\",\"dataBase64\":\"{d}\"}}}}\n"
        )
    };
    a.send_raw(format!("{}{}", input(11, "1"), input(12, "2")).as_bytes())
        .await
        .unwrap();
    a.request("core.ping", json!({})).await.unwrap(); // 앞 두 줄을 읽었다(수락했다).
    b.send_raw(input(21, "3").as_bytes()).await.unwrap();
    b.request("core.ping", json!({})).await.unwrap(); // 셋째 줄도 수락했다.
    assert!(got.lock().unwrap().is_empty());
    gate.notify_one(); // 첫 입력을 푼다.
    b.wait_reply(21).await.unwrap();
    assert_eq!(*got.lock().unwrap(), vec!["1", "2", "3"]);

    // 막힌 입력이 있어도 연결을 닫으면 끊김 처리된다(읽기가 처리기를 기다리지 않는다).
    a.send_raw(input(13, "1").as_bytes()).await.unwrap();
    a.request("core.ping", json!({})).await.unwrap();
    drop(a);
    wait_hosts(&t, 1).await;
}

// 잡는 결함(검토 6): 기동 복구가 실패한 저장소에 바꾸는 요청이 들어가거나, 화면이 그 상태를 모른다.
#[tokio::test]
async fn failed_recovery_makes_core_read_only() {
    let t = TestCore::start_with(|r| {
        r.on_startup(|_core| async {
            Err(agentbridge_core::CoreError::failed(
                "세션 메타를 읽지 못했다",
            ))
        });
    })
    .await;
    let mut h = t.host().await;
    let n = h
        .next_event_named("notice", Duration::from_secs(5))
        .await
        .expect("recovery-failed 알림");
    assert_eq!(n["params"]["kind"], "recovery-failed");
    let e = h
        .request(
            "settings.set",
            json!({ "patch": { "refine.policy": "off" } }),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "failed");
    assert_eq!(
        e["message"],
        "복구 실패: 세션 메타를 읽지 못했다, core.log 참고"
    );
    h.request("settings.get", json!({})).await.unwrap();
}

// 잡는 결함(검토 9): 워크스페이스 최초 초기화가 한 번 실패하면 core가 도는 동안 다시 하지 않는다.
#[tokio::test]
async fn workspace_init_is_retried_until_success() {
    let calls: Arc<Mutex<u32>> = Arc::default();
    let c2 = calls.clone();
    let t = TestCore::start_with(move |r| {
        r.on_workspace_registered(move |_core, _w| {
            let c = c2.clone();
            async move {
                let mut n = c.lock().unwrap();
                *n += 1;
                if *n == 1 {
                    Err(agentbridge_core::CoreError::failed("폴더를 만들지 못했다"))
                } else {
                    Ok(())
                }
            }
        });
    })
    .await;
    let p = std::path::Path::new("/tmp/ws");
    assert!(t.core.workspace_registered("app-1a2b", p).await.is_err());
    t.core.workspace_registered("app-1a2b", p).await.unwrap();
    t.core.workspace_registered("app-1a2b", p).await.unwrap();
    assert_eq!(*calls.lock().unwrap(), 2);
}

// 잡는 결함(검토 8): 처리기가 띄운 작업이 답을 보낸 뒤 `after_reply`를 걸면 그 일이 영영 돌지 않는다.
#[tokio::test]
async fn late_after_reply_still_runs() {
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let replied = Arc::new(tokio::sync::Notify::new());
    let r2 = replied.clone();
    let t = TestCore::start_with(move |r| {
        r.handle::<methods::SessionRename, _, _>(move |ctx, _p| {
            let (tx, replied) = (tx.clone(), r2.clone());
            async move {
                tokio::spawn(async move {
                    replied.notified().await; // 시험이 답을 받은 뒤
                    let tx = tx.lock().unwrap().take().unwrap();
                    ctx.after_reply(async move {
                        let _ = tx.send(());
                    });
                });
                Ok(agentbridge_core::protocol::Empty {})
            }
        });
    })
    .await;
    let mut h = t.host().await;
    h.request("session.rename", json!({ "sessionId": "s1", "title": "x" }))
        .await
        .unwrap();
    replied.notify_one();
    tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .expect("늦게 건 일이 돌지 않았다")
        .unwrap();
}

// ─── 재검토 회귀 시험 ───

// 잡는 결함(재검토 3): 화면에 알리는 도는 세션 수가 기동 예약을 빼고 세어 교체 판정과 어긋난다.
#[tokio::test]
async fn hello_counts_spawn_reservations() {
    let t = TestCore::start().await;
    let _r = t.core.reserve_spawn().unwrap();
    let mut newer = Client::connect(&t.sock()).await;
    let e = newer
        .hello(json!({ "client": "host", "version": "9.9.9", "protocol": PROTOCOL }))
        .await
        .unwrap_err();
    assert_eq!(e["data"]["runningSessions"], json!(1));
}

/// 기동 복구가 실패한(읽기 전용) core.
async fn read_only_core(
    configure: impl FnOnce(&mut agentbridge_core::Registry) + Send + 'static,
) -> TestCore {
    TestCore::start_with(move |r| {
        r.on_startup(|_core| async {
            Err(agentbridge_core::CoreError::failed(
                "세션 메타를 읽지 못했다",
            ))
        });
        configure(r);
    })
    .await
}

// 잡는 결함(재검토 4): 읽기 전용 core가 PTY 크기·초점처럼 디스크를 바꾸는 세션 요청을 받는다.
#[tokio::test]
async fn read_only_refuses_session_focus() {
    let t = read_only_core(|r| {
        r.handle::<methods::SessionFocus, _, _>(|_ctx, _p| async {
            Ok(agentbridge_core::protocol::Empty {})
        });
    })
    .await;
    let mut h = t.host().await;
    let e = h
        .request(
            "session.focus",
            json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "failed");
}

// 잡는 결함(재검토 4): 읽기 전용 core에서 설정을 바꾸는 알림 단추(reinstall)가 돌거나, 안전한 단추(mute)까지 막힌다.
#[tokio::test]
async fn read_only_notice_actions_by_button() {
    let t = read_only_core(|r| {
        r.notice_action(
            agentbridge_core::protocol::NoticeKind::HookFailed,
            |_core, _a| async { Ok(()) },
        );
    })
    .await;
    let mut h = t.host().await;
    let id = t.core.notify(
        agentbridge_core::NoticeTarget::All,
        agentbridge_core::NewNotice {
            kind: agentbridge_core::protocol::NoticeKind::HookFailed,
            harness: None,
            message: "훅 실패".into(),
            actions: vec![],
        },
    );
    let e = h
        .request(
            "notice.action",
            json!({ "noticeId": id, "actionId": "reinstall" }),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "failed");
    h.request(
        "notice.action",
        json!({ "noticeId": id, "actionId": "mute" }),
    )
    .await
    .unwrap();
}

// 잡는 결함(재검토 4): 읽기 전용 core에서 워크스페이스 최초 초기화(기억 이전·폴더 정리)가 돈다.
#[tokio::test]
async fn read_only_skips_workspace_init() {
    let calls: Arc<Mutex<u32>> = Arc::default();
    let c2 = calls.clone();
    let t = read_only_core(move |r| {
        r.on_workspace_registered(move |_core, _w| {
            let c = c2.clone();
            async move {
                *c.lock().unwrap() += 1;
                Ok(())
            }
        });
    })
    .await;
    t.core
        .workspace_registered("app-1a2b", std::path::Path::new("/tmp/ws"))
        .await
        .unwrap();
    assert_eq!(*calls.lock().unwrap(), 0);
}

// 잡는 결함(재검토 4): 읽기 명령과 쓰기 명령이 같은 두 낱말로 시작하면(`agent models`·`agent models set`) 나눠 등록할 수 없다.
#[tokio::test]
async fn cli_longest_prefix_splits_read_and_write() {
    let t = read_only_core(|r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
        r.cli_read("agent models", |_ctx, _a| async {
            CliRunResult::ok("list\n")
        });
        r.cli("agent models set", |_ctx, _a| async {
            CliRunResult::ok("set\n")
        });
    })
    .await;
    let mut cli = Client::connect(&t.sock()).await;
    cli.hello_cli(&t.ws_dir("app-1a2b"), "s1").await.unwrap();
    let r = cli
        .request("cli.run", json!({ "argv": ["agent", "models"] }))
        .await
        .unwrap();
    assert_eq!(r["stdout"], "list\n");
    let e = cli
        .request(
            "cli.run",
            json!({ "argv": ["agent", "models", "set", "m1"] }),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "failed");
}

// 잡는 결함(재검토 5): 내려가는 중에 끊긴 화면의 끊김 처리(세션 닫기·뷰어 종료)가 내려갈 때 할 일·잠금 해제 뒤에 돈다.
#[tokio::test]
async fn no_detach_handler_after_shutdown() {
    let detached: Arc<Mutex<u32>> = Arc::default();
    let d2 = detached.clone();
    let t = TestCore::start_with(move |r| {
        r.on_host_detached(move |_core, _h| {
            let d = d2.clone();
            async move { *d.lock().unwrap() += 1 }
        });
    })
    .await;
    let mut h = t.host().await;
    t.core
        .shutdown(agentbridge_core::protocol::CloseReason::Idle)
        .await;
    while h.read_line().await.is_some() {}
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(*detached.lock().unwrap(), 0);
}

// 잡는 결함(재검토 7): 처리기가 패닉하면 답이 오지 않고 진행 중 요청 수가 새어 256번째부터 busy가 된다.
#[tokio::test]
async fn panicking_handler_answers_failed_and_frees_slot() {
    let t = TestCore::start_with(|r| {
        r.handle::<methods::SessionRename, _, _>(|_ctx, _p| async {
            panic!("처리기 패닉");
            #[allow(unreachable_code)]
            Ok(agentbridge_core::protocol::Empty {})
        });
    })
    .await;
    let mut h = t.host().await;
    for _ in 0..260 {
        let e = h
            .request("session.rename", json!({ "sessionId": "s1", "title": "x" }))
            .await
            .unwrap_err();
        assert_eq!(kind(&e), "failed");
    }
}

// 잡는 결함(재검토 7): 세션 작업 줄에서 처리기가 패닉하면 같은 세션의 뒤 요청이 답 없이 버려진다.
#[tokio::test]
async fn session_lane_survives_panic() {
    let t = TestCore::start_with(|r| {
        r.handle_session_ordered::<methods::SessionInput, _, _, _>(
            |p| p.session_id.clone(),
            |_ctx, p| async move {
                assert_ne!(p.data_base64, "boom", "처리기 패닉");
                Ok(agentbridge_core::protocol::Empty {})
            },
        );
    })
    .await;
    let mut h = t.host().await;
    let input = |id: u64, d: &str| {
        format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"session.input\",\"params\":{{\"sessionId\":\"s1\",\"dataBase64\":\"{d}\"}}}}\n"
        )
    };
    h.send_raw(format!("{}{}", input(31, "boom"), input(32, "ok")).as_bytes())
        .await
        .unwrap();
    assert_eq!(kind(&h.wait_reply(31).await.unwrap_err()), "failed");
    h.wait_reply(32).await.unwrap();
}

// 잡는 결함(재검토 9): 붙은 화면이 hello를 다시 보내 실패해도 standing 알림을 또 받는다.
#[tokio::test]
async fn failed_second_hello_does_not_resend_notices() {
    let t = read_only_core(|_| {}).await;
    let mut h = t.host().await;
    h.next_event_named("notice", Duration::from_secs(5))
        .await
        .expect("처음 알림");
    let host_id = h.host_id.clone().unwrap();
    assert!(h.hello_host().await.is_err());
    t.core.emit_to(&host_id, Event::BoardChanged);
    loop {
        let v = h
            .next_event(Duration::from_secs(5))
            .await
            .expect("board.changed");
        assert_ne!(
            v["method"], "notice",
            "실패한 hello 뒤에 알림을 다시 보냈다"
        );
        if v["method"] == "board.changed" {
            break;
        }
    }
}

// 잡는 결함(재검토 3): 예약을 도는 세션으로 바꾸는 사이에 교체가 세는 수가 0이 되거나 둘로 세진다.
#[tokio::test]
async fn reservation_commit_keeps_count() {
    let t = TestCore::start().await;
    let r = t.core.reserve_spawn().unwrap();
    assert_eq!(t.core.session_count(), 1);
    let running = r.commit();
    assert_eq!(t.core.session_count(), 1);
    drop(running);
    assert_eq!(t.core.session_count(), 0);
    drop(t.core.reserve_spawn().unwrap()); // 기동 실패
    assert_eq!(t.core.session_count(), 0);
}
