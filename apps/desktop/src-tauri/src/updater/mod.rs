//! 자동 업데이트(spec/02 6.11절, spec/03 14절). 화면이 켜 두면(`updater_set_auto`) 바로, 그 뒤 1시간마다 확인 주소
//! (`tauri.conf.json` `plugins.updater`)의 `latest.json`을 보고, 더 새 버전이면 내려받아 둔 뒤 메인 웹뷰에
//! `updater:ready { version }`를 보낸다(같은 버전은 한 번). 꺼 두면 확인하지 않는다. `updater_check`는 켜고 끔과 상관없이 바로 확인한다.
//! 받아 둔 것은 다음에 앱을 켤 때 `apply_on_launch`가 바꿔 넣는다([`staged`]) — 켜져 있는 동안에는 앱 파일을 바꾸지 않는다.
//! 화면의 '다시 시작'은 `updater_restart`로 앱을 끌 때와 같은 확인 흐름(`quit`)을 타고, 새로 켠 앱이 바꿔 넣는다.
//! 자동 확인의 실패는 기록만 하고 다음 확인에서 다시 한다. 개발 실행과 디버그 빌드는 확인하지도 바꾸지도 않는다.

mod staged;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, Runtime, State, ipc::Invoke};
use tauri_plugin_updater::UpdaterExt;
use tokio::sync::watch;

use crate::error::{AppError, AppResult, UNAVAILABLE};
use staged::Staged;

const MAIN: &str = "main";
const READY_EVENT: &str = "updater:ready";
const INTERVAL: Duration = Duration::from_secs(60 * 60);
/// 바꾸기 전에 같은 앱이 끝나기를 기다리는 시간. '다시 시작'은 앞 앱이 끝나기 전에 새 앱이 뜰 수 있다.
const LEAVING: Duration = Duration::from_secs(3);

struct Updates {
    /// 이번 실행에서 화면에 알린 버전.
    notified: Mutex<Option<String>>,
    /// 스스로 확인하는가. 화면이 저장된 설정을 알려 줄 때까지는 꺼져 있다.
    auto: watch::Sender<bool>,
    /// 자동 확인과 단추가 겹쳐 두 번 내려받지 않게 한다.
    checking: tokio::sync::Mutex<()>,
}

/// 개발 실행과 디버그 빌드는 업데이트를 다루지 않는다. 설치본과 식별자가 같아 설치본이 받아 둔 것을 제 것으로 알게 된다.
fn enabled() -> bool {
    !tauri::is_dev() && !cfg!(debug_assertions)
}

fn staged<R: Runtime>(app: &AppHandle<R>) -> Option<Staged> {
    let data = app.path().app_data_dir().ok()?;
    Some(Staged::new(data.join("updates")))
}

#[tauri::command]
async fn updater_restart<R: Runtime>(app: AppHandle<R>) -> AppResult<()> {
    crate::quit::request_restart(&app);
    Ok(())
}

#[tauri::command]
fn updater_set_auto<R: Runtime>(app: AppHandle<R>, updates: State<'_, Updates>, on: bool) {
    let staged = staged(&app).filter(|_| enabled());
    switch(&updates.auto, staged.as_ref(), on);
}

/// 켜고 끈다. 켜 둔 것을 끄면 받아 둔 것도 버린다. 앱을 켤 때 화면이 '끔'을 알리는 것은 바뀐 것이 아니라서, 단추로 받아 둔 것은
/// 남는다.
fn switch(auto: &watch::Sender<bool>, staged: Option<&Staged>, on: bool) {
    let changed = auto.send_if_modified(|now| std::mem::replace(now, on) != on);
    if changed
        && !on
        && let Some(staged) = staged
    {
        staged.discard();
    }
}

