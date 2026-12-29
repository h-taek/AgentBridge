use std::{
    collections::HashSet,
    path::Path,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    adapter, codex_app_server, core::Core, env_probe, error::CoreError, harness::Harness, proc,
};

const LIMIT: Duration = Duration::from_secs(15);
const AGY_EFFORTS: &[&str] = &["minimal", "low", "medium", "high", "xhigh", "max", "ultra"];

#[derive(Debug, Clone)]
pub struct ListedModel {
    pub id: String,
    pub efforts: Vec<String>,
    pub aliases: Vec<String>,
}

fn strings(values: &Value) -> impl Iterator<Item = &str> {
    values
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn parse_claude(response: &Value) -> Result<Vec<ListedModel>, CoreError> {
    let envelope = &response["response"];
    for value in [response, envelope] {
        if value["subtype"] == "error" {
            return Err(CoreError::failed(
                value["error"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("claude list_models 오류"),
            ));
        }
    }
    let raw = [
        response,
        &envelope["response"]["models"],
        &envelope["models"],
        &response["models"],
    ]
    .into_iter()
    .find_map(Value::as_array)
    .ok_or_else(|| CoreError::failed("claude 응답 형식이 다르다"))?;
    let mut rows: Vec<ListedModel> = Vec::new();
    for item in raw {
        let Some(value) = item["value"]
            .as_str()
            .filter(|s| !s.is_empty() && *s != "default")
        else {
            continue;
        };
        let Some(id) = item["resolvedModel"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| value.starts_with("claude-").then_some(value))
        else {
            continue;
        };
        let alias = (value != id).then(|| value.to_owned());
        if let Some(row) = rows.iter_mut().find(|r| r.id == id) {
            if let Some(alias) = alias
                && !row.aliases.contains(&alias)
            {
                row.aliases.push(alias);
            }
        } else {
            let efforts = if item["supportsEffort"] == true {
                strings(&item["supportedEffortLevels"])
                    .map(str::to_owned)
                    .collect()
            } else {
                Vec::new()
            };
            rows.push(ListedModel {
                id: id.into(),
                efforts,
                aliases: alias.into_iter().collect(),
            });
        }
    }
    Ok(rows)
}

fn add_codex(
    page: &Value,
    seen: &mut HashSet<String>,
    rows: &mut Vec<ListedModel>,
) -> Result<(), CoreError> {
    let data = page["data"]
        .as_array()
        .ok_or_else(|| CoreError::failed("codex model/list 응답 형식이 다르다"))?;
    for item in data {
        let Some(id) = item["model"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if seen.insert(id.to_owned()) {
            let efforts = item["supportedReasoningEfforts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| e["reasoningEffort"].as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            rows.push(ListedModel {
                id: id.into(),
                efforts,
                aliases: Vec::new(),
            });
        }
    }
    Ok(())
}

fn split_agy(id: &str) -> (&str, Option<&str>) {
    if let Some((base, effort)) = id.rsplit_once('-')
        && !base.is_empty()
        && AGY_EFFORTS.contains(&effort)
    {
        return (base, Some(effort));
    }
    (id, None)
}

fn parse_agy(stdout: &str) -> Result<Vec<ListedModel>, CoreError> {
    let mut rows: Vec<ListedModel> = Vec::new();
    for line in stdout.lines().map(str::trim) {
        let Some((id, _)) = line.split_once('\t') else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() || id.chars().any(char::is_whitespace) {
            continue;
        }
        let (id, effort) = split_agy(id);
        let row = if let Some(pos) = rows.iter().position(|r| r.id == id) {
            &mut rows[pos]
        } else {
            rows.push(ListedModel {
                id: id.into(),
                efforts: Vec::new(),
                aliases: Vec::new(),
            });
            rows.last_mut().expect("inserted row")
        };
        if let Some(effort) = effort
            && !row.efforts.iter().any(|e| e == effort)
        {
            row.efforts.push(effort.to_owned());
        }
    }
    if rows.is_empty() && !stdout.trim().is_empty() {
        return Err(CoreError::failed("agy models 출력 형식이 다르다"));
    }
    for row in &mut rows {
        row.efforts
            .sort_by_key(|e| AGY_EFFORTS.iter().position(|candidate| candidate == e));
    }
    Ok(rows)
}

async fn codex(version: &str) -> Result<Vec<ListedModel>, CoreError> {
    codex_app_server::connect(version, LIMIT, |mut client| {
        Box::pin(async move {
            let mut rows = Vec::new();
            let mut seen = HashSet::new();
            let mut cursors = HashSet::new();
            let mut params = json!({});
            loop {
                let page = client.request("model/list", params).await?;
                add_codex(&page, &mut seen, &mut rows)?;
                let Some(cursor) = page["nextCursor"].as_str().filter(|s| !s.is_empty()) else {
                    return Ok(rows);
                };
                if !cursors.insert(cursor.to_owned()) {
                    return Err(CoreError::failed("codex model/list 쪽이 반복되었다"));
                }
                params = json!({"cursor": cursor});
            }
        })
    })
    .await
}

fn parse_opencode(data: &[Value]) -> Vec<ListedModel> {
    data.iter()
        .filter(|item| item["enabled"] != false)
        .filter_map(|item| {
            Some(ListedModel {
                id: format!("{}/{}", item["providerID"].as_str()?, item["id"].as_str()?),
                efforts: item["variants"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| Some(v["id"].as_str()?.to_owned()))
                    .collect(),
                aliases: Vec::new(),
            })
        })
        .collect()
}

/// 서버가 막 떴으면 목록이 비었거나 설정을 적용하기 전의 것(사용자가 끈 프로바이더 포함)이라, 플러그인을 다 올린 뒤의
/// 것을 시한 안에서 다시 받는다(spec/02 4.14절).
async fn opencode(core: &Core) -> Result<Vec<ListedModel>, CoreError> {
    let work = async {
        let server = adapter::opencode::attach(core, adapter::default_locator().as_ref()).await?;
        loop {
            if server.plugins_loaded().await? {
                let rows = parse_opencode(&server.models().await?);
                if !rows.is_empty() {
                    return Ok(rows);
                }
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    };
    tokio::time::timeout(LIMIT, work)
        .await
        .map_err(|_| proc::timeout_error(LIMIT))?
}

/// 추론을 지원하는 모델이 받는 강도(spec/02 4.9절).
const HERMES_EFFORTS: [&str; 7] = ["minimal", "low", "medium", "high", "xhigh", "max", "ultra"];

/// 로그인한 프로바이더의 모델만 싣는다. 지금 쓰는 프로바이더가 먼저다. Hermes는 이 컴퓨터의 다른 로그인(Claude Code 등)도
/// 찾아 실어서, 설정한 로컬 모델이 수십 개 뒤로 밀린다.
fn parse_hermes(providers: &[Value]) -> Vec<ListedModel> {
    let mut out = vec![];
    let mut providers: Vec<&Value> = providers
        .iter()
        .filter(|p| p["authenticated"] == true)
        .collect();
    providers.sort_by_key(|p| p["is_current"] != true);
    for provider in providers {
        let Some(slug) = provider["slug"].as_str() else {
            continue;
        };
        for model in provider["models"].as_array().into_iter().flatten() {
            let Some(id) = model.as_str() else { continue };
            let reasoning = provider["capabilities"][id]["reasoning"] == true;
            let efforts: &[&str] = if reasoning { &HERMES_EFFORTS } else { &[] };
            out.push(ListedModel {
                id: format!("{slug}/{id}"),
                efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
                aliases: Vec::new(),
            });
        }
    }
    out
}

/// `home`의 Hermes 모델 목록. 없으면 `lookup`과 같은 홈이다.
pub(crate) async fn hermes(
    core: &Core,
    home: Option<&Path>,
) -> Result<Vec<ListedModel>, CoreError> {
    let work = async {
        let locator = adapter::default_locator();
        let mut gateway = adapter::hermes::attach(core, locator.as_ref(), home).await?;
        Ok(parse_hermes(&gateway.models().await?))
    };
    tokio::time::timeout(LIMIT, work)
        .await
        .map_err(|_| proc::timeout_error(LIMIT))?
}

/// Performs a fresh lookup. Claude aliases are retained for selection diagnostics.
pub async fn lookup(harness: Harness, core: &Core) -> Result<Vec<ListedModel>, CoreError> {
    let rows = if harness == Harness::Codex {
        codex(core.version()).await?
    } else if harness == Harness::Opencode {
        opencode(core).await?
    } else if harness == Harness::Hermes {
        hermes(core, None).await?
    } else {
        let start = Instant::now();
        let mut command = tokio::time::timeout(LIMIT, env_probe::command(harness))
            .await
            .map_err(|_| proc::timeout_error(LIMIT))??;
        let left = LIMIT.saturating_sub(start.elapsed());
        match harness {
            Harness::Claude => {
                let id = uuid::Uuid::new_v4().to_string();
                command.args([
                    "-p",
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                ]);
                let response = proc::line_session(&mut command, left, move |io| Box::pin(async move {
                    io.send_json(&json!({"type": "control_request", "request_id": id, "request": {"subtype": "list_models"}})).await?;
                    while let Some(line) = io.next_line().await? {
                        if let Ok(msg) = serde_json::from_str::<Value>(&line)
                            && msg["type"] == "control_response" && msg["response"]["request_id"] == id
                        {
                            return Ok(msg);
                        }
                    }
                    Err(CoreError::failed("claude가 모델 목록 응답 없이 끝났다"))
                })).await?;
                parse_claude(&response)?
            }
            Harness::Agy => {
                let out = proc::capture(command.arg("models"), left).await?;
                if !out.status.success() {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    return Err(CoreError::failed(if stderr.trim().is_empty() {
                        format!("agy models 실패 ({})", out.status)
                    } else {
                        stderr.trim().to_owned()
                    }));
                }
                parse_agy(&String::from_utf8_lossy(&out.stdout))?
            }
            Harness::Codex | Harness::Opencode | Harness::Hermes => unreachable!(),
        }
    };
    if rows.is_empty() {
        return Err(CoreError::failed("모델 목록이 비어 있다"));
    }
    Ok(rows)
}

pub fn validate_selection(
    harness: Harness,
    model: Option<&str>,
    effort: Option<&str>,
    listed: Result<&[ListedModel], &CoreError>,
) -> Result<(), CoreError> {
    let Some(model) = model else {
        return if effort.is_some() {
            Err(CoreError::invalid(format!(
                "{harness}에 --effort만 있다. --model과 함께 쓴다"
            )))
        } else {
            Ok(())
        };
    };
    let rows = listed.map_err(|err| {
        CoreError::failed(format!(
            "{harness}의 모델 목록을 받지 못해 검사할 수 없다 ({err})"
        ))
    })?;
    let Some(row) = rows.iter().find(|r| r.id == model) else {
        if let Some(aliased) = rows
            .iter()
            .find(|r| r.aliases.iter().any(|alias| alias == model))
        {
            return Err(CoreError::invalid(format!(
                "{harness}의 {model}는 별칭이다. {}로 쓴다",
                aliased.id
            )));
        }
        let names = rows
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(CoreError::invalid(format!(
            "{harness}에 {model} 모델이 없다. 받는 모델: {names}. 전체는 agent models로 본다"
        )));
    };
    if let Some(effort) = effort {
        if row.efforts.is_empty() {
            return Err(CoreError::invalid(format!(
                "{harness}의 {model}은 effort를 받지 않는다"
            )));
        }
        if !row.efforts.iter().any(|e| e == effort) {
            return Err(CoreError::invalid(format!(
                "{harness}의 {model}은 --effort {effort}를 받지 않는다. 받는 값: {}. 전체는 agent models로 본다",
                row.efforts.join(" ")
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use axum::{Json, Router, routing::get};

    use super::*;
    use crate::paths::{HomeEnv, Paths};
    use crate::registry::Registry;

    #[test]
    fn vendor_models_keep_order_and_fold_aliases_or_effort_variants() {
        let claude = parse_claude(&json!({"response":{"response":{"models":[
            {"value":"default"}, {"value":"local"}, {"value":"opus","resolvedModel":"claude-opus"},
            {"value":"claude-opus"}
        ]}}}))
        .unwrap();
        assert_eq!(claude.len(), 1);
        assert_eq!(
            validate_selection(Harness::Claude, Some("opus"), None, Ok(&claude))
                .unwrap_err()
                .message,
            "claude의 opus는 별칭이다. claude-opus로 쓴다"
        );
        let agy = parse_agy("gemini-high\tGemini\ngemini-low\tGemini\nother\tOther").unwrap();
        assert_eq!(agy[0].efforts, ["low", "high"]);
        assert_eq!(agy[1].id, "other");
        let mut codex = Vec::new();
        let mut seen = HashSet::new();
        add_codex(&json!({"data":[{"model":"first"}]}), &mut seen, &mut codex).unwrap();
        add_codex(&json!({"data":[{"model":"second","supportedReasoningEfforts":[{"reasoningEffort":"high"}]},{"model":"first"}]}), &mut seen, &mut codex).unwrap();
        assert_eq!(
            codex.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["first", "second"]
        );
        assert_eq!(codex[1].efforts, ["high"]);
        let hermes = parse_hermes(&[
            json!({"slug":"nous","authenticated":false,"models":["x"]}),
            json!({"slug":"found","authenticated":true,"models":["y"]}),
            json!({"slug":"router","authenticated":true,"is_current":true,"models":["org/m","plain"],
                "capabilities":{"org/m":{"reasoning":true},"plain":{"reasoning":false}}}),
        ]);
        let ids: Vec<&str> = hermes.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(
            ids,
            ["router/org/m", "router/plain", "found/y"],
            "로그인한 곳만, 쓰는 곳 먼저"
        );
        assert_eq!((hermes[0].efforts.len(), hermes[1].efforts.len()), (7, 0));
    }

    // 잡는 결함: 막 뜬 opencode 서버가 설정을 적용하기 전에 내주는 목록을 받아, 사용자가 끈 모델이 목록에 뜬다.
    #[tokio::test]
    async fn opencode_models_listed_before_the_server_loaded_are_not_taken() {
        // 실제 서버처럼 플러그인 목록이 차기 전에는 끈 프로바이더의 모델을 내준다.
        let loaded = Arc::new(AtomicBool::new(false));
        let asked = loaded.clone();
        let app = Router::new()
            .route(
                "/api/session",
                get(|| async { Json(json!({"data": [], "cursor": {}})) }),
            )
            .route(
                "/api/plugin",
                get(move || async move {
                    let data = if asked.swap(true, Ordering::SeqCst) {
                        json!([{"id": "config"}])
                    } else {
                        json!([])
                    };
                    Json(json!({ "data": data }))
                }),
            )
            .route(
                "/api/model",
                get(move || async move {
                    let provider = if loaded.load(Ordering::SeqCst) {
                        "mine"
                    } else {
                        "off"
                    };
                    Json(json!({"data": [{"providerID": provider, "id": "m"}]}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(dir.path());
        std::fs::create_dir_all(home.opencode_state_dir()).unwrap();
        std::fs::write(
            home.opencode_state_dir().join("service.json"),
            json!({"url": url, "password": "p", "version": "2.5.1"}).to_string(),
        )
        .unwrap();
        let core = Core::new(
            home.clone(),
            Paths::new(&home, false),
            "test".into(),
            Default::default(),
            Duration::from_secs(5),
            Registry::new(),
        );

        let rows = opencode(&core).await.unwrap();
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["mine/m"]
        );
    }
}
