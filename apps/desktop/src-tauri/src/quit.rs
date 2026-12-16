//! 앱 종료 확인 훅(spec/02 2.2절 '창 닫기 확인'). 뒤 배치는 `lib.rs`를 고치지 않고 이 계약만 쓴다.
//!
//! 프런트는 로드된 뒤 `quit_generation()`으로 자기 문서의 세대를 받아 `quit_set_guard(true, generation)`를 부른다.
//! 그 뒤로 앱 메뉴의 Quit(⌘Q), Dock의 종료, 메인 창의 닫기는 멈춰 세우고 메인 웹뷰에 이벤트
//! `quit:requested { id, reason }`(`reason`은 `"quit"` 또는 `"window-close"`)을 보낸다.
//!
//! - 프런트는 이벤트를 받자마자 `quit_ack(id)`를 부른다. 2초([`ACK_LIMIT`]) 안에 ack가 없으면(웹뷰가 죽었거나 멈춤)
//!   대기를 지우고 가드를 꺼서 다음 요청은 그대로 끝난다. ack된 뒤에는 시한이 없다(확인 창은 얼마든 열려 있어도 된다).
//! - 끝내기로 하면 `quit_continue(id)`, 취소하면 `quit_cancel(id)`(대기만 지우고 가드는 그대로)를 부른다.
//!   id가 지금 대기 중인 요청의 것이 아니면 둘 다 무시한다.
//! - 확인 창이 떠 있는 동안 종료가 다시 요청되면 새 대기를 만들지 않고 같은 id로 이벤트를 다시 보낸다.
//! - 메인 웹뷰가 (다시) 로드되기 시작하면 세대가 오르고 가드와 대기가 지워진다. 낡은 문서의 `quit_set_guard`(세대가 다름)와
//!   낡은 id의 응답은 무시한다.
//! - 가드가 꺼져 있거나, 이벤트를 받을 메인 웹뷰가 없거나 보내지 못하면 막지 않고 끝낸다.
//!
//! 앱 메뉴의 Quit 항목은 AppKit `terminate:`로 곧장 가 이 훅을 지나지 않으므로, 기본 메뉴의 Quit를 같은 확인 흐름으로 가는
//! 항목(`app_menu`)으로 바꿔 둔다. 가드가 꺼져 있으면 그 항목은 바로 앱을 끝낸다. 코드로 낸 종료(`AppHandle::exit`)는 막지 않는다.
//! 가드·세대·대기는 한 `Mutex` 안의 한 구조체라 재로드·취소·설정이 겹쳐도 서로 어긋나지 않는다.

use std::sync::Mutex;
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
/// 이벤트를 보낸 뒤 프런트의 `quit_ack`를 기다리는 시간.
pub const ACK_LIMIT: Duration = Duration::from_secs(2);
const MAIN: &str = "main";
const QUIT_MENU_ID: &str = "quit-request";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    Quit,
    WindowClose,
}

#[derive(Clone, Copy, Serialize)]
struct Requested {
    id: u64,
    reason: Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pending {
    id: u64,
    acked: bool,
}

#[derive(Default)]
struct Inner {
    guard: bool,
    /// 메인 웹뷰 문서의 세대. 로드가 시작될 때마다 오른다.
    generation: u64,
    pending: Option<Pending>,
    /// `quit_continue`로 끝내기로 한 뒤에는 더 막지 않는다.
    confirmed: bool,
    next_id: u64,
}

#[derive(Default)]
pub struct Quit {
    state: Mutex<Inner>,
}

/// 요청을 받았을 때의 판정.
#[derive(Debug, PartialEq, Eq)]
enum Decision {
    /// 막지 않고 그대로 끝낸다.
    Proceed,
    /// 막고 이 id로 이벤트를 (다시) 보낸다. `fresh`는 새로 만든 대기라는 뜻이다.
    Hold { id: u64, fresh: bool },
}

impl Quit {
    /// `programmatic`은 코드로 낸 종료(`AppHandle::exit`)다.
    fn request(&self, programmatic: bool) -> Decision {
        let mut s = self.state.lock().unwrap();
        if !s.guard || s.confirmed || programmatic {
            return Decision::Proceed;
        }
        if let Some(pending) = s.pending {
            return Decision::Hold {
                id: pending.id,
                fresh: false,
            };
        }
        s.next_id += 1;
        let id = s.next_id;
        s.pending = Some(Pending { id, acked: false });
        Decision::Hold { id, fresh: true }
    }

    /// 이벤트를 보내지 못해 이 요청은 막지 않는다.
    fn abandon(&self, id: u64) {
        let mut s = self.state.lock().unwrap();
        if s.pending.is_some_and(|p| p.id == id) {
            s.pending = None;
        }
    }

    /// ack 시한이 지났다. ack가 없었다면 대기를 지우고 가드를 끈다.
    fn expire(&self, id: u64) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.pending == Some(Pending { id, acked: false }) {
            s.pending = None;
            s.guard = false;
            return true;
        }
        false
    }

    fn ack(&self, id: u64) {
        let mut s = self.state.lock().unwrap();
        if let Some(pending) = s.pending.as_mut().filter(|p| p.id == id) {
            pending.acked = true;
        }
    }

