//! 어느 운영체제인가. 화면에 알리는 값이다(spec/03 5.2절). 동작을 가르는 데 쓰지 않는다.

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

/// `macos` 또는 `windows`.
pub const NAME: &str = imp::NAME;

/// Windows 빌드 번호. macOS에는 없다.
pub fn build() -> Option<u32> {
    imp::build()
}
