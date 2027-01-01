//! 여러 화면 붙이기: 떠나기·끝내기, 붙을 화면, 크기 주인, 느린 화면의 resync(spec/03 7.3·7.4절).

mod common;
mod fake_harness;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine;
use ergane_core::contracts::{NewSession, PtyHandle};
use ergane_core::types::SessionKind;
use fake_harness::{Rig, until};
use serde_json::{Value, json};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

async fn open(c: &mut common::Client, sid: &str, cols: u16, rows: u16) -> Value {
    c.request(
        "session.open",
        json!({ "sessionId": sid, "cols": cols, "rows": rows }),
    )
    .await
    .unwrap()
}

// 잡는 결함: 두 화면이 동시에 떠나면 둘 다 마지막이라고 보고 두 번 끝내거나(턴 기록·종료가 겹침) 아무도 끝내지 않는다.
// 화면 연결이 끊긴 것을 떠난 것으로 치지 않아 세션이 남는다.
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_detach_ends_once_and_disconnect_detaches() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (mut b, _) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    open(&mut b, &sid, 100, 30).await;
    let h = rig.pty.last();
    let (ra, rb) = tokio::join!(
        a.request("session.detach", json!({ "sessionId": sid })),
        b.request("session.detach", json!({ "sessionId": sid })),
    );
    let ended: Vec<bool> = [ra.unwrap(), rb.unwrap()]
        .iter()
        .map(|r| r["ended"].as_bool().unwrap())
        .collect();
    assert_eq!(
        ended.iter().filter(|e| **e).count(),
        1,
        "한 번만 끝낸다: {ended:?}"
    );
    assert!(h.fake().was_terminated() && h.fake().was_replay_closed());
    assert!(rig.session_json(&ws, &sid)["closedAt"].is_string());

    let (sid, _) = rig.create(&mut a, "codex", json!({})).await;
    let h = rig.pty.last();
    drop(a);
    until("끊김 = detach", || h.fake().was_terminated()).await;
    until("closedAt", || {
        rig.session_json(&ws, &sid)["closedAt"].is_string()
    })
    .await;
}

// 잡는 결함: 닫기 확인이 다른 화면 수·작업 중을 틀리게 알리거나, 확인 창이 떠 있는 사이 다른 화면이 붙었는데 detach가 세션을
// 끝낸다. `openTab`으로 잡힌 화면이 붙기 전에 마지막 화면이 떠나면 서브가 끝난다.
#[tokio::test(flavor = "multi_thread")]
async fn close_plan_late_attach_and_reserved_viewer_keep_session() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (mut b, _) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let p = a
        .request("session.closePlan", json!({ "sessionId": sid }))
        .await
        .unwrap();
    assert_eq!(p, json!({ "working": false, "otherViewers": 0 }));
    rig.hook(
        &ws,
        &sid,
        "claude",
        "UserPromptSubmit",
        json!({ "session_id": sid }),
    )
    .await;
    // claude 시작 표시에도 하니스 세션 id를 적는다.
    let start: Value = serde_json::from_slice(
        &std::fs::read(rig.core.paths().turn_start_json(&ws, &sid)).unwrap(),
    )
    .unwrap();
    assert_eq!(start["sessionId"], sid);
    let p = a
        .request("session.closePlan", json!({ "sessionId": sid }))
        .await
        .unwrap();
    assert_eq!(p["working"], true);
    open(&mut b, &sid, 100, 30).await; // 확인 창이 떠 있는 사이 붙음
    let r = a
        .request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    assert_eq!(r["ended"], false);
    let r = b
        .request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    assert_eq!(r["ended"], true);

    // 서브: B를 붙을 화면으로 잡는다. A만 붙었다 떠나도 끝나지 않는다.
    let (parent, _) = rig.create(&mut a, "claude", json!({})).await;
    let proj = std::path::PathBuf::from(rig.workspace_json(&ws)["workspacePath"].as_str().unwrap());
    let sub = rig
        .core
        .session_lifecycle()
        .create(
            rig.core.clone(),
            NewSession {
                workspace_id: ws.clone(),
                kind: SessionKind::Cli,
                harness: Some(ergane_core::harness::Harness::Codex),
                model: None,
                effort: None,
                title: Some("서브".into()),
                prompt: None,
                shell: None,
                cwd: proj,
                isolated: false,
                parent_session_id: Some(parent),
                agent_name: Some("n".into()),
                agent_role: None,
                launch_args: vec![],
                size: None,
                open_tab_hosts: vec![b.host_id.clone().unwrap()],
            },
        )
        .await
        .unwrap()
        .session_id;
    let ev = b
        .next_event_named("session.openTab", Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(ev["params"]["sessionId"], sub);
    let h = rig.pty.last();
    open(&mut a, &sub, 100, 30).await;
    let r = a
        .request("session.detach", json!({ "sessionId": sub }))
        .await
        .unwrap();
    assert_eq!(r["ended"], false, "붙을 화면 B가 남았다");
    open(&mut b, &sub, 100, 30).await;
    let r = b
        .request("session.detach", json!({ "sessionId": sub }))
        .await
        .unwrap();
    assert_eq!(r["ended"], true);
    assert!(h.fake().was_terminated());
}

