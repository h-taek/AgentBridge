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
mod snap;
pub mod update;
pub mod wheel;
pub mod window;

use std::cell::RefCell;

use tauri::webview::PlatformWebview;
use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2, ICoreWebView2Controller};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::core::HSTRING;

/// 웹뷰(WebView2). 메인 스레드에서만 쓴다.
#[derive(Clone)]
pub struct View {
    pub controller: ICoreWebView2Controller,
    pub core: ICoreWebView2,
    /// wry가 웹뷰마다 만드는 자식 창. 웹뷰는 이 창을 채운다.
    pub hwnd: HWND,
}

thread_local! {
    /// 지금까지 본 웹뷰. 페이지가 스스로 닫으면(`window.close()`) wry가 그 창을 바로 없애 컨트롤러가 더 답하지 않는데, 화면이 탭을 닫을
    /// 때까지는 그 웹뷰로 부르는 것이 더 온다.
    static VIEWS: RefCell<Vec<View>> = const { RefCell::new(Vec::new()) };
}

pub fn view(platform: &PlatformWebview) -> View {
    let controller = platform.controller();
    let known = VIEWS.with_borrow(|v| v.iter().find(|v| v.controller == controller).cloned());
    known.unwrap_or_else(|| {
        let mut hwnd = HWND::default();
        // SAFETY: wry가 쥔 웹뷰다. 둘 다 닫힌 웹뷰에서만 실패하는데, 웹뷰를 만들자마자 여기로 온다.
        let core = unsafe {
            controller
                .ParentWindow(&mut hwnd)
                .expect("살아 있는 웹뷰다");
            controller.CoreWebView2().expect("살아 있는 웹뷰다")
        };
        let view = View {
            controller,
            core,
            hwnd,
        };
        VIEWS.with_borrow_mut(|v| v.push(view.clone()));
        view
    })
}

/// 웹뷰를 닫기 전에 잊는다.
fn forget(view: &View) {
    VIEWS.with_borrow_mut(|v| v.retain(|v| v.controller != view.controller));
}

/// 웹뷰를 가리는 값. 웹뷰가 살아 있는 동안 바뀌지 않는다.
pub fn view_id(view: &View) -> usize {
    view.hwnd.0 as usize
}

/// 논리 픽셀 하나의 물리 픽셀 수. 그 창이 놓인 모니터의 배율이다.
fn scale_of(hwnd: HWND) -> f64 {
    // SAFETY: 포인터 인자가 없다. 없는 창이면 0이다.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 1.0 } else { f64::from(dpi) / 96.0 }
}

/// 논리 사각형 `[x, y, 폭, 높이]`를 물리 픽셀로. 변마다 반올림하므로 맞닿은 두 사각형은 물리 픽셀에서도 맞닿는다.
fn physical([x, y, width, height]: [f64; 4], scale: f64) -> RECT {
    // 화면이 소수 셋째 자리에서 자른 값이라 반올림의 경계에 걸린 것이 양쪽으로 갈리지 않게 한 번 더 자른다.
    let px = |v: f64| ((v * scale * 50.0).round() / 50.0).round() as i32;
    RECT {
        left: px(x),
        top: px(y),
        right: px(x + width),
        bottom: px(y + height),
    }
}

fn wide(text: impl AsRef<std::ffi::OsStr>) -> HSTRING {
    HSTRING::from(text.as_ref())
}

/// WebView2가 준 글을 읽고 놓는다.
fn taken(read: impl FnOnce(*mut windows::core::PWSTR) -> windows::core::Result<()>) -> String {
    let mut text = windows::core::PWSTR::null();
    match read(&mut text) {
        Ok(()) => webview2_com::take_pwstr(text),
        Err(_) => String::new(),
    }
}
