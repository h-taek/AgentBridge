//! opencode 공유 서버 켜기·접속과 API 호출(spec/03 7.7절).
//!
//! opencode는 화면과 서버가 다른 프로세스이고, Ergane는 사용자의 opencode와 같은 서버를 쓴다. `connected`는 떠 있는
//! 서버에만 붙고, 켜는 것은 `ensure`뿐이다. 끄는 때는 `adapter::opencode`가 정한다.
//!
//! 없는 대화(404)는 `ErrorKind::NotFound`, 붙지 못한 것과 그 밖의 오류는 `ErrorKind::Failed`다. 삭제 복구가 둘을 가른다.

use std::path::Path;
use std::time::Duration;

use ergane_platform::env::Program;

use reqwest::{Client, Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::env_probe::ShellEnv;
use crate::error::CoreError;
use crate::paths::HomeEnv;
use crate::proc;
use crate::shared_server;

/// API 요청 하나의 시한.
const REQUEST_LIMIT: Duration = Duration::from_secs(10);
/// 프롬프트의 시한. 그 폴더를 처음 쓰면 서버가 프로젝트를 준비한 뒤 답한다.
const PROMPT_LIMIT: Duration = Duration::from_secs(30);
/// 떠 있는지 볼 때의 시한.
const PROBE_LIMIT: Duration = Duration::from_secs(2);
/// `opencode service stop`의 시한.
const STOP_LIMIT: Duration = Duration::from_secs(5);
/// `opencode service start`와 그 뒤 등록 파일이 생길 때까지의 시한.
const START_LIMIT: Duration = Duration::from_secs(20);
/// 대화 기록 한 쪽의 줄 수.
const PAGE: usize = 200;
const MIN_MAJOR: u64 = 2;

/// 요약용 대화의 id 앞부분. 서버 플러그인이 이 대화의 시스템 프롬프트와 도구를 비운다(spec/03 8.3절).
pub const REFINE_ID_PREFIX: &str = "ses_ergrefine";

pub const TOO_OLD: &str = "OpenCode 2 이상이 필요하다";

/// 서버 등록 파일 `~/.local/state/opencode/service.json`. 암호가 들어 있어 `Debug`를 두지 않는다.
#[derive(Deserialize)]
struct Registration {
    url: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    version: String,
    pid: Option<u32>,
}

#[derive(Clone)]
pub struct Server {
    client: Client,
    base: String,
    password: String,
    pid: Option<u32>,
}

/// 만들 대화의 모델. `variant`는 추론 강도다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRef {
    pub provider: String,
    pub id: String,
    pub variant: Option<String>,
}

/// 표지 뒤의 대화 기록.
#[derive(Debug, Default, PartialEq)]
pub struct Records {
    /// 마지막 `idle` 줄까지. 턴이 끝난 부분이다.
    pub done: Vec<Value>,
    /// 마지막 `idle` 뒤. 아직 도는 턴이다.
    pub tail: Vec<Value>,
    /// `done` 끝의 표지. 끝난 턴이 없으면 `None`이고 앞 표지를 그대로 쓴다.
    pub cursor: Option<String>,
}

struct Page {
    rows: Vec<Value>,
    next: Option<String>,
}

fn major(version: &str) -> Option<u64> {
    version
        .trim()
        .trim_start_matches("opencode")
        .trim()
        .trim_start_matches('v')
        .split('.')
        .next()?
        .parse()
        .ok()
}

/// 떠 있는 서버에 붙는다. 켜지 않는다.
pub async fn connected(home: &HomeEnv) -> Option<Server> {
    let text = tokio::fs::read_to_string(home.opencode_state_dir().join("service.json"))
        .await
        .ok()?;
    let reg: Registration = serde_json::from_str(&text).ok()?;
    if major(&reg.version)? < MIN_MAJOR {
        return None;
    }
    let mut server = Server::new(&reg.url, reg.password).ok()?;
    server.pid = reg.pid;
    let probe = server.send(Method::GET, "/api/session", &[("limit", "1")], None);
    tokio::time::timeout(PROBE_LIMIT, probe).await.ok()?.ok()?;
    Some(server)
}

fn command(home: &HomeEnv, exe: &Program, env: &ShellEnv, args: &[&str]) -> Command {
    let mut command = Command::from(exe.command());
    command
        .env_clear()
        .envs(env)
        .current_dir(&home.home)
        .args(args);
    command
}

