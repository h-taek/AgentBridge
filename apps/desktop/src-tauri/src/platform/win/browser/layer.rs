//! 브라우저 탭 웹뷰를 앱 화면(메인 웹뷰) 아래에 두고 자리를 비우는 일(spec/03 15.6절, research/24 B).
//!
//! - 웹뷰는 저마다 자식 창이다. 탭의 창을 맨 아래에 두고, 앱 화면 창의 모양(`SetWindowRgn`)에서 '구멍 − 위에 뜬 면'을 뺀다. 빠진 자리는
//!   그리지도 입력을 받지도 않아 아래 탭이 보이고 눌린다.
//! - 창의 모양에는 반투명이 없다. 위에 뜬 면은 그 자리의 앱 화면을 통째로 남기므로 면이 불투명해야 한다. 그래서 흐림 판 자리(`glass`)를
//!   '둥근 모서리까지 아는 면'으로 쓴다.
//! - 메뉴가 떠 있는 동안처럼 구멍 전체를 앱 화면이 받아야 할 때 앱 화면을 남기면 페이지가 사라진다. 그때는 구멍을 그대로 두고 탭의 창이
//!   입력을 받지 않게 한다. 그 입력은 부모 창으로 오고, 부모 창에서 앱 화면으로 넘긴다.
//! - 앱 화면을 그리는 창(메인 창과 새 창)마다 따로 한다(`Host`).
//!
//! 좌표: 화면이 알리는 사각형은 앱 화면의 CSS px이고, 물리 픽셀은 그것에 앱 배율(`ZoomFactor`)과 모니터 배율을 곱한 값이다.

use std::cell::RefCell;
use std::sync::OnceLock;

use serde_json::json;
use webview2_com::FocusChangedEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, CreateRectRgnIndirect, CreateRoundRectRgn, DeleteObject, HRGN,
    RGN_COMBINE_MODE, RGN_DIFF, RGN_OR, SetWindowRgn,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_PARENT, GetAncestor, WM_DPICHANGED_AFTERPARENT, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_RBUTTONDOWN, WM_RBUTTONUP,
};

use super::super::{View, physical, scale_of, view_id};
use super::{cdp, stage};
use crate::browser::layer::{Glass, contains};

const SUBCLASS: usize = 0xE5A6F;
/// 창보다 늘 큰 변의 길이. 창을 키우는 동안 화면이 새 자리를 알리기 전에도 늘어난 곳에 앱 화면이 보인다.
const EVERYWHERE: i32 = 32_767;

/// 앱 화면을 그리는 창 하나의 상태. 사각형은 모두 앱 화면의 CSS px이다.
#[derive(Clone)]
struct Host {
    view: View,
    /// 앱 화면과 탭들의 부모 창.
    parent: HWND,
    hits: Vec<[f64; 4]>,
    holes: Vec<[f64; 4]>,
    faces: Vec<Glass>,
    /// 앱 화면이 통째로 받는 구멍.
    shut: Vec<[f64; 4]>,
}

thread_local! {
    static HOSTS: RefCell<Vec<Host>> = const { RefCell::new(Vec::new()) };
}

/// 사용자가 누른 탭 웹뷰(`view_id`)를 받는 곳.
static PRESSED: OnceLock<Box<dyn Fn(usize) + Send + Sync>> = OnceLock::new();

pub fn parent_of(hwnd: HWND) -> HWND {
    unsafe { GetAncestor(hwnd, GA_PARENT) }
}

fn host(which: impl Fn(&Host) -> bool) -> Option<Host> {
    HOSTS.with_borrow(|hosts| hosts.iter().find(|h| which(h)).cloned())
}

/// 앱 화면 웹뷰를 기억한다. 여러 번 불러도 한 번만 한다.
pub fn install(main: View, pressed: impl Fn(usize) + Send + Sync + 'static) {
    let _ = PRESSED.set(Box::new(pressed));
    if host(|h| h.view.hwnd == main.hwnd).is_some() {
        return;
    }
    let parent = parent_of(main.hwnd);
    unsafe {
        let _ = SetWindowSubclass(main.hwnd, Some(main_proc), SUBCLASS, 0);
        let _ = SetWindowSubclass(parent, Some(parent_proc), SUBCLASS, 0);
    }
    HOSTS.with_borrow_mut(|hosts| {
        hosts.push(Host {
            view: main,
            parent,
            hits: Vec::new(),
            holes: Vec::new(),
            faces: Vec::new(),
            shut: Vec::new(),
        });
    });
}

