//! 서버 통합 시험(plan 4절 B1 완료 기준): 연결 종류·버전, 줄 자르기, 화면별 보낼 줄 상한, 마지막 화면이 떠난 뒤
//! 내려가기, `core.replace`, CLI 분배.

mod common;
mod fake_harness;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Client, TestCore, kind};
use ergane_core::contracts::fake::FakeSessionDirectory;
use ergane_core::protocol::{
    CliRunResult, CloseReason, Event, MAX_LINE_BYTES, PROTOCOL, SessionOutputParams,
};
use ergane_core::{VERSION, protocol::methods};
use serde_json::{Value, json};

// 잡는 결함: 연결 종류별 허용 요청·버전 판정이 틀려, 같은 세대 옛 화면을 거절하거나 다른 세대 화면이 core를 쓰거나 CLI가 화면 요청을 부른다.
#[tokio::test]
async fn hello_and_connection_kinds() {
    let t = TestCore::start_with(|r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
    })
    .await;
    let (_running, _) = t.core.reserve_spawn().unwrap().commit();

    // host 둘·cli 하나가 붙는다.
    let a = t.host().await;
    let b = t.host().await;
    assert_ne!(a.host_id, b.host_id);
    // host는 '폴더 없음' 워크스페이스의 폴더를 실경로로 받고(시험 HOME은 /tmp → /private/tmp), core가 그 폴더를 만들어 둔다
    // (spec/03 5.2절). 잡는 결함: 글자 그대로 알려, 워크스페이스로 저장된 실경로와 갈라져 같은 폴더가 중복으로 거절된다.
    let mut c = Client::connect(&t.sock()).await;
    let r = c.hello_host().await.unwrap();
    let scratchpad = t.core.paths().scratchpad_dir();
    assert_eq!(
        r["scratchpadPath"],
        json!(
            ergane_platform::path::real(&scratchpad)
                .unwrap()
                .to_string_lossy()
        )
    );
    assert!(scratchpad.is_dir());
    let mut cli = Client::connect(&t.sock()).await;
    let r = cli.hello_cli(&t.ws_dir("app-1a2b"), "s1").await.unwrap();
    assert_eq!(r["protocol"], json!(PROTOCOL));
    assert!(r.get("hostId").is_none());
    assert!(r.get("scratchpadPath").is_none());

    // cli가 화면 요청을 부르면 not-allowed.
    let e = cli.request("core.ping", json!({})).await.unwrap_err();
    assert_eq!(kind(&e), "not-allowed");

    // 옛 host라도 세대(protocol)가 같으면 붙는다(spec/03 2.2절, 새 core는 옛 화면을 받는다).
    let mut older = Client::connect(&t.sock()).await;
    let r = older
        .hello(
            json!({ "client": "host", "app": "vscode", "version": "0.0.1", "protocol": PROTOCOL }),
        )
        .await
        .unwrap();
    assert!(r["hostId"].is_string());

    // 세대가 다른 옛 host: version-mismatch + 도는 세션 수, 그 뒤 core.replace 말고는 not-allowed.
    let mut old = Client::connect(&t.sock()).await;
    let e = old
        .hello(json!({ "client": "host", "version": "0.0.1", "protocol": PROTOCOL + 1 }))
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
        r.on_host_overflow(move |_core, h, _epoch| {
            let o = o2.clone();
            async move {
                o.lock().unwrap().push(h);
                Ok(())
            }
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

// 잡는 결함: 내려가는 core가 `agent check --wait`의 한도를 다 기다려 늦게 내려가, 그사이 켠 앱이 옛 core를 만난다(spec/03 2.1절).
// 기대값 출처: spec/02 4.10절(기다림이 빈손으로 끝나면 빈 결과를 내고 종료 코드 0).
#[tokio::test]
async fn a_closing_core_answers_a_waiting_check_at_once() {
    let t = TestCore::start_with(|r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
    })
    .await;
    let project = t.home.path().join("app");
    std::fs::create_dir(&project).unwrap();
    let set = t
        .host()
        .await
        .request("host.workspaces.set", json!({ "workspaces": [project] }))
        .await
        .unwrap();
    let ws = set["workspaces"][0]["workspaceId"].as_str().unwrap();
    let mut cli = Client::connect(&t.sock()).await;
    cli.hello_cli(&t.ws_dir(ws), "s1").await.unwrap();
    let waiting = tokio::spawn(async move {
        cli.request(
            methods_cli_run(),
            json!({ "argv": ["agent", "check", "--wait", "--for", "60"] }),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    tokio::time::timeout(Duration::from_secs(3), t.core.shutdown(CloseReason::Idle))
        .await
        .expect("기다리는 요청이 내려가기를 늦췄다");
    let r = waiting.await.unwrap().unwrap();
    assert_eq!(r["exitCode"], json!(0), "{r}");
    assert_eq!(r["stdout"], json!("띄운 서브가 없다.\n"));
}

// 잡는 결함: 내려가는 core의 `hello` 오류가 교체와 일반 종료를 가리지 못해, 화면이 일반 종료에도 새 core를 띄워 줄
// 다른 화면을 기다린다(spec/03 5.1절 `closing`의 `error.data.reason`). 붙들린 기동 예약이 내려가기를 늦춰 그 사이 hello를 받는다.
#[tokio::test]
async fn hello_while_closing_names_why_it_closes() {
    // 교체로 내려가는 중.
    let t = TestCore::start().await;
    let held = t.core.reserve_spawn().unwrap();
    let mut attached = t.host().await;
    let mut newer = Client::connect(&t.sock()).await;
    newer
        .hello(json!({ "client": "host", "version": "9.9.9", "protocol": PROTOCOL }))
        .await
        .unwrap_err();
    newer
        .request("core.replace", json!({ "expectedSessions": 1 }))
        .await
        .unwrap();
    let mut late = Client::connect(&t.sock()).await;
    let e = late.hello_host().await.unwrap_err();
    assert_eq!(kind(&e), "closing");
    assert_eq!(e["data"]["reason"], json!("replace"));
    // 이미 붙은 화면이 내려가는 중에 보낸 요청의 closing도 같은 이유를 싣는다.
    let e = attached
        .request("host.workspaces.set", json!({ "workspaces": [] }))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "closing");
    assert_eq!(e["data"]["reason"], json!("replace"));
    drop(held);
    tokio::time::timeout(Duration::from_secs(5), t.core.wait_stopped())
        .await
        .unwrap();

    // 일반 종료(idle)로 내려가는 중.
    let t = TestCore::start().await;
    let held = t.core.reserve_spawn().unwrap();
    let core = t.core.clone();
    let down = tokio::spawn(async move { core.shutdown(CloseReason::Idle).await });
    while !t.core.is_closing() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let mut late = Client::connect(&t.sock()).await;
    let e = late.hello_host().await.unwrap_err();
    assert_eq!(kind(&e), "closing");
    assert_eq!(e["data"]["reason"], json!("idle"));
    drop(held);
    down.await.unwrap();
}

// 잡는 결함: 두 화면의 교체 요청이 엇갈릴 때 늦은 쪽(버전이 다른 화면의 `core.replace`, 붙은 화면의 `host.focus`)이 받는 `closing`에
// 이유가 없어, 화면이 다른 화면의 교체를 일반 종료로 오해하고 새 core를 기다리지 않고 직접 띄운다(spec/03 2.2·5.1절).
// 기존 시험이 못 잡는 이유: `hello`·`host.workspaces.set`의 `closing`만 이유를 확인한다.
// 기대값 출처: spec/03 5.1절(`closing`은 `error.data.reason`에 `core.closing`과 같은 값을 싣는다).
// 경우: 버전이 다른 화면 둘이 붙고, 하나가 먼저 교체한다(붙들린 기동 예약이 내려가기를 늦춘다) → 늦은 화면의 `core.replace`와 붙은 화면의 `host.focus`.
#[tokio::test]
async fn crossing_replace_requests_name_why_it_closes() {
    let t = TestCore::start().await;
    let held = t.core.reserve_spawn().unwrap();
    let mut attached = t.host().await;
    let mut first = Client::connect(&t.sock()).await;
    let mut second = Client::connect(&t.sock()).await;
    for c in [&mut first, &mut second] {
        c.hello(json!({ "client": "host", "version": "9.9.9", "protocol": PROTOCOL }))
            .await
            .unwrap_err();
    }
    first
        .request("core.replace", json!({ "expectedSessions": 1 }))
        .await
        .unwrap();

    let e = second
        .request("core.replace", json!({ "expectedSessions": 1 }))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "closing");
    assert_eq!(e["data"]["reason"], json!("replace"), "늦은 core.replace");
    let e = attached.request("host.focus", json!({})).await.unwrap_err();
    assert_eq!(kind(&e), "closing");
    assert_eq!(e["data"]["reason"], json!("replace"), "host.focus");
    drop(held);
    tokio::time::timeout(Duration::from_secs(5), t.core.wait_stopped())
        .await
        .unwrap();
}

// 잡는 결함: 화면이 물어본 뒤 세션이 새로 떴는데도 교체가 진행돼 그 세션이 말없이 끝난다(spec/03 2.2절).
#[tokio::test]
async fn replace_checks_running_sessions_and_shuts_down() {
    let t = TestCore::start().await;
    let (running, _) = t.core.reserve_spawn().unwrap().commit();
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
            .contains("사용법: ergane <명령>")
    );
    assert_eq!(
        *calls.lock().unwrap(),
        vec!["agent start --title t".to_owned(), "context --x".to_owned()]
    );
}

fn methods_cli_run() -> &'static str {
    <methods::CliRun as ergane_core::protocol::Method>::NAME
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
                Ok(ergane_core::protocol::Empty {})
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
            Event::Notice(ergane_core::protocol::NoticeEvent {
                notice_id: "n".into(),
                kind: ergane_core::protocol::NoticeKind::RefineFailed,
                harness: None,
                message: big.clone(),
                text: None,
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
        .tempdir_in(ergane_platform::testing::short_tmp())
        .unwrap();
    let root = home.path().join("ergane");
    // core.json 자리에 비지 않은 폴더를 두어 쓰기를 실패시킨다.
    std::fs::create_dir_all(root.join("core.json/x")).unwrap();
    let r = ergane_core::Core::start_in_process(home.path(), false).await;
    assert!(r.is_err());
    assert!(
        !root.join("core.sock").exists(),
        "기동 실패 뒤 소켓이 남으면 안 된다"
    );
}

// 잡는 결함(검토 16): cargo만으로 만든 개발 빌드가 배포와 같은 semver를 달아 버전 비교가 같은 것으로 본다.
#[test]
fn cargo_only_build_is_marked_local() {
    if option_env!("ERGANE_BUILD_VERSION").is_none() {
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
                    Ok(ergane_core::protocol::Empty {})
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
            Err(ergane_core::CoreError::failed("세션 메타를 읽지 못했다"))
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

// 잡는 결함: `memory.delete`가 기억 파일·목차 줄을 지우지 않거나, 지우고도 화면에 `memory.changed`가 가지 않아 목록이 낡은
// 채 남거나, 없는 이름·워크스페이스 없는 프로젝트 지정이 오류가 아니다. 복구가 실패한 읽기 전용 core에서는 지우지 않는다.
// (`memory.changed`는 폴더 감시도 내므로 이 시험이 요청 쪽 발행까지 따로 증명하지는 않는다.)
#[tokio::test]
async fn memory_delete_removes_and_notifies_and_is_refused_when_read_only() {
    use ergane_core::memory::{self, Side, store};
    use ergane_core::types::MemoryType;

    let t = TestCore::start().await;
    let ws = t.ws_dir("w-1");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        ws.join("workspace.json"),
        json!({ "workspacePath": t.home.path().join("no-repo") }).to_string(),
    )
    .unwrap();
    let key = memory::project_key_for_workspace_dir(&t.core, &ws)
        .await
        .unwrap();
    let side = Side::project(key);
    let input = store::AddInput {
        name: "gone".into(),
        description: "d".into(),
        memory_type: MemoryType::Project,
        body: "x".into(),
    };
    let paths = t.core.paths();
    store::add(
        paths,
        &side,
        std::slice::from_ref(&side),
        &input,
        "2026-01-01T00:00:00.000Z",
    )
    .unwrap();

    let mut h = t.host().await;
    let gone = json!({ "scope": "project", "name": "gone", "workspaceId": "w-1" });
    h.request("memory.read", gone.clone()).await.unwrap();
    h.request("memory.delete", gone.clone()).await.unwrap();
    assert!(
        h.next_event_named("memory.changed", Duration::from_secs(5))
            .await
            .is_some(),
        "지운 뒤 화면에 memory.changed가 간다"
    );
    let e = h.request("memory.read", gone.clone()).await.unwrap_err();
    assert_eq!(kind(&e), "not-found");
    assert!(
        !std::fs::read_to_string(side.index_path(paths))
            .unwrap()
            .contains("gone"),
        "목차에서 빠진다"
    );
    let e = h.request("memory.delete", gone).await.unwrap_err();
    assert_eq!(kind(&e), "not-found");
    let e = h
        .request("memory.delete", json!({ "scope": "project", "name": "x" }))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "invalid");

    let ro = TestCore::start_with(|r| {
        r.on_startup(|_core| async { Err(ergane_core::CoreError::failed("복구 실패")) });
    })
    .await;
    let mut h = ro.host().await;
    let e = h
        .request("memory.delete", json!({ "scope": "global", "name": "a" }))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "failed");
    assert!(e["message"].as_str().unwrap().starts_with("복구 실패"));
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
                    Err(ergane_core::CoreError::failed("폴더를 만들지 못했다"))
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
                Ok(ergane_core::protocol::Empty {})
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
    configure: impl FnOnce(&mut ergane_core::Registry) + Send + 'static,
) -> TestCore {
    TestCore::start_with(move |r| {
        r.on_startup(|_core| async {
            Err(ergane_core::CoreError::failed("세션 메타를 읽지 못했다"))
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
            Ok(ergane_core::protocol::Empty {})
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
            ergane_core::protocol::NoticeKind::HookFailed,
            |_core, _a| async { Ok(()) },
        );
    })
    .await;
    let mut h = t.host().await;
    let id = t.core.notify(
        ergane_core::NoticeTarget::All,
        ergane_core::NewNotice {
            kind: ergane_core::protocol::NoticeKind::HookFailed,
            harness: None,
            message: "훅 실패".into(),
            text: ergane_core::protocol::Text::new("hook.run-failed", []),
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
        .shutdown(ergane_core::protocol::CloseReason::Idle)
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
            Ok(ergane_core::protocol::Empty {})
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
                Ok(ergane_core::protocol::Empty {})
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
    let (running, _) = r.commit();
    assert_eq!(t.core.session_count(), 1);
    drop(running);
    assert_eq!(t.core.session_count(), 0);
    drop(t.core.reserve_spawn().unwrap()); // 기동 실패
    assert_eq!(t.core.session_count(), 0);
}

// ─── 2차 재검토 회귀 시험 ───

fn output(seq: u64) -> Event {
    Event::SessionOutput(SessionOutputParams {
        session_id: "s1".into(),
        seq,
        data_base64: "x".repeat(64 * 1024),
    })
}

// 잡는 결함(2차 재검토 1·2): 넘침이 resync만으로 풀려 스냅숏 직후 출력이 빠지거나, 넘침 처리가 거듭 뜨거나,
// 앞 넘침의 늦은 완료가 다음 넘침을 푼다.
#[tokio::test]
async fn overflow_cycle_resumes_after_snapshot_by_epoch() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let last_seq = Arc::new(AtomicU64::new(0));
    let (epoch_tx, mut epoch_rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let late_entered = Arc::new(tokio::sync::Notify::new());
    let late_gate = Arc::new(tokio::sync::Notify::new());
    let (ls, le, lg) = (last_seq.clone(), late_entered.clone(), late_gate.clone());
    let t = TestCore::start_with(move |r| {
        // 가짜 넘침 처리기: 세대를 알리고 resync를 넣는다.
        r.on_host_overflow(move |core, h, epoch| {
            let _ = epoch_tx.send(epoch);
            core.emit_to(
                &h,
                Event::SessionResync(ergane_core::protocol::SessionRef {
                    session_id: "s1".into(),
                }),
            );
            async { Ok(()) }
        });
        // 가짜 session.open: 세대를 읽고 스냅숏(지금까지 보낸 마지막 seq)을 답하며 출력을 다시 흐르게 한다.
        r.handle::<methods::SessionOpen, _, _>(move |ctx, p| {
            let (ls, le, lg) = (ls.clone(), le.clone(), lg.clone());
            async move {
                let host = ctx.conn.host_id.clone().unwrap();
                let epoch = ctx.core.host_overflow_epoch(&host);
                if p.session_id == "late" {
                    le.notify_one();
                    lg.notified().await;
                }
                let result = ergane_core::protocol::SessionOpenResult {
                    snapshot: ergane_core::protocol::Snapshot {
                        seq: ls.load(Ordering::SeqCst),
                        data_base64: String::new(),
                    },
                    cols: p.cols,
                    rows: p.rows,
                    running: true,
                };
                ctx.core.reply_snapshot_and_resume(&ctx, epoch, &result)?;
                Ok(result)
            }
        });
    })
    .await;
    let mut h = t.host().await;
    let host = h.host_id.clone().unwrap();
    let emit = |seq: u64| {
        last_seq.store(seq, Ordering::SeqCst);
        t.core.emit_to(&host, output(seq));
    };

    // 첫 넘침: 처리기가 한 번 불리고 resync가 온다.
    for seq in 1..=100 {
        emit(seq);
    }
    let e1 = tokio::time::timeout(Duration::from_secs(5), epoch_rx.recv())
        .await
        .unwrap()
        .unwrap();
    h.next_event_named("session.resync", Duration::from_secs(5))
        .await
        .expect("resync");
    emit(101); // 넘친 동안이라 버려진다(스냅숏에 든다).

    // 늦은 열기: 첫 세대를 읽고 멈춘다.
    h.send_raw(b"{\"jsonrpc\":\"2.0\",\"id\":70,\"method\":\"session.open\",\"params\":{\"sessionId\":\"late\",\"cols\":80,\"rows\":24}}\n")
        .await
        .unwrap();
    late_entered.notified().await;

    // 다시 열기: 스냅숏 seq 101, 그 뒤 102는 반드시 온다.
    let r = h
        .request(
            "session.open",
            json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
        )
        .await
        .unwrap();
    assert_eq!(r["snapshot"]["seq"], 101);
    emit(102);
    let v = h
        .next_event_named("session.output", Duration::from_secs(5))
        .await
        .expect("102");
    assert_eq!(v["params"]["seq"], 102, "스냅숏 다음 출력이 빠졌다");

    // 둘째 넘침: 처리기가 새 세대로 한 번 더 불린다.
    for seq in 103..=202 {
        emit(seq);
    }
    let e2 = tokio::time::timeout(Duration::from_secs(5), epoch_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_ne!(e1, e2);

    // 첫 세대의 늦은 완료는 둘째 넘침을 풀지 않는다: 그 뒤 출력 203은 버려진다.
    late_gate.notify_one();
    h.wait_reply(70).await.unwrap();
    emit(203);
    t.core.emit_to(&host, Event::BoardChanged);
    loop {
        let v = h
            .next_event(Duration::from_secs(5))
            .await
            .expect("board.changed");
        assert!(
            !(v["method"] == "session.output" && v["params"]["seq"] == 203),
            "앞 세대의 늦은 완료가 둘째 넘침을 풀었다"
        );
        if v["method"] == "board.changed" {
            break;
        }
    }
    assert!(epoch_rx.try_recv().is_err(), "넘침 처리가 거듭 불렸다");
}

// 잡는 결함(2차 재검토 1): 넘침 처리기가 없으면 resync 없이 출력이 다시 흘러 화면이 빈 구간을 모른다.
#[tokio::test]
async fn overflow_without_handler_closes_connection() {
    // sessions가 거는 넘침 처리기를 떼어 처리기가 없는 core로 띄운다.
    let t = TestCore::start_with(|r| r.clear_host_overflow()).await;
    let mut h = t.host().await;
    let host = h.host_id.clone().unwrap();
    for seq in 1..=100 {
        t.core.emit_to(&host, output(seq));
    }
    let eof = tokio::time::timeout(Duration::from_secs(10), async {
        while h.read_line().await.is_some() {}
    })
    .await;
    assert!(eof.is_ok(), "연결이 닫혀야 한다");
    wait_hosts(&t, 0).await;
}

// 잡는 결함(2차 재검토 3): 끊김 처리가 수락 작업에 잡히지 않아 on_shutdown·잠금 해제가 그보다 먼저 끝난다.
#[tokio::test]
async fn shutdown_waits_for_detach_handler() {
    let order: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let entered = Arc::new(tokio::sync::Notify::new());
    let gate = Arc::new(tokio::sync::Notify::new());
    let (o1, o2, e1, g1) = (order.clone(), order.clone(), entered.clone(), gate.clone());
    let t = TestCore::start_with(move |r| {
        r.on_host_detached(move |_core, _h| {
            let (o, e, g) = (o1.clone(), e1.clone(), g1.clone());
            async move {
                e.notify_one();
                g.notified().await;
                o.lock().unwrap().push("detached done");
            }
        });
        r.on_shutdown(move |_core, _r| {
            let o = o2.clone();
            async move { o.lock().unwrap().push("shutdown hooks") }
        });
    })
    .await;
    let h = t.host().await;
    drop(h);
    entered.notified().await; // 끊김 처리가 돌고 있다.
    let core = t.core.clone();
    let sd = tokio::spawn(async move {
        core.shutdown(ergane_core::protocol::CloseReason::Idle)
            .await
    });
    let early = tokio::time::timeout(Duration::from_secs(1), t.core.wait_stopped()).await;
    assert!(early.is_err(), "끊김 처리가 끝나기 전에 내려갔다");
    assert!(order.lock().unwrap().is_empty());
    gate.notify_one();
    sd.await.unwrap();
    assert_eq!(
        *order.lock().unwrap(),
        vec!["detached done", "shutdown hooks"]
    );
}

// 잡는 결함(2차 재검토 6, 3차 재검토 4): 백그라운드 기동의 예약이 수락 작업에 잡히지 않거나, commit이 세션 맵
// 등록 전에 수락 작업을 놓아 기동 중에 내려간다.
#[tokio::test]
async fn shutdown_waits_for_spawn_reservation() {
    let t = TestCore::start().await;
    let r = t.core.reserve_spawn().unwrap();
    let core = t.core.clone();
    let sd = tokio::spawn(async move {
        core.shutdown(ergane_core::protocol::CloseReason::Idle)
            .await
    });
    let early = tokio::time::timeout(Duration::from_secs(1), t.core.wait_stopped()).await;
    assert!(early.is_err(), "예약이 남았는데 내려갔다");
    let (running, op) = r.commit();
    // 세션 맵에 등록하는 동안(가드를 쥔 동안)도 기다린다.
    let early = tokio::time::timeout(Duration::from_secs(1), t.core.wait_stopped()).await;
    assert!(early.is_err(), "commit 뒤 등록을 마치기 전에 내려갔다");
    drop(op);
    sd.await.unwrap();
    drop(running);
}

// 잡는 결함(2차 재검토 5): 처리기가 future를 만들기 전에 패닉하면 그 요청에 답이 오지 않는다.
#[tokio::test]
async fn handler_panic_while_building_answers_failed() {
    let t = TestCore::start_with(|r| {
        r.handle::<methods::SessionRename, _, _>(|_ctx, p| {
            assert_ne!(p.title, "boom", "생성 중 패닉");
            async { Ok(ergane_core::protocol::Empty {}) }
        });
    })
    .await;
    let mut h = t.host().await;
    let e = h
        .request(
            "session.rename",
            json!({ "sessionId": "s1", "title": "boom" }),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "failed");
}

struct PanickingDirectory;
impl ergane_core::contracts::SessionDirectory for PanickingDirectory {
    fn exists(
        &self,
        _core: ergane_core::Core,
        _workspace_id: String,
        _session_id: String,
    ) -> ergane_core::registry::BoxFuture<'static, bool> {
        panic!("세션 확인 패닉")
    }
}

// 잡는 결함(2차 재검토 5): CLI·훅의 세션 확인이 패닉하면 그 요청에 답이 오지 않는다.
#[tokio::test]
async fn session_check_panic_answers_failed() {
    let t =
        TestCore::start_with(|r| r.provide_session_directory(Arc::new(PanickingDirectory))).await;
    let mut cli = Client::connect(&t.sock()).await;
    cli.hello_cli(&t.ws_dir("app-1a2b"), "s1").await.unwrap();
    let e = cli
        .request("cli.run", json!({ "argv": ["context"] }))
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "failed");
}

// 잡는 결함: 프로젝트 폴더를 옮긴 뒤 hermes 대화의 셸에서 부른 CLI와 훅이 옛 워크스페이스를 가리켜 거절된다. 하나로
// 정해지지 않는데 아무 워크스페이스나 쓴다. 기대값 출처: spec/03 7.8절.
#[tokio::test]
async fn a_moved_workspace_is_found_by_its_session() {
    let t = TestCore::start_with(|r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
        r.cli_read("context", |ctx, _a| async move {
            CliRunResult::ok(ctx.session.workspace_id.clone())
        });
    })
    .await;
    for (ws, sid) in [("new", "moved"), ("new", "twice"), ("copy", "twice")] {
        std::fs::create_dir_all(t.ws_dir(ws).join("sessions").join(sid)).unwrap();
    }
    for (sid, want) in [("moved", "new"), ("twice", "gone"), ("unknown", "gone")] {
        let mut cli = Client::connect(&t.sock()).await;
        cli.hello_cli(&t.ws_dir("gone"), sid).await.unwrap();
        let r = cli
            .request("cli.run", json!({ "argv": ["context"] }))
            .await
            .unwrap();
        assert_eq!(r["stdout"], want, "{sid}");
    }
}

// 잡는 결함(2차 재검토 5): 실패한 요청의 after_reply(성공 뒤 할 일)가 돈다.
#[tokio::test]
async fn after_reply_skipped_on_failure() {
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let t = TestCore::start_with(move |r| {
        r.handle::<methods::SessionRename, _, _>(move |ctx, _p| {
            let tx = tx.lock().unwrap().take().unwrap();
            async move {
                ctx.after_reply(async move {
                    let _ = tx.send(());
                });
                Err::<ergane_core::protocol::Empty, _>(ergane_core::CoreError::failed("실패"))
            }
        });
    })
    .await;
    let mut h = t.host().await;
    h.request("session.rename", json!({ "sessionId": "s1", "title": "x" }))
        .await
        .unwrap_err();
    let ran = tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .unwrap();
    assert!(ran.is_err(), "실패한 요청의 after_reply가 돌았다");
}

// 잡는 결함(2차 재검토 4): 인자가 아주 많은 CLI 요청에서 명령 찾기가 인자 수의 제곱으로 늘어 연결 읽기를 붙잡는다.
#[tokio::test]
async fn cli_lookup_cost_does_not_grow_with_args() {
    let t = TestCore::start_with(|r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
        r.cli_read("context", |_ctx, a| async move {
            CliRunResult::ok(format!("{}\n", a.len()))
        });
    })
    .await;
    let mut cli = Client::connect(&t.sock()).await;
    cli.hello_cli(&t.ws_dir("app-1a2b"), "s1").await.unwrap();
    let mut argv = vec!["context".to_owned()];
    argv.extend(std::iter::repeat_n("a".to_owned(), 100_000));
    let started = std::time::Instant::now();
    let r = cli
        .request("cli.run", json!({ "argv": argv }))
        .await
        .unwrap();
    assert_eq!(r["stdout"], "100000\n");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "걸린 시간 {:?}",
        started.elapsed()
    );
}

