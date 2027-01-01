//! 앱 창: 제목 줄, 앞으로 꺼내기, 메뉴, 새 창 웹뷰에 거는 것.

use std::ffi::c_void;
use std::path::Path;
use std::sync::OnceLock;

use block2::Block;
use objc2::ffi::{
    OBJC_ASSOCIATION_ASSIGN, class_replaceMethod, objc_getAssociatedObject,
    objc_setAssociatedObject,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSLocale, NSString};
use tokio::sync::oneshot;

use tauri::webview::{NewWindowFeatures, ScrollBarStyle};
use tauri::{
    AppHandle, LogicalPosition, Manager, Runtime, TitleBarStyle, Webview, WebviewWindowBuilder,
    Window,
};

/// 제목 줄(28px) 가운데에 신호등을 놓는 자리.
const LIGHTS: (f64, f64) = (14.0, 11.0);

/// 웹 엔진을 띄울 때의 인자(Windows의 WebView2만 쓴다).
pub const ENGINE_ARGS: &str = "";
/// 스크롤 막대는 앱 전체로 정한다(`display::use_overlay_scrollbars`).
pub const SCROLL_BARS: ScrollBarStyle = ScrollBarStyle::Default;
/// 웹 엔진의 단축키가 없다. 개발자 도구는 오른쪽 메뉴로 연다.
pub fn prepare_host(_webview: *mut c_void) {}

/// 끌어 놓은 위치를 나눌 값. 창 안 포인트로 온다.
pub fn drop_scale<R: Runtime>(_webview: &Webview<R>) -> f64 {
    1.0
}

/// 배포한 앱의 화면 주소.
#[cfg(test)]
pub const APP_URL: &str = "tauri://localhost";

/// 제목 줄과 창 바탕을 화면이 그리게 한다. 신호등은 시스템이 그린다.
pub fn bare_title<'a, R: Runtime, M: Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
    builder
        .title_bar_style(TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(LogicalPosition::new(LIGHTS.0, LIGHTS.1))
        .transparent(true)
}

/// 최대화 단추는 시스템이 그린다.
pub fn set_snap_button(_main: super::View, _button: Option<[f64; 4]>) {}

/// 새 창 웹뷰가 메인 웹뷰의 스크립트와 명령 통로를 나눠 쓰지 않게 새 것을 쥐여 준다.
pub fn own_controller(features: &NewWindowFeatures) {
    // WebKit이 넘긴 살아 있는 설정이다. 설정이 새 통로를 붙잡고(+1), 우리 몫은 놓는다.
    unsafe {
        let config: *const AnyObject =
            (&*features.opener().target_configuration as *const _) as *const AnyObject;
        let fresh: *mut AnyObject = msg_send![class!(WKUserContentController), new];
        let _: () = msg_send![config, setUserContentController: fresh];
        let _: () = msg_send![fresh, release];
    }
}

/// 이 웹뷰의 최상위 문서가 빈 문서에서 다른 주소로 가지 못하게 한다. wry의 이동 훅은 안쪽 틀의 이동과 가리지 못해 위임 메서드 앞에서
/// 거른다. 위임 클래스는 웹뷰가 모두 나눠 쓰므로 표시해 둔 웹뷰에만 적용한다.
pub fn stay_blank(view: *mut c_void) {
    type Decide =
        unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject, *mut AnyObject, *mut c_void);
    static MARK: u8 = 0;
    static ORIGINAL: OnceLock<Decide> = OnceLock::new();

    unsafe extern "C-unwind" fn decide(
        this: &AnyObject,
        sel: Sel,
        view: *mut AnyObject,
        action: *mut AnyObject,
        handler: *mut c_void,
    ) {
        // WebKit이 넘긴 살아 있는 객체들이다. 위임의 원래 메서드는 같은 모양이다.
        unsafe {
            if !objc_getAssociatedObject(view, (&raw const MARK).cast()).is_null() {
                let frame: *mut AnyObject = msg_send![action, targetFrame];
                let top: bool = !frame.is_null() && msg_send![frame, isMainFrame];
                let request: *mut AnyObject = msg_send![action, request];
                let url: *mut AnyObject = msg_send![request, URL];
                let scheme: Option<Retained<NSString>> = msg_send![url, scheme];
                if top && scheme.is_none_or(|s| s.to_string() != "about") {
                    (*handler.cast::<Block<dyn Fn(isize)>>()).call((0 /* Cancel */,));
                    return;
                }
            }
            if let Some(original) = ORIGINAL.get() {
                original(this, sel, view, action, handler);
            }
        }
    }

    // with_webview가 넘긴 살아 있는 웹뷰다. 표시는 웹뷰와 함께 사라진다.
    unsafe {
        let view = view as *mut AnyObject;
        objc_setAssociatedObject(
            view,
            (&raw const MARK).cast(),
            (class!(NSObject) as *const _ as *mut AnyObject).cast(),
            OBJC_ASSOCIATION_ASSIGN,
        );
        let delegate: *mut AnyObject = msg_send![view, navigationDelegate];
        let class = (*delegate).class();
        let sel = sel!(webView:decidePolicyForNavigationAction:decisionHandler:);
        ORIGINAL.get_or_init(|| {
            let original = class
                .instance_method(sel)
                .expect("wry의 위임이 가진 메서드다")
                .implementation();
            class_replaceMethod(
                class as *const AnyClass as *mut AnyClass,
                sel,
                std::mem::transmute::<Decide, Imp>(decide),
                c"v@:@@@?".as_ptr(),
            );
            std::mem::transmute::<Imp, Decide>(original)
        });
    }
}

