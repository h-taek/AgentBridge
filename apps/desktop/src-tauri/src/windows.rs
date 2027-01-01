//! `window_*` 명령: 탭을 떼어 낸 새 창(라벨 `win-<창 id>`, spec/02 6.1절).
//!
//! - 새 창에는 자기 화면이 없다. 메인 화면이 `window.open`으로 연 빈 문서에 메인 화면의 코드가 탭을 그린다. 그래서 상태와 앱 명령은
//!   메인 웹뷰 하나에만 있다.
//! - 여는 순서: 화면이 `window_prepare`로 한 번 쓰는 표를 받아 그 표를 담은 빈 주소를 연다. 표가 없는 새 창 요청은 모두 거절한다.
//! - 새 창 웹뷰에는 메인의 스크립트와 명령 통로를 넘기지 않는다. 최상위 문서는 빈 문서에서 바뀌지 못한다(`stay_blank`). 그래도 바뀌면
//!   창을 닫는다.
//! - 창 닫기(신호등 등)는 멈춰 세우고 화면에 알린다. 화면이 남은 탭을 메인 창으로 옮긴 뒤 `window_close`로 닫는다.
//! - 메인 문서가 새로 뜨거나 메인 창이 사라지면 새 창을 모두 닫는다. 새 문서가 저장된 상태로 다시 연다.
//!
//! 화면에 알리는 이벤트: `window:loaded { id }`(빈 문서가 떴다), `window:focused { id }`(메인 창이면 null), `window:close-requested { id }`,
//! `window:bounds { id, x, y, width, height }`(논리 픽셀).

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::webview::{NewWindowFeatures, NewWindowResponse, PageLoadEvent, PageLoadPayload};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Runtime, State, TitleBarStyle, Url,
    Webview, WebviewUrl, WebviewWindowBuilder, Window, WindowEvent, ipc::Invoke,
};

use crate::error::{AppError, AppResult, NOT_FOUND, UNAVAILABLE};
use crate::{browser, core_link, drop, glass, keys};

const MAIN: &str = "main";
const PREFIX: &str = "win-";
const LOADED_EVENT: &str = "window:loaded";
const FOCUSED_EVENT: &str = "window:focused";
const CLOSE_EVENT: &str = "window:close-requested";
const BOUNDS_EVENT: &str = "window:bounds";
/// 처음 떼어 낼 때의 크기와 줄일 수 있는 가장 작은 크기.
const DEFAULT_SIZE: (f64, f64) = (1000.0, 700.0);
const MIN_SIZE: (f64, f64) = (480.0, 320.0);
/// 같은 자리에 뜬 창에서 비켜 여는 거리.
const CASCADE: f64 = 28.0;
/// 제목 줄(28px) 가운데에 신호등을 놓는 자리.
const LIGHTS: (f64, f64) = (14.0, 11.0);

/// 창의 자리(모든 화면을 아우르는 좌표, 논리 픽셀).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

struct Ticket {
    token: String,
    label: String,
    bounds: Option<Rect>,
}

/// 쓰지 않은 표. 창은 하나씩 열리므로 마지막 것만 둔다.
#[derive(Default)]
pub struct Windows(Mutex<Option<Ticket>>);

fn label_of(id: &str) -> AppResult<String> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(format!("{PREFIX}{id}"))
    } else {
        Err(AppError::invalid("창 id는 영문·숫자·-·_ 64자까지다"))
    }
}

/// 화면이 부르는 창 이름(메인 창이면 `None`) → 라벨.
pub fn host_label(id: Option<&str>) -> AppResult<String> {
    id.map_or_else(|| Ok(MAIN.to_string()), label_of)
}

/// 라벨 → 새 창 id. 새 창이 아니면 `None`이다.
pub fn id_of(label: &str) -> Option<&str> {
    label.strip_prefix(PREFIX).filter(|id| !id.is_empty())
}

/// 앱 화면을 그리는 창(메인 창과 새 창)의 라벨인가.
pub fn is_host(label: &str) -> bool {
    label == MAIN || id_of(label).is_some()
}

/// 앱 화면을 그리는 창 전부.
pub fn hosts<R: Runtime>(app: &AppHandle<R>) -> Vec<Window<R>> {
    app.windows()
        .into_values()
        .filter(|w| is_host(w.label()))
        .collect()
}

