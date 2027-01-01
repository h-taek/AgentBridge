//! 탭 웹뷰의 자리.
//!
//! wry가 웹뷰마다 만든 자식 창을 옮긴다. 화면은 논리 픽셀로 자리를 알리고 창은 물리 픽셀로 놓이므로, 배율이 다른 모니터로 가면 기억해 둔
//! 자리로 다시 놓는다. 화면의 CSS 픽셀은 그대로라 화면은 다시 알리지 않는다.

use std::cell::RefCell;

use serde_json::json;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    WM_DPICHANGED_AFTERPARENT,
};

use super::super::{View, physical, scale_of, view_id};
use super::{cdp, native};
use crate::browser::policy::Bounds;

/// 창 밖 자리의 왼쪽 끝. 창 메시지는 좌표를 16비트로 싣는다.
const FAR_LEFT: i32 = -30_000;
const SUBCLASS: usize = 0xE5A6E;

#[derive(Clone)]
struct Tab {
    view: View,
    /// 논리 픽셀 `[x, y, 폭, 높이]`.
    frame: [f64; 4],
    /// 고정한 뷰포트 크기(CSS px).
    page: Option<(u32, u32)>,
    zoom: f64,
    radius: f64,
    /// 키보드 초점이 있다.
    focused: bool,
}

thread_local! {
    static TABS: RefCell<Vec<Tab>> = const { RefCell::new(Vec::new()) };
}

/// 탭을 바꾸고 바뀐 것을 돌려준다. 창 함수는 창 메시지를 바로 보내 여기로 다시 들어오므로 빌린 채 부르지 않는다.
fn change(view: &View, f: impl FnOnce(&mut Tab)) -> Option<Tab> {
    TABS.with_borrow_mut(|tabs| {
        let tab = tabs.iter_mut().find(|t| t.view.hwnd == view.hwnd)?;
        f(tab);
        Some(tab.clone())
    })
}

/// 탭 웹뷰를 그 창의 맨 아래에 둔다. 처음 보는 웹뷰면 참이다.
pub fn sink(view: &View) -> bool {
    let known = TABS.with_borrow(|tabs| tabs.iter().any(|t| t.view.hwnd == view.hwnd));
    if !known {
        TABS.with_borrow_mut(|tabs| {
            tabs.push(Tab {
                view: view.clone(),
                frame: [f64::from(FAR_LEFT), 0.0, 0.0, 0.0],
                page: None,
                zoom: 1.0,
                radius: 0.0,
                focused: false,
            });
        });
        let _ = unsafe { SetWindowSubclass(view.hwnd, Some(moved_screen), SUBCLASS, 0) };
    }
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    if let Err(e) = unsafe { SetWindowPos(view.hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags) } {
        tracing::warn!("탭 웹뷰를 앱 화면 아래로 옮기지 못했다: {e}");
    }
    !known
}

/// 탭 웹뷰의 자리(`frame`, 창 왼쪽 위 기준 논리 픽셀)를 정하고 페이지를 `zoom`배로 보인다. `page`(고정한 뷰포트 크기)가 있으면 페이지는
/// 늘 그 크기로 배치된다.
pub fn place(view: View, frame: Bounds, page: Option<(u32, u32)>, zoom: f64) {
    let mut before = None;
    let tab = change(&view, |tab| {
        before = tab.page.map(|size| (size, tab.zoom));
        tab.page = page;
        tab.frame = [frame.x, frame.y, frame.width, frame.height];
        tab.zoom = zoom;
    });
    match tab {
        Some(tab) => {
            emulate(&tab, before);
            apply(&tab);
        }
        None => tracing::warn!("모르는 탭 웹뷰라 자리를 옮기지 못했다"),
    }
}

/// 고정한 뷰포트를 건다. 웹뷰의 배율로는 물리 픽셀로 반올림한 만큼 페이지의 폭이 어긋난다.
fn emulate(tab: &Tab, before: Option<((u32, u32), f64)>) {
    let now = tab.page.map(|size| (size, tab.zoom));
    match now {
        _ if now == before => {}
        Some(((width, height), scale)) => {
            // `deviceScaleFactor` 0은 모니터의 배율이다.
            let metrics = json!({
                "width": width, "height": height, "deviceScaleFactor": 0, "mobile": false, "scale": scale,
            });
            cdp::tell(&tab.view, "Emulation.setDeviceMetricsOverride", metrics);
        }
        None => cdp::tell(&tab.view, "Emulation.clearDeviceMetricsOverride", json!({})),
    }
}

