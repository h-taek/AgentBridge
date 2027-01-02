//! 하니스별 transcript 리더, 증분 읽기, 턴 마감 공통 규칙, 결정적 턴 id, `TurnEvents` 구현(spec/03 3.5·8.1절).
//!
//! 흐름: 훅 처리(B3-2)가 종료 신호마다 `TurnEvents::turn_ended`를 부른다 → 그 세션의 transcript를 0·150·500·1500ms에
//! 읽는다(턴을 닫는 레코드가 훅보다 늦게 닿는다) → 읽기 한 번(`tick`)은 그 워크스페이스 쓰기 줄 안에서
//! cursor 읽기 → transcript 증분 읽기 → 리더 → 기록된 id로 중복 거르기 → `turns.jsonl` 덧붙이기 → cursor 저장을 한다.
//! 줄을 놓은 뒤 `context.changed` → 압축 트리거 확인 → 회전 확인(같은 줄을 다시 잡는다) → `lastChattedAt` 갱신·하니스
//! 이름 다시 읽기(기다리지 않는 작업)다.
//!
//! - cursor(`.transcriptCursors.json`)는 세션마다 하나다: `{ <sessionId>: { modelSessionId, offset } }`(서버형은 `offset`
//!   대신 `cursor`). 완료로 확정된 마지막 턴의 끝에만 두고, 미완 꼬리는 다음 읽기에서 그 시작부터 다시 읽는다.
//!   `modelSessionId`는 그 위치가 어느 대화의 것인지다. 다른 대화는 처음부터 읽고, 떠난 대화의 위치는 두지 않는다. 숫자만
//!   있는 옛 값은 지금 대화의 위치다(대화 id를 바꾸기 전에 id를 붙여 둔다, `pin_cursor`).
//! - 읽는 대화는 신호가 가리키는 것이다(`TurnTarget::model_session_id`, 파일 하니스는 신호의 기록 경로). 세션 끝과 뜰 때
//!   따라잡기는 마지막 턴 표시(`turn-start.json`·`turn-signal.json`)의 대화를 읽는다(`last_mark`). 예약된 다시 읽기는 그 사이
//!   세션의 턴이 다른 대화에서 시작됐으면 읽지 않는다(`moved_on`).
//! - 중복 방지는 cursor와 결정적 턴 id 두 겹이다. 기록된 id는 읽기마다 줄 안에서 파일로 다시 센다(따라잡기와 살아 있는
//!   읽기가 같은 세션을 겹쳐 읽어도 두 번 쓰지 않는다).
//! - 메인 세션: `workspaces/<id>/{turns.jsonl,.transcriptCursors.json}`. 서브: `sessions/<sid>/` 아래 같은 이름이고
//!   `context.changed`·압축·회전이 없다.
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

use serde_json::{Map, Value, json};

use crate::chat_server::ServerKey;
use crate::contracts::{TurnEvents, TurnSignal, TurnTarget};
use crate::core::Core;
use crate::error::CoreError;
use crate::fsutil::{atomic_write, iso_from};
use crate::harness::Harness;
use crate::protocol::{Event, WorkspaceRef};
use crate::registry::{BoxFuture, Registry};
use crate::types::{SessionKind, SessionMeta, TurnRecord};
use crate::workspace_store::{self, SessionPatch};
use reader::{Carry, ReaderCtx};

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

