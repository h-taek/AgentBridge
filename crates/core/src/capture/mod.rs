//! 훅 이벤트 처리(`hook.event`, spec/03 10.3절): 하니스 대화 id, 턴 시작·종료 표시와 턴 기록 호출, 훅 오류 기록.
//!
//! 주인: B3-2. 처리기는 `sessions::register`가 공유 상태와 함께 건다.
//!
//! - 세션은 훅 연결의 `hello.session`(그 세션 환경의 `ERGANE_WS_DIR`·`ERGANE_WS_SESSION`)으로 정한다. 이어받기로
//!   옮겨진 워크스페이스 id로 온 신호는 서버가 `not-found`로 거른다.
//! - 세션 줄을 잡지 않는다. 그래서 훅 처리 중 같은 세션의 `detach`가 와도 막히지 않는다. 턴 기록(`TurnEvents`)은 어떤
//!   줄도 쥐지 않은 채 부른다.
//! - 종료 신호에는 받은 순간의 턴 세대(원본은 턴 기록, `TurnEvents::current_generation`)를 싣는다
//!   (`TurnSignal::start_generation`). 처리가 다음 턴 시작보다 늦어도 앞 턴의 신호로 다음 턴을 닫지 않는다.
//! - 하니스 대화 id(`modelSessionId`)는 턴 시작에서만 바꾼다(codex·agy의 첫 확정은 `SessionStart` 말고 모든 이벤트). 신호의
//!   대화가 지금 것과 다르고 다른 Ergane 세션의 것도 아니면 새 대화(`/clear`·`/new`)라 덮어쓴다. 앞 id는 적지 않는다. 다섯
//!   하니스가 같은 길을 쓴다.
//! - 턴 기록은 신호가 온 세션에서, 신호가 가리키는 대화로 한다. 도는 턴(`turn-start.json`)과 다른 대화의 종료 신호는 버린다.
//! - 세션 안에서 띄운 하니스는 `ERGANE_WS_*`를 물려받아 이 세션의 훅을 부른다. 세션의 하니스와 다른 하니스, `claude -p`
//!   (`CLAUDE_CODE_ENTRYPOINT=sdk-cli`), `codex exec` 대화, 하니스 내장 서브에이전트의 신호는 아무것도 건드리지 않고 버린다.
//! - 삭제와의 경계(`hold_for_delete`): 처리 중인 훅을 세션마다 센다. 삭제는 세션을 끝낸 뒤 지울 목록을 확정하기 전에 새 훅을
//!   막고 처리 중인 훅이 다 끝나기를 기다린다. 그래서 이미 받은 훅의 하니스 대화 id가 목록에 들고, 그 뒤 온 훅은 삭제 중인
//!   세션을 고치지 않는다. 훅 처리는 세션 줄을 잡지 않으므로 삭제가 세션 줄을 쥔 채 기다려도 막히지 않는다. 기다림에는
//!   시한(`DELETE_HOOK_WAIT`)이 있다.
//! - 종료 신호의 대화 비교와 표시 쓰기는 같은 워크스페이스 쓰기 줄 안에서 한다(늦은 옛 신호가 새 턴의 표시를 덮지 않게).
//! - 훅이 알려 준 하니스 세션 id는 `cli_dispatch::valid_session_id` 형식일 때만 받는다(하니스 폴더의 경로 조각으로 쓰인다).
//! - 쓸 수 없는 신호(transcript 경로 없음)와 표시 쓰기 실패는 추측하지 않고 `hook-error.json`과 훅 상태(`Runtime`)에 사유를
//!   남긴다(spec/03 8.1·10.3절).

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::chat_server::{ChatServer, ServerKey, hermes_failure};
use crate::contracts::{TurnSignal, TurnTarget};
use crate::core::{Core, WeakCore};
use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::hermes_gateway::Gateway;
use crate::protocol::{HookEnv, HookEventParams, HookOutput, methods};
use crate::registry::{Registry, SessionIdentity};
use crate::sessions::list::{now_ms, read_at};
use crate::sessions::live::Live;
use crate::sessions::{Hub, send_command_live, session_cwd};
use crate::types::{HookIssueKind, SessionKind, SessionMeta};
use crate::workspace_store;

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
const HERMES_WATCH_LIMIT: Duration = Duration::from_secs(3);
/// 실패 행이 적히기를 기다리는 간격. 합이 시한 안이다.
const HERMES_ROW_WAITS: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_millis(150),
    Duration::from_millis(500),
    Duration::from_millis(1500),
];

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

/// 신호가 가리키는 하니스 대화 id: agy는 stdin `conversationId`·`conversation_id`, 그 밖은 `session_id`. codex·agy는 없으면
/// 헬퍼가 함께 보낸 환경 변수다. 대화 id 모양이 아니면 받지 않는다(하니스 폴더의 경로 조각으로 쓰인다).
fn conversation_id(agent: Harness, payload: &Value, env: &HookEnv) -> Option<String> {
    let id = match agent {
        Harness::Codex => text(payload, "session_id").or_else(|| env.codex_thread_id.clone()),
        Harness::Agy => text(payload, "conversationId")
            .or_else(|| text(payload, "conversation_id"))
            .or_else(|| env.antigravity_conversation_id.clone()),
        Harness::Claude | Harness::Opencode | Harness::Hermes => text(payload, "session_id"),
    }?;
    let ok = match agent {
        Harness::Claude => workspace_store::is_uuid(&id),
        Harness::Opencode => id.starts_with("ses_") && crate::cli_dispatch::valid_session_id(&id),
        Harness::Codex | Harness::Agy | Harness::Hermes => {
            crate::cli_dispatch::valid_session_id(&id)
        }
    };
    if !ok {
        tracing::warn!("하니스 대화 id 형식이 아니라 받지 않는다 ({agent}): {id:?}");
    }
    ok.then_some(id)
}

