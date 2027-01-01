//! 에이전트의 입력이 그 탭 웹뷰에만 닿는지 실제 WebKit으로 본다. 쓰지 않은 키를 되돌리고 초점을 요청하는 것은 WebKit이라 흉내로는 볼
//! 수 없다. WebKit 객체는 메인 스레드에서 만들어야 해서 test harness 대신 이 main에서 실행한다. 창은 맨 뒤에 두고 앱을 활성화하지
//! 않는다. 기대값은 spec/02 6.10절의 '에이전트의 조작은 초점을 옮기지 않고, 사용자가 누를 때만 그 탭으로 초점이 간다'다.
#[cfg(target_os = "macos")]
#[path = "../src/error.rs"]
#[allow(dead_code)]
mod error;
#[cfg(target_os = "macos")]
#[path = "../src/browser"]
#[allow(dead_code, unused_imports)]
mod browser {
    pub mod dialog;
    pub mod emulation;
    pub mod input;
    pub mod layer;
    pub mod native;
    pub mod policy;
    pub mod world;
}
#[cfg(target_os = "macos")]
#[path = "../src/platform/mac"]
#[allow(dead_code, unused_imports)]
mod platform {
    pub mod browser;
}

#[cfg(target_os = "macos")]
#[link(name = "WebKit", kind = "framework")]
unsafe extern "C" {}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use browser::{input, layer};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSPoint;
    use serde_json::json;
    use std::ptr::null_mut;

    unsafe {
        let window = mac::window();
        let user = mac::web(window, 0.0);
        let _: () = msg_send![window, orderBack: null_mut::<AnyObject>()];
        layer::install(user.cast(), |_| {});
        let tab = mac::web(window, 400.0);
        layer::sink(tab.cast());
        layer::set_overlays(user.cast(), vec![], vec![[400.0, 0.0, 400.0, 400.0]], &[]);
        mac::watch_keys();
        mac::load(user, "<textarea id=u></textarea>");
        mac::load(
            tab,
            "<input id=a style='position:absolute;left:20px;top:20px;width:200px;height:30px'>\
             <script>downs=0;addEventListener('keydown',()=>downs++)</script>",
        );
        let _: bool = msg_send![window, makeFirstResponder: user];
        mac::js(user, "u.focus()");
        let first = || -> *mut AnyObject { msg_send![window, firstResponder] };
        let send = |value| {
            let (tx, mut rx) = tokio::sync::oneshot::channel();
            input::send(tab.cast(), serde_json::from_value(value).unwrap(), tx);
            rx.try_recv().unwrap().unwrap();
        };

        // 잡는 결함: 페이지가 쓰지 않은 키가 사용자가 치던 칸에 들어간다.
        send(json!({ "kind": "text", "text": "pw" }));
        send(json!({ "kind": "key", "chord": "Enter" }));
        mac::until(tab, "String(downs)", "3");
        mac::pump(0.3);
        assert_eq!(
            mac::js(user, "u.value"),
            "",
            "되돌아온 키가 사용자의 칸에 들어갔다"
        );

        // 잡는 결함: 페이지의 칸을 누르면 그 탭이 사용자의 키보드 초점을 가져간다. 초점을 막느라 그 칸에 글이 안 들어간다.
        send(
            json!({ "kind": "click", "x": 60, "y": 35, "button": "left", "count": 1, "mods": [] }),
        );
        mac::until(tab, "document.activeElement.id", "a");
        send(json!({ "kind": "text", "text": "한글ab" }));
        mac::until(tab, "a.value", "한글ab");
        mac::pump(0.3);
        assert_eq!(first(), user, "에이전트의 클릭이 초점을 옮겼다");

        // 잡는 결함: ⌘A를 버리기만 해서 에이전트가 칸의 글을 고르지 못한다.
        send(json!({ "kind": "key", "chord": "cmd+a" }));
        mac::until(tab, "String(a.selectionEnd - a.selectionStart)", "4");

        // 잡는 결함: 사용자가 페이지를 직접 눌러도 그 탭이 초점을 받지 못한다.
        let number: isize = msg_send![window, windowNumber];
        let down: *mut AnyObject = msg_send![class!(NSEvent), mouseEventWithType: 1usize, location: NSPoint::new(460.0, 365.0), modifierFlags: 0usize, timestamp: 0.0f64, windowNumber: number, context: null_mut::<AnyObject>(), eventNumber: 0isize, clickCount: 1isize, pressure: 1.0f32];
        let _: () = msg_send![user, mouseDown: down];
        assert_eq!(first(), tab, "사용자가 눌렀는데 초점이 가지 않았다");
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::platform::browser::input;
    use block2::RcBlock;
    use objc2::runtime::{AnyObject, Bool, ClassBuilder, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    use std::cell::RefCell;
    use std::ffi::{CStr, c_char};
    use std::ptr::null_mut;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    const LIMIT: Duration = Duration::from_secs(20);

    pub unsafe fn window() -> *mut AnyObject {
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            // NSApplicationActivationPolicyProhibited: 앱이 앞으로 나오지 못한다.
            let _: bool = msg_send![app, setActivationPolicy: 2isize];
            // 뒤에 둔 창은 키 창이 아니라 키를 받지 않는다. 사용자가 이 창에서 치는 중인 것처럼 답하게 한다.
            extern "C-unwind" fn yes(_: *mut AnyObject, _: Sel) -> Bool {
                Bool::YES
            }
            let mut class = ClassBuilder::new(c"FocusTestWindow", class!(NSWindow)).unwrap();
            for name in [sel!(isKeyWindow), sel!(canBecomeKeyWindow)] {
                class.add_method(
                    name,
                    yes as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool,
                );
            }
            let window: *mut AnyObject = msg_send![class.register(), alloc];
            msg_send![window, initWithContentRect: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 400.0)), styleMask: 0usize, backing: 2usize, defer: false]
        }
    }

    pub unsafe fn web(window: *mut AnyObject, x: f64) -> *mut AnyObject {
        unsafe {
            let config: *mut AnyObject = msg_send![class!(WKWebViewConfiguration), new];
            let web: *mut AnyObject = msg_send![class!(WKWebView), alloc];
            let frame = NSRect::new(NSPoint::new(x, 0.0), NSSize::new(400.0, 400.0));
            let web: *mut AnyObject = msg_send![web, initWithFrame: frame, configuration: config];
            let content: *mut AnyObject = msg_send![window, contentView];
            let _: () = msg_send![content, addSubview: web];
            web
        }
    }

    /// 앱이 거는 키 모니터(keys/mod.rs)와 같이 되돌아온 키를 버린다.
    pub unsafe fn watch_keys() {
        let block = RcBlock::new(|event: *mut AnyObject| -> *mut AnyObject {
            if input::returned(unsafe { &*event }) {
                null_mut()
            } else {
                event
            }
        });
        let _: *mut AnyObject = unsafe {
            msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: 1u64 << 10, handler: &*block]
        };
    }

    pub unsafe fn load(web: *mut AnyObject, html: &str) {
        unsafe {
            let html = NSString::from_str(&format!("{html}<i id=ready></i>"));
            let _: *mut AnyObject =
                msg_send![web, loadHTMLString: &*html, baseURL: null_mut::<AnyObject>()];
            until(web, "String(!!document.getElementById('ready'))", "true");
        }
    }

    pub unsafe fn pump(seconds: f64) {
        let end = Instant::now() + Duration::from_secs_f64(seconds);
        while Instant::now() < end {
            unsafe {
                let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                let wait: *mut AnyObject =
                    msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: 0.01f64];
                let mode = NSString::from_str("kCFRunLoopDefaultMode");
                let event: *mut AnyObject = msg_send![app, nextEventMatchingMask: u64::MAX, untilDate: wait, inMode: &*mode, dequeue: true];
                if !event.is_null() {
                    let _: () = msg_send![app, sendEvent: event];
                }
            }
        }
    }

    pub unsafe fn js(web: *mut AnyObject, code: &str) -> String {
        let out = Rc::new(RefCell::new(None));
        let got = out.clone();
        let block = RcBlock::new(move |value: *mut AnyObject, _error: *mut AnyObject| {
            let text = if value.is_null() {
                String::new()
            } else {
                unsafe {
                    let text: *mut AnyObject = msg_send![value, description];
                    let chars: *const c_char = msg_send![text, UTF8String];
                    CStr::from_ptr(chars).to_string_lossy().into_owned()
                }
            };
            *got.borrow_mut() = Some(text);
        });
        unsafe {
            let _: () = msg_send![web, evaluateJavaScript: &*NSString::from_str(code), completionHandler: &*block];
        }
        let end = Instant::now() + LIMIT;
        while out.borrow().is_none() {
            assert!(Instant::now() < end, "페이지가 답하지 않는다: {code}");
            unsafe { pump(0.01) };
        }
        out.take().unwrap()
    }

    /// 페이지의 `code` 값이 `want`가 될 때까지 기다린다.
    pub unsafe fn until(web: *mut AnyObject, code: &str, want: &str) {
        let end = Instant::now() + LIMIT;
        loop {
            let got = unsafe { js(web, code) };
            if got == want {
                return;
            }
            assert!(Instant::now() < end, "{code}: {got:?}, 기대 {want:?}");
            unsafe { pump(0.02) };
        }
    }
}
