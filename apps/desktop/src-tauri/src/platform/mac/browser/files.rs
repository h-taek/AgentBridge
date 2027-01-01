//! 확장자로 MIME 알아내기.

pub fn mime_for_extension(ext: &str) -> String {
    use objc2::{class, msg_send, runtime::AnyObject};
    use std::ffi::CString;
    #[link(name = "UniformTypeIdentifiers", kind = "framework")]
    unsafe extern "C" {}
    let Ok(ext) = CString::new(ext) else {
        return String::new();
    };
    unsafe {
        let text: *mut AnyObject = msg_send![class!(NSString), stringWithUTF8String:ext.as_ptr()];
        let ty: *mut AnyObject = msg_send![class!(UTType), typeWithFilenameExtension:text];
        if ty.is_null() {
            return String::new();
        }
        let mime: *mut AnyObject = msg_send![ty, preferredMIMEType];
        super::native::string(mime)
    }
}
