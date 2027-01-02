//! 하니스별 transcript 리더(순수 함수)와 턴 마감 공통 규칙(spec/03 7.2·8.1절).
//!
//! 리더는 레코드 묶음 + carry(아직 닫히지 않은 턴) → 완료 턴 + 새 carry + `consumed`(미완 턴의 첫 레코드 자리)다.
//! 턴 확정: 하니스별 완료 표시(claude 답변 text가 실린 `end_turn`, codex `task_complete`, agy 종료 신호), 다음 사용자
//! 입력이 오면 직전 미완 턴 강제 기록, 세션 끝에 미완 꼬리 기록(`finalize_carry`). 답변·도구가 모두 없는 턴은 버린다.

use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};
use std::sync::LazyLock;
use std::time::{Duration, UNIX_EPOCH};

use super::js;
use crate::fsutil::iso_from;
use crate::harness::Harness;
use crate::types::{AssistantDetail, TurnRecord, TurnToolCall, turn_cap};

/// 리더가 `TurnRecord`를 채우는 데 쓰는 세션 문맥.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderCtx {
    pub workspace_id: String,
    pub session_id: String,
    /// 읽는 하니스 대화 id.
    pub conversation: String,
    pub detail: AssistantDetail,
    /// 종료 신호가 '이 턴은 온전히 끝났다'고 알려 온 읽기인가. agy만 이것으로 턴을 닫는다.
    pub turn_closed: bool,
}

/// 아직 닫히지 않은 턴.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenTurn {
    /// 결정적 턴 id의 근거(하니스별 고유 키).
    pub source_key: String,
    pub user: String,
    pub started_at: String,
    pub last_at: String,
    pub assistant_parts: Vec<String>,
    pub tool_calls: Vec<TurnToolCall>,
    /// 도구 호출 id → `tool_calls` 자리. 호출과 결과가 다른 읽기에 걸려도 요약을 잇는다(claude·codex).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_by_id: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Carry {
    pub open: Option<OpenTurn>,
    /// 턴 순번(타임스탬프·step이 없는 입력의 턴 id 근거).
    pub turn_index: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConsumeResult {
    pub turns: Vec<TurnRecord>,
    pub carry: Carry,
    /// 완료로 확정된 턴들까지의 레코드 수(= 미완 턴의 첫 레코드 자리). 열린 턴이 없으면 레코드 수.
    pub consumed: usize,
}

/// 하니스별 리더.
pub fn consume(
    harness: Harness,
    records: &[Value],
    carry: Carry,
    ctx: &ReaderCtx,
) -> ConsumeResult {
    match harness {
        Harness::Claude => claude(records, carry, ctx),
        Harness::Codex => codex(records, carry, ctx),
        Harness::Agy => agy(records, carry, ctx),
        Harness::Opencode | Harness::Hermes => served(harness, records, carry, ctx),
    }
}

// ─── 공통 규칙 ───

/// 제어문자(개행·탭 제외)를 지운다. NUL이 기록에 박히면 정제 프롬프트 인자가 거절된다.
pub fn strip_control_chars(s: &str) -> String {
    s.chars()
        .filter(|&c| !matches!(c, '\u{0}'..='\u{8}' | '\u{B}'..='\u{1F}' | '\u{7F}'))
        .collect()
}

/// 상세도별 앞뒤 나눔(UTF-16 단위).
pub fn apply_detail_cap(body: &str, detail: AssistantDetail) -> String {
    let (chars, head, tail) = detail.cap();
    let u: Vec<u16> = body.encode_utf16().collect();
    if u.len() <= chars {
        return body.to_owned();
    }
    format!(
        "{}\n…[truncated]…\n{}",
        js::slice16(&u, 0, head),
        js::slice16(&u, u.len() - tail, u.len())
    )
}

/// 사용자 글 8KB(UTF-8 바이트) 상한. 64 UTF-16 단위씩 줄여 맞춘다(TS와 같은 자리에서 끊는다).
fn apply_user_cap(text: &str) -> String {
    let u: Vec<u16> = text.encode_utf16().collect();
    if js::utf8_len16(&u) <= turn_cap::USER_BYTES {
        return text.to_owned();
    }
    let mut cut = u.len() as i64;
    while cut > 0 && js::utf8_len16(&u[..cut as usize]) > turn_cap::USER_BYTES {
        cut -= 64;
    }
    format!("{}…[truncated]", js::slice16(&u, 0, cut.max(0) as usize))
}