// ─── 3차 재검토 회귀 시험 ───

/// 화면 `host`에 출력 100덩어리(6.4MB)를 보내 넘치게 한다.
fn flood(t: &TestCore, host: &str, from: u64) {
    for seq in from..from + 100 {
        t.core.emit_to(host, output(seq));
    }
}

/// 넘침 처리기가 오류·패닉으로 끝나면 연결을 닫는다.
async fn overflow_failure_closes(panic: bool) {
    let t = TestCore::start_with(move |r| {
        r.on_host_overflow(move |_core, _h, _epoch| async move {
            assert!(!panic, "넘침 처리기 패닉");
            Err(ergane_core::CoreError::failed("resync 실패"))
        });
    })
    .await;
    let mut h = t.host().await;
    let host = h.host_id.clone().unwrap();
    flood(&t, &host, 1);
    let eof = tokio::time::timeout(Duration::from_secs(10), async {
        while h.read_line().await.is_some() {}
    })
    .await;
    assert!(eof.is_ok(), "연결이 닫혀야 한다");
    wait_hosts(&t, 0).await;
}

// 잡는 결함(3차 재검토 3): 넘침 처리기가 실패해도 연결을 그대로 두어 화면이 빈 구간을 모른다.
#[tokio::test]
async fn overflow_handler_error_closes_connection() {
    overflow_failure_closes(false).await;
}

