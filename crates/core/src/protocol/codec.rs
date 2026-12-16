//! 줄 단위 JSON-RPC 코덱(spec/03 5.1절). 서버와 CLI·훅이 함께 쓴다.
//!
//! - 받기: 바이트를 모아 `\n`에서 자른다(한 번 읽기 = 한 메시지로 가정하지 않는다). 16MiB를 넘는 줄은 오류다.
//! - 보내기: 한 줄이 16MiB를 넘으면 보내지 않는다. 답은 `failed`('답이 너무 크다')로 바꾼다.
//! - 봉투: `jsonrpc`는 `"2.0"`, `id`는 수나 문자열, `method`는 문자열이어야 한다. 우리 요청은 모두 답이 필요하므로
//!   `id`가 없는 요청은 `invalid`로 거절한다.

use serde_json::{Map, Value, json};

use super::{MAX_LINE_BYTES, RpcError};
use crate::error::{CoreError, ErrorKind};

/// 받은 바이트를 줄로 자른다.
#[derive(Default)]
pub struct LineSplitter {
    buf: Vec<u8>,
    scan_from: usize,
}

/// 줄이 상한을 넘었다. 그 연결은 닫는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineTooLong;

impl LineSplitter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 조각을 더하고 끝난 줄들(개행 뺌)을 돌려준다.
    pub fn feed(&mut self, chunk: &[u8]) -> Result<Vec<Vec<u8>>, LineTooLong> {
        self.buf.extend_from_slice(chunk);
        let mut lines = Vec::new();
        while let Some(i) = self.buf[self.scan_from..].iter().position(|b| *b == b'\n') {
            let end = self.scan_from + i;
            let mut line: Vec<u8> = self.buf.drain(..=end).collect();
            self.scan_from = 0;
            line.pop();
            if line.len() > MAX_LINE_BYTES {
                return Err(LineTooLong);
            }
            lines.push(line);
        }
        self.scan_from = self.buf.len();
        if self.buf.len() > MAX_LINE_BYTES {
            return Err(LineTooLong);
        }
        Ok(lines)
    }
}

/// 봉투를 통과한 요청.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: Value,
    pub method: String,
    pub params: Value,
}

/// 오류 답에 되돌려 싣는 id의 상한(바이트). 넘으면 `null`로 답한다(JSON-RPC: id를 알 수 없을 때). 거대한 id를 오류 답에
/// 그대로 실으면 오류 답 자체가 줄 상한을 넘는다.
const MAX_ECHOED_ID_BYTES: usize = 1024;

fn echoable_id(id: &Value) -> Value {
    match id {
        Value::String(s) if s.len() > MAX_ECHOED_ID_BYTES => Value::Null,
        other => other.clone(),
    }
}

/// 봉투 검사 실패: 답에 실을 id와 오류.
pub type Rejected = Box<(Value, RpcError)>;

/// 받은 한 줄을 요청으로 읽는다. 실패하면 답에 실을 (id, 오류)를 돌려준다.
pub fn parse_request(line: &[u8]) -> Result<Request, Rejected> {
    let rej = |id: Value, e: RpcError| Box::new((id, e));
    let msg: Value = serde_json::from_slice(line)
        .map_err(|e| rej(Value::Null, RpcError::parse_error(e.to_string())))?;
    let Value::Object(obj) = msg else {
        return Err(rej(
            Value::Null,
            RpcError::invalid_request("메시지가 객체가 아니다"),
        ));
    };
    let id = match obj.get("id") {
        Some(v @ (Value::Number(_) | Value::String(_))) => Some(v.clone()),
        None => None,
        Some(_) => {
            return Err(rej(
                Value::Null,
                RpcError::invalid_request("id는 수나 문자열이다"),
            ));
        }
    };
    let reply_id = id.as_ref().map_or(Value::Null, echoable_id);
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(rej(
            reply_id,
            RpcError::invalid_request("jsonrpc는 \"2.0\"이다"),
        ));
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return Err(rej(reply_id, RpcError::invalid_request("method가 없다")));
    };
    let Some(id) = id else {
        let e = CoreError::new(
            ErrorKind::Invalid,
            format!("{method}에 id가 없다(모든 요청은 답을 받는다)"),
        );
        return Err(rej(Value::Null, RpcError::from(&e)));
    };
    let params = match obj.get("params") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(p) => p.clone(),
    };
    Ok(Request {
        id,
        method: method.to_owned(),
        params,
    })
}

/// 요청 한 줄(개행 포함).
pub fn encode_request(id: u64, method: &str, params: &Value) -> Vec<u8> {
    let mut line = serde_json::to_vec(
        &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
    )
    .expect("request serializes");
    line.push(b'\n');
    line
}

fn render_reply(id: &Value, r: Result<Value, RpcError>) -> Vec<u8> {
    let v = match r {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
    };
    let mut line = serde_json::to_vec(&v).expect("reply serializes");
    line.push(b'\n');
    line
}

/// 답이 너무 커서 바꾼 오류.
pub fn reply_too_large() -> CoreError {
    CoreError::failed("답이 너무 크다")
}

/// 성공 답 한 줄(개행 포함). 상한을 넘으면 `Err(failed 오류 답 줄)`.
pub fn encode_ok_reply(id: &Value, result: Value) -> Result<Vec<u8>, Vec<u8>> {
    let line = render_reply(id, Ok(result));
    if line.len() > MAX_LINE_BYTES + 1 {
        return Err(render_reply(
            &echoable_id(id),
            Err(RpcError::from(&reply_too_large())),
        ));
    }
    Ok(line)
}