/// 페이지가 보는 폭(CSS px).
pub fn page_width(view: &View) -> f64 {
    let tab = TABS.with_borrow(|tabs| tabs.iter().find(|t| t.view.hwnd == view.hwnd).cloned());
    tab.map_or(0.0, |tab| match tab.page {
        Some((width, _)) => f64::from(width),
        None => tab.frame[2] / tab.zoom,
    })
}

/// 입력의 좌표에 곱할 값. DevTools 프로토콜은 고정한 뷰포트를 줄여 그린 만큼을 좌표에서 빼지 않는다.
pub fn input_scale(view: &View) -> f64 {
    TABS.with_borrow(|tabs| {
        let tab = tabs.iter().find(|t| t.view.hwnd == view.hwnd);
        tab.filter(|t| t.page.is_some()).map_or(1.0, |t| t.zoom)
    })
}

fn apply(tab: &Tab) {
    let at = physical(tab.frame, scale_of(tab.view.hwnd));
    let (width, height) = (at.right - at.left, at.bottom - at.top);
    let inside = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let placed = unsafe {
        tab.view
            .controller
            .SetZoomFactor(if tab.page.is_some() { 1.0 } else { tab.zoom })
            .and_then(|()| tab.view.controller.SetBounds(inside))
            .and_then(|()| {
                SetWindowPos(
                    tab.view.hwnd,
                    None,
                    at.left.max(FAR_LEFT),
                    at.top,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
            })
    };
    if let Err(e) = placed {
        tracing::warn!("탭 웹뷰를 옮기지 못했다: {e}");
    }
}

unsafe extern "system" fn moved_screen(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if message == WM_DPICHANGED_AFTERPARENT {
        let tab = TABS.with_borrow(|tabs| tabs.iter().find(|t| t.view.hwnd == hwnd).cloned());
        if let Some(tab) = tab {
            apply(&tab);
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

pub fn set_focused(view: &View, on: bool) {
    change(view, |tab| tab.focused = on);
}

/// 키보드 초점이 없는 탭인가. 사용자가 누른 탭은 초점을 먼저 받으므로, 이 탭이 띄우려는 메뉴와 창은 에이전트의 조작에서 온 것이다.
pub fn unattended(view: &View) -> bool {
    TABS.with_borrow(|tabs| {
        let tab = tabs.iter().find(|t| t.view.hwnd == view.hwnd);
        tab.is_some_and(|t| !t.focused)
    })
}

pub fn set_radius(view: &View, radius: f64) {
    change(view, |tab| tab.radius = radius);
}

/// 논리 픽셀 사각형 `hole`이 보이는 탭의 창과 둥근 정도.
pub fn under(parent: HWND, hole: [f64; 4]) -> Option<(HWND, f64)> {
    let (x, y) = (hole[0] + hole[2] / 2.0, hole[1] + hole[3] / 2.0);
    let tabs = TABS.with_borrow(Clone::clone);
    tabs.into_iter()
        .filter(|t| {
            let [left, top, width, height] = t.frame;
            x >= left && x < left + width && y >= top && y < top + height
        })
        .find(|t| super::layer::parent_of(t.view.hwnd) == parent)
        .map(|t| (t.view.hwnd, t.radius))
}

/// `parent` 창 안의 탭들.
pub fn tabs_in(parent: HWND) -> Vec<HWND> {
    let tabs: Vec<HWND> = TABS.with_borrow(|tabs| tabs.iter().map(|t| t.view.hwnd).collect());
    tabs.into_iter()
        .filter(|tab| super::layer::parent_of(*tab) == parent)
        .collect()
}

/// 다른 창으로 옮기기 전에 창 밖 자리로 치운다.
pub fn lift(view: View, x: f64) {
    if let Some(tab) = change(&view, |tab| tab.frame[0] = x) {
        apply(&tab);
    }
}

/// 탭을 닫기 전에 잊는다. 웹뷰와 그 창은 wry가 놓는다.
pub fn remove(view: View) {
    TABS.with_borrow_mut(|tabs| tabs.retain(|t| t.view.hwnd != view.hwnd));
    native::forget(view_id(&view));
    super::super::forget(&view);
    let _ = unsafe { RemoveWindowSubclass(view.hwnd, Some(moved_screen), SUBCLASS) };
}
