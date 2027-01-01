//! Hermes gateway 켜기·접속과 대화 API(spec/03 7.8절).
//!
//! Ergane는 사용자의 Hermes와 같은 gateway를 쓴다. `connected`는 떠 있는 gateway에만 붙고, 켜는 것은 `ensure`뿐이다.
//! 붙은 연결이 있으면 gateway가 스스로 꺼지지 않으므로 `Gateway`는 일이 끝나면 바로 버린다.
//!
//! 없는 대화는 `ErrorKind::NotFound`, 붙지 못한 것과 그 밖의 오류는 `ErrorKind::Failed`다. gateway가 준 사유는 글에 그대로
//! 싣는다. 접속표는 오류와 로그에 넣지 않는다.

mod launch;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ergane_platform::ipc;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Message, http::HeaderValue};

use crate::error::{CoreError, ErrorKind};

pub(crate) use launch::{command, home_env, profile_args};
pub use launch::{ensure, home};

/// 요약용 대화를 가리키는 앞부분. 제목과, 그 대화에 묶은 `ERGANE_WS_SESSION`에 쓴다. 플러그인이 이 대화의 시스템 프롬프트와
/// 도구를 비운다(spec/03 8.3절).
pub const REFINE_PREFIX: &str = "ergane-refine-";

const RUNTIME_PROTOCOL: u64 = 1;
const WS_PROTOCOL: &str = "hermes-gateway-v1";
const TICKET_PREFIX: &str = "hermes-gateway-ticket.";
/// 제어 소켓에 묻고 답을 받는 시한.
const CONTROL_LIMIT: Duration = Duration::from_secs(5);
/// 제어 소켓 답 한 줄의 최대 크기.
const CONTROL_MAX: u64 = 512 * 1024;
const CONNECT_LIMIT: Duration = Duration::from_secs(10);
/// API 요청 하나의 시한.
const REQUEST_LIMIT: Duration = Duration::from_secs(30);
/// 중단한 턴이 멈추기를 기다리는 시한.
const BUSY_WAIT: Duration = Duration::from_secs(3);

/// 새 대화.
pub struct NewChat<'a> {
    /// 같은 값으로 다시 부르면 같은 대화가 온다.
    pub request_id: &'a str,
    /// 이 대화를 열 화면(`tui` · `cli`). 만든 뒤에는 바꿀 수 없다.
    pub source: &'a str,
    pub cwd: &'a Path,
    /// 이 대화의 셸 도구에 고정되는 환경 변수.
    pub env: &'a BTreeMap<String, String>,
    pub title: Option<&'a str>,
    /// 프로바이더와 모델.
    pub model: Option<(&'a str, &'a str)>,
    pub reasoning: Option<&'a str>,
    /// 도구·스킬·승인처럼 사용자 인자로 정한 생성 값.
    pub options: &'a serde_json::Map<String, Value>,
}

/// gateway에 붙은 연결 하나.
pub struct Gateway {
    ws: WebSocketStream<TcpStream>,
    last_id: u64,
}

/// 떠 있는 gateway가 이 Hermes 홈을 맡고 있는가.
enum Found {
    Ready(Endpoint),
    /// 켜지거나 꺼지는 중이다.
    Busy,
    Absent,
}

struct Endpoint {
    /// 접속표를 주는 제어 소켓.
    socket: PathBuf,
    profile_id: String,
    instance_id: String,
    port: u16,
}

/// API가 거절했거나 답을 받지 못했다.
enum Failure {
    /// 읽은 뒤 대화가 바뀌었다.
    Stale,
    /// 턴이 돌거나 막 멈추는 중이라 지금은 바꿀 수 없다.
    Busy(CoreError),
    Other(CoreError),
}

impl From<Failure> for CoreError {
    fn from(failure: Failure) -> CoreError {
        match failure {
            Failure::Stale => CoreError::failed("Hermes 대화가 그 사이 바뀌었다"),
            Failure::Busy(err) | Failure::Other(err) => err,
        }
    }
}

fn unreachable(why: impl std::fmt::Display) -> CoreError {
    CoreError::failed(format!("Hermes gateway에 붙지 못했다: {why}"))
        .with_text("hermes.unreachable", [])
}

/// 떠 있는 gateway에 붙는다. 켜지 않는다.
pub async fn connected(home: &Path) -> Option<Gateway> {
    match find(home).await {
        Ok(Found::Ready(endpoint)) => Gateway::open(&endpoint).await.ok(),
        _ => None,
    }
}