/// 저장된 자리를 지금 모니터에 맞춘다. 창을 잡아 끌 제목 줄이 어느 모니터에도 넉넉히 걸치지 않으면(그 모니터를 뺐다) `home` 모니터
/// 가운데에 연다. 자리를 모르면 `near`(메인 창) 가운데에 연다. 크기는 놓을 모니터를 넘지 않는다.
fn place(saved: Option<Rect>, screens: &[Rect], home: Rect, near: Rect) -> Rect {
    const GRIP: f64 = 80.0;
    let grip = |r: &Rect, s: &Rect| {
        let across = (r.x + r.width).min(s.x + s.width) - r.x.max(s.x);
        across >= GRIP && r.y >= s.y - 1.0 && r.y + 28.0 <= s.y + s.height
    };
    let fit = |want: f64, min: f64, room: f64| want.max(min).min(room);
    if let Some(r) = saved
        && let Some(s) = screens.iter().find(|s| grip(&r, s))
    {
        return Rect {
            width: fit(r.width, MIN_SIZE.0, s.width),
            height: fit(r.height, MIN_SIZE.1, s.height),
            ..r
        };
    }
    let (width, height) = saved.map_or(DEFAULT_SIZE, |r| (r.width, r.height));
    let width = fit(width, MIN_SIZE.0, home.width);
    let height = fit(height, MIN_SIZE.1, home.height);
    let around = if saved.is_some() { home } else { near };
    let at = |start: f64, room: f64, size: f64, lo: f64, span: f64| {
        (start + (room - size) / 2.0).clamp(lo, (lo + span - size).max(lo))
    };
    Rect {
        x: at(around.x, around.width, width, home.x, home.width),
        y: at(around.y, around.height, height, home.y, home.height),
        width,
        height,
    }
}

fn rect_of<R: Runtime>(window: &Window<R>) -> tauri::Result<Rect> {
    let scale = window.scale_factor()?;
    let at: LogicalPosition<f64> = window.outer_position()?.to_logical(scale);
    let size: LogicalSize<f64> = window.inner_size()?.to_logical(scale);
    Ok(Rect {
        x: at.x,
        y: at.y,
        width: size.width,
        height: size.height,
    })
}

fn screen_rect(m: &tauri::Monitor) -> Rect {
    let area = m.work_area();
    let at: LogicalPosition<f64> = area.position.to_logical(m.scale_factor());
    let size: LogicalSize<f64> = area.size.to_logical(m.scale_factor());
    Rect {
        x: at.x,
        y: at.y,
        width: size.width,
        height: size.height,
    }
}

fn place_now<R: Runtime>(app: &AppHandle<R>, saved: Option<Rect>) -> tauri::Result<Rect> {
    let main = app.get_window(MAIN).ok_or(tauri::Error::WindowNotFound)?;
    let near = rect_of(&main)?;
    let screens: Vec<Rect> = app.available_monitors()?.iter().map(screen_rect).collect();
    let home = main
        .current_monitor()?
        .map(|m| screen_rect(&m))
        .or_else(|| screens.first().copied())
        .unwrap_or(near);
    let mut at = place(saved, &screens, home, near);
    if saved.is_none() {
        // 앞서 떼어 낸 창을 똑같은 자리에서 덮지 않게 비켜 연다.
        let taken: Vec<Rect> = hosts(app).iter().filter_map(|w| rect_of(w).ok()).collect();
        while taken
            .iter()
            .any(|r| (r.x - at.x).abs() < 1.0 && (r.y - at.y).abs() < 1.0)
        {
            at.x += CASCADE;
            at.y += CASCADE;
        }
        at = place(Some(at), &screens, home, near);
    }
    Ok(at)
}

/// 새 창 하나를 열 표를 준다. 화면은 곧바로 `window.open('about:blank#<표>')`를 부른다.
#[tauri::command]
fn window_prepare<R: Runtime>(
    app: AppHandle<R>,
    windows: State<'_, Windows>,
    id: String,
    bounds: Option<Rect>,
) -> AppResult<String> {
    let label = label_of(&id)?;
    if app.get_window(&label).is_some() {
        return Err(AppError::new(crate::error::CONFLICT, "이미 열린 창이다"));
    }
    let token = ergane_platform::random::hex(16)?;
    *windows.0.lock().unwrap() = Some(Ticket {
        token: token.clone(),
        label,
        bounds,
    });
    Ok(token)
}

