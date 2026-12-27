//! 하니스별 transcript 리더, 증분 읽기, 턴 마감 공통 규칙, 결정적 턴 id, `TurnEvents` 구현(spec/03 3.5·8.1절).
//!
//! 흐름: 훅 처리(B3-2)가 종료 신호마다 `TurnEvents::turn_ended`를 부른다 → 그 세션의 transcript를 0·150·500·1500ms에
//! 읽는다(턴을 닫는 레코드가 훅보다 늦게 닿는다) → 읽기 한 번(`tick`)은 그 워크스페이스 쓰기 줄 안에서
//! cursor 읽기 → transcript 증분 읽기 → 리더 → 기록된 id로 중복 거르기 → `turns.jsonl` 덧붙이기 → cursor 저장을 한다.
//! 줄을 놓은 뒤 `context.changed` → 압축 트리거 확인 → 회전 확인(같은 줄을 다시 잡는다) → `lastChattedAt` 갱신·하니스
//! 이름 다시 읽기(기다리지 않는 작업)다.
//!
//! - cursor(`.transcriptCursors.json`, `{sessionId: byteOffset}`)는 완료로 확정된 마지막 턴의 끝에만 둔다. 미완 꼬리는
//!   다음 읽기에서 그 시작부터 다시 읽는다. 세션 끝(`session_ended`)에는 미완 꼬리를 기록하고 cursor를 읽은 끝으로 옮긴다.
//!   claude는 값에 그 위치가 어느 기록의 것인지를 함께 적는다(`{ modelSessionId, offset, priorOffsets? }`, 기록 파일 이름의
//!   id). 다른 기록으로 넘어가면 앞 기록의 위치는 `priorOffsets`(`{ <id>: offset }`)에 옮겨 두고, 처음 읽는 기록은 0부터
//!   읽는다 — `/clear` 전환이 읽기 위치를 따로 되돌리지 않아도 새 기록은 처음부터 읽히고, 전환이 중간에 멈춰도 옛 기록의
//!   위치가 남으며, `/resume`으로 앞 기록에 돌아가면 그 기록의 위치부터 잇는다. 숫자만 있는 옛 값은 지금 기록의 위치로 읽는다.
//! - 중복 방지는 cursor와 결정적 턴 id 두 겹이다. 기록된 id는 읽기마다 줄 안에서 파일로 다시 센다(따라잡기와 살아 있는
//!   읽기가 같은 세션을 겹쳐 읽어도 두 번 쓰지 않는다).
//! - 메인 세션: `workspaces/<id>/{turns.jsonl,.transcriptCursors.json}`. 서브: `sessions/<sid>/` 아래 같은 이름이고
//!   `context.changed`·압축·회전이 없다.
//! - claude는 `/clear`로 하니스 세션 id와 기록 파일이 바뀐다(spec/03 10.3절). 전환은 `switch_claude_record`가 쓰기 줄
//!   안에서 한다. 읽기 한 번은 받은 경로가 넘어가기 전 기록이거나 없으면(넘어간 뒤 종료 신호가 한 번도 오지 않음) 지금
//!   하니스 세션 id의 기록을 찾아 읽는다(`current_record`).
//! - 읽기 전용 core(복구 실패)에서는 아무것도 쓰지 않는다. 쓰기 줄 안에서 그 워크스페이스의 `workspace.json`이 없으면
//!   (이어받기로 옮겨짐) 쓰지 않는다.

pub mod increment;
pub mod js;
pub mod reader;
mod served;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::{Map, Value};

use crate::chat_server::ServerKey;
use crate::contracts::{TurnEvents, TurnSignal, TurnTarget};
use crate::core::Core;
use crate::error::CoreError;
use crate::fsutil::{atomic_write, iso_from, now_iso};
use crate::harness::Harness;
use crate::protocol::{Event, WorkspaceRef};
use crate::registry::{BoxFuture, Registry};
use crate::types::{SessionKind, SessionMeta, TurnRecord};
use crate::workspace_store::{self, SessionPatch};
use reader::{Carry, ReaderCtx};
pub use served::switch_served_record;

/// 종료 신호 하나에 대한 다시 읽기 간격(spec/03 8.1절).
pub const SIGNAL_RETRY_DELAYS: [Duration; 4] = [
    Duration::from_millis(0),
    Duration::from_millis(150),
    Duration::from_millis(500),
    Duration::from_millis(1500),
];

/// 턴을 기록한 뒤 세션의 `lastChattedAt`을 바꾸는 자리: `(core, workspace_id, session_id, at)`.
/// `workspace.json`의 주인은 `workspace_store`(B2-1)다. 어떤 쓰기 줄도 쥐지 않은 작업에서 불린다.
pub type LastChattedFn = Arc<
    dyn Fn(Core, String, String, String) -> BoxFuture<'static, Result<(), CoreError>> + Send + Sync,
