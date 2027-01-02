//! 창 효과(Acrylic, spec/03 15.6절).

use tauri::window::Color;
use tauri::{Manager, Runtime};
use window_vibrancy::{apply_acrylic, clear_acrylic};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::core::BOOL;

const CLEAR: Color = Color(0, 0, 0, 0);
/// 웹 바탕의 불투명 값(#101010)과 같다.
const SOLID: Color = Color(16, 16, 16, 255);

/// 창 전체에 Acrylic을 깔거나(`on`) 걷고 불투명하게 한다. 메인 스레드에서만 부른다. 운영체제의 투명 효과가 꺼져 있으면 DWM이 효과 대신
/// 단색을 칠한다.
pub fn apply<R: Runtime>(window: &tauri::Window<R>, on: bool) {
    let result = if on {
        darken(window);
        apply_acrylic(window, None)
    } else {
        clear_acrylic(window)
    };
    if let Err(e) = &result {
        tracing::warn!("창 효과를 바꾸지 못했다: {e}");
    }
    // 효과가 없는데 웹뷰를 비워 두면 뒤의 화면이 흐림 없이 비친다.
    let color = if on && result.is_ok() { CLEAR } else { SOLID };
    if let Some(webview) = window.get_webview(window.label())
        && let Err(e) = webview.set_background_color(Some(color))
    {
        tracing::warn!("창 바탕색을 바꾸지 못했다: {e}");
    }
}

/// 효과의 색이 시스템의 밝은 모양을 따르지 않게 한다.
fn darken<R: Runtime>(window: &tauri::Window<R>) {
    let Ok(hwnd) = window.hwnd() else { return };
    let dark = BOOL::from(true);
    // SAFETY: 살아 있는 창이고, 값은 부르는 동안 산다.
    let set = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of::<BOOL>() as u32,
        )
    };
    if let Err(e) = set {
        tracing::warn!("창을 어두운 모양으로 두지 못했다: {e}");
    }
}