/// 메인 웹뷰의 새 창 요청(`lib.rs`가 건다). 표가 맞을 때만 창을 만든다.
pub fn on_new_window<R: Runtime>(
    app: &AppHandle<R>,
    url: &Url,
    features: NewWindowFeatures,
) -> NewWindowResponse<R> {
    let ticket = {
        let windows = app.state::<Windows>();
        let mut waiting = windows.0.lock().unwrap();
        let ours = url.scheme() == "about"
            && waiting
                .as_ref()
                .is_some_and(|t| url.fragment() == Some(t.token.as_str()));
        if ours { waiting.take() } else { None }
    };
    let Some(ticket) = ticket else {
        return NewWindowResponse::Deny;
    };
    match open(app, &ticket, features) {
        Ok(window) => NewWindowResponse::Create { window },
        Err(e) => {
            tracing::warn!("새 창을 열지 못했다: {e}");
            NewWindowResponse::Deny
        }
    }
}

fn open<R: Runtime>(
    app: &AppHandle<R>,
    ticket: &Ticket,
    features: NewWindowFeatures,
) -> tauri::Result<tauri::WebviewWindow<R>> {
    let at = place_now(app, ticket.bounds)?;
    #[cfg(target_os = "macos")]
    native::own_controller(&features);
    let window = WebviewWindowBuilder::new(
        app,
        &ticket.label,
        WebviewUrl::External("about:blank".parse().unwrap()),
    )
    .window_features(features)
    .title("Ergane")
    .position(at.x, at.y)
    .inner_size(at.width, at.height)
    .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
    .title_bar_style(TitleBarStyle::Overlay)
    .hidden_title(true)
    .traffic_light_position(LogicalPosition::new(LIGHTS.0, LIGHTS.1))
    .transparent(true)
    // 앱을 앞으로 꺼내지 않는다. 사용자가 연 창은 화면이 `window_focus`로 앞에 둔다.
    .focused(false)
    .on_navigation(may_load)
    .on_new_window(|_, _| NewWindowResponse::Deny)
    .build()?;
    let webview: &Webview<R> = window.as_ref();
    drop::listen(webview);
    core_link::follow_focus(&webview.window());
    #[cfg(target_os = "macos")]
    {
        let handle = app.clone();
        let keys = app.state::<keys::Keys>().inner().clone();
        webview.with_webview(move |platform| {
            let view = platform.inner();
            keys.add_host(view as usize);
            browser::add_host(&handle, view);
            native::stay_blank(view);
            native::take_keyboard(view);
        })?;
        glass::apply_to(&webview.window());
        native::keep_timers(app, true);
    }
    Ok(window)
}

/// 새 창 웹뷰 안의 틀이 갈 수 있는 주소. 메인 화면의 틀과 같되 앱 문서는 뺀다(`is_app_url`).
fn may_load(url: &Url) -> bool {
    !matches!(url.scheme(), "tauri" | "https")
        && url.host_str() != Some("tauri.localhost")
        && crate::is_app_url(url, None)
}

fn window_of<R: Runtime>(app: &AppHandle<R>, id: Option<&str>) -> AppResult<Window<R>> {
    app.get_window(&host_label(id)?)
        .ok_or_else(|| AppError::new(NOT_FOUND, "그 창이 없다"))
}

fn tauri_error(e: tauri::Error) -> AppError {
    AppError::external(UNAVAILABLE, e.to_string())
}

/// 새 창을 닫는다. 화면이 탭을 모두 옮긴 뒤 부른다.
#[tauri::command]
fn window_close<R: Runtime>(app: AppHandle<R>, id: String) -> AppResult<()> {
    match app.get_window(&label_of(&id)?) {
        Some(window) => {
            // 아직 옮기지 않은 브라우저 탭이 창과 함께 사라지지 않게 메인 창으로 옮긴다.
            browser::evacuate(&app, &window);
            destroy(&app, &window).map_err(tauri_error)
        }
        None => Ok(()),
    }
}

fn destroy<R: Runtime>(app: &AppHandle<R>, window: &Window<R>) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    if let Some(webview) = app.get_webview(window.label()) {
        let keys = app.state::<keys::Keys>().inner().clone();
        let _ = webview.with_webview(move |platform| {
            keys.remove_host(platform.inner() as usize);
            browser::remove_host(platform.inner());
        });
    }
    window.destroy()?;
    #[cfg(target_os = "macos")]
    if !app
        .windows()
        .keys()
        .any(|l| id_of(l).is_some() && l != window.label())
    {
        native::keep_timers(app, false);
    }
    Ok(())
}