/// `conversation`의 읽기 위치. 다른 대화의 값이면 없다. 숫자만 있는 옛 값은 지금 대화의 위치다.
fn position<'a>(
    cursors: &'a Map<String, Value>,
    sid: &str,
    conversation: &str,
    key: &str,
) -> Option<&'a Value> {
    match cursors.get(sid)? {
        Value::Object(o) => o
            .get(key)
            .filter(|_| o.get("modelSessionId").and_then(Value::as_str) == Some(conversation)),
        legacy => Some(legacy),
    }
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
    let conversation = &input.ctx.conversation;
    let mut cursors = load_cursors(&place.cursors);
    let cursor = position(&cursors, sid, conversation, "offset")
        .and_then(Value::as_u64)
        .unwrap_or(0);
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
    if next != cursor {
        let value = json!({ "modelSessionId": conversation, "offset": next });
        cursors.insert(sid.clone(), value);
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

/// 숫자만 있는 옛 cursor에 지금 대화의 id를 붙인다. 대화 id를 바꾸기 전에 쓰기 줄 안에서 부른다 — 바꾼 뒤에 남으면 새 대화에
/// 옛 대화의 위치를 댄다.
fn pin_cursor(place: &Place, sid: &str, conversation: &str) -> std::io::Result<()> {
    let mut cursors = load_cursors(&place.cursors);
    let Some(Value::Number(offset)) = cursors.get(sid) else {
        return Ok(());
    };
    let pinned = json!({ "modelSessionId": conversation, "offset": offset });
    cursors.insert(sid.to_owned(), pinned);
    save_cursors(&place.cursors, cursors)
}

/// 세션의 하니스 대화 id를 바꾼다(`/clear`·`/new`, codex·agy의 첫 확정).
pub(crate) async fn set_conversation(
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
        let place = Place::of(&core2, &ws2, &sid, meta.parent_session_id.is_some());
        pin_cursor(&place, &sid, &old)?;
        let patch = SessionPatch {
            model_session_id: Some(Some(new_id)),
            ..Default::default()
        };
        doc.update_session(&sid, &patch, now)
    })
    .await
}

/// 새로 발급한 claude 하니스 세션 id로 띄웠다(이어 열 기록이 없음, `adapter::build_args`). 첫 훅을 기다리지 않고 적어, 그 사이
/// 세션을 지워도 새 기록까지 지운다.
pub async fn adopt_claude_id(
    core: &Core,
    ws: &str,
    sid: &str,
    new_id: &str,
) -> Result<(), CoreError> {
    set_conversation(core, ws, sid, new_id).await
}

// ─── 턴 표시 ───

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn mark_text<'a>(mark: &'a Value, key: &str) -> Option<&'a str> {
    mark.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// 마지막 턴 시작 표시의 대화.
pub(crate) fn turn_conversation(core: &Core, ws: &str, sid: &str) -> Option<String> {
    let start = read_json(&core.paths().turn_start_json(ws, sid))?;
    mark_text(&start, "sessionId").map(str::to_owned)
}

