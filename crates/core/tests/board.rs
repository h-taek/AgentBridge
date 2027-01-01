//! 캐릭터 보드: 카드 선정·순서·숨김과 `board.open`의 열 화면(spec/02 2.7절, spec/03 7.3절).

mod common;
mod fake_harness;

use std::time::{Duration, SystemTime};

use ergane_core::contracts::NewSession;
use ergane_core::fsutil::iso_from;
use ergane_core::types::SessionKind;
use fake_harness::{Rig, until};
use serde_json::{Value, json};

fn ago(h: u64) -> String {
    iso_from(SystemTime::now() - Duration::from_secs(h * 3600))
}

fn sess(id: &str, hours_ago: u64, parent: Option<&str>, hidden: bool) -> Value {
    let mut s = json!({
        "sessionId": id, "model": "claude", "modelSessionId": null,
        "createdAt": ago(hours_ago + 1), "closedAt": ago(hours_ago), "kind": "cli",
        "lastChattedAt": ago(hours_ago),
    });
    if let Some(p) = parent {
        s["parentSessionId"] = json!(p);
    }
    if hidden {
        s["boardHiddenAt"] = json!(ago(0));
    }
    s
}

fn uuid(n: u32) -> String {
    format!("{n:08}-0000-4000-8000-000000000000")
}

/// 저장소에 닫힌 워크스페이스 하나를 쓴다.
fn write_ws(rig: &Rig, id: &str, sessions: Vec<Value>) {
    let doc = json!({
        "workspaceId": id, "title": id, "createdAt": ago(500), "updatedAt": ago(0),
        "workspacePath": format!("/gone/{id}"), "sessions": sessions,
    });
    let p = rig.core.paths().workspace_json(id);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
}

fn cards(g: &Value) -> Vec<(String, bool, bool)> {
    g["cards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["sessionId"].as_str().unwrap().to_owned(),
                c["running"].as_bool().unwrap(),
                c["hidden"].as_bool().unwrap(),
            )
        })
        .collect()
}