/// 메인 문서가 사라졌다. 새 창을 모두 닫는다.
pub fn close_all<R: Runtime>(app: &AppHandle<R>) {
    for window in hosts(app) {
        if id_of(window.label()).is_some()
            && let Err(e) = destroy(app, &window)
        {
            tracing::warn!("새 창을 닫지 못했다: {e}");
        }
    }
}

/// 창을 앞에 두고 키보드 초점을 준다. 사용자가 다른 앱을 쓰고 있으면 아무 일도 하지 않는다.
#[tauri::command]
fn window_focus<R: Runtime>(app: AppHandle<R>, id: Option<String>) -> AppResult<()> {
    let window = window_of(&app, id.as_deref())?;
    #[cfg(target_os = "macos")]
    app.run_on_main_thread(move || native::bring_forward(&window))
        .map_err(tauri_error)?;
    #[cfg(not(target_os = "macos"))]
    let _ = window;
    Ok(())
}

/// 제목 줄 끌기. 누른 채 부른다.
#[tauri::command]
fn window_drag<R: Runtime>(app: AppHandle<R>, id: String) -> AppResult<()> {
    window_of(&app, Some(&id))?
        .start_dragging()
        .map_err(tauri_error)
}

/// 제목 줄 더블클릭: 화면 채우기와 원래 크기를 오간다.
#[tauri::command]
fn window_toggle_zoom<R: Runtime>(app: AppHandle<R>, id: String) -> AppResult<()> {
    let window = window_of(&app, Some(&id))?;
    if window.is_maximized().map_err(tauri_error)? {
        window.unmaximize()
    } else {
        window.maximize()
    }
    .map_err(tauri_error)
}

/// macOS 창 목록에 보일 제목.
#[tauri::command]
fn window_set_title<R: Runtime>(app: AppHandle<R>, id: String, title: String) -> AppResult<()> {
    window_of(&app, Some(&id))?
        .set_title(&title)
        .map_err(tauri_error)
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        window_prepare,
        window_close,
        window_focus,
        window_drag,
        window_toggle_zoom,
        window_set_title
    ]
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Windows::default());
    Ok(())
}

/// `lib.rs`의 창 이벤트가 부른다.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    let app = window.app_handle();
    let label = window.label();
    if !is_host(label) {
        return;
    }
    let id = id_of(label);
    let sent = match event {
        WindowEvent::Focused(true) => app.emit_to(MAIN, FOCUSED_EVENT, json!({ "id": id })),
        WindowEvent::CloseRequested { api, .. } if id.is_some() => {
            api.prevent_close();
            app.emit_to(MAIN, CLOSE_EVENT, json!({ "id": id }))
        }
        WindowEvent::Moved(_) | WindowEvent::Resized(_)
            if id.is_some() && !window.is_fullscreen().unwrap_or(true) =>
        {
            let Ok(r) = rect_of(window) else { return };
            app.emit_to(
                MAIN,
                BOUNDS_EVENT,
                json!({ "id": id, "x": r.x, "y": r.y, "width": r.width, "height": r.height }),
            )
        }
        // 메인 화면이 사라지면 새 창을 그릴 것이 없다. 마지막 창까지 닫혀야 앱이 끝난다.
        WindowEvent::Destroyed if id.is_none() => {
            close_all(app);
            Ok(())
        }
        _ => Ok(()),
    };
    if let Err(e) = sent {
        tracing::warn!("창의 변화를 화면에 알리지 못했다: {e}");
    }
}

