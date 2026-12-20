//! WKWebView의 격리 공간 스크립트와 메시지 통로.

use crate::error::{AppError, AppResult};
use serde_json::Value;

#[derive(Clone, Copy)]
pub enum World {
    Page,
    Agent,
}

pub fn parse_world(name: &str) -> AppResult<World> {
    match name {
        "page" => Ok(World::Page),
        "agent" => Ok(World::Agent),
        _ => Err(AppError::invalid("알 수 없는 스크립트 공간이다")),
    }
}

pub fn object_args(args: &Value) -> AppResult<()> {
    if args.is_object() {
        Ok(())
    } else {
        Err(AppError::invalid("스크립트 인자는 객체여야 한다"))
    }
}

fn wrap_body(body: &str) -> String {
    format!(
        "const __abValue = await (async () => {{\n{body}\n}})();\nreturn JSON.stringify(__abValue === undefined ? null : __abValue);"
    )
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{World, wrap_body};
    use crate::error::{AppError, AppResult, UNAVAILABLE};
    use block2::RcBlock;
    use objc2::{
        class, msg_send,
        runtime::{AnyClass, AnyObject, AnyProtocol, ClassBuilder, Sel},
        sel,
    };
    use serde_json::Value;
    use std::{
        collections::HashMap,
        ffi::c_void,
        ptr::null_mut,
        sync::{Mutex, OnceLock},
    };
    use tokio::sync::oneshot;

    type Sink = Box<dyn Fn(Value) + Send + Sync>;
    static SINKS: OnceLock<Mutex<HashMap<usize, Sink>>> = OnceLock::new();
    fn sinks() -> &'static Mutex<HashMap<usize, Sink>> {
        SINKS.get_or_init(Default::default)
    }

    unsafe fn ns(s: &str) -> *mut AnyObject {
        unsafe {
            let obj: *mut AnyObject = msg_send![class!(NSString), alloc];
            let obj: *mut AnyObject =
                msg_send![obj, initWithBytes:s.as_ptr(), length:s.len(), encoding:4usize];
            let obj: *mut AnyObject = msg_send![obj, autorelease];
            obj
        }
    }
    unsafe fn world(which: World) -> *mut AnyObject {
        unsafe {
            match which {
                World::Page => msg_send![class!(WKContentWorld), pageWorld],
                World::Agent => msg_send![class!(WKContentWorld), worldWithName:ns("agentbridge")],
            }
        }
    }
    unsafe fn message_json(obj: *mut AnyObject) -> Option<Value> {
        if obj.is_null() {
            return None;
        }
        unsafe {
            let valid: bool = msg_send![class!(NSJSONSerialization), isValidJSONObject:obj];
            if !valid {
                return None;
            }
            let mut error: *mut AnyObject = null_mut();
            let data: *mut AnyObject = msg_send![class!(NSJSONSerialization), dataWithJSONObject:obj, options:0usize, error:&mut error];
            if data.is_null() {
                return None;
            }
            let len: usize = msg_send![data, length];
            let bytes: *const u8 = msg_send![data, bytes];
            let slice = if len == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(bytes, len)
            };
            serde_json::from_slice(slice).ok()
        }
    }
    unsafe fn json_from_string(obj: *mut AnyObject) -> AppResult<Value> {
        unsafe {
            if obj.is_null() {
                return Err(AppError::new(
                    UNAVAILABLE,
                    "스크립트 결과가 문자열이 아니다",
                ));
            }
            let is_string: bool = msg_send![obj, isKindOfClass:class!(NSString)];
            if !is_string {
                return Err(AppError::new(
                    UNAVAILABLE,
                    "스크립트 결과가 문자열이 아니다",
                ));
            }
            let data: *mut AnyObject = msg_send![obj, dataUsingEncoding:4usize];
            if data.is_null() {
                return Err(AppError::new(UNAVAILABLE, "스크립트 결과를 읽지 못했다"));
            }
            let len: usize = msg_send![data, length];
            let bytes: *const u8 = msg_send![data, bytes];
            let slice = if len == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(bytes, len)
            };
            serde_json::from_slice(slice)
                .map_err(|_| AppError::new(UNAVAILABLE, "스크립트 결과가 올바른 JSON이 아니다"))
        }
    }
    unsafe fn obj_from_json(value: &Value) -> AppResult<*mut AnyObject> {
        let bytes = serde_json::to_vec(value)?;
        unsafe {
            let data: *mut AnyObject =
                msg_send![class!(NSData), dataWithBytes:bytes.as_ptr(), length:bytes.len()];
            let mut error: *mut AnyObject = null_mut();
            let obj: *mut AnyObject = msg_send![class!(NSJSONSerialization), JSONObjectWithData:data, options:4usize, error:&mut error];
            if obj.is_null() {
                Err(AppError::invalid("스크립트 인자를 변환하지 못했다"))
            } else {
                Ok(obj)
            }
        }
    }
    extern "C-unwind" fn receive(
        _: &AnyObject,
        _: Sel,
        _: *mut AnyObject,
        message: *mut AnyObject,
    ) {
        unsafe {
            if message.is_null() {
                return;
            }
            let view: *mut AnyObject = msg_send![message, webView];
            let body: *mut AnyObject = msg_send![message, body];
            if let Some(value) = message_json(body)
                && let Some(sink) = sinks().lock().unwrap().get(&(view as usize))
            {
                sink(value);
            }
        }
    }
    fn handler_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut b = ClassBuilder::new(c"AgentBridgeWorldHandler", class!(NSObject)).unwrap();
            if let Some(protocol) = AnyProtocol::get(c"WKScriptMessageHandler") {
                b.add_protocol(protocol);
            }
            unsafe {
                b.add_method(
                    sel!(userContentController:didReceiveScriptMessage:),
                    receive as extern "C-unwind" fn(_, _, _, _),
                );
            }
            b.register()
        })
    }
    unsafe fn controller(ptr: *mut c_void) -> *mut AnyObject {
        unsafe {
            let config: *mut AnyObject = msg_send![ptr as *mut AnyObject, configuration];
            msg_send![config, userContentController]
        }
    }
    pub fn remove_dialog_script(ptr: *mut c_void) {
        unsafe { super::super::dialog_scripts::remove_from_controller(controller(ptr)) }
    }
    pub fn install(ptr: *mut c_void, page: Option<String>, agent: Option<String>, sink: Sink) {
        unsafe {
            let ctrl = controller(ptr);
            let handler: *mut AnyObject = msg_send![handler_class(), new];
            let _: () = msg_send![ctrl, addScriptMessageHandler:handler, contentWorld:world(World::Agent), name:ns("agentbridge")];
            let _: () = msg_send![handler, release];
            sinks().lock().unwrap().insert(ptr as usize, sink);
            for (script, w) in [(page, World::Page), (agent, World::Agent)] {
                if let Some(script) = script {
                    let s: *mut AnyObject = msg_send![class!(WKUserScript), alloc];
                    let s: *mut AnyObject = msg_send![s, initWithSource:ns(&script), injectionTime:0isize, forMainFrameOnly:true, inContentWorld:world(w)];
                    let _: () = msg_send![ctrl, addUserScript:s];
                    let _: () = msg_send![s, release];
                }
            }
        }
    }
    pub fn remove(ptr: *mut c_void) {
        sinks().lock().unwrap().remove(&(ptr as usize));
        unsafe {
            let _: () = msg_send![controller(ptr), removeScriptMessageHandlerForName:ns("agentbridge"), contentWorld:world(World::Agent)];
        }
    }
    pub fn call(
        ptr: *mut c_void,
        which: World,
        body: String,
        args: Value,
        tx: oneshot::Sender<AppResult<Value>>,
    ) {
        let tx = Mutex::new(Some(tx));
        unsafe {
            let args = match obj_from_json(&args) {
                Ok(v) => v,
                Err(e) => {
                    if let Some(tx) = tx.lock().unwrap().take() {
                        let _ = tx.send(Err(e));
                    }
                    return;
                }
            };
            let block = RcBlock::new(move |value: *mut AnyObject, error: *mut AnyObject| {
                let answer = if error.is_null() {
                    json_from_string(value)
                } else {
                    let info: *mut AnyObject = msg_send![error, userInfo];
                    let detail: *mut AnyObject =
                        msg_send![info, objectForKey:ns("WKJavaScriptExceptionMessage")];
                    let detail = if detail.is_null() {
                        let d: *mut AnyObject = msg_send![error, localizedDescription];
                        d
                    } else {
                        detail
                    };
                    let message = super::super::native::string_for_world(detail);
                    Err(AppError::new(
                        UNAVAILABLE,
                        format!("스크립트 오류: {message}"),
                    ))
                };
                if let Some(tx) = tx.lock().unwrap().take() {
                    let _ = tx.send(answer);
                }
            });
            let _: () = msg_send![ptr as *mut AnyObject, callAsyncJavaScript:ns(&wrap_body(&body)), arguments:args, inFrame:null_mut::<AnyObject>(), inContentWorld:world(which), completionHandler:&*block];
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        #[test]
        fn recognizes_the_actual_dialog_plugin_script() {
            use tauri::plugin::Plugin;
            let plugin = tauri_plugin_dialog::init::<tauri::test::MockRuntime>();
            let script = plugin
                .initialization_script()
                .expect("dialog 플러그인 스크립트");
            assert!(super::super::super::dialog_scripts::is_dialog_script(
                &script
            ));
            assert!(!super::super::super::dialog_scripts::is_dialog_script(
                "window.alert=1;window.confirm=2"
            ));
        }

        // 잡는 결함: Foundation의 불리언, 중첩 값, 널과 유니코드가 JSON 왕복 중 바뀐다.
        #[test]
        fn foundation_json_round_trip() {
            let value = json!({"bool": true, "number": 42.5, "text": "한글\0😀", "array": [null, false, {"n": -3}]});
            unsafe {
                let object = obj_from_json(&value).unwrap();
                assert_eq!(message_json(object).unwrap(), value);
            }
        }

        // 잡는 결함: JSON이 아닌 NSDate가 든 메시지를 직렬화하다 앱이 종료된다.
        #[test]
        fn message_with_date_is_dropped() {
            unsafe {
                let date: *mut AnyObject = msg_send![class!(NSDate), date];
                let object: *mut AnyObject =
                    msg_send![class!(NSDictionary), dictionaryWithObject:date, forKey:ns("date")];
                assert!(message_json(object).is_none());
            }
        }

        // 잡는 결함: 실행 결과의 JSON 문자열이 배열·객체 외의 값에서 잘못 변환된다.
        #[test]
        fn result_json_fragments() {
            for value in [json!(null), json!(true), json!("한글"), json!(12)] {
                unsafe {
                    assert_eq!(json_from_string(ns(&value.to_string())).unwrap(), value);
                }
            }
            unsafe {
                assert!(json_from_string(null_mut()).is_err());
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use imp::{call, install, remove, remove_dialog_script};

#[cfg(not(target_os = "macos"))]
mod imp_other {
    use super::World;
    use crate::error::{AppError, AppResult, UNAVAILABLE};
    use serde_json::Value;
    use std::ffi::c_void;
    use tokio::sync::oneshot;
    pub fn install(
        _: *mut c_void,
        _: Option<String>,
        _: Option<String>,
        _: Box<dyn Fn(Value) + Send + Sync>,
    ) {
    }
    pub fn remove(_: *mut c_void) {}
    pub fn remove_dialog_script(_: *mut c_void) {}
    pub fn call(
        _: *mut c_void,
        _: World,
        _: String,
        _: Value,
        tx: oneshot::Sender<AppResult<Value>>,
    ) {
        let _ = tx.send(Err(AppError::new(UNAVAILABLE, "macOS에서만 된다")));
    }
}
#[cfg(not(target_os = "macos"))]
pub use imp_other::{call, install, remove, remove_dialog_script};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    // 잡는 결함: 본문이 await 결과나 이름 있는 인자를 잃거나 undefined를 JSON으로 돌리지 못한다.
    #[test]
    fn wraps_body_for_json_result() {
        assert_eq!(
            wrap_body("return arg;"),
            "const __abValue = await (async () => {\nreturn arg;\n})();\nreturn JSON.stringify(__abValue === undefined ? null : __abValue);"
        );
    }
    // 잡는 결함: 모르는 공간 이름이 페이지나 격리 공간으로 실행된다.
    #[test]
    fn rejects_unknown_world() {
        assert!(matches!(parse_world("page"), Ok(World::Page)));
        assert!(matches!(parse_world("agent"), Ok(World::Agent)));
        assert!(parse_world("other").is_err());
    }
    // 잡는 결함: 객체가 아닌 인자가 WebKit의 arguments로 넘어간다.
    #[test]
    fn only_object_arguments_are_accepted() {
        assert!(object_args(&json!({"a": [1, true, null]})).is_ok());
        assert!(object_args(&json!([])).is_err());
        assert!(object_args(&Value::Null).is_err());
    }
}
