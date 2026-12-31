//! 대화가 서버에 있는 하니스(opencode · hermes)의 기록 읽기(spec/03 8.1절). 파일이 아니라 서버의 API로 읽는다.
//!
//! 서버는 워크스페이스 쓰기 줄 밖에서 부른다. 줄 안에서는 읽기 시작할 때의 대화 id와 표지가 그대로인지 본 뒤 덧붙이고
//! 표지를 옮긴다. 그 사이 다른 읽기가 옮겼으면 버리고 다시 읽는다.
//!
//! 표지(`.transcriptCursors.json`): `{ modelSessionId, cursor, priorCursors?, dropped? }`. `cursor`는 마지막으로 확정한 턴의
//! 끝 줄이다. `dropped`는 도는 중에 다른 대화로 떠나 기록하지 않기로 한 턴의 id다.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::reader::{self, Carry, ReaderCtx};
use super::{
    ClaudeRecord, LastChattedFn, Place, SwitchResult, after_append, default_last_chatted,
    load_cursors, save_cursors,
};
use crate::chat_server::{ChatServer, ServerKey};
use crate::contracts::TurnTarget;
use crate::core::Core;
use crate::error::{CoreError, ErrorKind};
use crate::fsutil::{atomic_write, now_iso};
use crate::opencode_server::Records;
use crate::types::TurnRecord;
use crate::workspace_store::{self, SessionPatch};

/// 읽는 사이 표지가 바뀌었을 때 다시 읽는 횟수.
const RETRIES: usize = 3;

#[derive(Debug, Clone, Default, PartialEq)]
struct Mark {
    cursor: Option<String>,
    dropped: Vec<String>,
}