/// 하니스 내장 서브에이전트의 신호인가. claude·codex는 `agent_id`가 있고(codex의 `session_id`는 부모의 것이다), agy는
/// `rootConversationId`(부모)가 자기 대화 id와 다르다(1.6.7 실측).
fn from_sub_agent(agent: Harness, p: &Value, conversation: Option<&str>) -> bool {
    text(p, "agent_id").is_some()
        || agent == Harness::Agy
            && text(p, "rootConversationId")
                .zip(conversation)
                .is_some_and(|(root, id)| root != id)
}

/// `codex exec`가 만든 대화인 것이 확인되는가. rollout 첫 줄(`session_meta`)의 `source`가 `codex exec`는 `exec`, 화면에서 연
/// 대화는 `cli`다(0.180.0 실측). 화면의 `/resume`에는 다른 앱에서 연 대화(`vscode` 등)도 나와 `exec`만 가른다. 파일이 없거나 못
/// 읽거나 칸이 없으면 확인하지 못한 것이다.
fn from_codex_exec(p: &Value) -> bool {
    let Some(path) = text(p, "transcript_path") else {
        return false;
    };
    let mut line = String::new();
    std::fs::File::open(path)
        .and_then(|f| BufReader::new(f).read_line(&mut line))
        .is_ok()
        && serde_json::from_str::<Value>(&line)
            .is_ok_and(|v| v["type"] == "session_meta" && v["payload"]["source"] == "exec")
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
/// - hermes: `on_session_end`의 `failed`가 참이면 실패 종료이고 나머지는 중단까지 정상 종료다. 오류 글(`failure`)은 이벤트에
///   없어 부른 쪽이 기록에서 읽어 싣는다. 1.0.5보다 앞 버전은 실패한 턴에 이 이벤트가 없다(`watch_hermes_failures`).
/// - agy: `fullyIdle`이면 완료, 그중 `terminationReason`이 `ERROR`면 실패 종료다. 사용자 중단에는 훅이 오지 않는다
///   (`watch_agy_cancels`).
pub fn turn_signal_json(agent: Harness, event: &str, p: &Value, at: u64) -> Value {
    let s = |k: &str| text(p, k).unwrap_or_default();
    let hermes_failed = agent == Harness::Hermes && p.get("failed") == Some(&Value::Bool(true));
    let (complete, failure) = match agent {
        Harness::Agy => {
            let reason = s("terminationReason");
            let idle = p.get("fullyIdle") == Some(&Value::Bool(true));
            let failed = idle && reason == "ERROR";
            (
                idle && !failed,
                failed.then(|| pick(p, &["terminationReason", "error"])),
            )
        }
        Harness::Opencode => {
            let failed = event == "session.execution.failed";
            (!failed, failed.then(|| pick(p, &["error"])))
        }
        Harness::Hermes => (!hermes_failed, None),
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
            "error": s("error"),
        }),
    };
    v["complete"] = json!(complete);
    v["failed"] = json!(failure.is_some() || hermes_failed);
    if let Some(f) = failure {
        v["failure"] = f;
    }
    v["at"] = json!(at);
    v
}

/// `turn-start.json` 내용. 파일 하니스는 첫 종료 신호 전에 닫혀도 읽을 수 있게 기록 경로를 적는다. codex·agy는 기록 감시
/// 재료(그때의 파일 크기 `transcriptOffset`)를, codex는 `turnId`도 더한다.
fn turn_start_json(agent: Harness, event: &str, conversation: Option<&str>, p: &Value) -> Value {
    let mut body = json!({
        "agent": agent,
        "event": event,
        "sessionId": conversation.unwrap_or_default(),
        "at": now_ms(),
    });
    if !agent.uses_server() {
        let path = text(p, "transcript_path").or_else(|| text(p, "transcriptPath"));
        if matches!(agent, Harness::Codex | Harness::Agy) {
            let size = path.as_deref().and_then(|f| std::fs::metadata(f).ok());
            body["transcriptOffset"] = json!(size.map_or(0, |m| m.len()));
        }
        if agent == Harness::Codex {
            body["turnId"] = json!(text(p, "turn_id").unwrap_or_default());
        }
        body["transcriptPath"] = json!(path.unwrap_or_default());
    }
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

/// 종료 훅이 오지 않는 턴(실패, agy 사용자 중단): 훅 대신 종료 신호를 쓰고 턴 기록을 돌린다. `failure`가 있으면 실패 종료다.
/// `start`는 판정에 쓴 턴 시작 표시다. 그 표시가 그대로일 때만 쓴다(판정하는 사이 시작한 새 턴을 닫지 않게).
async fn end_turn_without_hook(
    core: &Core,
    l: &Live,
    harness: Harness,
    event: &str,
    start: &Value,
    failure: Option<Value>,
) {
    let Some(_inflight) = enter(core, &l.sid) else {
        return;
    };
    let p = core.paths();
    let Ok(meta) = workspace_store::get_session(p, &l.ws, &l.sid) else {
        return;
    };
    let generation = core.turn_events().current_generation(&l.sid);
    let conversation = text(start, "sessionId");
    let transcript = text(start, "transcriptPath").map(PathBuf::from);
    let error = failure
        .as_ref()
        .and_then(|f| f["message"].as_str().or(f.as_str()));
    let complete = failure.is_none();
    let mut body = json!({
        "agent": harness,
        "event": event,
        "sessionId": conversation.clone().unwrap_or_default(),
        "transcriptPath": transcript.clone().unwrap_or_default(),
        "error": error.unwrap_or_default(),
        "complete": complete,
        "failed": !complete,
        "at": now_ms(),
    });
    if let Some(f) = failure {
        body["failure"] = f;
    }
    // 훅의 턴 시작 표시 쓰기와 같은 줄에서 견주고 쓴다.
    let written = core
        .queues()
        .workspace(&l.ws)
        .run(|| async {
            if running_turn(core, l).as_ref() != Some(start) {
                return Ok(false);
            }
            write_json(p.turn_signal_json(&l.ws, &l.sid), &body).map(|()| true)
        })
        .await
        .and_then(|r| r);
    match written {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => {
            let msg = format!("턴 종료 신호 쓰기 실패 — {}", e.message);
            fail(core, &l.ws, &l.sid, harness, event, &msg);
            return;
        }
    }
    let target = TurnTarget {
        workspace_id: l.ws.clone(),
        session_id: l.sid.clone(),
        harness,
        model_session_id: conversation,
        parent_session_id: meta.parent_session_id.clone(),
        cwd: l.cwd.clone(),
    };
    let signal = TurnSignal {
        event: event.to_owned(),
        transcript_path: transcript,
        complete,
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
            let (harness, event) = (Harness::Codex, "task_complete");
            end_turn_without_hook(core, l, harness, event, &start, Some(error)).await;
        }
    }
}