// 잡는 결함(3차 재검토 3): 넘침 처리기가 패닉해도 연결을 그대로 둔다.
#[tokio::test]
async fn overflow_handler_panic_closes_connection() {
    overflow_failure_closes(true).await;
}

// 잡는 결함(3차 재검토 3): 앞 세대 처리기의 늦은 실패가 이미 다음 세대로 복구 중인 정상 연결을 닫는다.
#[tokio::test]
async fn late_overflow_failure_keeps_next_epoch() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let gate = Arc::new(tokio::sync::Notify::new());
    let done = Arc::new(tokio::sync::Notify::new());
    let (e2, g2, d2) = (entered.clone(), gate.clone(), done.clone());
    let (epoch_tx, mut epoch_rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let t = TestCore::start_with(move |r| {
        r.on_host_overflow(move |core, h, epoch| {
            let (e, g, d, tx) = (e2.clone(), g2.clone(), d2.clone(), epoch_tx.clone());
            async move {
                let _ = tx.send(epoch);
                if epoch == 1 {
                    e.notify_one();
                    g.notified().await;
                    d.notify_one();
                    return Err(ergane_core::CoreError::failed("늦은 실패"));
                }
                core.emit_to(
                    &h,
                    Event::SessionResync(ergane_core::protocol::SessionRef {
                        session_id: "s1".into(),
                    }),
                );
                Ok(())
            }
        });
        r.handle::<methods::SessionOpen, _, _>(|ctx, p| async move {
            let epoch = ctx
                .core
                .host_overflow_epoch(ctx.conn.host_id.as_deref().unwrap());
            let result = ergane_core::protocol::SessionOpenResult {
                snapshot: ergane_core::protocol::Snapshot {
                    seq: 0,
                    data_base64: String::new(),
                },
                cols: p.cols,
                rows: p.rows,
                running: true,
            };
            ctx.core.reply_snapshot_and_resume(&ctx, epoch, &result)?;
            Ok(result)
        });
    })
    .await;
    let mut h = t.host().await;
    let host = h.host_id.clone().unwrap();
    flood(&t, &host, 1);
    entered.notified().await; // 세대 1 처리기가 멈춰 있다.
    // 화면이 다시 열어 세대 1을 풀고, 곧 세대 2로 넘친다.
    h.request(
        "session.open",
        json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    assert_eq!(t.core.host_overflow_epoch(&host), None);
    flood(&t, &host, 101);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), epoch_rx.recv())
            .await
            .unwrap(),
        Some(1)
    );
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), epoch_rx.recv())
            .await
            .unwrap(),
        Some(2)
    );
    gate.notify_one();
    done.notified().await; // 세대 1 처리기가 실패를 돌려준다.
    tokio::time::sleep(Duration::from_millis(200)).await; // 잘못 닫는다면 닫힐 틈
    h.request("core.ping", json!({}))
        .await
        .expect("연결이 살아 있어야 한다");
    assert_eq!(t.core.host_count(), 1);
}

