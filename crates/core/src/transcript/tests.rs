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
    /// `Core::session_meta_changed`가 알린 워크스페이스(`sessions.changed`와 같은 때 불린다).
    meta_changed: Arc<Mutex<Vec<String>>>,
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
    rig_with(None).await
}

/// `last_chatted`가 없으면 부른 기록만 남기는 콜백을 건다.
async fn rig_with(last_chatted: Option<LastChattedFn>) -> Rig {
    let home = tempfile::Builder::new()
        .prefix("ab")
        .tempdir_in("/tmp")
        .unwrap();
    let chatted = Arc::new(Mutex::new(vec![]));
    let rec = Arc::new(Recorder::new(
        vec![Duration::ZERO, Duration::from_millis(200)],
        last_chatted.unwrap_or_else(|| recording(&chatted)),
    ));
    let compaction = Arc::new(FakeCompactionTrigger::default());
    let names = Arc::new(FakeSessionNames::default());
    let meta_changed = Arc::new(Mutex::new(vec![]));
    let (r2, c2, n2, m2) = (
        rec.clone(),
        compaction.clone(),
        names.clone(),
        meta_changed.clone(),
    );
    let core = Core::start_in_process_with(home.path(), false, move |r| {
        r.provide_turn_events(r2);
        r.provide_compaction_trigger(c2);
        r.provide_session_names(n2);
        r.on_sessions_changed(move |_core, ws| {
            m2.lock().unwrap().push(ws);
            async {}
        });
    })
    .await
    .unwrap();
    // 등록된 워크스페이스 w1(턴 기록은 workspace.json이 있는 워크스페이스에만 쓴다).
    let doc = crate::workspace_store::new_doc("w1", "/proj", "2026-01-02T03:04:05.000Z");
    crate::workspace_store::write_workspace(core.paths(), "w1", &doc).unwrap();
    let transcript = home.path().join("t.jsonl");
    Rig {
        _home: home,
        core,
        rec,
        compaction,
        names,
        chatted,
        meta_changed,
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
        start_generation: None,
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

/// 세션 `sid`의 종료 신호가 예약한 다시 읽기가 모두 돌고 끝날 때까지 기다린다(예약 작업이 쥔 세션 항목을 놓을 때까지).
/// 예약이 없었으면 바로 거짓을 돌려준다. 고정 시간만 기다린 뒤 '쓰지 않았다'를 보면, 부하로 예약 읽기가 늦게 돌 때 잘못
/// 쓴 결함을 놓친다.
async fn scheduled_reads_done(r: &Rig, sid: &str) -> bool {
    let Some(entry) = r.rec.entries.lock().unwrap().get(sid).cloned() else {
        return false;
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    // 남은 참조: 신호 상태 표(`entries`)와 이 함수. 예약 작업이 끝나면 그 몫이 빠진다.
    while Arc::strong_count(&entry) > 2 {
        assert!(
            std::time::Instant::now() < deadline,
            "예약된 다시 읽기가 끝나지 않았다"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    true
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
    // 턴 덧붙이기와 cursor 저장은 같은 쓰기 줄 안에서 차례로 일어나 줄 밖에서는 그 사이가 보인다. 후처리는 줄을 놓은 뒤
    // 돌므로 그것을 기다린 다음 cursor를 본다.
    until("후처리", || !r.chatted.lock().unwrap().is_empty()).await;
    assert!(
        r.core
            .paths()
            .session_transcript_cursors("w1", "sub1")
            .exists()
    );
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
    assert!(scheduled_reads_done(&r, "s1").await);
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
    assert!(scheduled_reads_done(&r, "s1").await);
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
    scheduled_reads_done(&r, "s1").await;
    r.rec.session_ended(r.core.clone(), t).await.unwrap();
    assert!(!r.core.paths().turns_jsonl("w1").exists());
    assert!(!r.core.paths().transcript_cursors("w1").exists());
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

// 잡는 결함(검토 2-2 첫째): `turns.jsonl` 덧붙이기가 중간에 끊겨 마지막 줄이 잘린 채 남으면, 다시 읽기의 새 턴이 그 줄에
// 이어 붙어 깨진 줄이 되고 cursor는 앞으로 가서 그 턴을 영영 잃는다.
#[test]
fn retry_after_torn_append_keeps_turn_and_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("t.jsonl");
    let place = Place {
        turns: dir.path().join("turns.jsonl"),
        cursors: dir.path().join(".transcriptCursors.json"),
        sub: false,
    };
    append(&transcript, &(user("q1", "u1") + &answer("a1", "end_turn")));
    let input = TickInput {
        harness: Harness::Claude,
        transcript: &transcript,
        ctx: ReaderCtx {
            workspace_id: "w1".into(),
            session_id: "s1".into(),
            detail: crate::types::AssistantDetail::Compact,
            turn_closed: true,
        },
        finalize: false,
    };
    tick_files(&place, &input).unwrap();
    let whole = std::fs::read_to_string(&place.turns).unwrap();
    // 둘째 턴을 덧붙이다 끊겼다: 줄의 앞 절반만 남고 cursor는 첫 턴 끝에 머문다.
    append(&transcript, &(user("q2", "u2") + &answer("a2", "end_turn")));
    let torn = &whole[..whole.len() / 2];
    append(&place.turns, torn);
    tick_files(&place, &input).unwrap();
    assert_eq!(ids(&place.turns), ["claude:u1", "claude:u2"]);
    let text = std::fs::read_to_string(&place.turns).unwrap();
    assert!(
        text.lines()
            .all(|l| serde_json::from_str::<serde_json::Value>(l).is_ok()),
        "깨진 줄이 남았다: {text}"
    );
    let size = std::fs::metadata(&transcript).unwrap().len();
    assert_eq!(
        super::load_cursors(&place.cursors)["s1"]["offset"],
        json!(size)
    );
}

// 잡는 결함(검토 2-2 둘째): agy 앞 턴의 종료 신호로 예약된 다시 읽기가, 다음 턴이 시작된 뒤 그 턴의 입력과 일부 답을 만나
// 앞 신호의 '완료'로 다음 턴까지 닫는다. 그리고(배치 2 재검토) 앞 턴의 종료 신호가 다음 턴 시작보다 늦게 처리되면 받은
// 순간의 세대로 판정해 다음 턴을 닫는다.
#[tokio::test(flavor = "multi_thread")]
async fn agy_old_stop_does_not_close_next_turn() {
    let r = rig().await;
    let t = target("s1", Harness::Agy, None);
    let step = |i: u64, typ: &str, source: &str, content: &str| {
        json!({"step_index":i,"type":typ,"source":source,"content":content}).to_string() + "\n"
    };
    append(
        &r.transcript,
        &(step(0, "USER_INPUT", "USER_EXPLICIT", "q1")
            + &step(1, "PLANNER_RESPONSE", "MODEL", "a1")),
    );
    r.rec
        .turn_ended(r.core.clone(), t.clone(), stop(&r.transcript, true))
        .await
        .unwrap();
    let turns = r.core.paths().turns_jsonl("w1");
    until("첫 턴", || ids(&turns) == ["agy:s1#0"]).await;
    // 다음 턴이 시작되고 답이 일부 나왔다. 앞 신호의 200ms 다시 읽기가 이것을 본다.
    r.rec.turn_started(r.core.clone(), t.clone()).await.unwrap();
    append(
        &r.transcript,
        &(step(2, "USER_INPUT", "USER_EXPLICIT", "q2")
            + &step(3, "PLANNER_RESPONSE", "MODEL", "부분")),
    );
    // 앞 턴의 종료 신호가 다음 턴 시작보다 늦게 처리됐다(훅 처리가 받은 순간의 세대 0을 싣는다).
    let late = TurnSignal {
        start_generation: Some(0),
        ..stop(&r.transcript, true)
    };
    r.rec
        .turn_ended(r.core.clone(), t.clone(), late)
        .await
        .unwrap();
    assert!(scheduled_reads_done(&r, "s1").await);
    assert_eq!(ids(&turns), ["agy:s1#0"], "다음 턴을 앞 신호로 닫았다");
    // 그 턴 자신의 종료 신호가 오면 닫는다.
    r.rec
        .turn_ended(r.core.clone(), t, stop(&r.transcript, true))
        .await
        .unwrap();
    until("둘째 턴", || ids(&turns) == ["agy:s1#0", "agy:s1#2"]).await;
}

// 잡는 결함(검토 머지 판정): 턴을 기록해도 세션의 `lastChattedAt`이 `workspace.json`에 써지지 않거나, 갱신을 쓰기 줄 안에서
// 불러 줄 순서 위반으로 실패한다.
#[tokio::test(flavor = "multi_thread")]
async fn last_chatted_at_is_written_to_workspace_json() {
    let r = rig_with(Some(default_last_chatted())).await;
    let sid = "0b6f2d4e-8c1a-4f3b-9d2e-5a7c8e9f1b2c";
    crate::workspace_store::add_session(
        &r.core,
        "w1",
        crate::workspace_store::SessionInit::new(sid, Harness::Claude, SessionKind::Cli),
    )
    .await
    .unwrap();
    append(
        &r.transcript,
        &(user("q1", "u1") + &answer("a1", "end_turn")),
    );
    r.rec
        .turn_ended(
            r.core.clone(),
            target(sid, Harness::Claude, None),
            stop(&r.transcript, true),
        )
        .await
        .unwrap();
    let ws_json = r.core.paths().workspace_json("w1");
    let chatted = || {
        let v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&ws_json).unwrap()).unwrap();
        v["sessions"][0]["lastChattedAt"]
            .as_str()
            .map(str::to_owned)
    };
    until("lastChattedAt", || chatted().is_some()).await;
    // 목록 화면이 다시 읽도록 sessions.changed가 나간다.
    until("sessions.changed", || {
        r.meta_changed.lock().unwrap().iter().any(|w| w == "w1")
    })
    .await;
}

// 잡는 결함(재검토 2-2 첫째): 앞 덧붙이기가 닫는 `}`까지 쓰고 개행 직전에 끊긴 턴을, 중복 거르기는 '있다'고 보고 빼고
// 꼬리 복구는 '잘렸다'고 보고 잘라 내 디스크에서 사라진다.
#[test]
fn newline_only_loss_keeps_complete_turn() {
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("t.jsonl");
    let place = Place {
        turns: dir.path().join("turns.jsonl"),
        cursors: dir.path().join(".transcriptCursors.json"),
        sub: false,
    };
    let input = TickInput {
        harness: Harness::Claude,
        transcript: &transcript,
        ctx: ReaderCtx {
            workspace_id: "w1".into(),
            session_id: "s1".into(),
            detail: crate::types::AssistantDetail::Compact,
            turn_closed: true,
        },
        finalize: false,
    };
    append(&transcript, &(user("q1", "u1") + &answer("a1", "end_turn")));
    tick_files(&place, &input).unwrap();
    // 첫 턴의 줄은 개행만 빠진 채 남고 cursor 저장은 일어나지 않았다.
    let line = std::fs::read_to_string(&place.turns).unwrap();
    std::fs::write(&place.turns, line.trim_end_matches('\n')).unwrap();
    std::fs::remove_file(&place.cursors).unwrap();
    append(&transcript, &(user("q2", "u2") + &answer("a2", "end_turn")));
    tick_files(&place, &input).unwrap();
    assert_eq!(ids(&place.turns), ["claude:u1", "claude:u2"]);
    let text = std::fs::read_to_string(&place.turns).unwrap();
    assert!(text.ends_with('\n') && text.lines().count() == 2, "{text}");
}

// 잡는 결함(재검토 2-1 첫째): 이어받기가 워크스페이스 폴더를 새 id로 옮긴 뒤, 옛 id로 예약된 다시 읽기가 옛 자리를 다시 만들어
// 턴을 그곳에 쓴다(새 화면에서 보이지 않는 기록이 갈라진다).
#[tokio::test(flavor = "multi_thread")]
async fn moved_workspace_is_not_written() {
    let r = rig().await;
    let p = r.core.paths().clone();
    std::fs::rename(p.workspace_dir("w1"), p.workspace_dir("w2")).unwrap();
    append(
        &r.transcript,
        &(user("q1", "u1") + &answer("a1", "end_turn")),
    );
    r.rec
        .turn_ended(
            r.core.clone(),
            target("s1", Harness::Claude, None),
            stop(&r.transcript, true),
        )
        .await
        .unwrap();
    assert!(
        scheduled_reads_done(&r, "s1").await,
        "다시 읽기가 예약되지 않았다"
    );
    assert!(
        !p.workspace_dir("w1").exists(),
        "옮겨 간 옛 자리를 다시 만들었다"
    );
}

// 잡는 결함: 요약(압축)이 진행 중인데 턴 덧붙임 뒤 회전이 turns.jsonl을 보관 파일로 옮겨, 요약이 커밋할 때 읽은 턴과 파일이
// 어긋난다. 진행 표시가 없어지면 다음 턴에서 다시 판정해 회전한다.
#[tokio::test(flavor = "multi_thread")]
async fn rotation_waits_while_compaction_is_in_progress() {
    let r = rig().await;
    let t = target("s1", Harness::Claude, None);
    let turns = r.core.paths().turns_jsonl("w1");
    let filler: String = (0..crate::types::turns_rotate::MAX_RECORDS)
        .map(|i| json!({"id": format!("claude:f{i}")}).to_string() + "\n")
        .collect();
    std::fs::write(&turns, filler).unwrap();
    let journal = r.core.paths().compaction_json("w1");
    std::fs::write(&journal, b"{}").unwrap();
    let archive = r.core.paths().archive_dir("w1");
    let archived = || {
        std::fs::read_dir(&archive).map_or(0, |d| {
            d.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("turns_"))
                .count()
        })
    };

    append(
        &r.transcript,
        &(user("q1", "u1") + &answer("a1", "end_turn")),
    );
    r.rec
        .turn_ended(r.core.clone(), t.clone(), stop(&r.transcript, true))
        .await
        .unwrap();
    until("후처리", || !r.chatted.lock().unwrap().is_empty()).await;
    assert_eq!(archived(), 0, "요약 중에는 회전하지 않는다");

    std::fs::remove_file(&journal).unwrap();
    append(
        &r.transcript,
        &(user("q2", "u2") + &answer("a2", "end_turn")),
    );
    r.rec
        .turn_ended(r.core.clone(), t, stop(&r.transcript, true))
        .await
        .unwrap();
    until("다음 턴에 회전", || archived() == 1).await;
}

// 잡는 결함: `/clear` 전환이 읽기 위치를 0으로 먼저 쓴 뒤 세션 기록(`workspace.json`) 쓰기에서 실패하면, 지금 id는 옛 기록
// 그대로인데 읽기 위치가 0이라 다음 전환 시도가 옛 기록을 처음부터 다시 읽어 이미 보관(압축·회전)된 턴을 다시 쌓는다(중복
// 거르기는 지금 `turns.jsonl`만 본다). 기록 쓰기만 실패시키려고 `workspace.json`에 변경 불가 표시를 건다(macOS).
// 기대값 출처: spec/03 10.3절(옛 기록의 남은 꼬리만 마감하고 새 기록은 처음부터 읽는다), 8.1절 중복 방지.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn failed_clear_switch_does_not_reread_archived_turns() {
    let r = rig().await;
    let sid = "4d5e6f7a-8b9c-4d0e-9f1a-2b3c4d5e6f7a";
    let new = "5e6f7a8b-9c0d-4e1f-8a2b-3c4d5e6f7a8b";
    crate::workspace_store::add_session(
        &r.core,
        "w1",
        crate::workspace_store::SessionInit::new(sid, Harness::Claude, SessionKind::Cli),
    )
    .await
    .unwrap();
    let dir = r._home.path().join(".claude/projects/-proj");
    std::fs::create_dir_all(&dir).unwrap();
    let (old_p, new_p) = (
        dir.join(format!("{sid}.jsonl")),
        dir.join(format!("{new}.jsonl")),
    );
    let t = target(sid, Harness::Claude, None);
    let turns = r.core.paths().turns_jsonl("w1");
    append(&old_p, &(user("q1", "u1") + &answer("a1", "end_turn")));
    r.rec
        .turn_ended(r.core.clone(), t.clone(), stop(&old_p, true))
        .await
        .unwrap();
    until("q1", || ids(&turns) == ["claude:u1"]).await;
    assert!(scheduled_reads_done(&r, sid).await);
    // q1은 보관 파일로 넘어갔다.
    std::fs::write(&turns, "").unwrap();
    append(&new_p, &(user("q2", "u2") + &answer("a2", "end_turn")));

    let ws_json = r.core.paths().workspace_json("w1");
    let chflags = |flag: &str| {
        assert!(
            std::process::Command::new("/usr/bin/chflags")
                .args([flag, ws_json.to_str().unwrap()])
                .status()
                .unwrap()
                .success()
        );
    };
    chflags("uchg");
    let failed = switch_claude_record(&r.core, &t, new, Some(&new_p), true, None).await;
    chflags("nouchg");
    assert!(failed.is_err(), "기록 쓰기가 실패해야 한다: {failed:?}");
    assert_eq!(
        switch_claude_record(&r.core, &t, new, Some(&new_p), true, None)
            .await
            .unwrap()
            .state,
        ClaudeRecord::Switched
    );
    assert!(ids(&turns).is_empty(), "보관된 옛 턴을 다시 쌓았다");
    r.rec
        .turn_ended(r.core.clone(), t, stop(&new_p, true))
        .await
        .unwrap();
    until("새 기록은 처음부터", || {
        ids(&turns) == ["claude:u2"]
    })
    .await;
}
