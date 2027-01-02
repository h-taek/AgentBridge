//! 앱 창: 앞으로 꺼내기, 새 창 웹뷰에 거는 것, 창 사진.

use std::ffi::c_void;
use std::path::Path;
use std::sync::Arc;

use tauri::webview::{NewWindowFeatures, ScrollBarStyle};
use tauri::window::Color;
use tauri::{AppHandle, Manager, Runtime, Webview, WebviewWindowBuilder, Window};
use tokio::sync::oneshot;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
    COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    ICoreWebView2ProcessFailedEventArgs, ICoreWebView2Settings3,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, NavigationStartingEventHandler,
    PermissionRequestedEventHandler, ProcessFailedEventHandler,
};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GdiFlush, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PW_CLIENTONLY, PrintWindow};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F12, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetForegroundWindow, GetWindowThreadProcessId, PW_RENDERFULLCONTENT,
    SetForegroundWindow,
};

use windows::core::Interface;

use super::{View, taken, view};

/// WebView2를 띄울 때의 인자. 한 앱의 웹뷰는 모두 같아야 한다. 앞의 것은 wry의 기본값이다. 뒤의 것은 열지 못한 페이지를 웹 엔진이
/// 스스로 다시 여는 것을 끈다 — 다시 열지는 사용자가 정한다.
pub const ENGINE_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-auto-reload";

/// 스크롤하는 동안만 내용 위에 뜨는 막대. 이것도 한 앱의 웹뷰는 모두 같아야 한다.
pub const SCROLL_BARS: ScrollBarStyle = ScrollBarStyle::FluentOverlay;

/// 배포한 앱의 화면 주소.
#[cfg(test)]
pub const APP_URL: &str = "http://tauri.localhost";

/// 제목 줄과 창 단추를 화면이 그리게 한다.
pub fn bare_title<'a, R: Runtime, M: Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
    // 그림자를 켜야 운영체제가 둥근 모서리와 크기 조절 테두리를 준다.
    builder
        .decorations(false)
        .shadow(true)
        .transparent(true)
        // 비워 두면 웹뷰 아래를 창의 기본색(흰색)으로 지운다.
        .background_color(Color(0, 0, 0, 0))
}

pub use super::snap::set as set_snap_button;

/// 새 창 웹뷰는 처음부터 자기 스크립트와 통로를 쓴다.
pub fn own_controller(_features: &NewWindowFeatures) {}

/// 이 웹뷰의 최상위 문서가 빈 문서에서 다른 주소로 가지 못하게 한다.
pub fn stay_blank(view: View) {
    let handler = NavigationStartingEventHandler::create(Box::new(|_, args| {
        if let Some(args) = args {
            // SAFETY: 이 알림이 넘긴 살아 있는 값이다.
            unsafe {
                if !taken(|uri| args.Uri(uri)).starts_with("about:") {
                    args.SetCancel(true)?;
                }
            }
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: 살아 있는 웹뷰다. 알림은 웹뷰와 함께 사라진다.
    if let Err(e) = unsafe { view.core.add_NavigationStarting(&handler, &mut token) } {
        tracing::warn!("새 창의 이동을 막지 못한다: {e}");
    }
}

/// 앱 화면에서 웹 엔진의 단축키(새로 고침 · 인쇄 · 페이지 안 찾기)를 끄고, 개발자 도구를 볼 수 있으면 F12로 연다(spec/02 6.14절).
/// 클립보드 읽기는 묻지 않고 허락한다.
pub fn prepare_host(view: View) {
    let core = view.core.clone();
    let pressed = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let (mut kind, mut key, mut allowed) = Default::default();
        // SAFETY: 이 알림이 넘긴 살아 있는 값과, 알림을 낸 살아 있는 웹뷰다.
        unsafe {
            args.KeyEventKind(&mut kind)?;
            args.VirtualKey(&mut key)?;
            if kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && key == u32::from(VK_F12.0) {
                core.Settings()?.AreDevToolsEnabled(&mut allowed)?;
                if allowed.as_bool() {
                    core.OpenDevToolsWindow()?;
                }
            }
        }
        Ok(())
    }));
    // 터미널의 붙여넣기가 클립보드를 읽는다. 답하지 않으면 웹 엔진이 사용자에게 묻는다. 안에 그린 다른 문서는 애초에 청하지 못한다.
    let asked = PermissionRequestedEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = Default::default();
        // SAFETY: 이 알림이 넘긴 살아 있는 값이다.
        unsafe {
            args.PermissionKind(&mut kind)?;
            if kind == COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ {
                args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?;
            }
        }
        Ok(())
    }));
    // SAFETY: 살아 있는 웹뷰다. 알림은 웹뷰와 함께 사라진다.
    let set = unsafe {
        view.core
            .Settings()
            .and_then(|s| s.cast::<ICoreWebView2Settings3>())
            .and_then(|s| s.SetAreBrowserAcceleratorKeysEnabled(false))
            .and_then(|()| view.controller.add_AcceleratorKeyPressed(&pressed, &mut 0))
            .and_then(|()| view.core.add_PermissionRequested(&asked, &mut 0))
    };
    if let Err(e) = set {
        tracing::warn!("앱 화면의 웹 엔진 설정을 맞추지 못했다: {e}");
    }
}

/// 끌어 놓은 위치를 나눌 값. 물리 픽셀로 온다.
pub fn drop_scale<R: Runtime>(webview: &Webview<R>) -> f64 {
    webview.window().scale_factor().unwrap_or(1.0)
}

