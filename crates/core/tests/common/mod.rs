//! 통합 시험 도우미: 임시 HOME으로 core 띄우기, host·cli·hook 연결.
//! core는 이 프로세스의 환경 변수를 읽지 않는다(`start_in_process`가 빈 환경을 값으로 준다). 전역 환경은 건드리지 않는다.
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ergane_core::protocol::PROTOCOL;
use ergane_core::{Core, Registry, VERSION};
use ergane_platform::ipc::{self, Endpoint, ReadHalf, WriteHalf};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// 임시 HOME(`/tmp` 아래 — 소켓 경로 길이 한도 104바이트 안에 들게)에서 뜬 core.
pub struct TestCore {
    pub home: tempfile::TempDir,
    pub core: Core,
}

impl TestCore {
    pub async fn start() -> TestCore {
        Self::start_with(|_| {}).await
    }

    pub async fn start_with(configure: impl FnOnce(&mut Registry)) -> TestCore {
        let home = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in(ergane_platform::testing::short_tmp())
            .unwrap();
        let core = Core::start_in_process_with(home.path(), false, configure)
            .await
            .unwrap();
        TestCore { home, core }
    }

    pub fn sock(&self) -> PathBuf {
        self.core.paths().core_sock()
    }

    pub fn ws_dir(&self, workspace_id: &str) -> PathBuf {
        self.core.paths().workspace_dir(workspace_id)
    }

    pub async fn host(&self) -> Client {
        let mut c = Client::connect(&self.sock()).await;
        c.hello_host().await.expect("host hello");
        c
    }
}

/// 줄 단위 JSON-RPC 연결. 답을 기다리는 동안 온 이벤트는 쌓아 둔다.
pub struct Client {
    reader: BufReader<ReadHalf>,
    writer: WriteHalf,
    next_id: u64,
    events: VecDeque<Value>,
    /// 기다리는 id보다 먼저 온 답(id → 답 줄).
    replies: HashMap<u64, Value>,
    pub host_id: Option<String>,
}

impl Client {
    pub async fn connect(sock: &Path) -> Client {
        let endpoint = Endpoint::find(sock, &sock.with_file_name("core.json")).unwrap();
        let s = ipc::connect(&endpoint).await.unwrap();
        let (r, w) = s.into_split();
        Client {
            reader: BufReader::new(r),
            writer: w,
            next_id: 1,
            events: VecDeque::new(),
            replies: HashMap::new(),
            host_id: None,
        }
    }

    pub async fn send_raw(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.writer.write_all(bytes).await
    }

    /// 다음 줄. 연결이 닫혔으면 `None`. 개행 없이 끊긴 조각(쓰는 중에 닫힌 줄)도 닫힌 것으로 본다.
    pub async fn read_line(&mut self) -> Option<Value> {
        let mut line = String::new();
        match self.reader.read_line(&mut line).await {
            Ok(0) | Err(_) => None,
            Ok(_) if !line.ends_with('\n') => None,
            Ok(_) => Some(serde_json::from_str(&line).expect("json line")),
        }
    }

    /// 요청을 보내고 같은 id의 답을 받는다. 오류면 `Err(error 객체)`.
    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        let id = self.next_id;
        self.next_id += 1;
        let mut line = serde_json::to_vec(
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        )
        .unwrap();
        line.push(b'\n');
        self.writer.write_all(&line).await.unwrap();
        self.wait_reply(id).await
    }

    /// 같은 id의 답. 답은 보낸 순서와 다르게 올 수 있어 id별로 보관한다.
    pub async fn wait_reply(&mut self, id: u64) -> Result<Value, Value> {
        self.wait_reply_line(id).await.map(|v| v["result"].clone())
    }

    /// 같은 id의 답 줄 전체(봉투 포함). 오류면 `Err(error 객체)`.
    pub async fn wait_reply_line(&mut self, id: u64) -> Result<Value, Value> {
        loop {
            if let Some(v) = self.replies.remove(&id) {
                return match v.get("error") {
                    Some(e) => Err(e.clone()),
                    None => Ok(v),
                };
            }
            let v = tokio::time::timeout(Duration::from_secs(10), self.read_line())
                .await
                .expect("답이 10초 안에 오지 않았다")
                .expect("답 전에 연결이 닫혔다");
            match v.get("id") {
                None => self.events.push_back(v),
                Some(Value::Number(n)) => {
                    self.replies.insert(n.as_u64().unwrap_or(u64::MAX), v);
                }
                Some(_) => {
                    self.replies.insert(u64::MAX, v);
                }
            }
        }
    }

    pub async fn hello(&mut self, params: Value) -> Result<Value, Value> {
        self.request("hello", params).await
    }

    pub async fn hello_host(&mut self) -> Result<Value, Value> {
        let r = self.hello(json!({ "client": "host", "app": "vscode", "version": VERSION, "protocol": PROTOCOL })).await?;
        self.host_id = r["hostId"].as_str().map(str::to_owned);
        Ok(r)
    }

    pub async fn hello_cli(&mut self, ws_dir: &Path, session_id: &str) -> Result<Value, Value> {
        self.hello(json!({
            "client": "cli",
            "version": VERSION,
            "protocol": PROTOCOL,
            "session": { "workspaceDir": ws_dir, "sessionId": session_id },
        }))
        .await
    }

    pub async fn hello_hook(&mut self, ws_dir: &Path, session_id: &str) -> Result<Value, Value> {
        self.hello(json!({
            "client": "hook",
            "version": VERSION,
            "protocol": PROTOCOL,
            "session": { "workspaceDir": ws_dir, "sessionId": session_id },
        }))
        .await
    }

    /// 다음 이벤트(쌓인 것부터). 시한 안에 없으면 `None`.
    pub async fn next_event(&mut self, within: Duration) -> Option<Value> {
        if let Some(v) = self.events.pop_front() {
            return Some(v);
        }
        tokio::time::timeout(within, self.read_line())
            .await
            .ok()
            .flatten()
    }

    /// `methods` 가운데 먼저 온 이벤트의 이름. 두 이벤트의 순서를 볼 때 쓴다.
    pub async fn first_of(&mut self, methods: &[&str], within: Duration) -> Option<String> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            let v = self.next_event(left).await?;
            if let Some(m) = v["method"].as_str().filter(|m| methods.contains(m)) {
                return Some(m.to_owned());
            }
        }
    }

    /// 이름이 `method`인 다음 이벤트.
    pub async fn next_event_named(&mut self, method: &str, within: Duration) -> Option<Value> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            let v = self.next_event(left).await?;
            if v["method"] == method {
                return Some(v);
            }
        }
    }
}

/// 오류 객체의 `data.kind`.
pub fn kind(err: &Value) -> &str {
    err["data"]["kind"].as_str().unwrap_or("")
}
