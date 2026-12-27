//! 훅 이벤트 처리(`hook.event`, spec/03 10.3절): 세션 id 확정, 턴 시작·종료 표시와 턴 기록 호출, 훅 오류 기록.
//!
//! 주인: B3-2. 처리기는 `sessions::register`가 공유 상태와 함께 건다.
//!
//! - 세션은 훅 연결의 `hello.session`(그 세션 환경의 `ERGANE_WS_DIR`·`ERGANE_WS_SESSION`)으로 정한다. 이어받기로
//!   옮겨진 워크스페이스 id로 온 신호는 서버가 `not-found`로 거른다.
//! - 세션 줄을 잡지 않는다. 그래서 훅 처리 중 같은 세션의 `detach`가 와도 막히지 않는다. 턴 기록(`TurnEvents`)은 어떤
//!   줄도 쥐지 않은 채 부른다.
//! - 종료 신호에는 받은 순간의 턴 세대(원본은 턴 기록, `TurnEvents::current_generation`)를 싣는다
//!   (`TurnSignal::start_generation`). 처리가 다음 턴 시작보다 늦어도 앞 턴의 신호로 다음 턴을 닫지 않는다.
//! - claude 기록 전환(`/clear`): 서브에이전트 아닌 신호의 stdin `session_id`가 지금 하니스 세션 id와 다르면
//!   `transcript::switch_claude_record`로 넘어간 뒤 그 신호를 처리한다. 넘어가기 전 id로 온 턴 시작(`UserPromptSubmit`)은
//!   `/resume`으로 그 기록에 돌아간 것으로 받아 넘어가고, 그 밖의 신호(늦게 처리된 종료 신호 따위, `Stale`)는 버린다(지금
//!   id·턴 시작·종료 표시·턴 기록을 건드리지 않는다).
//! - 삭제와의 경계(`hold_for_delete`): 처리 중인 훅을 세션마다 센다. 삭제는 세션을 끝낸 뒤 지울 목록을 확정하기 전에 새 훅을
//!   막고 처리 중인 훅이 다 끝나기를 기다린다. 그래서 이미 받은 훅의 하니스 세션 id(claude `/clear`의 새 id, codex·agy
//!   캡처)가 목록에 들고, 그 뒤 온 훅은 삭제 중인 세션을 고치지 않는다. 훅 처리는 세션 줄을 잡지 않으므로 삭제가 세션 줄을
//!   쥔 채 기다려도 막히지 않는다. 기다림에는 시한(`DELETE_HOOK_WAIT`)이 있다.
//! - claude 훅의 지금 id 비교와 턴 시작·종료 표시 쓰기는 같은 워크스페이스 쓰기 줄 안에서 한다(`switch_claude_record`).
//! - 훅이 알려 준 하니스 세션 id는 `cli_dispatch::valid_session_id` 형식일 때만 받는다(하니스 폴더의 경로 조각으로 쓰인다).
//! - 쓸 수 없는 신호(transcript 경로 없음)와 표시 쓰기 실패는 추측하지 않고 `hook-error.json`과 훅 상태(`Runtime`)에 사유를
//!   남긴다(spec/03 8.1·10.3절).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use serde_json::{Value, json};

use crate::chat_server::{ChatServer, hermes_failure};
use crate::contracts::{TurnSignal, TurnTarget};
use crate::core::{Core, WeakCore};
use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::hermes_gateway::Gateway;
use crate::protocol::{HookEventParams, HookOutput, methods};
use crate::registry::{Registry, SessionIdentity};
use crate::sessions::list::{now_ms, read_at};
use crate::sessions::live::Live;
use crate::sessions::{Hub, send_command_live, session_cwd};
use crate::transcript::ClaudeRecord;
use crate::types::{HookIssueKind, SessionKind};
use crate::workspace_store::{self, SessionPatch};

const START_EVENTS: [&str; 4] = [
    "UserPromptSubmit",
    "PreInvocation",
    "session.execution.started",
    "pre_llm_call",
];
/// 턴을 닫는 이벤트. `Interrupt`(claude·codex 사용자 중단)는 정상 종료로 친다(spec/03 10.3절).
const STOP_EVENTS: [&str; 7] = [
    "Stop",
    "StopFailure",
    "Interrupt",
    "session.execution.succeeded",
    "session.execution.failed",
    "session.execution.interrupted",
    "on_session_end",
];

/// hermes 플러그인이 지시문을 붙이지 못했다고 알리는 이벤트.
const PLUGIN_ERROR: &str = "plugin-error";
/// 실패한 hermes 턴을 찾는 데 쓰는 시한.
const HERMES_WATCH_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

/// 훅 입력의 하니스 세션 id: codex `session_id`, agy `conversationId`·`conversation_id`. Ergane가 id를 발급하는
/// claude, 띄우기 전에 id를 아는 opencode와 hermes는 대상이 아니다.
pub fn stdin_session_id(agent: Harness, payload: &Value) -> Option<String> {
    match agent {
        Harness::Codex => text(payload, "session_id"),
        Harness::Agy => {
            text(payload, "conversationId").or_else(|| text(payload, "conversation_id"))
        }
        Harness::Claude | Harness::Opencode | Harness::Hermes => None,
    }
}