// 잡는 결함(3차 재검토 1): 16MiB를 넘어 failed로 바뀐 스냅숏 답에도 넘침을 풀어 출력 연속성이 깨진다.
#[tokio::test]
async fn oversized_snapshot_reply_does_not_resume() {
    let t = TestCore::start_with(|r| {
        r.on_host_overflow(|_core, _h, _e| async { Ok(()) });
        r.handle::<methods::SessionOpen, _, _>(|ctx, p| async move {
            let epoch = ctx
                .core
                .host_overflow_epoch(ctx.conn.host_id.as_deref().unwrap());
            let result = ergane_core::protocol::SessionOpenResult {
                snapshot: ergane_core::protocol::Snapshot {
                    seq: 0,
                    data_base64: "x".repeat(MAX_LINE_BYTES + 1),
                },
                cols: p.cols,
                rows: p.rows,
                running: true,
            };
            ctx.core.reply_snapshot_and_resume(&ctx, epoch, &result)?;
            Ok(result)
        });
    })
    .await;
    let mut h = t.host().await;
    let host = h.host_id.clone().unwrap();
    flood(&t, &host, 1);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while t.core.host_overflow_epoch(&host).is_none() {
        assert!(std::time::Instant::now() < deadline, "넘치지 않았다");
        tokio::task::yield_now().await;
    }
    let e = h
        .request(
            "session.open",
            json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
        )
        .await
        .unwrap_err();
    assert_eq!(e["message"], "답이 너무 크다");
    assert!(
        t.core.host_overflow_epoch(&host).is_some(),
        "실패한 스냅숏 답으로 넘침이 풀렸다"
    );
}

