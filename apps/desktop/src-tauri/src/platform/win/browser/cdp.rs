//! DevTools 프로토콜 부르기.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Value, json};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler,
};
use windows::core::HSTRING;

use super::super::{View, taken, view_id};
use crate::error::{AppError, AppResult, UNAVAILABLE};

fn failed(e: impl ToString) -> AppError {
    AppError::external(UNAVAILABLE, e.to_string())
}

/// `method`를 부르고 답을 `done`에 넘긴다. 부르지 못해도 `done`을 부른다.
pub fn call(
    view: &View,
    method: &str,
    params: Value,
    done: impl FnOnce(AppResult<Value>) + 'static,
) {
    let done = Rc::new(Cell::new(Some(done)));
    let finish = done.clone();
    let handler =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |code, json| {
            if let Some(done) = finish.take() {
                let parsed = || serde_json::from_str(&json).map_err(failed);
                done(code.map_err(failed).and_then(|()| parsed()));
            }
            Ok(())
        }));
    let (method, params) = (HSTRING::from(method), HSTRING::from(params.to_string()));
    let called = unsafe {
        view.core
            .CallDevToolsProtocolMethod(&method, &params, &handler)
    };
    if let Err(e) = called
        && let Some(done) = done.take()
    {
        done(Err(failed(e)));
    }
}

/// 답을 기다리지 않는다. 실패는 기록만 한다.
pub fn tell(view: &View, method: &'static str, params: Value) {
    call(view, method, params, move |answer| {
        if let Err(e) = answer {
            tracing::warn!("{method}이(가) 실패했다: {e}");
        }
    });
}

thread_local! {
    /// 탭마다 걸어 둔 설정.
    static KEPT: RefCell<HashMap<usize, Vec<(&'static str, Value)>>> = RefCell::default();
}

/// 웹뷰가 사는 동안 유지할 설정을 건다.
pub fn keep(view: &View, method: &'static str, params: Value) {
    KEPT.with_borrow_mut(|kept| {
        let kept = kept.entry(view_id(view)).or_default();
        kept.push((method, params.clone()));
    });
    tell(view, method, params);
}

const SCRIPT: &str = "Page.addScriptToEvaluateOnNewDocument";

/// 걸어 둔 설정을 다시 건다. 새 창 요청에 웹뷰를 이으면 WebView2가 안의 페이지를 바꿔 넣어 설정이 사라진다. 사라지지 않은 때도 있어
/// 스크립트는 먼저 뺀다(없으면 실패만 한다). 첫 문서는 이미 만들어졌을 수 있어 스크립트를 그 자리에서도 돌린다.
pub fn keep_again(view: &View) {
    let kept = KEPT.with_borrow(|kept| kept.get(&view_id(view)).cloned());
    for id in ["1", "2"] {
        let script = json!({ "identifier": id });
        call(
            view,
            "Page.removeScriptToEvaluateOnNewDocument",
            script,
            |_| (),
        );
    }
    for (method, mut params) in kept.unwrap_or_default() {
        if method == SCRIPT {
            params["runImmediately"] = json!(true);
        }
        tell(view, method, params);
    }
}

/// 탭을 닫는다.
pub fn forget(id: usize) {
    KEPT.with_borrow_mut(|kept| kept.remove(&id));
}

/// 차례로 부르고, 모두 끝나면 처음 난 오류나 성공을 `done`에 넘긴다. WebView2는 부른 차례대로 돌린다.
pub fn all(
    view: &View,
    calls: Vec<(&'static str, Value)>,
    done: impl FnOnce(AppResult<()>) + 'static,
) {
    let left = Rc::new(Cell::new(calls.len()));
    let first = Rc::new(RefCell::new(Ok(())));
    let done = Rc::new(Cell::new(Some(done)));
    for (method, params) in calls {
        let (left, first, done) = (left.clone(), first.clone(), done.clone());
        call(view, method, params, move |answer| {
            if let Err(e) = answer
                && first.borrow().is_ok()
            {
                *first.borrow_mut() = Err(e);
            }
            left.set(left.get() - 1);
            if left.get() == 0
                && let Some(done) = done.take()
            {
                done(first.replace(Ok(())));
            }
        });
    }
}

/// 이 웹뷰가 사는 동안 `event`를 받는다.
pub fn listen(view: &View, event: &str, received: impl Fn(Value) + 'static) {
    let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args
            && let Ok(value) =
                serde_json::from_str(&taken(|json| unsafe { args.ParameterObjectAsJson(json) }))
        {
            received(value);
        }
        Ok(())
    }));
    let mut token = 0;
    let listening = unsafe {
        view.core
            .GetDevToolsProtocolEventReceiver(&HSTRING::from(event))
            .and_then(|r| r.add_DevToolsProtocolEventReceived(&handler, &mut token))
    };
    if let Err(e) = listening {
        tracing::warn!("{event}를 받지 못한다: {e}");
    }
}
