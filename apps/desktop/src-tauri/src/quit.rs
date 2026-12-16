//! 앱 종료 확인 훅(spec/02 2.2절 '창 닫기 확인'). 뒤 배치는 `lib.rs`를 고치지 않고 이 계약만 쓴다.
//!
//! 프런트가 확인 창을 띄울 준비를 마치면 `quit_set_guard(true)`를 부른다. 그 뒤로
//! - 앱 메뉴의 Quit(⌘Q), Dock의 종료 같은 사용자 종료 요청(`RunEvent::ExitRequested`, `code`가 없는 것)과
//! - 메인 창의 닫기(`WindowEvent::CloseRequested`)
//!
//! 는 멈춰 세우고 메인 웹뷰에 이벤트 `quit:requested`(`"quit"` 또는 `"window-close"`)를 보낸다.
//! 프런트는 확인 창을 띄운 뒤 끝내기로 하면 `quit_continue()`를, 취소하면 `quit_cancel()`을 부른다(가드가 다시 켜진다).
//!
//! 가드는 막힌 채 갇히지 않게 풀린다:
//! - 메인 웹뷰가 (다시) 로드되기 시작하면 꺼진다. 프런트는 로드된 뒤 다시 `quit_set_guard(true)`를 부른다.
//! - 이벤트를 보낸 뒤 [`RESPONSE_LIMIT`](10초) 안에 `quit_continue`·`quit_cancel` 응답이 없으면 꺼진다. 다음 종료 요청은 그대로 끝난다.
//!   확인 창을 그보다 오래 열어 둘 거면 응답하기 전에 `quit_set_guard(true)`로 다시 켜야 한다.
//! - 메인 웹뷰가 없어 이벤트를 받을 곳이 없으면 막지 않는다.
//!
//! 앱 메뉴의 Quit 항목은 AppKit `terminate:`로 곧장 가 이 훅을 지나지 않으므로, 기본 메뉴의 Quit를 같은 확인 흐름으로 가는
//! 항목(`app_menu`)으로 바꿔 둔다. 가드가 꺼져 있으면 그 항목은 바로 앱을 끝낸다. 코드로 낸 종료(`AppHandle::exit`)는 막지 않는다.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use tauri::menu::{Menu, MenuEvent, MenuItem, MenuItemKind};
use tauri::webview::{PageLoadEvent, PageLoadPayload};
use tauri::{
    AppHandle, Emitter, ExitRequestApi, Manager, Runtime, State, Webview, Window, WindowEvent,
    ipc::Invoke,
};

use crate::error::AppResult;

pub const REQUESTED_EVENT: &str = "quit:requested";
pub const RESPONSE_LIMIT: Duration = Duration::from_secs(10);
const MAIN: &str = "main";
const QUIT_MENU_ID: &str = "quit-request";

#[derive(Default)]
pub struct Quit {
    guard: AtomicBool,
    confirmed: AtomicBool,
    next_id: AtomicU64,
    /// 응답을 기다리는 요청 번호.
    pending: Mutex<Option<u64>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    Quit,
    WindowClose,
}

/// 요청을 멈춰 세울지. `programmatic`은 코드로 낸 종료(`AppHandle::exit`)다.
fn should_hold(guard: bool, confirmed: bool, programmatic: bool) -> bool {
    guard && !confirmed && !programmatic
}

impl Quit {
    /// 멈춰 세운다면 새 요청 번호를 정해 돌려준다.
    fn hold(&self, programmatic: bool) -> Option<u64> {
        should_hold(
            self.guard.load(Ordering::SeqCst),
            self.confirmed.load(Ordering::SeqCst),
            programmatic,
        )
        .then(|| {
            let id = self.next_id.fetch_add(1, Ordering::SeqCst);
            *self.pending.lock().unwrap() = Some(id);
            id
        })
    }

    fn answered(&self) {
        *self.pending.lock().unwrap() = None;
    }

    /// 이벤트를 보내지 못해 이 요청은 막지 않는다.
    fn give_up(&self, id: u64) {
        let mut pending = self.pending.lock().unwrap();
        if *pending == Some(id) {
            *pending = None;
        }
    }

