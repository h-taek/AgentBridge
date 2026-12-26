//! 탭 웹뷰(WKWebView)에 직접 닿는 일: 둥근 모서리, 지금 상태 읽기, 이동 기록 이동, 사진. 모두 `with_webview`가 넘겨 준
//! WKWebView 포인터로 메인 스레드에서 한다. 이 파일의 `unsafe`는 전부 "포인터가 그 클로저 안에서 살아 있는 WKWebView다"에 기댄다.
//! 이동 시작·실패 알림(`hook_navigation`)은 wry가 받지 않는 WKNavigationDelegate 메서드를 wry의 위임 클래스에 덧붙여 받는다.

use serde::Serialize;

/// 웹뷰의 지금 상태(주소 칸·단추 상태·제목).
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PageState {
    pub url: Option<String>,
    pub title: String,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub loading: bool,
    /// 불러온 정도 0~1(WKWebView `estimatedProgress`). 주소 칸 아래 진행 막대가 따른다.
    pub progress: f64,
}

/// 탭 웹뷰의 메인 프레임 이동 알림(WKNavigationDelegate는 메인 프레임 이동만 알린다).
#[derive(Debug, Clone, PartialEq)]
pub enum NavSignal {
    /// 이동을 시작했다(`didStartProvisionalNavigation`).
    Started,
    /// 이동이 실패했다(`didFailProvisionalNavigation`·`didFailNavigation`). 실패로 볼지는 `policy::is_load_failure`가 가른다.
    Failed {
        domain: String,
        code: i64,
        message: String,
        url: Option<String>,
    },
}

