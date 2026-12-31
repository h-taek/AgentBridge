//! `browser_*` 명령: 브라우저 탭의 일반 웹 페이지를 띄우는 자식 웹뷰(라벨 `browser-<탭 id>`, 계획 4.4·4.5절).
//!
//! - 탭이 있는 창(메인 창이나 새 창, `windows`)에 `Window::add_child`로 붙이고, 위치·크기는 프런트가 탭 자리의 DOM 사각형을
//!   따라가며 알려 준다. 탭이 가려지면 숨긴다.
//! - 붙인 뒤 앱 화면(메인 웹뷰) 아래로 옮긴다. 위에 뜬 면 자리 밖의 클릭·끌기는 이 웹뷰가 받는다(`layer`).
//! - 쿠키·localStorage는 앱의 기본 저장소에 남아 앱을 다시 띄워도 로그인이 유지된다(research 13 2절).
//! - 이 웹뷰는 앱 명령도 플러그인 명령도 쓰지 못한다: `allows`는 늘 `false`이고 원격 출처에 권한 파일이 없다(4.5절).
//! - 웹 페이지(`http`·`https`)와 빈 문서만 이동한다. `file:`·앱 스킴 등으로 넘어가는 이동은 취소한다.
//! - 페이지가 여는 새 창(`window.open`, `target=_blank`)은 원래 페이지와 이어진 새 탭 웹뷰다(`open_popup`, `popup`). 웹뷰를 먼저 만들고
//!   `popup`으로 알리면 화면이 그 id의 탭을 연다.
//! - 웹 프로세스가 죽으면 `dead`를 알리고(`recover`가 `on_web_content_process_terminate`를 부른다), 프런트가 다시 불러오기를
//!   안내한다.
//! - 메인 문서가 새로 뜨면(`browser_subscribe`) 앞 문서가 만든 웹뷰는 모두 닫는다.
//!
//! - 메인 프레임 이동의 시작과 실패는 wry가 알리지 않아 `native::hook_navigation`으로 받는다(spec/02 6.3절 진행 막대·'페이지를 열 수
//!   없음' 화면). 위임 알림은 WKWebView 포인터로 오므로 탭 웹뷰를 만들 때 포인터 → 라벨을 적어 둔다.
//!
//! 프런트로 가는 채널 메시지: `{ type: 'load', id, phase: 'started' | 'finished', url }`, `{ type: 'title', id, title }`,
//! `{ type: 'world', id, msg }`, `{ type: 'painted', id }`, `{ type: 'dead', id }`, `{ type: 'navStart', id }`, `{ type: 'failed', id, domain, code, message, url }`,
//! `{ type: 'popup', id, popup, link }`(`id` 탭의 페이지가 새 창을 열었다), `{ type: 'closed', id }`(페이지가 자기 창을 닫았다).

mod dialog;
#[cfg(target_os = "macos")]
mod dialog_scripts;
mod emulation;
mod files;
mod gif;
mod input;
mod layer;
mod native;
mod policy;
#[cfg(target_os = "macos")]
mod popup;
mod recording;
mod shot;
mod stage;
mod world;

use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[cfg(target_os = "macos")]
use objc2::rc::Retained;
use serde_json::{Value, json};
use tauri::webview::{NewWindowFeatures, NewWindowResponse, PageLoadEvent};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Runtime, State, Webview,
    WebviewBuilder, WebviewUrl, Window,
    ipc::{Channel, Invoke},
};
use tokio::sync::oneshot;

use crate::error::{AppError, AppResult, NOT_FOUND, UNAVAILABLE};
use crate::windows;
#[cfg(target_os = "macos")]
pub use input::returned as returned_agent_key;
use native::PageState;
use policy::{
    Bounds, Navigation, id_of, is_load_failure, judge, label_of, parse_web_url, with_safari_tail,
};

/// 브라우저 탭 웹뷰(라벨 `browser-*`)가 부를 수 있는 앱 명령. 메인 웹뷰가 아닌 웹뷰는 이 함수가 허락한 명령만 쓴다.
/// 원격 출처에는 앱 명령 권한을 주지 않는다(계획 4.5절). 이 함수는 계속 아무것도 허락하지 않는다.
pub fn allows(_label: &str, _command: &str) -> bool {
    false
}

#[derive(Default)]
struct Inner {
    sink: Mutex<Option<Channel<Value>>>,
    /// 탭 웹뷰마다 마지막으로 받아들인 자리·보임 요청의 번호. 번호가 더 작은 늦은 요청은 버린다(빠른 탭 전환에서 앞 요청이 뒤늦게
    /// 숨긴 웹뷰를 다시 보이는 일을 막는다).
    layout_seq: Mutex<HashMap<String, u64>>,
    /// 탭 웹뷰에 쓸 User-Agent(엔진 기본 + Safari 꼬리, `learn_user_agent`). 아직 모르거나 붙일 것이 없으면 엔진 기본값을 쓴다.
    user_agent: Mutex<Option<String>>,
    mobile_user_agent: Mutex<Option<String>>,
    layouts: Mutex<HashMap<String, Layout>>,
    recordings: Mutex<HashMap<String, recording::Recording>>,
    /// 탭 웹뷰의 WKWebView 포인터 값 → 라벨. 이동 시작·실패 알림이 어느 탭의 것인지 찾는다.
    natives: Mutex<HashMap<usize, String>>,
}

#[derive(Clone)]
struct Layout {
    bounds: Bounds,
    emulation: emulation::Emulation,
    /// 사이트별 배율(1이 100%).
    zoom: f64,
    /// 가려졌지만 에이전트가 다뤄 창 밖 자리에서 계속 그리는 중이다. 숨긴 웹뷰의 페이지는 화면을 그리지 않는다.
    parked: bool,
    original_user_agent: Option<String>,
}

/// 창 밖 자리(왼쪽). 창 안 어디와도 겹치지 않는다.
const PARKED_X: f64 = -100_000.0;

#[derive(Clone, Default)]
pub struct Browser(Arc<Inner>);