// 잡는 결함: 크기 주인이 입력·초점을 따라가지 않거나, 주인 아닌 화면의 resize가 PTY를 바꾸거나, 주인이 떠난 뒤 남은 화면
// 크기로 돌아가지 않는다. 겹친 크기 요청 중 마지막 것이 이기지 않는다. 주인 아닌 화면이 크기를 바꿔 달라고 했을 때 지금
// 크기를 돌려받지 못해, 자기 창 크기로 먼저 그린 채 남는다(spec/03 7.3절).
#[tokio::test(flavor = "multi_thread")]
async fn size_owner_follows_input_focus_and_hands_over() {
    let rig = Rig::start().await;
    let (mut a, _ws) = rig.host(true).await;
    let (mut b, _) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let h = rig.pty.last();
    let r = open(&mut b, &sid, 120, 40).await;
    assert_eq!(
        (r["cols"].clone(), r["rows"].clone()),
        (json!(100), json!(30)),
        "붙기만 해서는 주인이 아니다"
    );
    b.request(
        "session.resize",
        json!({ "sessionId": sid, "cols": 121, "rows": 41 }),
    )
    .await
    .unwrap();
    assert_eq!(h.fake().size(), (100, 30), "주인 아닌 화면의 resize");
    let ev = b
        .next_event_named("session.size", Duration::from_secs(2))
        .await
        .expect("바꾸지 않은 크기 요청에도 지금 크기를 알린다");
    assert_eq!(
        (ev["params"]["cols"].clone(), ev["params"]["rows"].clone()),
        (json!(100), json!(30))
    );
    b.request(
        "session.input",
        json!({ "sessionId": sid, "dataBase64": B64.encode("x") }),
    )
    .await
    .unwrap();
    assert_eq!(h.fake().size(), (121, 41));
    let ev = a
        .next_event_named("session.size", Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(
        (ev["params"]["cols"].clone(), ev["params"]["rows"].clone()),
        (json!(121), json!(41))
    );
    a.request(
        "session.focus",
        json!({ "sessionId": sid, "cols": 90, "rows": 20 }),
    )
    .await
    .unwrap();
    assert_eq!(h.fake().size(), (90, 20));
    for (c, r) in [(95, 25), (96, 26)] {
        a.request(
            "session.resize",
            json!({ "sessionId": sid, "cols": c, "rows": r }),
        )
        .await
        .unwrap();
    }
    assert_eq!(h.fake().size(), (96, 26), "마지막 크기 요청");
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    assert_eq!(h.fake().size(), (121, 41), "주인이 떠나면 남은 화면 크기");
    assert_eq!(h.fake().written(), b"x");
}

/// core 안에서 크기 없이 띄운 세션(서브 같은 것: 기본 크기 120×40). 붙은 화면 없이 돈다.
async fn sub_session(rig: &Rig, ws: &str, open_tab_hosts: Vec<String>) -> String {
    let proj = std::path::PathBuf::from(rig.workspace_json(ws)["workspacePath"].as_str().unwrap());
    rig.core
        .session_lifecycle()
        .create(
            rig.core.clone(),
            NewSession {
                workspace_id: ws.to_owned(),
                kind: SessionKind::Cli,
                harness: Some(ergane_core::harness::Harness::Claude),
                model: None,
                effort: None,
                title: None,
                prompt: None,
                shell: None,
                cwd: proj,
                isolated: false,
                parent_session_id: None,
                agent_name: None,
                agent_role: None,
                launch_args: vec![],
                size: None,
                open_tab_hosts,
            },
        )
        .await
        .unwrap()
        .session_id
}

fn outputs(events: &[Value], sid: &str) -> Vec<u64> {
    events
        .iter()
        .filter(|e| e["method"] == "session.output" && e["params"]["sessionId"] == sid)
        .map(|e| e["params"]["seq"].as_u64().unwrap())
        .collect()
}

// 잡는 결함: 한 화면이 느려 보낼 줄이 넘치면 다른 화면까지 출력을 잃거나, 넘친 화면에 resync를 보내지 않거나, 다시 붙은 뒤
// 스냅숏 `seq`와 이어지는 출력 사이에 빈 곳이나 겹침이 생긴다.
#[tokio::test(flavor = "multi_thread")]
async fn slow_host_overflow_resyncs_only_it() {
    let rig = Rig::start().await;
    let (mut a, _ws) = rig.host(true).await;
    let (mut b, _) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    open(&mut b, &sid, 100, 30).await;
    let h = rig.pty.last();
    const N: u64 = 100;
    // B가 받은 마지막 `seq`. 보내는 쪽이 B보다 이만큼 이상 앞서가지 않게 해(시간이 아니라 B의 진행으로 속도를 맞춘다),
    // CPU가 바쁜 기계에서 B의 읽기가 늦어져 B까지 넘치는 일이 없게 한다. 앞서가는 양(32개 × 약 87KB)은 넘침 한도(4MiB)보다 작다.
    const AHEAD: u64 = 32;
    let received = Arc::new(AtomicU64::new(0));
    let sid_b = sid.clone();
    // B는 계속 읽는다.
    let progress = Arc::clone(&received);
    let reader = tokio::spawn(async move {
        let mut got = vec![];
        while got.last() != Some(&N) {
            let ev = b
                .next_event(Duration::from_secs(30))
                .await
                .expect("B 출력이 멈췄다");
            assert_ne!(ev["method"], "session.resync", "B는 넘치지 않았다");
            got.extend(outputs(&[ev], &sid_b));
            if let Some(last) = got.last() {
                progress.store(*last, Ordering::SeqCst);
            }
        }
        got
    });
    // A는 읽지 않는다. 64KiB씩 N개(약 6.4MiB, base64로 더 크다).
    let chunk = vec![b'a'; 64 * 1024];
    for i in 1..=N {
        let started = std::time::Instant::now();
        while i > received.load(Ordering::SeqCst) + AHEAD {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "B가 따라오지 않는다"
            );
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        h.fake().emit(&chunk);
    }
    assert_eq!(
        reader.await.unwrap(),
        (1..=N).collect::<Vec<_>>(),
        "B는 빠짐없이 받는다"
    );

    // A가 이제 읽는다: resync가 오고, 그 뒤 스냅숏 답 전에는 이 세션 출력이 없다.
    let mut before = vec![];
    loop {
        let ev = a
            .next_event(Duration::from_secs(10))
            .await
            .expect("resync가 오지 않았다");
        if ev["method"] == "session.resync" {
            assert_eq!(ev["params"]["sessionId"], sid);
            break;
        }
        before.push(ev);
    }
    let r = open(&mut a, &sid, 100, 30).await;
    let snap = r["snapshot"]["seq"].as_u64().unwrap();
    assert_eq!(snap, N);
    for _ in 0..3 {
        h.fake().emit(b"next");
    }
    let mut after = vec![];
    while after.len() < 3 {
        let ev = a
            .next_event(Duration::from_secs(5))
            .await
            .expect("다시 붙은 뒤 출력");
        after.extend(outputs(&[ev], &sid));
    }
    assert_eq!(after, [N + 1, N + 2, N + 3], "스냅숏 뒤 이어지는 출력");
}

// 잡는 결함: 이미 다른 크기로 도는 세션에 붙을 때 스냅숏은 옛 크기로 그렸는데 답의 cols·rows는 새 크기라 화면이 줄넘김·
// 커서를 잘못 그린다. 또 PTY 크기 바꾸기가 실패해도 화면 상태의 크기만 바뀌어, 같은 크기로 다시 바꾸려 할 때 건너뛴다.
#[tokio::test(flavor = "multi_thread")]
async fn open_reply_carries_snapshot_size_and_failed_resize_is_not_recorded() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let sub = sub_session(&rig, &ws, vec![]).await;
    let h = rig.pty.last();
    assert_eq!(h.size(), (120, 40));
    let r = open(&mut a, &sub, 100, 30).await;
    assert_eq!(
        (r["cols"].clone(), r["rows"].clone()),
        (json!(120), json!(40)),
        "스냅숏을 뜬 크기"
    );
    let ev = a
        .next_event_named("session.size", Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(
        (ev["params"]["cols"].clone(), ev["params"]["rows"].clone()),
        (json!(100), json!(30))
    );
    assert_eq!(h.size(), (100, 30));

    h.fail_resize
        .store(true, std::sync::atomic::Ordering::SeqCst);
    a.request(
        "session.focus",
        json!({ "sessionId": sub, "cols": 90, "rows": 20 }),
    )
    .await
    .unwrap();
    assert_eq!(h.size(), (100, 30));
    h.fail_resize
        .store(false, std::sync::atomic::Ordering::SeqCst);
    a.request(
        "session.focus",
        json!({ "sessionId": sub, "cols": 90, "rows": 20 }),
    )
    .await
    .unwrap();
    assert_eq!(h.size(), (90, 20), "실패한 크기를 바뀐 것으로 치지 않는다");
}

// 잡는 결함: 스냅숏 답을 넣지 못하면(16MiB 초과) 붙인 화면을 되돌리지 않아, 그 화면이 붙은 것으로 남아 세션이 끝나지 않고
// 출력도 그 화면 몫으로 계속 나간다.
#[tokio::test(flavor = "multi_thread")]
async fn failed_snapshot_reply_detaches_the_host() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (mut b, _) = rig.host(true).await;
    let sub = sub_session(&rig, &ws, vec![]).await;
    rig.pty.last().fake().emit(&vec![b'x'; 13 * 1024 * 1024]);
    let e = a
        .request(
            "session.open",
            json!({ "sessionId": sub, "cols": 120, "rows": 40 }),
        )
        .await
        .unwrap_err();
    assert_eq!(common::kind(&e), "failed");
    let p = b
        .request("session.closePlan", json!({ "sessionId": sub }))
        .await
        .unwrap();
    assert_eq!(p["otherViewers"], 0, "답하지 못한 화면은 붙지 않았다");
}