/// 알림을 받는 곳: (WKWebView 포인터 값, 알림). 어느 탭 웹뷰인지는 받는 쪽이 포인터로 찾는다(메인 웹뷰도 같은 위임 클래스를 쓴다).
pub type NavSink = Box<dyn Fn(usize, NavSignal) + Send + Sync>;

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr::null_mut;
    use std::sync::Mutex;

    use block2::RcBlock;
    use objc2::runtime::{AnyObject, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::NSSize;
    use tokio::sync::oneshot;

    use super::PageState;
    use crate::error::{AppError, AppResult, UNAVAILABLE};

    /// 안전한 곳에서 부르는 짧은 틀: `ptr`을 WKWebView 참조로 본다.
    pub(super) unsafe fn view<'a>(ptr: *mut c_void) -> &'a AnyObject {
        unsafe { &*(ptr as *mut AnyObject) }
    }

    /// C 문자열 → NSString(자동 해제).
    pub(super) unsafe fn nsstring(s: &CStr) -> *mut AnyObject {
        unsafe { msg_send![class!(NSString), stringWithUTF8String: s.as_ptr()] }
    }

    /// NSString 포인터 → Rust 문자열. 널이면 빈 문자열이다.
    pub(super) unsafe fn string(ns: *mut AnyObject) -> String {
        if ns.is_null() {
            return String::new();
        }
        let c: *const c_char = unsafe { msg_send![&*ns, UTF8String] };
        if c.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(c) }.to_string_lossy().into_owned()
    }

    /// 아래쪽 모서리만 둥글린다(탭 웹뷰는 위쪽 바 밑에 붙어 카드 아래 모서리만 닿는다).
    /// 레이어 좌표가 뒤집혀 있는지(`isGeometryFlipped`)에 따라 '아래' 모서리 마스크가 달라서 그것을 묻고 고른다.
    pub fn round_bottom_corners(ptr: *mut c_void, radius: f64) {
        unsafe {
            let wv = view(ptr);
            let _: () = msg_send![wv, setWantsLayer: true];
            let layer: *mut AnyObject = msg_send![wv, layer];
            if layer.is_null() {
                return;
            }
            let layer = &*layer;
            let flipped: bool = msg_send![layer, isGeometryFlipped];
            // CACornerMask: MinXMinY=1, MaxXMinY=2, MinXMaxY=4, MaxXMaxY=8. 뒤집힌 레이어에서는 MaxY가 아래다.
            let mask: usize = if flipped { 4 | 8 } else { 1 | 2 };
            let _: () = msg_send![layer, setCornerRadius: radius];
            let _: () = msg_send![layer, setMaskedCorners: mask];
            let _: () = msg_send![layer, setMasksToBounds: true];
        }
    }

    /// 트랙패드 핀치로 확대할 수 있게 한다(WKWebView `allowsMagnification`).
    pub fn allow_magnification(ptr: *mut c_void) {
        unsafe {
            let _: () = msg_send![view(ptr), setAllowsMagnification: true];
        }
    }

    /// 창이 다른 창에 덮여도 페이지를 계속 그리게 한다. WebKit의 비공개 설정이라 없으면 그대로 둔다.
    pub fn draw_while_covered(ptr: *mut c_void, on: bool) {
        unsafe {
            let wv = view(ptr);
            let set = sel!(_setWindowOcclusionDetectionEnabled:);
            let known: bool = msg_send![wv, respondsToSelector: set];
            if known {
                let _: () = msg_send![wv, _setWindowOcclusionDetectionEnabled: !on];
            }
        }
    }

    pub fn read_state(ptr: *mut c_void) -> PageState {
        unsafe {
            let wv = view(ptr);
            let url: *mut AnyObject = msg_send![wv, URL];
            let url = if url.is_null() {
                None
            } else {
                let abs: *mut AnyObject = msg_send![&*url, absoluteString];
                Some(string(abs))
            };
            let title: *mut AnyObject = msg_send![wv, title];
            PageState {
                url,
                title: string(title),
                can_go_back: msg_send![wv, canGoBack],
                can_go_forward: msg_send![wv, canGoForward],
                loading: msg_send![wv, isLoading],
                progress: msg_send![wv, estimatedProgress],
            }
        }
    }

    /// 페이지를 `scale`배로 보인다. `fixed`(고정한 뷰포트 크기)가 있으면 페이지를 그 크기로 배치한 뒤 통째로 줄인다. `pageZoom`은
    /// 줄인 글자를 9px에서 멈춰 상자만 작아지므로 줄바꿈과 배치가 달라진다(research/13 19절). `renew`면 배치 크기를 풀었다 다시
    /// 건다 — 다른 사이트로 가면 새 웹 프로세스가 그 값을 잊는데, 같은 값을 걸면 WebKit이 보내지 않는다. WebKit의 비공개 설정이라
    /// 없으면 `pageZoom`으로 한다.
    pub fn set_scale(ptr: *mut c_void, scale: f64, fixed: Option<(u32, u32)>, renew: bool) {
        const VIEW_SIZE: usize = 0;
        const FIXED_SIZE: usize = 1;
        unsafe {
            let wv = view(ptr);
            let has = |s: Sel| -> bool { msg_send![wv, respondsToSelector: s] };
            let known = has(sel!(_setViewScale:))
                && has(sel!(_setLayoutMode:))
                && has(sel!(_setFixedLayoutSize:));
            let fixed = fixed.filter(|_| known);
            if known && (renew || fixed.is_none()) {
                let _: () = msg_send![wv, _setLayoutMode: VIEW_SIZE];
                let _: () = msg_send![wv, _setFixedLayoutSize: NSSize::new(0.0, 0.0)];
            }
            if let Some((width, height)) = fixed {
                let size = NSSize::new(f64::from(width), f64::from(height));
                let _: () = msg_send![wv, _setFixedLayoutSize: size];
                let _: () = msg_send![wv, _setLayoutMode: FIXED_SIZE];
            }
            if known {
                let whole = if fixed.is_some() { scale } else { 1.0 };
                let _: () = msg_send![wv, _setViewScale: whole];
            }
            let page = if fixed.is_some() { 1.0 } else { scale };
            let _: () = msg_send![wv, setPageZoom: page];
        }
    }

    /// 페이지의 CSS 1px이 웹뷰에서 차지하는 크기(`set_scale`이 건 배율).
    pub fn page_zoom(ptr: *mut c_void) -> f64 {
        unsafe {
            let wv = view(ptr);
            let page: f64 = msg_send![wv, pageZoom];
            let known: bool = msg_send![wv, respondsToSelector: sel!(_viewScale)];
            let whole: f64 = if known {
                msg_send![wv, _viewScale]
            } else {
                1.0
            };
            page * whole
        }
    }

    /// `dir` < 0이면 뒤로, > 0이면 앞으로.
    pub fn go(ptr: *mut c_void, dir: i32) {
        unsafe {
            let wv = view(ptr);
            let _: *mut AnyObject = if dir < 0 {
                msg_send![wv, goBack]
            } else {
                msg_send![wv, goForward]
            };
        }
    }

    /// 지금 보이는 모습을 PNG(base64)로 찍는다. 완료 콜백이 오면 `tx`로 넘긴다.
    pub fn snapshot(ptr: *mut c_void, tx: oneshot::Sender<AppResult<String>>) {
        let tx = Mutex::new(Some(tx));
        let block = RcBlock::new(move |image: *mut AnyObject, _error: *mut AnyObject| {
            let answer = if image.is_null() {
                Err(AppError::new(UNAVAILABLE, "웹뷰의 사진을 찍지 못했다"))
            } else {
                // NSImage → TIFF → PNG → base64. 모두 이 콜백 안에서 쓰고 버린다.
                unsafe {
                    let tiff: *mut AnyObject = msg_send![&*image, TIFFRepresentation];
                    let rep: *mut AnyObject =
                        msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff];
                    if rep.is_null() {
                        Err(AppError::new(UNAVAILABLE, "사진을 PNG로 바꾸지 못했다"))
                    } else {
                        // NSBitmapImageFileTypePNG = 4
                        let png: *mut AnyObject = msg_send![
                            &*rep,
                            representationUsingType: 4usize,
                            properties: null_mut::<AnyObject>()
                        ];
                        if png.is_null() {
                            Err(AppError::new(UNAVAILABLE, "사진을 PNG로 바꾸지 못했다"))
                        } else {
                            let b64: *mut AnyObject =
                                msg_send![&*png, base64EncodedStringWithOptions: 0usize];
                            Ok(string(b64))
                        }
                    }
                }
            };
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(answer);
            }
        });
        unsafe {
            let wv = view(ptr);
            let _: () = msg_send![
                wv,
                takeSnapshotWithConfiguration: null_mut::<AnyObject>(),
                completionHandler: &*block
            ];
        }
    }
}

