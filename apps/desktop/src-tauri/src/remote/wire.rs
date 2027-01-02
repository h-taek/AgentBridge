//! `desktop.sock` 규약(spec/03 14.1절)과 부르는 쪽.
//!
//! - 명령 연결: 줄 구분 JSON-RPC. 첫 요청은 `hello`다. 채널을 받는 명령의 이벤트는 그 요청의 `id`를 `stream`으로 달고 온다
//!   (`{ method: "event", params: { stream, event } }`).
//! - 바이트 연결: 첫 줄 요청(`version` · `clientId` 포함), 둘째 줄 답, 그 뒤 바이트.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ergane_shared::relay::{BoxPipe, Mux, To};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};

use crate::error::{AppError, AppResult, IO, UNAVAILABLE};
use crate::service::{Event, Sink};

pub const VERSION_MISMATCH: &str = "version-mismatch";
pub const NOT_ALLOWED: &str = "not-allowed";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub version: String,
    pub client_id: String,
}

#[derive(Debug, Deserialize)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

pub fn reply(id: u64, r: &AppResult<Value>) -> Value {
    match r {
        Ok(v) => json!({ "jsonrpc": "2.0", "id": id, "result": v }),
        Err(e) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32000, "message": e.message, "data": e },
        }),
    }
}

pub fn line(v: &Value) -> Vec<u8> {
    let mut s = v.to_string().into_bytes();
    s.push(b'\n');
    s
}

/// 한 줄을 JSON으로 읽는다. 끝났으면 `None`.
pub async fn read_json(r: &mut (impl AsyncBufReadExt + Unpin)) -> std::io::Result<Option<Value>> {
    let mut buf = Vec::new();
    if r.read_until(b'\n', &mut buf).await? == 0 {
        return Ok(None);
    }
    serde_json::from_slice(&buf)
        .map(Some)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

fn answer(v: &Value) -> AppResult<Value> {
    let Some(e) = v.get("error") else {
        return Ok(v["result"].clone());
    };
    Err(
        serde_json::from_value(e["data"].clone()).unwrap_or_else(|_| {
            AppError::new(UNAVAILABLE, e["message"].as_str().unwrap_or("원격 오류"))
        }),
    )
}

/// 원격 앱의 `desktop.sock`에 새 연결을 여는 방법.
pub trait Door: Sync {
    fn open(&self) -> impl Future<Output = std::io::Result<BoxPipe>> + Send;
}

impl Door for Mux {
    async fn open(&self) -> std::io::Result<BoxPipe> {
        Ok(Box::new(Mux::open(self, To::Desktop)))
    }
}

pub fn gone() -> AppError {
    AppError::new(UNAVAILABLE, "원격 연결이 끊겼다").with_text("remote.disconnected", [])
}

#[derive(Default)]
struct Table {
    closed: bool,
    waiting: HashMap<u64, oneshot::Sender<AppResult<Value>>>,
    streams: HashMap<u64, Sink>,
}

/// 부르는 쪽의 명령 연결 하나. 끊기면 다시 붙지 않는다(새로 만든다).
pub struct Caller {
    next: AtomicU64,
    out: mpsc::UnboundedSender<Vec<u8>>,
    table: Arc<Mutex<Table>>,
    closed: watch::Receiver<bool>,
}

impl Caller {
    pub async fn connect(door: &impl Door, me: &Hello) -> AppResult<Arc<Caller>> {
        let (rd, mut wr) = tokio::io::split(door.open().await?);
        let (out, mut lines) = mpsc::unbounded_channel::<Vec<u8>>();
        let (closing, closed) = watch::channel(false);
        let table: Arc<Mutex<Table>> = Arc::default();
        let t = table.clone();
        tokio::spawn(async move {
            // `Caller`가 사라지면 `lines`가 끝나 연결을 놓는다.
            let write = async {
                while let Some(l) = lines.recv().await {
                    if wr.write_all(&l).await.is_err() {
                        break;
                    }
                }
            };
            let read = async {
                let mut rd = BufReader::new(rd);
                while let Ok(Some(v)) = read_json(&mut rd).await {
                    Self::receive(&t, v);
                }
            };
            tokio::select! {
                () = write => {}
                () = read => {}
            }
            let left = {
                let mut t = t.lock().expect("table");
                t.closed = true;
                t.streams.clear();
                std::mem::take(&mut t.waiting)
            };
            for (_, w) in left {
                let _ = w.send(Err(gone()));
            }
            let _ = closing.send(true);
        });
        let caller = Arc::new(Caller {
            next: AtomicU64::new(1),
            out,
            table,
            closed,
        });
        caller
            .call("hello", serde_json::to_value(me)?, None)
            .await?;
        Ok(caller)
    }

    fn receive(table: &Mutex<Table>, v: Value) {
        if v["method"] == "event" {
            let Some(stream) = v["params"]["stream"].as_u64() else {
                return;
            };
            let sink = table.lock().expect("table").streams.get(&stream).cloned();
            if let Some(sink) = sink
                && !sink(Event::Json(v["params"]["event"].clone()))
            {
                table.lock().expect("table").streams.remove(&stream);
            }
            return;
        }
        let waiting = v["id"]
            .as_u64()
            .and_then(|id| table.lock().expect("table").waiting.remove(&id));
        if let Some(w) = waiting {
            let _ = w.send(answer(&v));
        }
    }

    /// 명령을 부른다. 끊겼거나 답 전에 끊기면 `unavailable`이고, 다시 보내지 않는다.
    pub async fn call(&self, method: &str, params: Value, sink: Option<Sink>) -> AppResult<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut t = self.table.lock().expect("table");
            if t.closed {
                return Err(gone());
            }
            t.waiting.insert(id, tx);
            if let Some(s) = sink {
                t.streams.insert(id, s);
            }
        }
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        self.out.send(line(&request)).map_err(|_| gone())?;
        let r = rx.await.unwrap_or_else(|_| Err(gone()));
        if r.is_err() {
            self.table.lock().expect("table").streams.remove(&id);
        }
        r
    }

    /// 연결이 끊길 때까지 기다린다.
    pub async fn closed(&self) {
        let _ = self.closed.clone().wait_for(|c| *c).await;
    }
}

