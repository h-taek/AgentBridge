//! 여러 화면 붙이기: 떠나기·끝내기, 붙을 화면, 크기 주인, 느린 화면의 resync(spec/03 7.3·7.4절).

mod common;
mod fake_harness;

use std::time::Duration;

use agentbridge_core::contracts::{NewSession, PtyHandle};
use agentbridge_core::types::SessionKind;
use base64::Engine;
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
    assert!(h.fake.was_terminated() && h.fake.was_replay_closed());
    assert!(rig.session_json(&ws, &sid)["closedAt"].is_string());

    let (sid, _) = rig.create(&mut a, "codex", json!({})).await;
    let h = rig.pty.last();
    drop(a);
    until("끊김 = detach", || h.fake.was_terminated()).await;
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
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", json!({}))
        .await;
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
                harness: Some(agentbridge_core::harness::Harness::Codex),
                model: None,
                effort: None,
                title: Some("서브".into()),
                prompt: None,
                shell: None,
                cwd: proj,
                isolated: false,
                parent_session_id: Some(parent),
                agent_name: Some("n".into()),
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
    assert!(h.fake.was_terminated());
}

// 잡는 결함: 크기 주인이 입력·초점을 따라가지 않거나, 주인 아닌 화면의 resize가 PTY를 바꾸거나, 주인이 떠난 뒤 남은 화면
// 크기로 돌아가지 않는다. 겹친 크기 요청 중 마지막 것이 이기지 않는다.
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
    assert_eq!(h.fake.size(), (100, 30), "주인 아닌 화면의 resize");
    b.request(
        "session.input",
        json!({ "sessionId": sid, "dataBase64": B64.encode("x") }),
    )
    .await
    .unwrap();
    assert_eq!(h.fake.size(), (121, 41));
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
    assert_eq!(h.fake.size(), (90, 20));
    for (c, r) in [(95, 25), (96, 26)] {
        a.request(
            "session.resize",
            json!({ "sessionId": sid, "cols": c, "rows": r }),
        )
        .await
        .unwrap();
    }
    assert_eq!(h.fake.size(), (96, 26), "마지막 크기 요청");
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    assert_eq!(h.fake.size(), (121, 41), "주인이 떠나면 남은 화면 크기");
    assert_eq!(h.fake.written(), b"x");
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
    let sid_b = sid.clone();
    // B는 계속 읽는다.
    let reader = tokio::spawn(async move {
        let mut got = vec![];
        while got.last() != Some(&N) {
            let ev = b
                .next_event(Duration::from_secs(10))
                .await
                .expect("B 출력이 멈췄다");
            assert_ne!(ev["method"], "session.resync", "B는 넘치지 않았다");
            got.extend(outputs(&[ev], &sid_b));
        }
        got
    });
    // A는 읽지 않는다. 64KiB씩 N개(약 6.4MiB, base64로 더 크다).
    let chunk = vec![b'a'; 64 * 1024];
    for _ in 0..N {
        h.fake.emit(&chunk);
        tokio::time::sleep(Duration::from_millis(3)).await;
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
        h.fake.emit(b"next");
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