/// 하니스가 준 오류 항목을 고치지 않고 담는다(spec/03 10.3절 '실패 종료'). 온 칸만 싣는다.
fn pick(p: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|k| {
                p.get(*k)
                    .filter(|v| !v.is_null())
                    .map(|v| ((*k).to_owned(), v.clone()))
            })
            .collect(),
    )
}

/// `turn-signal.json` 내용(하니스 차이를 없앤 한 모양, spec/03 10.3절).
/// - claude·codex: `complete = event ≠ StopFailure`. `StopFailure`는 실패 종료다. `Interrupt`(사용자 중단)는 정상 종료다.
/// - opencode: `complete = event ≠ session.execution.failed`. 중단은 정상 종료다.
/// - hermes: `on_session_end`는 중단까지 모두 정상 종료다. 실패한 턴에는 이 이벤트가 없다(`watch_hermes_failures`).
/// - agy: `fullyIdle`이면 완료, 그중 `terminationReason`이 `ERROR`면 실패 종료다. `USER_CANCELED`(사용자 중단)는 정상 종료다.
pub fn turn_signal_json(agent: Harness, event: &str, p: &Value, at: u64) -> Value {
    let s = |k: &str| text(p, k).unwrap_or_default();
    let (complete, failure) = match agent {
        Harness::Agy => {
            let reason = s("terminationReason");
            let idle = p.get("fullyIdle") == Some(&Value::Bool(true));
            let failed = idle && reason == "ERROR";
            (
                (idle && !failed) || reason == "USER_CANCELED",
                failed.then(|| pick(p, &["terminationReason", "error"])),
            )
        }
        Harness::Opencode => {
            let failed = event == "session.execution.failed";
            (!failed, failed.then(|| pick(p, &["error"])))
        }
        Harness::Hermes => (true, None),
        Harness::Claude | Harness::Codex => {
            let failed = event == "StopFailure";
            (
                !failed,
                failed.then(|| pick(p, &["error", "error_details", "last_assistant_message"])),
            )
        }
    };
    let mut v = match agent {
        Harness::Agy => json!({
            "agent": agent,
            "event": event,
            "sessionId": text(p, "conversationId").or_else(|| text(p, "conversation_id")).unwrap_or_default(),
            "transcriptPath": text(p, "transcriptPath").or_else(|| text(p, "transcript_path")).unwrap_or_default(),
            "terminationReason": s("terminationReason"),
            "error": s("error"),
        }),
        Harness::Opencode | Harness::Hermes => json!({
            "agent": agent,
            "event": event,
            "sessionId": s("session_id"),
        }),
        Harness::Claude | Harness::Codex => json!({
            "agent": agent,
            "event": event,
            "sessionId": s("session_id"),
            "transcriptPath": s("transcript_path"),
            "agentId": s("agent_id"),
            "error": s("error"),
        }),
    };
    v["complete"] = json!(complete);
    v["failed"] = json!(failure.is_some());
    if let Some(f) = failure {
        v["failure"] = f;
    }
    v["at"] = json!(at);
    v
}

/// codex 턴 시작 표시에 rollout 감시 재료를 더한다: `turnId`·`transcriptPath`와 그때의 rollout 크기(`transcriptOffset`).
fn codex_turn_start(mut body: Value, p: &Value) -> Value {
    let path = text(p, "transcript_path");
    let offset = path
        .as_deref()
        .and_then(|f| std::fs::metadata(f).ok())
        .map_or(0, |m| m.len());
    body["turnId"] = json!(text(p, "turn_id").unwrap_or_default());
    body["transcriptPath"] = json!(path.unwrap_or_default());
    body["transcriptOffset"] = json!(offset);
    body
}

/// rollout을 `offset`부터 끝의 완성된 줄까지 읽어, `turn_id` 턴의 `task_complete`에 실린 `error`(null이 아닌 것)를 찾는다.
/// 돌려주는 위치는 읽은 마지막 줄바꿈 뒤다(쓰는 중인 꼬리 줄은 다음에 다시 읽는다). 파일이 `offset`보다 짧으면 처음부터 읽는다.
pub(crate) fn scan_codex_rollout(
    path: &Path,
    offset: u64,
    turn_id: &str,
) -> std::io::Result<(u64, Option<Value>)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let offset = if offset > f.metadata()?.len() {
        0
    } else {
        offset
    };
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let Some(end) = buf.iter().rposition(|b| *b == b'\n') else {
        return Ok((offset, None));
    };
    let mut found = None;
    for line in buf[..end].split(|b| *b == b'\n') {
        if !line.windows(13).any(|w| w == b"task_complete") {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let pl = &v["payload"];
        if v["type"] == "event_msg"
            && pl["type"] == "task_complete"
            && pl["turn_id"] == turn_id
            && !pl["error"].is_null()
        {
            found = Some(pl["error"].clone());
        }
    }
    Ok((offset + end as u64 + 1, found))
}