impl Browser {
    /// 탭 자리 · 뷰포트 · 사이트별 배율 가운데 하나를 바꾸고 웹뷰의 자리와 배율을 다시 건다. 페이지가 탭 자리 안 어디에 얼마로
    /// 보이는지(`layout`, 창 좌표)를 화면에 알린다.
    fn place<R: Runtime>(
        &self,
        webview: &Webview<R>,
        id: &str,
        change: impl FnOnce(&mut Layout),
    ) -> AppResult<Layout> {
        let layout = {
            let mut layouts = self.0.layouts.lock().unwrap();
            let layout = layouts
                .get_mut(webview.label())
                .ok_or_else(|| AppError::new(NOT_FOUND, "탭 자리가 없다"))?;
            change(layout);
            layout.clone()
        };
        let (frame, zoom) = layout.emulation.place(layout.bounds, layout.zoom);
        let page = layout.emulation.size;
        let at = Bounds {
            x: if layout.parked { PARKED_X } else { frame.x },
            ..frame
        };
        webview
            .with_webview(move |platform| stage::place(platform.inner(), at, page, zoom))
            .map_err(tauri_error)?;
        self.emit(json!({
            "type": "layout",
            "id": id,
            "x": frame.x - layout.bounds.x,
            "y": frame.y - layout.bounds.y,
            "zoom": zoom,
        }));
        Ok(layout)
    }

    /// 사용자가 누른 탭 웹뷰를 화면에 알린다(탭 초점이 따라오게).
    fn pressed(&self, ptr: usize) {
        let label = self.0.natives.lock().unwrap().get(&ptr).cloned();
        if let Some(id) = label.as_deref().and_then(id_of) {
            self.emit(json!({ "type": "pressed", "id": id }));
        }
    }

    /// 페이지가 자기 창을 닫았다(`window.close()`). 탭은 화면이 닫는다.
    #[cfg(target_os = "macos")]
    fn closed(&self, ptr: usize) {
        let label = self.0.natives.lock().unwrap().get(&ptr).cloned();
        if let Some(id) = label.as_deref().and_then(id_of) {
            self.emit(json!({ "type": "closed", "id": id }));
        }
    }

    /// 위임이 알린 이동 시작·실패를 그 탭의 메시지로 보낸다. 탭 웹뷰가 아닌 웹뷰의 알림과 실패가 아닌 취소는 버린다.
    fn nav_signal(&self, ptr: usize, signal: native::NavSignal) {
        let Some(label) = self.0.natives.lock().unwrap().get(&ptr).cloned() else {
            return;
        };
        let Some(id) = id_of(&label) else { return };
        match signal {
            native::NavSignal::Started => self.emit(json!({ "type": "navStart", "id": id })),
            native::NavSignal::Failed {
                domain,
                code,
                message,
                url,
            } => {
                if is_load_failure(&domain, code) {
                    self.emit(json!({
                        "type": "failed", "id": id, "domain": domain, "code": code,
                        "message": message, "url": url,
                    }));
                }
            }
        }
    }

    fn emit(&self, message: Value) {
        if let Some(channel) = self.0.sink.lock().unwrap().as_ref() {
            let _ = channel.send(message);
        }
    }

    /// 자리·보임 요청을 받아들일지. 이 탭의 마지막 번호보다 작으면 늦은 요청이라 버린다.
    fn accept_layout(&self, label: &str, seq: u64) -> bool {
        let mut map = self.0.layout_seq.lock().unwrap();
        let last = map.entry(label.to_string()).or_insert(0);
        if seq < *last {
            return false;
        }
        *last = seq;
        true
    }
}

fn webview_of<R: Runtime>(app: &AppHandle<R>, id: &str) -> AppResult<Webview<R>> {
    let label = label_of(id)?;
    app.get_webview(&label)
        .ok_or_else(|| AppError::new(NOT_FOUND, "그 탭의 웹뷰가 없다"))
}

/// 앱 웹뷰 에러를 `AppError`로.
fn tauri_error(e: tauri::Error) -> AppError {
    AppError::external(UNAVAILABLE, e.to_string())
}

/// 새 문서가 메인 웹뷰를 차지했다. 앞 문서가 만든 탭 웹뷰를 모두 닫고 새 채널을 건다.
#[tauri::command]
fn browser_subscribe<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    channel: Channel<Value>,
) {
    *browser.0.sink.lock().unwrap() = Some(channel);
    close_all(&app, &browser);
}

/// 탭 웹뷰를 모두 닫고 그 상태를 지운다.
fn close_all<R: Runtime>(app: &AppHandle<R>, browser: &Browser) {
    browser.0.layout_seq.lock().unwrap().clear();
    browser.0.layouts.lock().unwrap().clear();
    browser.0.recordings.lock().unwrap().clear();
    browser.0.natives.lock().unwrap().clear();
    for (label, webview) in app.webviews() {
        if id_of(&label).is_some() {
            let _ = webview.with_webview(move |platform| {
                dialog::close(platform.inner());
                world::remove(platform.inner());
                stage::remove(platform.inner());
            });
            let _ = webview.close();
        }
    }
}

/// 메인 웹뷰에 새 문서가 들어서기 시작했다(`lib.rs`의 페이지 로드 훅). 앞 문서가 만든 탭 웹뷰는 그 문서와 함께 쓸모가 없어졌다 —
/// 다음 구독을 기다리면 새 화면(홈) 위에 앞 웹 페이지가 남는다.
pub fn on_page_load<R: Runtime>(
    webview: &Webview<R>,
    payload: &tauri::webview::PageLoadPayload<'_>,
) {
    if webview.label() == "main"
        && payload.event() == PageLoadEvent::Started
        && let Some(browser) = webview.try_state::<Browser>()
    {
        main_document_started(webview.app_handle(), &browser);
    }
}

