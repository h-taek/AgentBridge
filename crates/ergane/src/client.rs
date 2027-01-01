//! CLI·훅이 core에 요청 하나를 보내고 답을 받는 짧은 연결.

use std::collections::VecDeque;

use ergane_core::CoreError;
use ergane_core::paths::Paths;
use ergane_core::protocol::codec::{LineSplitter, encode_request};
use ergane_core::protocol::{HelloParams, RpcError};
use ergane_platform::ipc::{self, Endpoint, ReadHalf};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug)]
pub enum CallError {
    /// core에 붙지 못했다(core가 떠 있지 않다).
    Connect,
    /// core가 오류로 답했다.
    Rpc(CoreError),
    /// 연결이 중간에 끊겼거나 답을 읽지 못했다.
    Io(String),
}

/// 답 줄 읽기. 16MiB를 넘는 줄은 오류다.
struct Reader {
    rd: ReadHalf,
    splitter: LineSplitter,
    lines: VecDeque<Vec<u8>>,
}

impl Reader {
    async fn next_line(&mut self) -> Result<Vec<u8>, CallError> {
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            if let Some(l) = self.lines.pop_front() {
                return Ok(l);
            }
            let n = self
                .rd
                .read(&mut chunk)
                .await
                .map_err(|e| CallError::Io(e.to_string()))?;
            if n == 0 {
                return Err(CallError::Io("core 연결이 끊겼다".into()));
            }
            let lines = self
                .splitter
                .feed(&chunk[..n])
                .map_err(|_| CallError::Io("core 답이 16MiB를 넘는다".into()))?;
            self.lines.extend(lines);
        }
    }

    async fn reply(&mut self, id: u64) -> Result<Value, CallError> {
        loop {
            let line = self.next_line().await?;
            let v: Value =
                serde_json::from_slice(&line).map_err(|e| CallError::Io(e.to_string()))?;
            if v.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(err) = v.get("error") {
                let e: RpcError = serde_json::from_value(err.clone())
                    .map_err(|e| CallError::Io(e.to_string()))?;
                return Err(CallError::Rpc(e.to_core_error()));
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

/// `hello` 뒤에 요청 하나를 보내고 결과를 받는다.
pub async fn call(
    paths: &Paths,
    hello: &HelloParams,
    method: &str,
    params: Value,
) -> Result<Value, CallError> {
    let connect =
        async { ipc::connect(&Endpoint::find(&paths.core_sock(), &paths.core_json())?).await };
    let stream = connect.await.map_err(|_| CallError::Connect)?;
    let (rd, mut wr) = stream.into_split();
    let mut reader = Reader {
        rd,
        splitter: LineSplitter::new(),
        lines: VecDeque::new(),
    };
    let mut send = async |id: u64, method: &str, params: Value| -> Result<(), CallError> {
        wr.write_all(&encode_request(id, method, &params))
            .await
            .map_err(|e| CallError::Io(e.to_string()))
    };
    send(
        1,
        "hello",
        serde_json::to_value(hello).map_err(|e| CallError::Io(e.to_string()))?,
    )
    .await?;
    reader.reply(1).await?;
    send(2, method, params).await?;
    reader.reply(2).await
}
