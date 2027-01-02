//! Hermes가 내준 대화를 opencode 기록 줄의 모양으로 바꾼다(spec/03 8.1절).

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::opencode_server::Records;

/// 압축하면서 Hermes가 넣은 요약 글의 앞부분.
const COMPACTION: &str = "[CONTEXT COMPACTION";

/// `cursor`는 마지막으로 끝난 턴의 끝 줄(`message_uid`)이다. 그 줄이 없으면(되돌리기) 처음부터다. `settled`가 아니면 마지막
/// 턴은 아직 도는 것으로 본다.
pub(super) fn records(messages: &[Value], cursor: Option<&str>, settled: bool) -> Records {
    let mut seen = HashSet::new();
    let rows: Vec<&Value> = messages
        .iter()
        // 압축은 남긴 줄을 같은 `message_uid`로 다시 쓴다. 물러난 줄도 아니고 살아 있지도 않으면 되돌려진 줄이다.
        .filter(|m| m["active"] == 1 || m["compacted"] == 1)
        .filter(|m| seen.insert(uid(m)))
        .collect();
    let from = cursor
        .and_then(|c| rows.iter().position(|m| uid(m) == c))
        .map_or(0, |at| at + 1);
    let rows = &rows[from..];
    let end = if settled {
        rows.len()
    } else {
        rows.iter().rposition(|m| opens_turn(m)).unwrap_or(0)
    };
    let (done, tail) = rows.split_at(end);
    Records {
        done: convert(done, rows, true),
        tail: convert(tail, rows, false),
        cursor: done.last().map(|m| uid(m).to_owned()),
    }
}

fn uid(message: &Value) -> &str {
    message["message_uid"].as_str().unwrap_or_default()
}

/// 사용자가 친 글과 하니스가 스스로 넣은 글(내장 서브의 완료 알림 등) 모두 새 턴을 연다. 도는 중에 끼워 넣은 글은 아니다.
fn opens_turn(message: &Value) -> bool {
    message["role"] == "user" && message["display_kind"] != "steer"
}

fn convert(rows: &[&Value], all: &[&Value], closed: bool) -> Vec<Value> {
    let mut out = vec![];
    for (i, m) in rows.iter().enumerate() {
        let time =
            json!({ "created": (m["timestamp"].as_f64().unwrap_or_default() * 1000.0) as u64 });
        let kind = m["display_kind"].as_str().filter(|k| !k.is_empty());
        if opens_turn(m) {
            if i > 0 {
                out.push(idle(&rows[..i]));
            }
            // 하니스가 넣은 글로 연 턴은 기록하지 않는다. 스킬 호출은 사용자가 친 것이고, 친 글은 따로 있다.
            let typed = match kind {
                None => Some(text(&m["content"])),
                Some("skill_invocation") => m["display_metadata"]["display_text"]
                    .as_str()
                    .map(str::to_owned),
                Some(_) => None,
            };
            out.push(match typed {
                Some(typed) => json!({ "type": "user", "id": uid(m), "text": typed, "time": time }),
                None => json!({ "type": "synthetic", "id": uid(m) }),
            });
        } else if m["role"] == "assistant" && kind.is_none() {
            let said = text(&m["content"]);
            let mut content = vec![];
            if !said.starts_with(COMPACTION) {
                content.push(json!({ "type": "text", "text": said }));
            }
            for call in m["tool_calls"].as_array().into_iter().flatten() {
                let result = all
                    .iter()
                    .find(|r| r["role"] == "tool" && r["tool_call_id"] == call["id"])
                    .map(|r| tool_output(&text(&r["content"])));
                content.push(json!({
                    "type": "tool",
                    "name": call["function"]["name"],
                    "state": {
                        "input": call["function"]["arguments"],
                        "content": [{ "type": "text", "text": result }],
                    },
                }));
            }
            out.push(json!({ "type": "assistant", "content": content, "time": time }));
        }
    }
    if closed && !rows.is_empty() {
        out.push(idle(rows));
    }
    out
}

/// 턴의 끝 줄. `rows`의 마지막이 그 턴의 마지막 줄이다.
fn idle(rows: &[&Value]) -> Value {
    match rows.last().and_then(|last| error_of(last)) {
        Some(error) => json!({ "type": "idle", "outcome": "failed", "error": error }),
        None => json!({ "type": "idle", "outcome": "succeeded" }),
    }
}