/// 메인 화면이 사라졌고 스스로 되살리지 않는다. 화면 없이 남은 탭 웹뷰를 닫는다.
pub fn main_document_gone<R: Runtime>(app: &AppHandle<R>) {
    if let Some(browser) = app.try_state::<Browser>() {
        main_document_started(app, &browser);
    }
}

fn main_document_started<R: Runtime>(app: &AppHandle<R>, browser: &Browser) {
    *browser.0.sink.lock().unwrap() = None;
    close_all(app, browser);
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn browser_open<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    generation: u64,
    id: String,
    window: Option<String>,
    url: String,
    bounds: Bounds,
    visible: bool,
    radius: f64,
    world_script: Option<String>,
    page_script: Option<String>,
) -> AppResult<()> {
    crate::quit::ensure_current_document(&app, generation)?;
    let label = label_of(&id)?;
    bounds.validate()?;
    let url = parse_web_url(&url)?;
    if app.get_webview(&label).is_some() {
        return Err(AppError::new(crate::error::CONFLICT, "이미 열린 탭이다"));
    }
    let host = windows::host_label(window.as_deref())?;
    let window = app
        .get_window(&host)
        .ok_or_else(|| AppError::new(NOT_FOUND, "그 창이 없다"))?;
    // 위임 메서드 덧붙이기는 탭 웹뷰를 만들기 전이어야 그 웹뷰가 알림을 받는다. 위임 클래스는 메인 웹뷰의 위임에서 얻는다.
    if let Some(main) = app.get_webview(&host) {
        let hook_browser = browser.inner().clone();
        let press_browser = browser.inner().clone();
        #[cfg(target_os = "macos")]
        let close_browser = browser.inner().clone();
        let (tx, rx) = oneshot::channel();
        main.with_webview(move |platform| {
            layer::install(platform.inner(), move |ptr| press_browser.pressed(ptr));
            native::hook_navigation(platform.inner(), move || {
                Box::new(move |ptr: usize, signal: native::NavSignal| {
                    hook_browser.nav_signal(ptr, signal)
                })
            });
            #[cfg(target_os = "macos")]
            popup::hook(platform.inner(), move || {
                Box::new(move |ptr| close_browser.closed(ptr))
            });
            let _ = tx.send(dialog::hook(platform.inner()));
        })
        .map_err(tauri_error)?;
        if !rx.await.unwrap_or(false) {
            return Err(AppError::new(
                UNAVAILABLE,
                "웹뷰 대화상자 위임을 설치하지 못했다",
            ));
        }
    }

    let scripts = Scripts {
        page: page_script,
        world: world_script,
    };
    let builder = WebviewBuilder::new(&label, WebviewUrl::External(blank()));
    let (webview, ready) = attach(
        &app, &browser, &window, &id, builder, bounds, false, scripts,
    )?;
    if radius > 0.0 {
        webview
            .with_webview(move |platform| native::round_bottom_corners(platform.inner(), radius))
            .map_err(tauri_error)?;
    }
    ready
        .await
        .map_err(|_| AppError::new(UNAVAILABLE, "웹뷰 스크립트를 설치하지 못했다"))?;
    if !visible {
        webview.hide().map_err(tauri_error)?;
    }
    webview.navigate(url).map_err(tauri_error)?;
    Ok(())
}

/// 탭 웹뷰에 넣는 스크립트.
#[derive(Clone)]
struct Scripts {
    page: Option<String>,
    world: Option<String>,
}

fn blank() -> tauri::Url {
    "about:blank".parse().expect("올바른 주소다")
}

