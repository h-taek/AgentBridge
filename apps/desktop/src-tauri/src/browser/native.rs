//! 탭 웹뷰(WKWebView)에 직접 닿는 일: 둥근 모서리, 지금 상태 읽기, 이동 기록 이동, 사진. 모두 `with_webview`가 넘겨 준
//! WKWebView 포인터로 메인 스레드에서 한다. 이 파일의 `unsafe`는 전부 "포인터가 그 클로저 안에서 살아 있는 WKWebView다"에 기댄다.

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
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr::null_mut;
    use std::sync::Mutex;

    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use tokio::sync::oneshot;

    use super::PageState;
    use crate::error::{AppError, AppResult, UNAVAILABLE};

    /// 안전한 곳에서 부르는 짧은 틀: `ptr`을 WKWebView 참조로 본다.
    unsafe fn view<'a>(ptr: *mut c_void) -> &'a AnyObject {
        unsafe { &*(ptr as *mut AnyObject) }
    }

    /// NSString 포인터 → Rust 문자열. 널이면 빈 문자열이다.
    unsafe fn string(ns: *mut AnyObject) -> String {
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
            }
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

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::ffi::c_void;

    use tokio::sync::oneshot;

    use super::PageState;
    use crate::error::{AppError, AppResult, UNAVAILABLE};

    pub fn round_bottom_corners(_ptr: *mut c_void, _radius: f64) {}

    pub fn read_state(_ptr: *mut c_void) -> PageState {
        PageState::default()
    }

    pub fn go(_ptr: *mut c_void, _dir: i32) {}

    pub fn snapshot(_ptr: *mut c_void, tx: oneshot::Sender<AppResult<String>>) {
        let _ = tx.send(Err(AppError::new(UNAVAILABLE, "macOS에서만 된다")));
    }
}

pub use imp::{go, read_state, round_bottom_corners, snapshot};
