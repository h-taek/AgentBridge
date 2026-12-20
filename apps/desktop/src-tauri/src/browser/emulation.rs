//! 탭 자리와 뷰포트 흉내의 프레임 계산 및 네이티브 설정.
use super::policy::Bounds;
use crate::error::{AppError, AppResult};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emulation {
    pub size: Option<(u32, u32)>,
    pub mobile: bool,
    pub scheme: Scheme,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scheme {
    System,
    Light,
    Dark,
}
impl Scheme {
    pub fn parse(s: &str) -> AppResult<Self> {
        match s {
            "system" => Ok(Self::System),
            "light" => Ok(Self::Light),
            "dark" => Ok(Self::Dark),
            _ => Err(AppError::invalid("알 수 없는 화면 색상이다")),
        }
    }
}
impl Emulation {
    pub fn new(
        width: Option<u32>,
        height: Option<u32>,
        mobile: bool,
        scheme: &str,
    ) -> AppResult<Self> {
        let size = match (width, height) {
            (None, None) => None,
            (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
            _ => return Err(AppError::invalid("뷰포트 크기가 올바르지 않다")),
        };
        Ok(Self {
            size,
            mobile,
            scheme: Scheme::parse(scheme)?,
        })
    }
    pub fn frame(self, bounds: Bounds) -> Bounds {
        let Some((width, height)) = self.size else {
            return bounds;
        };
        let width = (width as f64).min(bounds.width);
        let height = (height as f64).min(bounds.height);
        Bounds {
            x: bounds.x + (bounds.width - width) / 2.0,
            y: bounds.y + (bounds.height - height) / 2.0,
            width,
            height,
        }
    }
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

#[cfg(target_os = "macos")]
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
#[cfg(not(target_os = "macos"))]
pub fn apply(_: *mut std::ffi::c_void, _: Option<String>, _: Scheme) {}

#[cfg(test)]
mod tests {
    use super::*;
    fn bounds() -> Bounds {
        Bounds {
            x: 10.0,
            y: 20.0,
            width: 800.0,
            height: 600.0,
        }
    }
    // 잡는 결함: 작은 기기 화면이 탭 자리 가운데 놓이지 않는다.
    #[test]
    fn centers_smaller_viewport() {
        assert_eq!(
            Emulation::new(Some(300), Some(400), false, "system")
                .unwrap()
                .frame(bounds()),
            Bounds {
                x: 260.0,
                y: 120.0,
                width: 300.0,
                height: 400.0
            }
        );
    }
    // 잡는 결함: 탭보다 큰 화면이 탭 밖을 가리거나 반응형에서 탭 크기가 복구되지 않는다.
    #[test]
    fn clips_large_viewport_and_restores_responsive() {
        assert_eq!(
            Emulation::new(Some(900), Some(900), false, "system")
                .unwrap()
                .frame(bounds()),
            bounds()
        );
        assert_eq!(
            Emulation::new(None, None, false, "system")
                .unwrap()
                .frame(bounds()),
            bounds()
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