/// 탭 웹뷰를 `window`에 붙이고 앱 화면 아래로 내린다. 돌려준 채널은 스크립트를 다 넣으면 울린다. `parked`면 화면이 처음 보일 때까지 창 밖
/// 자리에 둔다.
#[allow(clippy::too_many_arguments)]
fn attach<R: Runtime>(
    app: &AppHandle<R>,
    browser: &Browser,
    window: &Window<R>,
    id: &str,
    mut builder: WebviewBuilder<R>,
    bounds: Bounds,
    parked: bool,
    scripts: Scripts,
) -> AppResult<(Webview<R>, oneshot::Receiver<()>)> {
    let label = label_of(id)?;
    let load_browser = browser.clone();
    let title_browser = browser.clone();
    let initial_blank = AtomicBool::new(true);
    let popup_app = app.clone();
    let popup_opener = id.to_string();
    let popup_scripts = scripts.clone();

    let original_user_agent = browser.0.user_agent.lock().unwrap().clone();
    if let Some(user_agent) = &original_user_agent {
        builder = builder.user_agent(user_agent);
    }
    // 다른 앱을 쓰는 동안 에이전트가 탭을 열어도 우리 앱을 앞으로 꺼내지 않는다(wry는 기본으로 앱을 활성화한다).
    let builder = builder
        .focused(false)
        // 파일 끌기는 Tauri가 가로채지 않고 페이지가 받는다(앱 화면이 넘겨 준다, layer.rs).
        .disable_drag_drop_handler()
        .on_navigation(|target| matches!(judge(target), Navigation::Allow))
        .on_new_window(move |target, features| {
            if matches!(judge(&target), Navigation::Allow)
                && let Err(e) = open_popup(
                    &popup_app,
                    &popup_opener,
                    &target,
                    &features,
                    &popup_scripts,
                )
            {
                tracing::warn!("페이지가 연 새 창을 탭으로 만들지 못했다: {e:?}");
            }
            // 만든 웹뷰는 `popup`이 돌려준다. 만들지 않았으면 이대로 거절이다.
            NewWindowResponse::Deny
        })
        .on_page_load(move |webview, payload| {
            if initial_blank.load(Ordering::Relaxed) {
                if payload.url().as_str() == "about:blank" {
                    return;
                }
                initial_blank.store(false, Ordering::Relaxed);
            }
            let label = webview.label().to_string();
            let Some(id) = id_of(&label) else { return };
            let phase = match payload.event() {
                PageLoadEvent::Started => "started",
                PageLoadEvent::Finished => "finished",
            };
            load_browser.emit(
                json!({ "type": "load", "id": id, "phase": phase, "url": payload.url().as_str() }),
            );
            // 새 문서가 그려지는 때를 알린다. 그릴 것이 없는 문서도 다 불러오면 한 번 그린다.
            let paint_browser = load_browser.clone();
            let id = id.to_string();
            let _ = webview.with_webview(move |platform| {
                native::after_paint(platform.inner(), move || {
                    paint_browser.emit(json!({ "type": "painted", "id": id }));
                });
            });
        })
        .on_document_title_changed(move |webview, title| {
            if let Some(id) = id_of(webview.label()) {
                title_browser.emit(json!({ "type": "title", "id": id, "title": title }));
            }
        });

    // 새 웹뷰는 앱 화면 위에 붙고 아래로 내리는 것은 다음 차례다. 제자리에 붙이면 그 사이 빈 웹뷰가 탭 자리를 덮은 장이 나온다.
    let webview = window
        .add_child(
            builder,
            LogicalPosition::new(PARKED_X, bounds.y),
            LogicalSize::new(bounds.width, bounds.height),
        )
        .map_err(tauri_error)?;
    browser.0.layouts.lock().unwrap().insert(
        label.clone(),
        Layout {
            bounds,
            emulation: emulation::Emulation::new(None, None, false, "system")?,
            zoom: 1.0,
            parked,
            original_user_agent,
        },
    );
    // 앱 화면 아래로 옮긴다(layer.rs). 앱 화면이 그 자리 바탕에 구멍을 내고 위에 뜬 면을 그 위에 그린다.
    webview
        .with_webview(move |platform| {
            layer::sink(platform.inner());
            let x = if parked { PARKED_X } else { bounds.x };
            stage::place(platform.inner(), Bounds { x, ..bounds }, None, 1.0);
        })
        .map_err(tauri_error)?;
    // 트랙패드 핀치 확대(spec/02 6.3절). 기억하지 않는다. 이동 알림을 찾을 포인터도 여기서 적는다.
    let native_browser = browser.clone();
    let native_label = label.clone();
    let world_browser = browser.clone();
    let world_id = id.to_string();
    let dialog_app = app.clone();
    let dialog_tab = id.to_string();
    let (tx, rx) = oneshot::channel();
    webview
        .with_webview(move |platform| {
            world::remove_dialog_script(platform.inner());
            dialog::register(
                platform.inner(),
                dialog_tab,
                Box::new(move |name, payload| {
                    let _ = dialog_app.emit_to("main", name, payload);
                }),
            );
            native::allow_magnification(platform.inner());
            native_browser
                .0
                .natives
                .lock()
                .unwrap()
                .insert(platform.inner() as usize, native_label);
            world::install(
                platform.inner(),
                scripts.page,
                scripts.world,
                Box::new(move |msg| {
                    world_browser.emit(json!({ "type": "world", "id": world_id, "msg": msg }));
                }),
            );
            let _ = tx.send(());
        })
        .map_err(tauri_error)?;
    Ok((webview, rx))
}

/// `opener` 탭의 페이지가 새 창을 연다. 새 창 요청 안에서(메인 스레드) 웹뷰를 만들어 답하고, 화면에 그 탭을 열라고 알린다. 그 주소로
/// 가는 것은 WebKit이 한다.
#[cfg(target_os = "macos")]
fn open_popup<R: Runtime>(
    app: &AppHandle<R>,
    opener: &str,
    target: &tauri::Url,
    features: &NewWindowFeatures,
    scripts: &Scripts,
) -> AppResult<()> {
    let browser = app.state::<Browser>().inner().clone();
    let from = webview_of(app, opener)?;
    let bounds = browser
        .0
        .layouts
        .lock()
        .unwrap()
        .get(from.label())
        .map(|layout| layout.bounds)
        .ok_or_else(|| AppError::new(NOT_FOUND, "탭 자리가 없다"))?;
    let id = popup_id();
    let link = popup::from_link();
    let configuration = features.opener().target_configuration.clone();
    popup::own_scripts(Retained::as_ptr(&configuration) as *mut _);
    let builder = WebviewBuilder::new(label_of(&id)?, WebviewUrl::External(blank()))
        .with_webview_configuration(configuration);
    let (webview, _) = attach(
        app,
        &browser,
        &from.window(),
        &id,
        builder,
        bounds,
        true,
        scripts.clone(),
    )?;
    browser.emit(json!({ "type": "popup", "id": opener, "popup": id, "link": link }));
    // 빈 문서는 불러오기 알림이 없다. 페이지가 직접 써넣는 창도 보이게 그려진 때를 알린다.
    let paint = (target.as_str() == "about:blank").then(|| browser.clone());
    webview
        .with_webview(move |platform| {
            popup::answer(platform.inner());
            if let Some(browser) = paint {
                native::after_paint(platform.inner(), move || {
                    browser.emit(json!({ "type": "painted", "id": id }));
                });
            }
        })
        .map_err(tauri_error)
}

#[cfg(not(target_os = "macos"))]
fn open_popup<R: Runtime>(
    _app: &AppHandle<R>,
    _opener: &str,
    _target: &tauri::Url,
    _features: &NewWindowFeatures,
    _scripts: &Scripts,
) -> AppResult<()> {
    Err(AppError::new(UNAVAILABLE, "macOS에서만 된다"))
}

/// 페이지가 연 탭의 id. 탭은 앱을 다시 열어도 같은 id로 남으므로 켤 때마다 겹치지 않게 시각을 넣는다.
#[cfg(target_os = "macos")]
fn popup_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!("t-p{now:x}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

#[tauri::command]
async fn browser_call<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    world: String,
    body: String,
    args: Value,
) -> AppResult<Value> {
    let world = world::parse_world(&world)?;
    world::object_args(&args)?;
    let webview = webview_of(&app, &id)?;
    let (tx, rx) = oneshot::channel();
    webview
        .with_webview(move |platform| world::call(platform.inner(), world, body, args, tx))
        .map_err(tauri_error)?;
    rx.await
        .map_err(|_| AppError::new(UNAVAILABLE, "웹뷰가 스크립트 결과를 주지 못했다"))?
}