/// 답 한 줄(개행 포함). 상한을 넘는 답은 성공이든 오류든 `failed`로 바꾼다.
pub fn encode_reply(id: &Value, result: Result<Value, RpcError>) -> Vec<u8> {
    match result {
        Ok(v) => encode_ok_reply(id, v).unwrap_or_else(|failed| failed),
        Err(e) => {
            let line = render_reply(id, Err(e));
            if line.len() > MAX_LINE_BYTES + 1 {
                return render_reply(&echoable_id(id), Err(RpcError::from(&reply_too_large())));
            }
            line
        }
    }
}

/// 이벤트 한 줄(개행 포함). 상한을 넘으면 `None`(보내지 않는다).
pub fn encode_event(ev: &super::Event) -> Option<Vec<u8>> {
    let line = ev.to_line();
    (line.len() <= MAX_LINE_BYTES + 1).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 한 번 읽기를 한 메시지로 가정하거나, UTF-8 글자 가운데에서 잘린 조각을 따로 해석한다.
    #[test]
    fn splitter_handles_chunks() {
        let mut s = LineSplitter::new();
        assert_eq!(
            s.feed(b"{\"a\":1}\n{\"b\":2}\n").unwrap(),
            vec![b"{\"a\":1}".to_vec(), b"{\"b\":2}".to_vec()]
        );

        let msg = "{\"t\":\"한글\"}\n".as_bytes();
        let han = msg.windows(3).position(|w| w == "한".as_bytes()).unwrap();
        assert!(s.feed(&msg[..5]).unwrap().is_empty());
        assert!(s.feed(&msg[5..han + 1]).unwrap().is_empty());
        let lines = s.feed(&msg[han + 1..]).unwrap();
        assert_eq!(lines, vec![msg[..msg.len() - 1].to_vec()]);
        assert_eq!(std::str::from_utf8(&lines[0]).unwrap(), "{\"t\":\"한글\"}");
    }

    // 잡는 결함: 개행 없이 끝없이 들어오는 줄을 메모리에 다 쌓는다.
    #[test]
    fn splitter_rejects_over_limit() {
        let mut s = LineSplitter::new();
        assert!(s.feed(&vec![b'a'; MAX_LINE_BYTES]).unwrap().is_empty());
        assert_eq!(s.feed(b"a"), Err(LineTooLong));
    }

    // 잡는 결함: `jsonrpc`가 없거나 `id`가 없는 요청을 분배해, 답 없이 `core.replace` 같은 요청이 실행된다.
    #[test]
    fn envelope_is_checked() {
        let ok = parse_request(br#"{"jsonrpc":"2.0","id":7,"method":"core.ping"}"#).unwrap();
        assert_eq!((ok.id, ok.method.as_str()), (json!(7), "core.ping"));
        let (id, e) = *parse_request(br#"{"id":7,"method":"core.ping"}"#).unwrap_err();
        assert_eq!((id, e.code), (json!(7), -32600));
        let (_, e) = *parse_request(
            br#"{"jsonrpc":"2.0","method":"core.replace","params":{"expectedSessions":0}}"#,
        )
        .unwrap_err();
        assert_eq!(e.data.unwrap().kind, ErrorKind::Invalid);
        let (_, e) =
            *parse_request(br#"{"jsonrpc":"2.0","id":{},"method":"core.ping"}"#).unwrap_err();
        assert_eq!(e.code, -32600);
    }

    // 잡는 결함: 받은 거대한 문자열 id를 오류 답에 그대로 실어 오류 답마저 줄 상한(16MiB)을 넘는다.
    #[test]
    fn huge_id_is_not_echoed_in_error_replies() {
        let id = Value::String("i".repeat(MAX_LINE_BYTES - 200));
        let big = Value::String("x".repeat(MAX_LINE_BYTES));
        let line = encode_reply(&id, Ok(big));
        assert!(line.len() <= MAX_LINE_BYTES + 1, "{}바이트", line.len());
        let v: Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(v["id"], Value::Null);
        assert_eq!(v["error"]["data"]["kind"], "failed");

        let bad = format!(r#"{{"id":"{}","method":"core.ping"}}"#, "i".repeat(5000));
        let (reply_id, e) = *parse_request(bad.as_bytes()).unwrap_err();
        assert_eq!((reply_id, e.code), (Value::Null, -32600));
        // 보통 크기의 id는 그대로 돌려준다.
        let (reply_id, _) = *parse_request(br#"{"id":"abc","method":"core.ping"}"#).unwrap_err();
        assert_eq!(reply_id, json!("abc"));
    }

    // 잡는 결함: 16MiB를 넘는 답을 그대로 보내 화면이 연결을 닫는다.
    #[test]
    fn oversized_reply_becomes_failed() {
        let big = Value::String("x".repeat(MAX_LINE_BYTES));
        let line = encode_reply(&json!(1), Ok(big));
        let v: Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(v["error"]["data"]["kind"], "failed");
        assert_eq!(v["error"]["message"], "답이 너무 크다");
    }

    // 잡는 결함(묶음 A 4): 오류 문구가 큰 오류 답은 상한을 보지 않아 16MiB를 넘는 줄을 보내고 화면이 연결을 닫는다.
    #[test]
    fn oversized_error_reply_becomes_failed() {
        let e = RpcError::from(&CoreError::invalid("x".repeat(MAX_LINE_BYTES)));
        let line = encode_reply(&json!(1), Err(e));
        assert!(line.len() <= MAX_LINE_BYTES + 1, "{}바이트", line.len());
        let v: Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(v["error"]["data"]["kind"], "failed");
        assert_eq!(v["error"]["message"], "답이 너무 크다");
    }
}
