//! 서버를 쓰는 하니스(opencode · hermes)의 요약(spec/03 8.3절): 서버에 요약용 대화를 만들어 보내고, 어떻게 끝나든
//! 중단시키고 지운다.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::Value;

use super::{CLOSING_POLL, home, quota_error};
use crate::adapter::{HarnessLocator, default_locator, hermes, opencode};
use crate::chat_server::{ChatServer, ServerKey};
use crate::core::Core;
use crate::error::{CoreError, ErrorKind};
use crate::harness::Harness;
use crate::hermes_gateway::{Gateway, NewChat, REFINE_PREFIX};
use crate::opencode_server::{ModelRef, REFINE_ID_PREFIX, Server};
use crate::protocol::RefineOutcome;
use crate::types::SessionMeta;

const POLL: Duration = Duration::from_millis(500);
/// 로컬 모델은 느려서 다른 하니스(60초)보다 길게 둔다(spec/03 8.3절).
const LIMIT: Duration = Duration::from_secs(300);
/// 다 쓴 대화를 멈추고 지우는 시한.
const CLEANUP_LIMIT: Duration = Duration::from_secs(5);
/// 제목을 주지 않으면 opencode가 제목을 지으려고 모델을 한 번 더 부른다.
const TITLE: &str = "Ergane 요약";

/// 이 프로세스가 지금 돌리는 요약용 대화의 이름. opencode는 대화 id이고 hermes는 제목이다.
static RUNNING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

fn is_running(prefix: &str) -> bool {
    let names = RUNNING.lock().expect("refine names");
    names.iter().any(|name| name.starts_with(prefix))
}

pub(crate) fn opencode_running() -> bool {
    is_running(REFINE_ID_PREFIX)
}