#[tauri::command]
fn browser_set_bounds<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    id: String,
    bounds: Bounds,
    seq: u64,
) -> AppResult<()> {
    bounds.validate()?;
    let webview = webview_of(&app, &id)?;
    if !browser.accept_layout(webview.label(), seq) {
        return Ok(());
    }
    browser.place(&webview, &id, |layout| layout.bounds = bounds)?;
    Ok(())
}

#[tauri::command]
async fn browser_set_emulation<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    id: String,
    width: Option<u32>,
    height: Option<u32>,
    mobile: bool,
    color_scheme: String,
) -> AppResult<()> {
    let emulation = emulation::Emulation::new(width, height, mobile, &color_scheme)?;
    let webview = webview_of(&app, &id)?;
    let mobile_user_agent = if mobile {
        Some(
            browser
                .0
                .mobile_user_agent
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| AppError::new(UNAVAILABLE, "iPhone User-Agent를 만들지 못했다"))?,
        )
    } else {
        None
    };
    let layout = browser.place(&webview, &id, |layout| layout.emulation = emulation)?;
    let user_agent = mobile_user_agent.or(layout.original_user_agent);
    let (tx, rx) = oneshot::channel();
    webview
        .with_webview(move |platform| {
            emulation::apply(platform.inner(), user_agent, emulation.scheme);
            let _ = tx.send(());
        })
        .map_err(tauri_error)?;
    rx.await
        .map_err(|_| AppError::new(UNAVAILABLE, "뷰포트 흉내를 적용하지 못했다"))
}

#[tauri::command]
fn browser_set_visible<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    id: String,
    visible: bool,
    live: bool,
    seq: u64,
) -> AppResult<()> {
    let webview = webview_of(&app, &id)?;
    if !browser.accept_layout(webview.label(), seq) {
        return Ok(());
    }
    let parked = !visible && live;
    browser.place(&webview, &id, |layout| layout.parked = parked)?;
    webview
        .with_webview(move |platform| native::draw_while_covered(platform.inner(), parked))
        .map_err(tauri_error)?;
    if visible || live {
        webview.show()
    } else {
        webview.hide()
    }
    .map_err(tauri_error)?;
    Ok(())
}

#[tauri::command]
fn browser_navigate<R: Runtime>(app: AppHandle<R>, id: String, url: String) -> AppResult<()> {
    let url = parse_web_url(&url)?;
    webview_of(&app, &id)?.navigate(url).map_err(tauri_error)
}

#[tauri::command]
fn browser_reload<R: Runtime>(app: AppHandle<R>, id: String) -> AppResult<()> {
    webview_of(&app, &id)?.reload().map_err(tauri_error)
}

/// 페이지 배율(spec/02 6.3절의 사이트별 배율). `scale`은 1이 100%이고 뷰어 배율 범위(0.25~2)만 받는다.
#[tauri::command]
fn browser_set_zoom<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    id: String,
    scale: f64,
) -> AppResult<()> {
    if !(0.25..=2.0).contains(&scale) {
        return Err(AppError::invalid("배율이 범위 밖이다"));
    }
    browser.place(&webview_of(&app, &id)?, &id, |layout| layout.zoom = scale)?;
    Ok(())
}

/// `dir` < 0이면 뒤로, 그 밖은 앞으로.
#[tauri::command]
fn browser_history<R: Runtime>(app: AppHandle<R>, id: String, dir: i32) -> AppResult<()> {
    webview_of(&app, &id)?
        .with_webview(move |platform| native::go(platform.inner(), dir))
        .map_err(tauri_error)
}

#[tauri::command]
async fn browser_state<R: Runtime>(app: AppHandle<R>, id: String) -> AppResult<PageState> {
    let webview = webview_of(&app, &id)?;
    let (tx, rx) = oneshot::channel();
    webview
        .with_webview(move |platform| {
            let _ = tx.send(native::read_state(platform.inner()));
        })
        .map_err(tauri_error)?;
    rx.await
        .map_err(|_| AppError::new(UNAVAILABLE, "웹뷰가 상태를 답하지 못했다"))
}

/// 페이지 사진과 페이지가 보는 폭(CSS px).
async fn snapshot_with_width<R: Runtime>(webview: Webview<R>) -> AppResult<(String, f64)> {
    let (image_tx, image_rx) = oneshot::channel();
    let (width_tx, width_rx) = oneshot::channel();
    webview
        .with_webview(move |platform| {
            let _ = width_tx.send(native::page_width(platform.inner()));
            native::snapshot(platform.inner(), image_tx);
        })
        .map_err(tauri_error)?;
    let width = width_rx
        .await
        .map_err(|_| AppError::new(UNAVAILABLE, "페이지 폭을 읽지 못했다"))?;
    let image = image_rx
        .await
        .map_err(|_| AppError::new(UNAVAILABLE, "웹뷰가 사진을 주지 못했다"))??;
    Ok((image, width))
}

#[tauri::command]
async fn browser_shot<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    region: Option<[f64; 4]>,
    scale: Option<f64>,
) -> AppResult<shot::Shot> {
    let (image, css_width) = snapshot_with_width(webview_of(&app, &id)?).await?;
    shot::process(&image, region, scale, css_width)
}

