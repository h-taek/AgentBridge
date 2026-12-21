//! 자동 업데이트(spec/02 6.11절, spec/03 14절). 켤 때와 1시간마다 확인 주소(`tauri.conf.json` `plugins.updater`)의
//! `latest.json`을 보고, 더 새 버전이면 내려받아 설치한 뒤 메인 웹뷰에 `updater:ready { version }`를 보낸다(같은 버전은 한 번).
//! 설치한 앱은 다음 실행부터 쓰인다. 화면의 '재시작'은 `updater_restart`로 앱을 끌 때와 같은 확인 흐름(`quit`)을 탄다.
//! 실패는 기록만 하고 다음 확인에서 다시 한다. 개발 실행은 확인하지 않는다.

use std::sync::Mutex;
use std::time::Duration;

use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, Runtime, ipc::Invoke};
use tauri_plugin_updater::UpdaterExt;

use crate::error::AppResult;

const MAIN: &str = "main";
const READY_EVENT: &str = "updater:ready";
const INTERVAL: Duration = Duration::from_secs(60 * 60);

/// 설치해 두고 재시작을 기다리는 버전.
#[derive(Default)]
struct Installed(Mutex<Option<String>>);

#[tauri::command]
async fn updater_restart<R: Runtime>(app: AppHandle<R>) -> AppResult<()> {
    crate::quit::request_restart(&app);
    Ok(())
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![updater_restart]
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Installed::default());
    if tauri::is_dev() {
        return Ok(());
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            if let Err(e) = check(&app).await {
                tracing::warn!("업데이트를 확인하지 못했다: {e}");
            }
            tokio::time::sleep(INTERVAL).await;
        }
    });
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

/// 한 번 확인한다. 이미 설치해 둔 버전이면 다시 받지 않는다(도는 앱의 버전은 그대로라 확인은 같은 버전을 또 알린다).
async fn check<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let Some(update) = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(());
    };
    let installed = app.state::<Installed>();
    if installed.0.lock().unwrap().as_deref() == Some(update.version.as_str()) {
        return Ok(());
    }
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| e.to_string())?;
    *installed.0.lock().unwrap() = Some(update.version.clone());
    tracing::info!("업데이트 {}를 설치했다", update.version);
    app.emit_to(MAIN, READY_EVENT, json!({ "version": update.version }))
        .map_err(|e| e.to_string())
}