// 잡는 결함(3차 재검토 2): 처리기가 스냅숏 답을 직접 넣은 뒤 패닉하면 after_reply가 버려지거나 같은 id로 두 번 답한다.
#[tokio::test]
async fn direct_reply_then_panic_keeps_success() {
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let t = TestCore::start_with(move |r| {
        r.handle::<methods::SessionOpen, _, _>(move |ctx, p| {
            let tx = tx.lock().unwrap().take().unwrap();
            async move {
                ctx.after_reply(async move {
                    let _ = tx.send(());
                });
                let result = ergane_core::protocol::SessionOpenResult {
                    snapshot: ergane_core::protocol::Snapshot {
                        seq: 7,
                        data_base64: String::new(),
                    },
                    cols: p.cols,
                    rows: p.rows,
                    running: true,
                };
                ctx.core.reply_snapshot_and_resume(&ctx, None, &result)?;
                panic!("답을 넣은 뒤 패닉");
            }
        });
    })
    .await;
    let mut h = t.host().await;
    let r = h
        .request(
            "session.open",
            json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
        )
        .await
        .unwrap();
    assert_eq!(r["snapshot"]["seq"], 7);
    tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .unwrap()
        .expect("성공 답 뒤의 after_reply가 돌지 않았다");
    // 같은 id로 두 번째 답이 오지 않는다: 뒤에 보낸 ping의 답까지 읽으며 본다.
    h.send_raw(b"{\"jsonrpc\":\"2.0\",\"id\":990,\"method\":\"core.ping\"}\n")
        .await
        .unwrap();
    loop {
        let v = h.read_line().await.expect("ping 답");
        if v["id"] == 990 {
            break;
        }
        assert!(v.get("id").is_none(), "같은 요청에 답이 또 왔다: {v}");
    }
}