fn mark_of(cursors: &Map<String, Value>, sid: &str, id: &str) -> Mark {
    let Some(v) = cursors.get(sid) else {
        return Mark::default();
    };
    let cursor = if v["modelSessionId"] == id {
        &v["cursor"]
    } else {
        &v["priorCursors"][id]
    };
    Mark {
        cursor: cursor.as_str().map(str::to_owned),
        dropped: v["dropped"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect(),
    }
}

/// `id`의 표지를 적는다. 다른 대화의 표지였으면 `priorCursors`로 옮긴다.
fn set_mark(cursors: &mut Map<String, Value>, sid: &str, id: &str, mark: &Mark) {
    let prev = cursors.get(sid).cloned().unwrap_or(Value::Null);
    let mut prior = prev["priorCursors"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if let (Some(old), Some(cursor)) = (prev["modelSessionId"].as_str(), prev["cursor"].as_str()) {
        prior.insert(old.to_owned(), cursor.into());
    }
    prior.remove(id);
    let mut v = json!({ "modelSessionId": id, "cursor": mark.cursor });
    if !prior.is_empty() {
        v["priorCursors"] = Value::Object(prior);
    }
    if !mark.dropped.is_empty() {
        v["dropped"] = json!(mark.dropped);
    }
    cursors.insert(sid.to_owned(), v);
}

/// 지금 대화의 서버와 id. 기록이 없으면 `None`.
fn current(core: &Core, target: &TurnTarget) -> Option<(ServerKey, String)> {
    let meta = workspace_store::get_session(core.paths(), &target.workspace_id, &target.session_id);
    let meta = meta.ok()?;
    Some((ServerKey::of(&meta)?, meta.model_session_id?))
}

fn current_id(core: &Core, target: &TurnTarget) -> Option<String> {
    current(core, target).map(|(_, id)| id)
}

/// 읽은 줄을 턴으로 바꿔 덧붙인다. 쓰기 줄 안에서 부른다.
fn append(
    core: &Core,
    target: &TurnTarget,
    place: &Place,
    rows: &[Value],
    finalize: bool,
    dropped: &[String],
) -> std::io::Result<Vec<TurnRecord>> {
    let ctx = ReaderCtx {
        workspace_id: target.workspace_id.clone(),
        session_id: target.session_id.clone(),
        detail: core.settings().turns_assistant_detail,
        turn_closed: false,
    };
    let read = reader::consume(target.harness, rows, Carry::default(), &ctx);
    let mut turns = read.turns;
    if finalize {
        turns.extend(reader::finalize_carry(&read.carry, target.harness, &ctx));
    }
    if turns.is_empty() {
        return Ok(vec![]);
    }
    crate::turns::repair_tail(&place.turns)?;
    let mut seen = crate::turns::read_ids(&place.turns)?;
    seen.extend(dropped.iter().cloned());
    let fresh: Vec<TurnRecord> = turns
        .into_iter()
        .filter(|t| seen.insert(t.id.clone()))
        .collect();
    crate::turns::append(&place.turns, &fresh)?;
    Ok(fresh)
}

/// 표지 뒤를 읽는다. `rewound`면 표지 뒤가 비었을 때 처음부터 다시 읽는다 — 되돌리기로 표지의 줄이 지워지면 opencode
/// 서버는 오류 없이 빈 목록을 준다. 아직 만들어지지 않은 대화(첫 입력 전)는 빈 기록이다.
async fn read(
    server: &mut ChatServer,
    id: &str,
    cursor: Option<&str>,
    rewound: bool,
) -> Result<Records, CoreError> {
    let gone = |r: Result<Records, CoreError>| match r {
        Err(e) if e.kind == ErrorKind::NotFound => Ok(Records::default()),
        r => r,
    };
    let got = gone(server.records(id, cursor).await)?;
    if rewound
        && matches!(server, ChatServer::Opencode(_))
        && cursor.is_some()
        && got.done.is_empty()
        && got.tail.is_empty()
    {
        return gone(server.records(id, None).await);
    }
    Ok(got)
}

/// 읽기 한 번. 새로 끝난 턴을 읽었고 아직 끝나지 않은 턴이 뒤에 없으면 참.
async fn tick_with(
    core: &Core,
    target: &TurnTarget,
    server: &mut ChatServer,
    rewound: bool,
    finalize: bool,
    last_chatted: &LastChattedFn,
) -> Result<bool, CoreError> {
    let place = Place::of(
        core,
        &target.workspace_id,
        &target.session_id,
        target.parent_session_id.is_some(),
    );
    let sid = &target.session_id;
    for _ in 0..RETRIES {
        let Some(id) = current_id(core, target) else {
            return Ok(false);
        };
        let mark = mark_of(&load_cursors(&place.cursors), sid, &id);
        let got = read(server, &id, mark.cursor.as_deref(), rewound).await?;
        if got.done.is_empty() && (!finalize || got.tail.is_empty()) {
            return Ok(false);
        }
        // 종료 신호보다 기록이 늦으면 방금 끝난 턴이 아직 도는 것으로 보인다. 앞 턴만 읽고 다 읽은 것으로 치지 않는다.
        let caught_up = got.tail.is_empty();
        let written = core
            .queues()
            .workspace(&target.workspace_id)
            .run(|| async {
                let mut cursors = load_cursors(&place.cursors);
                if current_id(core, target).as_deref() != Some(&id)
                    || mark_of(&cursors, sid, &id) != mark
                {
                    return Ok::<_, CoreError>(None);
                }
                let mut rows = got.done;
                if finalize {
                    rows.extend(got.tail);
                }
                let turns = append(core, target, &place, &rows, finalize, &mark.dropped)?;
                if let Some(cursor) = got.cursor {
                    let mark = Mark {
                        cursor: Some(cursor),
                        dropped: mark.dropped.clone(),
                    };
                    set_mark(&mut cursors, sid, &id, &mark);
                    save_cursors(&place.cursors, cursors)?;
                }
                Ok(Some(turns))
            })
            .await??;
        if let Some(turns) = written {
            if !turns.is_empty() {
                after_append(core, target, &place, last_chatted).await;
            }
            return Ok(caught_up);
        }
    }
    Ok(false)
}

/// 떠 있는 서버에서 읽는다. 서버를 켜지 않는다. `tick_with`와 같은 값을 준다.
pub(super) async fn tick(
    core: &Core,
    target: &TurnTarget,
    rewound: bool,
    finalize: bool,
    last_chatted: &LastChattedFn,
) -> bool {
    if core.readonly_reason().is_some() {
        return false;
    }
    let Some((key, _)) = current(core, target) else {
        return false;
    };
    let Some(mut server) = key.connected(core).await else {
        return false;
    };
    match tick_with(core, target, &mut server, rewound, finalize, last_chatted).await {
        Ok(done) => done,
        Err(e) => {
            tracing::warn!(harness = %target.harness, session = target.session_id, "턴 기록 실패: {e}");
            false
        }
    }
}

/// 화면이 다른 대화로 옮겨 갔다(`/new`·`/sessions`·`/resume`, spec/03 10.3절). 판정과 표시 쓰기는 `switch_claude_record`와 같다.
/// 옛 대화는 끝난 턴까지만 기록하고, 아직 도는 턴은 기록하지 않기로 적어 둔다.
pub async fn switch_served_record(
    core: &Core,
    target: &TurnTarget,
    new_id: &str,
    turn_start: bool,
    mark: Option<(&Path, &[u8])>,
) -> Result<SwitchResult, CoreError> {
    let write_mark = || {
        mark.and_then(|(path, body)| atomic_write(path, body).err())
            .map(CoreError::from)
    };
    let (ws, sid) = (&target.workspace_id, &target.session_id);
    let paths = core.paths();
    if core.readonly_reason().is_some() || !paths.workspace_json(ws).exists() {
        return Ok(SwitchResult::of(ClaudeRecord::Current, write_mark()));
    }
    let place = Place::of(core, ws, sid, target.parent_session_id.is_some());
    // 옮겨 갈 것 같으면 옛 대화를 줄 밖에서 미리 읽는다. 판정은 줄 안에서 다시 한다.
    let now = current(core, target);
    let old = now.as_ref().map(|(_, id)| id.clone());
    let before = old
        .as_ref()
        .map(|id| mark_of(&load_cursors(&place.cursors), sid, id));
    let mut got = Records::default();
    if let (Some((key, old)), Some(before)) = (&now, &before)
        && old != new_id
        && let Some(mut server) = key.connected(core).await
    {
        match read(&mut server, old, before.cursor.as_deref(), false).await {
            Ok(r) => got = r,
            Err(e) => tracing::warn!(session = sid, "떠난 대화를 읽지 못했다: {e}"),
        }
    }
    let (result, appended) = core
        .queues()
        .workspace(ws)
        .run(|| async {
            let now = now_iso();
            let mut doc = workspace_store::read_workspace(paths, ws, &now)?;
            let meta = doc
                .sessions()
                .into_iter()
                .find(|m| m.session_id == *sid)
                .ok_or_else(|| {
                    CoreError::not_found(format!("세션이 없다: {sid}"))
                        .with_text("session.not-found", [])
                })?;
            let mut prior = meta.prior_model_session_ids.unwrap_or_default();
            if meta.model_session_id.as_deref() == Some(new_id) {
                return Ok((
                    SwitchResult::of(ClaudeRecord::Current, write_mark()),
                    vec![],
                ));
            }
            if !turn_start && prior.iter().any(|id| id == new_id) {
                return Ok((SwitchResult::of(ClaudeRecord::Stale, None), vec![]));
            }
            let mut cursors = load_cursors(&place.cursors);
            let mut appended = vec![];
            if let Some(leaving) = &meta.model_session_id {
                let mut mark = mark_of(&cursors, sid, leaving);
                // 미리 읽은 뒤 다른 읽기가 표지를 옮겼으면 그 읽기가 끝난 턴을 이미 기록했다.
                if old.as_ref() == Some(leaving) && before.as_ref() == Some(&mark) {
                    appended = append(core, target, &place, &got.done, false, &mark.dropped)?;
                    if got.cursor.is_some() {
                        mark.cursor = got.cursor.clone();
                    }
                }
                mark.dropped.extend(
                    got.tail
                        .iter()
                        .filter(|row| row["type"] == "user")
                        .filter_map(|row| row["id"].as_str())
                        .map(|id| reader::turn_id(target.harness, id)),
                );
                set_mark(&mut cursors, sid, leaving, &mark);
                save_cursors(&place.cursors, cursors)?;
                prior.retain(|id| id != leaving);
                prior.push(leaving.clone());
            }
            prior.retain(|id| id != new_id);
            let patch = SessionPatch {
                model_session_id: Some(Some(new_id.to_owned())),
                prior_model_session_ids: Some(prior),
                ..Default::default()
            };
            doc.update_session(sid, &patch, &now)?;
            workspace_store::write_workspace(paths, ws, &doc)?;
            Ok::<_, CoreError>((
                SwitchResult::of(ClaudeRecord::Switched, write_mark()),
                appended,
            ))
        })
        .await??;
    if !appended.is_empty() {
        after_append(core, target, &place, &default_last_chatted()).await;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use axum::extract::{Path as UrlPath, Query, State};
    use axum::{Json, Router, routing::get};

    use super::*;
    use crate::harness::Harness;
    use crate::types::SessionKind;
    use crate::workspace_store::SessionInit;

    const SID: &str = "11111111-1111-4111-8111-111111111111";

    type Rows = Arc<Mutex<HashMap<String, Vec<Value>>>>;

    /// 다음 읽기 요청을 받은 순간 한 번 하는 일(읽는 사이 끼어든 다른 읽기).
    type Meanwhile = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

    /// 대화별 줄을 내주는 서버. 표지는 실제처럼 줄의 id이고, 그 줄이 지워졌으면 빈 목록을 준다.
    async fn messages(
        State((rows, meanwhile)): State<(Rows, Meanwhile)>,
        UrlPath(id): UrlPath<String>,
        Query(q): Query<HashMap<String, String>>,
    ) -> Json<Value> {
        if let Some(f) = meanwhile.lock().unwrap().take() {
            f();
        }
        let rows = rows.lock().unwrap();
        let all = rows.get(&id).cloned().unwrap_or_default();
        let from = match q.get("cursor") {
            None => Some(0),
            Some(c) => all.iter().position(|r| r["id"] == **c).map(|i| i + 1),
        };
        let limit: usize = q["limit"].parse().unwrap();
        let page: Vec<Value> = from
            .map(|f| all[f..].iter().take(limit).cloned().collect())
            .unwrap_or_default();
        let next = page.last().map(|r| r["id"].clone());
        Json(json!({ "data": page, "cursor": { "next": next } }))
    }

    async fn rig(home: &Path) -> (Core, Rows, Meanwhile, TurnTarget) {
        let (rows, meanwhile) = (Rows::default(), Meanwhile::default());
        let app = Router::new()
            .route(
                "/api/session",
                get(|| async { Json(json!({ "data": [] })) }),
            )
            .route("/api/session/{id}/message", get(messages))
            .with_state((rows.clone(), meanwhile.clone()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let core = Core::start_in_process(home, false).await.unwrap();
        let state = core.home().opencode_state_dir();
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join("service.json"),
            json!({ "url": url, "password": "p", "version": "2.5.1" }).to_string(),
        )
        .unwrap();
        let mut doc = workspace_store::new_doc("w1", "/proj", &now_iso());
        doc.add_session(
            &SessionInit::new(SID, Harness::Opencode, SessionKind::Cli),
            &now_iso(),
        )
        .unwrap();
        let patch = SessionPatch {
            model_session_id: Some(Some("ses_a".into())),
            ..Default::default()
        };
        doc.update_session(SID, &patch, &now_iso()).unwrap();
        workspace_store::write_workspace(core.paths(), "w1", &doc).unwrap();
        let target = TurnTarget {
            workspace_id: "w1".into(),
            session_id: SID.into(),
            harness: Harness::Opencode,
            model_session_id: None,
            parent_session_id: None,
            cwd: PathBuf::from("/proj"),
        };
        (core, rows, meanwhile, target)
    }

    fn turn(n: &str) -> Vec<Value> {
        vec![
            json!({ "id": format!("u{n}"), "type": "user", "text": n }),
            json!({ "id": format!("a{n}"), "type": "assistant", "content": [{ "type": "text", "text": "답" }] }),
            json!({ "id": format!("i{n}"), "type": "idle", "outcome": "succeeded" }),
        ]
    }

    fn ids(core: &Core) -> Vec<String> {
        crate::turns::read_all(&core.paths().turns_jsonl("w1"))
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect()
    }

    // 잡는 결함: 되돌리기로 표지의 줄이 지워진 뒤 새 턴이 끝내 기록되지 않거나, 처음부터 다시 읽어 앞 턴이 겹친다.
    // 기대값 출처: spec/03 8.1절, research/19 10-4(기준 줄이 지워지면 오류 없이 빈 목록).
    #[tokio::test]
    async fn turns_after_an_undo_are_recorded_once() {
        let home = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in("/tmp")
            .unwrap();
        let (core, rows, _, target) = rig(home.path()).await;
        let chatted = default_last_chatted();
        rows.lock()
            .unwrap()
            .insert("ses_a".into(), [turn("1"), turn("2")].concat());
        assert!(tick(&core, &target, true, false, &chatted).await);
        assert_eq!(ids(&core), ["opencode:u1", "opencode:u2"]);

        rows.lock()
            .unwrap()
            .insert("ses_a".into(), [turn("1"), turn("3")].concat());
        assert!(tick(&core, &target, true, false, &chatted).await);
        assert_eq!(ids(&core), ["opencode:u1", "opencode:u2", "opencode:u3"]);
    }

    // 잡는 결함: 종료 신호 때 방금 끝난 턴이 아직 다 적히지 않았는데 앞 턴만 읽고 다시 읽기를 멈춰, 다음 신호까지 그 턴이
    // 빠진다. 기대값 출처: spec/03 8.1절(종료 신호마다 그 턴을 기록한다).
    #[tokio::test]
    async fn a_turn_not_written_yet_is_read_again() {
        let home = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in("/tmp")
            .unwrap();
        let (core, rows, _, target) = rig(home.path()).await;
        let chatted = default_last_chatted();
        let mut chat = [turn("1"), turn("2")].concat();
        let end = chat.pop().unwrap();
        rows.lock().unwrap().insert("ses_a".into(), chat.clone());
        assert!(!tick(&core, &target, true, false, &chatted).await);
        chat.push(end);
        rows.lock().unwrap().insert("ses_a".into(), chat);
        assert!(tick(&core, &target, true, false, &chatted).await);
        assert_eq!(ids(&core), ["opencode:u1", "opencode:u2"]);
    }

    // 잡는 결함: 읽는 사이 다른 읽기가 같은 턴을 기록하고 그 턴이 보관 파일로 넘어갔는데, 옛 결과를 다시 덧붙인다.
    // 기대값 출처: spec/03 8.1절.
    #[tokio::test]
    async fn a_read_overtaken_by_another_is_thrown_away() {
        let home = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in("/tmp")
            .unwrap();
        let (core, rows, meanwhile, target) = rig(home.path()).await;
        rows.lock().unwrap().insert("ses_a".into(), turn("1"));
        let cursors = core.paths().transcript_cursors("w1");
        *meanwhile.lock().unwrap() = Some(Box::new(move || {
            let mark = json!({ SID: { "modelSessionId": "ses_a", "cursor": "i1" } });
            std::fs::write(&cursors, mark.to_string()).unwrap();
        }));
        tick(&core, &target, false, false, &default_last_chatted()).await;
        assert_eq!(ids(&core), Vec::<String>::new());
    }

    // 잡는 결함: 도는 중에 떠난 턴이 기록되거나, 뒤늦은 그 턴의 종료 신호가 세션을 앞 대화로 되돌린다.
    // 기대값 출처: spec/03 10.3절 'opencode 대화 전환'.
    #[tokio::test]
    async fn a_turn_left_running_is_dropped_for_good() {
        let home = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in("/tmp")
            .unwrap();
        let (core, rows, _, target) = rig(home.path()).await;
        let chatted = default_last_chatted();
        let running = turn("2")[..2].to_vec();
        rows.lock()
            .unwrap()
            .insert("ses_a".into(), [turn("1"), running].concat());

        let to = |id: &'static str, start| switch_served_record(&core, &target, id, start, None);
        assert_eq!(
            to("ses_b", true).await.unwrap().state,
            ClaudeRecord::Switched
        );
        assert_eq!(ids(&core), ["opencode:u1"], "떠나기 전에 끝난 턴은 남는다");
        assert_eq!(to("ses_a", false).await.unwrap().state, ClaudeRecord::Stale);
        assert_eq!(current_id(&core, &target).as_deref(), Some("ses_b"));

        // 앞 대화로 돌아가 이어 말한다.
        rows.lock()
            .unwrap()
            .insert("ses_a".into(), [turn("1"), turn("2"), turn("3")].concat());
        assert_eq!(
            to("ses_a", true).await.unwrap().state,
            ClaudeRecord::Switched
        );
        assert!(tick(&core, &target, true, false, &chatted).await);
        assert_eq!(ids(&core), ["opencode:u1", "opencode:u3"]);
    }
}
