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
//! 프런트로 가는 채널 메시지: `{ type: 'load', id, phase: 'started' | 'finished', url }`, `{ type: 'title', id, title }`,
//! `{ type: 'pick', id, msg }`, `{ type: 'dead', id }`.

mod native;
mod policy;

use std::collections::HashSet;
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
use policy::{Bounds, MAX_SCRIPT_BYTES, Navigation, id_of, judge, label_of, parse_web_url};

/// 브라우저 탭 웹뷰(라벨 `browser-*`)가 부를 수 있는 앱 명령. 메인 웹뷰가 아닌 웹뷰는 이 함수가 허락한 명령만 쓴다.
/// 원격 출처에는 앱 명령 권한을 주지 않는다(계획 4.5절). 이 함수는 계속 아무것도 허락하지 않는다.
pub fn allows(_label: &str, _command: &str) -> bool {
    false
}

#[derive(Default)]
struct Inner {
    sink: Mutex<Option<Channel<Value>>>,
    /// 짚기 모드인 탭 웹뷰의 라벨.
    picking: Mutex<HashSet<String>>,
}

#[derive(Clone, Default)]
pub struct Browser(Arc<Inner>);

impl Browser {
    fn emit(&self, message: Value) {
        if let Some(channel) = self.0.sink.lock().unwrap().as_ref() {
            let _ = channel.send(message);
        }
    }

    fn set_picking(&self, label: &str, on: bool) {
        let mut set = self.0.picking.lock().unwrap();
        if on {
            set.insert(label.to_string());
        } else {
            set.remove(label);
        }
    }

    fn is_picking(&self, label: &str) -> bool {
        self.0.picking.lock().unwrap().contains(label)
    }

    /// 짚은 요소를 메인으로 넘긴다. 그 탭이 짚기 모드일 때만 받는다.
    fn pick(&self, label: &str, msg: Value) {
        if !self.is_picking(label) {
            return;
        }
        if let Some(id) = id_of(label) {
            self.emit(json!({ "type": "pick", "id": id, "msg": msg }));
        }
    }
}

const MODE_AGENT: &str = "window.__abHost&&window.__abHost({ab:'mode',mode:'agent'})";
const MODE_READ: &str = "window.__abHost&&window.__abHost({ab:'mode',mode:'read'})";

fn mode_script(on: bool) -> &'static str {
    if on { MODE_AGENT } else { MODE_READ }
}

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
    browser.0.picking.lock().unwrap().clear();
    for (label, webview) in app.webviews() {
        if id_of(&label).is_some() {
            let _ = webview.close();
        }
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn browser_open<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    id: String,
    url: String,
    bounds: Bounds,
    visible: bool,
    radius: f64,
    pick_script: String,
) -> AppResult<()> {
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

    let nav_browser = browser.inner().clone();
    let nav_label = label.clone();
    let load_browser = browser.inner().clone();
    let title_browser = browser.inner().clone();
    let window_app = app.clone();
    let window_label = label.clone();

    let builder = WebviewBuilder::new(&label, WebviewUrl::External(url))
        .initialization_script(pick_script)
        .on_navigation(move |target| match judge(target) {
            Navigation::Allow => true,
            Navigation::Pick(msg) => {
                nav_browser.pick(&nav_label, msg);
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
            if matches!(payload.event(), PageLoadEvent::Finished) && load_browser.is_picking(&label)
            {
                let _ = webview.eval(MODE_AGENT);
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
    if !visible {
        webview.hide().map_err(tauri_error)?;
    }
    Ok(())
}

#[tauri::command]
fn browser_set_bounds<R: Runtime>(app: AppHandle<R>, id: String, bounds: Bounds) -> AppResult<()> {
    bounds.validate()?;
    let webview = webview_of(&app, &id)?;
    webview
        .set_position(LogicalPosition::new(bounds.x, bounds.y))
        .map_err(tauri_error)?;
    webview
        .set_size(LogicalSize::new(bounds.width, bounds.height))
        .map_err(tauri_error)
}

#[tauri::command]
fn browser_set_visible<R: Runtime>(app: AppHandle<R>, id: String, visible: bool) -> AppResult<()> {
    let webview = webview_of(&app, &id)?;
    if visible {
        webview.show()
    } else {
        webview.hide()
    }
    .map_err(tauri_error)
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

/// `dir` < 0이면 뒤로, 그 밖은 앞으로.
#[tauri::command]
fn browser_history<R: Runtime>(app: AppHandle<R>, id: String, dir: i32) -> AppResult<()> {
    webview_of(&app, &id)?
        .with_webview(move |platform| native::go(platform.inner(), dir))
        .map_err(tauri_error)
}

/// 짚기 모드를 켜고 끈다. 켠 동안에만 `abpick:` 탐색을 받는다.
#[tauri::command]
fn browser_set_pick<R: Runtime>(
    app: AppHandle<R>,
    browser: State<'_, Browser>,
    id: String,
    on: bool,
) -> AppResult<()> {
    let webview = webview_of(&app, &id)?;
    browser.set_picking(webview.label(), on);
    webview.eval(mode_script(on)).map_err(tauri_error)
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
    browser.set_picking(&label, false);
    match app.get_webview(&label) {
        Some(webview) => webview.close().map_err(tauri_error),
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

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        browser_subscribe,
        browser_open,
        browser_set_bounds,
        browser_set_visible,
        browser_navigate,
        browser_reload,
        browser_history,
        browser_set_pick,
        browser_state,
        browser_snapshot,
        browser_close
    ]
}

/// 앱을 만들 때 한 번 부른다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Browser::default());
    Ok(())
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

    const COMMANDS: [&str; 11] = [
        "browser_subscribe",
        "browser_open",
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

    // 잡는 결함: 짚기 모드가 아닌 탭에서도 페이지가 보낸 요소 정보를 메인에 넘긴다(읽기 모드에서는 받지 않는다, spec/02 5.2절).
    #[test]
    fn pick_messages_pass_only_while_the_tab_is_picking() {
        let browser = Browser::default();
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        let channel = Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(text) = body {
                tx.send(serde_json::from_str(&text).unwrap()).unwrap();
            }
            Ok(())
        });
        *browser.0.sink.lock().unwrap() = Some(channel);

        browser.pick("browser-t1", json!({ "ab": "pick" }));
        assert!(rx.try_recv().is_err(), "읽기 모드의 요소 정보는 버린다");

        browser.set_picking("browser-t1", true);
        browser.pick("browser-t2", json!({ "ab": "pick" }));
        assert!(
            rx.try_recv().is_err(),
            "다른 탭의 짚기 모드는 이 탭을 열지 않는다"
        );
        browser.pick("browser-t1", json!({ "ab": "pick", "el": {} }));
        assert_eq!(
            rx.try_recv().unwrap(),
            json!({ "type": "pick", "id": "t1", "msg": { "ab": "pick", "el": {} } })
        );

        browser.set_picking("browser-t1", false);
        browser.pick("browser-t1", json!({ "ab": "pick" }));
        assert!(rx.try_recv().is_err());
    }
}
