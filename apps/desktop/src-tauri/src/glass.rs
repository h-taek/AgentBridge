//! `glass_*` 명령: 창 전체에 까는 창 흐림(macOS는 vibrancy, spec/02 6.1절. Windows는 Acrylic, spec/03 15.6절).
//!
//! 흐림이 깔린 투명 창은 화면이 조금만 움직여도 macOS가 흐림까지 다시 합성한다(research 13 20절). 투명 효과를 끄면 흐림을 걷고 창을
//! 불투명하게 바꾼다. 창 바탕색은 웹 쪽 CSS(`--glass`)가 얹는다.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Runtime, ipc::Invoke};

use crate::error::AppResult;

/// 지금 흐림을 까는가. 나중에 여는 새 창도 이 값을 따른다.
static ON: AtomicBool = AtomicBool::new(true);

/// 흐림을 깔거나 걷는다. 앱을 만들 때는 깔린 채로 시작하고, 화면이 설정을 읽은 뒤와 바꿀 때 부른다.
#[tauri::command]
fn glass_set<R: Runtime>(app: AppHandle<R>, on: bool) -> AppResult<()> {
    let handle = app.clone();
    if let Err(e) = app.run_on_main_thread(move || apply(&handle, on)) {
        tracing::warn!("창 흐림을 바꾸지 못했다: {e}");
    }
    Ok(())
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![glass_set]
}

/// 앱 화면을 그리는 모든 창에 건다. 메인 스레드에서만 부른다.
pub fn apply<R: Runtime>(app: &AppHandle<R>, on: bool) {
    ON.store(on, Ordering::Relaxed);
    for window in crate::windows::hosts(app) {
        apply_to(&window);
    }
}

/// 메인 스레드에서만 부른다.
pub fn apply_to<R: Runtime>(window: &tauri::Window<R>) {
    crate::platform::glass::apply(window, ON.load(Ordering::Relaxed));
}