#[cfg(target_os = "macos")]
mod ua {
    use std::ffi::{CString, c_void};
    use std::sync::Mutex;

    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    fn nsstring(s: &str) -> *mut AnyObject {
        let c = CString::new(s).expect("NUL 없는 상수");
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
    }

    /// 웹뷰의 기본 User-Agent(`navigator.userAgent`)를 읽어 `done`에 넘긴다. 읽지 못하면 부르지 않는다.
    pub fn default_user_agent(ptr: *mut c_void, done: impl FnOnce(String) + 'static) {
        let done = Mutex::new(Some(done));
        let block = RcBlock::new(move |result: *mut AnyObject, _error: *mut AnyObject| {
            if result.is_null() {
                return;
            }
            // 이 콜백 안의 `unsafe`는 "WebKit이 넘긴 result가 살아 있는 객체다"에 기댄다.
            let is_string: bool = unsafe { msg_send![&*result, isKindOfClass: class!(NSString)] };
            if !is_string {
                return;
            }
            let text = unsafe { super::imp::string(result) };
            if let Some(f) = done.lock().unwrap().take() {
                f(text);
            }
        });
        unsafe {
            let wv = super::imp::view(ptr);
            let _: () = msg_send![
                wv,
                evaluateJavaScript: nsstring("navigator.userAgent"),
                completionHandler: &*block
            ];
        }
    }

    /// 시스템 Safari의 버전(CFBundleShortVersionString, 예: 26.2). Safari는 macOS에 딸려 와 같은 WebKit을 쓴다.
    pub fn safari_version() -> Option<String> {
        unsafe {
            let bundle: *mut AnyObject =
                msg_send![class!(NSBundle), bundleWithPath: nsstring("/Applications/Safari.app")];
            if bundle.is_null() {
                return None;
            }
            let v: *mut AnyObject = msg_send![
                &*bundle,
                objectForInfoDictionaryKey: nsstring("CFBundleShortVersionString")
            ];
            let text = super::imp::string(v);
            (!text.is_empty()).then_some(text)
        }
    }
}

#[cfg(target_os = "macos")]
pub use ua::{default_user_agent, safari_version};

#[cfg(target_os = "macos")]
mod nav {
    //! wry의 위임 클래스(`WryNavigationDelegate`)에 이동 시작·실패 메서드를 덧붙인다. wry가 이 셋을 구현하지 않아 덧붙이기가
    //! 성공하고, 이미 있으면(`class_addMethod`가 NO) 아무것도 바꾸지 않는다. WebKit은 위임을 걸 때 어느 메서드가 있는지 읽어
    //! 두므로 덧붙이기는 탭 웹뷰를 만들기 전에 한다(메인 웹뷰는 그 전에 걸려 이 알림을 받지 않는다).
    use std::ffi::{CStr, c_char, c_void};
    use std::sync::OnceLock;

    use objc2::ffi::class_addMethod;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{msg_send, sel};

    use super::{NavSignal, NavSink};

    static SINK: OnceLock<NavSink> = OnceLock::new();

    fn send(webview: *mut AnyObject, signal: NavSignal) {
        if let Some(sink) = SINK.get() {
            sink(webview as usize, signal);
        }
    }

    extern "C-unwind" fn did_start(
        _this: *mut AnyObject,
        _sel: Sel,
        webview: *mut AnyObject,
        _nav: *mut AnyObject,
    ) {
        send(webview, NavSignal::Started);
    }

