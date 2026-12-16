//! 훅 이벤트 처리(`hook.event`, spec/03 10.3절): 세션 id 확정, 턴 시작·종료 표시와 턴 기록 호출, 훅 오류 기록.
//!
//! 주인: B3-2. 처리기는 `sessions::register`가 공유 상태와 함께 건다.
//!
//! - 세션은 훅 연결의 `hello.session`(그 세션 환경의 `AGENTBRIDGE_WS_DIR`·`AGENTBRIDGE_WS_SESSION`)으로 정한다. 이어받기로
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
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};

use serde_json::{Value, json};

use crate::contracts::{TurnSignal, TurnTarget};
use crate::core::{Core, WeakCore};
use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::protocol::{HookEventParams, HookOutput, methods};
use crate::registry::{Registry, SessionIdentity};
use crate::sessions::list::now_ms;
use crate::sessions::{Hub, send_command_live, session_cwd};
use crate::transcript::ClaudeRecord;
use crate::types::{HookIssueKind, SessionKind};
use crate::workspace_store::{self, SessionPatch};

const START_EVENTS: [&str; 2] = ["UserPromptSubmit", "PreInvocation"];
const STOP_EVENTS: [&str; 2] = ["Stop", "StopFailure"];

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

/// 훅 입력의 하니스 세션 id: codex `session_id`, agy `conversationId`·`conversation_id`. claude는 대상이 아니다.
pub fn stdin_session_id(agent: Harness, payload: &Value) -> Option<String> {
    match agent {
        Harness::Codex => text(payload, "session_id"),
        Harness::Agy => {
            text(payload, "conversationId").or_else(|| text(payload, "conversation_id"))
        }
        Harness::Claude => None,
    }
}

/// `turn-signal.json` 내용(하니스 차이를 없앤 한 모양). claude·codex는 `complete = event ≠ StopFailure`, agy는 `fullyIdle`.
pub fn turn_signal_json(agent: Harness, event: &str, p: &Value, at: u64) -> Value {
    let s = |k: &str| text(p, k).unwrap_or_default();
    match agent {
        Harness::Agy => json!({
            "agent": agent,
            "event": event,
            "sessionId": text(p, "conversationId").or_else(|| text(p, "conversation_id")).unwrap_or_default(),
            "transcriptPath": text(p, "transcriptPath").or_else(|| text(p, "transcript_path")).unwrap_or_default(),
            "complete": p.get("fullyIdle") == Some(&Value::Bool(true)),
            "terminationReason": s("terminationReason"),
            "error": s("error"),
            "at": at,
        }),
        _ => json!({
            "agent": agent,
            "event": event,
            "sessionId": s("session_id"),
            "transcriptPath": s("transcript_path"),
            "agentId": s("agent_id"),
            "complete": event != "StopFailure",
            "error": s("error"),
            "at": at,
        }),
    }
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
    // 종료 신호가 닫는 턴의 세대는 받은 순간(첫 기다림보다 앞에서) 읽는다.
    let generation = is_stop
        .then(|| core.turn_events().current_generation(&sid))
        .flatten();
    let live = hub.get(&sid).filter(|l| l.ws == ws);

    // 세션 id 확정(codex·agy, SessionStart 말고 모든 이벤트).
    let mut model_session_id = meta.model_session_id.clone();
    if agent != Harness::Claude {
        let id = stdin_session_id(agent, &payload).or_else(|| match agent {
            Harness::Codex => p.env.codex_thread_id.clone(),
            Harness::Agy => p.env.antigravity_conversation_id.clone(),
            Harness::Claude => None,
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
                Harness::Claude => text(&payload, "session_id"),
                _ => stdin_session_id(agent, &payload),
            }
            .unwrap_or_default(),
            "at": now_ms(),
        });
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

    // claude 기록 전환(`/clear`). 하니스 내장 서브에이전트의 신호는 보지 않는다. 지금 id와의 비교와 턴 표시 쓰기는 같은
    // 쓰기 줄 안에서 한다(줄 밖에서 읽은 메타로 견주면, 그 사이 다른 기록으로 넘어간 뒤의 늦은 옛 신호가 표시를 덮는다).
    if agent == Harness::Claude
        && text(&payload, "agent_id").is_none()
        && let Some(id) = text(&payload, "session_id").filter(|id| workspace_store::is_uuid(id))
        && (mark.is_some()
            || Some(id.as_str()) != Some(meta.model_session_id.as_deref().unwrap_or(&sid)))
    {
        let new_transcript = text(&payload, "transcript_path").map(PathBuf::from);
        let mark_bytes = mark.as_ref().map(|(p, b)| (p.as_path(), b.to_string()));
        match crate::transcript::switch_claude_record(
            core,
            &target,
            &id,
            new_transcript.as_deref(),
            is_start,
            mark_bytes.as_ref().map(|(p, b)| (*p, b.as_bytes())),
        )
        .await
        {
            // 넘어가기 전 기록의 턴 시작이 아닌 늦은 신호: 지금 id·턴 표시·턴 기록을 그대로 둔다.
            Ok(r) if r.state == ClaudeRecord::Stale => {
                tracing::info!(
                    session = sid,
                    "넘어가기 전 claude 기록({id})의 늦은 신호라 버린다"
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
                    &format!("claude 기록 전환 실패 — {}", e.message),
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

    // 잡는 결함: 하니스마다 다른 종료 입력을 한 모양으로 바꾸다 agy의 완료 판정(`fullyIdle`)이나 claude의 `StopFailure`
    // 미완 판정이 뒤바뀌어, 끊긴 턴을 완료로 닫거나 끝난 턴을 열어 둔다.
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
    }
}