/// 지금 확인하고 새 버전이 있으면 내려받는다. 재시작을 기다리는 새 버전이 있으면 참.
#[tauri::command]
async fn updater_check<R: Runtime>(app: AppHandle<R>) -> AppResult<bool> {
    if !enabled() {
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
        notified: Mutex::default(),
        auto,
        checking: tokio::sync::Mutex::default(),
    });
    if !enabled() {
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

/// 앱을 켤 때, core에 붙고 창을 띄우기 전에 메인 스레드에서 한 번. 받아 둔 새 버전이 있으면 바꿔 넣고 새 앱을 띄운 뒤 끝난다.
/// 바꾸지 못하면 그냥 돌아와 있던 버전으로 연다.
pub fn apply_on_launch<R: Runtime>(app: &AppHandle<R>) {
    if !enabled() {
        return;
    }
    // 바꾸기의 기록이 로그 파일에 남게 먼저 연다.
    if let Some(root) = crate::core_link::root_of(app) {
        crate::diag::open_log(&root);
    }
    match catch_unwind(AssertUnwindSafe(|| apply(app))) {
        Ok(Some(exe)) => relaunch(app, exe),
        Ok(None) => {}
        Err(_) => tracing::warn!("업데이트를 바꾸다 멈췄다"),
    }
}

/// 바꿨으면 새 앱의 실행 파일 자리(바꾸기 전과 같은 경로)를 돌려준다.
fn apply<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    let exe = tauri::utils::platform::current_exe().ok()?;
    let macos = exe.parent()?;
    // 앱 묶음으로 켠 것이 아니면 바꿀 것이 없다.
    if macos.parent()?.parent()?.extension()? != "app" {
        return None;
    }
    let updater = app.updater().ok()?;
    let busy = || {
        let deadline = Instant::now() + LEAVING;
        while crate::platform::update::running_from(macos, std::process::id()) {
            if Instant::now() >= deadline {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    };
    let current = app.package_info().version.to_string();
    staged(app)?.apply(&current, &updater, busy).then_some(exe)
}

/// 바꾼 앱을 새로 띄우고 이 프로세스를 끝낸다. 인자는 그대로 넘긴다. `tauri::process::restart`는 앞으로 나오지 않게(`open -g`)
/// 띄워 방금 켠 앱이 뒤에 남으므로 쓰지 않는다.
fn relaunch<R: Runtime>(app: &AppHandle<R>, exe: PathBuf) {
    let args: Vec<_> = app.env().args_os.into_iter().skip(1).collect();
    let opened = exe.ancestors().nth(3).is_some_and(|bundle| {
        Command::new("/usr/bin/open")
            .arg("-n")
            .arg(bundle)
            .arg("--args")
            .args(&args)
            .stdin(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    });
    if opened || Command::new(&exe).args(&args).spawn().is_ok() {
        std::process::exit(0);
    }
    tracing::warn!("바꾼 앱을 새로 띄우지 못했다");
}

/// 한 번 확인한다. 재시작을 기다리는 새 버전이 있으면 참. 받아 둔 버전이면 다시 받지 않는다. 바꾸기가 실패한 버전은 사용자가 시킨
/// 확인(`asked`)에서만 다시 받는다. 이미 알린 버전은 `asked`일 때만 화면에 다시 알린다.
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
    let staged = staged(app).ok_or("앱 데이터 폴더를 알 수 없다")?;
    if asked {
        staged.forget_tried();
    } else if staged.tried().as_ref() == Some(&update.version) {
        return Ok(false);
    }
    if staged.version().as_ref() != Some(&update.version) {
        // `download`는 서명까지 확인한 바이트를 준다.
        let bundle = update
            .download(|_, _| {}, || {})
            .await
            .map_err(|e| e.to_string())?;
        // 내려받는 동안 자동 업데이트를 껐으면 두지 않는다.
        if !asked && !*updates.auto.borrow() {
            return Ok(false);
        }
        staged
            .save(&update.version, &update.raw_json, &bundle)
            .map_err(|e| e.to_string())?;
        tracing::info!("업데이트 {}를 받아 뒀다", update.version);
    }
    let known = updates
        .notified
        .lock()
        .unwrap()
        .replace(update.version.clone())
        == Some(update.version.clone());
    if !known || asked {
        app.emit_to(MAIN, READY_EVENT, json!({ "version": update.version }))
            .map_err(|e| e.to_string())?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