/// 서버를 끈다. 화면이 붙어 있는지는 보지 않는다.
pub async fn stop(home: &HomeEnv, exe: &Program, env: &ShellEnv) -> Result<(), CoreError> {
    let mut stop = command(home, exe, env, &["service", "stop"]);
    let out = proc::capture(&mut stop, STOP_LIMIT).await?;
    if out.status.success() {
        return Ok(());
    }
    Err(CoreError::failed(
        String::from_utf8_lossy(&out.stderr).trim().to_owned(),
    ))
}

/// 떠 있으면 붙고, 없으면 켠 뒤 붙는다. `env`에는 세션 신원 변수가 없어야 한다(서버가 모든 대화에 물려준다).
pub async fn ensure(home: &HomeEnv, exe: &Program, env: &ShellEnv) -> Result<Server, CoreError> {
    if let Some(server) = connected(home).await {
        return Ok(server);
    }
    let command = |args: &[&str]| command(home, exe, env, args);
    let version = proc::capture(&mut command(&["--version"]), START_LIMIT).await?;
    if major(&String::from_utf8_lossy(&version.stdout)).is_none_or(|v| v < MIN_MAJOR) {
        return Err(CoreError::failed(TOO_OLD).with_text("opencode.too-old", []));
    }
    let begun = tokio::time::Instant::now();
    let out = proc::capture(&mut command(&["service", "start"]), START_LIMIT).await?;
    if !out.status.success() {
        return Err(CoreError::failed(format!(
            "opencode 서버를 켜지 못했다: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
        .with_text("opencode.unreachable", []));
    }
    while begun.elapsed() < START_LIMIT {
        if let Some(server) = connected(home).await {
            return Ok(server);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(CoreError::failed("opencode 서버에 붙지 못했다").with_text("opencode.unreachable", []))
}

impl Server {
    #[cfg(test)]
    pub(crate) fn at(url: &str) -> Server {
        Server::new(url, String::new()).unwrap()
    }

    fn new(url: &str, password: String) -> Result<Server, CoreError> {
        let client = Client::builder()
            // 같은 기기의 서버다. 사용자의 프록시 설정을 타지 않는다.
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| CoreError::failed("opencode HTTP 클라이언트를 만들지 못했다"))?;
        Ok(Server {
            client,
            base: url.trim_end_matches('/').to_owned(),
            password,
            pid: None,
        })
    }

    /// 붙은 화면도 도는 대화도 없다. 알아내지 못하면 거짓이다.
    pub async fn is_unused(&self) -> bool {
        let port = reqwest::Url::parse(&self.base).ok().and_then(|u| u.port());
        let (Some(pid), Some(port)) = (self.pid, port) else {
            return false;
        };
        let active = self
            .send(Method::GET, "/api/session/active", &[], None)
            .await;
        let idle = active.is_ok_and(|v| v["data"].as_object().is_some_and(|m| m.is_empty()));
        idle && shared_server::has_clients(pid, port).await == Some(false)
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Value, CoreError> {
        let mut url = reqwest::Url::parse(&format!("{}{path}", self.base))
            .map_err(|_| CoreError::failed("opencode 서버 주소가 올바르지 않다"))?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let mut request = self
            .client
            .request(method, url)
            .timeout(if path.ends_with("/prompt") {
                PROMPT_LIMIT
            } else {
                REQUEST_LIMIT
            })
            .basic_auth("opencode", Some(&self.password));
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(serde_json::to_vec(body)?);
        }
        let response = request.send().await.map_err(unreachable)?;
        let status = response.status();
        let bytes = response.bytes().await.map_err(unreachable)?;
        if status.is_success() {
            if bytes.is_empty() {
                return Ok(Value::Null);
            }
            return Ok(serde_json::from_slice(&bytes)?);
        }
        let message = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| v["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("opencode 서버 오류 {status}"));
        Err(if status == StatusCode::NOT_FOUND {
            CoreError::not_found(message)
        } else {
            CoreError::failed(message)
        })
    }

    fn session(id: &str, rest: &str) -> String {
        format!("/api/session/{id}{rest}")
    }

    pub async fn create(
        &self,
        id: &str,
        directory: &Path,
        model: Option<&ModelRef>,
        title: Option<&str>,
    ) -> Result<(), CoreError> {
        let mut body = json!({ "id": id, "location": { "directory": ergane_platform::path::native(directory) } });
        if let Some(m) = model {
            body["model"] = json!({ "providerID": m.provider, "id": m.id });
            if let Some(variant) = &m.variant {
                body["model"]["variant"] = json!(variant);
            }
        }
        if let Some(title) = title {
            body["title"] = json!(title);
        }
        self.send(Method::POST, "/api/session", &[], Some(&body))
            .await
            .map(drop)
    }

    /// `files`는 내용까지 실을 파일의 `file://` 주소다.
    pub async fn prompt(&self, id: &str, text: &str, files: &[String]) -> Result<(), CoreError> {
        let mut body = json!({ "text": text });
        if !files.is_empty() {
            body["files"] = files.iter().map(|uri| json!({ "uri": uri })).collect();
        }
        self.send(
            Method::POST,
            &Self::session(id, "/prompt"),
            &[],
            Some(&body),
        )
        .await
        .map(drop)
    }

    pub async fn interrupt(&self, id: &str) -> Result<(), CoreError> {
        self.send(Method::POST, &Self::session(id, "/interrupt"), &[], None)
            .await
            .map(drop)
    }

    /// 대화 하나의 정보(`title`, `model`, `location` 등).
    pub async fn info(&self, id: &str) -> Result<Value, CoreError> {
        let mut v = self
            .send(Method::GET, &Self::session(id, ""), &[], None)
            .await?;
        Ok(v["data"].take())
    }

    pub async fn rename(&self, id: &str, title: &str) -> Result<(), CoreError> {
        let body = json!({ "title": title });
        self.send(Method::PATCH, &Self::session(id, ""), &[], Some(&body))
            .await
            .map(drop)
    }

    pub async fn move_to(&self, id: &str, directory: &Path) -> Result<(), CoreError> {
        let body = json!({ "directory": ergane_platform::path::native(directory) });
        self.send(Method::POST, &Self::session(id, "/move"), &[], Some(&body))
            .await
            .map(drop)
    }

    pub async fn delete(&self, id: &str) -> Result<(), CoreError> {
        self.send(Method::DELETE, &Self::session(id, ""), &[], None)
            .await
            .map(drop)
    }

    /// 이 대화가 마지막으로 쓴 모델. 답변이 없으면 `None`이다. 대화 정보의 `model`은 만들 때 고른 것만 있다.
    pub async fn last_model(&self, id: &str) -> Result<Option<ModelRef>, CoreError> {
        let query = [("limit", "50"), ("order", "desc")];
        let v = self
            .send(Method::GET, &Self::session(id, "/message"), &query, None)
            .await?;
        Ok(rows(v)?.iter().find_map(|row| {
            let model = row.get("model").filter(|_| row["type"] == "assistant")?;
            Some(ModelRef {
                provider: model["providerID"].as_str()?.to_owned(),
                id: model["id"].as_str()?.to_owned(),
                variant: model["variant"].as_str().map(str::to_owned),
            })
        }))
    }

    /// 서버에 있는 대화 전부의 id.
    pub async fn session_ids(&self) -> Result<Vec<String>, CoreError> {
        let limit = PAGE.to_string();
        let mut out = vec![];
        let mut from: Option<String> = None;
        loop {
            let mut query = vec![("limit", limit.as_str())];
            query.extend(from.as_deref().map(|c| ("cursor", c)));
            let v = self.send(Method::GET, "/api/session", &query, None).await?;
            let next = v["cursor"]["next"].as_str().map(str::to_owned);
            let page = rows(v)?;
            out.extend(
                page.iter()
                    .filter_map(|s| Some(s["id"].as_str()?.to_owned())),
            );
            if page.len() < PAGE || next.is_none() {
                return Ok(out);
            }
            from = next;
        }
    }

    /// 플러그인을 다 올렸다. 설정을 적용하는 것도 플러그인이다.
    pub async fn plugins_loaded(&self) -> Result<bool, CoreError> {
        let v = self.send(Method::GET, "/api/plugin", &[], None).await?;
        Ok(!rows(v)?.is_empty())
    }

    /// 모델 목록. `plugins_loaded` 전에는 비었거나 설정이 적용되기 전의 것이다.
    pub async fn models(&self) -> Result<Vec<Value>, CoreError> {
        let v = self.send(Method::GET, "/api/model", &[], None).await?;
        rows(v)
    }

    async fn page(&self, id: &str, cursor: Option<&str>, limit: usize) -> Result<Page, CoreError> {
        let limit = limit.to_string();
        // 표지에 순서가 들어 있어 표지와 `order`를 함께 주지 않는다.
        let query = match cursor {
            Some(cursor) => [("limit", limit.as_str()), ("cursor", cursor)],
            None => [("limit", limit.as_str()), ("order", "asc")],
        };
        let v = self
            .send(Method::GET, &Self::session(id, "/message"), &query, None)
            .await?;
        let next = v["cursor"]["next"].as_str().map(str::to_owned);
        Ok(Page {
            rows: rows(v)?,
            next,
        })
    }

    /// `cursor` 뒤(없으면 처음부터)의 기록을 끝까지 읽는다.
    pub async fn records(&self, id: &str, cursor: Option<&str>) -> Result<Records, CoreError> {
        let mut out = Records::default();
        let mut from = cursor.map(str::to_owned);
        loop {
            let page = self.page(id, from.as_deref(), PAGE).await?;
            let count = page.rows.len();
            if let Some(last) = page.rows.iter().rposition(|row| row["type"] == "idle") {
                // 서버가 주는 표지는 쪽의 마지막 줄 자리다. `idle`이 쪽 중간이면 거기까지만 다시 받아 그 자리의 표지를 얻는다.
                out.cursor = if last + 1 == count {
                    page.next.clone()
                } else {
                    self.page(id, from.as_deref(), last + 1).await?.next
                };
                out.done.append(&mut out.tail);
                let mut rows = page.rows;
                out.tail = rows.split_off(last + 1);
                out.done.append(&mut rows);
            } else {
                out.tail.extend(page.rows);
            }
            if count < PAGE || page.next.is_none() {
                return Ok(out);
            }
            from = page.next;
        }
    }
}

/// 주소를 빼고 밑의 원인까지 싣는다(`error sending request`만으로는 시한 초과와 끊김을 가를 수 없다).
fn unreachable(err: reqwest::Error) -> CoreError {
    if err.is_timeout() {
        return CoreError::failed("opencode 서버가 시한 안에 답하지 않았다")
            .with_text("opencode.unreachable", []);
    }
    let err = err.without_url();
    let mut text = err.to_string();
    let mut cause = std::error::Error::source(&err);
    while let Some(c) = cause {
        text = format!("{text}: {c}");
        cause = c.source();
    }
    CoreError::failed(format!("opencode 서버에 닿지 못했다: {text}"))
        .with_text("opencode.unreachable", [])
}

fn rows(mut v: Value) -> Result<Vec<Value>, CoreError> {
    match v["data"].take() {
        Value::Array(rows) => Ok(rows),
        _ => Err(CoreError::failed("opencode 서버 응답 형식이 다르다")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, extract::Query, routing::get};
    use std::collections::HashMap;

    /// 줄 종류 목록을 기록으로 내주는 서버. 표지는 실제 서버처럼 그 쪽 마지막 줄의 자리다.
    async fn serve(kinds: Vec<&'static str>) -> Server {
        let app = Router::new().route(
            "/api/session/{id}/message",
            get(move |Query(q): Query<HashMap<String, String>>| async move {
                let from: usize = q.get("cursor").map_or(0, |c| c.parse().unwrap());
                let to = kinds.len().min(from + q["limit"].parse::<usize>().unwrap());
                let data: Vec<Value> = (from..to)
                    .map(|i| json!({ "id": i, "type": kinds[i] }))
                    .collect();
                let next = (to > from).then(|| to.to_string());
                Json(json!({ "data": data, "cursor": { "next": next } }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Server::new(&url, String::new()).unwrap()
    }

    fn ids(rows: &[Value]) -> Vec<u64> {
        rows.iter().map(|r| r["id"].as_u64().unwrap()).collect()
    }

    // 잡는 결함: 표지를 도는 턴의 중간에 두어 그 턴의 앞부분을 다시 읽지 못한다.
    #[tokio::test]
    async fn cursor_stops_at_the_last_finished_turn() {
        let server = serve(vec!["user", "assistant", "idle", "user", "assistant"]).await;
        let read = server.records("s", None).await.unwrap();
        assert_eq!(ids(&read.done), [0, 1, 2]);
        assert_eq!(ids(&read.tail), [3, 4]);
        assert_eq!(read.cursor.as_deref(), Some("3"));

        let again = server.records("s", read.cursor.as_deref()).await.unwrap();
        assert!(again.done.is_empty());
        assert_eq!(ids(&again.tail), [3, 4]);
        assert_eq!(again.cursor, None);
    }

    // 잡는 결함: 한 쪽을 넘는 턴의 앞쪽을 잃는다.
    #[tokio::test]
    async fn a_turn_longer_than_a_page_stays_whole() {
        let mut kinds = vec!["user"];
        kinds.extend(vec!["assistant"; PAGE + 4]);
        kinds.extend(["idle", "user"]);
        let server = serve(kinds).await;
        let read = server.records("s", None).await.unwrap();
        assert_eq!(read.done.len(), PAGE + 6);
        assert_eq!(ids(&read.done)[..2], [0, 1]);
        assert_eq!(ids(&read.tail), [PAGE as u64 + 6]);
        assert_eq!(read.cursor, Some((PAGE + 6).to_string()));
    }
}