/// 창을 닫기 전에 그 앱 화면을 뺀다.
pub fn remove_host(main: View) {
    let Some(host) = host(|h| h.view.hwnd == main.hwnd) else {
        return;
    };
    HOSTS.with_borrow_mut(|hosts| hosts.retain(|h| h.view.hwnd != main.hwnd));
    super::super::forget(&main);
    unsafe {
        let _ = RemoveWindowSubclass(main.hwnd, Some(main_proc), SUBCLASS);
        let _ = RemoveWindowSubclass(host.parent, Some(parent_proc), SUBCLASS);
    }
}

/// 탭 웹뷰를 앱 화면과 다른 탭 아래로 옮긴다.
pub fn sink(tab: View) {
    if !stage::sink(&tab) {
        return;
    }
    // 파일 창은 시스템이 띄우고 사용자의 키보드를 가져간다. 초점이 없는 탭에서는 막는다. 에이전트는 `browser upload`로 넣는다.
    let guard = |tab: &View, on: bool| {
        let params = json!({ "enabled": on });
        cdp::tell(tab, "Page.setInterceptFileChooserDialog", params);
    };
    cdp::keep(
        &tab,
        "Page.setInterceptFileChooserDialog",
        json!({ "enabled": true }),
    );
    let (id, got, lost) = (view_id(&tab), tab.clone(), tab.clone());
    // 페이지는 스스로 초점을 가져가지 못한다. 초점이 오는 것은 사용자가 누를 때뿐이다.
    let got = FocusChangedEventHandler::create(Box::new(move |_, _| {
        stage::set_focused(&got, true);
        guard(&got, false);
        if let Some(pressed) = PRESSED.get() {
            pressed(id);
        }
        Ok(())
    }));
    let lost = FocusChangedEventHandler::create(Box::new(move |_, _| {
        stage::set_focused(&lost, false);
        guard(&lost, true);
        Ok(())
    }));
    let mut token = 0;
    let listening = unsafe {
        tab.controller
            .add_GotFocus(&got, &mut token)
            .and_then(|()| tab.controller.add_LostFocus(&lost, &mut token))
    };
    if let Err(e) = listening {
        tracing::warn!("탭을 누른 것을 알 수 없다: {e}");
    }
}

/// 위에 뜬 면의 사각형과 구멍을 바꾼다. `main`은 그 창의 앱 화면 웹뷰다.
pub fn set_overlays(main: View, hits: Vec<[f64; 4]>, holes: Vec<[f64; 4]>, glass: &[Glass]) {
    let host = HOSTS.with_borrow_mut(|hosts| {
        let host = hosts.iter_mut().find(|h| h.view.hwnd == main.hwnd)?;
        let (shut, hits) = split(&holes, hits);
        host.hits = hits;
        host.shut = shut;
        host.holes = holes;
        host.faces = glass.to_vec();
        Some(host.clone())
    });
    // 브라우저 탭을 연 적이 없는 창이다.
    if let Some(host) = host {
        apply(&host);
    }
}

/// 구멍을 통째로 덮는 면은 앱 화면을 남기지 않고 그 구멍의 입력만 막는다. `(막을 구멍, 나머지 면)`.
fn split(holes: &[[f64; 4]], hits: Vec<[f64; 4]>) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
    // 창 전체를 덮는 면은 정수로 잘린 창 크기로 온다.
    let covers = |hit: &[f64; 4], hole: &[f64; 4]| {
        hit[0] <= hole[0]
            && hit[1] <= hole[1]
            && hit[0] + hit[2] + 1.0 > hole[0] + hole[2]
            && hit[1] + hit[3] + 1.0 > hole[1] + hole[3]
    };
    let shut = holes
        .iter()
        .filter(|hole| hits.iter().any(|hit| covers(hit, hole)))
        .copied()
        .collect();
    let rest = hits
        .into_iter()
        .filter(|hit| !holes.iter().any(|hole| covers(hit, hole)))
        .collect();
    (shut, rest)
}