    /// 취소. 지금 대기 중인 요청의 id일 때만 듣고, 가드는 그대로 둔다.
    fn cancel(&self, id: u64) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.pending.is_some_and(|p| p.id == id) {
            s.pending = None;
            return true;
        }
        false
    }

    /// 끝내기. 지금 대기 중인 요청의 id일 때만 듣는다. `true`면 호출한 쪽이 앱을 끝낸다.
    fn confirm(&self, id: u64) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.pending.is_some_and(|p| p.id == id) {
            s.pending = None;
            s.confirmed = true;
            return true;
        }
        false
    }

    /// 낡은 문서(세대가 다름)의 호출은 무시한다.
    fn set_guard(&self, enabled: bool, generation: u64) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.generation != generation {
            return false;
        }
        s.guard = enabled;
        true
    }

    fn generation(&self) -> u64 {
        self.state.lock().unwrap().generation
    }

    /// 메인 웹뷰가 (다시) 로드되기 시작했다. 앞 문서가 켠 가드와 걸어 둔 대기는 더 이상 믿을 수 없다.
    fn page_loading(&self) {
        let mut s = self.state.lock().unwrap();
        s.generation += 1;
        s.guard = false;
        s.pending = None;
    }
}

#[tauri::command]
async fn quit_generation(quit: State<'_, Quit>) -> AppResult<u64> {
    Ok(quit.generation())
}

#[tauri::command]
async fn quit_set_guard(quit: State<'_, Quit>, enabled: bool, generation: u64) -> AppResult<()> {
    quit.set_guard(enabled, generation);
    Ok(())
}

#[tauri::command]
async fn quit_ack(quit: State<'_, Quit>, id: u64) -> AppResult<()> {
    quit.ack(id);
    Ok(())
}

#[tauri::command]
async fn quit_cancel(quit: State<'_, Quit>, id: u64) -> AppResult<()> {
    quit.cancel(id);
    Ok(())
}

#[tauri::command]
async fn quit_continue<R: Runtime>(
    app: AppHandle<R>,
    quit: State<'_, Quit>,
    id: u64,
) -> AppResult<()> {
    if quit.confirm(id) {
        app.exit(0);
    }
    Ok(())
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        quit_generation,
        quit_set_guard,
        quit_ack,
        quit_cancel,
        quit_continue
    ]
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Quit::default());
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

/// 멈춰 세우고 프런트에 알린다. 멈췄으면 `true`다(호출한 쪽이 종료·닫기를 막는다).
/// 새 대기는 `ack_limit` 안에 ack가 없으면 풀린다.
fn hold_and_notify<R: Runtime>(
    app: &AppHandle<R>,
    source: Source,
    programmatic: bool,
    ack_limit: Duration,
) -> bool {
    let Some(quit) = app.try_state::<Quit>() else {
        return false;
    };
    let Decision::Hold { id, fresh } = quit.request(programmatic) else {
        return false;
    };
    // 이벤트를 받을 메인 웹뷰가 없거나 보내지 못하면 아무도 답할 수 없으니 막지 않는다.
    let payload = Requested { id, reason: source };
    if app.get_webview_window(MAIN).is_none()
        || app.emit_to(MAIN, REQUESTED_EVENT, payload).is_err()
    {
        quit.abandon(id);
        return false;
    }
    if fresh {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(ack_limit).await;
            if let Some(quit) = app.try_state::<Quit>()
                && quit.expire(id)
            {
                tracing::warn!("종료 확인 이벤트에 ack가 없어 막기를 풀었다");
            }
        });
    }
    true
}

/// `lib.rs`의 `RunEvent::ExitRequested`가 부른다.
pub fn on_exit_requested<R: Runtime>(app: &AppHandle<R>, api: &ExitRequestApi, code: Option<i32>) {
    if hold_and_notify(app, Source::Quit, code.is_some(), ACK_LIMIT) {
        api.prevent_exit();
    }
}