/// 도는 턴의 시작 표시. 마지막 종료 신호보다 늦지 않으면 `None`이다.
fn running_turn(core: &Core, l: &Live) -> Option<Value> {
    let p = core.paths();
    let start: Value =
        serde_json::from_slice(&std::fs::read(p.turn_start_json(&l.ws, &l.sid)).ok()?).ok()?;
    let end_at = read_at(&p.turn_signal_json(&l.ws, &l.sid));
    start["at"]
        .as_u64()
        .is_some_and(|s| end_at.is_none_or(|e| s > e))
        .then_some(start)
}

/// 종료 훅이 오지 않는 실패한 턴: 훅 대신 종료 신호를 쓰고 턴 기록을 돌린다.
async fn end_failed_turn(
    core: &Core,
    l: &Live,
    harness: Harness,
    event: &str,
    transcript: Option<PathBuf>,
    failure: Value,
) {
    let Some(_inflight) = enter(core, &l.sid) else {
        return;
    };
    let p = core.paths();
    let Ok(meta) = workspace_store::get_session(p, &l.ws, &l.sid) else {
        return;
    };
    let generation = core.turn_events().current_generation(&l.sid);
    let error = failure["message"].as_str().or(failure.as_str());
    let body = json!({
        "agent": harness,
        "event": event,
        "sessionId": meta.model_session_id.clone().unwrap_or_default(),
        "transcriptPath": transcript.clone().unwrap_or_default(),
        "agentId": "",
        "error": error.unwrap_or_default(),
        "complete": false,
        "failed": true,
        "failure": failure,
        "at": now_ms(),
    });
    if let Err(e) = write_json(p.turn_signal_json(&l.ws, &l.sid), &body) {
        let msg = format!("턴 종료 신호 쓰기 실패 — {}", e.message);
        fail(core, &l.ws, &l.sid, harness, event, &msg);
        return;
    }
    let target = TurnTarget {
        workspace_id: l.ws.clone(),
        session_id: l.sid.clone(),
        harness,
        model_session_id: meta.model_session_id.clone(),
        parent_session_id: meta.parent_session_id.clone(),
        cwd: l.cwd.clone(),
    };
    let signal = TurnSignal {
        event: event.to_owned(),
        transcript_path: transcript,
        complete: false,
        start_generation: generation,
    };
    let recorded = core
        .turn_events()
        .turn_ended(core.clone(), target, signal)
        .await;
    if let Err(e) = recorded {
        fail(core, &l.ws, &l.sid, harness, event, &e.message);
    }
}

/// codex 실패 종료 감시(spec/03 10.3절). 오류로 끝난 codex 턴에는 Stop 훅이 오지 않으므로, 도는 codex 세션의 rollout에서 그
/// 턴의 `task_complete`에 `error`가 실렸는지 본다. 활동 판정 주기마다 부른다.
pub(crate) async fn watch_codex_failures(core: &Core, lives: &[Arc<Live>]) {
    if core.readonly_reason().is_some() {
        return;
    }
    for l in lives {
        if l.harness != Some(Harness::Codex) || l.is_ended() {
            continue;
        }
        let Some(start) = running_turn(core, l) else {
            continue;
        };
        let (Some(turn_id), Some(path)) = (text(&start, "turnId"), text(&start, "transcriptPath"))
        else {
            continue;
        };
        let from = match &*l.codex_rollout_read.lock().expect("rollout read") {
            Some((t, o)) if *t == turn_id => *o,
            _ => start["transcriptOffset"].as_u64().unwrap_or(0),
        };
        let Ok((next, failure)) = scan_codex_rollout(Path::new(&path), from, &turn_id) else {
            continue;
        };
        *l.codex_rollout_read.lock().expect("rollout read") = Some((turn_id, next));
        if let Some(error) = failure {
            let path = Some(PathBuf::from(path));
            end_failed_turn(core, l, Harness::Codex, "task_complete", path, error).await;
        }
    }
}

/// hermes 실패 종료 감시(spec/03 10.3절). 오류로 끝난 hermes 턴에는 종료 이벤트가 오지 않으므로, 도는 턴이 있는 대화가
/// gateway에서 쉬고 있으면 기록의 마지막 줄을 본다. 도는 턴이 없으면 gateway에 붙지 않는다.
pub(crate) async fn watch_hermes_failures(core: &Core, lives: &[Arc<Live>]) {
    if core.readonly_reason().is_some() {
        return;
    }
    for l in lives {
        let (Some(server), false) = (&l.server, l.is_ended()) else {
            continue;
        };
        if server.harness != Harness::Hermes {
            continue;
        }
        let Some(id) = running_turn(core, l).and_then(|start| text(&start, "sessionId")) else {
            continue;
        };
        let look = async {
            match server.connected(core).await {
                Some(ChatServer::Hermes(mut gateway)) => {
                    failed_hermes_turn(&mut gateway, &id).await
                }
                _ => Ok(None),
            }
        };
        match tokio::time::timeout(HERMES_WATCH_LIMIT, look).await {
            Ok(Ok(Some(error))) => {
                end_failed_turn(core, l, Harness::Hermes, "failed_turn", None, error).await;
            }
            Ok(Ok(None)) => {}
            Ok(Err(e)) => tracing::warn!(session = l.sid, "Hermes 턴 상태를 보지 못했다: {e}"),
            Err(_) => tracing::warn!(session = l.sid, "Hermes 턴 상태 확인이 시한을 넘겼다"),
        }
    }
}