// 잡는 결함: 하니스가 스스로 끝날 때 마지막 출력보다 `session.exit`이 먼저 화면에 닿거나, 끝난 뒤에도 출력이 온다. 스스로 끝났다는
// 표시가 없어 화면이 비정상 종료를 알리지 못한다.
#[tokio::test(flavor = "multi_thread")]
async fn spontaneous_exit_sends_last_output_first() {
    let rig = Rig::start().await;
    let (mut a, _ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let h = rig.pty.last();
    const N: u64 = 600;
    for _ in 0..N {
        h.fake().emit(&[b'y'; 512]);
    }
    h.fake().exit(0);
    let mut last = 0;
    loop {
        let ev = a
            .next_event(Duration::from_secs(5))
            .await
            .expect("exit이 오지 않았다");
        if ev["method"] == "session.exit" {
            assert_eq!(ev["params"]["spontaneous"], true);
            break;
        }
        if let Some(s) = outputs(&[ev], &sid).first() {
            last = *s;
        }
    }
    assert_eq!(last, N, "마지막 출력이 exit보다 먼저 온다");
    if let Some(ev) = a.next_event(Duration::from_millis(300)).await {
        assert!(
            outputs(std::slice::from_ref(&ev), &sid).is_empty(),
            "exit 뒤 출력: {ev}"
        );
    }
}

// 잡는 결함: 출력 구독을 다시 여는 데 거푸 실패하면 출력 흘리기가 멈춰, 세션이 끝날 때까지 어떤 화면에도 출력이 가지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn output_pump_retries_subscription() {
    let rig = Rig::start().await;
    let (mut a, _ws) = rig.host(true).await;
    rig.pty
        .fail_subscribe_next
        .store(2, std::sync::atomic::Ordering::SeqCst);
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let h = rig.pty.last();
    until("구독", || {
        h.fail_subscribe.load(std::sync::atomic::Ordering::SeqCst) == 0
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.fake().emit(b"hello");
    loop {
        let ev = a
            .next_event(Duration::from_secs(3))
            .await
            .expect("출력이 오지 않았다");
        if !outputs(&[ev], &sid).is_empty() {
            break;
        }
    }
}

// 잡는 결함: 다른 기기의 화면이 탭을 닫거나 끊기면 이 기기의 세션이 끝난다. 거꾸로 이 기기가 마지막 탭을 닫아도 다른 기기가
// 보고 있다는 이유로 세션이 남거나, 닫기 확인이 그 화면을 '다른 화면'으로 센다.
#[tokio::test(flavor = "multi_thread")]
async fn remote_viewer_neither_ends_nor_keeps_a_session() {
    let rig = Rig::start().await;
    let (mut main, _) = rig.host(true).await;
    let mut laptop = rig.remote_host("laptop").await;
    let (sid, _) = rig.create(&mut main, "claude", json!({})).await;
    let h = rig.pty.last();
    open(&mut laptop, &sid, 100, 30).await;
    let r = laptop
        .request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    assert_eq!(r["ended"], false);
    open(&mut laptop, &sid, 100, 30).await;
    // 같은 앱이 다시 붙으면 옛 연결은 닫힌다(끊김).
    let mut again = rig.remote_host("laptop").await;
    until("옛 연결이 떠남", || {
        rig.core.hosts().iter().filter(|h| h.remote).count() == 1
    })
    .await;
    open(&mut again, &sid, 100, 30).await;
    assert!(!h.fake().was_terminated());

    let p = main
        .request("session.closePlan", json!({ "sessionId": sid }))
        .await
        .unwrap();
    assert_eq!(p["otherViewers"], 0);
    let r = main
        .request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    assert_eq!(r["ended"], true);
    let ev = again
        .next_event_named("session.exit", Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(ev["params"]["sessionId"], sid);
    assert!(
        ev["params"].get("spontaneous").is_none(),
        "탭을 닫아 끝낸 것은 스스로 끝난 것이 아니다: {ev}"
    );
    // 다시 붙는 화면이 이 기기에서 닫은 세션을 되살리지 않는다.
    let p = json!({ "sessionId": sid, "cols": 80, "rows": 24, "resume": false });
    let r = again.request("session.open", p).await.unwrap();
    assert_eq!(r["running"], false);
    assert_eq!(rig.pty.plans().len(), 1);
}

// 잡는 결함: 다른 기기의 화면이 끝내라고 해도 이 기기의 탭이 보고 있다는 이유로 세션이 남거나, 끝난 화면이 이 기기에 탭으로 남는다.
#[tokio::test(flavor = "multi_thread")]
async fn remote_viewer_can_end_a_session_and_its_tab_here() {
    let rig = Rig::start().await;
    let (mut main, _) = rig.host(true).await;
    let mut laptop = rig.remote_host("laptop").await;
    let (sid, _) = rig.create(&mut main, "claude", json!({})).await;
    let h = rig.pty.last();
    open(&mut laptop, &sid, 100, 30).await;
    laptop
        .request("session.end", json!({ "sessionId": sid }))
        .await
        .unwrap();
    assert!(h.fake().was_terminated());
    let ev = main
        .next_event_named("session.closeTab", Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(ev["params"]["sessionId"], sid);
}

// 잡는 결함: 다른 기기에서 띄운 세션이 이 기기에 탭 없이 돌아 끝낼 곳이 없다. 데스크톱 앱이 없는데도 띄워 바로 끝나거나 떠돈다.
#[tokio::test(flavor = "multi_thread")]
async fn session_started_remotely_opens_a_tab_on_this_desktop() {
    let rig = Rig::start().await;
    let (_vscode, ws) = rig.host(true).await;
    let mut laptop = rig.remote_host("laptop").await;
    let params = json!({ "workspacePath": rig.workspace_json(&ws)["workspacePath"], "kind": "cli", "harness": "claude", "cols": 80, "rows": 24 });
    let e = laptop
        .request("session.create", params.clone())
        .await
        .unwrap_err();
    assert_eq!(common::kind(&e), "failed");
    assert_eq!(rig.pty.plans().len(), 0, "띄우지 않는다");

    let (mut desktop, _) = rig.host_app("desktop", false).await;
    let sid = laptop.request("session.create", params).await.unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let ev = desktop
        .next_event_named("session.openTab", Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(ev["params"]["sessionId"], sid);
    // 데스크톱이 아직 붙기 전에 노트북이 떠나도 돈다. 데스크톱이 닫으면 끝난다.
    drop(laptop);
    open(&mut desktop, &sid, 80, 24).await;
    let r = desktop
        .request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    assert_eq!(r["ended"], true);
}
