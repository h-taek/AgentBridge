//! opencode 요약(spec/03 8.3절): 공유 서버에 요약용 대화를 만들어 보내고, 어떻게 끝나든 중단시키고 지운다.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::Value;

use super::{CLOSING_POLL, quota_error};
use crate::adapter::{default_locator, opencode};
use crate::core::Core;
use crate::error::{CoreError, ErrorKind};
use crate::harness::Harness;
use crate::opencode_server::{ModelRef, REFINE_ID_PREFIX, Server};
use crate::protocol::RefineOutcome;

const POLL: Duration = Duration::from_millis(500);
/// 다 쓴 대화를 멈추고 지우는 시한.
/// 로컬 모델은 느려서 다른 하니스(60초)보다 길게 둔다(spec/03 8.3절).
const LIMIT: Duration = Duration::from_secs(300);
const CLEANUP_LIMIT: Duration = Duration::from_secs(5);
/// 제목을 주지 않으면 opencode가 제목을 지으려고 모델을 한 번 더 부른다.
const TITLE: &str = "Ergane 요약";

/// 이 프로세스가 지금 돌리는 요약용 대화.
static RUNNING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

pub(crate) fn is_running() -> bool {
    !RUNNING.lock().expect("refine ids").is_empty()
}

/// `model`이 있으면 그 모델로 돌린다. 없으면 `session`(요약을 일으킨 opencode 대화)이 마지막으로 쓴 모델로, 그것도 없으면
/// 사용자 기본 모델로 돌린다.
pub(super) async fn run(
    core: &Core,
    cwd: &Path,
    prompt: &str,
    session: Option<&str>,
    model: Option<&str>,
) -> Result<String, RefineOutcome> {
    let harness = Harness::Opencode;
    let server = opencode::attach(core, default_locator().as_ref())
        .await
        .map_err(|err| {
            tracing::warn!(%harness, %err, "정제에 쓸 서버에 붙지 못했다");
            RefineOutcome::Unavailable
        })?;
    let model = match (opencode::model_ref(model, None), session) {
        (Some(model), _) => Some(model),
        (None, Some(id)) => server.last_model(id).await.unwrap_or_default(),
        (None, None) => None,
    };
    let out = refine(&server, cwd, model.as_ref(), prompt, LIMIT, &|| {
        core.is_closing()
    })
    .await;
    opencode::stop_later(core);
    out
}

async fn refine(
    server: &Server,
    cwd: &Path,
    model: Option<&ModelRef>,
    prompt: &str,
    limit: Duration,
    closing: &(dyn Fn() -> bool + Sync),
) -> Result<String, RefineOutcome> {
    let harness = Harness::Opencode;
    let id = format!("{REFINE_ID_PREFIX}{}", uuid::Uuid::new_v4().simple());
    RUNNING.lock().expect("refine ids").insert(id.clone());
    let work = async {
        server.create(&id, cwd, model, Some(TITLE)).await?;
        server.prompt(&id, prompt, &[]).await?;
        loop {
            let read = server.records(&id, None).await?;
            if !read.done.is_empty() {
                return Ok::<_, CoreError>(read.done);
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
            Ok(Ok(rows)) => answer(&rows),
            Ok(Err(err)) => {
                tracing::warn!(%harness, %err, "정제 실행 실패");
                Err(RefineOutcome::SpawnError)
            }
            Err(_) => {
                tracing::warn!(%harness, reason = "시한 60초 초과", "정제 실행 실패");
                Err(RefineOutcome::SpawnError)
            }
        },
        () = watch_closing => {
            tracing::info!(%harness, "core가 내려가 정제를 멈췄다");
            Err(RefineOutcome::SpawnError)
        }
    };
    discard(server, &id).await;
    RUNNING.lock().expect("refine ids").remove(&id);
    result
}

/// 끝난 턴의 답변 글. 오류로 끝났으면 사유를 남기고 실패다.
fn answer(rows: &[Value]) -> Result<String, RefineOutcome> {
    let end = rows.last().expect("끝난 턴에는 idle 줄이 있다");
    if end["outcome"] != "succeeded" {
        let error = end["error"].to_string();
        let quota = quota_error(&error);
        tracing::warn!(harness = %Harness::Opencode, outcome = %end["outcome"], error, "정제 실행 실패");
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

/// 중단시키고 지운다. 지우지 못하면 다음 core가 `sweep`으로 지운다.
async fn discard(server: &Server, id: &str) {
    let work = async {
        let _ = server.interrupt(id).await;
        server.delete(id).await
    };
    match tokio::time::timeout(CLEANUP_LIMIT, work).await {
        Ok(Ok(())) => {}
        Ok(Err(err)) if err.kind == ErrorKind::NotFound => {}
        Ok(Err(err)) => tracing::warn!("요약용 opencode 대화를 지우지 못했다({id}): {err}"),
        Err(_) => tracing::warn!("요약용 opencode 대화 삭제가 시한을 넘겼다({id})"),
    }
}

/// 앞 core가 요약 도중 꺼져 남긴 요약용 대화를 지운다.
pub(crate) async fn sweep(server: &Server) -> Result<(), CoreError> {
    for id in server.session_ids().await? {
        let ours =
            id.starts_with(REFINE_ID_PREFIX) && !RUNNING.lock().expect("refine ids").contains(&id);
        if ours {
            discard(server, &id).await;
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
        let limit = Duration::from_millis(300);
        let out = refine(&server, Path::new("/p"), None, "요약해", limit, &|| {
            false
        })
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
        sweep(&server).await.unwrap();
        assert_eq!(*fake.sessions.lock().unwrap(), ["ses_mine", running]);
    }
}
