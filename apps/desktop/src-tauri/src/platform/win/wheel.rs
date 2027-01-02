//! 트랙패드와 휠을 가르지 않는다(spec/03 15.6절).

use tauri::webview::PageLoadPayload;
use tauri::{AppHandle, Runtime, Webview};

pub fn on_page_load<R: Runtime>(_webview: &Webview<R>, _payload: &PageLoadPayload<'_>) {}

pub fn watch<R: Runtime>(_app: &AppHandle<R>) {}
