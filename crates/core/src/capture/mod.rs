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
//!   `transcript::switch_claude_record`로 넘어간 뒤 그 신호를 처리한다.
//! - 훅이 알려 준 하니스 세션 id는 `cli_dispatch::valid_session_id` 형식일 때만 받는다(하니스 폴더의 경로 조각으로 쓰인다).
//! - 쓸 수 없는 신호(transcript 경로 없음)와 표시 쓰기 실패는 추측하지 않고 `hook-error.json`과 훅 상태(`Runtime`)에 사유를
//!   남긴다(spec/03 8.1·10.3절).

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::contracts::{TurnSignal, TurnTarget};
use crate::core::Core;
use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::protocol::{HookEventParams, HookOutput, methods};
use crate::registry::{Registry, SessionIdentity};
use crate::sessions::list::now_ms;
use crate::sessions::{Hub, send_command_live, session_cwd};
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

    // claude 기록 전환(`/clear`). 하니스 내장 서브에이전트의 신호는 보지 않는다.
    if agent == Harness::Claude
        && text(&payload, "agent_id").is_none()
        && let Some(id) = text(&payload, "session_id").filter(|id| workspace_store::is_uuid(id))
        && Some(id.as_str()) != Some(meta.model_session_id.as_deref().unwrap_or(&sid))
    {
        let new_transcript = text(&payload, "transcript_path").map(PathBuf::from);
        match crate::transcript::switch_claude_record(core, &target, &id, new_transcript.as_deref())
            .await
        {
            Ok(switched) => {
                if switched {
                    core.session_meta_changed(&ws);
                }
                if let Some(l) = &live {
                    *l.model_session_id.lock().expect("msid") = Some(id.clone());
                }
                target.model_session_id = Some(id);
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
    let paths = core.paths();

    if is_start {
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
        if let Err(e) = write_json(paths.turn_start_json(&ws, &sid), &body) {
            fail(
                core,
                &ws,
                &sid,
                agent,
                event,
                &format!("턴 시작 표시 쓰기 실패 — {}", e.message),
            );
        }
        if let Err(e) = core.turn_events().turn_started(core.clone(), target).await {
            fail(core, &ws, &sid, agent, event, &e.message);
        }
    } else {
        // 하니스 내장 서브에이전트의 종료는 부모 턴이 아니다.
        if agent != Harness::Agy && text(&payload, "agent_id").is_some() {
            return out;
        }
        let body = turn_signal_json(agent, event, &payload, now_ms());
        if let Err(e) = write_json(paths.turn_signal_json(&ws, &sid), &body) {
            fail(
                core,
                &ws,
                &sid,
                agent,
                event,
                &format!("턴 종료 신호 쓰기 실패 — {}", e.message),
            );
        }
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
