//! 탭의 페이지가 여는 새 창을 새 탭 웹뷰로 잇는 통로.

use tauri::Runtime;
use tauri::webview::{NewWindowFeatures, WebviewBuilder};

use super::super::View;
use crate::error::{AppError, AppResult, UNAVAILABLE};

/// 닫기를 부른 웹뷰(`view_id`)를 받는 곳.
pub type CloseSink = Box<dyn Fn(usize) + Send + Sync>;

pub fn hook(_main: View, _sink: impl FnOnce() -> CloseSink) {}

pub fn answer(_view: View) {}

pub fn from_link() -> bool {
    false
}

pub fn joined<R: Runtime>(
    _builder: WebviewBuilder<R>,
    _features: &NewWindowFeatures,
) -> AppResult<WebviewBuilder<R>> {
    Err(AppError::new(
        UNAVAILABLE,
        "아직 새 창을 탭으로 열지 못한다",
    ))
}
