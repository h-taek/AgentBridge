//! 모니터와 스크롤 막대.

use block2::RcBlock;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;

/// 이 앱의 스크롤 막대를 스크롤하는 동안만 뜨는 방식으로 고정한다. 웹뷰는 AppKit의 막대 방식을 따르고, 시스템 설정이 '자동'이면 마우스를
/// 연결할 때 늘 보이는 막대로 바뀐다. 앱 자신의 설정값이 시스템 값보다 앞선다. 첫 창을 만들기 전에 부른다.
pub fn use_overlay_scrollbars() {
    let value = NSString::from_str("WhenScrolling");
    let key = NSString::from_str("AppleShowScrollBars");
    unsafe {
        let defaults: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
        let _: () = msg_send![defaults, setObject: &*value, forKey: &*key];
    }
}

/// 모니터 구성이 바뀔 때마다 부른다. 앱이 끝날 때까지 듣는다.
pub fn on_change(changed: impl Fn() + 'static) {
    let block = RcBlock::new(move |_note: *mut AnyObject| changed());
    let name = NSString::from_str("NSApplicationDidChangeScreenParametersNotification");
    // 알림 센터가 블록을 복사해 쥐고, 돌려준 관찰자도 센터가 붙잡는다.
    unsafe {
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        let _: *mut AnyObject = msg_send![
            center,
            addObserverForName: &*name,
            object: std::ptr::null_mut::<AnyObject>(),
            queue: std::ptr::null_mut::<AnyObject>(),
            usingBlock: &*block,
        ];
    }
}
