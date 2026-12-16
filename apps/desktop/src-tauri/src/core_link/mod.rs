//! `core_link_*` 명령. 빈 틀이다(뒤 배치가 채운다). `lib.rs`는 고치지 않고 이 모듈의 `handler`·`init`·`on_exit`만 채운다.

use tauri::{AppHandle, Runtime, ipc::Invoke};

use crate::error::AppResult;

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![]
}

/// 앱을 만들 때 한 번 부른다. 관리 상태·백그라운드 작업을 여기서 연다.
pub fn init<R: Runtime>(_app: &AppHandle<R>) -> AppResult<()> {
    Ok(())
}

/// 앱이 끝날 때 한 번 부른다.
pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}