>;

/// `register`가 거는 `lastChattedAt` 갱신: `workspace_store::update_session`(그 워크스페이스 쓰기 줄을 스스로 잡는다).
pub fn default_last_chatted() -> LastChattedFn {
    Arc::new(|core, ws, sid, at| {
        Box::pin(async move {
            let patch = crate::workspace_store::SessionPatch {
                last_chatted_at: Some(at),
                ..Default::default()
            };
            crate::workspace_store::update_session(&core, &ws, &sid, patch).await
        })
    })
}

// ─── 파일 자리 ───

/// 한 세션의 턴 기록 자리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub turns: PathBuf,
    pub cursors: PathBuf,
    /// 서브 세션(압축·회전·`context.changed` 없음).
    pub sub: bool,
}

impl Place {
    pub fn of(core: &Core, workspace_id: &str, session_id: &str, sub: bool) -> Place {
        let p = core.paths();
        if sub {
            Place {
                turns: p.session_turns_jsonl(workspace_id, session_id),
                cursors: p.session_transcript_cursors(workspace_id, session_id),
                sub,
            }
        } else {
            Place {
                turns: p.turns_jsonl(workspace_id),
                cursors: p.transcript_cursors(workspace_id),
                sub,
            }
        }
    }
}

fn load_cursors(path: &Path) -> Map<String, Value> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

/// cursor 값 하나를 읽는다. `record`(claude 기록 id)의 위치다: 지금 기록이면 `offset`, 앞 기록이면 `priorOffsets`의 값,
/// 처음 보는 기록이면 0.
fn cursor_of(cursors: &Map<String, Value>, sid: &str, record: Option<&str>) -> u64 {
    match cursors.get(sid) {
        Some(Value::Object(o)) if o.get("modelSessionId").and_then(Value::as_str) == record => {
            o.get("offset").and_then(Value::as_u64).unwrap_or(0)
        }
        Some(Value::Object(o)) => record
            .and_then(|r| o.get("priorOffsets")?.get(r)?.as_u64())
            .unwrap_or(0),
        Some(v) => v.as_u64().unwrap_or(0),
        None => 0,
    }
}

/// 저장할 cursor 값. claude는 `record`의 위치를 지금 값으로 두고, 앞 값이 다른 기록의 위치였으면 그것을 `priorOffsets`에
/// 옮긴다.
fn cursor_value(prev: Option<&Value>, record: Option<&str>, offset: u64) -> Value {
    let Some(id) = record else {
        return Value::from(offset);
    };
    let mut prior = Map::new();
    if let Some(Value::Object(o)) = prev {
        if let Some(Value::Object(p)) = o.get("priorOffsets") {
            prior = p.clone();
        }
        if let (Some(cur), Some(off)) = (
            o.get("modelSessionId").and_then(Value::as_str),
            o.get("offset"),
        ) && cur != id
        {
            prior.insert(cur.to_owned(), off.clone());
        }
    }
    prior.remove(id);
    let mut v = serde_json::json!({ "modelSessionId": id, "offset": offset });
    if !prior.is_empty() {
        v["priorOffsets"] = Value::Object(prior);
    }
    v
}

/// claude 기록 파일(`<id>.jsonl`)의 id.
fn claude_record_id(harness: Harness, transcript: &Path) -> Option<&str> {
    (harness == Harness::Claude)
        .then(|| transcript.file_stem().and_then(|s| s.to_str()))
        .flatten()
}

// ─── 읽기 한 번 ───

/// 읽기 한 번의 입력.
#[derive(Debug, Clone)]
pub struct TickInput<'a> {
    pub harness: Harness,
    pub transcript: &'a Path,
    pub ctx: ReaderCtx,
    /// 세션 끝: 미완 꼬리까지 기록하고 cursor를 읽은 끝으로 옮긴다.
    pub finalize: bool,
}

