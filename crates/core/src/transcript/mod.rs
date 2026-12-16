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
//! - 중복 방지는 cursor와 결정적 턴 id 두 겹이다. 기록된 id는 읽기마다 줄 안에서 파일로 다시 센다(따라잡기와 살아 있는
//!   읽기가 같은 세션을 겹쳐 읽어도 두 번 쓰지 않는다).
//! - 메인 세션: `workspaces/<id>/{turns.jsonl,.transcriptCursors.json}`. 서브: `sessions/<sid>/` 아래 같은 이름이고
//!   `context.changed`·압축·회전이 없다.
//! - claude는 `/clear`로 하니스 세션 id와 기록 파일이 바뀐다(spec/03 10.3절). 전환은 `switch_claude_record`가 쓰기 줄
//!   안에서 한다. 읽기 한 번은 받은 경로가 넘어가기 전 기록이면 지금 하니스 세션 id의 기록을 읽는다(`current_record`).
//! - 읽기 전용 core(복구 실패)에서는 아무것도 쓰지 않는다. 쓰기 줄 안에서 그 워크스페이스의 `workspace.json`이 없으면
//!   (이어받기로 옮겨짐) 쓰지 않는다.

pub mod increment;
pub mod js;
pub mod reader;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::{Map, Value};

use crate::contracts::{TurnEvents, TurnSignal, TurnTarget};
use crate::core::Core;
use crate::error::CoreError;
use crate::fsutil::{atomic_write, iso_from, now_iso};
use crate::harness::Harness;
use crate::paths::Paths;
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
    let mut cursors = load_cursors(&place.cursors);
    let cursor = cursors
        .get(sid.as_str())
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
        cursors.insert(sid.clone(), Value::from(next));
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

/// 읽을 기록. claude에서 받은 경로의 파일 이름이 넘어가기 전 하니스 세션 id(`priorModelSessionIds`)면 같은 폴더의 지금
/// id 기록이다 — 전환 전에 예약된 다시 읽기나 따라잡기가 읽은 옛 종료 신호가 새 기록의 읽기 위치를 옛 파일로 덮지 않게.
/// 쓰기 줄 안에서 부른다.
fn current_record(paths: &Paths, target: &TurnTarget, given: &Path) -> PathBuf {
    if target.harness != Harness::Claude {
        return given.to_path_buf();
    }
    let Ok(meta) = workspace_store::get_session(paths, &target.workspace_id, &target.session_id)
    else {
        return given.to_path_buf();
    };
    let stem = given.file_stem().and_then(|s| s.to_str());
    match (stem, meta.model_session_id) {
        (Some(stem), Some(now))
            if stem != now
                && meta
                    .prior_model_session_ids
                    .is_some_and(|ids| ids.iter().any(|id| id == stem)) =>
        {
            given.with_file_name(format!("{now}.jsonl"))
        }
        _ => given.to_path_buf(),
    }
}