/// 앱 화면의 CSS px 하나의 논리 픽셀 수.
pub fn zoom_of(view: &View) -> f64 {
    let mut zoom = 1.0;
    let _ = unsafe { view.controller.ZoomFactor(&mut zoom) };
    zoom
}

fn apply(host: &Host) {
    let zoom = zoom_of(&host.view);
    let tab = |hole: &[f64; 4]| stage::under(host.parent, hole.map(|v| v * zoom));
    let holes: Vec<([f64; 4], f64)> = host
        .holes
        .iter()
        .map(|hole| (*hole, tab(hole).map_or(0.0, |(_, radius)| radius / zoom)))
        .collect();
    let scale = scale_of(host.view.hwnd) * zoom;
    unsafe {
        let shape = if holes.is_empty() {
            None
        } else {
            Some(shape(&holes, &host.hits, &host.faces, scale))
        };
        // 모양은 이제 창의 것이라 놓지 않는다.
        if SetWindowRgn(host.view.hwnd, shape, true) == 0 {
            tracing::warn!("앱 화면의 구멍을 내지 못했다");
        }
    }
    let shut: Vec<HWND> = host.shut.iter().filter_map(tab).map(|(t, _)| t).collect();
    for tab in stage::tabs_in(host.parent) {
        let _ = unsafe { EnableWindow(tab, !shut.contains(&tab)) };
    }
}

/// 앱 화면 창의 모양: 전체 − 구멍 + 위에 뜬 면. 구멍은 아래 두 모서리가 둥글다.
fn shape(holes: &[([f64; 4], f64)], hits: &[[f64; 4]], faces: &[Glass], scale: f64) -> HRGN {
    const BOTTOM: u8 = 4 | 8;
    unsafe {
        let all = CreateRectRgn(0, 0, EVERYWHERE, EVERYWHERE);
        let with = |piece: HRGN, how: RGN_COMBINE_MODE| {
            CombineRgn(Some(all), Some(all), Some(piece), how);
            let _ = DeleteObject(piece.into());
        };
        for (hole, radius) in holes {
            with(rounded(*hole, *radius, BOTTOM, scale), RGN_DIFF);
        }
        for hit in hits {
            with(rounded(*hit, 0.0, 0, scale), RGN_OR);
        }
        for f in faces {
            let face = [f.x, f.y, f.width, f.height];
            with(rounded(face, f.radius, f.corners, scale), RGN_OR);
        }
        all
    }
}

/// 고른 모서리만 둥근 사각형. `corners`는 `Glass`의 것이다.
unsafe fn rounded(rect: [f64; 4], radius: f64, corners: u8, scale: f64) -> HRGN {
    let r = physical(rect, scale);
    let radius = (radius * scale).round() as i32;
    unsafe {
        if radius <= 0 || corners == 0 {
            return CreateRectRgnIndirect(&r);
        }
        // 둥근 사각형은 오른쪽 · 아래 변을 한 픽셀 덜 채운다.
        let all = CreateRoundRectRgn(
            r.left,
            r.top,
            r.right + 1,
            r.bottom + 1,
            radius * 2,
            radius * 2,
        );
        for (bit, x, y) in [
            (1, r.left, r.top),
            (2, r.right - radius, r.top),
            (4, r.left, r.bottom - radius),
            (8, r.right - radius, r.bottom - radius),
        ] {
            if corners & bit == 0 {
                let square = CreateRectRgn(x, y, x + radius, y + radius);
                CombineRgn(Some(all), Some(all), Some(square), RGN_OR);
                let _ = DeleteObject(square.into());
            }
        }
        all
    }
}

/// 창 안의 물리 픽셀을 앱 화면의 CSS px로.
fn css(main: &View, at: POINT) -> (f64, f64) {
    let scale = scale_of(main.hwnd) * zoom_of(main);
    (f64::from(at.x) / scale, f64::from(at.y) / scale)
}

/// 앱 화면이 받지 못한 마우스 입력을 앱 화면에 넘긴다.
pub fn mouse(main: &View, kind: &str, button: &str, at: POINT) {
    let (x, y) = css(main, at);
    let clicks = u8::from(button != "none");
    let params = json!({
        "type": kind, "x": x, "y": y, "button": button, "clickCount": clicks,
    });
    cdp::call(main, "Input.dispatchMouseEvent", params, |sent| {
        if let Err(e) = sent {
            tracing::warn!("마우스 입력을 앱 화면에 넘기지 못했다: {e}");
        }
    });
}