/// 결정적 턴 id(spec/03 7.2절).
pub fn turn_id(harness: Harness, source_key: &str) -> String {
    format!("{}:{source_key}", harness.as_str())
}

/// 도구 인자를 표시용 글로: 문자열은 그대로, 그 밖은 JSON(undefined·null은 `""`). 500자 상한.
fn tool_arg(input: Option<&Value>) -> String {
    let raw = match input {
        Some(Value::String(s)) => s.clone(),
        Some(v) if !v.is_null() => js::stringify(v),
        _ => "\"\"".to_owned(),
    };
    let s = strip_control_chars(&raw);
    if js::len16(&s) > turn_cap::TOOL_ARG_CHARS {
        format!("{}…", js::head16(&s, turn_cap::TOOL_ARG_CHARS))
    } else {
        s
    }
}

/// `String(x ?? 'tool')`.
fn tool_name(v: Option<&Value>) -> String {
    js::present(v).map_or_else(|| "tool".to_owned(), js::string)
}

/// 시각 칸(`x ?? ''`).
fn time_of(v: Option<&Value>) -> String {
    js::present(v).map(js::string).unwrap_or_default()
}

/// 열린 턴을 완성된 `TurnRecord`로.
pub fn finalize_turn(open: &OpenTurn, harness: Harness, ctx: &ReaderCtx) -> TurnRecord {
    let user = apply_user_cap(&strip_control_chars(&open.user));
    let body = apply_detail_cap(
        &strip_control_chars(js::trim(&open.assistant_parts.join("\n"))),
        ctx.detail,
    );
    let or = |a: &str, b: &str| {
        if a.is_empty() {
            b.to_owned()
        } else {
            a.to_owned()
        }
    };
    TurnRecord {
        id: turn_id(harness, &open.source_key),
        workspace_id: ctx.workspace_id.clone(),
        session_id: ctx.session_id.clone(),
        model: harness,
        started_at: or(&open.started_at, &open.last_at),
        completed_at: or(&open.last_at, &open.started_at),
        user_bytes: user.len() as u64,
        user,
        assistant_body_bytes: body.len() as u64,
        assistant_body: body,
        tool_calls: open.tool_calls.clone(),
    }
}

/// 답변 text(공백 제외) 또는 도구 호출이 있는가.
pub fn has_turn_content(open: &OpenTurn) -> bool {
    open.assistant_parts.iter().any(|s| !js::trim(s).is_empty()) || !open.tool_calls.is_empty()
}

/// 세션 끝: carry에 열린 채 남은 턴을 기록한다. 없거나 비었으면 없다.
pub fn finalize_carry(carry: &Carry, harness: Harness, ctx: &ReaderCtx) -> Option<TurnRecord> {
    carry
        .open
        .as_ref()
        .filter(|o| has_turn_content(o))
        .map(|o| finalize_turn(o, harness, ctx))
}

/// 리더 셋이 같이 쓰는 진행 상태.
struct Walk<'a> {
    harness: Harness,
    ctx: &'a ReaderCtx,
    turns: Vec<TurnRecord>,
    open: Option<OpenTurn>,
    turn_index: u64,
    open_start: usize,
}