/// `offset`부터의 agy 대화 기록에 사용자 중단이 남았는가: `status`가 `CANCELED`인 줄이 있고 그 뒤에 모델이 낸 줄
/// (`PLANNER_RESPONSE`)이 없다. 도구 결과 줄은 모델이 낸 것으로 치지 않는다 — 도구 둘을 같이 돌리다 멈추면 멈춘 줄 뒤에 끝난
/// 도구의 결과가 붙는다.
fn agy_canceled(path: &Path, offset: u64) -> std::io::Result<bool> {
    let inc = crate::transcript::increment::read_jsonl_increment(path, offset)?;
    Ok(inc.records.iter().fold(false, |canceled, r| {
        r["status"] == "CANCELED" || canceled && r["type"] != "PLANNER_RESPONSE"
    }))
}

/// agy 사용자 중단 감시(spec/03 10.3절). agy에서 사용자가 중단하면 훅이 오지 않으므로, 도는 agy 세션의 대화 기록을 턴 시작 때의
/// 크기부터 읽는다. 시작 표시는 모델을 부를 때마다 새로 써서 읽는 양은 마지막 호출의 줄들이다. 활동 판정 주기마다 부른다.
pub(crate) async fn watch_agy_cancels(core: &Core, lives: &[Arc<Live>]) {
    if core.readonly_reason().is_some() {
        return;
    }
    for l in lives {
        if l.harness != Some(Harness::Agy) || l.is_ended() {
            continue;
        }
        let Some(start) = running_turn(core, l) else {
            continue;
        };
        let Some(path) = text(&start, "transcriptPath") else {
            continue;
        };
        let offset = start["transcriptOffset"].as_u64().unwrap_or(0);
        if agy_canceled(Path::new(&path), offset).unwrap_or(false) {
            end_turn_without_hook(core, l, Harness::Agy, "canceled", &start, None).await;
        }
    }
}

/// hermes 실패 종료 감시(spec/03 10.3절). 1.0.5보다 앞 버전은 오류로 끝난 턴에 종료 이벤트가 오지 않으므로, 도는 턴이 있는
/// 대화가 gateway에서 쉬고 있으면 기록의 마지막 줄을 본다. 도는 턴이 없으면 gateway에 붙지 않는다.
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
        let Some(start) = running_turn(core, l) else {
            continue;
        };
        let Some(id) = text(&start, "sessionId") else {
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
                let (harness, event) = (Harness::Hermes, "failed_turn");
                end_turn_without_hook(core, l, harness, event, &start, Some(error)).await;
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
    exported_failure(gateway, id).await
}

async fn exported_failure(gateway: &mut Gateway, id: &str) -> Result<Option<Value>, CoreError> {
    let chat = gateway.export(id).await?;
    let rows = chat["messages"].as_array().map_or(&[][..], Vec::as_slice);
    Ok(hermes_failure(rows))
}

/// 실패했다고 알려 온 hermes 턴의 오류 글. Hermes는 종료 이벤트를 낸 뒤에 실패 행을 적기도 해 없으면 잠시 뒤 다시 읽는다.
/// 시한 안에 얻지 못하면 없이 끝낸다.
async fn hermes_turn_error(core: &Core, meta: &SessionMeta, id: &str) -> Option<Value> {
    let key = ServerKey::of(meta)?;
    let read = async {
        let Some(ChatServer::Hermes(mut gateway)) = key.connected(core).await else {
            return None;
        };
        for wait in HERMES_ROW_WAITS {
            tokio::time::sleep(wait).await;
            match exported_failure(&mut gateway, id).await {
                Ok(None) => {}
                Ok(found) => return found,
                Err(e) => tracing::warn!("실패한 Hermes 턴의 기록을 읽지 못했다: {e}"),
            }
        }
        None
    };
    tokio::time::timeout(HERMES_WATCH_LIMIT, read)
        .await
        .ok()
        .flatten()
}

