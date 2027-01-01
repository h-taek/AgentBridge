//! 탭 웹뷰의 격리 공간 스크립트와 메시지 통로.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::super::{View, view_id};
use super::{cdp, popup};
use crate::browser::world::{World, wrap_body};
use crate::error::{AppError, AppResult, UNAVAILABLE};

/// 격리 공간과 그 공간에만 있는 통로의 이름.
const NAME: &str = "ergane";

type Sink = Rc<dyn Fn(Value)>;

thread_local! {
    static SINKS: RefCell<HashMap<usize, Sink>> = RefCell::default();
}

/// 최상위 문서에서만, 창 하나에 한 번만 돌린다(`cdp::keep_again`이 이미 돈 문서에서 다시 돌릴 수 있다).
fn top_only(script: &str) -> String {
    format!(
        "if (window === window.top && !window[Symbol.for('{NAME}')]) {{\n\
         Object.defineProperty(window, Symbol.for('{NAME}'), {{ value: true }});\n{script}\n}}"
    )
}

pub fn install(
    view: View,
    page: Option<String>,
    agent: Option<String>,
    sink: Box<dyn Fn(Value) + Send + Sync>,
) {
    let id = view_id(&view);
    SINKS.with_borrow_mut(|s| s.insert(id, Rc::from(sink as Box<dyn Fn(Value)>)));
    cdp::listen(&view, "Runtime.bindingCalled", move |event| {
        let Some(text) = event["payload"].as_str().filter(|_| event["name"] == NAME) else {
            return;
        };
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            return;
        };
        if let Some(link) = message["link"].as_str() {
            return popup::clicked(link);
        }
        let sink = SINKS.with_borrow(|s| s.get(&id).cloned());
        if let Some(sink) = sink {
            sink(message);
        }
    });
    cdp::keep(&view, "Page.enable", json!({}));
    cdp::keep(&view, "Runtime.enable", json!({}));
    let channel = json!({ "name": NAME, "executionContextName": NAME });
    cdp::keep(&view, "Runtime.addBinding", channel);
    // 공용 스크립트는 WebKit의 통로 모양으로 보낸다. CDP의 통로는 글만 받는다.
    let port = format!(
        "{{ const send = globalThis.{NAME}; \
         globalThis.webkit = {{ messageHandlers: {{ {NAME}: {{ postMessage: (m) => send(JSON.stringify(m)) }} }} }}; }}\n"
    );
    if let Some(script) = page {
        let params = json!({ "source": top_only(&script) });
        cdp::keep(&view, "Page.addScriptToEvaluateOnNewDocument", params);
    }
    if let Some(script) = agent {
        let source = top_only(&(port + &popup::link_script(NAME) + &script));
        let params = json!({ "source": source, "worldName": NAME });
        cdp::keep(&view, "Page.addScriptToEvaluateOnNewDocument", params);
    }
}

pub fn remove(view: View) {
    SINKS.with_borrow_mut(|s| s.remove(&view_id(&view)));
}

/// 인자의 이름을 그대로 쓰는 함수로 감싸 그 자리에서 부르는 식.
fn expression(body: &str, args: &Value) -> String {
    let (names, values): (Vec<_>, Vec<_>) = args
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.as_str(), value.to_string()))
        .unzip();
    format!(
        "(async ({}) => {{\n{}\n}})({})",
        names.join(","),
        wrap_body(body),
        values.join(",")
    )
}

pub fn call(
    view: View,
    world: World,
    body: String,
    args: Value,
    tx: oneshot::Sender<AppResult<Value>>,
) {
    let params = json!({
        "expression": expression(&body, &args), "awaitPromise": true, "returnByValue": true,
    });
    match world {
        World::Page => evaluate(&view, params, tx),
        World::Agent => in_agent_world(view, params, tx),
    }
}

/// 최상위 문서의 격리 공간에서 돌린다. 공간의 번호는 문서마다 바뀌므로 부를 때마다 묻는다. 이미 있는 공간이면 그것의 번호가 온다.
fn in_agent_world(view: View, mut params: Value, tx: oneshot::Sender<AppResult<Value>>) {
    let next = view.clone();
    cdp::call(&view, "Page.getFrameTree", json!({}), move |tree| {
        let frame = match tree {
            Ok(tree) => tree["frameTree"]["frame"]["id"].clone(),
            Err(e) => return drop(tx.send(Err(e))),
        };
        let last = next.clone();
        let world = json!({ "frameId": frame, "worldName": NAME });
        cdp::call(&next, "Page.createIsolatedWorld", world, move |world| {
            match world {
                Ok(world) => {
                    params["contextId"] = world["executionContextId"].clone();
                    evaluate(&last, params, tx);
                }
                Err(e) => drop(tx.send(Err(e))),
            };
        });
    });
}

fn evaluate(view: &View, params: Value, tx: oneshot::Sender<AppResult<Value>>) {
    cdp::call(view, "Runtime.evaluate", params, |answer| {
        let _ = tx.send(answer.and_then(|answer| result(&answer)));
    });
}

fn result(answer: &Value) -> AppResult<Value> {
    let fail = |message: String| Err(AppError::new(UNAVAILABLE, message));
    let error = &answer["exceptionDetails"];
    if !error.is_null() {
        let text = error["exception"]["description"]
            .as_str()
            .or(error["exception"]["value"].as_str())
            .or(error["text"].as_str())
            .unwrap_or_default();
        // 뒤에는 부른 자리의 목록이 붙는다.
        let message = text.split("\n    at ").next().unwrap_or_default();
        return fail(format!("스크립트 오류: {message}"));
    }
    match answer["result"]["value"].as_str() {
        Some(text) => Ok(serde_json::from_str(text)?),
        None => fail("스크립트 결과가 문자열이 아니다".into()),
    }
}
