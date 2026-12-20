//! `browser_*` 명령: 브라우저 탭의 일반 웹 페이지를 띄우는 자식 웹뷰(라벨 `browser-<탭 id>`, 계획 4.4·4.5절).
//!
//! - 메인 창에 `Window::add_child`로 붙이고, 위치·크기는 프런트가 탭 자리의 DOM 사각형을 따라가며 알려 준다. 탭이 가려지면 숨긴다.
//! - 쿠키·localStorage는 앱의 기본 저장소에 남아 앱을 다시 띄워도 로그인이 유지된다(research 13 2절).
//! - 이 웹뷰는 앱 명령도 플러그인 명령도 쓰지 못한다: `allows`는 늘 `false`이고 원격 출처에 권한 파일이 없다(4.5절). 짚은 요소는
//!   명령이 아니라 탐색 가로채기로 받는다 — 짚기 스크립트가 `abpick://p?d=<JSON>`으로 이동을 시도하면 `on_navigation`이 이동을
//!   취소하면서 JSON을 메인으로 넘긴다. 그 탭이 짚기 모드일 때만 받는다.
//! - 웹 페이지(`http`·`https`)와 빈 문서만 이동한다. `file:`·앱 스킴 등으로 넘어가는 이동은 취소한다. `target=_blank` 링크는 새 창을
//!   만들지 않고 같은 웹뷰에서 연다.
//! - 웹 프로세스가 죽으면 `dead`를 알리고(앱 빌더의 훅, `lib.rs`가 `on_web_content_process_terminate`로 건다), 프런트가 다시 불러오기를
//!   안내한다.
//! - 메인 문서가 새로 뜨면(`browser_subscribe`) 앞 문서가 만든 웹뷰는 모두 닫는다.
//!
//! - 메인 프레임 이동의 시작과 실패는 wry가 알리지 않아 `native::hook_navigation`으로 받는다(spec/02 6.3절 진행 막대·'페이지를 열 수
//!   없음' 화면). 위임 알림은 WKWebView 포인터로 오므로 탭 웹뷰를 만들 때 포인터 → 라벨을 적어 둔다.
//!
//! 프런트로 가는 채널 메시지: `{ type: 'load', id, phase: 'started' | 'finished', url }`, `{ type: 'title', id, title }`,
//! `{ type: 'pick', id, msg }`, `{ type: 'dead', id }`, `{ type: 'navStart', id }`, `{ type: 'failed', id, domain, code, message, url }`.

mod native;
mod gif;
mod policy;
mod sign;
mod world;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, Runtime, State, Webview, WebviewBuilder,
    WebviewUrl,
    ipc::{Channel, Invoke},
};
use tokio::sync::oneshot;

use crate::error::{AppError, AppResult, NOT_FOUND, UNAVAILABLE};
use native::PageState;
use policy::{
    Bounds, MAX_PICK_BYTES, MAX_SCRIPT_BYTES, Navigation, PickRequest, id_of, is_load_failure,
    is_picked_element, is_rect, judge, label_of, parse_web_url, with_safari_tail,
};

/// 브라우저 탭 웹뷰(라벨 `browser-*`)가 부를 수 있는 앱 명령. 메인 웹뷰가 아닌 웹뷰는 이 함수가 허락한 명령만 쓴다.
/// 원격 출처에는 앱 명령 권한을 주지 않는다(계획 4.5절). 이 함수는 계속 아무것도 허락하지 않는다.
pub fn allows(_label: &str, _command: &str) -> bool {
    false
}