impl<'a> Walk<'a> {
    fn new(harness: Harness, records: &[Value], carry: Carry, ctx: &'a ReaderCtx) -> Walk<'a> {
        Walk {
            harness,
            ctx,
            turns: vec![],
            open_start: if carry.open.is_some() {
                0
            } else {
                records.len()
            },
            open: carry.open,
            turn_index: carry.turn_index,
        }
    }

    /// 다음 사용자 입력이 왔다: 열린 턴을 (내용이 있으면) 기록하고 새 턴을 연다.
    fn start(&mut self, at: usize, next: OpenTurn) {
        if let Some(open) = self.open.take() {
            if has_turn_content(&open) {
                self.turns
                    .push(finalize_turn(&open, self.harness, self.ctx));
            }
            self.turn_index += 1;
        }
        self.open = Some(next);
        self.open_start = at;
    }

    /// 완료 표시: 열린 턴을 닫는다. `skip_empty`면 빈 턴은 기록하지 않는다.
    fn close(&mut self, skip_empty: bool) {
        if let Some(open) = self.open.take() {
            if !skip_empty || has_turn_content(&open) {
                self.turns
                    .push(finalize_turn(&open, self.harness, self.ctx));
            }
            self.turn_index += 1;
        }
    }

    fn done(self, len: usize) -> ConsumeResult {
        let consumed = if self.open.is_some() {
            self.open_start
        } else {
            len
        };
        ConsumeResult {
            turns: self.turns,
            carry: Carry {
                open: self.open,
                turn_index: self.turn_index,
            },
            consumed,
        }
    }
}

/// 도구 결과 요약(앞 200 UTF-16 단위).
fn summary(s: &str) -> String {
    js::head16(s, 200)
}

/// `tool_call_by_id`에 id → 마지막 도구 호출 자리를 적는다.
fn remember_call(open: &mut OpenTurn, id: &str) {
    let idx = open.tool_calls.len() - 1;
    open.tool_call_by_id
        .get_or_insert_with(Map::new)
        .insert(id.to_owned(), Value::from(idx));
}

fn set_summary(open: &mut OpenTurn, id: &str, text: String) {
    let idx = open
        .tool_call_by_id
        .as_ref()
        .and_then(|m| m.get(id))
        .and_then(Value::as_u64);
    if let Some(call) = idx.and_then(|i| open.tool_calls.get_mut(i as usize)) {
        call.summary = Some(text);
    }
}

// ─── claude ───

/// 사용자가 친 프롬프트의 글. 도는 중에 미리 친 것은 `queued`다(슬래시 명령 본문 · 작업 알림 등은 다른 값이다).
fn claude_prompt(raw: &Value, content: Option<&Value>) -> Option<String> {
    if !matches!(js::get_str(raw, "promptSource"), Some("typed" | "queued")) {
        return None;
    }
    claude_user_text(content?)
}

/// 도는 턴에 끼어든 사용자 글. claude는 사용자 줄이 아니라 첨부로 적는다. 다른 세션이 보낸 글과 작업 알림에는 `humanTurn`이 없다.
fn claude_interjection(raw: &Value) -> Option<String> {
    let a = js::get(raw, "attachment")?;
    let human = js::get(a, "humanTurn") == Some(&Value::Bool(true));
    if js::get_str(a, "type") != Some("queued_command") || !human {
        return None;
    }
    claude_user_text(js::get(a, "prompt")?).filter(|t| !t.is_empty())
}

/// 그림을 붙였거나 미리 친 글은 블록 목록에 든다.
fn claude_user_text(content: &Value) -> Option<String> {
    match content {
        Value::String(text) => Some(text.clone()),
        Value::Array(blocks) => {
            let texts: Vec<&str> = blocks
                .iter()
                .filter(|b| js::get_str(b, "type") == Some("text"))
                .filter_map(|b| js::get_str(b, "text"))
                .collect();
            Some(texts.join("\n"))
        }
        _ => None,
    }
}

fn claude(records: &[Value], carry: Carry, ctx: &ReaderCtx) -> ConsumeResult {
    let mut w = Walk::new(Harness::Claude, records, carry, ctx);
    for (i, raw) in records.iter().enumerate() {
        let msg = js::get(raw, "message");
        let content = msg.and_then(|m| js::get(m, "content"));
        let typ = js::get_str(raw, "type");
        let prompt = if typ == Some("user") {
            claude_prompt(raw, content)
        } else {
            claude_interjection(raw)
        };
        if let Some(text) = prompt {
            // 끼어든 글은 도는 턴의 질문에 잇는다. 기록하지 않는 턴(작업 알림 등)에 끼어들었으면 그 글이 새 질문이다.
            if typ != Some("user")
                && let Some(open) = w.open.as_mut()
            {
                open.user.push_str("\n\n");
                open.user.push_str(&text);
                continue;
            }
            let ts = time_of(js::get(raw, "timestamp"));
            let key = match js::present(js::get(raw, "uuid")) {
                Some(u) => js::string(u),
                None => format!("noid-{ts}"),
            };
            w.start(
                i,
                OpenTurn {
                    source_key: key,
                    user: text,
                    started_at: ts.clone(),
                    last_at: ts,
                    assistant_parts: vec![],
                    tool_calls: vec![],
                    tool_call_by_id: Some(Map::new()),
                },
            );
            continue;
        }
        let Some(open) = w.open.as_mut() else {
            continue;
        };
        let Some(Value::Array(blocks)) = content else {
            continue;
        };
        if typ == Some("assistant") {
            touch(open, raw);
            let mut had_text = false;
            for b in blocks {
                match js::get_str(b, "type") {
                    Some("text") => {
                        if let Some(t) = js::get_str(b, "text") {
                            open.assistant_parts.push(t.to_owned());
                            had_text = true;
                        }
                    }
                    Some("tool_use") => {
                        open.tool_calls.push(TurnToolCall {
                            tool: tool_name(js::get(b, "name")),
                            arg: tool_arg(js::get(b, "input")),
                            summary: None,
                        });
                        if let Some(id) = js::get_str(b, "id") {
                            remember_call(open, id);
                        }
                    }
                    _ => {}
                }
            }
            // claude는 한 메시지를 블록별 레코드로 쪼개 쓰고 stop_reason을 모두에 복제한다. thinking 레코드가 end_turn을
            // 먼저 달고 오므로 답변 text가 실린 레코드의 end_turn에서만 닫는다.
            if msg.and_then(|m| js::get_str(m, "stop_reason")) == Some("end_turn") && had_text {
                w.close(false);
            }
        } else if typ == Some("user") {
            touch(open, raw);
            for b in blocks {
                if js::get_str(b, "type") != Some("tool_result") {
                    continue;
                }
                let Some(id) = js::get_str(b, "tool_use_id") else {
                    continue;
                };
                let text = match js::get(b, "content") {
                    Some(Value::String(s)) => s.clone(),
                    Some(v) if !v.is_null() => js::stringify(v),
                    _ => "\"\"".to_owned(),
                };
                set_summary(open, id, summary(&text));
            }
        }
    }
    w.done(records.len())
}

/// 레코드의 시각이 참 값이면 마지막 활동 시각으로 둔다.
fn touch(open: &mut OpenTurn, raw: &Value) {
    let ts = js::get(raw, "timestamp");
    if js::truthy(ts) {
        open.last_at = time_of(ts);
    }
}

// ─── codex ───

/// 사용자 입력이 아닌 user 메시지: 주입 문맥, 인터럽트 표시.
const CODEX_NON_USER_PREFIXES: [&str; 4] = [
    "<environment_context>",
    "<ergane-context",
    crate::legacy::names::CONTEXT_TAG,
    "<turn_aborted>",
];

/// 메시지의 글. 붙인 그림은 `<image name=… path=…>`와 `</image>` 글이 `input_image`를 앞뒤로 감싸 적힌다(0.180.0 실측). 그
/// 둘은 사용자가 쓴 글이 아니라 뺀다.
fn codex_text(p: &Value) -> String {
    let Some(Value::Array(parts)) = js::get(p, "content") else {
        return String::new();
    };
    let text = |i: usize| time_of(parts.get(i).and_then(|c| js::get(c, "text")));
    // `i`부터 셋이 여는 글 · 그림 · 닫는 글인가.
    let wraps = |i: usize| {
        parts.get(i + 1).and_then(|c| js::get_str(c, "type")) == Some("input_image")
            && text(i).starts_with("<image name=")
            && text(i + 2) == "</image>"
    };
    (0..parts.len())
        .filter(|&i| !(wraps(i) || i >= 2 && wraps(i - 2)))
        .map(text)
        .collect()
}

fn codex(records: &[Value], carry: Carry, ctx: &ReaderCtx) -> ConsumeResult {
    let mut w = Walk::new(Harness::Codex, records, carry, ctx);
    for (i, raw) in records.iter().enumerate() {
        let payload = js::get(raw, "payload");
        if !js::truthy(payload) {
            continue;
        }
        let p = payload.expect("truthy");
        let ptype = js::get_str(p, "type");
        if js::get_str(raw, "type") == Some("event_msg") && ptype == Some("task_complete") {
            w.close(true);
            continue;
        }
        let is_message = ptype == Some("message");
        let role = js::get_str(p, "role");
        if is_message && role == Some("user") {
            let text = codex_text(p);
            let t = js::trim_start(&text);
            if !CODEX_NON_USER_PREFIXES.iter().any(|m| t.starts_with(m)) {
                let ts_v = js::present(js::get(raw, "timestamp"));
                let key_part = ts_v.map_or_else(|| w.turn_index.to_string(), js::string);
                let ts = time_of(ts_v);
                w.start(
                    i,
                    OpenTurn {
                        source_key: format!("{}#{key_part}", ctx.session_id),
                        user: text,
                        started_at: ts.clone(),
                        last_at: ts,
                        assistant_parts: vec![],
                        tool_calls: vec![],
                        tool_call_by_id: Some(Map::new()),
                    },
                );
                continue;
            }
        }
        let Some(open) = w.open.as_mut() else {
            continue;
        };
        touch(open, raw);
        if is_message && role == Some("assistant") {
            let text: String = match js::get(p, "content") {
                Some(Value::Array(parts)) => parts
                    .iter()
                    .filter(|c| js::get_str(c, "type") == Some("output_text"))
                    .map(|c| time_of(js::get(c, "text")))
                    .collect(),
                _ => String::new(),
            };
            if !text.is_empty() {
                open.assistant_parts.push(text);
            }
        } else if ptype == Some("function_call") {
            // `p.arguments ?? ''`: 없으면 빈 글(JSON `""`이 아니다).
            let args = js::present(js::get(p, "arguments")).cloned();
            let args = args.unwrap_or_else(|| Value::String(String::new()));
            open.tool_calls.push(TurnToolCall {
                tool: tool_name(js::get(p, "name")),
                arg: tool_arg(Some(&args)),
                summary: None,
            });
            let call_id = js::get(p, "call_id");
            if js::truthy(call_id) {
                remember_call(open, &js::string(call_id.expect("truthy")));
            }
        } else if ptype == Some("function_call_output") {
            let call_id = js::get(p, "call_id");
            if js::truthy(call_id)
                && let Some(out) = js::get_str(p, "output")
            {
                set_summary(open, &js::string(call_id.expect("truthy")), summary(out));
            }
        }
    }
    w.done(records.len())
}

// ─── agy ───

static USER_REQUEST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<USER_REQUEST>\s*((?s:.)*?)\s*</USER_REQUEST>").expect("regex"));

/// `<USER_REQUEST>…</USER_REQUEST>` 안의 질문만. 태그가 없으면 원문.
fn agy_user_request(content: &str) -> String {
    let inner = USER_REQUEST
        .captures(content)
        .and_then(|c| c.get(1))
        .map_or(content, |m| m.as_str());
    js::trim(inner).to_owned()
}

// ─── opencode · hermes ───

/// 서버 API가 준 줄. hermes의 것은 `chat_server`가 같은 모양으로 바꿔 준다. 사용자 글은 `user`, 답변과 도구는 `assistant`의 `content`, 턴 끝은 `idle`이다. 하니스가 넣은 줄
/// (`synthetic`·`system`·`skill`·`shell`·`compaction`)과 `reasoning`은 쓰지 않는다.
fn served(harness: Harness, records: &[Value], carry: Carry, ctx: &ReaderCtx) -> ConsumeResult {
    let time = |raw: &Value| {
        raw["time"]["completed"]
            .as_u64()
            .or_else(|| raw["time"]["created"].as_u64())
            .map(|ms| iso_from(UNIX_EPOCH + Duration::from_millis(ms)))
            .unwrap_or_default()
    };
    let mut w = Walk::new(harness, records, carry, ctx);
    for (i, raw) in records.iter().enumerate() {
        match js::get_str(raw, "type") {
            Some("user") => {
                let at = time(raw);
                w.start(
                    i,
                    OpenTurn {
                        source_key: js::get_str(raw, "id").unwrap_or_default().to_owned(),
                        user: js::get_str(raw, "text").unwrap_or_default().to_owned(),
                        started_at: at.clone(),
                        last_at: at,
                        assistant_parts: vec![],
                        tool_calls: vec![],
                        tool_call_by_id: None,
                    },
                );
            }
            Some("assistant") => {
                let Some(open) = w.open.as_mut() else {
                    continue;
                };
                open.last_at = time(raw);
                for part in raw["content"].as_array().into_iter().flatten() {
                    match js::get_str(part, "type") {
                        Some("text") => {
                            if let Some(text) = has_text(js::get(part, "text")) {
                                open.assistant_parts.push(text.to_owned());
                            }
                        }
                        Some("tool") => {
                            let state = &part["state"];
                            let result = state["content"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .find_map(|c| has_text(js::get(c, "text")))
                                .or_else(|| has_text(js::get(&state["error"], "message")));
                            open.tool_calls.push(TurnToolCall {
                                tool: tool_name(js::get(part, "name")),
                                arg: tool_arg(js::get(state, "input")),
                                summary: result.map(summary),
                            });
                        }
                        _ => {}
                    }
                }
            }
            Some("idle") => w.close(true),
            _ => {}
        }
    }
    w.done(records.len())
}

fn has_text(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
        .filter(|s| !js::trim(s).is_empty())
}

fn agy(records: &[Value], carry: Carry, ctx: &ReaderCtx) -> ConsumeResult {
    let mut w = Walk::new(Harness::Agy, records, carry, ctx);
    for (i, raw) in records.iter().enumerate() {
        let typ = js::get_str(raw, "type");
        let source = js::get_str(raw, "source");
        let at = time_of(js::get(raw, "created_at"));
        if typ == Some("USER_INPUT") && source == Some("USER_EXPLICIT") {
            // step 번호는 대화마다 0부터라 턴 id의 세션 자리에 대화 id를 둔다(`/clear` 뒤 첫 턴이 중복으로 버려지지 않게).
            let step = js::present(js::get(raw, "step_index"))
                .map_or_else(|| w.turn_index.to_string(), js::string);
            let content = js::get_str(raw, "content").unwrap_or_default();
            w.start(
                i,
                OpenTurn {
                    source_key: format!("{}#{step}", ctx.conversation),
                    user: agy_user_request(content),
                    started_at: at.clone(),
                    last_at: at,
                    assistant_parts: vec![],
                    tool_calls: vec![],
                    tool_call_by_id: None,
                },
            );
            continue;
        }
        // 주입(CONVERSATION_HISTORY 등).
        if source == Some("SYSTEM") {
            continue;
        }
        let Some(open) = w.open.as_mut() else {
            continue;
        };
        if !at.is_empty() {
            open.last_at = at;
        }
        if typ == Some("PLANNER_RESPONSE") {
            let tools = match js::get(raw, "tool_calls") {
                Some(Value::Array(a)) => a.as_slice(),
                _ => &[],
            };
            if !tools.is_empty() {
                for tc in tools {
                    open.tool_calls.push(TurnToolCall {
                        tool: tool_name(js::get(tc, "name")),
                        arg: tool_arg(js::get(tc, "args")),
                        summary: None,
                    });
                }
            } else if let Some(text) = has_text(js::get(raw, "content")) {
                // 답변 글. 턴을 닫는 것은 종료 신호다.
                open.assistant_parts.push(text.to_owned());
            }
            continue;
        }
        // 도구 결과 레코드(LIST_DIRECTORY 등): 직전 도구 호출의 요약.
        if source == Some("MODEL")
            && let Some(text) = has_text(js::get(raw, "content"))
            && let Some(last) = open.tool_calls.last_mut()
            && last.summary.is_none()
        {
            last.summary = Some(summary(text));
        }
    }
    // 종료 신호가 온 읽기면 닫는다. 내용이 아직 없으면 마지막 레코드가 아직 안 닿았을 수 있어 열어 둔다.
    if ctx.turn_closed && w.open.as_ref().is_some_and(has_turn_content) {
        w.close(false);
    }
    w.done(records.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ctx(detail: AssistantDetail) -> ReaderCtx {
        ReaderCtx {
            workspace_id: "w1".into(),
            session_id: "s1".into(),
            conversation: "s1".into(),
            detail,
            turn_closed: false,
        }
    }

    // 잡는 결함: 하니스가 넣은 글(뒤에서 돈 내장 서브의 결과 등)을 사용자 턴으로 적거나, 생각 과정을 답변에 섞거나, 아직 도는
    //   턴을 끝난 것으로 적거나, 도구 결과를 잃는다.
    // 기대값 출처: opencode 2.5.1의 실제 응답 모양(research/19 10-4), spec/03 8.1절.
    #[test]
    fn opencode_rows_become_turns_only_from_user_text_to_idle() {
        let rows = [
            json!({"id":"m1","type":"user","text":"파일 봐","time":{"created":1798102906384u64}}),
            json!({"id":"m2","type":"assistant","time":{"created":1798102906388u64,"completed":1798102906701u64},"content":[
                {"type":"reasoning","text":"생각"},
                {"type":"tool","name":"shell","state":{"status":"completed","input":{"command":"echo hi"},"content":[{"type":"text","text":"hi\n"}]}}]}),
            json!({"id":"m3","type":"assistant","time":{"created":1798102906707u64,"completed":1798102906744u64},"content":[{"type":"text","text":"봤다"}]}),
            json!({"id":"m4","type":"idle","outcome":"succeeded"}),
            json!({"id":"m5","type":"synthetic","text":"서브 결과"}),
            json!({"id":"m6","type":"assistant","content":[{"type":"text","text":"이어서"}]}),
            json!({"id":"m7","type":"idle","outcome":"succeeded"}),
            json!({"id":"m8","type":"user","text":"도는 중"}),
            json!({"id":"m9","type":"assistant","content":[{"type":"text","text":"반쯤"}]}),
        ];
        let r = consume(
            Harness::Opencode,
            &rows,
            Carry::default(),
            &ctx(AssistantDetail::Full),
        );
        assert_eq!(r.turns.len(), 1);
        let t = &r.turns[0];
        assert_eq!(
            (t.id.as_str(), t.user.as_str(), t.assistant_body.as_str()),
            ("opencode:m1", "파일 봐", "봤다")
        );
        assert_eq!(
            (t.started_at.as_str(), t.completed_at.as_str()),
            ("2026-12-24T09:01:46.384Z", "2026-12-24T09:01:46.744Z")
        );
        assert_eq!(t.tool_calls.len(), 1);
        assert_eq!(
            (
                t.tool_calls[0].arg.as_str(),
                t.tool_calls[0].summary.as_deref()
            ),
            (r#"{"command":"echo hi"}"#, Some("hi\n"))
        );
        assert_eq!(r.consumed, 7, "도는 턴의 첫 줄에서 다시 읽는다");
    }

    // 잡는 결함: 그림을 붙였거나 도는 중에 미리 친 지시를 사용자 글로 보지 않아 그 질문과 답이 통째로 기록에서 빠진다. 도는 턴에
    //   끼어든 사용자 글이 빠지거나, 다른 세션이 보낸 글이 사용자 글로 적힌다.
    // 기대값: 실제 claude 2.1.358 기록의 줄 모양에서 손으로 정한 글.
    #[test]
    fn claude_prompts_with_images_or_queued_start_turns() {
        let prompt = |id: &str, source: &str, content: Value| json!({"type":"user","promptSource":source,"uuid":id,"message":{"role":"user","content":content}});
        let answer = |text: &str| json!({"type":"assistant","message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":text}]}});
        let interject = |human: Value, text: &str| json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","humanTurn":human,"prompt":text}});
        let rows = [
            prompt(
                "u1",
                "typed",
                json!([{"type":"image","source":{}},{"type":"text","text":"버튼이 깨졌어"}]),
            ),
            interject(json!(true), "테스트도 돌려"),
            interject(Value::Null, "다른 세션의 글"),
            answer("고쳤다"),
            prompt("u2", "queued", json!("미리 친 글")),
            answer("했다"),
            prompt("u3", "system", json!("작업 알림")),
            answer("확인했다"),
            prompt("u4", "system", json!("작업 알림")),
            interject(json!(true), "알림 중에 친 글"),
            answer("봤다"),
        ];
        let r = consume(
            Harness::Claude,
            &rows,
            Carry::default(),
            &ctx(AssistantDetail::Full),
        );
        let turns: Vec<_> = r
            .turns
            .iter()
            .map(|t| (t.user.as_str(), t.assistant_body.as_str()))
            .collect();
        assert_eq!(
            turns,
            [
                ("버튼이 깨졌어\n\n테스트도 돌려", "고쳤다"),
                ("미리 친 글", "했다"),
                ("알림 중에 친 글", "봤다"),
            ]
        );
    }

    // 잡는 결함: agy 턴의 시작 · 끝 시각이 비어 대화 기록과 CLI 출력에 언제 한 일인지 나오지 않는다.
    // 기대값: 실제 agy 1.6.7 기록의 `created_at`.
    #[test]
    fn agy_turns_carry_record_times() {
        let rows = [
            json!({"step_index":0,"type":"USER_INPUT","source":"USER_EXPLICIT","created_at":"2027-01-01T17:36:29Z","content":"질문"}),
            json!({"step_index":1,"type":"PLANNER_RESPONSE","source":"MODEL","created_at":"2027-01-01T17:36:50Z","content":"답"}),
        ];
        let closed = ReaderCtx {
            turn_closed: true,
            ..ctx(AssistantDetail::Full)
        };
        let r = consume(Harness::Agy, &rows, Carry::default(), &closed);
        let t = &r.turns[0];
        assert_eq!(
            (t.started_at.as_str(), t.completed_at.as_str()),
            ("2027-01-01T17:36:29Z", "2027-01-01T17:36:50Z")
        );
    }

    // 잡는 결함: 그림을 붙인 codex 턴의 지시에 그림을 감싼 꼬리표가 섞이거나, 그림만 보낸 턴이 빠지거나, 사용자가 쓴
    //   `<image …>` 글이 지워진다.
    // 기대값 출처: codex 0.180.0의 실제 rollout 줄 모양.
    #[test]
    fn codex_image_wrappers_are_not_user_text() {
        let text = |t: &str| json!({ "type": "input_text", "text": t });
        let image = [
            text(r#"<image name=[Image #1] path="/a b.png">"#),
            json!({ "type": "input_image", "image_url": "data:," }),
            text("</image>"),
        ];
        let typed = r#"<image name=[Image #1] path="/a b.png"></image>"#;
        for (content, want) in [
            (
                [&image[..], &image, &[text("first hello")]].concat(),
                "first hello",
            ),
            (image.to_vec(), ""),
            ([&image[..], &[text(typed)]].concat(), typed),
        ] {
            let rows = [
                json!({ "payload": { "type": "message", "role": "user", "content": content } }),
                json!({ "payload": { "type": "message", "role": "assistant",
                        "content": [{ "type": "output_text", "text": "답" }] } }),
                json!({ "type": "event_msg", "payload": { "type": "task_complete" } }),
            ];
            let c = ctx(AssistantDetail::Full);
            let r = consume(Harness::Codex, &rows, Carry::default(), &c);
            let users: Vec<&str> = r.turns.iter().map(|t| t.user.as_str()).collect();
            assert_eq!(users, [want]);
        }
    }

    // 잡는 결함: 상한 경계(정확히 상한이면 그대로, 하나 넘으면 앞뒤 나눔)가 어긋나거나 바이트 상한을 UTF-16으로 센다.
    // 정답 파일의 늘인 입력은 상한을 크게 넘는 쪽만 지난다. 기대값은 spec/03 8.1절 상한에서 손으로 구했다.
    #[test]
    fn caps_at_boundary() {
        let at = "가".repeat(1000);
        assert_eq!(apply_detail_cap(&at, AssistantDetail::Minimal), at);
        let over = format!("{at}나");
        let cut = apply_detail_cap(&over, AssistantDetail::Minimal);
        assert_eq!(
            cut,
            format!(
                "{}\n…[truncated]…\n{}나",
                "가".repeat(800),
                "가".repeat(199)
            )
        );
        // 사용자 글: 한글 3바이트라 2730자(8190바이트)는 그대로, 2731자(8193바이트)는 64단위씩 줄인다.
        assert_eq!(apply_user_cap(&"가".repeat(2730)), "가".repeat(2730));
        assert_eq!(
            apply_user_cap(&"가".repeat(2731)),
            format!("{}…[truncated]", "가".repeat(2731 - 64))
        );
        let c = ctx(AssistantDetail::Full);
        let open = OpenTurn {
            source_key: "k".into(),
            user: "a\u{0}b\r\n\tc".into(),
            started_at: String::new(),
            last_at: "t".into(),
            assistant_parts: vec![" x ".into()],
            tool_calls: vec![],
            tool_call_by_id: None,
        };
        let t = finalize_turn(&open, Harness::Claude, &c);
        assert_eq!((t.user.as_str(), t.started_at.as_str()), ("ab\n\tc", "t"));
        assert_eq!(t.assistant_body, "x");
    }
}
