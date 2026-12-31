//! 탭의 페이지가 여는 새 창(`window.open`, `target=_blank`)을 새 탭 웹뷰로 잇는 통로.
//!
//! WebKit은 새 창 요청의 답으로 '넘겨준 설정으로 만든 웹뷰'를 그 자리에서 받아야 두 페이지를 잇는다(`opener` · 창 이름 · `closed`).
//! Tauri의 답(`NewWindowResponse::Create`)은 창에 붙은 첫 웹뷰만 돌려줄 수 있어 자식 웹뷰를 못 준다. 그래서 `on_new_window`가 만든
//! 자식 웹뷰를 `answer`로 맡기고, wry의 위임 메서드를 감싸 그것을 돌려준다.
//! 페이지가 스스로 닫는 것(`window.close()`)도 wry가 받지 않아 위임 클래스에 덧붙여 받는다.

/// 닫기를 부른 웹뷰(WKWebView 포인터 값)를 받는 곳.
pub type CloseSink = Box<dyn Fn(usize) + Send + Sync>;

#[cfg(target_os = "macos")]
mod imp {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::OnceLock;

    use objc2::ffi::class_addMethod;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{class, msg_send, sel};

    use super::CloseSink;

    type Create = extern "C-unwind" fn(
        *mut AnyObject,
        Sel,
        *mut AnyObject,
        *mut AnyObject,
        *mut AnyObject,
        *mut AnyObject,
    ) -> *mut AnyObject;
    type Notice = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject);

    static CREATE: OnceLock<Create> = OnceLock::new();
    static SINK: OnceLock<CloseSink> = OnceLock::new();

    thread_local! {
        /// 지금 도는 새 창 요청의 답. 요청은 메인 스레드에서 하나씩 온다.
        static ANSWER: Cell<*mut AnyObject> = const { Cell::new(null_mut()) };
        static LINK: Cell<bool> = const { Cell::new(false) };
    }

    extern "C-unwind" fn create(
        this: *mut AnyObject,
        cmd: Sel,
        view: *mut AnyObject,
        configuration: *mut AnyObject,
        action: *mut AnyObject,
        features: *mut AnyObject,
    ) -> *mut AnyObject {
        let Some(original) = CREATE.get() else {
            return null_mut();
        };
        // WebKit이 넘긴 action은 살아 있는 WKNavigationAction이다. WKNavigationTypeLinkActivated = 0
        let kind: isize = unsafe { msg_send![action, navigationType] };
        LINK.set(kind == 0);
        ANSWER.set(null_mut());
        let theirs = original(this, cmd, view, configuration, action, features);
        let ours = ANSWER.replace(null_mut());
        if ours.is_null() { theirs } else { ours }
    }

    extern "C-unwind" fn did_close(_this: *mut AnyObject, _cmd: Sel, view: *mut AnyObject) {
        if let Some(sink) = SINK.get() {
            sink(view as usize);
        }
    }

    /// 한 번만 건다. WebKit은 위임을 걸 때 어느 메서드가 있는지 읽어 두므로 탭 웹뷰를 만들기 전에 부른다. `ptr`은 이미 떠 있는 앱 화면
    /// 웹뷰다(wry가 같은 위임 클래스를 모든 웹뷰에 쓴다).
    pub fn hook(ptr: *mut c_void, sink: impl FnOnce() -> CloseSink) {
        if SINK.get().is_some() {
            return;
        }
        // `ptr`은 with_webview가 넘긴 살아 있는 웹뷰다. 바꿔 넣는 함수의 인자는 WKUIDelegate의 것과 같다.
        unsafe {
            let delegate: *mut AnyObject = msg_send![ptr as *mut AnyObject, UIDelegate];
            if delegate.is_null() || SINK.set(sink()).is_err() {
                return;
            }
            let cls = (&*delegate).class();
            let name =
                sel!(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:);
            if let Some(method) = cls.instance_method(name) {
                let _ = CREATE.set(std::mem::transmute::<Imp, Create>(method.implementation()));
                method.set_implementation(std::mem::transmute::<Create, Imp>(create));
            }
            let cls = cls as *const AnyClass as *mut AnyClass;
            class_addMethod(
                cls,
                sel!(webViewDidClose:),
                std::mem::transmute::<Notice, Imp>(did_close),
                c"v@:@".as_ptr(),
            );
        }
    }

    /// 지금 도는 새 창 요청에 이 웹뷰로 답한다.
    pub fn answer(view: *mut c_void) {
        ANSWER.set(view as *mut AnyObject);
    }

    /// 지금 도는 새 창 요청이 링크를 누른 것인가(스크립트의 `window.open`이나 폼이 아니라).
    pub fn from_link() -> bool {
        LINK.get()
    }

    /// 새 창에 넘길 설정은 원래 탭의 스크립트 · 메시지 통로를 함께 쓴다. 탭마다 따로 걸고 떼도록 새것으로 바꾼다.
    pub fn own_scripts(configuration: *mut c_void) {
        // 새 창 요청이 넘긴 살아 있는 WKWebViewConfiguration이다.
        unsafe {
            let own: *mut AnyObject = msg_send![class!(WKUserContentController), new];
            let _: () = msg_send![configuration as *mut AnyObject, setUserContentController: own];
            let _: () = msg_send![own, release];
        }
    }
}

#[cfg(target_os = "macos")]
pub use imp::{answer, from_link, hook, own_scripts};
