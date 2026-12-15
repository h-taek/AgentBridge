//! 통합 시험 도우미: 임시 HOME으로 core 띄우기, host·cli·hook 연결, 환경 정리(plan 2.1절).
#![allow(dead_code)]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::Duration;

use agentbridge_core::protocol::PROTOCOL;
use agentbridge_core::{Core, Registry, VERSION};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

/// 지우는 환경 변수(익스텐션 시험의 `test/setup.ts`와 같은 목록에 하니스 폴더·세션 id 폴백을 더한 것).
pub const CLEARED_ENV: &[&str] =
    &["CODEX_HOME", "CLAUDE_CONFIG_DIR", "CODEX_THREAD_ID", "ANTIGRAVITY_CONVERSATION_ID"];

/// 시험 프로세스의 신원·하니스 폴더 변수를 지운다. 시험을 AgentBridge 세션 안에서 돌려도 사용자의 실제 세션에 닿지 않게 한다.
pub fn clean_env() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let ours: Vec<String> =
            std::env::vars().map(|(k, _)| k).filter(|k| k.starts_with("AGENTBRIDGE_")).collect();
        for k in ours.iter().map(String::as_str).chain(CLEARED_ENV.iter().copied()) {
            // SAFETY: 시험이 core를 띄우기 전, 다른 스레드가 환경을 읽기 전에 한 번만 한다.
            unsafe { std::env::remove_var(k) };
        }
    });
}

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
        clean_env();
        let home = tempfile::Builder::new().prefix("ab").tempdir_in("/tmp").unwrap();
        let core = Core::start_in_process_with(home.path(), false, configure).await.unwrap();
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
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    next_id: u64,
    events: VecDeque<Value>,
    pub host_id: Option<String>,
}

impl Client {
    pub async fn connect(sock: &Path) -> Client {
        let s = UnixStream::connect(sock).await.unwrap();
        let (r, w) = s.into_split();
        Client { reader: BufReader::new(r), writer: w, next_id: 1, events: VecDeque::new(), host_id: None }
    }

    pub async fn send_raw(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.writer.write_all(bytes).await
    }

    /// 다음 줄. 연결이 닫혔으면 `None`.
    pub async fn read_line(&mut self) -> Option<Value> {
        let mut line = String::new();
        match self.reader.read_line(&mut line).await {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(serde_json::from_str(&line).expect("json line")),
        }
    }

    /// 요청을 보내고 같은 id의 답을 받는다. 오류면 `Err(error 객체)`.
    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        let id = self.next_id;
        self.next_id += 1;
        let mut line = serde_json::to_vec(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).unwrap();
        line.push(b'\n');
        self.writer.write_all(&line).await.unwrap();
        self.wait_reply(id).await
    }

    pub async fn wait_reply(&mut self, id: u64) -> Result<Value, Value> {
        loop {
            let v = tokio::time::timeout(Duration::from_secs(10), self.read_line())
                .await
                .expect("답이 10초 안에 오지 않았다")
                .expect("답 전에 연결이 닫혔다");
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                return match v.get("error") {
                    Some(e) => Err(e.clone()),
                    None => Ok(v["result"].clone()),
                };
            }
            if v.get("id").is_none() {
                self.events.push_back(v);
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
        tokio::time::timeout(within, self.read_line()).await.ok().flatten()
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
