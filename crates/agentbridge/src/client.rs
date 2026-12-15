//! CLI·훅이 core에 요청 하나를 보내고 답을 받는 짧은 연결.

use std::path::Path;

use agentbridge_core::CoreError;
use agentbridge_core::protocol::{HelloParams, RpcError};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

#[derive(Debug)]
pub enum CallError {
    /// 소켓에 붙지 못했다(core가 떠 있지 않다).
    Connect,
    /// core가 오류로 답했다.
    Rpc(CoreError),
    /// 연결이 중간에 끊겼거나 답을 읽지 못했다.
    Io(String),
}

async fn read_reply(reader: &mut BufReader<tokio::net::unix::OwnedReadHalf>, id: u64) -> Result<Value, CallError> {
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).await.map_err(|e| CallError::Io(e.to_string()))?;
        if n == 0 {
            return Err(CallError::Io("core 연결이 끊겼다".into()));
        }
        let v: Value = serde_json::from_str(&line).map_err(|e| CallError::Io(e.to_string()))?;
        if v.get("id").and_then(Value::as_u64) != Some(id) {
            continue;
        }
        if let Some(err) = v.get("error") {
            let e: RpcError = serde_json::from_value(err.clone()).map_err(|e| CallError::Io(e.to_string()))?;
            return Err(CallError::Rpc(e.to_core_error()));
        }
        return Ok(v.get("result").cloned().unwrap_or(Value::Null));
    }
}

/// `hello` 뒤에 요청 하나를 보내고 결과를 받는다.
pub async fn call(sock: &Path, hello: &HelloParams, method: &str, params: Value) -> Result<Value, CallError> {
    let stream = UnixStream::connect(sock).await.map_err(|_| CallError::Connect)?;
    let (rd, mut wr) = stream.into_split();
    let mut reader = BufReader::new(rd);
    let mut send = async |id: u64, method: &str, params: Value| -> Result<(), CallError> {
        let mut line = serde_json::to_vec(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .map_err(|e| CallError::Io(e.to_string()))?;
        line.push(b'\n');
        wr.write_all(&line).await.map_err(|e| CallError::Io(e.to_string()))
    };
    send(1, "hello", serde_json::to_value(hello).map_err(|e| CallError::Io(e.to_string()))?).await?;
    read_reply(&mut reader, 1).await?;
    send(2, method, params).await?;
    read_reply(&mut reader, 2).await
}
