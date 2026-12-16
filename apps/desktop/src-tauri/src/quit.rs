//! 앱 종료 확인 훅(spec/02 2.2절 '창 닫기 확인'). 뒤 배치는 `lib.rs`를 고치지 않고 이 계약만 쓴다.
//!
//! 프런트가 확인 창을 띄울 준비를 마치면 `quit_set_guard(true)`를 부른다. 그 뒤로
//! - ⌘Q 같은 사용자 종료 요청(`RunEvent::ExitRequested`, `code`가 없는 것)과
//! - 메인 창의 닫기(`WindowEvent::CloseRequested`)
//!
//! 는 멈춰 세우고 메인 웹뷰에 이벤트 `quit:requested`(`"quit"` 또는 `"window-close"`)를 보낸다. 프런트는 확인 창을 띄운 뒤
//! 끝내기로 하면 `quit_continue()`를 부르고, 취소하면 아무것도 부르지 않는다. 가드가 꺼져 있으면(프런트가 아직 안 떴거나
//! 웹뷰가 죽었으면) 요청은 그대로 지나가 앱이 끝난다. `AppHandle::exit`처럼 코드로 낸 종료는 막지 않는다.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use tauri::{
    AppHandle, Emitter, ExitRequestApi, Manager, Runtime, State, Window, WindowEvent, ipc::Invoke,
};

use crate::error::AppResult;

pub const REQUESTED_EVENT: &str = "quit:requested";
const MAIN: &str = "main";

#[derive(Default)]
pub struct Quit {
    guard: AtomicBool,
    confirmed: AtomicBool,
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
    fn holds(&self, programmatic: bool) -> bool {
        should_hold(
            self.guard.load(Ordering::SeqCst),
            self.confirmed.load(Ordering::SeqCst),
            programmatic,
        )
    }
}

#[tauri::command]
async fn quit_set_guard(quit: State<'_, Quit>, enabled: bool) -> AppResult<()> {
    quit.guard.store(enabled, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
async fn quit_continue<R: Runtime>(app: AppHandle<R>, quit: State<'_, Quit>) -> AppResult<()> {
    quit.confirmed.store(true, Ordering::SeqCst);
    app.exit(0);
    Ok(())
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![quit_set_guard, quit_continue]
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Quit::default());
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

fn request<R: Runtime>(app: &AppHandle<R>, source: Source) {
    let _ = app.emit_to(MAIN, REQUESTED_EVENT, source);
}

/// `lib.rs`의 `RunEvent::ExitRequested`가 부른다.
pub fn on_exit_requested<R: Runtime>(app: &AppHandle<R>, api: &ExitRequestApi, code: Option<i32>) {
    if app
        .try_state::<Quit>()
        .is_some_and(|q| q.holds(code.is_some()))
    {
        api.prevent_exit();
        request(app, Source::Quit);
    }
}

/// `lib.rs`의 창 이벤트가 부른다. 메인 창의 닫기만 본다.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event
        && window.label() == MAIN
        && window.try_state::<Quit>().is_some_and(|q| q.holds(false))
    {
        api.prevent_close();
        request(window.app_handle(), Source::WindowClose);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 가드가 꺼진(프런트가 안 뜬) 때나 확인을 마친 뒤, 코드로 낸 종료까지 붙잡혀 앱이 끝나지 않는다.
    // 또는 가드가 켜졌는데 사용자 종료가 확인 없이 지나간다.
    #[test]
    fn holds_only_user_requests_while_the_guard_is_on_and_unconfirmed() {
        assert!(should_hold(true, false, false));
        assert!(!should_hold(false, false, false));
        assert!(!should_hold(true, true, false));
        assert!(!should_hold(true, false, true));
    }
}