#[derive(Default)]
struct Inner {
    sink: Mutex<Option<Channel<Value>>>,
    /// 짚기 모드인 탭 웹뷰의 라벨 → 그 모드를 켠 때 만든 일회용 열쇠. 짚기 스크립트가 메시지마다 싣고 오며, 모드를 켤 때 앱이
    /// `eval`로만 알려 주므로 페이지(그 안 프레임 포함)는 모른다. 짚은 요소를 하나 받으면 지운다.
    armed: Mutex<HashMap<String, String>>,
    /// 지금 보이는 탭 웹뷰의 라벨. 숨은 탭은 짚은 요소를 받지 않는다.
    visible: Mutex<HashSet<String>>,
    /// 탭 웹뷰마다 마지막으로 받아들인 자리·보임 요청의 번호. 번호가 더 작은 늦은 요청은 버린다(빠른 탭 전환에서 앞 요청이 뒤늦게
    /// 숨긴 웹뷰를 다시 보이는 일을 막는다).
    layout_seq: Mutex<HashMap<String, u64>>,
    /// 탭 웹뷰에 쓸 User-Agent(엔진 기본 + Safari 꼬리, `learn_user_agent`). 아직 모르거나 붙일 것이 없으면 엔진 기본값을 쓴다.
    user_agent: Mutex<Option<String>>,
    /// 탭 웹뷰의 WKWebView 포인터 값 → 라벨. 이동 시작·실패 알림이 어느 탭의 것인지 찾는다.
    natives: Mutex<HashMap<usize, String>>,
}

/// 짚기 메시지 하나에 대한 판정.
#[derive(Debug, PartialEq)]
enum Verdict {
    Drop,
    /// 메인으로 넘긴다.
    Forward,
    /// 요소를 하나 받았다. 메인으로 넘기고 짚기 모드를 끈다(과녁 한 번에 하나).
    Disarm,
    /// 상한(64KiB)을 넘는 선택이다. 메인에 알린다.
    TooLarge,
}

#[derive(Clone, Default)]
pub struct Browser(Arc<Inner>);

/// 모드를 켤 때마다 새로 만드는 열쇠. 128비트이고, 값은 OS 난수로 시드된 `RandomState`가 시각을 섞어 만든다.
fn new_nonce() -> String {
    use std::hash::{BuildHasher, Hasher};
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    (0..2)
        .map(|i| {
            let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
            hasher.write_u128(now ^ (i as u128));
            format!("{:016x}", hasher.finish())
        })
        .collect()
}

impl Browser {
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

    /// 짚기 모드를 켠다. 새 열쇠를 돌려준다(앞 열쇠는 못 쓰게 된다).
    fn arm(&self, label: &str) -> String {
        let nonce = new_nonce();
        self.0
            .armed
            .lock()
            .unwrap()
            .insert(label.to_string(), nonce.clone());
        nonce
    }

    fn disarm(&self, label: &str) {
        self.0.armed.lock().unwrap().remove(label);
    }

    fn nonce_of(&self, label: &str) -> Option<String> {
        self.0.armed.lock().unwrap().get(label).cloned()
    }