/// 앱 화면을 키보드 초점으로 삼는다.
pub fn focus_main(main: View) {
    let _ = unsafe {
        main.controller
            .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
    };
}

/// 탭을 숨기기 전에 부른다. 초점을 쥔 탭이 그대로 사라지면 창이 그 탭에 초점을 되돌려, 키가 숨은 페이지로 가고 사용자가 그 탭을 누른
/// 것처럼 보인다.
pub fn give_back_keyboard(tab: View) {
    let parent = parent_of(tab.hwnd);
    if !stage::unattended(&tab)
        && let Some(host) = host(|h| h.parent == parent)
    {
        focus_main(host.view);
    }
}

/// 앱 화면의 창: 배율이 다른 모니터로 갔으면 모양을 다시 만든다.
unsafe extern "system" fn main_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if message == WM_DPICHANGED_AFTERPARENT
        && let Some(host) = host(|h| h.view.hwnd == hwnd)
    {
        apply(&host);
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// 부모 창: 막은 구멍에서 온 마우스 입력을 앱 화면에 넘긴다.
unsafe extern "system" fn parent_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let kind = match message {
        WM_MOUSEMOVE => Some(("mouseMoved", "none")),
        WM_LBUTTONDOWN => Some(("mousePressed", "left")),
        WM_LBUTTONUP => Some(("mouseReleased", "left")),
        WM_RBUTTONDOWN => Some(("mousePressed", "right")),
        WM_RBUTTONUP => Some(("mouseReleased", "right")),
        _ => None,
    };
    if let Some((kind, button)) = kind
        && let Some(host) = host(|h| h.parent == hwnd)
    {
        // 좌표는 부호 있는 16비트 둘이다.
        let at = POINT {
            x: i32::from(lparam.0 as i16),
            y: i32::from((lparam.0 >> 16) as i16),
        };
        let (x, y) = css(&host.view, at);
        if contains(&host.shut, x, y) {
            mouse(&host.view, kind, button, at);
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::PtInRegion;

    // 잡는 결함: 배율이 100%가 아닌 모니터에서 패널을 눌렀는데 아래 웹 페이지가 눌리거나, 구멍을 눌렀는데 앱 화면이 받는다.
    // 기대값: 150%에서 구멍 [100, 50, 400, 300]은 물리 [150, 75)~[750, 525), 왼쪽 가장자리에 걸친 패널 [60, 100, 120, 80]은
    // [90, 150)~[270, 270).
    #[test]
    fn a_panel_over_a_hole_keeps_its_input_at_150_percent() {
        let holes = [([100.0, 50.0, 400.0, 300.0], 0.0)];
        let region = shape(&holes, &[[60.0, 100.0, 120.0, 80.0]], &[], 1.5);
        let app = |x, y| unsafe { PtInRegion(region, x, y) }.as_bool();
        // 패널의 마지막 픽셀과 바로 밖.
        assert!(app(269, 269) && app(150, 150));
        assert!(!app(270, 200) && !app(200, 270) && !app(200, 149));
        // 구멍의 끝과 바로 밖.
        assert!(!app(749, 524) && app(750, 524) && app(749, 525) && app(149, 76));
        let _ = unsafe { DeleteObject(region.into()) };
    }

    // 잡는 결함: 메뉴가 떠 있는 동안 앱 화면이 구멍을 덮어 웹 페이지가 사라진다. 구멍에 걸친 패널까지 입력만 막아 패널이 안 보인다.
    #[test]
    fn a_face_over_the_whole_hole_only_shuts_its_input() {
        // 창의 크기는 500.5 x 350.7이고, 화면은 정수로 잘라 알린다.
        let hole = [100.0, 50.0, 400.5, 300.7];
        let panel = [60.0, 100.0, 120.0, 80.0];
        let (shut, rest) = split(&[hole], vec![[0.0, 0.0, 500.0, 350.0], panel]);
        assert_eq!(shut, [hole]);
        assert_eq!(rest, [panel]);
    }
}