/// 읽기 한 번(파일만, 쓰기 줄은 부른 쪽이 쥔다). 새로 덧붙인 턴을 돌려준다.
pub fn tick_files(place: &Place, input: &TickInput) -> std::io::Result<Vec<TurnRecord>> {
    let sid = &input.ctx.session_id;
    let record = claude_record_id(input.harness, input.transcript);
    let mut cursors = load_cursors(&place.cursors);
    let cursor = cursor_of(&cursors, sid, record);
    let inc = increment::read_jsonl_increment(input.transcript, cursor)?;
    if inc.restarted {
        tracing::warn!(
            "transcript가 cursor보다 작아 처음부터 다시 읽음 ({}, session={sid}, cursor={cursor}, 읽은 끝={}, {})",
            input.harness.as_str(),
            inc.offset,
            input.transcript.display()
        );
    }
    if inc.records.is_empty() {
        return Ok(vec![]);
    }
    let r = reader::consume(input.harness, &inc.records, Carry::default(), &input.ctx);
    let mut turns = r.turns;
    if input.finalize
        && let Some(t) = reader::finalize_carry(&r.carry, input.harness, &input.ctx)
    {
        turns.push(t);
    }

    let mut appended = vec![];
    if !turns.is_empty() {
        crate::turns::repair_tail(&place.turns)?;
        let mut seen = crate::turns::read_ids(&place.turns)?;
        appended = turns
            .into_iter()
            .filter(|t| seen.insert(t.id.clone()))
            .collect();
        crate::turns::append(&place.turns, &appended)?;
    }

    let next = if input.finalize || r.consumed >= inc.records.len() {
        inc.offset
    } else {
        inc.offsets[r.consumed]
    };
    // 다른 기록의 위치나 옛 숫자 값이 남아 있으면 지금 기록의 위치로 고쳐 쓴다.
    let prev = cursors.get(sid.as_str()).cloned();
    let stale = prev
        .as_ref()
        .is_some_and(|v| *v != cursor_value(Some(v), record, cursor));
    if next != cursor || stale {
        cursors.insert(sid.clone(), cursor_value(prev.as_ref(), record, next));
        if let Err(e) = save_cursors(&place.cursors, cursors) {
            tracing::warn!("cursor 저장 실패 {}: {e}", place.cursors.display());
        }
    }
    Ok(appended)
}

fn save_cursors(path: &Path, cursors: Map<String, Value>) -> std::io::Result<()> {
    let body = serde_json::to_vec(&Value::Object(cursors)).expect("cursors serialize");
    atomic_write(path, &body)
}

/// 숫자만 있는 옛 cursor 값을 `record`(지금 claude 기록) 위치로 적는다. 기록을 바꾸기 전에 쓰기 줄 안에서 부른다 — 숫자는
/// '지금 기록의 위치'로 읽히므로, 바꾼 뒤에 남으면 새 기록에 옛 기록의 위치를 대고, 돌아올 옛 기록의 위치는 잃는다.
fn pin_legacy_cursor(place: &Place, sid: &str, record: &str) -> std::io::Result<()> {
    let mut cursors = load_cursors(&place.cursors);
    let Some(Value::Number(n)) = cursors.get(sid) else {
        return Ok(());
    };
    let pinned = cursor_value(None, Some(record), n.as_u64().unwrap_or(0));
    cursors.insert(sid.to_owned(), pinned);
    save_cursors(&place.cursors, cursors)
}

/// 읽을 기록. 쓰기 줄 안에서 부른다. claude가 아니면 받은 경로다(없으면 읽지 않는다).
///
/// claude는 받은 경로의 파일 이름이 넘어가기 전 하니스 세션 id(`priorModelSessionIds`)이거나 받은 경로가 없고 넘어간 적이
/// 있으면(넘어간 뒤 종료 신호 없이 세션이 끝남, 뜰 때 따라잡기에 `turn-signal.json`이 없음), 지금 id의 기록이다: 받은 경로와
/// 같은 폴더의 `<지금 id>.jsonl`, 없으면 claude 프로젝트 폴더 전체에서 찾는다(새 기록이 다른 프로젝트 폴더에 생길 수 있다).
/// 전환 전에 예약된 다시 읽기나 따라잡기가 읽은 옛 종료 신호가 새 기록의 읽기 위치를 옛 파일로 덮지 않게 한다.
fn current_record(core: &Core, target: &TurnTarget, given: Option<&Path>) -> Option<PathBuf> {
    if target.harness != Harness::Claude {
        return given.map(Path::to_path_buf);
    }
    let Ok(meta) =
        workspace_store::get_session(core.paths(), &target.workspace_id, &target.session_id)
    else {
        return given.map(Path::to_path_buf);
    };
    let prior = meta.prior_model_session_ids.unwrap_or_default();
    let stale = |p: &Path| {
        p.file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|stem| prior.iter().any(|id| id == stem))
    };
    match given {
        Some(g) if !stale(g) => return Some(g.to_path_buf()),
        None if prior.is_empty() => return None,
        _ => {}
    }
    let now = meta.model_session_id.unwrap_or(meta.session_id);
    given
        .map(|g| g.with_file_name(format!("{now}.jsonl")))
        .filter(|p| p.is_file())
        .or_else(|| crate::harness_name::find_claude_transcript(core.home(), &now))
}