#[tauri::command]
async fn browser_gif<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    id: String,
    action: String,
    click: Option<[f64; 2]>,
) -> AppResult<Option<String>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let webview = webview_of(&app, &id)?;
    let label = webview.label().to_string();
    match action.as_str() {
        "start" | "stop" | "clear" => {
            let mut recordings = browser.0.recordings.lock().unwrap();
            let recording = recordings.entry(label).or_default();
            match action.as_str() {
                "start" => recording.start(),
                "stop" => recording.stop(),
                _ => recording.clear(),
            }
            Ok(None)
        }
        "export" => {
            let recording = browser
                .0
                .recordings
                .lock()
                .unwrap()
                .get(&label)
                .cloned()
                .unwrap_or_default();
            recording.export().map(Some)
        }
        "frame" => {
            let token = browser
                .0
                .recordings
                .lock()
                .unwrap()
                .get(&label)
                .and_then(recording::Recording::token);
            let Some(token) = token else { return Ok(None) };
            if click.is_some_and(|point| !point.iter().all(|v| v.is_finite())) {
                return Err(AppError::invalid("클릭 좌표가 올바르지 않다"));
            }
            let (image, css_width) = snapshot_with_width(webview).await?;
            let image = shot::process(&image, None, Some(0.5), css_width)?;
            let png = STANDARD
                .decode(image.base64)
                .map_err(|_| AppError::invalid("사진의 base64가 올바르지 않다"))?;
            if let Some(recording) = browser.0.recordings.lock().unwrap().get_mut(&label) {
                recording.push(
                    token,
                    recording::Frame {
                        png,
                        click,
                        click_scale: 0.5,
                    },
                );
            }
            Ok(None)
        }
        _ => Err(AppError::invalid("알 수 없는 GIF 동작이다")),
    }
}

#[tauri::command]
async fn browser_input<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    input: input::Input,
) -> AppResult<()> {
    let webview = webview_of(&app, &id)?;
    let (tx, rx) = oneshot::channel();
    webview
        .with_webview(move |platform| {
            let _ = tx.send(input::send(platform.inner(), input));
        })
        .map_err(tauri_error)?;
    rx.await
        .map_err(|_| AppError::new(UNAVAILABLE, "웹뷰가 입력을 받지 못했다"))?
}

#[tauri::command]
async fn browser_read_files<R: Runtime>(
    app: AppHandle<R>,
    paths: Vec<String>,
    device: Option<String>,
) -> AppResult<Vec<files::FileData>> {
    let Some(host) = device.filter(|d| !d.is_empty()) else {
        return files::read(paths).await;
    };
    let remotes = app
        .state::<std::sync::Arc<crate::remote::Remotes>>()
        .inner()
        .clone();
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        let bytes = remotes.read(&host, &path).await?;
        out.push(files::data(&path, bytes));
    }
    Ok(out)
}

#[tauri::command]
fn browser_close<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    id: String,
) -> AppResult<()> {
    let label = label_of(&id)?;
    browser.0.layout_seq.lock().unwrap().remove(&label);
    browser.0.layouts.lock().unwrap().remove(&label);
    browser.0.recordings.lock().unwrap().remove(&label);
    browser.0.natives.lock().unwrap().retain(|_, l| *l != label);
    match app.get_webview(&label) {
        Some(webview) => {
            webview
                .with_webview(move |platform| {
                    dialog::close(platform.inner());
                    world::remove(platform.inner());
                    stage::remove(platform.inner());
                })
                .map_err(tauri_error)?;
            webview.close().map_err(tauri_error)
        }
        None => Ok(()),
    }
}

#[tauri::command]
async fn browser_dialog_answer<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    accept: bool,
    text: Option<String>,
) -> AppResult<()> {
    let (tx, rx) = oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(dialog::answer(&id, accept, text));
    })
    .map_err(tauri_error)?;
    if rx
        .await
        .map_err(|_| AppError::new(UNAVAILABLE, "대화상자 답변을 처리하지 못했다"))?
    {
        Ok(())
    } else {
        Err(AppError::new(NOT_FOUND, "그 대화상자가 없다"))
    }
}

/// 탭 웹뷰를 다른 창으로 옮긴다(탭을 새 창으로 떼거나 되돌릴 때). 페이지는 다시 불러오지 않는다. 자리와 보임은 이어서 화면이 알린다.
#[tauri::command]
fn browser_move<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    window: Option<String>,
    radius: f64,
) -> AppResult<()> {
    let target = app
        .get_window(&windows::host_label(window.as_deref())?)
        .ok_or_else(|| AppError::new(NOT_FOUND, "그 창이 없다"))?;
    move_to(&webview_of(&app, &id)?, &target, radius)
}

fn move_to<R: Runtime>(webview: &Webview<R>, target: &Window<R>, radius: f64) -> AppResult<()> {
    if webview.window().label() != target.label() {
        // 옮긴 웹뷰도 앱 화면 위에 붙으므로 창 밖 자리로 옮긴다(`browser_open`).
        webview
            .with_webview(|platform| stage::lift(platform.inner(), PARKED_X))
            .map_err(tauri_error)?;
        webview.reparent(target).map_err(tauri_error)?;
        webview
            .with_webview(|platform| layer::sink(platform.inner()))
            .map_err(tauri_error)?;
    }
    webview
        .with_webview(move |platform| native::round_bottom_corners(platform.inner(), radius))
        .map_err(tauri_error)
}

/// 닫을 창에 남은 탭 웹뷰를 메인 창으로 옮긴다.
pub fn evacuate<R: Runtime>(app: &AppHandle<R>, from: &Window<R>) {
    let Some(main) = app.get_window("main") else {
        return;
    };
    for webview in from.webviews() {
        if id_of(webview.label()).is_some()
            && let Err(e) = move_to(&webview, &main, 0.0)
        {
            tracing::warn!("탭 웹뷰를 메인 창으로 옮기지 못했다: {e:?}");
        }
    }
}

/// 앱 화면을 그리는 창이 생겼다. 메인 스레드에서 부른다.
#[cfg(target_os = "macos")]
pub fn add_host<R: Runtime>(app: &AppHandle<R>, view: *mut std::ffi::c_void) {
    let browser = app.state::<Browser>().inner().clone();
    layer::install(view, move |ptr| browser.pressed(ptr));
}

/// 앱 화면을 그리는 창을 닫는다. 메인 스레드에서 부른다.
#[cfg(target_os = "macos")]
pub fn remove_host(view: *mut std::ffi::c_void) {
    layer::remove_host(view);
}

