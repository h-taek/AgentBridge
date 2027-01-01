//! 탭 웹뷰의 자리.
//!
//! wry가 웹뷰마다 만든 자식 창을 옮긴다. 화면은 논리 픽셀로 자리를 알리고 창은 물리 픽셀로 놓이므로, 배율이 다른 모니터로 가면 기억해 둔
//! 자리로 다시 놓는다. 화면의 CSS 픽셀은 그대로라 화면은 다시 알리지 않는다.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    WM_DPICHANGED_AFTERPARENT,
};

use super::super::{View, physical, scale_of, view_id};
use super::native;
use crate::browser::policy::Bounds;

/// 창 밖 자리의 왼쪽 끝. 창 메시지는 좌표를 16비트로 싣는다.
const FAR_LEFT: i32 = -30_000;
const SUBCLASS: usize = 0xE5A6E;

#[derive(Clone)]
struct Tab {
    view: View,
    /// 논리 픽셀 `[x, y, 폭, 높이]`.
    frame: [f64; 4],
    zoom: f64,
    radius: f64,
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

/// 새 탭 웹뷰를 그 창의 맨 아래에 둔다.
pub fn sink(view: &View) {
    let known = TABS.with_borrow(|tabs| tabs.iter().any(|t| t.view.hwnd == view.hwnd));
    if !known {
        TABS.with_borrow_mut(|tabs| {
            tabs.push(Tab {
                view: view.clone(),
                frame: [f64::from(FAR_LEFT), 0.0, 0.0, 0.0],
                zoom: 1.0,
                radius: 0.0,
            });
        });
        let _ = unsafe { SetWindowSubclass(view.hwnd, Some(moved_screen), SUBCLASS, 0) };
    }
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    if let Err(e) = unsafe { SetWindowPos(view.hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags) } {
        tracing::warn!("탭 웹뷰를 앱 화면 아래로 옮기지 못했다: {e}");
    }
}

/// 탭 웹뷰의 자리(`frame`, 창 왼쪽 위 기준 논리 픽셀)를 정하고 페이지를 `zoom`배로 보인다. `_page`(고정한 뷰포트 크기)는 배율이 이미
/// 맞춘 값이다.
pub fn place(view: View, frame: Bounds, _page: Option<(u32, u32)>, zoom: f64) {
    let tab = change(&view, |tab| {
        tab.frame = [frame.x, frame.y, frame.width, frame.height];
        tab.zoom = zoom;
    });
    match tab {
        Some(tab) => apply(&tab),
        None => tracing::warn!("모르는 탭 웹뷰라 자리를 옮기지 못했다"),
    }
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
            .SetZoomFactor(tab.zoom)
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
    let _ = unsafe { RemoveWindowSubclass(view.hwnd, Some(moved_screen), SUBCLASS) };
}