async fn failed_hermes_turn(gateway: &mut Gateway, id: &str) -> Result<Option<Value>, CoreError> {
    let resting = gateway
        .active()
        .await?
        .iter()
        .any(|chat| chat["id"] == id && chat["status"] == "idle");
    if !resting {
        return Ok(None);
    }
    let chat = gateway.export(id).await?;
    let rows = chat["messages"].as_array().map_or(&[][..], Vec::as_slice);
    Ok(hermes_failure(rows))
}

/// 훅 처리 실패: `hook-error.json`과 훅 상태(`Runtime`)에 남긴다.
fn fail(core: &Core, ws: &str, sid: &str, agent: Harness, event: &str, message: &str) {
    tracing::warn!(session = sid, %agent, event, "훅 처리 실패: {message}");
    let body = json!({ "agent": agent, "event": event, "message": message, "at": now_ms() });
    if let Err(e) = atomic_write(
        &core.paths().hook_error_json(ws, sid),
        body.to_string().as_bytes(),
    ) {
        tracing::warn!(session = sid, "hook-error.json을 쓰지 못했다: {e}");
    }
    crate::install::record_hook_issue(core, agent, HookIssueKind::Runtime, message.to_owned());
}

fn write_json(path: PathBuf, v: &Value) -> Result<(), CoreError> {
    atomic_write(&path, v.to_string().as_bytes()).map_err(CoreError::from)
}

// ─── 삭제와의 경계 ───

#[derive(Default)]
struct GateEntry {
    /// 처리 중인 훅 수.
    inflight: usize,
    /// 삭제가 목록을 확정하는 중이다. 새 훅을 받지 않는다.
    deleting: bool,
}

#[derive(Default)]
struct Gate {
    sessions: Mutex<HashMap<String, GateEntry>>,
    changed: tokio::sync::Notify,
}

/// 시험 전용: 훅이 받아들여진 뒤 기록 전환 앞에서 멈춘다. `reached`를 알리고 `release`를 기다린다.
#[doc(hidden)]
#[derive(Default)]
pub struct HookPause {
    pub reached: tokio::sync::Notify,
    pub release: tokio::sync::Notify,
}

struct Slot {
    core: WeakCore,
    gate: Arc<Gate>,
    pause: Option<Arc<HookPause>>,
}

static SLOTS: LazyLock<Mutex<Vec<Slot>>> = LazyLock::new(Mutex::default);

fn with_slot<T>(core: &Core, f: impl FnOnce(&mut Slot) -> T) -> T {
    let mut slots = SLOTS.lock().expect("capture slots");
    slots.retain(|s| s.core.upgrade().is_some());
    let i = match slots
        .iter()
        .position(|s| s.core.upgrade().is_some_and(|c| Arc::ptr_eq(&c.0, &core.0)))
    {
        Some(i) => i,
        None => {
            slots.push(Slot {
                core: core.downgrade(),
                gate: Arc::default(),
                pause: None,
            });
            slots.len() - 1
        }
    };
    f(&mut slots[i])
}

fn gate(core: &Core) -> Arc<Gate> {
    with_slot(core, |s| s.gate.clone())
}

#[doc(hidden)]
pub fn set_pause(core: &Core, pause: Option<Arc<HookPause>>) {
    with_slot(core, |s| s.pause = pause);
}

/// 시험 전용: 삭제가 그 세션의 새 훅을 막고 처리 중인 훅을 기다리는 중인가.
#[doc(hidden)]
pub fn delete_holding(core: &Core, sid: &str) -> bool {
    let g = gate(core);
    let sessions = g.sessions.lock().expect("gate");
    sessions.get(sid).is_some_and(|e| e.deleting)
}

/// 처리 중인 훅 하나. 놓으면 센 수를 줄인다.
struct Inflight {
    gate: Arc<Gate>,
    sid: String,
}

impl Drop for Inflight {
    fn drop(&mut self) {
        let mut sessions = self.gate.sessions.lock().expect("gate");
        if let Some(e) = sessions.get_mut(&self.sid) {
            e.inflight -= 1;
            if e.inflight == 0 && !e.deleting {
                sessions.remove(&self.sid);
            }
        }
        drop(sessions);
        self.gate.changed.notify_waiters();
    }
}

/// 훅 하나를 받아들인다. 그 세션을 지우는 중이면 받지 않는다.
fn enter(core: &Core, sid: &str) -> Option<Inflight> {
    let gate = gate(core);
    let mut sessions = gate.sessions.lock().expect("gate");
    let e = sessions.entry(sid.to_owned()).or_default();
    if e.deleting {
        return None;
    }
    e.inflight += 1;
    drop(sessions);
    Some(Inflight {
        gate,
        sid: sid.to_owned(),
    })
}

/// 삭제가 지울 목록을 확정하는 동안 쥔다. 놓으면 그 세션의 훅을 다시 받는다.
pub(crate) struct DeleteHold {
    gate: Arc<Gate>,
    sid: String,
}

