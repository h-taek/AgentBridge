//! iOS 시뮬레이터의 화면과 전원, 모바일 도구의 자리.

mod ios_capture;
mod ios_power;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::watch;

use crate::error::{AppError, AppResult, IO};
use crate::mobile::stream::{Sink, TAG_JPEG, check_stop, packet};
use ios_capture::{IosCapture, Options};

/// 이 기기에 iOS 시뮬레이터가 있을 수 있는가.
pub const HAS_IOS: bool = true;

/// 웹뷰로 보내는 iOS 화면의 초당 장수 상한. 시뮬레이터는 60Hz로 그리지만 웹뷰가 그릴 수 있는 만큼만 보낸다.
const IOS_MAX_FPS: u64 = 30;

pub async fn run_ios(
    udid: &str,
    sink: Arc<dyn Sink>,
    stop: &mut watch::Receiver<bool>,
) -> AppResult<()> {
    check_stop(stop)?;
    let closed = Arc::new(tokio::sync::Notify::new());
    let udid = udid.to_string();
    let capture = {
        let (sink, closed) = (sink.clone(), closed.clone());
        let last_sent: Mutex<Option<Instant>> = Mutex::new(None);
        let gone = AtomicBool::new(false);
        let min_gap = Duration::from_millis(1000 / IOS_MAX_FPS);
        tokio::task::spawn_blocking(move || {
            IosCapture::start(&udid, Options::default(), move |frame| {
                if gone.load(Ordering::Relaxed) {
                    return;
                }
                {
                    let mut last = last_sent.lock().unwrap();
                    if last.is_some_and(|t| t.elapsed() < min_gap) {
                        return;
                    }
                    *last = Some(Instant::now());
                }
                if !sink.send(packet(TAG_JPEG, &frame.jpeg)) {
                    gone.store(true, Ordering::Relaxed);
                    closed.notify_one();
                }
            })
        })
        .await
        .map_err(|e| AppError::external(IO, e.to_string()))?
        .map_err(|e| AppError::external(IO, e))?
    };
    tokio::select! {
        _ = stop.wait_for(|stopped| *stopped) => {}
        () = closed.notified() => {}
    }
    // 스레드를 끝까지 기다리되 비동기 실행기를 막지 않는다.
    let _ = tokio::task::spawn_blocking(move || drop(capture)).await;
    Ok(())
}

pub async fn press_ios_power(udid: String) -> AppResult<()> {
    tokio::task::spawn_blocking(move || ios_power::press_power(&udid))
        .await
        .map_err(|e| AppError::external(IO, e.to_string()))?
        .map_err(|e| AppError::external(IO, e))
}

/// 안드로이드 SDK의 기본 자리: Android Studio, Homebrew `android-commandlinetools`.
pub fn sdk_roots(home: &Path, _env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    vec![
        home.join("Library/Android/sdk"),
        "/opt/homebrew/share/android-commandlinetools".into(),
    ]
}

/// 시스템에 딸린 `curl`.
pub fn curl() -> PathBuf {
    "/usr/bin/curl".into()
}