// ─── 최종 수정 묶음 A 회귀 시험 ───

/// 처리기가 성공을 돌려주기 전에 화면이 끊겨 답이 연결 큐에 들어가지 못한다. `direct`면 처리기가 스냅숏 답을 직접 넣는다
/// (`Core::reply_snapshot_and_resume`, 세션 열기가 화면을 붙이는 길). 걸어 둔 after_reply는 버려져야 한다.
async fn reply_to_closed_connection(direct: bool) {
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let (direct_tx, direct_rx) = tokio::sync::oneshot::channel::<bool>();
    let direct_tx = Arc::new(Mutex::new(Some(direct_tx)));
    let entered = Arc::new(tokio::sync::Notify::new());
    let gate = Arc::new(tokio::sync::Notify::new());
    let (e2, g2) = (entered.clone(), gate.clone());
    let t = TestCore::start_with(move |r| {
        r.handle::<methods::SessionOpen, _, _>(move |ctx, p| {
            let tx = tx.lock().unwrap().take().unwrap();
            let direct_tx = direct_tx.lock().unwrap().take().unwrap();
            let (entered, gate) = (e2.clone(), g2.clone());
            async move {
                ctx.after_reply(async move {
                    let _ = tx.send(());
                });
                entered.notify_one();
                gate.notified().await;
                let result = ergane_core::protocol::SessionOpenResult {
                    snapshot: ergane_core::protocol::Snapshot {
                        seq: 0,
                        data_base64: String::new(),
                    },
                    cols: p.cols,
                    rows: p.rows,
                    running: true,
                };
                if direct {
                    let r = ctx.core.reply_snapshot_and_resume(&ctx, None, &result);
                    let _ = direct_tx.send(r.is_ok());
                    r?;
                }
                Ok(result)
            }
        });
    })
    .await;
    let mut h = t.host().await;
    h.send_raw(
        b"{\"jsonrpc\":\"2.0\",\"id\":77,\"method\":\"session.open\",\"params\":{\"sessionId\":\"s1\",\"cols\":80,\"rows\":24}}\n",
    )
    .await
    .unwrap();
    entered.notified().await;
    drop(h);
    wait_hosts(&t, 0).await; // 읽기가 끝나 연결이 더 받지 않는다.
    gate.notify_one();
    if direct {
        assert!(
            !direct_rx.await.unwrap(),
            "닫힌 연결에 넣지 못한 스냅숏 답을 성공으로 돌려줬다(화면을 붙인다)"
        );
    }
    let ran = tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .unwrap();
    assert!(ran.is_err(), "큐에 넣지 못한 답의 after_reply가 돌았다");
}

