//! 시스템이 낸 종료 요청. Windows를 끄거나 로그아웃할 때는 묻지 않는다(spec/03 15.6절).

use tauri::{AppHandle, Runtime};

pub fn install<R: Runtime>(_app: &AppHandle<R>) {}