/// `lib.rs`의 페이지 로드 훅이 부른다.
pub fn on_page_load<R: Runtime>(webview: &Webview<R>, payload: &PageLoadPayload<'_>) {
    let app = webview.app_handle();
    let Some(id) = id_of(webview.label()) else {
        if webview.label() == MAIN && payload.event() == PageLoadEvent::Started {
            close_all(app);
        }
        return;
    };
    let blank = payload.url().scheme() == "about";
    let sent = match payload.event() {
        PageLoadEvent::Started if !blank => {
            tracing::warn!("새 창의 문서가 바뀌어 닫는다");
            app.emit_to(MAIN, CLOSE_EVENT, json!({ "id": id }))
        }
        PageLoadEvent::Finished if blank => {
            if let Ok(r) = rect_of(&webview.window()) {
                let at =
                    json!({ "id": id, "x": r.x, "y": r.y, "width": r.width, "height": r.height });
                let _ = app.emit_to(MAIN, BOUNDS_EVENT, at);
            }
            app.emit_to(MAIN, LOADED_EVENT, json!({ "id": id }))
        }
        _ => Ok(()),
    };
    if let Err(e) = sent {
        tracing::warn!("새 창의 문서를 화면에 알리지 못했다: {e}");
    }
}

#[cfg(target_os = "macos")]
mod native {
    use std::ffi::c_void;
    use std::sync::OnceLock;

    use block2::Block;
    use objc2::ffi::{
        OBJC_ASSOCIATION_ASSIGN, class_replaceMethod, objc_getAssociatedObject,
        objc_setAssociatedObject,
    };
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::NSString;
    use tauri::webview::NewWindowFeatures;
    use tauri::{AppHandle, Manager, Runtime, Window};

    /// 새 창 웹뷰가 메인 웹뷰의 스크립트와 명령 통로를 나눠 쓰지 않게 새 것을 쥐여 준다.
    pub fn own_controller(features: &NewWindowFeatures) {
        // WebKit이 넘긴 살아 있는 설정이다. 설정이 새 통로를 붙잡고(+1), 우리 몫은 놓는다.
        unsafe {
            let config: *const AnyObject =
                (&*features.opener().target_configuration as *const _) as *const AnyObject;
            let fresh: *mut AnyObject = msg_send![class!(WKUserContentController), new];
            let _: () = msg_send![config, setUserContentController: fresh];
            let _: () = msg_send![fresh, release];
        }
    }

    /// 이 웹뷰의 최상위 문서가 빈 문서에서 다른 주소로 가지 못하게 한다. wry의 이동 훅은 안쪽 틀의 이동과 가리지 못해 위임 메서드 앞에서
    /// 거른다. 위임 클래스는 웹뷰가 모두 나눠 쓰므로 표시해 둔 웹뷰에만 적용한다.
    pub fn stay_blank(view: *mut c_void) {
        type Decide = unsafe extern "C-unwind" fn(
            &AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut c_void,
        );
        static MARK: u8 = 0;
        static ORIGINAL: OnceLock<Decide> = OnceLock::new();

        unsafe extern "C-unwind" fn decide(
            this: &AnyObject,
            sel: Sel,
            view: *mut AnyObject,
            action: *mut AnyObject,
            handler: *mut c_void,
        ) {
            // WebKit이 넘긴 살아 있는 객체들이다. 위임의 원래 메서드는 같은 모양이다.
            unsafe {
                if !objc_getAssociatedObject(view, (&raw const MARK).cast()).is_null() {
                    let frame: *mut AnyObject = msg_send![action, targetFrame];
                    let top: bool = !frame.is_null() && msg_send![frame, isMainFrame];
                    let request: *mut AnyObject = msg_send![action, request];
                    let url: *mut AnyObject = msg_send![request, URL];
                    let scheme: Option<Retained<NSString>> = msg_send![url, scheme];
                    if top && scheme.is_none_or(|s| s.to_string() != "about") {
                        (*handler.cast::<Block<dyn Fn(isize)>>()).call((0 /* Cancel */,));
                        return;
                    }
                }
                if let Some(original) = ORIGINAL.get() {
                    original(this, sel, view, action, handler);
                }
            }
        }

        // with_webview가 넘긴 살아 있는 웹뷰다. 표시는 웹뷰와 함께 사라진다.
        unsafe {
            let view = view as *mut AnyObject;
            objc_setAssociatedObject(
                view,
                (&raw const MARK).cast(),
                (class!(NSObject) as *const _ as *mut AnyObject).cast(),
                OBJC_ASSOCIATION_ASSIGN,
            );
            let delegate: *mut AnyObject = msg_send![view, navigationDelegate];
            let class = (*delegate).class();
            let sel = sel!(webView:decidePolicyForNavigationAction:decisionHandler:);
            ORIGINAL.get_or_init(|| {
                let original = class
                    .instance_method(sel)
                    .expect("wry의 위임이 가진 메서드다")
                    .implementation();
                class_replaceMethod(
                    class as *const AnyClass as *mut AnyClass,
                    sel,
                    std::mem::transmute::<Decide, Imp>(decide),
                    c"v@:@@@?".as_ptr(),
                );
                std::mem::transmute::<Imp, Decide>(original)
            });
        }
    }