/// 세션의 턴이 이 읽기의 대화와 다른 대화에서 시작됐다. 그때 읽으면 세션의 읽기 위치가 옛 대화로 돌아간다.
fn moved_on(core: &Core, target: &TurnTarget) -> bool {
    turn_conversation(core, &target.workspace_id, &target.session_id)
        .is_some_and(|c| target.model_session_id.as_deref() != Some(&c))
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

/// 마지막 턴 표시가 가리키는 대화.
struct Mark {
    conversation: Option<String>,
    /// 파일 하니스의 기록. 서버형은 없다.
    transcript: Option<PathBuf>,
    /// 그 뒤 새 턴이 시작되지 않은 완료 신호다(agy의 열린 턴을 닫아도 된다).
    complete: bool,
}

/// 턴 시작·종료 표시 가운데 늦은 것. 파일 하니스는 기록 경로가, 서버형은 대화 id가 있는 표시만 본다.
fn last_mark(core: &Core, target: &TurnTarget) -> Option<Mark> {
    let paths = core.paths();
    let (ws, sid) = (&target.workspace_id, &target.session_id);
    let start = read_json(&paths.turn_start_json(ws, sid)).unwrap_or(Value::Null);
    let signal = read_json(&paths.turn_signal_json(ws, sid)).unwrap_or(Value::Null);
    let needed = if target.harness.uses_server() {
        "sessionId"
    } else {
        "transcriptPath"
    };
    let later = started_after(&start, &signal);
    let usable = |m: &Value| mark_text(m, needed).is_some();
    let mark = match (usable(&start), usable(&signal)) {
        (true, signaled) if later || !signaled => &start,
        (_, true) => &signal,
        _ => return None,
    };
    Some(Mark {
        conversation: mark_text(mark, "sessionId").map(str::to_owned),
        transcript: mark_text(mark, "transcriptPath").map(PathBuf::from),
        complete: !later && signal.get("complete").and_then(Value::as_bool) == Some(true),
    })
}

/// 마지막 턴 표시의 대화를 미완 꼬리까지 읽는다. 세션 끝과, 새 대화로 넘어가는 턴 시작(`/clear`·`/new`)에서 부른다.
/// `except`는 지금 넘어가는 새 대화다 — 겹쳐 온 턴 시작이 새 대화를 미리 마감하지 않게 한다. 읽지 못하면 로그만 남는다.
pub(crate) async fn read_last_turn(
    core: &Core,
    target: &TurnTarget,
    except: Option<&str>,
    last_chatted: &LastChattedFn,
) {
    let Some(mark) = last_mark(core, target) else {
        return;
    };
    let mut target = target.clone();
    if mark.conversation.is_some() {
        target.model_session_id = mark.conversation;
    }
    if except.is_some() && target.model_session_id.as_deref() == except {
        return;
    }
    tick(
        core,
        &target,
        mark.transcript.as_deref(),
        &|| false,
        true,
        last_chatted,
    )
    .await;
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
            let Some(transcript) = transcript.filter(|_| !moved_on(core, target)) else {
                return Ok(vec![]);
            };
            let input = TickInput {
                harness: target.harness,
                transcript,
                ctx: ReaderCtx {
                    workspace_id: target.workspace_id.clone(),
                    session_id: target.session_id.clone(),
                    conversation: target
                        .model_session_id
                        .clone()
                        .unwrap_or_else(|| target.session_id.clone()),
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
        entries
            .entry(target.session_id.clone())
            .or_insert_with(|| {
                Arc::new(Entry {
                    generation: AtomicU64::new(0),
                    ended: AtomicBool::new(false),
                })
            })
            .clone()
    }
}

impl Recorder {
    /// 서버를 쓰는 하니스는 읽을 자리가 파일이 아니라 신호의 대화다. 종료 신호가 오면 대개 턴의 끝이 이미 적혀 있어 한 번에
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
            read_last_turn(&core, &target, None, &last_chatted).await;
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

/// 기록 대상: `workspace.json`의 하니스 세션 중 마지막 턴 표시가 있는 것(서버형은 지금 대화만 알아도 된다). 미완 꼬리는
/// 기록하지 않는다(cursor 그대로). agy는 마지막 종료 신호가 완료였고 그 뒤에 턴 시작 표시가 없을 때만 열린 턴을 닫는다.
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

/// 대상, transcript 경로, 열린 턴을 닫아도 되는가, 읽을 서버.
type CatchUp = (TurnTarget, Option<PathBuf>, bool, Option<ServerKey>);

fn catch_up_targets(core: &Core, ws: &str) -> Vec<CatchUp> {
    let Some(doc) = read_json(&core.paths().workspace_json(ws)) else {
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
        let mut target = TurnTarget {
            workspace_id: ws.to_owned(),
            session_id: m.session_id.clone(),
            harness,
            model_session_id: m.model_session_id.clone(),
            parent_session_id: m.parent_session_id.clone(),
            cwd: cwd.clone(),
        };
        let mark = last_mark(core, &target);
        let server = ServerKey::of(&m);
        if let Some(conversation) = mark.as_ref().and_then(|k| k.conversation.clone()) {
            target.model_session_id = Some(conversation);
        }
        if server.is_some() {
            if target.model_session_id.is_none() {
                continue;
            }
        } else if mark.is_none() {
            continue;
        }
        let (path, closed) = mark.map_or((None, false), |k| (k.transcript, k.complete));
        out.push((target, path, closed, server));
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
