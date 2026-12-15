//! 턴 기록 서비스 시험: 신호 → 다시 읽기 일정, 쓰기 자리(메인·서브), 후처리 배선, 세션 끝, 읽기 전용, 따라잡기.
//! 리더·cursor 규칙 자체는 `golden_tests`가 본다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;

use super::*;
use crate::contracts::fake::{FakeCompactionTrigger, FakeSessionNames};

struct Rig {
    _home: tempfile::TempDir,
    core: Core,
    rec: Arc<Recorder>,
    compaction: Arc<FakeCompactionTrigger>,
    names: Arc<FakeSessionNames>,
    chatted: Arc<Mutex<Vec<String>>>,
    transcript: PathBuf,
}

fn recording(chatted: &Arc<Mutex<Vec<String>>>) -> LastChattedFn {
    let c = chatted.clone();
    Arc::new(move |_core, ws, sid, _at| {
        c.lock().unwrap().push(format!("{ws}/{sid}"));
        Box::pin(async { Ok(()) })
    })
}

async fn rig() -> Rig {
    let home = tempfile::Builder::new()
        .prefix("ab")
        .tempdir_in("/tmp")
        .unwrap();
    let chatted = Arc::new(Mutex::new(vec![]));
    let rec = Arc::new(Recorder::new(
        vec![Duration::ZERO, Duration::from_millis(200)],
        recording(&chatted),
    ));
    let compaction = Arc::new(FakeCompactionTrigger::default());
    let names = Arc::new(FakeSessionNames::default());
    let (r2, c2, n2) = (rec.clone(), compaction.clone(), names.clone());
    let core = Core::start_in_process_with(home.path(), false, move |r| {
        r.provide_turn_events(r2);
        r.provide_compaction_trigger(c2);
        r.provide_session_names(n2);
    })
    .await
    .unwrap();
    let transcript = home.path().join("t.jsonl");
    Rig {
        _home: home,
        core,
        rec,
        compaction,
        names,
        chatted,
        transcript,
    }
}

fn target(sid: &str, harness: Harness, parent: Option<&str>) -> TurnTarget {
    TurnTarget {
        workspace_id: "w1".into(),
        session_id: sid.into(),
        harness,
        model_session_id: None,
        parent_session_id: parent.map(str::to_owned),
        cwd: PathBuf::from("/proj"),
    }
}

fn stop(path: &Path, complete: bool) -> TurnSignal {
    TurnSignal {
        event: "Stop".into(),
        transcript_path: Some(path.to_path_buf()),
        complete,
    }
}

fn user(text: &str, uuid: &str) -> String {
    json!({"type":"user","promptSource":"typed","uuid":uuid,"timestamp":"2026-06-07T00:00:00.000Z","message":{"role":"user","content":text}}).to_string() + "\n"
}

fn answer(text: &str, stop: &str) -> String {
    json!({"type":"assistant","timestamp":"2026-06-07T00:00:01.000Z","message":{"role":"assistant","stop_reason":stop,"content":[{"type":"text","text":text}]}}).to_string() + "\n"
}

fn append(path: &Path, s: &str) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    f.write_all(s.as_bytes()).unwrap();
}

fn ids(path: &Path) -> Vec<String> {
    crate::turns::read_all(path)
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect()
}

async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..300 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("기다렸지만 오지 않았다: {what}");
}

// 잡는 결함: 신호 때 한 번만 읽어, 훅보다 늦게 닿은 턴 닫는 레코드를 놓친다(spec/03 8.1절 다시 읽기). 그리고 덧붙인 뒤
// 압축 확인·lastChattedAt·이름 다시 읽기가 빠진다. 정답 대조는 파일 함수만 보아 이 배선을 지나지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn late_record_is_caught_by_retry_and_wired() {
    let r = rig().await;
    let t = target("s1", Harness::Claude, None);
    append(&r.transcript, &user("q1", "u1"));
    r.rec
        .turn_ended(r.core.clone(), t.clone(), stop(&r.transcript, true))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    append(&r.transcript, &answer("a1", "end_turn"));
    let turns = r.core.paths().turns_jsonl("w1");
    until("다시 읽기가 턴을 잡음", || {
        ids(&turns) == ["claude:u1"]
    })
    .await;
    until("후처리", || {
        !r.names.refreshed.lock().unwrap().is_empty()
    })
    .await;
    assert_eq!(*r.compaction.checked.lock().unwrap(), ["w1"]);
    assert_eq!(*r.chatted.lock().unwrap(), ["w1/s1"]);
}

// 잡는 결함: 서브 세션의 턴이 워크스페이스 turns.jsonl에 섞이거나 서브 기록에 압축이 걸린다(spec/03 8.1절).
#[tokio::test(flavor = "multi_thread")]
async fn sub_session_writes_to_its_folder_without_compaction() {
    let r = rig().await;
    let t = target("sub1", Harness::Claude, Some("s1"));
    append(
        &r.transcript,
        &(user("q1", "u1") + &answer("a1", "end_turn")),
    );
    r.rec
        .turn_ended(r.core.clone(), t, stop(&r.transcript, true))
        .await
        .unwrap();
    let sub_turns = r.core.paths().session_turns_jsonl("w1", "sub1");
    until("서브 기록", || ids(&sub_turns) == ["claude:u1"]).await;
    assert!(
        r.core
            .paths()
            .session_transcript_cursors("w1", "sub1")
            .exists()
    );
    until("후처리", || !r.chatted.lock().unwrap().is_empty()).await;
    assert!(!r.core.paths().turns_jsonl("w1").exists());
    assert!(r.compaction.checked.lock().unwrap().is_empty());
}