    fn set_visible(&self, label: &str, visible: bool) {
        let mut set = self.0.visible.lock().unwrap();
        if visible {
            set.insert(label.to_string());
        } else {
            set.remove(label);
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

    fn is_visible(&self, label: &str) -> bool {
        self.0.visible.lock().unwrap().contains(label)
    }

    /// 짚기 스크립트가 탐색 가로채기로 보낸 메시지를 판정한다. 원격 페이지가 위조할 수 있는 길이라(가로채기 요청이 어느 프레임에서 왔는지
    /// 알 수 없다) 차례로 요구한다: 그 탭이 짚기 모드이고, 보이고, 서명이 모드를 켤 때 알려 준 열쇠로 만든 것이어야 한다. 그 뒤에야 크기·모양을
    /// 본다 — 위조에는 알림도 내지 않고, 화면이 거절할 모양이면 모드를 소모하지 않는다(백엔드와 화면의 모드가 갈리지 않게).
    /// 요소(`pick`)는 모드를 한 번 켠 동안 하나만 받는다.
    fn accept(&self, label: &str, req: &PickRequest) -> (Verdict, Option<Value>) {
        let Some(nonce) = self.nonce_of(label) else {
            return (Verdict::Drop, None);
        };
        if !self.is_visible(label) || !sign::verify(&nonce, req.data.as_bytes(), &req.mac) {
            return (Verdict::Drop, None);
        }
        if req.data.len() > MAX_PICK_BYTES {
            return (Verdict::TooLarge, None);
        }
        let Ok(Value::Object(msg)) = serde_json::from_str::<Value>(&req.data) else {
            return (Verdict::Drop, None);
        };
        let shaped = |key: &str, ok: fn(&Value) -> bool| msg.get(key).is_some_and(ok);
        let verdict = match msg.get("ab").and_then(Value::as_str) {
            Some("pick") if shaped("el", is_picked_element) && shaped("rect", is_rect) => {
                self.disarm(label);
                Verdict::Disarm
            }
            Some("rect") if shaped("rect", is_rect) => Verdict::Forward,
            Some("escape") => Verdict::Forward,
            // 스크립트가 서명할 메시지가 상한을 넘어 대신 보낸 작은 알림이다.
            Some("tooLarge") => Verdict::TooLarge,
            _ => Verdict::Drop,
        };
        (verdict, Some(Value::Object(msg)))
    }

    /// 짚은 요소를 메인으로 넘긴다.
    fn pick(&self, label: &str, req: &PickRequest) -> Verdict {
        let (verdict, msg) = self.accept(label, req);
        let Some(id) = id_of(label) else {
            return verdict;
        };
        match (&verdict, msg) {
            (Verdict::Forward | Verdict::Disarm, Some(msg)) => {
                self.emit(json!({ "type": "pick", "id": id, "msg": msg }));
            }
            (Verdict::TooLarge, _) => self.emit(json!({ "type": "pickTooLarge", "id": id })),
            _ => {}
        }
        verdict
    }
}

/// 짚기 모드를 켜는 스크립트. 열쇠는 이 글 안에만 있어 페이지가 읽을 수 없다.
fn mode_agent_script(nonce: &str) -> String {
    format!("window.__abHost&&window.__abHost({{ab:'mode',mode:'agent',nonce:'{nonce}'}})")
}

const MODE_READ: &str = "window.__abHost&&window.__abHost({ab:'mode',mode:'read'})";

fn webview_of<R: Runtime>(app: &AppHandle<R>, id: &str) -> AppResult<Webview<R>> {
    let label = label_of(id)?;
    app.get_webview(&label)
        .ok_or_else(|| AppError::new(NOT_FOUND, "그 탭의 웹뷰가 없다"))
}

/// 앱 웹뷰 에러를 `AppError`로.
fn tauri_error(e: tauri::Error) -> AppError {
    AppError::new(UNAVAILABLE, e.to_string())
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
    browser.0.armed.lock().unwrap().clear();
    browser.0.visible.lock().unwrap().clear();
    browser.0.layout_seq.lock().unwrap().clear();
    browser.0.natives.lock().unwrap().clear();
    for (label, webview) in app.webviews() {
        if id_of(&label).is_some() {
            let _ = webview.with_webview(move |platform| world::remove(platform.inner()));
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
    url: String,
    bounds: Bounds,
    visible: bool,
    radius: f64,
    pick_script: String,
    world_script: Option<String>,
    page_script: Option<String>,
) -> AppResult<()> {
    crate::quit::ensure_current_document(&app, generation)?;
    let label = label_of(&id)?;
    bounds.validate()?;
    let url = parse_web_url(&url)?;
    if pick_script.len() > MAX_SCRIPT_BYTES {
        return Err(AppError::invalid("짚기 스크립트가 너무 크다"));
    }
    if app.get_webview(&label).is_some() {
        return Err(AppError::new(crate::error::CONFLICT, "이미 열린 탭이다"));
    }
    let window = app
        .get_window("main")
        .ok_or_else(|| AppError::new(NOT_FOUND, "메인 창이 없다"))?;
    // 위임 메서드 덧붙이기는 탭 웹뷰를 만들기 전이어야 그 웹뷰가 알림을 받는다. 위임 클래스는 메인 웹뷰의 위임에서 얻는다.
    if let Some(main) = app.get_webview("main") {
        let hook_browser = browser.inner().clone();
        let (tx, rx) = oneshot::channel();
        main.with_webview(move |platform| {
            native::hook_navigation(platform.inner(), move || {
                Box::new(move |ptr: usize, signal: native::NavSignal| {
                    hook_browser.nav_signal(ptr, signal)
                })
            });
            let _ = tx.send(());
        })
        .map_err(tauri_error)?;
        let _ = rx.await;
    }

    let nav_browser = browser.inner().clone();
    let nav_label = label.clone();
    let nav_app = app.clone();
    let load_browser = browser.inner().clone();
    let title_browser = browser.inner().clone();
    let window_app = app.clone();
    let window_label = label.clone();
    let initial_blank = AtomicBool::new(url.as_str() != "about:blank");

    let mut builder =
        WebviewBuilder::new(&label, WebviewUrl::External("about:blank".parse().unwrap()));
    if let Some(user_agent) = browser.0.user_agent.lock().unwrap().clone() {
        builder = builder.user_agent(&user_agent);
    }
    let builder = builder
        .initialization_script(pick_script)
        .on_navigation(move |target| match judge(target) {
            Navigation::Allow => true,
            Navigation::Pick(req) => {
                // 요소를 하나 받으면 페이지의 짚기 스크립트도 읽기 모드로 돌린다.
                if nav_browser.pick(&nav_label, &req) == Verdict::Disarm
                    && let Some(webview) = nav_app.get_webview(&nav_label)
                {
                    let _ = webview.eval(MODE_READ);
                }
                false
            }
            Navigation::Focus => {
                // 보이는 탭만 초점을 가져온다(가려진 탭의 페이지가 앱 초점을 뺏지 못한다).
                if nav_browser.is_visible(&nav_label)
                    && let Some(id) = id_of(&nav_label)
                {
                    nav_browser.emit(json!({ "type": "focus", "id": id }));
                }
                false
            }
            Navigation::Deny => false,
        })
        .on_new_window(move |target, _features| {
            // 새 창을 만들지 않고 이 웹뷰에서 연다(주소 칸이 그 페이지를 가리키게).
            if matches!(judge(&target), Navigation::Allow)
                && let Some(webview) = window_app.get_webview(&window_label)
            {
                let _ = webview.navigate(target);
            }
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
            // 다시 불러온 문서의 짚기 스크립트는 읽기 모드로 시작한다. 짚기 모드면 다시 켠다.
            if matches!(payload.event(), PageLoadEvent::Finished)
                && let Some(nonce) = load_browser.nonce_of(&label)
            {
                let _ = webview.eval(mode_agent_script(&nonce));
            }
        })
        .on_document_title_changed(move |webview, title| {
            if let Some(id) = id_of(webview.label()) {
                title_browser.emit(json!({ "type": "title", "id": id, "title": title }));
            }
        });

    let webview = window
        .add_child(
            builder,
            LogicalPosition::new(bounds.x, bounds.y),
            LogicalSize::new(bounds.width, bounds.height),
        )
        .map_err(tauri_error)?;
    if radius > 0.0 {
        webview
            .with_webview(move |platform| native::round_bottom_corners(platform.inner(), radius))
            .map_err(tauri_error)?;
    }
    // 트랙패드 핀치 확대(spec/02 6.3절). 기억하지 않는다. 이동 알림을 찾을 포인터도 여기서 적는다.
    let native_browser = browser.inner().clone();
    let native_label = label.clone();
    let world_browser = browser.inner().clone();
    let world_id = id.clone();
    let (tx, rx) = oneshot::channel();
    webview
        .with_webview(move |platform| {
            native::allow_magnification(platform.inner());
            native_browser
                .0
                .natives
                .lock()
                .unwrap()
                .insert(platform.inner() as usize, native_label);
            world::install(
                platform.inner(),
                page_script,
                world_script,
                Box::new(move |msg| {
                    world_browser.emit(json!({ "type": "world", "id": world_id, "msg": msg }));
                }),
            );
            let _ = tx.send(());
        })
        .map_err(tauri_error)?;
    rx.await
        .map_err(|_| AppError::new(UNAVAILABLE, "웹뷰 스크립트를 설치하지 못했다"))?;
    if !visible {
        webview.hide().map_err(tauri_error)?;
    }
    browser.set_visible(&label, visible);
    webview.navigate(url).map_err(tauri_error)?;
    Ok(())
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
    webview
        .set_position(LogicalPosition::new(bounds.x, bounds.y))
        .map_err(tauri_error)?;
    webview
        .set_size(LogicalSize::new(bounds.width, bounds.height))
        .map_err(tauri_error)
}

#[tauri::command]
fn browser_set_visible<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    id: String,
    visible: bool,
    seq: u64,
) -> AppResult<()> {
    let webview = webview_of(&app, &id)?;
    if !browser.accept_layout(webview.label(), seq) {
        return Ok(());
    }
    // 숨기는 쪽을 먼저 적는다: 숨긴 뒤 도착하는 메시지는 받지 않는다.
    if !visible {
        browser.set_visible(webview.label(), false);
    }
    if visible {
        webview.show()
    } else {
        webview.hide()
    }
    .map_err(tauri_error)?;
    if visible {
        browser.set_visible(webview.label(), true);
    }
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
fn browser_set_zoom<R: Runtime>(app: AppHandle<R>, id: String, scale: f64) -> AppResult<()> {
    if !(0.25..=2.0).contains(&scale) {
        return Err(AppError::invalid("배율이 범위 밖이다"));
    }
    webview_of(&app, &id)?.set_zoom(scale).map_err(tauri_error)
}

/// `dir` < 0이면 뒤로, 그 밖은 앞으로.
#[tauri::command]
fn browser_history<R: Runtime>(app: AppHandle<R>, id: String, dir: i32) -> AppResult<()> {
    webview_of(&app, &id)?
        .with_webview(move |platform| native::go(platform.inner(), dir))
        .map_err(tauri_error)
}

/// 짚기 모드를 켜고 끈다. 켜면 새 열쇠를 만들어 페이지의 짚기 스크립트에만 알린다. 켠 동안 보이는 탭에서만 `abpick:` 탐색을 받고,
/// 요소를 하나 받으면 모드가 꺼진다.
#[tauri::command]
fn browser_set_pick<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    id: String,
    on: bool,
) -> AppResult<()> {
    let webview = webview_of(&app, &id)?;
    let script = if on {
        mode_agent_script(&browser.arm(webview.label()))
    } else {
        browser.disarm(webview.label());
        MODE_READ.to_string()
    };
    webview.eval(script).map_err(tauri_error)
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

/// 지금 보이는 모습의 PNG(base64). 오버레이가 웹뷰를 가릴 때 사진을 대신 깐다(계획 4.4절).
#[tauri::command]
async fn browser_snapshot<R: Runtime>(app: AppHandle<R>, id: String) -> AppResult<String> {
    let webview = webview_of(&app, &id)?;
    let (tx, rx) = oneshot::channel();
    webview
        .with_webview(move |platform| native::snapshot(platform.inner(), tx))
        .map_err(tauri_error)?;
    rx.await
        .map_err(|_| AppError::new(UNAVAILABLE, "웹뷰가 사진을 주지 못했다"))?
}

#[tauri::command]
fn browser_close<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    id: String,
) -> AppResult<()> {
    let label = label_of(&id)?;
    browser.disarm(&label);
    browser.set_visible(&label, false);
    browser.0.layout_seq.lock().unwrap().remove(&label);
    browser.0.natives.lock().unwrap().retain(|_, l| *l != label);
    match app.get_webview(&label) {
        Some(webview) => {
            webview
                .with_webview(move |platform| world::remove(platform.inner()))
                .map_err(tauri_error)?;
            webview.close().map_err(tauri_error)
        }
        None => Ok(()),
    }
}

/// 앱 빌더의 `on_web_content_process_terminate` 훅(`lib.rs`가 건다): 탭 웹뷰의 웹 프로세스가 죽었다.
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
        .map_err(|e| AppError::new(UNAVAILABLE, e.to_string()))?;
    if status.success() {
        Ok(())
    } else {
        Err(AppError::new(UNAVAILABLE, "주소를 열지 못했다"))
    }
}

/// 폴더의 실제 경로(심볼릭 링크를 푼 것). 워크스페이스 HTML 뷰어가 돌려주는 실제 경로를 등록한 뿌리 기준 경로로 되돌리는 데 쓴다.
#[tauri::command]
async fn browser_real_path(path: String) -> AppResult<String> {
    let real = tokio::fs::canonicalize(&path).await?;
    Ok(real.to_string_lossy().into_owned())
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        browser_subscribe,
        browser_open,
        browser_call,
        browser_set_bounds,
        browser_set_visible,
        browser_navigate,
        browser_reload,
        browser_set_zoom,
        browser_history,
        browser_set_pick,
        browser_state,
        browser_snapshot,
        browser_close,
        browser_open_external,
        browser_real_path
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

    const COMMANDS: [&str; 12] = [
        "browser_subscribe",
        "browser_open",
        "browser_call",
        "browser_set_bounds",
        "browser_set_visible",
        "browser_navigate",
        "browser_reload",
        "browser_history",
        "browser_set_pick",
        "browser_state",
        "browser_snapshot",
        "browser_close",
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
        browser.set_visible("browser-t1", true);
        assert!(!browser.arm("browser-t1").is_empty());

        main_document_started(app.handle(), &browser);

        assert!(app.get_webview("browser-t1").is_none());
        assert!(app.get_webview("main").is_some());
        assert!(!browser.is_visible("browser-t1"));
        assert!(browser.nonce_of("browser-t1").is_none());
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

    // 잡는 결함: 원격 출처를 띄운 `browser-*` 웹뷰가 디스패처를 지나 `browser_*` 명령(다른 탭 닫기·짚기 모드 켜기)에 닿는다.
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
            ("browser_set_pick", json!({ "id": "t1", "on": true })),
            (
                "browser_set_visible",
                json!({ "id": "t1", "visible": false }),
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
                "browser_set_pick",
                json!({ "id": "nope", "on": true })
            )
            .unwrap_err()["kind"],
            json!("not-found")
        );
        assert!(
            invoke(
                &main,
                "browser_set_pick",
                json!({ "id": "../main", "on": true })
            )
            .is_err()
        );
    }

    fn with_sink() -> (Browser, std::sync::mpsc::Receiver<Value>) {
        let browser = Browser::default();
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        let channel = Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(text) = body {
                tx.send(serde_json::from_str(&text).unwrap()).unwrap();
            }
            Ok(())
        });
        *browser.0.sink.lock().unwrap() = Some(channel);
        (browser, rx)
    }

    /// 모드를 켠 탭이 보내는 서명된 요청을 만든다(스크립트가 하는 일).
    fn signed(nonce: &str, msg: Value) -> PickRequest {
        let data = serde_json::to_string(&msg).unwrap();
        PickRequest {
            mac: sign::sign_for_test(nonce, data.as_bytes()),
            data,
        }
    }

    fn element() -> Value {
        json!({ "line": 3, "lineIsAncestor": false, "selector": "#a", "tag": "p", "text": "x" })
    }

    fn rect() -> Value {
        json!({ "x": 1, "y": 2, "w": 3, "h": 4 })
    }

    // 잡는 결함: 원격 페이지(그 안 프레임 포함)가 `abpick:`로 요소 선택을 위조해 메인에 넘긴다. 읽기 모드·숨은 탭·서명 없음이나 틀린 열쇠의
    // 서명·두 번째 선택을 모두 버려야 한다(요소를 하나 받으면 모드가 꺼진다).
    #[test]
    fn pick_messages_need_armed_visible_signature_and_pass_once_per_arming() {
        let (browser, rx) = with_sink();
        let label = "browser-t1";
        let pick = json!({ "ab": "pick", "el": element(), "rect": rect() });

        browser.set_visible(label, true);
        assert_eq!(
            browser.pick(label, &signed("any", pick.clone())),
            Verdict::Drop,
            "읽기 모드의 요소 정보는 버린다"
        );

        let key = browser.arm(label);
        let forged = PickRequest {
            data: pick.to_string(),
            mac: "0".repeat(64),
        };
        assert_eq!(browser.pick(label, &forged), Verdict::Drop, "서명이 틀리다");
        assert_eq!(
            browser.pick(label, &signed("guess", pick.clone())),
            Verdict::Drop,
            "열쇠를 모르고 만든 서명"
        );
        assert_eq!(
            browser.pick("browser-t2", &signed(&key, pick.clone())),
            Verdict::Drop,
            "다른 탭의 짚기 모드"
        );
        browser.set_visible(label, false);
        assert_eq!(
            browser.pick(label, &signed(&key, pick.clone())),
            Verdict::Drop,
            "숨은 탭"
        );
        assert!(rx.try_recv().is_err());

        browser.set_visible(label, true);
        assert_eq!(
            browser.pick(label, &signed(&key, json!({ "ab": "mystery" }))),
            Verdict::Drop
        );
        assert_eq!(
            browser.pick(
                label,
                &signed(&key, json!({ "ab": "rect", "rect": rect() }))
            ),
            Verdict::Forward
        );
        assert_eq!(
            browser.pick(label, &signed(&key, pick.clone())),
            Verdict::Disarm
        );
        assert_eq!(
            browser.pick(label, &signed(&key, pick.clone())),
            Verdict::Drop,
            "한 번 켠 동안 요소는 하나만 받는다"
        );
        let got: Vec<Value> = rx.try_iter().collect();
        assert_eq!(
            got,
            vec![
                json!({ "type": "pick", "id": "t1", "msg": { "ab": "rect", "rect": rect() } }),
                json!({ "type": "pick", "id": "t1", "msg": pick }),
            ]
        );

        // 다시 켜면 새 열쇠다. 앞 열쇠의 서명은 못 쓴다.
        let again = browser.arm(label);
        assert_ne!(again, key);
        assert_eq!(
            browser.pick(label, &signed(&key, pick.clone())),
            Verdict::Drop
        );
        assert_eq!(browser.pick(label, &signed(&again, pick)), Verdict::Disarm);
    }

    // 잡는 결함: 백엔드는 `pick`이라는 이름만 보고 모드를 소모하는데 화면은 모양이 틀리면 거절해, 화면은 켜진 채 백엔드는 꺼진다.
    #[test]
    fn a_misshapen_pick_does_not_spend_the_arming() {
        let (browser, rx) = with_sink();
        let label = "browser-t1";
        browser.set_visible(label, true);
        let key = browser.arm(label);
        for bad in [
            json!({ "ab": "pick" }),
            json!({ "ab": "pick", "el": { "line": 1 }, "rect": rect() }),
            json!({ "ab": "pick", "el": element(), "rect": { "x": 1 } }),
            json!({ "ab": "rect", "rect": "x" }),
        ] {
            assert_eq!(browser.pick(label, &signed(&key, bad)), Verdict::Drop);
        }
        assert!(rx.try_recv().is_err());
        assert_eq!(
            browser.pick(
                label,
                &signed(
                    &key,
                    json!({ "ab": "pick", "el": element(), "rect": rect() })
                )
            ),
            Verdict::Disarm,
            "모양이 틀린 것들이 모드를 소모하지 않았다"
        );
    }

    // 잡는 결함: 64KiB를 넘는 선택이 말없이 버려져 패널이 안 열린다. 위조(서명 없음·읽기 모드·숨은 탭)에는 알림도 내지 않는다.
    #[test]
    fn oversized_pick_is_reported_only_when_the_signature_holds() {
        let (browser, rx) = with_sink();
        let label = "browser-t1";
        let big = json!({ "ab": "pick", "pad": "a".repeat(MAX_PICK_BYTES) });
        assert_eq!(
            browser.pick(label, &signed("any", big.clone())),
            Verdict::Drop,
            "읽기 모드"
        );
        let key = browser.arm(label);
        assert_eq!(
            browser.pick(label, &signed(&key, big.clone())),
            Verdict::Drop,
            "숨은 탭"
        );
        browser.set_visible(label, true);
        let forged = PickRequest {
            data: big.to_string(),
            mac: "0".repeat(64),
        };
        assert_eq!(browser.pick(label, &forged), Verdict::Drop, "서명이 틀리다");
        assert!(rx.try_recv().is_err());
        assert_eq!(browser.pick(label, &signed(&key, big)), Verdict::TooLarge);
        assert_eq!(
            rx.try_recv().unwrap(),
            json!({ "type": "pickTooLarge", "id": "t1" })
        );

        // 스크립트가 상한을 넘는 메시지 대신 보내는 작은 알림도 같다(서명이 맞을 때만).
        let small = json!({ "ab": "tooLarge" });
        assert_eq!(
            browser.pick(label, &signed(&key, small.clone())),
            Verdict::TooLarge
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            json!({ "type": "pickTooLarge", "id": "t1" })
        );
        let unsigned = PickRequest {
            data: small.to_string(),
            mac: "0".repeat(64),
        };
        assert_eq!(browser.pick(label, &unsigned), Verdict::Drop);
        assert!(rx.try_recv().is_err());
    }
}