/// 종료·시작 신호의 하니스 세션 id를 세션의 지금 id와 견준 결과(`switch_claude_record`·`switch_opencode_record`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeRecord {
    /// 지금 기록의 신호다.
    Current,
    /// 새 기록으로 넘어갔다.
    Switched,
    /// 넘어가기 전 기록(`priorModelSessionIds`에 있다)의 턴 시작이 아닌 신호다. 늦게 처리된 신호로 보고 전환하지 않으며 그
    /// 신호를 쓰지 않는다.
    Stale,
}

/// claude 기록 전환(`/clear`·`/resume`, spec/03 10.3절). 그 워크스페이스 쓰기 줄 안에서 세션의 지금 하니스 세션 id(null이면
/// 세션 id)와 `new_id`를 견준다. 같으면 `Current`다. `priorModelSessionIds`에 있으면 턴 시작(`turn_start`, `/resume`으로 앞
/// 기록에 돌아감)일 때만 넘어가고 그 밖의 신호(A→B 뒤 늦게 처리된 A의 종료 신호 따위)는 `Stale`이다. 넘어갈 때는 옛 기록의
/// 남은 꼬리를 읽어 턴을 마감 → `new_id`를 `priorModelSessionIds`에서 빼고 옛 id를 끝에 더하고 `modelSessionId`를
/// `new_id`로 바꾼다(`Switched`). 판정도 줄 안에서 하므로 같은 전환 신호가 겹쳐 와도 한 번만 넘어간다.
///
/// 읽기 위치는 따로 되돌리지 않는다: cursor는 어느 기록의 위치인지 함께 적혀 있어 새 기록은 처음(0)부터 읽힌다. 기록을
/// 바꾸기 전에 멈춰도 옛 기록의 위치가 그대로라, 다음 신호가 전환을 다시 할 때 옛 꼬리를 다시 읽지 않는다.
///
/// 옛 기록은 새 기록(`new_transcript`)과 같은 폴더의 `<옛 id>.jsonl`, 없으면 claude 프로젝트 폴더 전체에서 찾는다.
///
/// `mark`(턴 시작·종료 표시 파일과 내용)는 `Stale`이 아니면 같은 줄 안에서 쓴다. 판정과 쓰기 사이에 다른 신호가 기록을
/// 바꾸면 늦은 옛 신호가 새 기록의 표시를 덮기 때문이다. 표시를 쓰지 못한 것은 `mark_error`로 돌려준다(전환은 그대로다).
pub async fn switch_claude_record(
    core: &Core,
    target: &TurnTarget,
    new_id: &str,
    new_transcript: Option<&Path>,
    turn_start: bool,
    mark: Option<(&Path, &[u8])>,
) -> Result<SwitchResult, CoreError> {
    let write_mark = || {
        mark.and_then(|(path, body)| atomic_write(path, body).err())
            .map(CoreError::from)
    };
    if core.readonly_reason().is_some() {
        return Ok(SwitchResult::of(ClaudeRecord::Current, write_mark()));
    }
    let sub = target.parent_session_id.is_some();
    let place = Place::of(core, &target.workspace_id, &target.session_id, sub);
    let detail = core.settings().turns_assistant_detail;
    let paths = core.paths();
    let (ws, sid) = (&target.workspace_id, &target.session_id);
    let (state, appended) = core
        .queues()
        .workspace(ws)
        .run(|| async {
            if !paths.workspace_json(ws).exists() {
                return Ok((
                    SwitchResult::of(ClaudeRecord::Current, write_mark()),
                    vec![],
                ));
            }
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
            let old = meta.model_session_id.clone().unwrap_or_else(|| sid.clone());
            let mut prior = meta.prior_model_session_ids.unwrap_or_default();
            if old == new_id {
                return Ok((
                    SwitchResult::of(ClaudeRecord::Current, write_mark()),
                    vec![],
                ));
            }
            if !turn_start && prior.iter().any(|id| id == new_id) {
                return Ok((SwitchResult::of(ClaudeRecord::Stale, None), vec![]));
            }
            // 숫자만 있는 옛 cursor는 떠나는 기록의 위치다. 기록을 바꾸기 전에 그 id를 붙인다(못 붙이면 넘어가지 않는다).
            pin_legacy_cursor(&place, sid, &old)?;
            let old_path = new_transcript
                .map(|p| p.with_file_name(format!("{old}.jsonl")))
                .filter(|p| p.is_file())
                .or_else(|| crate::harness_name::find_claude_transcript(core.home(), &old));
            let appended = match &old_path {
                Some(old_path) => tick_files(
                    &place,
                    &TickInput {
                        harness: Harness::Claude,
                        transcript: old_path,
                        ctx: ReaderCtx {
                            workspace_id: ws.clone(),
                            session_id: sid.clone(),
                            detail,
                            turn_closed: false,
                        },
                        finalize: true,
                    },
                )?,
                None => {
                    tracing::warn!(
                        session = sid,
                        "넘어가기 전 claude 기록({old})을 찾지 못해 꼬리를 읽지 않는다"
                    );
                    vec![]
                }
            };
            prior.retain(|id| id != new_id);
            prior.push(old);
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
    Ok(state)
}

/// `switch_claude_record`의 결과.
#[derive(Debug)]
pub struct SwitchResult {
    pub state: ClaudeRecord,
    /// 넘겨받은 턴 시작·종료 표시를 쓰지 못했다.
    pub mark_error: Option<CoreError>,
}

impl SwitchResult {
    fn of(state: ClaudeRecord, mark_error: Option<CoreError>) -> SwitchResult {
        SwitchResult { state, mark_error }
    }
}

/// 새로 발급한 claude 하니스 세션 id로 띄웠다(이어 열 기록이 없음, `adapter::build_args`): 그 워크스페이스 쓰기 줄에서
/// 지금 id(null이면 세션 id)를 `priorModelSessionIds` 끝에 더하고 `modelSessionId`를 `new_id`로 바꾼다. 지금 id의 기록이
/// 없으니 읽을 꼬리가 없다. 첫 훅보다 먼저 적어, 그 사이 세션을 지워도 새 기록까지 지운다.
pub async fn adopt_claude_id(
    core: &Core,
    ws: &str,
    sid: &str,
    new_id: &str,
) -> Result<(), CoreError> {
    let (sid, new_id) = (sid.to_owned(), new_id.to_owned());
    let core2 = core.clone();
    let ws2 = ws.to_owned();
    workspace_store::mutate(core, ws, move |doc, now| {
        let meta = doc
            .sessions()
            .into_iter()
            .find(|m| m.session_id == sid)
            .ok_or_else(|| {
                CoreError::not_found(format!("세션이 없다: {sid}"))
                    .with_text("session.not-found", [])
            })?;
        let old = meta.model_session_id.unwrap_or_else(|| sid.clone());
        if old == new_id {
            return Ok(());
        }
        // 숫자만 있는 옛 cursor는 떠나는 기록의 위치다(`switch_claude_record`와 같다).
        let place = Place::of(&core2, &ws2, &sid, meta.parent_session_id.is_some());
        pin_legacy_cursor(&place, &sid, &old)?;
        let mut prior = meta.prior_model_session_ids.unwrap_or_default();
        prior.retain(|id| *id != new_id);
        prior.push(old);
        let patch = SessionPatch {
            model_session_id: Some(Some(new_id)),
            prior_model_session_ids: Some(prior),
            ..Default::default()
        };
        doc.update_session(&sid, &patch, now)
    })
    .await
}

/// 쓰기 줄 안에서 읽기 한 번, 덧붙인 것이 있으면 줄을 놓은 뒤 후처리.
/// `turn_closed`는 쓰기 줄을 잡은 뒤에 판정한다(그 사이 다음 턴이 시작됐으면 앞 신호의 완료로 닫지 않는다).
async fn tick(
    core: &Core,
    target: &TurnTarget,
    transcript: Option<&Path>,
    turn_closed: &(dyn Fn() -> bool + Sync),
    finalize: bool,
    last_chatted: &LastChattedFn,
) {
    if core.readonly_reason().is_some() {
        return;
    }
    if target.harness.uses_server() {
        served::tick(core, target, false, finalize, last_chatted).await;
        return;
    }
    let sub = target.parent_session_id.is_some();
    let place = Place::of(core, &target.workspace_id, &target.session_id, sub);
    let detail = core.settings().turns_assistant_detail;
    let ws_json = core.paths().workspace_json(&target.workspace_id);
    let r = core
        .queues()
        .workspace(&target.workspace_id)
        .run(|| async {
            // 이어받기가 이 워크스페이스를 새 id로 옮겼으면 옛 자리를 다시 만들지 않는다. cursor도 함께 옮겨져 새 id로 오는
            // 다음 신호의 읽기가 남은 턴을 잇는다.
            if !ws_json.exists() {
                tracing::warn!(
                    "워크스페이스 {}의 workspace.json이 없어 턴을 쓰지 않는다 (session={})",
                    target.workspace_id,
                    target.session_id
                );
                return Ok(vec![]);
            }
            let Some(transcript) = current_record(core, target, transcript) else {
                return Ok(vec![]);
            };
            let input = TickInput {
                harness: target.harness,
                transcript: &transcript,
                ctx: ReaderCtx {
                    workspace_id: target.workspace_id.clone(),
                    session_id: target.session_id.clone(),
                    detail,
                    turn_closed: turn_closed(),
                },
                finalize,
            };
            tick_files(&place, &input)
        })
        .await;
    match r {
        Ok(Ok(appended)) if !appended.is_empty() => {
            after_append(core, target, &place, last_chatted).await;
        }
        Ok(Ok(_)) => {}
        Ok(Err(e)) => tracing::warn!(
            "턴 기록 실패 ({}, session={}): {e}",
            target.harness.as_str(),
            target.session_id
        ),
        Err(e) => tracing::warn!("턴 기록 줄을 잡지 못했다: {e}"),
    }
}

/// 턴을 덧붙인 뒤(spec/03 8.1절): `context.changed` → 압축 트리거 → 회전 → `lastChattedAt`·하니스 이름.
async fn after_append(
    core: &Core,
    target: &TurnTarget,
    place: &Place,
    last_chatted: &LastChattedFn,
) {
    let ws = target.workspace_id.clone();
    if !place.sub {
        core.emit_to_workspace_hosts(
            &ws,
            Event::ContextChanged(WorkspaceRef {
                workspace_id: ws.clone(),
            }),
        );
        core.compaction_trigger().check(core.clone(), ws.clone());
        let turns = place.turns.clone();
        let archive = core.paths().archive_dir(&ws);
        let paths = core.paths().clone();
        let rotated = core
            .queues()
            .workspace(&ws)
            .run(|| async {
                // 요약이 진행 중이면 회전하지 않는다(요약이 읽은 턴과 파일이 어긋난다). 다음 턴 덧붙임 때 다시 본다.
                if crate::compaction::in_progress(&paths, &ws) {
                    return Ok(None);
                }
                crate::turns::rotate_if_needed(&turns, &archive, SystemTime::now())
            })
            .await;
        match rotated {
            Ok(Ok(Some(to))) => tracing::info!("turns.jsonl 회전 → {}", to.display()),
            Ok(Ok(None)) => {}
            Ok(Err(e)) => tracing::warn!("turns.jsonl 회전 실패: {e}"),
            Err(e) => tracing::warn!("회전 줄을 잡지 못했다: {e}"),
        }
    }
    // 세션 줄을 쥔 채 불렸을 수 있어(세션 끝) 기다리지 않는 작업으로 띄운다. 쥔 줄을 물려받지 않는다.
    let (core, sid, f) = (
        core.clone(),
        target.session_id.clone(),
        last_chatted.clone(),
    );
    tokio::spawn(async move {
        let at = iso_from(SystemTime::now());
        match f(core.clone(), ws.clone(), sid.clone(), at).await {
            // 목록 화면이 활동 시각을 다시 읽게 한다.
            Ok(()) => core.session_meta_changed(&ws),
            Err(e) => tracing::warn!("lastChattedAt 갱신 실패 ({sid}): {e}"),
        }
        core.session_names().refresh(core.clone(), ws, sid).await;
    });
}

// ─── TurnEvents ───

/// 세션 하나의 신호 상태.
struct Entry {
    target: Mutex<TurnTarget>,
    /// 마지막 종료 신호의 transcript 경로(claude는 `/clear`로 바뀐다). 세션 끝의 읽기가 쓴다. 넘어가기 전 기록을 가리키거나
    /// 비었으면 읽기가 지금 기록을 찾는다(`current_record`).
    transcript: Mutex<Option<PathBuf>>,
    /// 턴 세대. 턴 시작 표시마다 그 워크스페이스 쓰기 줄 안에서 1씩 는다. 종료 신호는 받은 때의 세대를 쥐고, 읽기는 줄 안에서
    /// 세대가 그대로일 때만 그 신호의 '완료'로 턴을 닫는다(agy: 앞 턴의 늦은 다시 읽기가 다음 턴을 닫지 않게).
    generation: AtomicU64,
    /// 세션이 끝났다. 남은 예약 읽기를 하지 않는다.
    ended: AtomicBool,
}

/// 턴 기록(`TurnEvents` 구현).
pub struct Recorder {
    entries: Mutex<HashMap<String, Arc<Entry>>>,
    delays: Vec<Duration>,
    last_chatted: LastChattedFn,
}

impl Recorder {
    pub fn new(delays: Vec<Duration>, last_chatted: LastChattedFn) -> Recorder {
        Recorder {
            entries: Mutex::new(HashMap::new()),
            delays,
            last_chatted,
        }
    }

    fn entry(&self, target: &TurnTarget) -> Arc<Entry> {
        let mut entries = self.entries.lock().expect("entries");
        let e = entries
            .entry(target.session_id.clone())
            .or_insert_with(|| {
                Arc::new(Entry {
                    target: Mutex::new(target.clone()),
                    transcript: Mutex::new(None),
                    generation: AtomicU64::new(0),
                    ended: AtomicBool::new(false),
                })
            })
            .clone();
        *e.target.lock().expect("target") = target.clone();
        e
    }
}

impl Recorder {
    /// 서버를 쓰는 하니스는 읽을 자리가 파일이 아니라 지금 대화다. 종료 신호가 오면 대개 턴의 끝이 이미 적혀 있어 한 번에
    /// 끝난다.
    fn served_ended(
        &self,
        core: Core,
        target: TurnTarget,
    ) -> BoxFuture<'static, Result<(), CoreError>> {
        let entry = self.entry(&target);
        let weak = core.downgrade();
        let delays = self.delays.clone();
        let last_chatted = self.last_chatted.clone();
        tokio::spawn(async move {
            let start = tokio::time::Instant::now();
            for d in delays {
                tokio::time::sleep_until(start + d).await;
                if entry.ended.load(Ordering::SeqCst) {
                    return;
                }
                let Some(core) = weak.upgrade() else { return };
                let target = entry.target.lock().expect("target").clone();
                if served::tick(&core, &target, true, false, &last_chatted).await {
                    return;
                }
            }
        });
        Box::pin(async { Ok(()) })
    }
}

impl TurnEvents for Recorder {
    fn turn_started(
        &self,
        core: Core,
        target: TurnTarget,
    ) -> BoxFuture<'static, Result<(), CoreError>> {
        // 시작 표시(`turn-start.json`)는 훅 처리가 쓴다. 여기서는 턴 세대만 올린다.
        if core.readonly_reason().is_some() {
            return Box::pin(async { Ok(()) });
        }
        let entry = self.entry(&target);
        Box::pin(async move {
            core.queues()
                .workspace(&target.workspace_id)
                .run(|| async {
                    entry.generation.fetch_add(1, Ordering::SeqCst);
                })
                .await
        })
    }

    fn turn_ended(
        &self,
        core: Core,
        target: TurnTarget,
        signal: TurnSignal,
    ) -> BoxFuture<'static, Result<(), CoreError>> {
        if core.readonly_reason().is_some() {
            return Box::pin(async { Ok(()) });
        }
        if target.harness.uses_server() {
            return self.served_ended(core, target);
        }
        let Some(path) = signal
            .transcript_path
            .clone()
            .filter(|p| !p.as_os_str().is_empty())
        else {
            // 읽을 자리를 유추하지 않는다. 부른 쪽(훅 처리)이 이 사유를 훅 상태에 남긴다.
            let msg = format!("{} 신호에 transcript 경로가 없다", signal.event);
            return Box::pin(async move { Err(CoreError::invalid(msg)) });
        };
        let entry = self.entry(&target);
        *entry.transcript.lock().expect("transcript") = Some(path.clone());
        let transcript = path;
        // 신호가 닫는 턴의 세대. 훅 처리가 받은 순간의 세대를 실어 오면 그것을 쓴다(처리가 다음 턴 시작보다 늦어도
        // 앞 턴의 신호로 다음 턴을 닫지 않는다).
        let signal_gen = signal
            .start_generation
            .unwrap_or_else(|| entry.generation.load(Ordering::SeqCst));
        let complete = signal.complete;

        let weak = core.downgrade();
        let delays = self.delays.clone();
        let last_chatted = self.last_chatted.clone();
        tokio::spawn(async move {
            let start = tokio::time::Instant::now();
            let closed = || complete && entry.generation.load(Ordering::SeqCst) == signal_gen;
            for d in delays {
                tokio::time::sleep_until(start + d).await;
                if entry.ended.load(Ordering::SeqCst) {
                    return;
                }
                let Some(core) = weak.upgrade() else { return };
                let target = entry.target.lock().expect("target").clone();
                tick(
                    &core,
                    &target,
                    Some(&transcript),
                    &closed,
                    false,
                    &last_chatted,
                )
                .await;
            }
        });
        Box::pin(async { Ok(()) })
    }

    fn current_generation(&self, session_id: &str) -> Option<u64> {
        self.entries
            .lock()
            .expect("entries")
            .get(session_id)
            .map(|e| e.generation.load(Ordering::SeqCst))
    }

    fn session_ended(
        &self,
        core: Core,
        target: TurnTarget,
    ) -> BoxFuture<'static, Result<(), CoreError>> {
        let entry = self
            .entries
            .lock()
            .expect("entries")
            .remove(&target.session_id);
        let last_chatted = self.last_chatted.clone();
        Box::pin(async move {
            let Some(entry) = entry else { return Ok(()) };
            entry.ended.store(true, Ordering::SeqCst);
            // 종료 신호가 한 번도 오지 않은 세션은 읽을 자리를 모른다. 단 claude가 넘어간 뒤면 지금 id의 기록을 찾는다.
            let transcript = entry.transcript.lock().expect("transcript").clone();
            tick(
                &core,
                &target,
                transcript.as_deref(),
                &|| false,
                true,
                &last_chatted,
            )
            .await;
            Ok(())
        })
    }
}