/// 떠 있는 gateway가 플러그인을 다시 읽게 한다. 떠 있지 않으면 아무것도 하지 않는다.
pub async fn reload_plugins(home: &Path) -> Result<(), CoreError> {
    match find(home).await? {
        Found::Ready(endpoint) => control(&endpoint.socket, "reload-plugins", json!({}))
            .await
            .map(drop),
        _ => Ok(()),
    }
}

/// 이 홈을 맡은 gateway를 찾는다. 이름 붙인 프로필은 기본 프로필의 gateway가 대신 맡을 수 있고, 그때 이 홈에는 소켓이
/// 없다.
async fn find(home: &Path) -> Result<Found, CoreError> {
    for control_home in [Some(home), launch::default_of(home)].into_iter().flatten() {
        let Some(socket) = control_socket(control_home) else {
            continue;
        };
        let Ok(about) = control(&socket, "identify", json!({})).await else {
            continue;
        };
        let real = |p: &Path| ergane_platform::path::real(p).unwrap_or_else(|_| p.to_path_buf());
        let served = about["served_profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| {
                p["home"]
                    .as_str()
                    .is_some_and(|h| real(Path::new(h)) == real(home))
            });
        let Some(profile_id) = served.and_then(|p| p["profile_id"].as_str()) else {
            continue;
        };
        if about["runtime_protocol"].as_u64() != Some(RUNTIME_PROTOCOL) {
            return Err(unreachable("이 Hermes 버전의 접속 규약을 모른다"));
        }
        if about["state"] != "ready" {
            return Ok(Found::Busy);
        }
        let port = about["api_origin"]
            .as_str()
            .and_then(|url| url.strip_prefix("http://127.0.0.1:")?.parse().ok());
        let (Some(port), Some(instance_id)) = (port, about["instance_id"].as_str()) else {
            return Err(unreachable("gateway 주소를 읽지 못했다"));
        };
        return Ok(Found::Ready(Endpoint {
            socket,
            profile_id: profile_id.to_owned(),
            instance_id: instance_id.to_owned(),
            port,
        }));
    }
    Ok(Found::Absent)
}

/// 제어 소켓 경로. 홈 경로가 길면 Hermes가 다른 곳에 만들고 그 경로를 `gateway.sock.path`에 적는다.
fn control_socket(home: &Path) -> Option<PathBuf> {
    let direct = home.join("gateway.sock");
    if direct.exists() {
        return Some(direct);
    }
    let pointer = std::fs::read_to_string(home.join("gateway.sock.path")).ok()?;
    Some(PathBuf::from(pointer.trim())).filter(|p| p.is_absolute())
}

/// 제어 소켓에 한 줄을 보내고 한 줄을 받는다.
async fn control(socket: &Path, verb: &str, params: Value) -> Result<Value, CoreError> {
    let work = async {
        let mut stream = ipc::connect(&ipc::Endpoint::named(socket)).await?;
        if !stream.peer_is_me()? {
            return Err(unreachable("제어 소켓의 주인이 다른 사용자다"));
        }
        let request = json!({ "protocol": 1, "id": 1, "verb": verb, "params": params });
        stream.write_all(format!("{request}\n").as_bytes()).await?;
        let mut line = String::new();
        BufReader::new(stream.take(CONTROL_MAX))
            .read_line(&mut line)
            .await?;
        let mut reply: Value = serde_json::from_str(&line)
            .map_err(|_| unreachable(format!("제어 소켓의 {verb} 답을 읽지 못했다")))?;
        if reply["ok"] != true {
            return Err(unreachable(format!("제어 소켓이 {verb}를 거절했다")));
        }
        Ok(reply["result"].take())
    };
    tokio::time::timeout(CONTROL_LIMIT, work)
        .await
        .unwrap_or_else(|_| Err(unreachable("제어 소켓이 시한 안에 답하지 않았다")))
}