// 잡는 결함: 열린 워크스페이스가 닫힌 것 뒤에 오거나 닫힌 워크스페이스가 최근 대화 순이 아니다. 닫힌 서브·기간 밖 세션·셸이
// 카드가 되거나, 카드 없는 워크스페이스의 마지막 카드(2주)가 빠진다. 서브가 부모 바로 뒤가 아니다. 숨김이 선정 전에 적용되거나
// 기간이 지나 빠진 세션의 숨김이 풀리지 않는다. 세션이 바뀌어도 `board.changed`가 오지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn board_selects_orders_and_hides_cards() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut a, "claude", json!({})).await;
    assert!(
        a.next_event_named("board.changed", Duration::from_secs(2))
            .await
            .is_some()
    );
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
                title: None,
                prompt: None,
                shell: None,
                cwd: proj,
                isolated: false,
                parent_session_id: Some(main.clone()),
                agent_name: None,
                agent_role: None,
                launch_args: vec![],
                size: None,
                open_tab_hosts: vec![],
            },
        )
        .await
        .unwrap()
        .session_id;
    a.request(
        "session.create",
        json!({ "workspacePath": rig.proj_str(), "kind": "shell", "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();

    let (m1, m2, s1, m3, old_hidden) = (uuid(1), uuid(2), uuid(3), uuid(4), uuid(5));
    write_ws(
        &rig,
        "two-0001",
        vec![
            sess(&m1, 1, None, false),
            sess(&m2, 72, None, false),
            sess(&s1, 0, Some(&m1), false),
            sess(&m3, 2, None, true),
            sess(&old_hidden, 72, None, true),
        ],
    );
    write_ws(&rig, "three-0001", vec![sess(&uuid(6), 120, None, false)]);
    write_ws(&rig, "four-0001", vec![sess(&uuid(7), 480, None, false)]);
    write_ws(&rig, "five-0001", vec![sess(&uuid(8), 2, None, false)]);

    let b = a.request("board.get", json!({})).await.unwrap();
    let groups = b["groups"].as_array().unwrap();
    let ids: Vec<&str> = groups
        .iter()
        .map(|g| g["workspaceId"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [ws.as_str(), "two-0001", "five-0001", "three-0001"]);
    assert_eq!(
        groups
            .iter()
            .map(|g| g["open"].as_bool().unwrap())
            .collect::<Vec<_>>(),
        [true, false, false, false]
    );
    assert_eq!(
        cards(&groups[0]),
        [(main.clone(), true, false), (sub, true, false)],
        "셸은 카드가 아니다"
    );
    assert_eq!(groups[0]["cards"][1]["harness"], "codex");
    assert_eq!(
        cards(&groups[1]),
        [(m1, false, false), (m3.clone(), false, true)]
    );
    assert_eq!(cards(&groups[2]).len(), 1);
    assert_eq!(
        cards(&groups[3]),
        [(uuid(6), false, false)],
        "카드 없는 워크스페이스의 마지막 카드"
    );
    until("판에서 빠진 세션의 숨김을 푼다", || {
        rig.session_json("two-0001", &old_hidden)
            .get("boardHiddenAt")
            .is_none()
    })
    .await;
    assert!(
        rig.session_json("two-0001", &m3)["boardHiddenAt"].is_string(),
        "판에 있는 숨김은 그대로"
    );

    a.request(
        "board.setHidden",
        json!({ "sessionIds": [main], "hidden": true }),
    )
    .await
    .unwrap();
    let b = a.request("board.get", json!({})).await.unwrap();
    assert_eq!(b["groups"][0]["cards"][0]["hidden"], true);
}

// 잡는 결함: 닫힌 워크스페이스의 정렬 시각에 셸 세션이나 정리된 서브의 시각이 섞여, 대화가 더 오래된 워크스페이스가
// 앞에 온다(spec/02 2.7절: 최근 대화 순). 경우: 하니스 대화는 A가 더 오래됐지만 A에만 최근 셸 세션·정리된 서브가 있다.
#[tokio::test(flavor = "multi_thread")]
async fn closed_workspace_order_ignores_shell_and_cleaned_sessions() {
    let rig = Rig::start().await;
    let (mut a, _ws) = rig.host(true).await;
    let mut cleaned = sess(&uuid(12), 1, Some(&uuid(11)), false);
    cleaned["cleanedAt"] = json!(ago(1));
    let shell = json!({
        "sessionId": uuid(13), "model": null, "modelSessionId": null, "kind": "shell",
        "createdAt": ago(2), "closedAt": ago(1), "lastChattedAt": ago(1),
    });
    write_ws(
        &rig,
        "old-0001",
        vec![sess(&uuid(11), 100, None, false), cleaned, shell],
    );
    write_ws(&rig, "newer-0001", vec![sess(&uuid(14), 50, None, false)]);

    let b = a.request("board.get", json!({})).await.unwrap();
    let ids: Vec<&str> = b["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["workspaceId"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["newer-0001", "old-0001"]);
}

async fn open_on_board(c: &mut common::Client, sid: &str) -> Value {
    c.request("board.open", json!({ "sessionId": sid }))
        .await
        .unwrap()
}

// 잡는 결함: 보드에서 연 세션을 엉뚱한 화면(다른 폴더 창, 초점이 오래된 창)에 열거나, 데스크톱 요청을 VS Code 창에 보내거나,
// 연 창이 없을 때 폴더를 새 창으로 연 화면에 열지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn board_open_picks_the_window() {
    let rig = Rig::start().await;
    let (mut a, _ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let (mut d, _) = rig.host_app("desktop", false).await;
    let (mut b, _) = rig.host(false).await;
    let (mut c, _) = rig.host(true).await;
    let id = |cl: &common::Client| cl.host_id.clone().unwrap();

    assert_eq!(
        open_on_board(&mut d, &sid).await["revealedIn"],
        id(&d),
        "데스크톱은 자기에게"
    );
    assert_eq!(
        d.next_event_named("session.reveal", Duration::from_secs(2))
            .await
            .unwrap()["params"]["sessionId"],
        sid
    );
    assert_eq!(
        open_on_board(&mut c, &sid).await["revealedIn"],
        id(&c),
        "같은 창"
    );
    assert_eq!(
        open_on_board(&mut b, &sid).await["revealedIn"],
        id(&a),
        "초점 받은 창이 없으면 먼저 붙은 창"
    );
    c.request("host.focus", json!({})).await.unwrap();
    assert_eq!(
        open_on_board(&mut b, &sid).await["revealedIn"],
        id(&c),
        "마지막으로 초점 받은 창"
    );

    // 창 없는 폴더의 세션: 그 폴더를 연 창이 떠난 뒤.
    let other = rig.home.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let (mut x, _) = rig.host(false).await;
    let r = x
        .request("host.workspaces.set", json!({ "workspaces": [other] }))
        .await
        .unwrap();
    let other_ws = r["workspaces"][0]["workspaceId"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = x
        .request("session.create", json!({ "workspacePath": other, "kind": "cli", "harness": "agy", "cols": 80, "rows": 24 }))
        .await
        .unwrap();
    let other_sid = r["sessionId"].as_str().unwrap().to_owned();
    drop(x);
    until("창이 떠남", || {
        rig.core.workspace_hosts(&other_ws).is_empty()
    })
    .await;
    let r = open_on_board(&mut b, &other_sid).await;
    let path = r["needsWindow"].as_str().unwrap().to_owned();
    assert!(r.get("revealedIn").is_none());
    assert_eq!(
        ergane_platform::path::real(&other)
            .unwrap()
            .to_string_lossy(),
        path
    );
    let (mut e, _) = rig.host(false).await;
    e.request("host.workspaces.set", json!({ "workspaces": [path] }))
        .await
        .unwrap();
    let ev = e
        .next_event_named("session.reveal", Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(ev["params"]["sessionId"], other_sid);
}
