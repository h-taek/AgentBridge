//! WebKit 객체는 메인 스레드에서 만들어야 한다. test harness 대신 이 main에서 실행한다.
#[cfg(target_os = "macos")]
#[path = "../src/platform/mac/browser/dialog_scripts.rs"]
mod dialog_scripts;

#[cfg(target_os = "macos")]
#[link(name = "WebKit", kind = "framework")]
unsafe extern "C" {}

#[cfg(target_os = "macos")]
fn main() {
    use objc2::{class, msg_send, runtime::AnyObject};
    use std::ffi::{CStr, c_char};
    use tauri::plugin::Plugin;

    unsafe fn add(ctrl: *mut AnyObject, source: &str) {
        unsafe {
            let text: *mut AnyObject = msg_send![class!(NSString), alloc];
            let text: *mut AnyObject = msg_send![text, initWithBytes:source.as_ptr(), length:source.len(), encoding:4usize];
            let script: *mut AnyObject = msg_send![class!(WKUserScript), alloc];
            let script: *mut AnyObject =
                msg_send![script, initWithSource:text, injectionTime:0isize, forMainFrameOnly:true];
            let _: () = msg_send![ctrl, addUserScript:script];
            let _: () = msg_send![script, release];
            let _: () = msg_send![text, release];
        }
    }
    unsafe fn sources(ctrl: *mut AnyObject) -> Vec<String> {
        unsafe {
            let scripts: *mut AnyObject = msg_send![ctrl, userScripts];
            let count: usize = msg_send![scripts, count];
            (0..count)
                .map(|i| {
                    let script: *mut AnyObject = msg_send![scripts, objectAtIndex:i];
                    let text: *mut AnyObject = msg_send![script, source];
                    let chars: *const c_char = msg_send![text, UTF8String];
                    CStr::from_ptr(chars).to_string_lossy().into_owned()
                })
                .collect()
        }
    }
    unsafe {
        let pool: *mut AnyObject = msg_send![class!(NSAutoreleasePool), new];
        let ctrl: *mut AnyObject = msg_send![class!(WKUserContentController), new];
        let plugin = tauri_plugin_dialog::init::<tauri::test::MockRuntime>();
        let dialog = plugin.initialization_script().unwrap();
        add(ctrl, "first()");
        add(ctrl, &dialog);
        add(ctrl, "last()");
        dialog_scripts::remove_from_controller(ctrl);
        assert_eq!(sources(ctrl), ["first()", "last()"]);
        dialog_scripts::remove_from_controller(ctrl);
        assert_eq!(sources(ctrl), ["first()", "last()"]);
        let _: () = msg_send![ctrl, release];
        let _: () = msg_send![pool, drain];
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {}
