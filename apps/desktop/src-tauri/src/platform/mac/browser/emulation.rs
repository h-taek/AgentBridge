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

/// 페이지를 그릴 픽셀 배율. 페이지가 `shown`배로 보이고 화면 배율이 `backing`이면 보이는 픽셀을 덮는 가장 작은 정수다. 늘 화면 배율로
/// 그리면 줄여 보이는 큰 페이지가 보이지도 않을 픽셀에 메모리를 몇 배로 쓴다. 소수 배율이면 WebKit이 나눠 그리는 512px 조각 사이에
/// 틈이 비친다. 모자란 픽셀이 1할까지면 흐려 보이지 않으므로 아래 정수를 쓴다.
pub fn density(shown: f64, backing: f64) -> f64 {
    (shown * backing - 0.1).ceil().max(1.0)
}

/// 탭 웹뷰의 User-Agent: 엔진의 기본 문자열(`default`) 뒤에 Safari가 붙이는 꼬리 `Version/<Safari 버전> Safari/<AppleWebKit 번호>`를 더한다.
/// macOS 웹뷰(WKWebView)는 앱이 정하지 않으면 이 꼬리 없이 보내서, 브라우저를 가려 보내는 사이트(구글 검색 등)가 옛 페이지를 준다.
/// 기본 문자열에 이미 `Safari/`가 있거나 AppleWebKit 번호가 없으면 바꾸지 않는다(`None`, 엔진 기본값을 그대로 쓴다).
pub fn with_safari_tail(default: &str, safari_version: &str) -> Option<String> {
    if default.contains(" Safari/") || safari_version.is_empty() {
        return None;
    }
    let webkit = default
        .split_whitespace()
        .find_map(|t| t.strip_prefix("AppleWebKit/"))?;
    Some(format!(
        "{default} Version/{safari_version} Safari/{webkit}"
    ))
}

pub fn iphone_user_agent(default: &str, version: &str) -> Option<String> {
    if version.is_empty() {
        return None;
    }
    let webkit = default
        .split_whitespace()
        .find_map(|s| s.strip_prefix("AppleWebKit/"))?;
    let os = version.replace('.', "_");
    Some(format!(
        "Mozilla/5.0 (iPhone; CPU iPhone OS {os} like Mac OS X) AppleWebKit/{webkit} (KHTML, like Gecko) Version/{version} Mobile/15E148 Safari/{webkit}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 픽셀 배율이 소수라 페이지에 가로세로 틈이 비친다. 탭 폭에 맞춘 1920 폭(1.0125배)을 2배로 그려 메모리를 세 배로 쓴다.
    // 많이 줄인 페이지를 0배로 그린다.
    #[test]
    fn draws_at_the_whole_scale_that_covers_what_shows() {
        assert_eq!(density(0.75, 2.0), 2.0);
        assert_eq!(density(0.50625, 2.0), 1.0);
        assert_eq!(density(0.04, 2.0), 1.0);
    }
    // 잡는 결함: macOS 웹뷰 기본 문자열에 Safari 꼬리를 붙이지 않거나 AppleWebKit 번호를 잘못 옮겨 구글 등이 옛 페이지를 주거나,
    // 이미 꼬리가 있는 엔진(앞으로의 OS)에 한 번 더 붙인다. 기대값은 Safari 26의 실제 User-Agent 형식이다.
    #[test]
    fn appends_the_safari_tail_once() {
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";
        assert_eq!(
            with_safari_tail(mac, "26.2").as_deref(),
            Some(
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.2 Safari/605.1.15"
            )
        );
        assert_eq!(
            with_safari_tail(&format!("{mac} Version/26.2 Safari/605.1.15"), "26.2"),
            None
        );
    }

    // 잡는 결함: iPhone UA가 현재 WebKit이나 Safari 버전 대신 고정된 값을 보낸다.
    #[test]
    fn uses_safari_and_webkit_versions() {
        assert_eq!(
            iphone_user_agent(
                "Mozilla/5.0 AppleWebKit/605.1.15 (KHTML, like Gecko)",
                "26.2"
            )
            .unwrap(),
            "Mozilla/5.0 (iPhone; CPU iPhone OS 26_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.2 Mobile/15E148 Safari/605.1.15"
        );
    }
}
