//! 브라우저 탭의 문서 시작 스크립트에서 dialog 플러그인의 대체를 뺀다.
use objc2::{msg_send, rc::Retained, runtime::AnyObject};
use std::ffi::{CStr, c_char};

pub(crate) fn is_dialog_script(source: &str) -> bool {
    source.contains("plugin:dialog|message")
        && source.contains("window.alert=")
        && source.contains("window.confirm=")
}

/// 살아 있는 컨트롤러를 메인 스레드에서 전달한다.
pub(crate) unsafe fn remove_from_controller(ctrl: *mut AnyObject) {
    unsafe {
        let scripts: Option<Retained<AnyObject>> = msg_send![ctrl, userScripts];
        let Some(scripts) = scripts else {
            tracing::warn!("웹뷰의 초기화 스크립트 목록이 없다");
            return;
        };
        let count: usize = msg_send![&*scripts, count];
        let mut keep = Vec::with_capacity(count);
        let mut removed = 0;
        for index in 0..count {
            let script: Option<Retained<AnyObject>> = msg_send![&*scripts, objectAtIndex:index];
            let Some(script) = script else {
                tracing::warn!(index, "빈 웹뷰 초기화 스크립트를 건너뛴다");
                continue;
            };
            let source: *mut AnyObject = msg_send![&*script, source];
            let chars: *const c_char = msg_send![source, UTF8String];
            let source = if chars.is_null() {
                std::borrow::Cow::Borrowed("")
            } else {
                CStr::from_ptr(chars).to_string_lossy()
            };
            if is_dialog_script(&source) {
                removed += 1;
            } else {
                keep.push(script);
            }
        }
        if removed != 1 {
            tracing::warn!(
                removed,
                "dialog 초기화 스크립트를 정확히 하나 식별하지 못했다"
            );
            return;
        }
        let _: () = msg_send![ctrl, removeAllUserScripts];
        for script in keep {
            let _: () = msg_send![ctrl, addUserScript:&*script];
        }
    }
}