impl Drop for DeleteHold {
    fn drop(&mut self) {
        let mut sessions = self.gate.sessions.lock().expect("gate");
        if let Some(e) = sessions.get_mut(&self.sid) {
            e.deleting = false;
            if e.inflight == 0 {
                sessions.remove(&self.sid);
            }
        }
    }
}

/// 삭제가 처리 중인 훅을 기다리는 시한. 넘으면 지울 목록을 확정하기 전에 삭제를 실패로 끝낸다(아직 아무것도 옮기지 않았다).
pub const DELETE_HOOK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// 그 세션의 새 훅을 막고, 이미 받은 훅의 처리가 다 끝날 때까지 기다린다(spec/03 7.6절 3단계 '그 사이 확정된 하니스 세션
/// id까지 모은다'). 세션 줄 안에서 부른다. 훅 처리는 세션 줄을 잡지 않아 기다림이 막히지 않는다. 막는 순간 해제 가드를
/// 만들어, 기다리다 취소되거나 시한(`DELETE_HOOK_WAIT`)을 넘겨 실패해도 그 세션의 훅을 다시 받는다.
pub(crate) async fn hold_for_delete(core: &Core, sid: &str) -> Result<DeleteHold, CoreError> {
    let gate = gate(core);
    gate.sessions
        .lock()
        .expect("gate")
        .entry(sid.to_owned())
        .or_default()
        .deleting = true;
    let hold = DeleteHold {
        gate: gate.clone(),
        sid: sid.to_owned(),
    };
    let drained = async {
        loop {
            let changed = gate.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let busy = gate
                .sessions
                .lock()
                .expect("gate")
                .get(sid)
                .is_some_and(|e| e.inflight > 0);
            if !busy {
                break;
            }
            changed.await;
        }
    };
    tokio::time::timeout(DELETE_HOOK_WAIT, drained)
        .await
        .map_err(|_| {
            CoreError::failed(format!(
                "처리 중인 훅이 {}초 안에 끝나지 않아 지우지 않았다",
                DELETE_HOOK_WAIT.as_secs()
            ))
        })?;
    Ok(hold)
}

