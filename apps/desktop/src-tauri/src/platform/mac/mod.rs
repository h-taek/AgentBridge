pub mod browser;
pub mod display;
pub mod fs;
pub mod git;
pub mod glass;
pub mod instance;
pub mod kernel;
pub mod keys;
pub mod mobile;
pub mod open;
pub mod process;
pub mod quit;
pub mod update;
pub mod wheel;
pub mod window;

use std::ffi::c_void;

use tauri::webview::PlatformWebview;

/// 웹뷰(WKWebView). `with_webview`가 넘긴 클로저 안에서만 쓴다.
pub type View = *mut c_void;

pub fn view(platform: &PlatformWebview) -> View {
    platform.inner()
}

/// 웹뷰를 가리는 값. 웹뷰가 살아 있는 동안 바뀌지 않는다.
pub fn view_id(view: &View) -> usize {
    *view as usize
}