    /// 시한 안에 응답이 없었다면 막기를 푼다. 응답했거나 더 새로운 요청이 있으면 아무것도 하지 않는다.
    fn expire(&self, id: u64) -> bool {
        let mut pending = self.pending.lock().unwrap();
        if *pending == Some(id) {
            *pending = None;
            self.guard.store(false, Ordering::SeqCst);
            return true;
        }
        false
    }

    /// 메인 웹뷰가 (다시) 로드되기 시작했다. 앞 문서가 켠 가드는 더 이상 믿을 수 없다.
    fn page_loading(&self) {
        self.guard.store(false, Ordering::SeqCst);
        self.answered();
    }
}

#[tauri::command]
async fn quit_set_guard(quit: State<'_, Quit>, enabled: bool) -> AppResult<()> {
    quit.guard.store(enabled, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
async fn quit_cancel(quit: State<'_, Quit>) -> AppResult<()> {
    quit.answered();
    quit.guard.store(true, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
async fn quit_continue<R: Runtime>(app: AppHandle<R>, quit: State<'_, Quit>) -> AppResult<()> {
    quit.answered();
    quit.confirmed.store(true, Ordering::SeqCst);
    app.exit(0);
    Ok(())
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![quit_set_guard, quit_cancel, quit_continue]
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Quit::default());
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

/// 멈춰 세우고 프런트에 알린다. 멈췄으면 `true`다(호출한 쪽이 종료·닫기를 막는다). 응답이 `limit` 안에 없으면 막기를 푼다.
fn hold_and_notify<R: Runtime>(
    app: &AppHandle<R>,
    source: Source,
    programmatic: bool,
    limit: Duration,
) -> bool {
    let Some(quit) = app.try_state::<Quit>() else {
        return false;
    };
    let Some(id) = quit.hold(programmatic) else {
        return false;
    };
    // 이벤트를 받을 메인 웹뷰가 없거나 보내지 못하면 아무도 답할 수 없으니 막지 않는다.
    if app.get_webview_window(MAIN).is_none() || app.emit_to(MAIN, REQUESTED_EVENT, source).is_err()
    {
        quit.give_up(id);
        return false;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(limit).await;
        if let Some(quit) = app.try_state::<Quit>()
            && quit.expire(id)
        {
            tracing::warn!("종료 확인에 응답이 없어 막기를 풀었다");
        }
    });
    true
}

/// `lib.rs`의 `RunEvent::ExitRequested`가 부른다.
pub fn on_exit_requested<R: Runtime>(app: &AppHandle<R>, api: &ExitRequestApi, code: Option<i32>) {
    if hold_and_notify(app, Source::Quit, code.is_some(), RESPONSE_LIMIT) {
        api.prevent_exit();
    }
}

/// `lib.rs`의 창 이벤트가 부른다. 메인 창의 닫기만 본다.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event
        && window.label() == MAIN
        && hold_and_notify(
            window.app_handle(),
            Source::WindowClose,
            false,
            RESPONSE_LIMIT,
        )
    {
        api.prevent_close();
    }
}

/// `lib.rs`의 페이지 로드 훅이 부른다. 메인 웹뷰가 로드되기 시작하면 앞 문서가 켠 가드를 푼다.
pub fn on_page_load<R: Runtime>(webview: &Webview<R>, payload: &PageLoadPayload<'_>) {
    if webview.label() == MAIN
        && payload.event() == PageLoadEvent::Started
        && let Some(quit) = webview.try_state::<Quit>()
    {
        quit.page_loading();
    }
}

/// 기본 메뉴에서 Quit 항목(AppKit `terminate:`로 직행)을 확인 흐름으로 가는 항목으로 바꾼 앱 메뉴.
pub fn app_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let menu = Menu::default(app)?;
    for item in menu.items()? {
        let MenuItemKind::Submenu(submenu) = item else {
            continue;
        };
        for entry in submenu.items()? {
            if let MenuItemKind::Predefined(predefined) = &entry
                && predefined.text()?.starts_with("Quit")
            {
                let label = predefined.text()?;
                submenu.remove(&entry)?;
                submenu.append(&MenuItem::with_id(
                    app,
                    QUIT_MENU_ID,
                    label,
                    true,
                    Some("CmdOrCtrl+Q"),
                )?)?;
            }
        }
    }
    Ok(menu)
}

/// `lib.rs`의 메뉴 이벤트가 부른다. 가드가 켜져 있으면 확인 흐름으로, 꺼져 있으면 바로 끝낸다.
pub fn on_menu_event<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    if event.id() == QUIT_MENU_ID && !hold_and_notify(app, Source::Quit, false, RESPONSE_LIMIT) {
        app.exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::WebviewWindowBuilder;
    use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};

    // 잡는 결함: 가드가 꺼진(프런트가 안 뜬) 때나 확인을 마친 뒤, 코드로 낸 종료까지 붙잡혀 앱이 끝나지 않는다.
    // 또는 가드가 켜졌는데 사용자 종료가 확인 없이 지나간다.
    #[test]
    fn holds_only_user_requests_while_the_guard_is_on_and_unconfirmed() {
        assert!(should_hold(true, false, false));
        assert!(!should_hold(false, false, false));
        assert!(!should_hold(true, true, false));
        assert!(!should_hold(true, false, true));
    }

    fn app_with(main_window: bool) -> tauri::App<MockRuntime> {
        let app = mock_builder()
            .manage(Quit::default())
            .build(mock_context(noop_assets()))
            .unwrap();
        if main_window {
            WebviewWindowBuilder::new(&app, MAIN, Default::default())
                .build()
                .unwrap();
        }
        app
    }

    fn guard_on(app: &tauri::App<MockRuntime>) {
        app.state::<Quit>().guard.store(true, Ordering::SeqCst);
    }

    // 잡는 결함: 확인 창이 응답하지 않아도(프런트가 죽거나 멈춤) 종료 요청을 계속 막아 앱을 끝낼 수 없다.
    #[test]
    fn an_unanswered_request_releases_the_guard_after_the_limit() {
        let app = app_with(true);
        guard_on(&app);
        let limit = Duration::from_millis(80);

        assert!(hold_and_notify(app.handle(), Source::Quit, false, limit));
        assert!(app.state::<Quit>().guard.load(Ordering::SeqCst));
        std::thread::sleep(limit * 4);

        assert!(!app.state::<Quit>().guard.load(Ordering::SeqCst));
        assert!(!hold_and_notify(app.handle(), Source::Quit, false, limit));
    }

    // 잡는 결함: 취소로 응답했는데도 앞 요청의 시한이 지나 가드가 풀려, 다음 종료가 확인 없이 지나간다.
    #[test]
    fn answering_in_time_keeps_the_guard_for_the_next_request() {
        let app = app_with(true);
        guard_on(&app);
        let limit = Duration::from_millis(80);

        assert!(hold_and_notify(app.handle(), Source::Quit, false, limit));
        app.state::<Quit>().answered();
        std::thread::sleep(limit * 4);

        assert!(app.state::<Quit>().guard.load(Ordering::SeqCst));
        assert!(hold_and_notify(app.handle(), Source::Quit, false, limit));
    }

    // 잡는 결함: 가드를 켠 문서가 다시 로드되거나 죽었는데 가드가 남아 창 닫기·종료를 계속 막는다.
    #[test]
    fn reloading_the_page_drops_the_guard() {
        let app = app_with(true);
        guard_on(&app);
        let quit = app.state::<Quit>();
        quit.hold(false);

        quit.page_loading();

        assert!(!quit.guard.load(Ordering::SeqCst));
        assert_eq!(quit.hold(false), None);
    }

    // 잡는 결함: 이벤트를 받을 메인 웹뷰가 없는데도 종료를 막아 아무도 답하지 못한 채 앱이 안 끝난다.
    #[test]
    fn a_request_nobody_can_answer_is_not_held() {
        let app = app_with(false);
        guard_on(&app);

        assert!(!hold_and_notify(
            app.handle(),
            Source::Quit,
            false,
            RESPONSE_LIMIT
        ));
        assert_eq!(*app.state::<Quit>().pending.lock().unwrap(), None);
    }
}