/// 글이거나 글 조각의 목록이다.
fn text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// 셸 같은 도구의 결과는 `{"output": …, "exit_code": …}` 글로 온다. 출력만 쓴다.
fn tool_output(content: &str) -> String {
    serde_json::from_str::<Value>(content)
        .ok()
        .and_then(|v| v["output"].as_str().map(str::to_owned))
        .filter(|out| !out.is_empty())
        .unwrap_or_else(|| content.to_owned())
}

/// 마지막 턴이 오류로 끝났으면 그 오류. 중단된 턴에도 같은 표시가 붙지만 오류가 없다.
pub(crate) fn failure(messages: &[Value]) -> Option<Value> {
    error_of(messages.iter().rfind(|m| m["active"] == 1)?)
}

fn error_of(message: &Value) -> Option<Value> {
    let error = &message["display_metadata"]["error"];
    (message["display_kind"] == "failed_turn" && !error.is_null()).then(|| error.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;
    use crate::transcript::reader::{Carry, ReaderCtx, consume};
    use crate::types::AssistantDetail;

    fn row(uid: &str, role: &str, content: &str) -> Value {
        json!({ "message_uid": uid, "role": role, "content": content, "active": 1, "compacted": 0, "timestamp": 1798371661.5 })
    }
    fn with(mut row: Value, more: Value) -> Value {
        for (k, v) in more.as_object().unwrap() {
            row[k] = v.clone();
        }
        row
    }
    fn turns(rows: &[Value]) -> Vec<(String, String, String)> {
        let ctx = ReaderCtx {
            conversation: "c1".into(),
            workspace_id: "w".into(),
            session_id: "s".into(),
            detail: AssistantDetail::Full,
            turn_closed: false,
        };
        consume(Harness::Hermes, rows, Carry::default(), &ctx)
            .turns
            .into_iter()
            .map(|t| (t.id, t.user, t.assistant_body))
            .collect()
    }
    fn turn(id: &str, user: &str, answer: &str) -> (String, String, String) {
        (format!("hermes:{id}"), user.into(), answer.into())
    }

    // 잡는 결함: 압축한 대화의 턴이 두 번 기록되거나 압축 요약이 답변에 섞인다. 내장 서브의 완료 알림이 사용자 턴으로 기록된다.
    // 아직 도는 턴을 끝난 것으로 적는다.
    // 기대값 출처: Hermes 0.22.4의 실제 내보내기 모양(research/22 10-2절), spec/03 8.1절.
    #[test]
    fn exported_messages_become_turns_once() {
        let old = |r: Value| with(r, json!({ "active": 0, "compacted": 1 }));
        let mut rows = vec![
            old(row("u1", "user", "하나")),
            old(row("a1", "assistant", "답 하나")),
            old(row("u2", "user", "둘")),
            old(row("a2", "assistant", "답 둘")),
            with(row("gone", "user", "되돌린 글"), json!({ "active": 0 })),
            row(
                "c",
                "assistant",
                "[CONTEXT COMPACTION — REFERENCE ONLY] 요약",
            ),
            row("u2", "user", "둘"),
            row("a2", "assistant", "답 둘"),
            row("u3", "user", "셋"),
            with(
                row("a3", "assistant", ""),
                json!({ "tool_calls": [
                { "id": "call", "function": { "name": "terminal", "arguments": "{\"command\": \"echo hi\"}" } }] }),
            ),
            with(
                row("t3", "tool", r#"{"output": "hi", "exit_code": 0}"#),
                json!({ "tool_call_id": "call" }),
            ),
            row("b3", "assistant", "답 셋"),
            with(
                row("n", "user", "[ASYNC DELEGATION …]"),
                json!({ "display_kind": "async_delegation_complete" }),
            ),
            row("an", "assistant", "서브가 끝났다"),
        ];
        let all = [
            turn("u1", "하나", "답 하나"),
            turn("u2", "둘", "답 둘"),
            turn("u3", "셋", "답 셋"),
        ];
        let read = records(&rows, None, true);
        assert_eq!(turns(&read.done), all);
        assert_eq!((read.cursor.as_deref(), read.tail.len()), (Some("an"), 0));

        rows.push(row("u4", "user", "넷"));
        rows.push(row("a4", "assistant", "반쯤"));
        let read = records(&rows, Some("a2"), false);
        // 압축 요약은 `a2` 뒤에 있고 열린 턴이 없어 버려진다.
        assert_eq!(turns(&read.done), all[2..]);
        assert_eq!(read.cursor.as_deref(), Some("an"));
        assert_eq!(read.tail.len(), 2);

        // 저장한 자리가 되돌려졌으면 처음부터 읽는다.
        assert_eq!(turns(&records(&rows, Some("gone"), true).done).len(), 4);
    }
}