/// claude 기록 전환(`/clear`, spec/03 10.3절). 세션의 지금 하니스 세션 id(null이면 세션 id)가 `new_id`와 다르면, 그
/// 워크스페이스 쓰기 줄 안에서: 옛 기록의 남은 꼬리를 읽어 턴을 마감 → 그 세션의 읽기 위치를 0으로 → 옛 id를
/// `priorModelSessionIds` 끝에 더하고 `modelSessionId`를 `new_id`로. 판정도 줄 안에서 하므로 같은 전환 신호가 겹쳐 와도
/// 한 번만 넘어간다. 읽기 위치를 먼저 되돌리므로, 기록을 바꾸기 전에 멈춰도 다음 신호가 전환을 다시 한다(옛 꼬리는
/// 턴 id로 거른다). 넘어갔으면 참.
///
/// 옛 기록은 새 기록(`new_transcript`)과 같은 폴더의 `<옛 id>.jsonl`, 없으면 claude 프로젝트 폴더 전체에서 찾는다.
pub async fn switch_claude_record(
    core: &Core,
    target: &TurnTarget,
    new_id: &str,
    new_transcript: Option<&Path>,
) -> Result<bool, CoreError> {
    if core.readonly_reason().is_some() {
        return Ok(false);
    }
    let sub = target.parent_session_id.is_some();
    let place = Place::of(core, &target.workspace_id, &target.session_id, sub);
    let detail = core.settings().turns_assistant_detail;
    let paths = core.paths();
    let (ws, sid) = (&target.workspace_id, &target.session_id);
    let (switched, appended) = core
        .queues()
        .workspace(ws)
        .run(|| async {
            if !paths.workspace_json(ws).exists() {
                return Ok((false, vec![]));
            }
            let now = now_iso();
            let mut doc = workspace_store::read_workspace(paths, ws, &now)?;
            let meta = doc
                .sessions()
                .into_iter()
                .find(|m| m.session_id == *sid)
                .ok_or_else(|| CoreError::not_found(format!("세션이 없다: {sid}")))?;
            let old = meta.model_session_id.clone().unwrap_or_else(|| sid.clone());
            if old == new_id {
                return Ok((false, vec![]));
            }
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
            let mut cursors = load_cursors(&place.cursors);
            cursors.insert(sid.clone(), Value::from(0u64));
            save_cursors(&place.cursors, cursors)?;
            let mut prior = meta.prior_model_session_ids.unwrap_or_default();
            prior.push(old);
            let patch = SessionPatch {
                model_session_id: Some(Some(new_id.to_owned())),
                prior_model_session_ids: Some(prior),
                ..Default::default()
            };
            doc.update_session(sid, &patch, &now)?;
            workspace_store::write_workspace(paths, ws, &doc)?;
            Ok::<_, CoreError>((true, appended))
        })
        .await??;
    if !appended.is_empty() {
        after_append(core, target, &place, &default_last_chatted()).await;
    }
    Ok(switched)
}

/// 쓰기 줄 안에서 읽기 한 번, 덧붙인 것이 있으면 줄을 놓은 뒤 후처리.
/// `turn_closed`는 쓰기 줄을 잡은 뒤에 판정한다(그 사이 다음 턴이 시작됐으면 앞 신호의 완료로 닫지 않는다).
async fn tick(
    core: &Core,
    target: &TurnTarget,
    transcript: &Path,
    turn_closed: &(dyn Fn() -> bool + Sync),
    finalize: bool,
    last_chatted: &LastChattedFn,
) {
    if core.readonly_reason().is_some() {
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
            let transcript = current_record(core.paths(), target, transcript);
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
    /// 마지막 종료 신호의 transcript 경로(claude는 `/clear`로 바뀐다). 세션 끝의 읽기가 쓴다.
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
                tick(&core, &target, &transcript, &closed, false, &last_chatted).await;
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
            // 종료 신호가 한 번도 오지 않은 세션은 읽을 자리를 모른다.
            let Some(transcript) = entry.transcript.lock().expect("transcript").clone() else {
                return Ok(());
            };
            tick(&core, &target, &transcript, &|| false, true, &last_chatted).await;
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

/// 기록 대상: `workspace.json`의 하니스 세션 중 `turn-signal.json`에 transcript 경로가 있는 것 전부. 미완 꼬리는 기록하지
/// 않는다(cursor 그대로). agy는 마지막 종료 신호가 완료였고 그 뒤에 턴 시작 표시가 없을 때만 열린 턴을 닫는다.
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
    for ws in ws_ids {
        for (target, path, closed) in catch_up_targets(&core, &ws) {
            tick(&core, &target, &path, &|| closed, false, &last_chatted).await;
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

fn catch_up_targets(core: &Core, ws: &str) -> Vec<(TurnTarget, PathBuf, bool)> {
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
        let Some(signal) = read_json(&paths.turn_signal_json(ws, &m.session_id)) else {
            continue;
        };
        let Some(path) = signal
            .get("transcriptPath")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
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
            PathBuf::from(path),
            complete && !began_later,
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
