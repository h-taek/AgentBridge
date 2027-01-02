//! 앱의 키 입력을 웹뷰보다 먼저 보기.

use block2::RcBlock;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

/// 단축키 글의 키 이름(화면 `keyOf`가 내는 글자) → macOS 자판 위치 코드(kVK_*). 화면처럼 자판 배열과 입력기에 상관없이 위치로 맞춘다.
pub const CODES: [(&str, u16); 52] = [
    ("a", 0),
    ("s", 1),
    ("d", 2),
    ("f", 3),
    ("h", 4),
    ("g", 5),
    ("z", 6),
    ("x", 7),
    ("c", 8),
    ("v", 9),
    ("b", 11),
    ("q", 12),
    ("w", 13),
    ("e", 14),
    ("r", 15),
    ("y", 16),
    ("t", 17),
    ("1", 18),
    ("2", 19),
    ("3", 20),
    ("4", 21),
    ("6", 22),
    ("5", 23),
    ("=", 24),
    ("9", 25),
    ("7", 26),
    ("-", 27),
    ("8", 28),
    ("0", 29),
    ("]", 30),
    ("o", 31),
    ("u", 32),
    ("[", 33),
    ("i", 34),
    ("p", 35),
    ("enter", 36),
    ("l", 37),
    ("j", 38),
    ("'", 39),
    ("k", 40),
    (";", 41),
    ("\\", 42),
    (",", 43),
    ("/", 44),
    ("n", 45),
    ("m", 46),
    (".", 47),
    ("tab", 48),
    ("space", 49),
    ("`", 50),
    ("backspace", 51),
    ("escape", 53),
];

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

#[cfg(test)]
mod tests {
    use crate::keys::{CMD, CTRL, Chord, SHIFT, parse};

    // 잡는 결함: 화면이 넘긴 단축키 글을 다른 수식키나 다른 자판 위치로 읽어, 브라우저 탭 안에서 그 키가 안 먹거나 엉뚱한 키가 명령을 부른다.
    // 기대값은 macOS Events.h의 kVK_* 코드와 NSEventModifierFlags다.
    #[test]
    fn reads_bindings_as_the_screen_writes_them() {
        assert_eq!(
            parse("Shift+Ctrl+Tab").unwrap(),
            Chord {
                flags: SHIFT | CTRL,
                key_code: 48
            }
        );
        assert_eq!(
            parse("Cmd+,").unwrap(),
            Chord {
                flags: CMD,
                key_code: 43
            }
        );
        assert_eq!(
            parse("Shift+Cmd+W").unwrap(),
            Chord {
                flags: SHIFT | CMD,
                key_code: 13
            }
        );
        assert!(parse("Hyper+W").is_err());
    }
}
