//! 탭 웹뷰의 User-Agent와 화면 색상.

use crate::browser::emulation::Scheme;

pub fn apply(ptr: *mut std::ffi::c_void, user_agent: Option<String>, scheme: Scheme) {
    use objc2::{class, msg_send, runtime::AnyObject};
    use std::ptr::null_mut;
    unsafe {
        let view = ptr as *mut AnyObject;
        let ua: *mut AnyObject = match user_agent {
            Some(s) => {
                let obj: *mut AnyObject = msg_send![class!(NSString), alloc];
                let obj: *mut AnyObject =
                    msg_send![obj, initWithBytes:s.as_ptr(), length:s.len(), encoding:4usize];
                msg_send![obj, autorelease]
            }
            None => null_mut(),
        };
        let appearance: *mut AnyObject = match scheme {
            Scheme::System => null_mut(),
            _ => {
                let name = match scheme {
                    Scheme::Light => c"NSAppearanceNameAqua",
                    Scheme::Dark => c"NSAppearanceNameDarkAqua",
                    Scheme::System => unreachable!(),
                };
                let name: *mut AnyObject =
                    msg_send![class!(NSString), stringWithUTF8String:name.as_ptr()];
                msg_send![class!(NSAppearance), appearanceNamed:name]
            }
        };
        let _: () = msg_send![view, setCustomUserAgent:ua];
        let _: () = msg_send![view, setAppearance:appearance];
    }
}
