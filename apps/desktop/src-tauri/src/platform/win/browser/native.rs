//! 탭 웹뷰에 직접 닿는 일: 지금 상태 읽기, 이동 기록 이동, 사진, 이동 알림.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::json;
use tokio::sync::oneshot;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_WEB_ERROR_STATUS, COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT,
    COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED, COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN,
    ICoreWebView2_11, ICoreWebView2Settings5,
};
use webview2_com::{
    ContextMenuRequestedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler,
};
use windows::core::{BOOL, Interface};

use super::super::{View, keys, taken, view_id};
use super::emulation::IPHONE;
use super::{cdp, dialog, input, popup, stage};
use crate::browser::native::{Agents, NavSignal, NavSink, PageState};
use crate::error::{AppError, AppResult, UNAVAILABLE};

static SINK: OnceLock<NavSink> = OnceLock::new();

thread_local! {
    /// 불러오는 중인 탭.
    static LOADING: RefCell<HashMap<usize, bool>> = RefCell::default();
    /// 탭마다 마지막으로 문서를 받지 못한 까닭(`net::ERR_…`).
    static REASONS: RefCell<HashMap<usize, String>> = RefCell::default();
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

/// 새로 만든 탭 웹뷰를 준비한다.
pub fn prepare_tab(view: View) {
    dialog::listen(&view);
    popup::listen(&view);
    input::listen(&view);
    keys::listen(&view);
    if let Err(e) = unsafe { set_up(&view) } {
        tracing::warn!("탭 웹뷰를 준비하지 못했다: {e}");
    }
    listen_navigation(&view);
}

unsafe fn set_up(view: &View) -> windows::core::Result<()> {
    unsafe {
        let settings: ICoreWebView2Settings5 = view.core.Settings()?.cast()?;
        // 새로 고침 · 찾기 · 인쇄 같은 웹 엔진의 단축키. 앱이 자기 단축키로 한다.
        settings.SetAreBrowserAcceleratorKeysEnabled(false)?;
        // 트랙패드 핀치 확대(spec/02 6.3절).
        settings.SetIsPinchZoomEnabled(true)?;
        // 열지 못한 페이지는 화면이 알린다.
        settings.SetIsBuiltInErrorPageEnabled(false)?;
        let guarded = view.clone();
        let menu = ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
            match args.filter(|_| stage::unattended(&guarded)) {
                // 페이지는 `contextmenu` 이벤트를 그대로 받는다.
                Some(args) => args.SetHandled(true),
                None => Ok(()),
            }
        }));
        let core: ICoreWebView2_11 = view.core.cast()?;
        core.add_ContextMenuRequested(&menu, &mut 0)
    }
}

/// 탭의 이동 시작과 실패를 받는다.
fn listen_navigation(view: &View) {
    let id = view_id(view);
    let started = NavigationStartingEventHandler::create(Box::new(move |_, _| {
        popup::started(id);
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
        let reason = REASONS.with_borrow_mut(|r| r.remove(&id));
        let message = reason.unwrap_or_default();
        // WebView2는 거절된 연결을 까닭 없음으로 알린다.
        if status == COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN
            && message == "net::ERR_CONNECTION_REFUSED"
        {
            status = COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT;
        }
        send(
            id,
            NavSignal::Failed {
                domain: "WebView2".into(),
                code: i64::from(status.0),
                message,
                url: core.map(|c| taken(|uri| unsafe { c.Source(uri) })),
            },
        );
        Ok(())
    }));
    cdp::listen(view, "Network.loadingFailed", move |event| {
        if event["type"] == "Document"
            && let Some(reason) = event["errorText"].as_str()
        {
            REASONS.with_borrow_mut(|r| r.insert(id, reason.into()));
        }
    });
    // 받은 내용은 쌓아 두지 않는다.
    let buffers = json!({ "maxTotalBufferSize": 0, "maxResourceBufferSize": 0 });
    cdp::keep(view, "Network.enable", buffers);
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
    REASONS.with_borrow_mut(|r| r.remove(&id));
    cdp::forget(id);
    popup::forget(id);
}

/// WebView2의 기본 User-Agent는 Edge의 것이라 꼬리를 붙이지 않는다.
pub fn learn_user_agents(_main: View, done: impl FnOnce(Agents) + 'static) {
    done(Agents {
        desktop: None,
        mobile: Some(IPHONE.into()),
    });
}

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

pub fn page_width(view: View) -> f64 {
    stage::page_width(&view)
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