// ─── 따라잡기 ───

/// 소켓을 연 뒤 비동기로 돈다: `sessions::recover`가 닫은 세션들의 transcript를 한 번 읽어 완료된 턴을 따라잡는다
/// (spec/03 2.3절).
pub async fn catch_up(core: Core) {
    catch_up_with(core, default_last_chatted()).await
}

/// 기록 대상: `workspace.json`의 하니스 세션 중 `turn-signal.json`에 transcript 경로가 있는 것과 `/clear`로 넘어간 claude
/// 세션(신호가 없어도 지금 id의 기록을 찾는다) 전부. 미완 꼬리는 기록하지 않는다(cursor 그대로). agy는 마지막 종료 신호가 완료였고 그 뒤에 턴 시작 표시가 없을 때만 열린 턴을 닫는다.
pub async fn catch_up_with(core: Core, last_chatted: LastChattedFn) {
    if core.readonly_reason().is_some() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(core.paths().workspaces_dir()) else {
        return;
    };
    let mut ws_ids: Vec<String> = rd
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    ws_ids.sort();
    let mut down: Vec<ServerKey> = vec![];
    for ws in ws_ids {
        for (target, path, closed, server) in catch_up_targets(&core, &ws) {
            if let Some(key) = server {
                if down.contains(&key) {
                    continue;
                }
                if key.connected(&core).await.is_none() {
                    down.push(key);
                    continue;
                }
            }
            tick(
                &core,
                &target,
                path.as_deref(),
                &|| closed,
                false,
                &last_chatted,
            )
            .await;
        }
    }
}