// 잡는 결함(묶음 A 1): 답이 닫힌 연결 큐에 들어가지 못했는데 성공으로 보고 after_reply를 돌린다.
#[tokio::test]
async fn after_reply_skipped_when_reply_not_queued() {
    reply_to_closed_connection(false).await;
}

// 잡는 결함(묶음 A 1): 스냅숏 답이 닫힌 연결 큐에 들어가지 못했는데 Ok를 돌려줘 세션 열기가 화면을 붙이고 after_reply를 돌린다.
#[tokio::test]
async fn direct_snapshot_reply_to_closed_connection_fails() {
    reply_to_closed_connection(true).await;
}

// ─── 묶음 A 수정 라운드 1 ───

/// 연결 전체 상한(server/conn.rs `CONN_LIMIT`, 16MiB 답 하나 + 여유).
const CONN_LIMIT: usize = 32 * 1024 * 1024;

/// 그 화면의 보낼 줄이 연결 전체 상한에서 `room`바이트만 남게 제어 이벤트(알림) 둘을 넣는다. 화면이 읽지 않으면 줄이
/// 빠지지 않는다(쓰는 중인 줄도 상한에 든다).
fn fill_outbox(t: &TestCore, host: &str, room: usize) {
    use ergane_core::protocol::codec::encode_event;
    use ergane_core::protocol::{NoticeEvent, NoticeKind};
    let notice = |n: usize| {
        Event::Notice(NoticeEvent {
            notice_id: "notice-fill".into(),
            kind: NoticeKind::RefineFailed,
            harness: None,
            message: "x".repeat(n),
            text: None,
            actions: None,
        })
    };
    let overhead = encode_event(&notice(0)).unwrap().len();
    let first = MAX_LINE_BYTES - overhead;
    let second = CONN_LIMIT - room - MAX_LINE_BYTES - overhead;
    for n in [first, second] {
        assert!(t.core.emit_to(host, notice(n)), "알림을 넣지 못했다");
    }
}

// 잡는 결함(묶음 A 수정 1): 교체를 수락해 Closing으로 넘어간 뒤 답이 연결 큐에 들어가지 못하면(화면이 끊기거나 줄이 꽉
// 참) 종료를 after_reply와 함께 버려, core가 Closing에 멈춘 채 소켓·core.lock을 남긴다.
#[tokio::test]
async fn replace_shuts_down_even_if_reply_is_not_queued() {
    let t = TestCore::start().await;
    let mut h = t.host().await;
    let host = h.host_id.clone().unwrap();
    fill_outbox(&t, &host, 10);
    h.send_raw(
        b"{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"core.replace\",\"params\":{\"expectedSessions\":0}}\n",
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(15), t.core.wait_stopped())
        .await
        .expect("교체를 수락했는데 내려가지 않았다");
    assert!(!t.sock().exists(), "소켓이 남았다");
}

