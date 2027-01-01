//! DevTools 프로토콜 부르기.

use serde_json::Value;
use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
use windows::core::HSTRING;

use super::super::View;
use crate::error::{AppError, AppResult, UNAVAILABLE};

/// `method`를 부르고 답을 `done`에 넘긴다. 부르지 못해도 `done`을 부른다.
pub fn call(
    view: &View,
    method: &str,
    params: Value,
    done: impl FnOnce(AppResult<Value>) + 'static,
) {
    let fail = |e: windows::core::Error| AppError::external(UNAVAILABLE, e.to_string());
    let done = std::rc::Rc::new(std::cell::Cell::new(Some(done)));
    let finish = done.clone();
    let handler =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |code, json| {
            if let Some(done) = finish.take() {
                done(code.map_err(fail).and_then(|()| {
                    serde_json::from_str(&json)
                        .map_err(|e| AppError::external(UNAVAILABLE, e.to_string()))
                }));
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
        done(Err(fail(e)));
    }
}
