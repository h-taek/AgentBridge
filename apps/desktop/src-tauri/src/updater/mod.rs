//! 자동 업데이트(spec/02 6.11절, spec/03 14절). 화면이 켜 두면(`updater_set_auto`) 바로, 그 뒤 1시간마다 확인 주소
//! (`tauri.conf.json` `plugins.updater`)의 `latest.json`을 보고, 더 새 버전이면 내려받아 설치한 뒤 메인 웹뷰에
//! `updater:ready { version }`를 보낸다(같은 버전은 한 번). 꺼 두면 확인하지 않는다. `updater_check`는 켜고 끔과 상관없이 바로 확인한다.
//! 설치한 앱은 다음 실행부터 쓰인다. 화면의 '재시작'은 `updater_restart`로 앱을 끌 때와 같은 확인 흐름(`quit`)을 탄다.
//! 자동 확인의 실패는 기록만 하고 다음 확인에서 다시 한다. 개발 실행은 확인하지 않는다.

use std::sync::Mutex;
use std::time::Duration;

use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, Runtime, State, ipc::Invoke};
use tauri_plugin_updater::UpdaterExt;
use tokio::sync::watch;

use crate::error::{AppError, AppResult, UNAVAILABLE};

const MAIN: &str = "main";
const READY_EVENT: &str = "updater:ready";
const INTERVAL: Duration = Duration::from_secs(60 * 60);

struct Updates {
    /// 설치해 두고 재시작을 기다리는 버전.
    installed: Mutex<Option<String>>,
    /// 스스로 확인하는가. 화면이 저장된 설정을 알려 줄 때까지는 꺼져 있다.
    auto: watch::Sender<bool>,
    /// 자동 확인과 단추가 겹쳐 두 번 내려받지 않게 한다.
    checking: tokio::sync::Mutex<()>,
}

#[tauri::command]
async fn updater_restart<R: Runtime>(app: AppHandle<R>) -> AppResult<()> {
    crate::quit::request_restart(&app);
    Ok(())
}

#[tauri::command]
fn updater_set_auto(updates: State<'_, Updates>, on: bool) {
    updates
        .auto
        .send_if_modified(|now| std::mem::replace(now, on) != on);
}

/// 지금 확인하고 새 버전이 있으면 설치한다. 재시작을 기다리는 새 버전이 있으면 참.
#[tauri::command]
async fn updater_check<R: Runtime>(app: AppHandle<R>) -> AppResult<bool> {
    if tauri::is_dev() {
        return Err(
            AppError::new(UNAVAILABLE, "개발 실행은 업데이트를 확인하지 않는다")
                .with_text("updater.dev", []),
        );
    }
    check(&app, true)
        .await
        .map_err(|e| AppError::external(UNAVAILABLE, e))
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![updater_restart, updater_set_auto, updater_check]
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    let (auto, mut wanted) = watch::channel(false);
    app.manage(Updates {
        installed: Mutex::default(),
        auto,
        checking: tokio::sync::Mutex::default(),
    });
    if tauri::is_dev() {
        return Ok(());
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            while !*wanted.borrow_and_update() {
                if wanted.changed().await.is_err() {
                    return;
                }
            }
            if let Err(e) = check(&app, false).await {
                tracing::warn!("업데이트를 확인하지 못했다: {e}");
            }
            tokio::select! {
                _ = tokio::time::sleep(INTERVAL) => {}
                _ = wanted.changed() => {}
            }
        }
    });
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

/// 한 번 확인한다. 재시작을 기다리는 새 버전이 있으면 참. 이미 설치해 둔 버전이면 다시 받지 않고(도는 앱의 버전은 그대로라 확인은
/// 같은 버전을 또 알린다), 사용자가 시킨 확인(`asked`)일 때만 화면에 다시 알린다.
async fn check<R: Runtime>(app: &AppHandle<R>, asked: bool) -> Result<bool, String> {
    let updates = app.state::<Updates>();
    let _one = updates.checking.lock().await;
    let Some(update) = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(false);
    };
    let known = updates.installed.lock().unwrap().as_deref() == Some(update.version.as_str());
    if !known {
        update
            .download_and_install(|_, _| {}, || {})
            .await
            .map_err(|e| e.to_string())?;
        *updates.installed.lock().unwrap() = Some(update.version.clone());
        tracing::info!("업데이트 {}를 설치했다", update.version);
    }
    if !known || asked {
        app.emit_to(MAIN, READY_EVENT, json!({ "version": update.version }))
            .map_err(|e| e.to_string())?;
    }
    Ok(true)
}