/// 훅 이벤트 하나. 응답은 늘 맥락 없는 기본 응답이다(spec/03 10.3절).
pub(crate) async fn process(
    core: &Core,
    hub: &Arc<Hub>,
    ident: Option<SessionIdentity>,
    p: HookEventParams,
) -> HookOutput {
    let out = HookOutput::empty_for(p.agent, &p.event);
    let (Some(ident), false) = (ident, p.event == "SessionStart") else {
        return out;
    };
    let Some(sid) = ident.session_id else {
        return out;
    };
    let ws = ident.workspace_id;
    if core.readonly_reason().is_some() {
        return out;
    }
    // 지우는 중인 세션의 훅은 받지 않는다(처리 중인 것은 삭제가 기다린다).
    let Some(_inflight) = enter(core, &sid) else {
        return out;
    };
    let agent = p.agent;
    let event = p.event.as_str();
    let is_start = START_EVENTS.contains(&event);
    let is_stop = STOP_EVENTS.contains(&event);
    let payload: Value = serde_json::from_str(&p.stdin).unwrap_or(Value::Null);
    let Ok(meta) = workspace_store::get_session(core.paths(), &ws, &sid) else {
        return out;
    };
    if meta.kind == Some(SessionKind::Shell) {
        return out;
    }
    if event == PLUGIN_ERROR {
        let why = text(&payload, "error").unwrap_or_default();
        fail(core, &ws, &sid, agent, event, &why);
        return out;
    }
    // 종료 신호가 닫는 턴의 세대는 받은 순간(첫 기다림보다 앞에서) 읽는다.
    let generation = is_stop
        .then(|| core.turn_events().current_generation(&sid))
        .flatten();
    let live = hub.get(&sid).filter(|l| l.ws == ws);

    // 세션 id 확정(codex·agy, SessionStart 말고 모든 이벤트).
    let mut model_session_id = meta.model_session_id.clone();
    if matches!(agent, Harness::Codex | Harness::Agy) {
        let id = stdin_session_id(agent, &payload).or_else(|| match agent {
            Harness::Codex => p.env.codex_thread_id.clone(),
            Harness::Agy => p.env.antigravity_conversation_id.clone(),
            Harness::Claude | Harness::Opencode | Harness::Hermes => None,
        });
        let id = id.filter(|id| {
            let ok = crate::cli_dispatch::valid_session_id(id);
            if !ok {
                tracing::warn!(
                    session = sid,
                    "하니스 세션 id 형식이 아니라 받지 않는다: {id:?}"
                );
            }
            ok
        });
        if let Some(id) = id.filter(|id| model_session_id.as_ref() != Some(id)) {
            let patch = SessionPatch {
                model_session_id: Some(Some(id.clone())),
                ..Default::default()
            };
            match workspace_store::update_session(core, &ws, &sid, patch).await {
                Ok(()) => {
                    if let Some(l) = &live {
                        *l.model_session_id.lock().expect("msid") = Some(id.clone());
                    }
                    model_session_id = Some(id);
                    core.session_meta_changed(&ws);
                    // 하니스 세션이 생겼으니 넣지 못한 이름을 넣는다(spec/03 7.1절 4단계). 넣을 이름은 `flush`가 그때의
                    // 기록에서 읽는다(그 사이 들어온 이름 바꾸기를 놓치지 않는다).
                    let (core2, hub2, ws2, sid2) =
                        (core.clone(), hub.clone(), ws.clone(), sid.clone());
                    tokio::spawn(async move {
                        crate::harness_name::flush(&core2, &hub2, &ws2, &sid2).await;
                    });
                }
                Err(e) => fail(
                    core,
                    &ws,
                    &sid,
                    agent,
                    event,
                    &format!("세션 id 캡처 실패 — {}", e.message),
                ),
            }
        }
    }
    let mut target = TurnTarget {
        workspace_id: ws.clone(),
        session_id: sid.clone(),
        harness: agent,
        model_session_id,
        parent_session_id: meta.parent_session_id.clone(),
        cwd: live
            .as_ref()
            .map(|l| l.cwd.clone())
            .unwrap_or_else(|| session_cwd(core, &ws, &meta)),
    };

    if let Some(pause) = with_slot(core, |s| s.pause.clone()) {
        pause.reached.notify_one();
        pause.release.notified().await;
    }

    let paths = core.paths();
    // 턴 시작·종료 표시. 하니스 내장 서브에이전트의 종료는 부모 턴이 아니다(agy는 `agent_id`가 없다).
    let sub_stop = is_stop && agent != Harness::Agy && text(&payload, "agent_id").is_some();
    let mark = if is_start {
        let body = json!({
            "agent": agent,
            "event": event,
            "sessionId": match agent {
                Harness::Claude | Harness::Opencode | Harness::Hermes => {
                    text(&payload, "session_id")
                }
                Harness::Codex | Harness::Agy => stdin_session_id(agent, &payload),
            }
            .unwrap_or_default(),
            "at": now_ms(),
        });
        let body = if agent == Harness::Codex {
            codex_turn_start(body, &payload)
        } else {
            body
        };
        Some((paths.turn_start_json(&ws, &sid), body))
    } else if is_stop && !sub_stop {
        Some((
            paths.turn_signal_json(&ws, &sid),
            turn_signal_json(agent, event, &payload, now_ms()),
        ))
    } else {
        None
    };
    let mark_failed = |e: CoreError| {
        let what = if is_start {
            "턴 시작 표시 쓰기 실패"
        } else {
            "턴 종료 신호 쓰기 실패"
        };
        fail(
            core,
            &ws,
            &sid,
            agent,
            event,
            &format!("{what} — {}", e.message),
        );
    };
    let mut mark_written = false;

    // claude 기록 전환(`/clear`)과 opencode · hermes 대화 전환(`/new`·`/sessions`·`/resume`). 하니스 내장 서브에이전트의 신호는
    // 보지 않는다. 지금 id와의 비교와 턴 표시 쓰기는 같은 쓰기 줄 안에서 한다(줄 밖에서 읽은 메타로 견주면, 그 사이 다른 기록으로 넘어간 뒤의 늦은 옛 신호가 표시를 덮는다).
    let is_record_id = |id: &String| match agent {
        Harness::Claude => workspace_store::is_uuid(id),
        Harness::Opencode => id.starts_with("ses_") && crate::cli_dispatch::valid_session_id(id),
        Harness::Hermes => crate::cli_dispatch::valid_session_id(id),
        Harness::Codex | Harness::Agy => false,
    };
    if text(&payload, "agent_id").is_none()
        && let Some(id) = text(&payload, "session_id").filter(is_record_id)
        && (mark.is_some()
            || Some(id.as_str()) != Some(meta.model_session_id.as_deref().unwrap_or(&sid)))
    {
        let new_transcript = text(&payload, "transcript_path").map(PathBuf::from);
        let mark_bytes = mark.as_ref().map(|(p, b)| (p.as_path(), b.to_string()));
        let mark_ref = mark_bytes.as_ref().map(|(p, b)| (*p, b.as_bytes()));
        let switched = if agent.uses_server() {
            crate::transcript::switch_served_record(core, &target, &id, is_start, mark_ref).await
        } else {
            crate::transcript::switch_claude_record(
                core,
                &target,
                &id,
                new_transcript.as_deref(),
                is_start,
                mark_ref,
            )
            .await
        };
        match switched {
            // 넘어가기 전 기록의 턴 시작이 아닌 늦은 신호: 지금 id·턴 표시·턴 기록을 그대로 둔다.
            Ok(r) if r.state == ClaudeRecord::Stale => {
                tracing::info!(
                    session = sid,
                    "넘어가기 전 {agent} 기록({id})의 늦은 신호라 버린다"
                );
                return out;
            }
            Ok(r) => {
                if r.state == ClaudeRecord::Switched {
                    core.session_meta_changed(&ws);
                }
                if let Some(l) = &live {
                    *l.model_session_id.lock().expect("msid") = Some(id.clone());
                }
                target.model_session_id = Some(id);
                mark_written = true;
                if let Some(e) = r.mark_error {
                    mark_failed(e);
                }
            }
            // 넘어가지 못한 채 새 기록을 옛 읽기 위치로 읽지 않는다. 다음 신호가 전환을 다시 한다.
            Err(e) => {
                fail(
                    core,
                    &ws,
                    &sid,
                    agent,
                    event,
                    &format!("{agent} 기록 전환 실패 — {}", e.message),
                );
                return out;
            }
        }
    }
    if !is_start && !is_stop {
        return out;
    }
    if !mark_written
        && let Some((path, body)) = &mark
        && let Err(e) = write_json(path.clone(), body)
    {
        mark_failed(e);
    }

    if is_start {
        if let Err(e) = core.turn_events().turn_started(core.clone(), target).await {
            fail(core, &ws, &sid, agent, event, &e.message);
        }
    } else {
        if sub_stop {
            return out;
        }
        let Some((_, body)) = &mark else {
            return out;
        };
        let signal = TurnSignal {
            event: event.to_owned(),
            transcript_path: body
                .get("transcriptPath")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
            complete: body.get("complete") == Some(&Value::Bool(true)),
            start_generation: generation,
        };
        if let Err(e) = core
            .turn_events()
            .turn_ended(core.clone(), target, signal)
            .await
        {
            fail(core, &ws, &sid, agent, event, &e.message);
        }
    }

    if let Some(l) = &live {
        // 첫 턴 시작 표시(없으면 첫 종료 신호) 뒤 넣는 명령(agy `/remote-control`).
        let cmd = l.after_start.lock().expect("after").take();
        if let Some(cmd) = cmd {
            let l2 = l.clone();
            tokio::spawn(async move {
                if let Err(e) = send_command_live(&l2, &cmd).await {
                    tracing::warn!(session = l2.sid, "첫 턴 뒤 명령을 넣지 못했다: {e}");
                }
            });
        }
        hub.refresh_activity(core, std::slice::from_ref(l));
    }
    out
}