// 잡는 결함(묶음 A 수정 4): 내려가는 중(Closing)에 넘침 처리기가 실패하면 연결을 닫아, 줄에 든 `core.closing`이 화면에
// 닿지 않는다.
#[tokio::test]
async fn overflow_failure_while_closing_keeps_closing_event() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let gate = Arc::new(tokio::sync::Notify::new());
    let (e2, g2) = (entered.clone(), gate.clone());
    let t = TestCore::start_with(move |r| {
        r.on_host_overflow(move |_core, _h, _epoch| {
            let (entered, gate) = (e2.clone(), g2.clone());
            async move {
                entered.notify_one();
                gate.notified().await;
                Err(ergane_core::CoreError::failed("resync 실패"))
            }
        });
    })
    .await;
    let mut h = t.host().await;
    let host = h.host_id.clone().unwrap();
    // 쓰기 작업이 첫 출력을 꺼내 쓰다가 막히게 한다(화면이 읽지 않는다). 뒤에 넣을 core.closing은 그 뒤에 선다.
    t.core.emit_to(&host, output(0));
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    flood(&t, &host, 1);
    entered.notified().await;
    let core = t.core.clone();
    let shutdown = tokio::spawn(async move {
        core.shutdown(ergane_core::protocol::CloseReason::Idle)
            .await
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !t.core.is_closing() {
        assert!(
            std::time::Instant::now() < deadline,
            "내려가기가 시작되지 않았다"
        );
        tokio::task::yield_now().await;
    }
    gate.notify_one();
    // 처리기 실패의 뒤처리(닫을지 판정)가 끝나 수락 작업이 0이 되면 내려가기가 화면 목록을 비운다. 그때까지 읽지 않는다
    // (읽으면 닫히기 전에 core.closing이 먼저 나갈 수 있다).
    wait_hosts(&t, 0).await;
    let mut saw_closing = false;
    tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(v) = h.read_line().await {
            saw_closing |= v["method"] == "core.closing";
        }
    })
    .await
    .expect("연결이 끝나지 않았다");
    assert!(saw_closing, "core.closing이 화면에 닿지 않았다");
    shutdown.await.unwrap();
}

struct NoHarness;

impl ergane_core::adapter::HarnessLocator for NoHarness {
    fn resolve(
        &self,
        _: ergane_core::harness::Harness,
    ) -> ergane_core::registry::BoxFuture<'static, Option<ergane_platform::env::Program>> {
        Box::pin(async { None })
    }
    fn env(
        &self,
    ) -> ergane_core::registry::BoxFuture<'static, std::collections::BTreeMap<String, String>> {
        Box::pin(async { Default::default() })
    }
}

// 잡는 결함: 띄우려는 하니스의 실행 파일이 없는데 요청만 실패하고 화면에는 아무 알림이 가지 않아, 사용자가 왜 안 뜨는지 모른다.
#[tokio::test]
async fn missing_harness_executable_raises_cli_not_found_notice() {
    let t = TestCore::start().await;
    ergane_core::sessions::set_locator(&t.core, Arc::new(NoHarness));
    let project = tempfile::Builder::new()
        .prefix("abp")
        .tempdir_in(ergane_platform::testing::short_tmp())
        .unwrap();
    let path = ergane_platform::path::real(project.path()).unwrap();
    let mut h = t.host().await;
    h.request(
        "host.workspaces.set",
        json!({ "workspaces": [path.to_string_lossy()] }),
    )
    .await
    .unwrap();

    let err = h
        .request(
            "session.create",
            json!({ "workspacePath": path.to_string_lossy(), "kind": "cli", "harness": "codex", "cols": 80, "rows": 24 }),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&err), "failed");
    let notice = h
        .next_event_named("notice", Duration::from_secs(5))
        .await
        .expect("cli-not-found 알림");
    assert_eq!(notice["params"]["kind"], "cli-not-found");
    assert_eq!(notice["params"]["harness"], "codex");
}

// 잡는 결함: 미뤄 둔 하니스 이름 넣기가 실패해도 로그만 남아, 사용자는 이름이 하니스에 들어가지 않은 것을 모른다. 하니스
// 이름을 읽을 수 있으면 그 이름으로 되돌려야 하는데 되돌리지 않거나, 읽지 못했는데 표시 이름을 지우고 넣지 않은 이름을 버려
// 다시 넣을 길이 없어진다.
// 기대값 출처: spec/02 2.5절 '반영에 실패하면 실패를 알리고 하니스 이름으로 되돌린다', 최종 수정 라운드 2 메인 판정 G1-11
// (넣기 실패는 늘 알리고, 하니스 이름을 읽지 못하면 기록을 그대로 둔다).
#[tokio::test(flavor = "multi_thread")]
async fn deferred_rename_failure_raises_notice_and_reverts_only_known_name() {
    for readable in [false, true] {
        let rig = fake_harness::Rig::start().await;
        let (mut a, ws) = rig.host(true).await;
        let (sid, _) = rig.create(&mut a, "agy", json!({})).await;
        a.request(
            "session.rename",
            json!({ "sessionId": sid, "title": "내 이름" }),
        )
        .await
        .unwrap();
        let annotations = rig.home.path().join(".gemini/antigravity-cli/annotations");
        std::fs::create_dir_all(annotations.parent().unwrap()).unwrap();
        if readable {
            // 넣을 곳(annotations 폴더)에 쓸 수 없고, 하니스 이름은 없다고 읽힌다.
            std::fs::create_dir_all(&annotations).unwrap();
            ergane_platform::testing::deny_write(&annotations);
        } else {
            // 넣기도 읽기도 실패한다.
            std::fs::create_dir_all(&annotations).unwrap();
            std::fs::write(annotations.join("g9.pbtxt"), "title:\"하니스 이름\"").unwrap();
            ergane_platform::testing::deny_write(&annotations);
            ergane_platform::testing::deny_read(&annotations);
        }
        a.request("session.detach", json!({ "sessionId": sid }))
            .await
            .unwrap();
        rig.hook(
            &ws,
            &sid,
            "agy",
            "PreInvocation",
            json!({ "conversationId": "g9" }),
        )
        .await;

        let notice = a
            .next_event_named("notice", Duration::from_secs(10))
            .await
            .expect("rename-failed 알림");
        ergane_platform::testing::allow(&annotations);
        assert_eq!(
            notice["params"]["kind"], "rename-failed",
            "readable={readable}"
        );
        assert_eq!(notice["params"]["harness"], "agy");
        let m = rig.session_json(&ws, &sid);
        if readable {
            assert!(m.get("pendingHarnessTitle").is_none(), "보관 이름을 비운다");
            assert_ne!(m["title"], "내 이름", "하니스 이름으로 되돌린다");
        } else {
            assert_eq!(
                (m["title"].clone(), m["pendingHarnessTitle"].clone()),
                (json!("내 이름"), json!("내 이름")),
                "읽지 못하면 기록을 그대로 둔다"
            );
        }
    }
}