/// 창 안에서 앱 화면이 키 입력을 받게 한다. 창의 순서와 앞에 있는 앱은 바꾸지 않는다.
pub fn take_keyboard(view: *mut c_void) {
    // with_webview가 넘긴 살아 있는 웹뷰다.
    unsafe {
        let view = view as *mut AnyObject;
        let window: *mut AnyObject = msg_send![view, window];
        if !window.is_null() {
            let _: Bool = msg_send![window, makeFirstResponder: view];
        }
    }
}

/// 메인 스레드에서만 부른다.
pub fn bring_forward<R: Runtime>(window: &Window<R>) {
    let Ok(ns_window) = window.ns_window() else {
        return;
    };
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let active: bool = msg_send![app, isActive];
        if active {
            let nil = std::ptr::null_mut::<AnyObject>();
            let _: () = msg_send![ns_window as *mut AnyObject, makeKeyAndOrderFront: nil];
        }
    }
}

/// 새 창이 있는 동안에는 메인 창이 가려져도 메인 화면의 타이머를 늦추지 않는다. 새 창의 탭도 그 타이머로 돈다. WebKit의 비공개
/// 설정이라 없으면 그대로 둔다.
pub fn keep_timers<R: Runtime>(app: &AppHandle<R>, on: bool) {
    let Some(main) = app.get_webview("main") else {
        return;
    };
    let _ = main.with_webview(move |platform| unsafe {
        let config: *mut AnyObject = msg_send![platform.inner() as *mut AnyObject, configuration];
        let preferences: *mut AnyObject = msg_send![config, preferences];
        let known: bool = msg_send![
            preferences,
            respondsToSelector: sel!(_setHiddenPageDOMTimerThrottlingEnabled:)
        ];
        if known {
            let _: () = msg_send![preferences, _setHiddenPageDOMTimerThrottlingEnabled: !on];
        }
    });
}

/// 웹 인스펙터로 볼 수 있게 한다.
pub fn set_inspectable(webview: *mut c_void, on: bool) {
    // with_webview가 준 살아 있는 WKWebView다. `setInspectable:`은 macOS 13.3부터 있다.
    unsafe {
        let webview = webview as *mut AnyObject;
        let known: bool = msg_send![webview, respondsToSelector: sel!(setInspectable:)];
        if known {
            let _: () = msg_send![webview, setInspectable: on];
        }
    }
}

/// 사용자가 보는 시스템 언어가 한국어인가.
pub fn prefers_korean() -> bool {
    NSLocale::preferredLanguages()
        .firstObject()
        .is_some_and(|l| l.to_string().starts_with("ko"))
}

/// 앱 메뉴. 편집 메뉴(⌘C·⌘V·⌘X·⌘A·⌘Z)가 있어야 WKWebView가 그 단축키를 처리한다. 기본 메뉴에서 Quit만 확인 흐름으로 바꾼다.
pub fn set_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    app.set_menu(super::quit::app_menu(app)?)?;
    Ok(())
}

/// 웹뷰의 웹 프로세스가 죽은 것을 알린다.
pub fn on_web_process_gone<R: Runtime>(
    builder: tauri::Builder<R>,
    gone: impl Fn(&Webview<R>) + Send + Sync + 'static,
) -> tauri::Builder<R> {
    builder.on_web_content_process_terminate(gone)
}

/// 지금 Shift가 눌려 있는가(NSEventModifierFlagShift = 1 << 17).
pub fn shift_down() -> bool {
    let flags: usize = unsafe { msg_send![class!(NSEvent), modifierFlags] };
    flags & (1 << 17) != 0
}

/// 창을 PNG로 찍는다(검사 통로). 다른 창에 가려져 있어도 된다.
pub async fn shot<R: Runtime>(window: &Window<R>, path: &Path) -> Result<(), String> {
    let ns_window = window.ns_window().map_err(|e| e.to_string())? as usize;
    let (tx, rx) = oneshot::channel();
    window
        .run_on_main_thread(move || {
            // NSWindow.windowNumber가 CGWindowID와 같다. AppKit 객체는 메인 스레드에서 읽는다.
            let number: isize = unsafe { msg_send![ns_window as *mut AnyObject, windowNumber] };
            let _ = tx.send(number);
        })
        .map_err(|e| e.to_string())?;
    let number = rx.await.map_err(|e| e.to_string())?;
    let status = tokio::process::Command::new("screencapture")
        .args(["-x", "-o", "-l", &number.to_string()])
        .arg(path)
        .status()
        .await
        .map_err(|e| e.to_string())?;
    if status.success() && path.is_file() {
        Ok(())
    } else {
        Err(format!(
            "screencapture가 사진을 만들지 못했다({status}). 화면 기록 권한이 필요할 수 있다"
        ))
    }
}