/// 마지막 턴 시작 뒤의 종료 표시를 hermes 실패 주기 확인이 썼는가.
fn ended_by_watch(core: &Core, ws: &str, sid: &str) -> bool {
    let p = core.paths();
    let signal = p.turn_signal_json(ws, sid);
    let by_watch = std::fs::read(&signal)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .is_some_and(|v| v["event"] == "failed_turn");
    by_watch && read_at(&p.turn_start_json(ws, sid)).is_some_and(|s| read_at(&signal) >= Some(s))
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

/// 신호의 대화가 지금 것(옛 claude 기록의 null은 세션 id)과 다르고 다른 Ergane 세션의 것도 아니면 `modelSessionId`를 그것으로
/// 바꾼다. 턴 시작에서 넘어갈 때는 새 시작 표시를 쓰기 전에 떠나는 대화의 남은 꼬리를 읽는다. 바꿨으면 참.
async fn take_conversation(
    core: &Core,
    hub: &Arc<Hub>,
    meta: &SessionMeta,
    target: &TurnTarget,
    live: Option<&Arc<Live>>,
    id: &str,
    is_start: bool,
) -> Result<bool, CoreError> {
    let (ws, sid) = (&target.workspace_id, &target.session_id);
    let current = meta
        .model_session_id
        .clone()
        .or_else(|| (target.harness == Harness::Claude).then(|| sid.clone()));
    if current.as_deref() == Some(id) {
        return Ok(false);
    }
    // 워크스페이스 하나를 못 읽는다고 모든 세션의 대화 id가 멈추지 않게, 읽은 것만으로 정한다.
    let taken = workspace_store::conversation_taken(core.paths(), id, sid).unwrap_or_else(|e| {
        tracing::warn!(session = sid, "다른 세션의 대화인지 다 보지 못했다: {e}");
        false
    });
    if taken {
        return Ok(false);
    }
    if is_start && current.is_some() {
        let mut leaving = target.clone();
        leaving.model_session_id = current;
        let last_chatted = crate::transcript::default_last_chatted();
        crate::transcript::read_last_turn(core, &leaving, Some(id), &last_chatted).await;
    }
    crate::transcript::set_conversation(core, ws, sid, id).await?;
    if let Some(l) = live {
        *l.model_session_id.lock().expect("msid") = Some(id.to_owned());
    }
    core.session_meta_changed(ws);
    // 하니스 대화가 생겼으니 넣지 못한 이름을 넣는다(spec/03 7.1절 4단계). 넣을 이름은 `flush`가 그때의 기록에서 읽는다(그 사이
    // 들어온 이름 바꾸기를 놓치지 않는다).
    let (core, hub, ws, sid) = (core.clone(), hub.clone(), ws.clone(), sid.clone());
    tokio::spawn(async move {
        crate::harness_name::flush(&core, &hub, &ws, &sid).await;
    });
    Ok(true)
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
    let conversation = conversation_id(agent, &payload, &p.env);
    // 안쪽 하니스의 신호(모듈 설명).
    if meta.kind == Some(SessionKind::Shell)
        || meta.model.is_some_and(|h| h != agent)
        || from_sub_agent(agent, &payload, conversation.as_deref())
        || agent == Harness::Claude && p.env.claude_code_entrypoint.as_deref() == Some("sdk-cli")
        // 지금 대화는 견주지 않는다. 이어 열어 화면에 띄운 대화다. `codex exec --ephemeral`은 rollout이 없어 경로가
        // null이다(0.180.0 실측). 화면의 대화는 `/new`로 만든 것도 경로가 있다.
        || agent == Harness::Codex
            && conversation != meta.model_session_id
            && (from_codex_exec(&payload)
                || meta.model_session_id.is_some() && text(&payload, "transcript_path").is_none())
    {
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
    let mut target = TurnTarget {
        workspace_id: ws.clone(),
        session_id: sid.clone(),
        harness: agent,
        model_session_id: meta.model_session_id.clone(),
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

    let first = matches!(agent, Harness::Codex | Harness::Agy) && meta.model_session_id.is_none();
    let take = async || {
        let Some(id) = conversation.as_deref() else {
            return;
        };
        let live = live.as_ref();
        if let Err(e) = take_conversation(core, hub, &meta, &target, live, id, is_start).await {
            let why = format!("대화 id를 바꾸지 못했다 — {}", e.message);
            fail(core, &ws, &sid, agent, event, &why);
        }
    };
    if is_start {
        take().await;
    }

    let paths = core.paths();
    // 턴 시작·종료 표시.
    // 오류 글을 기다린 종료 신호면, 기다리기 전의 턴 시작 시각.
    let mut waited_from = None;
    let mark = if is_start {
        let body = turn_start_json(agent, event, conversation.as_deref(), &payload);
        Some((paths.turn_start_json(&ws, &sid), body))
    } else if is_stop {
        let mut body = turn_signal_json(agent, event, &payload, now_ms());
        if let Some(id) = &conversation {
            body["sessionId"] = json!(id);
            if agent == Harness::Hermes && body["failed"] == true {
                waited_from = Some(read_at(&paths.turn_start_json(&ws, &sid)));
                if let Some(error) = hermes_turn_error(core, &meta, id).await {
                    body["failure"] = error;
                }
            }
        }
        Some((paths.turn_signal_json(&ws, &sid), body))
    } else {
        None
    };
    if let Some((path, body)) = &mark {
        let written = core
            .queues()
            .workspace(&ws)
            .run(|| async {
                // 도는 턴과 다른 대화의 종료 신호는 버린다. hermes 실패 주기 확인이 먼저 끝낸 턴은 다시 끝내지 않는다.
                let dropped = is_stop
                    && (crate::transcript::turn_conversation(core, &ws, &sid)
                        .is_some_and(|turn| conversation.as_ref().is_some_and(|c| *c != turn))
                        || agent == Harness::Hermes && ended_by_watch(core, &ws, &sid));
                if dropped {
                    return Ok(false);
                }
                let mut body = body.clone();
                // 기다리는 사이 본 것이 이 실패를 본 것이 되지 않게 적는 순간의 시각으로 둔다. 그 사이 새 턴이 시작했으면
                // 받은 시각을 두어 그 턴을 닫지 않는다.
                if waited_from == Some(read_at(&paths.turn_start_json(&ws, &sid))) {
                    body["at"] = json!(now_ms());
                }
                write_json(path.clone(), &body).map(|()| true)
            })
            .await
            .and_then(|r| r);
        match written {
            Ok(true) => {}
            Ok(false) => return out,
            Err(e) => {
                let what = if is_start {
                    "턴 시작 표시 쓰기 실패"
                } else {
                    "턴 종료 신호 쓰기 실패"
                };
                let why = format!("{what} — {}", e.message);
                fail(core, &ws, &sid, agent, event, &why);
            }
        }
    }
    // codex·agy의 첫 확정은 턴 시작이 아닌 이벤트에서도 한다.
    if !is_start && first {
        take().await;
    }
    // 읽는 대화는 신호가 가리키는 것이다.
    if conversation.is_some() {
        target.model_session_id = conversation.clone();
    }

    if is_start {
        if let Err(e) = core.turn_events().turn_started(core.clone(), target).await {
            fail(core, &ws, &sid, agent, event, &e.message);
        }
    } else {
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
    use crate::chat_server::ServerKey;
    use crate::contracts::fake::FakePtyHandle;
    use crate::sessions::live::LiveInit;
    use crate::workspace_store::SessionPatch;
    use axum::extract::{Path as UrlPath, Query, State};
    use axum::{Json, Router, routing::get};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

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
    // 실패로 표시하지 않거나 하니스가 준 오류 항목을 고쳐 싣는다. 사용자 중단(`Interrupt`)을 정상 종료로 치지 않는다. 자식을 기다리는 중의 agy `ERROR`를 실패로 본다.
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
        let h = json!({"session_id":"h1","interrupted":false,"failed":true});
        let h = turn_signal_json(Harness::Hermes, "on_session_end", &h, 7);
        assert_eq!(
            (h["complete"].clone(), h["failed"].clone()),
            (json!(false), json!(true))
        );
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

    // 잡는 결함: agy에서 사용자가 멈춘 턴을 놓치거나(도구 둘을 같이 돌리다 멈추면 멈춘 줄 뒤에 끝난 도구의 결과가 붙는다),
    //   모델이 이어 답한 턴을 끝내 그 뒤 답을 잃거나, 이 턴 시작 앞의 중단 줄로 새 턴을 닫는다.
    // 기존 시험이 못 잡는 이유: 중단 통합 시험은 쓰다 만 답 한 줄만 본다.
    // 기대값 출처: spec/03 10.3절 '사용자 중단 · agy', agy 1.6.7 실측(병렬 도구 중 Esc의 줄 순서).
    #[test]
    fn agy_canceled_only_without_a_later_answer() {
        let d = tempfile::tempdir().unwrap();
        let line = |typ: &str, status: &str| {
            json!({"source": "MODEL", "type": typ, "status": status}).to_string() + "\n"
        };
        let before = line("GENERIC", "CANCELED");
        for (after, want, why) in [
            (line("USER_INPUT", "DONE"), false, "앞 턴의 중단 줄"),
            (
                line("GENERIC", "CANCELED") + &line("GENERIC", "DONE"),
                true,
                "도구 결과 줄",
            ),
            (
                line("GENERIC", "CANCELED") + &line("PLANNER_RESPONSE", "DONE"),
                false,
                "이어 답했다",
            ),
        ] {
            let f = d.path().join("transcript_full.jsonl");
            std::fs::write(&f, before.clone() + &after).unwrap();
            assert_eq!(
                agy_canceled(&f, before.len() as u64).unwrap(),
                want,
                "{why}"
            );
        }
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

    /// 대화 id → 서버가 내주는 줄.
    type Chats = Arc<Mutex<HashMap<String, Vec<Value>>>>;

    /// gateway가 다음 기록의 답을 만든 직후, 보내기 전에 한 번 하는 일(판정하는 사이 끼어든 일).
    type Meanwhile = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

    /// opencode 서버의 기록 API. 쪽 표지는 줄의 id다.
    async fn opencode_messages(
        State(chats): State<Chats>,
        UrlPath(id): UrlPath<String>,
        Query(q): Query<HashMap<String, String>>,
    ) -> Json<Value> {
        let all = chats.lock().unwrap().get(&id).cloned().unwrap_or_default();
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

    /// 훅 처리를 바로 부르는 시험 틀. 가짜 opencode 서버와 Hermes gateway를 함께 띄운다.
    struct Rig {
        dir: tempfile::TempDir,
        core: Core,
        hub: Arc<Hub>,
        chats: Chats,
        meanwhile: Meanwhile,
    }

    impl Rig {
        async fn start() -> Rig {
            let dir = tempfile::Builder::new()
                .prefix("ab")
                .tempdir_in("/tmp")
                .unwrap();
            let chats = Chats::default();

            let app = Router::new()
                .route(
                    "/api/session",
                    get(|| async { Json(json!({ "data": [] })) }),
                )
                .route("/api/session/{id}/message", get(opencode_messages))
                .with_state(chats.clone());
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

            let meanwhile = Meanwhile::default();
            let (rows, next) = (chats.clone(), meanwhile.clone());
            let answer = move |call: &Value| {
                let id = call["params"]["session_id"].as_str().unwrap_or_default();
                if call["method"] == "session.active_list" {
                    let chats = rows.lock().unwrap();
                    let all: Vec<Value> = chats
                        .keys()
                        .map(|id| json!({ "id": id, "status": "idle" }))
                        .collect();
                    return json!({ "result": { "sessions": all } });
                }
                if call["method"] == "session.export" {
                    let messages = rows.lock().unwrap().get(id).cloned().unwrap_or_default();
                    let chat = json!({ "messages": messages, "runtime_generation": 1 });
                    if let Some(f) = next.lock().unwrap().take() {
                        f();
                    }
                    return json!({ "result": { "content": chat.to_string() } });
                }
                json!({ "result": { "running": false, "execution_generation": 1 } })
            };
            let socket = dir.path().join("gateway.sock");
            crate::hermes_gateway::tests::serve(&socket, &[dir.path()], answer).await;

            let core = Core::start_in_process(dir.path(), false).await.unwrap();
            let state = core.home().opencode_state_dir();
            std::fs::create_dir_all(&state).unwrap();
            let service = json!({ "url": url, "password": "p", "version": "2.5.1" });
            std::fs::write(state.join("service.json"), service.to_string()).unwrap();
            let hub = crate::sessions::hub_of(&core).unwrap();
            Rig {
                dir,
                core,
                hub,
                chats,
                meanwhile,
            }
        }

        /// 워크스페이스 `ws`의 도는 hermes 세션 손잡이.
        fn hermes_live(&self, ws: &str, sid: &str, chat: &str) -> Arc<Live> {
            let (guard, _) = self.core.reserve_spawn().unwrap().commit();
            let init = LiveInit {
                ws: ws.into(),
                sid: sid.into(),
                harness: Some(Harness::Hermes),
                parent: None,
                cwd: "/proj".into(),
                handle: Arc::new(FakePtyHandle::new(80, 24)),
                after_start: None,
                agy_csrf_token: None,
                model_session_id: Some(chat.into()),
                server: Some(ServerKey {
                    harness: Harness::Hermes,
                    hermes_home: Some(self.dir.path().to_path_buf()),
                }),
            };
            Arc::new(Live::new(init, guard))
        }

        fn signal(&self, ws: &str, sid: &str) -> Value {
            let path = self.core.paths().turn_signal_json(ws, sid);
            serde_json::from_slice(&std::fs::read(path).unwrap_or_default()).unwrap_or_default()
        }

        /// 워크스페이스 `ws`에 세션 하나를 더하고 세션 id를 준다. 턴이 6개가 되면 요약이 돌아 하니스마다 `ws`를 나눈다.
        fn add(&self, ws: &str, harness: Harness, msid: Option<&str>) -> String {
            let sid = uuid::Uuid::new_v4().to_string();
            let now = crate::fsutil::now_iso();
            let mut doc = workspace_store::new_doc(ws, "/proj", &now);
            let init = workspace_store::SessionInit::new(&sid, harness, SessionKind::Cli);
            doc.add_session(&init, &now).unwrap();
            let patch = SessionPatch {
                model_session_id: Some(msid.map(str::to_owned)),
                hermes_home: (harness == Harness::Hermes)
                    .then(|| self.dir.path().to_string_lossy().into_owned()),
                ..Default::default()
            };
            doc.update_session(&sid, &patch, &now).unwrap();
            workspace_store::write_workspace(self.core.paths(), ws, &doc).unwrap();
            std::fs::create_dir_all(self.core.paths().session_dir(ws, &sid)).unwrap();
            sid
        }

        async fn hook(&self, ws: &str, sid: &str, agent: Harness, event: &str, stdin: Value) {
            let ident = SessionIdentity {
                workspace_dir: self.core.paths().workspace_dir(ws),
                workspace_id: ws.into(),
                session_id: Some(sid.into()),
            };
            let params = HookEventParams {
                agent,
                event: event.into(),
                stdin: stdin.to_string(),
                env: Default::default(),
            };
            process(&self.core, &self.hub, Some(ident), params).await;
        }

        fn conversation(&self, ws: &str, sid: &str) -> Option<String> {
            workspace_store::get_session(self.core.paths(), ws, sid)
                .unwrap()
                .model_session_id
        }

        async fn until_users(&self, ws: &str, want: &[&str]) {
            let path = self.core.paths().turns_jsonl(ws);
            let users = || -> Vec<String> {
                let turns = crate::turns::read_all(&path).unwrap_or_default();
                turns.into_iter().map(|t| t.user).collect()
            };
            for _ in 0..300 {
                if users() == want {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(users(), want, "{ws}");
        }
    }

    // 잡는 결함: 종료 훅 없이 끝내는 길(agy 중단, codex·hermes 실패)이 판정하는 사이 시작한 새 턴을 앞 턴의 결과로 닫는다.
    // 기대값 출처: spec/03 10.3절, 판정에 쓴 시작 표시가 그대로일 때만 종료 신호를 쓴다.
    // 경우: gateway가 기록을 내주는 순간 새 턴이 시작하는 hermes 실패 감시(세 길이 같은 함수로 쓴다).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_turn_that_started_while_judging_is_not_closed() {
        let r = Rig::start().await;
        let sid = r.add("w1", Harness::Hermes, Some("chat"));
        let failed = json!({ "message_uid": "f", "role": "assistant", "content": "", "active": 1,
            "display_kind": "failed_turn", "display_metadata": { "error": "HTTP 401" } });
        r.chats.lock().unwrap().insert("chat".into(), vec![failed]);
        r.hook(
            "w1",
            &sid,
            Harness::Hermes,
            "pre_llm_call",
            json!({ "session_id": "chat" }),
        )
        .await;
        let lives = [r.hermes_live("w1", &sid, "chat")];

        let start = r.core.paths().turn_start_json("w1", &sid);
        *r.meanwhile.lock().unwrap() = Some(Box::new(move || {
            let mut next: Value = serde_json::from_slice(&std::fs::read(&start).unwrap()).unwrap();
            next["at"] = json!(next["at"].as_u64().unwrap() + 1);
            std::fs::write(&start, next.to_string()).unwrap();
        }));
        watch_hermes_failures(&r.core, &lives).await;
        assert_eq!(
            r.signal("w1", &sid),
            Value::Null,
            "새 턴을 앞 턴의 실패로 닫았다"
        );
        watch_hermes_failures(&r.core, &lives).await;
        assert_eq!(r.signal("w1", &sid)["event"], "failed_turn");
    }

    // 잡는 결함: 실패한 hermes 턴이 사유 없이 남는다(종료 이벤트 때 실패 행이 아직 없다). 주기 확인이 이미 끝낸 턴을 종료
    //   이벤트가 다시 끝내, 열어 본 세션이 다시 실패로 뜬다. 오류 글을 기다리는 사이 탭을 보거나 부모가 읽으면 실패가 본
    //   것이 된다(적는 순간이 아니라 받은 순간의 시각). 그 사이 시작한 새 턴을 앞 턴의 실패로 닫는다.
    // 기대값 출처: spec/03 10.3절 '실패 종료 · hermes', 본 것인지는 종료 표시의 `at`과 본 시각을 견준다.
    // 경우: 첫 내보내기에 실패 행이 없는 종료 이벤트, 주기 확인이 먼저 끝낸 턴의 종료 이벤트, 기록을 읽는 사이 새 턴이 시작한
    //   종료 이벤트.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_hermes_turn_ends_once_with_its_reason() {
        let r = Rig::start().await;
        let sid = r.add("w1", Harness::Hermes, Some("chat"));
        let failed = json!({ "message_uid": "f", "role": "assistant", "content": "", "active": 1,
            "display_kind": "failed_turn", "display_metadata": { "error": "HTTP 401" } });
        r.chats.lock().unwrap().insert("chat".into(), vec![]);
        let begin = json!({ "session_id": "chat" });
        let end = json!({ "session_id": "chat", "interrupted": false, "failed": true });
        r.hook("w1", &sid, Harness::Hermes, "pre_llm_call", begin.clone())
            .await;
        // 첫 내보내기에 답한 뒤에 실패 행이 생긴다.
        let (chats, asked) = (r.chats.clone(), Arc::new(AtomicU64::new(0)));
        let (row, at) = (failed.clone(), asked.clone());
        *r.meanwhile.lock().unwrap() = Some(Box::new(move || {
            at.store(now_ms(), Ordering::SeqCst);
            chats.lock().unwrap().insert("chat".into(), vec![row]);
        }));
        r.hook("w1", &sid, Harness::Hermes, "on_session_end", end.clone())
            .await;
        let signal = r.signal("w1", &sid);
        assert_eq!(
            (signal["failed"].clone(), signal["failure"].clone()),
            (json!(true), json!("HTTP 401"))
        );
        assert!(
            signal["at"].as_u64() > Some(asked.load(Ordering::SeqCst)),
            "기다리는 사이 본 것으로 친다"
        );

        tokio::time::sleep(Duration::from_millis(5)).await;
        r.hook("w1", &sid, Harness::Hermes, "pre_llm_call", begin)
            .await;
        watch_hermes_failures(&r.core, &[r.hermes_live("w1", &sid, "chat")]).await;
        assert_eq!(r.signal("w1", &sid)["event"], "failed_turn");
        r.hook("w1", &sid, Harness::Hermes, "on_session_end", end.clone())
            .await;
        assert_eq!(r.signal("w1", &sid)["event"], "failed_turn");

        tokio::time::sleep(Duration::from_millis(5)).await;
        let begin = json!({ "session_id": "chat" });
        r.hook("w1", &sid, Harness::Hermes, "pre_llm_call", begin)
            .await;
        let start = r.core.paths().turn_start_json("w1", &sid);
        let path = start.clone();
        *r.meanwhile.lock().unwrap() = Some(Box::new(move || {
            std::thread::sleep(Duration::from_millis(5));
            let mut next: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            next["at"] = json!(now_ms());
            std::fs::write(&path, next.to_string()).unwrap();
        }));
        r.hook("w1", &sid, Harness::Hermes, "on_session_end", end)
            .await;
        assert!(
            r.signal("w1", &sid)["at"].as_u64() < Some(read_at(&start).unwrap()),
            "새 턴을 앞 턴의 실패로 닫았다"
        );
    }

    // 잡는 결함: `/clear`·`/new` 뒤 세션의 대화 id가 안 바뀌거나, 새 대화의 첫 턴이 떠난 대화의 읽기 위치부터 읽혀 빠지거나,
    //   agy의 step 번호가 대화마다 0부터라 첫 턴이 중복으로 버려진다. 넘어가며 떠난 대화의 아직 읽지 않은 꼬리를 잃는다.
    // 기대값 출처: spec/03 10.3절 '세션 안에서 대화가 바뀔 때', 6.3절 cursor, 8.1절.
    // 경우: 다섯 하니스. 파일 하니스의 새 기록은 옛 위치보다 길다. claude · opencode는 떠난 대화에 끊긴 턴이 남아 있다.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_conversation_is_taken_and_recorded() {
        let r = Rig::start().await;
        let pad = json!({ "type": "x", "pad": "x".repeat(4000) }).to_string() + "\n";
        let lines = |rows: &[Value]| -> String { rows.iter().map(|v| format!("{v}\n")).collect() };
        let claude = |q: &str, end: Value| {
            lines(&[
                json!({ "type": "user", "promptSource": "typed", "uuid": q, "message": { "content": q } }),
                json!({ "type": "assistant", "message": { "stop_reason": end,
                        "content": [{ "type": "text", "text": "답" }] } }),
            ])
        };
        let codex = |q: &str| {
            let message = |role: &str, kind: &str, text: &str| {
                json!({ "type": "response_item", "timestamp": q,
                        "payload": { "type": "message", "role": role, "content": [{ "type": kind, "text": text }] } })
            };
            lines(&[
                message("user", "input_text", q),
                message("assistant", "output_text", "답"),
                json!({ "type": "event_msg", "payload": { "type": "task_complete" } }),
            ])
        };
        let agy = |q: &str| {
            lines(&[
                json!({ "step_index": 0, "type": "USER_INPUT", "source": "USER_EXPLICIT", "content": q }),
                json!({ "step_index": 1, "type": "PLANNER_RESPONSE", "source": "MODEL", "content": "답" }),
            ])
        };
        let end = json!("end_turn");

        for (harness, start, stop, key) in [
            (Harness::Claude, "UserPromptSubmit", "Stop", "session_id"),
            (Harness::Codex, "UserPromptSubmit", "Stop", "session_id"),
            (Harness::Agy, "PreInvocation", "Stop", "conversationId"),
        ] {
            let ws = &format!("w-{harness}");
            let (a, b) = (
                &*uuid::Uuid::new_v4().to_string(),
                &*uuid::Uuid::new_v4().to_string(),
            );
            // codex·agy는 첫 훅이 id를 알려 준다.
            let sid = r.add(ws, harness, (harness == Harness::Claude).then_some(a));
            let turn = |q: &str| match harness {
                Harness::Claude => claude(q, end.clone()),
                Harness::Codex => codex(q),
                _ => agy(q),
            };
            let file = |id: &str| r.dir.path().join(format!("{id}.jsonl"));
            let ev = |id: &str| json!({ key: id, "transcript_path": file(id), "fullyIdle": true });
            std::fs::write(file(a), turn("q1")).unwrap();
            r.hook(ws, &sid, harness, start, ev(a)).await;
            assert_eq!(r.conversation(ws, &sid).as_deref(), Some(a), "{harness}");
            r.hook(ws, &sid, harness, stop, ev(a)).await;
            r.until_users(ws, &["q1"]).await;

            let mut want = vec!["q1"];
            if harness == Harness::Claude {
                // 종료 신호 없이 끊긴 턴.
                let cut = turn("q1") + &claude("q2", Value::Null);
                std::fs::write(file(a), cut).unwrap();
                want.push("q2");
            }
            std::fs::write(file(b), turn("q3") + &pad).unwrap();
            r.hook(ws, &sid, harness, start, ev(b)).await;
            assert_eq!(r.conversation(ws, &sid).as_deref(), Some(b), "{harness}");
            r.hook(ws, &sid, harness, stop, ev(b)).await;
            want.push("q3");
            r.until_users(ws, &want).await;
        }

        let row = |id: &str, kind: &str| match kind {
            "user" => json!({ "id": id, "type": "user", "text": id }),
            "idle" => json!({ "id": id, "type": "idle" }),
            _ => {
                json!({ "id": id, "type": "assistant", "content": [{ "type": "text", "text": "답" }] })
            }
        };
        let hermes = |q: &str| {
            let row = |uid: String, role: &str, text: &str| json!({ "message_uid": uid, "role": role, "content": text, "active": 1 });
            [
                row(q.into(), "user", q),
                row(format!("a-{q}"), "assistant", "답"),
            ]
        };
        for (harness, start, stop) in [
            (
                Harness::Opencode,
                "session.execution.started",
                "session.execution.succeeded",
            ),
            (Harness::Hermes, "pre_llm_call", "on_session_end"),
        ] {
            let ws = &format!("w-{harness}");
            let (a, b) = (format!("ses_{harness}_a"), format!("ses_{harness}_b"));
            let sid = r.add(ws, harness, Some(&a));
            let put = |id: &str, rows: Vec<Value>| {
                r.chats.lock().unwrap().insert(id.to_owned(), rows);
            };
            let ev = |id: &str| json!({ "session_id": id });
            let turn = |q: &str| match harness {
                Harness::Opencode => vec![
                    row(q, "user"),
                    row(&format!("a-{q}"), "assistant"),
                    row(&format!("i-{q}"), "idle"),
                ],
                _ => hermes(q).to_vec(),
            };
            put(&a, turn("q1"));
            r.hook(ws, &sid, harness, start, ev(&a)).await;
            r.hook(ws, &sid, harness, stop, ev(&a)).await;
            r.until_users(ws, &["q1"]).await;

            let mut want = vec!["q1"];
            if harness == Harness::Opencode {
                let cut = [row("q2", "user"), row("a-q2", "assistant")];
                put(&a, [turn("q1"), cut.to_vec()].concat());
                want.push("q2");
            }
            put(&b, turn("q3"));
            r.hook(ws, &sid, harness, start, ev(&b)).await;
            assert_eq!(
                r.conversation(ws, &sid).as_deref(),
                Some(&b[..]),
                "{harness}"
            );
            r.hook(ws, &sid, harness, stop, ev(&b)).await;
            want.push("q3");
            r.until_users(ws, &want).await;
        }
    }
}