/// 창 안에서 앱 화면이 키 입력을 받게 한다. 창의 순서와 앞에 있는 앱은 바꾸지 않는다.
pub fn take_keyboard(view: View) {
    // SAFETY: 살아 있는 웹뷰다.
    let _ = unsafe {
        view.controller
            .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
    };
}

/// 메인 스레드에서만 부른다.
pub fn bring_forward<R: Runtime>(window: &Window<R>) {
    let Ok(hwnd) = window.hwnd() else { return };
    let mut front = 0;
    // SAFETY: 앞 창이 없으면 번호는 0으로 남는다.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut front));
        if front == GetCurrentProcessId() {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

/// WebView2는 창이 가려지거나 최소화돼도 타이머를 늦추지 않는다.
pub fn keep_timers<R: Runtime>(_app: &AppHandle<R>, _on: bool) {}

/// 개발자 도구로 볼 수 있게 한다.
pub fn set_inspectable(view: View, on: bool) {
    // SAFETY: 살아 있는 웹뷰다.
    let set = unsafe {
        view.core
            .Settings()
            .and_then(|s| s.SetAreDevToolsEnabled(on))
    };
    if let Err(e) = set {
        tracing::warn!("개발자 도구를 바꾸지 못했다: {e}");
    }
}

/// 사용자가 보는 시스템 언어가 한국어인가.
pub fn prefers_korean() -> bool {
    const LANG_KOREAN: u16 = 0x12;
    // SAFETY: 인자가 없다. 아래 10비트가 언어다.
    unsafe { GetUserDefaultUILanguage() & 0x3FF == LANG_KOREAN }
}

/// 앱 메뉴를 두지 않는다(spec/03 15.6절).
pub fn set_menu<R: Runtime>(_app: &AppHandle<R>) -> tauri::Result<()> {
    Ok(())
}

/// 웹뷰의 페이지를 그리는 프로세스가 죽으면 `gone`을 부른다.
pub fn on_web_process_gone<R: Runtime>(
    builder: tauri::Builder<R>,
    gone: impl Fn(&Webview<R>) + Send + Sync + 'static,
) -> tauri::Builder<R> {
    let gone = Arc::new(gone);
    let listen = move |webview: Webview<R>| {
        let (gone, dead) = (gone.clone(), webview.clone());
        let failed = move |args: Option<ICoreWebView2ProcessFailedEventArgs>| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(args) = args {
                // SAFETY: 이 알림이 넘긴 살아 있는 값이다.
                unsafe { args.ProcessFailedKind(&mut kind)? };
            }
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                gone(&dead);
            }
            Ok(())
        };
        let listening = webview.with_webview(move |platform| {
            let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| failed(args)));
            // SAFETY: 살아 있는 웹뷰다. 알림은 웹뷰와 함께 사라진다.
            let added = unsafe { view(&platform).core.add_ProcessFailed(&handler, &mut 0) };
            if let Err(e) = added {
                tracing::warn!("웹 프로세스가 죽는 것을 알 수 없다: {e}");
            }
        });
        if let Err(e) = listening {
            tracing::warn!("웹 프로세스가 죽는 것을 알 수 없다: {e}");
        }
    };
    builder.plugin(
        tauri::plugin::Builder::<R>::new("ergane-web-process")
            .on_webview_ready(listen)
            .build(),
    )
}

/// 지금 Shift가 눌려 있는가.
pub fn shift_down() -> bool {
    // SAFETY: 포인터 인자가 없다. 맨 위 비트가 지금 눌려 있다는 뜻이다.
    unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) < 0 }
}

/// 창 안쪽을 PNG로 찍는다(검사 통로). 다른 창에 가려져 있어도 된다.
pub async fn shot<R: Runtime>(window: &Window<R>, path: &Path) -> Result<(), String> {
    let hwnd = window.hwnd().map_err(|e| e.to_string())?.0 as usize;
    let (tx, rx) = oneshot::channel();
    window
        .run_on_main_thread(move || {
            let _ = tx.send(pixels(HWND(hwnd as *mut c_void)));
        })
        .map_err(|e| e.to_string())?;
    let (width, height, rgba) = rx
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut png = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    png.set_color(png::ColorType::Rgba);
    png.write_header()
        .and_then(|mut w| w.write_image_data(&rgba))
        .map_err(|e| e.to_string())
}

fn pixels(hwnd: HWND) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    // SAFETY: 살아 있는 우리 창이고, 만든 그리기 자리와 비트맵은 여기서 모두 놓는다.
    unsafe {
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect)?;
        let (width, height) = (rect.right, rect.bottom);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // 음수면 위에서 아래로 담는다.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let drawn = bitmap.and_then(|bitmap| {
            let before = SelectObject(dc, bitmap.into());
            let flags = PRINT_WINDOW_FLAGS(PW_CLIENTONLY.0 | PW_RENDERFULLCONTENT);
            let drawn = PrintWindow(hwnd, dc, flags).ok();
            let _ = GdiFlush();
            let bgra = std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize);
            let rgba = bgra
                .chunks_exact(4)
                .flat_map(|p| [p[2], p[1], p[0], 255])
                .collect();
            SelectObject(dc, before);
            let _ = DeleteObject(bitmap.into());
            drawn.map(|()| rgba)
        });
        let _ = DeleteDC(dc);
        Ok((width as u32, height as u32, drawn?))
    }
}
