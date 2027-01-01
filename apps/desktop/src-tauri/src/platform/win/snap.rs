//! 최대화 단추의 스냅 배치.
//!
//! Windows는 마우스가 놓인 창이 그 자리를 최대화 단추(`HTMAXBUTTON`)라고 답할 때 배치 판을 띄운다. 화면이 그린 단추는 웹뷰 안에 있어 답할
//! 수 없으므로, 단추 위에 그리지 않는 창을 얹어 대신 답하게 하고 마우스 입력은 앱 화면에 넘긴다.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HTMAXBUTTON, HWND_TOP, RegisterClassExW, SW_HIDE,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WM_NCDESTROY, WM_NCHITTEST,
    WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE,
    WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_NOREDIRECTIONBITMAP,
};
use windows::core::{PCWSTR, w};

use super::browser::layer::{mouse, parent_of, zoom_of};
use super::{View, physical, scale_of};

const CLASS: PCWSTR = w!("ERGANE_SNAP");

thread_local! {
    /// 단추 위의 창과 그 창이 가린 앱 화면.
    static COVERS: RefCell<Vec<(HWND, View)>> = const { RefCell::new(Vec::new()) };
}

/// 그 창의 최대화 단추 자리(앱 화면의 CSS px). 단추가 없으면 `None`.
pub fn set(main: View, button: Option<[f64; 4]>) {
    let known = COVERS.with_borrow(|covers| {
        covers
            .iter()
            .find(|(_, view)| view.hwnd == main.hwnd)
            .map(|(cover, _)| *cover)
    });
    let Some(button) = button else {
        if let Some(cover) = known {
            // SAFETY: 살아 있는 우리 창이다. 없어진 창은 `WM_NCDESTROY`에서 뺀다.
            let _ = unsafe { ShowWindow(cover, SW_HIDE) };
        }
        return;
    };
    let scale = scale_of(main.hwnd) * zoom_of(&main);
    let placed = known.map_or_else(|| cover(main), Ok).and_then(|cover| {
        let at = physical(button, scale);
        let (width, height) = (at.right - at.left, at.bottom - at.top);
        let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
        // SAFETY: 살아 있는 우리 창이다.
        unsafe { SetWindowPos(cover, Some(HWND_TOP), at.left, at.top, width, height, flags) }
    });
    if let Err(e) = placed {
        tracing::warn!("최대화 단추에 스냅 배치를 걸지 못했다: {e}");
    }
}

fn cover(main: View) -> windows::core::Result<HWND> {
    // SAFETY: 클래스는 프로세스에 하나이고 다시 등록하면 실패만 한다. 글은 프로그램에 박힌 것이다.
    let cover = unsafe {
        let module = GetModuleHandleW(None)?;
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(cover_proc),
            hInstance: module.into(),
            lpszClassName: CLASS,
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            None,
            WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            Some(parent_of(main.hwnd)),
            None,
            Some(module.into()),
            None,
        )?
    };
    COVERS.with_borrow_mut(|covers| covers.push((cover, main)));
    Ok(cover)
}

unsafe extern "system" fn cover_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let to_app = |kind, button, at: Option<POINT>| {
        let view = COVERS.with_borrow(|covers| {
            let found = covers.iter().find(|(cover, _)| *cover == hwnd);
            found.map(|(_, view)| view.clone())
        });
        let Some(view) = view else { return };
        let at = at.unwrap_or_else(|| {
            // 화면 좌표이고 부호 있는 16비트 둘이다.
            let mut at = POINT {
                x: i32::from(lparam.0 as i16),
                y: i32::from((lparam.0 >> 16) as i16),
            };
            // SAFETY: 살아 있는 앱 화면의 창이다.
            let _ = unsafe { ScreenToClient(view.hwnd, &mut at) };
            at
        });
        mouse(&view, kind, button, at);
    };
    match message {
        WM_NCHITTEST => return LRESULT(HTMAXBUTTON as isize),
        WM_NCMOUSEMOVE => {
            let mut leave = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE | TME_NONCLIENT,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: 크기를 적은 구조체를 넘긴다.
            let _ = unsafe { TrackMouseEvent(&mut leave) };
            to_app("mouseMoved", "none", None);
        }
        WM_NCMOUSELEAVE => to_app("mouseMoved", "none", Some(POINT { x: -1, y: -1 })),
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            to_app("mousePressed", "left", None);
            return LRESULT(0);
        }
        WM_NCLBUTTONUP => {
            to_app("mouseReleased", "left", None);
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            COVERS.with_borrow_mut(|covers| covers.retain(|(cover, _)| *cover != hwnd));
        }
        _ => {}
    }
    // SAFETY: 받은 것을 그대로 넘긴다.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}