/// 꺼져 있던 하니스 서버를 켠 뒤, 그동안 읽지 못한 턴을 따라잡는다(spec/03 8.1절).
pub async fn catch_up_server(core: Core, harness: Harness) {
    let Ok(rd) = std::fs::read_dir(core.paths().workspaces_dir()) else {
        return;
    };
    for ws in rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
    {
        for (target, ..) in catch_up_targets(&core, &ws) {
            if target.harness == harness {
                served::tick(&core, &target, false, false, &default_last_chatted()).await;
            }
        }
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// 턴 시작 표시가 마지막 종료 신호보다 늦은가(`at`이 둘 다 수거나 둘 다 ISO 문자열일 때만 견준다).
fn started_after(start: &Value, signal: &Value) -> bool {
    match (start.get("at"), signal.get("at")) {
        (Some(Value::Number(a)), Some(Value::Number(b))) => {
            a.as_f64().zip(b.as_f64()).is_some_and(|(a, b)| a > b)
        }
        (Some(Value::String(a)), Some(Value::String(b))) => a > b,
        _ => false,
    }
}

/// 대상, transcript 경로, 열린 턴을 닫아도 되는가, 읽을 서버.
type CatchUp = (TurnTarget, Option<PathBuf>, bool, Option<ServerKey>);

fn catch_up_targets(core: &Core, ws: &str) -> Vec<CatchUp> {
    let paths = core.paths();
    let Some(doc) = read_json(&paths.workspace_json(ws)) else {
        return vec![];
    };
    let cwd = doc
        .get("workspacePath")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .unwrap_or_default();
    let metas = doc
        .get("sessions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| serde_json::from_value::<SessionMeta>(v).ok());
    let mut out = vec![];
    for m in metas {
        if m.kind == Some(SessionKind::Shell) {
            continue;
        }
        let Some(harness) = m.model else {
            continue;
        };
        let signal = read_json(&paths.turn_signal_json(ws, &m.session_id)).unwrap_or(Value::Null);
        let path = signal
            .get("transcriptPath")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let cleared = harness == Harness::Claude
            && m.prior_model_session_ids
                .as_ref()
                .is_some_and(|p| !p.is_empty());
        // 서버를 쓰는 하니스는 읽을 자리가 지금 대화다.
        let server = ServerKey::of(&m).filter(|_| m.model_session_id.is_some());
        if path.is_none() && !cleared && server.is_none() {
            continue;
        }
        let complete = signal.get("complete").and_then(Value::as_bool) == Some(true);
        let began_later = read_json(&paths.turn_start_json(ws, &m.session_id))
            .is_some_and(|s| started_after(&s, &signal));
        out.push((
            TurnTarget {
                workspace_id: ws.to_owned(),
                session_id: m.session_id.clone(),
                harness,
                model_session_id: m.model_session_id.clone(),
                parent_session_id: m.parent_session_id.clone(),
                cwd: cwd.clone(),
            },
            path,
            complete && !began_later,
            server,
        ));
    }
    out
}

pub fn register(r: &mut Registry) {
    r.provide_turn_events(Arc::new(Recorder::new(
        SIGNAL_RETRY_DELAYS.to_vec(),
        default_last_chatted(),
    )));
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod tests;
