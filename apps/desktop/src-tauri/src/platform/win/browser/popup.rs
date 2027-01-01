//! 탭의 페이지가 여는 새 창(`window.open`, `target=_blank`)을 새 탭 웹뷰로 잇는 통로.
//!
//! wry는 새 창 요청을 미뤄 두었다가 `on_new_window`를 부르고, 만들 웹뷰로는 창의 첫 웹뷰만 받는다. 그래서 요청을 여기서도 받아 두고
//! `on_new_window`가 만든 자식 웹뷰를 `answer`로 요청에 직접 잇는다.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use tauri::webview::{NewWindowFeatures, WebviewBuilder};
use tauri::{Runtime, Url};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2NewWindowRequestedEventArgs;
use webview2_com::{NewWindowRequestedEventHandler, WindowCloseRequestedEventHandler};

use super::super::{View, taken, view_id};
use super::cdp;
use crate::browser::policy::{Navigation, judge};
use crate::error::AppResult;

/// 닫기를 부른 웹뷰(`view_id`)를 받는 곳.
pub type CloseSink = Box<dyn Fn(usize) + Send + Sync>;

static SINK: OnceLock<CloseSink> = OnceLock::new();

thread_local! {
    /// 아직 답하지 않은 요청. wry도 같은 차례로 부른다.
    static WAITING: RefCell<VecDeque<ICoreWebView2NewWindowRequestedEventArgs>> = RefCell::default();
    /// 지금 도는 `on_new_window`의 요청.
    static CURRENT: RefCell<Option<ICoreWebView2NewWindowRequestedEventArgs>> = RefCell::default();
    /// 새 창 요청에 이었고 아직 이동하지 않은 탭.
    static JOINED: RefCell<HashMap<usize, View>> = RefCell::default();
    /// 마지막으로 누른 링크.
    static LINK: RefCell<Option<(String, Instant)>> = const { RefCell::new(None) };
}

pub fn hook(_main: View, sink: impl FnOnce() -> CloseSink) {
    SINK.get_or_init(sink);
}

/// 이 탭이 여는 새 창과 스스로 닫는 것을 받는다.
pub fn listen(view: &View) {
    let id = view_id(view);
    let requested = NewWindowRequestedEventHandler::create(Box::new(|_, args| {
        // 이동할 수 없는 주소는 `on_new_window`가 웹뷰를 만들지 않고 거절한다.
        if let Some(args) = args
            && Url::parse(&taken(|uri| unsafe { args.Uri(uri) }))
                .is_ok_and(|url| matches!(judge(&url), Navigation::Allow))
        {
            WAITING.with_borrow_mut(|w| w.push_back(args));
        }
        Ok(())
    }));
    let closed = WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
        if let Some(sink) = SINK.get() {
            sink(id);
        }
        Ok(())
    }));
    let mut token = 0;
    let listening = unsafe {
        view.core
            .add_NewWindowRequested(&requested, &mut token)
            .and_then(|()| view.core.add_WindowCloseRequested(&closed, &mut token))
    };
    if let Err(e) = listening {
        tracing::warn!("페이지가 여는 새 창을 받지 못한다: {e}");
    }
}

/// 격리 공간에서 도는 스크립트: 페이지가 막지 않은 링크 누름의 주소를 알린다. 새 창 요청에는 링크인지 적혀 있지 않다.
pub fn link_script(send: &str) -> String {
    format!(
        "for (const kind of ['click', 'auxclick']) addEventListener(kind, (e) => {{ \
         const link = e.composedPath().find((n) => n instanceof HTMLAnchorElement && n.href); \
         if (link && !e.defaultPrevented) {send}(JSON.stringify({{ link: link.href }})); }});\n"
    )
}

/// 누른 링크의 주소를 적어 둔다.
pub fn clicked(link: &str) {
    LINK.set(Some((link.to_string(), Instant::now())));
}

/// 지금 도는 새 창 요청이 링크를 누른 것인가(스크립트의 `window.open`이나 폼이 아니라). 새 창 요청 하나를 다루기 시작할 때 부른다.
pub fn from_link() -> bool {
    let request = WAITING.with_borrow_mut(VecDeque::pop_front);
    let uri = request
        .as_ref()
        .map(|args| taken(|uri| unsafe { args.Uri(uri) }));
    CURRENT.set(request);
    LINK.take()
        .is_some_and(|(link, at)| Some(link) == uri && at.elapsed() < Duration::from_secs(1))
}

/// 지금 도는 새 창 요청에 이 웹뷰로 답한다.
pub fn answer(view: View) {
    let Some(args) = CURRENT.take() else { return };
    if let Err(e) = unsafe { args.SetNewWindow(&view.core) } {
        tracing::warn!("새 탭을 원래 페이지와 잇지 못했다: {e}");
    }
    JOINED.with_borrow_mut(|j| j.insert(view_id(&view), view));
}

/// 탭이 이동을 시작했다. 새 창 요청에 이은 탭은 안의 페이지가 바뀐 뒤 처음 이동하므로 이때 설정을 다시 건다.
pub fn started(id: usize) {
    if let Some(view) = JOINED.with_borrow_mut(|j| j.remove(&id)) {
        cdp::keep_again(&view);
    }
}

/// 탭을 닫는다.
pub fn forget(id: usize) {
    JOINED.with_borrow_mut(|j| j.remove(&id));
}

/// 원래 페이지와 이어진 웹뷰를 만들 준비. 같은 환경에서 만들어야 이어진다.
pub fn joined<R: Runtime>(
    builder: WebviewBuilder<R>,
    features: &NewWindowFeatures,
) -> AppResult<WebviewBuilder<R>> {
    Ok(builder.with_environment(features.opener().environment.clone()))
}
