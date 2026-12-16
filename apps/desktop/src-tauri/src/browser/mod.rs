//! `browser_*` 명령. 빈 틀이다(뒤 배치가 채운다). `lib.rs`는 고치지 않고 이 모듈의 `handler`·`init`·`on_exit`만 채운다.

use tauri::{AppHandle, Runtime, ipc::Invoke};

use crate::error::AppResult;

/// 브라우저 탭 웹뷰(라벨 `browser-*`)가 부를 수 있는 앱 명령. 메인 웹뷰가 아닌 웹뷰는 이 함수가 허락한 명령만 쓴다.
/// 짚은 요소를 넘기는 명령 하나가 생길 때(D8) 여기서 그 이름만 허락한다. 지금은 아무것도 허락하지 않는다.
pub fn allows(_label: &str, _command: &str) -> bool {
    false
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![]
}

/// 앱을 만들 때 한 번 부른다. 관리 상태·백그라운드 작업을 여기서 연다.
pub fn init<R: Runtime>(_app: &AppHandle<R>) -> AppResult<()> {
    Ok(())
}

/// 앱이 끝날 때 한 번 부른다.
pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}