// 잡는 결함: 세션 끝에 미완 꼬리를 기록하지 않거나, 기록한 뒤 cursor를 꼬리 앞에 두어 압축이 그 턴을 turns.jsonl에서
// 뺀 다음 이어 연 세션의 읽기가 같은 턴을 다시 쓴다(spec/03 8.1절: cursor는 확정된 턴 끝에).
#[tokio::test(flavor = "multi_thread")]
async fn session_end_records_tail_and_moves_cursor() {
    let r = rig().await;
    let t = target("s1", Harness::Claude, None);
    append(
        &r.transcript,
        &(user("q1", "u1") + &answer("부분", "tool_use")),
    );
    r.rec
        .turn_ended(r.core.clone(), t.clone(), stop(&r.transcript, true))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;
    let turns = r.core.paths().turns_jsonl("w1");
    assert!(
        ids(&turns).is_empty(),
        "완료 표시 없는 꼬리는 기록하지 않는다"
    );

    r.rec
        .session_ended(r.core.clone(), t.clone())
        .await
        .unwrap();
    assert_eq!(ids(&turns), ["claude:u1"]);

    // 압축이 그 턴을 가져갔다. 이어 연 세션의 신호가 와도 다시 쓰지 않는다.
    crate::turns::rewrite(&turns, &[]).unwrap();
    append(&r.transcript, &answer("이어짐", "end_turn"));
    r.rec
        .turn_ended(r.core.clone(), t, stop(&r.transcript, true))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(ids(&turns).is_empty());
}

// 잡는 결함: 읽기 전용 core(복구 실패)에서 훅 경로가 turns.jsonl·cursor를 쓴다(배치 1 판정: 쓰지 않고 넘긴다).
#[tokio::test(flavor = "multi_thread")]
async fn readonly_core_writes_nothing() {
    let r = rig().await;
    r.core.set_readonly("시험".into());
    let t = target("s1", Harness::Claude, None);
    append(
        &r.transcript,
        &(user("q1", "u1") + &answer("a1", "tool_use")),
    );
    r.rec
        .turn_ended(r.core.clone(), t.clone(), stop(&r.transcript, true))
        .await
        .unwrap();
    r.rec.session_ended(r.core.clone(), t).await.unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(!r.core.paths().workspace_dir("w1").exists());
}

// 잡는 결함: transcript 경로가 없는 신호에서 경로를 유추해 읽거나, 사유를 돌려주지 않아 훅 상태에 남지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn signal_without_path_is_refused() {
    let r = rig().await;
    let mut s = stop(&r.transcript, true);
    s.transcript_path = None;
    let e = r
        .rec
        .turn_ended(r.core.clone(), target("s1", Harness::Codex, None), s)
        .await
        .unwrap_err();
    assert!(
        e.message.contains("transcript 경로가 없다"),
        "{}",
        e.message
    );
}

// 잡는 결함: core가 다시 뜬 뒤 따라잡기가 끝난 세션의 완료 턴을 놓치거나, 미완 꼬리·셸 세션을 기록하거나, agy에서
// 마지막 종료 신호 뒤 새로 시작된 턴을 닫아 버린다(spec/03 2.3절, 이 작업이 정한 대상 규칙).
#[tokio::test(flavor = "multi_thread")]
async fn catch_up_records_completed_turns() {
    let r = rig().await;
    let p = r.core.paths().clone();
    let home = r.transcript.parent().unwrap().to_path_buf();
    let meta = |sid: &str, model: &str, parent: Option<&str>, kind: &str| json!({"sessionId":sid,"model":model,"modelSessionId":null,"createdAt":"x","closedAt":"y","kind":kind,"parentSessionId":parent});
    std::fs::create_dir_all(p.workspace_dir("w1")).unwrap();
    std::fs::write(
        p.workspace_json("w1"),
        json!({"workspaceId":"w1","workspacePath":"/proj","sessions":[
            meta("c1","claude",None,"cli"), meta("a1","agy",Some("c1"),"cli"),
            meta("a2","agy",None,"cli"), meta("sh","claude",None,"shell")]})
        .to_string(),
    )
    .unwrap();
    let signal = |sid: &str, path: &Path, at: u64| {
        std::fs::create_dir_all(p.session_dir("w1", sid)).unwrap();
        std::fs::write(
            p.turn_signal_json("w1", sid),
            json!({"agent":"x","event":"Stop","sessionId":"n","transcriptPath":path,"complete":true,"at":at}).to_string(),
        )
        .unwrap();
    };
    let c1 = home.join("c1.jsonl");
    append(
        &c1,
        &(user("q1", "u1")
            + &answer("a1", "end_turn")
            + &user("q2", "u2")
            + &answer("미완", "tool_use")),
    );
    signal("c1", &c1, 1);
    let agy = |q: &str| {
        json!({"step_index":0,"type":"USER_INPUT","source":"USER_EXPLICIT","content":q}).to_string()
            + "\n"
            + &json!({"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL","content":"답"})
                .to_string()
            + "\n"
    };
    let a1 = home.join("a1.jsonl");
    append(&a1, &agy("질문"));
    signal("a1", &a1, 1);
    std::fs::write(p.turn_start_json("w1", "a1"), json!({"at":2}).to_string()).unwrap();
    let a2 = home.join("a2.jsonl");
    append(&a2, &agy("질문"));
    signal("a2", &a2, 1);
    let sh = home.join("sh.jsonl");
    append(&sh, &(user("q", "us") + &answer("a", "end_turn")));
    signal("sh", &sh, 1);

    catch_up_with(r.core.clone(), recording(&r.chatted)).await;
    assert_eq!(ids(&p.turns_jsonl("w1")), ["claude:u1", "agy:a2#0"]);
    assert!(
        ids(&p.session_turns_jsonl("w1", "a1")).is_empty(),
        "신호 뒤 시작한 agy 턴은 닫지 않는다"
    );
}