impl Gateway {
    async fn open(endpoint: &Endpoint) -> Result<Gateway, CoreError> {
        let params = json!({
            "profile_id": endpoint.profile_id,
            "instance_id": endpoint.instance_id,
            "purpose": "interactive",
        });
        let grant = control(&endpoint.socket, "session-ticket", params).await?;
        let ticket = grant["ticket"]
            .as_str()
            .ok_or_else(|| unreachable("접속표를 받지 못했다"))?;
        let mut request = format!("ws://127.0.0.1:{}/api/ws", endpoint.port)
            .into_client_request()
            .map_err(unreachable)?;
        let protocols = HeaderValue::from_str(&format!("{WS_PROTOCOL}, {TICKET_PREFIX}{ticket}"))
            .map_err(|_| unreachable("접속표 형식이 다르다"))?;
        request
            .headers_mut()
            .insert("Sec-WebSocket-Protocol", protocols);
        // 긴 대화는 한 답이 수십 MB일 수 있다. 같은 기기의 gateway라 크기를 막지 않는다.
        let config = WebSocketConfig::default()
            .max_message_size(None)
            .max_frame_size(None);
        let work = async {
            let stream = TcpStream::connect(("127.0.0.1", endpoint.port)).await?;
            tokio_tungstenite::client_async_with_config(request, stream, Some(config))
                .await
                .map_err(unreachable)
        };
        let (ws, _) = tokio::time::timeout(CONNECT_LIMIT, work)
            .await
            .unwrap_or_else(|_| Err(unreachable("시한 안에 연결되지 않았다")))?;
        Ok(Gateway { ws, last_id: 0 })
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, Failure> {
        use futures_util::{SinkExt, StreamExt};
        self.last_id += 1;
        let id = self.last_id;
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let work = async {
            self.ws
                .send(Message::text(request.to_string()))
                .await
                .map_err(unreachable)?;
            while let Some(message) = self.ws.next().await {
                let Message::Text(text) = message.map_err(unreachable)? else {
                    continue;
                };
                let reply: Value = serde_json::from_str(&text)?;
                // 대화의 진행 알림도 같은 연결로 온다.
                if reply["id"] == id && reply.get("method").is_none() {
                    return Ok(reply);
                }
            }
            Err(unreachable("답을 받기 전에 끊겼다"))
        };
        let mut reply = tokio::time::timeout(REQUEST_LIMIT, work)
            .await
            .unwrap_or_else(|_| Err(unreachable(format!("{method}에 시한 안에 답하지 않았다"))))
            .map_err(Failure::Other)?;
        match reply.get("error") {
            None => Ok(reply["result"].take()),
            Some(error) => Err(refusal(method, error)),
        }
    }

    /// 만든 대화의 id를 준다.
    pub async fn create(&mut self, chat: &NewChat<'_>) -> Result<String, CoreError> {
        let mut params = json!({
            "request_id": chat.request_id,
            "source": chat.source,
            "cwd": ergane_platform::path::native(chat.cwd),
            "client_env": chat.env,
        });
        if let Some(title) = chat.title {
            params["title"] = json!(title);
        }
        if let Some((provider, model)) = chat.model {
            params["provider"] = json!(provider);
            params["model"] = json!(model);
        }
        if let Some(reasoning) = chat.reasoning {
            params["reasoning"] = json!(reasoning);
        }
        for (key, value) in chat.options {
            params[key] = value.clone();
        }
        let made = self.call("session.create", params).await?;
        made["stored_session_id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| CoreError::failed("Hermes 응답 형식이 다르다: session.create"))
    }

    /// 글을 보내고 결과를 물을 번호를 받는다. 턴이 끝나기를 기다리지 않는다.
    pub async fn prompt(&mut self, id: &str, text: &str) -> Result<String, CoreError> {
        // gateway는 이 연결에서 연 대화에만 글을 받는다.
        self.info(id).await?;
        let submission = uuid::Uuid::new_v4().to_string();
        let params = json!({ "session_id": id, "text": text, "submission_id": submission });
        let sent = self.call("prompt.submit", params).await?;
        sent["admission_id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| CoreError::failed("Hermes 응답 형식이 다르다: prompt.submit"))
    }

    /// 보낸 글의 결과. 끝났으면 `status`가 `terminal`이고 `outcome`이 `completed` · `interrupted` · `failed`다.
    pub async fn receipt(&mut self, id: &str, admission: &str) -> Result<Value, CoreError> {
        let params = json!({ "session_id": id, "admission_id": admission, "include_result": true });
        Ok(self.call("prompt.receipt", params).await?)
    }

    /// 대화 전부(`messages`, `runtime_generation` 등). 압축으로 물러난 줄도 있다.
    pub async fn export(&mut self, id: &str) -> Result<Value, CoreError> {
        let params = json!({ "session_id": id, "format": "json" });
        let file = self.call("session.export", params).await?;
        let chat: Value = serde_json::from_str(file["content"].as_str().unwrap_or_default())?;
        if !chat["messages"].is_array() {
            return Err(CoreError::failed(
                "Hermes 응답 형식이 다르다: session.export",
            ));
        }
        Ok(chat)
    }

    /// 열린 대화들의 `id` · `title` · `status`. 끝난 대화는 `idle`이다.
    pub async fn active(&mut self) -> Result<Vec<Value>, CoreError> {
        let mut list = self.call("session.active_list", json!({})).await?;
        match list["sessions"].take() {
            Value::Array(rows) => Ok(rows),
            _ => Err(CoreError::failed(
                "Hermes 응답 형식이 다르다: session.active_list",
            )),
        }
    }

    /// 쓸 수 있는 프로바이더와 모델.
    pub async fn models(&mut self) -> Result<Vec<Value>, CoreError> {
        let mut options = self.call("model.options", json!({})).await?;
        match options["providers"].take() {
            Value::Array(rows) => Ok(rows),
            _ => Err(CoreError::failed(
                "Hermes 응답 형식이 다르다: model.options",
            )),
        }
    }

    /// 대화 하나의 정보(`info`, `running` 등).
    pub async fn info(&mut self, id: &str) -> Result<Value, CoreError> {
        Ok(self
            .call("session.resume", json!({ "session_id": id }))
            .await?)
    }

    /// 도는 턴을 멈춘다.
    pub async fn interrupt(&mut self, id: &str) -> Result<(), CoreError> {
        self.fenced(id, |now| {
            let params = json!({
                "session_id": id,
                "execution_generation": now["execution_generation"],
            });
            ("session.interrupt", params)
        })
        .await
    }

    pub async fn rename(&mut self, id: &str, title: &str) -> Result<(), CoreError> {
        self.mutate(id, "rename", json!({ "title": title })).await
    }

    pub async fn move_to(&mut self, id: &str, cwd: &Path) -> Result<(), CoreError> {
        self.mutate(
            id,
            "workspace",
            json!({ "cwd": ergane_platform::path::native(cwd) }),
        )
        .await
    }

    pub async fn delete(&mut self, id: &str) -> Result<(), CoreError> {
        self.mutate(id, "delete", json!({})).await
    }

    async fn mutate(&mut self, id: &str, operation: &str, payload: Value) -> Result<(), CoreError> {
        self.fenced(id, |now| {
            let params = json!({
                "session_id": id,
                "request_id": uuid::Uuid::new_v4().to_string(),
                "expected_revision": now["revision"],
                "expected_generation": now["execution_generation"],
                "operation": operation,
                "payload": payload,
            });
            ("session.mutate", params)
        })
        .await
    }

    /// 대화를 읽고, 읽은 때의 번호를 실어 바꾼다. 그 사이 턴이 시작되거나 끝나 거절되면 한 번만 다시 한다. 중단한 턴이 다
    /// 멈추지 않아 거절되면 `BUSY_WAIT`까지 기다린다.
    async fn fenced(
        &mut self,
        id: &str,
        request: impl Fn(&Value) -> (&'static str, Value),
    ) -> Result<(), CoreError> {
        let mut again = true;
        let begun = tokio::time::Instant::now();
        loop {
            let now = self.info(id).await?;
            let (method, params) = request(&now);
            match self.call(method, params).await {
                Err(Failure::Stale) if again => again = false,
                Err(Failure::Busy(_)) if begun.elapsed() < BUSY_WAIT => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                done => return Ok(done.map(drop)?),
            }
        }
    }
}

fn refusal(method: &str, error: &Value) -> Failure {
    let data = &error["data"];
    let message = error["message"].as_str().unwrap_or("request_failed");
    let reason = data["reason"].as_str().unwrap_or(message);
    if matches!(reason, "revision_conflict" | "stale_generation") {
        return Failure::Stale;
    }
    let more: Vec<&str> = ["field", "detail"]
        .iter()
        .filter_map(|key| data[*key].as_str())
        .collect();
    let kind = if reason == "not_found" {
        ErrorKind::NotFound
    } else {
        ErrorKind::Failed
    };
    let text = format!("Hermes {method}: {message} {}", more.join(" "));
    let error = CoreError::new(kind, text.trim_end().to_owned());
    if reason == "session_busy" {
        return Failure::Busy(error);
    }
    Failure::Other(error)
}

#[cfg(test)]
pub(crate) mod tests;