pub(crate) fn wire(r: &mut Registry, hub: &Arc<Hub>) {
    let hub = hub.clone();
    r.handle::<methods::HookEvent, _, _>(move |ctx, p| {
        let hub = hub.clone();
        async move { Ok(process(&ctx.core, &hub, ctx.conn.session.clone(), p).await) }
    });
}

/// 처리기는 `sessions::register`가 공유 상태와 함께 건다.
pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 오류로 끝난 hermes 턴이 계속 도는 것으로 보인다. 다시 시도하는 중이거나 사용자가 멈춘 턴을 실패로 닫는다.
    // 기대값 출처: spec/03 10.3절, 실제 Hermes 0.22.4의 응답(research/22 3-2절).
    #[tokio::test]
    async fn a_hermes_turn_failed_only_when_it_rests_on_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let failed = |error: Value| json!({ "active": 1, "display_kind": "failed_turn", "display_metadata": { "error": error } });
        let said = failed(json!("HTTP 401: bad key"));
        let answer = move |call: &Value| {
            if call["method"] == "session.active_list" {
                let row = |id: &str, status: &str| json!({ "id": id, "status": status });
                let rows = [
                    row("failed", "idle"),
                    row("stopped", "idle"),
                    row("retrying", "working"),
                ];
                return json!({ "result": { "sessions": rows } });
            }
            let last = match call["params"]["session_id"].as_str() {
                Some("stopped") => failed(Value::Null),
                _ => said.clone(),
            };
            let chat = json!({ "messages": [{ "active": 1, "role": "user" }, last] });
            json!({ "result": { "content": chat.to_string() } })
        };
        let socket = dir.path().join("gateway.sock");
        crate::hermes_gateway::tests::serve(&socket, &[dir.path()], answer).await;
        let mut gateway = crate::hermes_gateway::connected(dir.path()).await.unwrap();
        for (id, want) in [
            ("failed", Some(json!("HTTP 401: bad key"))),
            ("stopped", None),
            ("retrying", None),
        ] {
            assert_eq!(
                failed_hermes_turn(&mut gateway, id).await.unwrap(),
                want,
                "{id}"
            );
        }
    }

    // 잡는 결함: 하니스마다 다른 종료 입력을 한 모양으로 바꾸다 agy의 완료 판정(`fullyIdle`)이나 claude의 `StopFailure`
    // 미완 판정이 뒤바뀌어, 끊긴 턴을 완료로 닫거나 끝난 턴을 열어 둔다. 실패 종료(claude `StopFailure`, agy 유휴 `ERROR`)를
    // 실패로 표시하지 않거나 하니스가 준 오류 항목을 고쳐 싣는다. 사용자 중단(`Interrupt`, agy `USER_CANCELED`)을 정상 종료로
    // 치지 않는다. 자식을 기다리는 중의 agy `ERROR`를 실패로 본다.
    // 기대값 출처: spec/03 10.3절, claude 훅 문서의 StopFailure 예시, Orca 이슈 #46992의 agy 할당량 Stop 입력.
    #[test]
    fn turn_signal_complete_per_harness() {
        let p = json!({"session_id":"c1","transcript_path":"/t.jsonl"});
        let c = |a, e, p: &Value| turn_signal_json(a, e, p, 7)["complete"].clone();
        assert_eq!(c(Harness::Claude, "Stop", &p), json!(true));
        assert_eq!(c(Harness::Claude, "StopFailure", &p), json!(false));
        assert_eq!(c(Harness::Codex, "Stop", &p), json!(true));
        let agy = json!({"conversation_id":"g1","transcript_path":"/g.jsonl","fullyIdle":false});
        assert_eq!(c(Harness::Agy, "Stop", &agy), json!(false));
        let v = turn_signal_json(
            Harness::Agy,
            "Stop",
            &json!({"conversationId":"g2","transcriptPath":"/x","fullyIdle":true}),
            7,
        );
        assert_eq!(
            (
                v["sessionId"].clone(),
                v["transcriptPath"].clone(),
                v["complete"].clone()
            ),
            (json!("g2"), json!("/x"), json!(true))
        );

        let claude_fail = json!({
            "session_id": "c1", "transcript_path": "/t.jsonl", "error": "rate_limit",
            "error_details": "429 Too Many Requests", "last_assistant_message": "API Error: Rate limit reached",
        });
        let f = turn_signal_json(Harness::Claude, "StopFailure", &claude_fail, 7);
        assert_eq!(
            (
                f["complete"].clone(),
                f["failed"].clone(),
                f["failure"].clone()
            ),
            (
                json!(false),
                json!(true),
                json!({"error": "rate_limit", "error_details": "429 Too Many Requests",
                       "last_assistant_message": "API Error: Rate limit reached"})
            )
        );
        let i = turn_signal_json(Harness::Codex, "Interrupt", &p, 7);
        assert_eq!(
            (i["complete"].clone(), i["failed"].clone()),
            (json!(true), json!(false))
        );
        let quota =
            "generating and executing: RESOURCE_EXHAUSTED (code 429): Individual quota reached.";
        let agy_stop = |reason: &str, idle: bool| {
            let p = json!({"conversationId": "g", "transcriptPath": "/g", "fullyIdle": idle,
                           "terminationReason": reason, "error": quota});
            turn_signal_json(Harness::Agy, "Stop", &p, 7)
        };
        let q = agy_stop("ERROR", true);
        assert_eq!(
            (
                q["complete"].clone(),
                q["failed"].clone(),
                q["failure"].clone()
            ),
            (
                json!(false),
                json!(true),
                json!({"terminationReason": "ERROR", "error": quota})
            )
        );
        let busy = agy_stop("ERROR", false);
        assert_eq!(
            (busy["complete"].clone(), busy["failed"].clone()),
            (json!(false), json!(false)),
            "자식을 기다리는 중의 ERROR는 미완이다"
        );
        assert_eq!(agy_stop("USER_CANCELED", false)["complete"], json!(true));
        let oc = |event: &str| {
            let p = json!({"session_id": "ses_1", "error": {"type": "provider.auth"}});
            let v = turn_signal_json(Harness::Opencode, event, &p, 7);
            (v["complete"].clone(), v["failure"].clone())
        };
        assert_eq!(
            oc("session.execution.failed"),
            (json!(false), json!({"error": {"type": "provider.auth"}}))
        );
        assert_eq!(
            oc("session.execution.interrupted"),
            (json!(true), Value::Null)
        );
    }

    // 잡는 결함: 오류로 끝난 codex 턴(Stop 훅 없음)을 rollout에서 놓치거나, 다른 턴의 오류·정상 완료를 실패로 보거나, 쓰는
    //   중인 꼬리 줄을 읽고 넘어가 그 턴의 실패를 끝내 놓친다.
    // 기대값 출처: research/02(2026-12-20 rollout의 `task_complete` 모양), spec/03 10.3절.
    #[test]
    fn codex_rollout_finds_only_this_turns_error() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("rollout.jsonl");
        let line = |turn: &str, error: Value| {
            json!({"type": "event_msg", "payload": {"type": "task_complete", "turn_id": turn,
                   "last_agent_message": null, "error": error}})
            .to_string()
                + "\n"
        };
        let err = json!({"message": "You've hit your usage limit.", "codex_error_info": "usage_limit_exceeded"});
        std::fs::write(&f, line("old", err.clone()) + &line("t1", Value::Null)).unwrap();
        let (at, found) = scan_codex_rollout(&f, 0, "t1").unwrap();
        assert_eq!(found, None, "다른 턴의 오류와 정상 완료는 실패가 아니다");

        let failed = line("t1", err.clone());
        let (head, tail) = failed.split_at(20);
        let append = |s: &str| {
            use std::io::Write;
            let mut h = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
            h.write_all(s.as_bytes()).unwrap();
        };
        append(head);
        let (at2, found) = scan_codex_rollout(&f, at, "t1").unwrap();
        assert_eq!(
            (at2, found),
            (at, None),
            "쓰는 중인 줄은 다음에 다시 읽는다"
        );
        append(tail);
        assert_eq!(scan_codex_rollout(&f, at2, "t1").unwrap().1, Some(err));
    }
}
