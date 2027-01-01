//! 탭 웹뷰에 직접 닿는 일: 지금 상태 읽기, 이동 기록 이동, 사진, 이동 알림.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::json;
use tokio::sync::oneshot;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_WEB_ERROR_STATUS, COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
};
use webview2_com::{NavigationCompletedEventHandler, NavigationStartingEventHandler};
use windows::Win32::Foundation::RECT;
use windows::core::BOOL;

use super::super::{View, scale_of, taken, view_id};
use super::{cdp, stage};
use crate::browser::native::{Agents, NavSignal, NavSink, PageState};
use crate::error::{AppError, AppResult, UNAVAILABLE};

static SINK: OnceLock<NavSink> = OnceLock::new();

thread_local! {
    /// 불러오는 중인 탭.
    static LOADING: RefCell<HashMap<usize, bool>> = RefCell::default();
}

/// 이동 알림을 받을 곳을 정한다. 알림은 탭마다 `prepare_tab`이 건다.
pub fn hook_navigation(_main: View, sink: impl FnOnce() -> NavSink) -> bool {
    SINK.get_or_init(sink);
    true
}

fn send(id: usize, signal: NavSignal) {
    if let Some(sink) = SINK.get() {
        sink(id, signal);
    }
}

/// 새로 만든 탭 웹뷰에 이동 알림을 건다.
pub fn prepare_tab(view: View) {
    let id = view_id(&view);
    let started = NavigationStartingEventHandler::create(Box::new(move |_, _| {
        LOADING.with_borrow_mut(|l| l.insert(id, true));
        send(id, NavSignal::Started);
        Ok(())
    }));
    let completed = NavigationCompletedEventHandler::create(Box::new(move |core, args| {
        LOADING.with_borrow_mut(|l| l.insert(id, false));
        let Some(args) = args else { return Ok(()) };
        let mut ok = BOOL::default();
        let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
        unsafe {
            args.IsSuccess(&mut ok)?;
            args.WebErrorStatus(&mut status)?;
        }
        // 다른 곳으로 가거나 멈춰 그만둔 것은 실패가 아니다.
        if ok.as_bool() || status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
            return Ok(());
        }
        send(
            id,
            NavSignal::Failed {
                domain: "WebView2".into(),
                code: i64::from(status.0),
                message: String::new(),
                url: core.map(|c| taken(|uri| unsafe { c.Source(uri) })),
            },
        );
        Ok(())
    }));
    let mut token = 0;
    // 알림은 웹뷰와 함께 사라진다.
    let hooked = unsafe {
        view.core
            .add_NavigationStarting(&started, &mut token)
            .and_then(|()| view.core.add_NavigationCompleted(&completed, &mut token))
    };
    if let Err(e) = hooked {
        tracing::warn!("탭의 이동 알림을 걸지 못했다: {e}");
    }
}

/// 탭을 닫는다.
pub fn forget(id: usize) {
    LOADING.with_borrow_mut(|l| l.remove(&id));
}

/// WebView2의 기본 User-Agent는 Edge의 것이라 꼬리를 붙이지 않는다.
pub fn learn_user_agents(_main: View, _done: impl FnOnce(Agents) + 'static) {}

/// 탭의 아래 두 모서리를 둥글게 보인다.
pub fn round_bottom_corners(view: View, radius: f64) {
    stage::set_radius(&view, radius);
}

pub fn draw_while_covered(_view: View, _on: bool) {}

/// 웹뷰가 다음 장을 그리면 `done`을 부른다. 숨은 페이지는 장을 그리지 않으므로 바로 부른다.
pub fn after_paint(view: View, done: impl FnOnce() + 'static) {
    const SCRIPT: &str = "new Promise((done) => document.hidden ? done() : \
         requestAnimationFrame(() => requestAnimationFrame(() => done())))";
    let params = json!({ "expression": SCRIPT, "awaitPromise": true });
    cdp::call(&view, "Runtime.evaluate", params, |_| done());
}

pub fn read_state(view: View) -> PageState {
    let (mut back, mut forward) = (BOOL::default(), BOOL::default());
    unsafe {
        let _ = view.core.CanGoBack(&mut back);
        let _ = view.core.CanGoForward(&mut forward);
    }
    let loading = LOADING.with_borrow(|l| l.get(&view_id(&view)).copied().unwrap_or(false));
    PageState {
        url: Some(taken(|uri| unsafe { view.core.Source(uri) })).filter(|url| !url.is_empty()),
        title: taken(|title| unsafe { view.core.DocumentTitle(title) }),
        can_go_back: back.as_bool(),
        can_go_forward: forward.as_bool(),
        loading,
        // WebView2는 불러온 정도를 주지 않는다.
        progress: if loading { 0.0 } else { 1.0 },
    }
}

/// 페이지가 보는 폭(CSS px).
pub fn page_width(view: View) -> f64 {
    let (mut bounds, mut zoom) = (RECT::default(), 1.0);
    unsafe {
        let _ = view.controller.Bounds(&mut bounds);
        let _ = view.controller.ZoomFactor(&mut zoom);
    }
    f64::from(bounds.right - bounds.left) / scale_of(view.hwnd) / zoom
}

/// `dir` < 0이면 뒤로, 그 밖은 앞으로.
pub fn go(view: View, dir: i32) {
    let _ = unsafe {
        if dir < 0 {
            view.core.GoBack()
        } else {
            view.core.GoForward()
        }
    };
}

/// 지금 보이는 모습을 PNG(base64)로 찍는다.
pub fn snapshot(view: View, tx: oneshot::Sender<AppResult<String>>) {
    let params = json!({ "format": "png" });
    cdp::call(&view, "Page.captureScreenshot", params, |answer| {
        let _ = tx.send(answer.and_then(|v| {
            v["data"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| AppError::new(UNAVAILABLE, "웹뷰의 사진을 찍지 못했다"))
        }));
    });
}