/// core가 내려간다. 도는 요약은 그것을 보고 스스로 멈춘다. 그 대화를 지우고 codex 로그인 사본이 사라질 때까지 기다린다.
pub(crate) async fn wait_closed() {
    let done = async {
        while is_running("") || home::copies() > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let _ = tokio::time::timeout(CLEANUP_LIMIT, done).await;
}

/// 요약을 일으킨 대화.
#[derive(Debug, Clone)]
pub(crate) struct SourceChat {
    pub server: ServerKey,
    pub id: String,
}

impl SourceChat {
    pub fn of(meta: &SessionMeta) -> Option<SourceChat> {
        Some(SourceChat {
            server: ServerKey::of(meta)?,
            id: meta.model_session_id.clone()?,
        })
    }
}

/// `model`이 있으면 그 모델로 돌린다. 없으면 `source`가 마지막으로 쓴 모델로, 그것도 없으면 사용자 기본 모델로 돌린다.
pub(super) async fn run(
    core: &Core,
    harness: Harness,
    cwd: &Path,
    prompt: &str,
    source: Option<&SourceChat>,
    model: Option<&str>,
) -> Result<String, RefineOutcome> {
    let mut server = attach(core, harness, default_locator().as_ref(), source)
        .await
        .map_err(|err| {
            tracing::warn!(%harness, %err, "정제에 쓸 서버에 붙지 못했다");
            RefineOutcome::Unavailable
        })?;
    let model = match (opencode::model_ref(model, None), source) {
        (Some(model), _) => Some(model),
        (None, Some(chat)) => server.last_model(&chat.id).await.unwrap_or_default(),
        (None, None) => None,
    };
    let out = refine(&mut server, cwd, model.as_ref(), prompt, LIMIT, &|| {
        core.is_closing()
    })
    .await;
    if harness == Harness::Opencode {
        opencode::stop_later(core);
    }
    out
}

async fn attach(
    core: &Core,
    harness: Harness,
    locator: &dyn HarnessLocator,
    source: Option<&SourceChat>,
) -> Result<ChatServer, CoreError> {
    if harness == Harness::Opencode {
        return opencode::attach(core, locator)
            .await
            .map(ChatServer::Opencode);
    }
    let home = source.and_then(|chat| chat.server.hermes_home.as_deref());
    hermes::attach_for_refine(core, locator, home)
        .await
        .map(|gateway| ChatServer::Hermes(Box::new(gateway)))
}

async fn refine(
    server: &mut ChatServer,
    cwd: &Path,
    model: Option<&ModelRef>,
    prompt: &str,
    limit: Duration,
    closing: &(dyn Fn() -> bool + Sync),
) -> Result<String, RefineOutcome> {
    let harness = server.harness();
    let mark = uuid::Uuid::new_v4().simple();
    let name = match harness {
        Harness::Hermes => format!("{REFINE_PREFIX}{mark}"),
        _ => format!("{REFINE_ID_PREFIX}{mark}"),
    };
    RUNNING.lock().expect("refine names").insert(name.clone());
    let mut made = None;
    let work = async {
        let id = create(server, &name, cwd, model).await?;
        made = Some(id.clone());
        let sent = server.prompt(&id, prompt).await?;
        loop {
            if let Some(rows) = server.answer(&id, sent.as_deref()).await? {
                return Ok::<_, CoreError>(rows);
            }
            tokio::time::sleep(POLL).await;
        }
    };
    let watch_closing = async {
        while !closing() {
            tokio::time::sleep(CLOSING_POLL).await;
        }
    };
    let result = tokio::select! {
        done = tokio::time::timeout(limit, work) => match done {
            Ok(Ok(rows)) => answer(harness, &rows),
            Ok(Err(err)) => {
                tracing::warn!(%harness, %err, "정제 실행 실패");
                Err(RefineOutcome::SpawnError)
            }
            Err(_) => {
                tracing::warn!(%harness, reason = "시한 초과", "정제 실행 실패");
                Err(RefineOutcome::SpawnError)
            }
        },
        () = watch_closing => {
            tracing::info!(%harness, "core가 내려가 정제를 멈췄다");
            Err(RefineOutcome::SpawnError)
        }
    };
    if let Some(id) = made {
        discard(server, &id).await;
    }
    RUNNING.lock().expect("refine names").remove(&name);
    result
}

/// 요약용 대화를 만들고 id를 준다.
async fn create(
    server: &mut ChatServer,
    name: &str,
    cwd: &Path,
    model: Option<&ModelRef>,
) -> Result<String, CoreError> {
    match server {
        ChatServer::Opencode(server) => {
            server.create(name, cwd, model, Some(TITLE)).await?;
            Ok(name.to_owned())
        }
        ChatServer::Hermes(gateway) => {
            // 플러그인이 이 값을 보고 시스템 프롬프트와 도구를 비운다.
            let env = BTreeMap::from([("ERGANE_WS_SESSION".to_owned(), name.to_owned())]);
            let chat = NewChat {
                request_id: name,
                source: "cli",
                cwd,
                env: &env,
                title: Some(name),
                model: model.map(|m| (m.provider.as_str(), m.id.as_str())),
                reasoning: model.and_then(|m| m.variant.as_deref()),
                options: &Default::default(),
            };
            gateway.create(&chat).await
        }
    }
}

/// 끝난 턴의 답변 글. 오류로 끝났으면 사유를 남기고 실패다.
fn answer(harness: Harness, rows: &[Value]) -> Result<String, RefineOutcome> {
    let end = rows.last().expect("끝난 턴에는 idle 줄이 있다");
    if end["outcome"] != "succeeded" {
        let error = end["error"].to_string();
        let quota = quota_error(&error);
        tracing::warn!(%harness, outcome = %end["outcome"], error, "정제 실행 실패");
        return Err(if quota {
            RefineOutcome::Quota
        } else {
            RefineOutcome::SpawnError
        });
    }
    Ok(rows
        .iter()
        .filter(|row| row["type"] == "assistant")
        .flat_map(|row| row["content"].as_array().into_iter().flatten())
        .filter(|part| part["type"] == "text")
        .filter_map(|part| part["text"].as_str())
        .collect())
}

/// 중단시키고 지운다. 지우지 못하면 다음 core가 지운다.
async fn discard(server: &mut ChatServer, id: &str) {
    let harness = server.harness();
    let work = async {
        let _ = server.interrupt(id).await;
        server.delete(id).await
    };
    match tokio::time::timeout(CLEANUP_LIMIT, work).await {
        Ok(Ok(())) => {}
        Ok(Err(err)) if err.kind == ErrorKind::NotFound => {}
        Ok(Err(err)) => tracing::warn!(%harness, "요약용 대화를 지우지 못했다({id}): {err}"),
        Err(_) => tracing::warn!(%harness, "요약용 대화 삭제가 시한을 넘겼다({id})"),
    }
}

/// 앞 core가 요약 도중 꺼져 남긴 요약용 대화인가.
fn is_abandoned(name: &str, prefix: &str) -> bool {
    name.starts_with(prefix) && !RUNNING.lock().expect("refine names").contains(name)
}

pub(crate) async fn sweep_opencode(server: Server) -> Result<(), CoreError> {
    let ids = server.session_ids().await?;
    let mut server = ChatServer::Opencode(server);
    for id in ids.iter().filter(|id| is_abandoned(id, REFINE_ID_PREFIX)) {
        discard(&mut server, id).await;
    }
    Ok(())
}

pub(crate) async fn sweep_hermes(gateway: &mut Gateway) -> Result<(), CoreError> {
    for chat in gateway.active().await? {
        let title = chat["title"].as_str().unwrap_or_default();
        if let Some(id) = chat["id"].as_str()
            && is_abandoned(title, REFINE_PREFIX)
        {
            gateway.delete(id).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::extract::{Path as UrlPath, State};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::json;

    use super::*;

    #[derive(Clone, Default)]
    struct Fake {
        /// 서버에 있는 대화.
        sessions: Arc<Mutex<Vec<String>>>,
        /// 프롬프트를 보낸 대화의 기록.
        rows: Arc<Vec<Value>>,
    }

    async fn serve(sessions: &[&str], rows: Vec<Value>) -> (Server, Fake) {
        let fake = Fake {
            sessions: Arc::new(Mutex::new(
                sessions.iter().map(|s| (*s).to_owned()).collect(),
            )),
            rows: Arc::new(rows),
        };
        let app = Router::new()
            .route(
                "/api/session",
                post(
                    |State(f): State<Fake>, Json(body): Json<Value>| async move {
                        let id = body["id"].as_str().unwrap().to_owned();
                        f.sessions.lock().unwrap().push(id);
                        Json(json!({}))
                    },
                )
                .get(|State(f): State<Fake>| async move {
                    let ids = f.sessions.lock().unwrap().clone();
                    let data: Vec<Value> = ids.iter().map(|id| json!({ "id": id })).collect();
                    Json(json!({ "data": data, "cursor": {} }))
                }),
            )
            .route(
                "/api/session/{id}",
                axum::routing::delete(
                    |State(f): State<Fake>, UrlPath(id): UrlPath<String>| async move {
                        f.sessions.lock().unwrap().retain(|s| *s != id);
                    },
                ),
            )
            .route(
                "/api/session/{id}/prompt",
                post(|| async { Json(json!({})) }),
            )
            .route("/api/session/{id}/interrupt", post(|| async {}))
            .route(
                "/api/session/{id}/message",
                get(|State(f): State<Fake>| async move {
                    Json(json!({ "data": *f.rows, "cursor": {} }))
                }),
            )
            .with_state(fake.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (Server::at(&url), fake)
    }

    async fn run(rows: Vec<Value>) -> (Result<String, RefineOutcome>, Vec<String>) {
        let (server, fake) = serve(&["ses_mine"], rows).await;
        let mut server = ChatServer::Opencode(server);
        let limit = Duration::from_millis(300);
        let out = refine(
            &mut server,
            Path::new("/p"),
            None,
            "요약해",
            limit,
            &|| false,
        )
        .await;
        let left = fake.sessions.lock().unwrap().clone();
        (out, left)
    }

    // 잡는 결함: 요약이 실패하거나 시한을 넘기면 요약용 대화가 사용자의 대화 목록에 남는다. 오류로 끝난 답을 요약으로 쓴다.
    // 기대값 출처: spec/03 8.3절, research/19의 실제 실패 응답.
    #[tokio::test]
    async fn refine_leaves_no_conversation_however_it_ends() {
        let user = json!({ "type": "user", "text": "요약해" });
        let text = json!({ "type": "assistant", "content": [
            { "type": "reasoning", "text": "생각" }, { "type": "text", "text": "{답}" }] });
        let end = |outcome: &str, error: Value| json!({ "type": "idle", "outcome": outcome, "error": error });
        let limited = json!({ "type": "provider.rate-limit", "message": "slow down" });
        for (rows, want) in [
            (
                vec![user.clone(), text.clone(), end("succeeded", Value::Null)],
                Ok("{답}".to_owned()),
            ),
            (
                vec![user.clone(), text.clone(), end("failed", limited)],
                Err(RefineOutcome::Quota),
            ),
            (vec![user, text], Err(RefineOutcome::SpawnError)),
        ] {
            assert_eq!(run(rows).await, (want, vec!["ses_mine".to_owned()]));
        }
    }

    // 잡는 결함: 앞 core가 남긴 요약용 대화가 계속 남거나, 지우다가 사용자의 대화나 지금 도는 요약까지 지운다.
    // 기대값 출처: spec/03 8.3절.
    #[tokio::test]
    async fn sweep_removes_only_abandoned_refines() {
        let running = "ses_ergrefinerunning";
        RUNNING.lock().unwrap().insert(running.into());
        let (server, fake) = serve(&["ses_mine", "ses_ergrefineold", running], vec![]).await;
        sweep_opencode(server).await.unwrap();
        assert_eq!(*fake.sessions.lock().unwrap(), ["ses_mine", running]);
        // 남기면 이 시험 프로세스의 `wait_closed`가 모두 시한까지 기다린다.
        RUNNING.lock().unwrap().remove(running);
    }
    // 잡는 결함: 앞 core가 남긴 요약용 hermes 대화를 지우다가 사용자의 대화나 지금 도는 요약까지 지운다.
    // 기대값 출처: spec/03 8.3절.
    #[tokio::test]
    async fn sweep_removes_only_abandoned_hermes_refines() {
        let dir = tempfile::tempdir().unwrap();
        let running = "ergane-refine-running";
        RUNNING.lock().unwrap().insert(running.into());
        let answer = move |call: &Value| match call["method"].as_str() {
            Some("session.active_list") => {
                let row = |id: &str, title: &str| json!({ "id": id, "title": title });
                let rows = [
                    row("mine", "내 대화"),
                    row("old", "ergane-refine-old"),
                    row("now", running),
                ];
                json!({ "result": { "sessions": rows } })
            }
            _ => json!({ "result": {} }),
        };
        let socket = dir.path().join("gateway.sock");
        let calls = crate::hermes_gateway::tests::serve(&socket, &[dir.path()], answer).await;
        let mut gateway = crate::hermes_gateway::connected(dir.path()).await.unwrap();
        sweep_hermes(&mut gateway).await.unwrap();
        let calls = calls.lock().unwrap();
        let deleted: Vec<&Value> = calls
            .iter()
            .filter(|c| c["params"]["operation"] == "delete")
            .map(|c| &c["params"]["session_id"])
            .collect();
        assert_eq!(deleted, ["old"]);
        RUNNING.lock().unwrap().remove(running);
    }
}
