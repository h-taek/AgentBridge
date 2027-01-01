//! 확장자로 MIME 알아내기.

use windows::Win32::UI::Shell::{ASSOCF_NONE, ASSOCSTR_CONTENTTYPE, AssocQueryStringW};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// 모르는 확장자면 빈 글이다.
pub fn mime_for_extension(ext: &str) -> String {
    let ext = HSTRING::from(format!(".{ext}"));
    let mut text = [0u16; 256];
    let mut len = text.len() as u32;
    // SAFETY: 버퍼와 그 크기를 함께 넘긴다. 길이에는 끝의 0이 들어 있다.
    let found = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_CONTENTTYPE,
            &ext,
            PCWSTR::null(),
            Some(PWSTR(text.as_mut_ptr())),
            &mut len,
        )
    };
    if found.is_ok() {
        String::from_utf16_lossy(&text[..len.saturating_sub(1) as usize])
    } else {
        String::new()
    }
}