/// 탭 웹뷰의 웹 프로세스가 죽었다(`recover`가 부른다. 메인 웹뷰의 것은 `recover`가 맡는다).
pub fn on_web_content_process_terminate<R: Runtime>(webview: &Webview<R>) {
    let Some(id) = id_of(webview.label()) else {
        return;
    };
    if let Some(browser) = webview.try_state::<Browser>() {
        browser.emit(json!({ "type": "dead", "id": id }));
    }
}

/// 문서 안 링크를 시스템 브라우저로 연다(VS Code가 마크다운 링크를 여는 방식). 웹 주소와 메일 주소만 연다. 메인 웹뷰가 이동하지 않게
/// 화면이 링크 이동을 막고 이 명령을 부른다.
#[tauri::command]
async fn browser_open_external(url: String) -> AppResult<()> {
    let url = policy::parse_external_url(&url)?;
    let status = tokio::process::Command::new("/usr/bin/open")
        .arg(url.as_str())
        .stdin(std::process::Stdio::null())
        .status()
        .await
        .map_err(|e| AppError::external(UNAVAILABLE, e.to_string()))?;
    if status.success() {
        Ok(())
    } else {
        Err(AppError::new(UNAVAILABLE, "주소를 열지 못했다").with_text("browser.bad-address", []))
    }
}

/// 위에 뜬 면의 사각형(이 안의 클릭·끌기는 앱 화면이 받는다), 탭 웹뷰를 보여 주는 자리(구멍, 이 밖의 클릭·끌기도 앱 화면이
/// 받는다)와 흐림 판 자리를 알린다. 모두 그 창의 CSS px(layer.rs).
#[tauri::command]
fn browser_layer_set<R: Runtime>(
    app: AppHandle<R>,
    window: Option<String>,
    hits: Vec<[f64; 4]>,
    holes: Vec<[f64; 4]>,
    glass: Vec<layer::Glass>,
) -> AppResult<()> {
    let main = app
        .get_webview(&windows::host_label(window.as_deref())?)
        .ok_or_else(|| AppError::new(NOT_FOUND, "그 창이 없다"))?;
    main.with_webview(move |platform| layer::set_overlays(platform.inner(), hits, holes, &glass))
        .map_err(tauri_error)
}

/// 그 창의 앱 화면을 키보드 초점으로 삼는다. 앱 화면의 입력 칸에 초점이 갔는데 키가 탭 웹뷰로 가고 있을 때 화면이 부른다.
#[tauri::command]
fn browser_layer_focus<R: Runtime>(app: AppHandle<R>, window: Option<String>) -> AppResult<()> {
    let main = app
        .get_webview(&windows::host_label(window.as_deref())?)
        .ok_or_else(|| AppError::new(NOT_FOUND, "그 창이 없다"))?;
    main.with_webview(|platform| layer::focus_main(platform.inner()))
        .map_err(tauri_error)
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        browser_subscribe,
        browser_open,
        browser_call,
        browser_input,
        browser_read_files,
        browser_set_emulation,
        browser_gif,
        browser_set_bounds,
        browser_set_visible,
        browser_navigate,
        browser_reload,
        browser_set_zoom,
        browser_history,
        browser_shot,
        browser_state,
        browser_close,
        browser_dialog_answer,
        browser_open_external,
        browser_move,
        browser_layer_set,
        browser_layer_focus
    ]
}

/// 앱을 만들 때 한 번 부른다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Browser::default());
    Ok(())
}

/// 탭 웹뷰의 User-Agent를 정한다(spec/03 14절). 앱의 `setup`(메인 창 뒤)에서 한 번 부른다. 엔진의 기본 문자열은 메인 웹뷰에서
/// 읽고(메인은 User-Agent를 바꾸지 않는다) Safari 버전은 시스템 Safari 번들에서 읽어, 버전을 코드에 두지 않고 OS 업데이트를 따라간다.
#[cfg(target_os = "macos")]
pub fn learn_user_agent<R: Runtime>(app: &AppHandle<R>) {
    let Some(webview) = app.get_webview("main") else {
        return;
    };
    let browser = app.state::<Browser>().inner().clone();
    let _ = webview.with_webview(move |platform| {
        native::default_user_agent(platform.inner(), move |default| {
            let Some(version) = native::safari_version() else {
                tracing::warn!("Safari 버전을 읽지 못해 탭 웹뷰는 엔진 기본 User-Agent를 쓴다");
                return;
            };
            *browser.0.mobile_user_agent.lock().unwrap() =
                emulation::iphone_user_agent(&default, &version);
            *browser.0.user_agent.lock().unwrap() = with_safari_tail(&default, &version);
        });
    });
}