/// 바이트 연결을 연다. 답과, 이어서 바이트를 주고받을 연결을 돌려준다.
pub async fn open_bytes(
    door: &impl Door,
    me: &Hello,
    method: &str,
    params: Value,
) -> AppResult<(Value, BufReader<BoxPipe>)> {
    let mut s = BufReader::new(door.open().await?);
    let request = json!({
        "version": me.version, "clientId": me.client_id, "method": method, "params": params,
    });
    s.write_all(&line(&request)).await?;
    let v = read_json(&mut s).await?.ok_or_else(gone)?;
    Ok((answer(&v)?, s))
}

/// 파일 하나를 올린다. 받는 쪽이 자리를 옮긴 경로를 돌려준다.
pub async fn upload(
    door: &impl Door,
    me: &Hello,
    params: Value,
    from: impl AsyncRead + Unpin,
) -> AppResult<Value> {
    let size = params["size"].as_u64().unwrap_or_default();
    let (_, mut s) = open_bytes(door, me, "file.write", params).await?;
    // 올리는 사이 파일이 짧아졌으면 받는 쪽이 나머지를 끝없이 기다린다. 연결을 닫아 버리게 한다.
    let mut from = from.take(size);
    if tokio::io::copy(&mut from, &mut s).await? < size {
        return Err(AppError::new(IO, "올리는 사이 파일이 짧아졌다"));
    }
    s.flush().await?;
    answer(&read_json(&mut s).await?.ok_or_else(gone)?)
}

/// 원격 모바일 화면을 받는다. 스트림 번호를 돌려준다. 받는 화면이 사라지면 연결을 닫고, 그러면 원격이 멈춘다.
pub async fn mobile_stream(
    door: &impl Door,
    me: &Hello,
    params: Value,
    sink: Sink,
) -> AppResult<Value> {
    let (id, mut s) = open_bytes(door, me, "mobile.stream", params).await?;
    tokio::spawn(async move {
        while let Ok(len) = s.read_u32().await {
            let mut b = vec![0u8; len as usize];
            if s.read_exact(&mut b).await.is_err() || !sink(Event::Bytes(b.into())) {
                break;
            }
        }
    });
    Ok(id)
}