    extern "C-unwind" fn did_fail(
        _this: *mut AnyObject,
        _sel: Sel,
        webview: *mut AnyObject,
        _nav: *mut AnyObject,
        error: *mut AnyObject,
    ) {
        if error.is_null() {
            return;
        }
        // WebKit이 넘긴 error가 살아 있는 NSError다.
        let signal = unsafe {
            let error = &*error;
            let code: isize = msg_send![error, code];
            let domain: *mut AnyObject = msg_send![error, domain];
            let message: *mut AnyObject = msg_send![error, localizedDescription];
            let info: *mut AnyObject = msg_send![error, userInfo];
            let url = if info.is_null() {
                None
            } else {
                let key = super::imp::nsstring(c"NSErrorFailingURLStringKey");
                let v: *mut AnyObject = msg_send![&*info, objectForKey: key];
                let text = super::imp::string(v);
                (!text.is_empty()).then_some(text)
            };
            NavSignal::Failed {
                domain: super::imp::string(domain),
                code: code as i64,
                message: super::imp::string(message),
                url,
            }
        };
        send(webview, signal);
    }

    /// 한 번만 건다. 위임 클래스는 이미 떠 있는 웹뷰 `ptr`(메인 웹뷰)의 위임 객체에서 얻는다 — wry가 같은 클래스를 모든 웹뷰에
    /// 쓰고, 등록 이름은 wry가 정하므로 이름으로 찾지 않는다. 위임이 없으면 걸지 않고 false다.
    pub fn hook_navigation(ptr: *mut c_void, sink: impl FnOnce() -> NavSink) -> bool {
        if SINK.get().is_some() {
            return true;
        }
        // `ptr`은 살아 있는 WKWebView다(이 파일 머리말).
        let delegate: *mut AnyObject =
            unsafe { msg_send![super::imp::view(ptr), navigationDelegate] };
        if delegate.is_null() {
            return false;
        }
        let cls: &AnyClass = unsafe { &*delegate }.class();
        if SINK.set(sink()).is_err() {
            return true;
        }
        let cls = cls as *const AnyClass as *mut AnyClass;
        let add = |sel: Sel, imp: Imp, types: &CStr| unsafe {
            class_addMethod(cls, sel, imp, types.as_ptr() as *const c_char);
        };
        // 형식 문자열: 돌려주는 값 void(v), self(@), _cmd(:), 객체 인자들(@).
        type Start = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject);
        type Fail = extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
        );
        let start: Imp = unsafe { std::mem::transmute::<Start, Imp>(did_start) };
        let fail: Imp = unsafe { std::mem::transmute::<Fail, Imp>(did_fail) };
        add(
            sel!(webView:didStartProvisionalNavigation:),
            start,
            c"v@:@@",
        );
        add(
            sel!(webView:didFailProvisionalNavigation:withError:),
            fail,
            c"v@:@@@",
        );
        add(sel!(webView:didFailNavigation:withError:), fail, c"v@:@@@");
        true
    }
}

#[cfg(target_os = "macos")]
pub use nav::hook_navigation;

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::ffi::c_void;

    use tokio::sync::oneshot;

    use super::PageState;
    use crate::error::{AppError, AppResult, UNAVAILABLE};

    pub fn round_bottom_corners(_ptr: *mut c_void, _radius: f64) {}

    pub fn allow_magnification(_ptr: *mut c_void) {}
    pub fn draw_while_covered(_ptr: *mut c_void, _on: bool) {}

    pub fn read_state(_ptr: *mut c_void) -> PageState {
        PageState::default()
    }

    pub fn set_scale(_ptr: *mut c_void, _scale: f64, _fixed: Option<(u32, u32)>, _renew: bool) {}

    pub fn page_zoom(_ptr: *mut c_void) -> f64 {
        1.0
    }

    pub fn go(_ptr: *mut c_void, _dir: i32) {}

    pub fn snapshot(_ptr: *mut c_void, tx: oneshot::Sender<AppResult<String>>) {
        let _ = tx.send(Err(AppError::new(UNAVAILABLE, "macOS에서만 된다")));
    }

    pub fn hook_navigation(_ptr: *mut c_void, _sink: impl FnOnce() -> super::NavSink) -> bool {
        false
    }
}

#[cfg(not(target_os = "macos"))]
pub use imp::hook_navigation;

pub use imp::{
    allow_magnification, draw_while_covered, go, page_zoom, read_state, round_bottom_corners,
    set_scale, snapshot,
};

#[cfg(target_os = "macos")]
pub(super) unsafe fn string_for_world(value: *mut objc2::runtime::AnyObject) -> String {
    unsafe { imp::string(value) }
}
