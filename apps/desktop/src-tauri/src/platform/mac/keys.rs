//! 앱의 키 입력을 웹뷰보다 먼저 보기.

use block2::RcBlock;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

/// NSEventMaskKeyDown
const KEY_DOWN_MASK: u64 = 1 << 10;

/// 초점 응답자에서 위로 올라가며 처음 만나는 WKWebView의 주소. 웹뷰 밖이면 0.
unsafe fn focused_web_view(event: &AnyObject) -> usize {
    unsafe {
        let window: *mut AnyObject = msg_send![event, window];
        if window.is_null() {
            return 0;
        }
        let mut v: *mut AnyObject = msg_send![&*window, firstResponder];
        while !v.is_null() {
            let is_view: bool = msg_send![&*v, isKindOfClass: class!(NSView)];
            if !is_view {
                return 0;
            }
            let is_web: bool = msg_send![&*v, isKindOfClass: class!(WKWebView)];
            if is_web {
                return v as usize;
            }
            v = msg_send![&*v, superview];
        }
        0
    }
}

/// 앱의 키 입력(keyDown)을 웹뷰에 넘기기 전에 본다. `take(수식키, 자판 위치, 초점 웹뷰 주소)`가 참이면 그 입력을 버린다.
/// 앱이 사는 동안 둔다.
pub fn watch(take: impl Fn(u64, u16, usize) -> bool + 'static) {
    let block = RcBlock::new(move |event: *mut AnyObject| -> *mut AnyObject {
        if event.is_null() {
            return event;
        }
        // 이 블록 안의 `unsafe`는 "AppKit이 넘긴 event가 살아 있는 NSEvent다"에 기댄다.
        if super::browser::input::returned(unsafe { &*event }) {
            return std::ptr::null_mut();
        }
        let (flags, key_code, view) = unsafe {
            let e = &*event;
            let flags: usize = msg_send![e, modifierFlags];
            let key_code: u16 = msg_send![e, keyCode];
            (flags as u64, key_code, focused_web_view(e))
        };
        if take(flags, key_code, view) {
            std::ptr::null_mut()
        } else {
            event
        }
    });
    unsafe {
        let monitor: *mut AnyObject = msg_send![
            class!(NSEvent),
            addLocalMonitorForEventsMatchingMask: KEY_DOWN_MASK,
            handler: &*block
        ];
        if monitor.is_null() {
            tracing::warn!("키 입력 모니터를 걸지 못했다");
            return;
        }
        // 모니터는 앱이 끝날 때까지 둔다. 돌려받은 객체를 붙잡아 풀리지 않게 한다.
        let _: *mut AnyObject = msg_send![&*monitor, retain];
    }
    std::mem::forget(block);
}