/// `lib.rs`의 창 이벤트가 부른다. 메인 창의 닫기만 본다.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event
        && window.label() == MAIN
        && hold_and_notify(window.app_handle(), Source::WindowClose, false, ACK_LIMIT)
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
    if event.id() == QUIT_MENU_ID && !hold_and_notify(app, Source::Quit, false, ACK_LIMIT) {
        app.exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
    use tauri::{Listener, WebviewWindowBuilder};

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

    /// 가드를 켠 앱과 그 앱이 받은 `quit:requested`(id) 목록.
    fn guarded(app: &tauri::App<MockRuntime>) -> Arc<Mutex<Vec<u64>>> {
        let quit = app.state::<Quit>();
        assert!(quit.set_guard(true, quit.generation()));
        let seen = Arc::new(Mutex::new(vec![]));
        let sink = Arc::clone(&seen);
        app.listen_any(REQUESTED_EVENT, move |event| {
            let payload: serde_json::Value = serde_json::from_str(event.payload()).unwrap();
            sink.lock().unwrap().push(payload["id"].as_u64().unwrap());
        });
        seen
    }

    const LIMIT: Duration = Duration::from_millis(80);

    fn wait_past_limit() {
        std::thread::sleep(LIMIT * 4);
    }

    fn request(app: &tauri::App<MockRuntime>) -> bool {
        hold_and_notify(app.handle(), Source::Quit, false, LIMIT)
    }

    // 잡는 결함: 가드가 꺼진(프런트가 안 뜬) 때나 코드로 낸 종료까지 붙잡혀 앱이 끝나지 않는다.
    #[test]
    fn only_user_requests_are_held_while_the_guard_is_on() {
        let quit = Quit::default();
        assert_eq!(quit.request(false), Decision::Proceed);
        quit.set_guard(true, 0);
        assert_eq!(quit.request(true), Decision::Proceed);
        assert_eq!(quit.request(false), Decision::Hold { id: 1, fresh: true });
    }

    // 잡는 결함: 확인 창이 떠 있는 동안 종료를 또 요청하면 대기 번호가 덮어써져 앞 요청의 응답이 뒤 대기를 지운다.
    #[test]
    fn a_second_request_resends_the_same_id_instead_of_a_new_pending() {
        let app = app_with(true);
        let seen = guarded(&app);

        assert!(request(&app));
        assert!(request(&app));

        assert_eq!(*seen.lock().unwrap(), [1, 1]);
        // 대기는 하나뿐이라 한 번의 취소로 풀린다.
        assert!(app.state::<Quit>().cancel(1));
        assert_eq!(
            app.state::<Quit>().request(false),
            Decision::Hold { id: 2, fresh: true }
        );
    }

    // 잡는 결함: 정상 확인 창을 오래 열어 두면 가드가 꺼져 다음 종료가 확인 없이 지나간다.
    #[test]
    fn an_acked_request_keeps_the_guard_however_long_the_dialog_stays_open() {
        let app = app_with(true);
        let seen = guarded(&app);

        assert!(request(&app));
        app.state::<Quit>().ack(1);
        wait_past_limit();

        assert!(request(&app));
        assert_eq!(*seen.lock().unwrap(), [1, 1]);
        assert!(app.state::<Quit>().state.lock().unwrap().guard);
    }

    // 잡는 결함: 웹뷰가 죽거나 멈춰 ack가 없는데도 계속 막아 앱을 끝낼 수 없다.
    #[test]
    fn an_unacked_request_releases_the_guard_so_the_next_one_proceeds() {
        let app = app_with(true);
        guarded(&app);

        assert!(request(&app));
        wait_past_limit();

        assert_eq!(app.state::<Quit>().request(false), Decision::Proceed);
        assert!(!request(&app));
    }

    // 잡는 결함: 이미 끝난 요청의 응답(낡은 id)이 지금 대기를 지우거나 앱을 끝낸다.
    #[test]
    fn answers_for_an_old_id_are_ignored() {
        let quit = Quit::default();
        quit.set_guard(true, 0);
        assert_eq!(quit.request(false), Decision::Hold { id: 1, fresh: true });
        assert!(quit.cancel(1));
        assert_eq!(quit.request(false), Decision::Hold { id: 2, fresh: true });

        assert!(!quit.cancel(1));
        assert!(!quit.confirm(1));
        quit.ack(1);

        assert_eq!(
            quit.state.lock().unwrap().pending,
            Some(Pending {
                id: 2,
                acked: false
            })
        );
        assert!(quit.confirm(2));
        // 끝내기로 한 뒤에는 더 막지 않는다.
        assert_eq!(quit.request(false), Decision::Proceed);
    }

    // 잡는 결함: 문서가 다시 로드된 뒤 낡은 문서의 응답·가드 설정이 새 문서의 상태를 바꾼다.
    #[test]
    fn a_reload_drops_the_guard_and_ignores_the_old_document() {
        let quit = Quit::default();
        let old = quit.generation();
        assert!(quit.set_guard(true, old));
        assert_eq!(quit.request(false), Decision::Hold { id: 1, fresh: true });

        quit.page_loading();

        assert_eq!(quit.request(false), Decision::Proceed);
        assert!(!quit.set_guard(true, old));
        assert!(!quit.cancel(1));
        assert!(!quit.confirm(1));
        assert_eq!(quit.request(false), Decision::Proceed);
        let new = quit.generation();
        assert_eq!(new, old + 1);
        assert!(quit.set_guard(true, new));
        assert_eq!(quit.request(false), Decision::Hold { id: 2, fresh: true });
    }

    // 잡는 결함: 이벤트를 받을 메인 웹뷰가 없는데도 종료를 막아 아무도 답하지 못한 채 앱이 안 끝난다.
    #[test]
    fn a_request_that_cannot_be_sent_is_not_held() {
        let app = app_with(false);
        guarded(&app);

        assert!(!request(&app));
        assert_eq!(app.state::<Quit>().state.lock().unwrap().pending, None);
        // 대기가 남지 않아 다음 요청도 새로 판정한다.
        assert_eq!(
            app.state::<Quit>().request(false),
            Decision::Hold { id: 2, fresh: true }
        );
    }
}