/// 앱이 끝날 때 한 번 부른다.
pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use tauri::test::{INVOKE_KEY, MockRuntime, mock_builder, mock_context, noop_assets};
    use tauri::webview::InvokeRequest;
    use tauri::{
        WebviewWindow, WebviewWindowBuilder,
        ipc::{CallbackFn, InvokeBody},
    };

    const COMMANDS: [&str; 21] = [
        "browser_subscribe",
        "browser_open",
        "browser_call",
        "browser_input",
        "browser_read_files",
        "browser_set_emulation",
        "browser_gif",
        "browser_set_bounds",
        "browser_set_visible",
        "browser_navigate",
        "browser_reload",
        "browser_set_zoom",
        "browser_history",
        "browser_shot",
        "browser_state",
        "browser_close",
        "browser_dialog_answer",
        "browser_open_external",
        "browser_move",
        "browser_layer_set",
        "browser_layer_focus",
    ];

    fn invoke(
        webview: &WebviewWindow<MockRuntime>,
        cmd: &str,
        body: Value,
    ) -> Result<Value, Value> {
        tauri::test::get_ipc_response(
            webview,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|response| response.deserialize::<Value>().unwrap())
    }

    // 잡는 결함: 빠르게 탭을 바꿀 때 앞 요청이 뒤늦게 도착해 이미 숨긴 웹뷰를 다시 보이게 한다(번호가 작은 늦은 요청은 버린다).
    // 다른 탭의 번호는 서로 영향이 없고, 닫은 탭의 번호는 남지 않는다.
    #[test]
    fn a_late_layout_request_is_dropped_per_tab() {
        let browser = Browser::default();
        assert!(browser.accept_layout("browser-a", 5));
        assert!(!browser.accept_layout("browser-a", 4));
        assert!(
            browser.accept_layout("browser-a", 5),
            "같은 번호는 한 번의 흐름이다"
        );
        assert!(browser.accept_layout("browser-a", 6));
        assert!(browser.accept_layout("browser-b", 1));
        browser.0.layout_seq.lock().unwrap().remove("browser-a");
        assert!(browser.accept_layout("browser-a", 1));
    }

    // 잡는 결함: 탭 자리가 바뀌면 기존 뷰포트 흉내가 풀려 화면이 자리 전체로 커진다.
    #[test]
    fn resized_bounds_keep_the_emulated_viewport() {
        let app = mock_builder()
            .manage(Browser::default())
            .build(mock_context(noop_assets()))
            .unwrap();
        let _tab = WebviewWindowBuilder::new(&app, "browser-t1", Default::default())
            .build()
            .unwrap();
        let browser = app.state::<Browser>();
        browser.0.layouts.lock().unwrap().insert(
            "browser-t1".into(),
            Layout {
                bounds: Bounds {
                    x: 0.0,
                    y: 0.0,
                    width: 800.0,
                    height: 600.0,
                },
                emulation: emulation::Emulation::new(Some(300), Some(400), false, "system")
                    .unwrap(),
                zoom: 1.0,
                parked: false,
                original_user_agent: None,
            },
        );
        browser_set_bounds(
            app.handle().clone(),
            browser,
            "t1".into(),
            Bounds {
                x: 20.0,
                y: 30.0,
                width: 1000.0,
                height: 700.0,
            },
            1,
        )
        .unwrap();
        let browser = app.state::<Browser>();
        let layout = browser.0.layouts.lock().unwrap()["browser-t1"].clone();
        assert_eq!(
            layout.emulation.place(layout.bounds, layout.zoom).0,
            Bounds {
                x: 370.0,
                y: 180.0,
                width: 300.0,
                height: 400.0
            }
        );
    }

    // 잡는 결함: 메인 웹뷰를 다시 불러온 뒤에도 앞 문서의 웹 페이지 웹뷰가 새 화면 위에 남는다(다음 구독이 올 때까지).
    #[test]
    fn a_new_main_document_closes_the_tab_webviews_of_the_old_one() {
        let app = mock_builder()
            .manage(Browser::default())
            .build(mock_context(noop_assets()))
            .unwrap();
        let _main = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let _tab = WebviewWindowBuilder::new(&app, "browser-t1", Default::default())
            .build()
            .unwrap();
        let browser = app.state::<Browser>();

        main_document_started(app.handle(), &browser);

        assert!(app.get_webview("browser-t1").is_none());
        assert!(app.get_webview("main").is_some());
    }

    // 잡는 결함: 허락 목록(`allows`)이 열려 원격 출처 페이지가 앱 명령(탭 웹뷰를 만들고 닫기 포함)을 부른다.
    #[test]
    fn browser_webviews_are_allowed_no_commands_at_all() {
        for label in ["browser-1", "browser-t-ab12", "main"] {
            for command in COMMANDS {
                assert!(!allows(label, command), "{label} {command}");
            }
        }
        // 다른 모듈의 명령도 허락하지 않는다.
        assert!(!allows("browser-1", "fs_read"));
        assert!(!allows("browser-1", "app_store_read"));
    }

    // 잡는 결함: 원격 출처를 띄운 `browser-*` 웹뷰가 디스패처를 지나 `browser_*` 명령(다른 탭 닫기·사진 찍기)에 닿는다.
    // 메인 웹뷰는 같은 명령에 닿아 명령 자신의 오류(없는 탭)를 받는다.
    #[test]
    fn remote_webviews_cannot_reach_browser_commands_but_main_can() {
        let app = mock_builder()
            .manage(Browser::default())
            .invoke_handler(crate::dispatcher())
            .build(mock_context(noop_assets()))
            .unwrap();
        let main = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let remote = WebviewWindowBuilder::new(&app, "browser-t1", Default::default())
            .build()
            .unwrap();

        let calls = [
            ("browser_close", json!({ "id": "t1" })),
            (
                "browser_set_emulation",
                json!({ "id": "t1", "width": null, "height": null, "mobile": false, "colorScheme": "system" }),
            ),
            (
                "browser_gif",
                json!({ "id": "t1", "action": "start", "click": null }),
            ),
            (
                "browser_input",
                json!({ "id": "t1", "input": { "kind": "key", "chord": "Enter" } }),
            ),
            ("browser_read_files", json!({ "paths": [] })),
            (
                "browser_shot",
                json!({ "id": "t1", "region": null, "scale": null }),
            ),
            (
                "browser_set_visible",
                json!({ "id": "t1", "visible": false, "seq": 1 }),
            ),
            (
                "browser_navigate",
                json!({ "id": "t1", "url": "https://example.com" }),
            ),
        ];
        for (command, args) in calls {
            let refused = invoke(&remote, command, args.clone()).unwrap_err();
            assert!(
                refused.to_string().contains("not found")
                    || refused.to_string().contains("not allowed"),
                "{command}: {refused}"
            );
        }
        // 메인: 같은 명령이 명령 자신의 답(없는 웹뷰가 아닌 `browser-t1`이 이미 있다)으로 닿는다.
        assert_eq!(
            invoke(
                &main,
                "browser_shot",
                json!({ "id": "nope", "region": null, "scale": null })
            )
            .unwrap_err()["kind"],
            json!("not-found")
        );
        assert!(
            invoke(
                &main,
                "browser_shot",
                json!({ "id": "../main", "region": null, "scale": null })
            )
            .is_err()
        );
    }
}
