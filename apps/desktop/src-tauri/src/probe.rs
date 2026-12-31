//! 검사 통로(계획 2.2절). 개발 빌드(`debug_assertions`)에만 컴파일한다. 릴리스 빌드에서는 빈 틀이다.
//!
//! 개발 앱이 `<개발 루트>/desktop-probe.sock`을 연다. 한 줄 JSON을 받는다.
//! - `{ "id", "eval": "<JS>" }` — 메인 웹뷰에서 `(async () => <JS>)()`를 돌리고, 웹뷰가 결과를 `probe_result(id, json)`으로
//!   돌려주면 `{ "id", "ok": true, "result": <값> }`(실패면 `{ "id", "ok": false, "error" }`)를 한 줄로 답한다.
//! - `{ "id", "shot": "<절대 경로>", "window"? }` — 창을 PNG로 찍는다(`screencapture -l <창 번호>`). `window`는 새 창의 id다.
//!
//! 소켓은 권한 0600이고 앱이 끝날 때 지운다. 부르는 쪽은 `scripts/probe-desktop.mjs`다.

// 저장소 .gitignore의 `probe/`(옛 검증 폴더)에 걸리지 않게 폴더를 쓰지 않고 파일 둘로 나눈다.
#[cfg(debug_assertions)]
#[path = "probe_server.rs"]
mod server;

#[cfg(debug_assertions)]
pub use server::{handler, init, on_exit};

#[cfg(not(debug_assertions))]
mod release {
    use tauri::{AppHandle, Runtime, ipc::Invoke};

    use crate::error::AppResult;

    pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
        tauri::generate_handler![]
    }

    pub fn init<R: Runtime>(_app: &AppHandle<R>) -> AppResult<()> {
        Ok(())
    }

    pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}
}

#[cfg(not(debug_assertions))]
pub use release::{handler, init, on_exit};