    /// 창 안에서 앱 화면이 키 입력을 받게 한다. 창의 순서와 앞에 있는 앱은 바꾸지 않는다.
    pub fn take_keyboard(view: *mut c_void) {
        // with_webview가 넘긴 살아 있는 웹뷰다.
        unsafe {
            let view = view as *mut AnyObject;
            let window: *mut AnyObject = msg_send![view, window];
            if !window.is_null() {
                let _: Bool = msg_send![window, makeFirstResponder: view];
            }
        }
    }

    /// 메인 스레드에서만 부른다.
    pub fn bring_forward<R: Runtime>(window: &Window<R>) {
        let Ok(ns_window) = window.ns_window() else {
            return;
        };
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let active: bool = msg_send![app, isActive];
            if active {
                let nil = std::ptr::null_mut::<AnyObject>();
                let _: () = msg_send![ns_window as *mut AnyObject, makeKeyAndOrderFront: nil];
            }
        }
    }

    /// 새 창이 있는 동안에는 메인 창이 가려져도 메인 화면의 타이머를 늦추지 않는다. 새 창의 탭도 그 타이머로 돈다. WebKit의 비공개
    /// 설정이라 없으면 그대로 둔다.
    pub fn keep_timers<R: Runtime>(app: &AppHandle<R>, on: bool) {
        let Some(main) = app.get_webview(super::MAIN) else {
            return;
        };
        let _ = main.with_webview(move |platform| unsafe {
            let config: *mut AnyObject =
                msg_send![platform.inner() as *mut AnyObject, configuration];
            let preferences: *mut AnyObject = msg_send![config, preferences];
            let known: bool = msg_send![
                preferences,
                respondsToSelector: sel!(_setHiddenPageDOMTimerThrottlingEnabled:)
            ];
            if known {
                let _: () = msg_send![preferences, _setHiddenPageDOMTimerThrottlingEnabled: !on];
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    // 잡는 결함: 외부 모니터에 있던 창을 그 모니터를 뺀 뒤 되살려, 보이지 않는 곳에 열려 꺼낼 수 없다. 반대로 아직 연결된 모니터의
    // 창까지 옮겨 놓은 자리가 앱을 켤 때마다 바뀐다.
    #[test]
    fn a_window_saved_on_a_missing_monitor_opens_where_it_can_be_seen() {
        let home = rect(0.0, 25.0, 1500.0, 900.0);
        let right = rect(1500.0, 0.0, 1920.0, 1055.0);
        let near = rect(100.0, 50.0, 1200.0, 800.0);
        let saved = rect(1700.0, 100.0, 1000.0, 700.0);
        assert_eq!(place(Some(saved), &[home, right], home, near), saved);
        assert_eq!(
            place(Some(saved), &[home], home, near),
            rect(250.0, 125.0, 1000.0, 700.0)
        );
        // 제목 줄이 화면 아래로 넘어간 자리도 끌어낼 수 없다.
        let below = rect(100.0, 920.0, 800.0, 600.0);
        assert_eq!(
            place(Some(below), &[home], home, near),
            rect(350.0, 175.0, 800.0, 600.0)
        );
    }

    // 잡는 결함: 새 창의 웹뷰가 앱 문서나 바깥 주소로 이동한다. 탭 안의 HTML 뷰어 · PDF 틀은 그대로 떠야 한다.
    #[test]
    fn a_new_window_never_loads_the_app_or_an_outside_page() {
        for (url, ok) in [
            ("about:blank", true),
            ("about:srcdoc", true),
            ("http://127.0.0.1:18765/docs/a.html", true),
            ("abmedia://localhost/key/local/%2Fa.pdf", true),
            ("tauri://localhost/index.html", false),
            ("http://tauri.localhost/", false),
            ("https://tauri.localhost/", false),
            ("https://example.com/", false),
            ("file:///etc/hosts", false),
        ] {
            assert_eq!(may_load(&Url::parse(url).unwrap()), ok, "{url}");
        }
    }
}
