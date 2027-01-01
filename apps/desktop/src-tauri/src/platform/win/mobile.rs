//! 모바일 도구의 자리. iOS 시뮬레이터는 Windows에 없다(spec/03 15.6절).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::watch;

use crate::error::{AppError, AppResult, UNAVAILABLE};
use crate::mobile::stream::Sink;

/// 이 기기에 iOS 시뮬레이터가 있을 수 있는가.
pub const HAS_IOS: bool = false;

fn mac_only() -> AppError {
    AppError::new(UNAVAILABLE, "iOS 시뮬레이터는 macOS에서만 쓴다").with_text("mobile.mac-only", [])
}

pub async fn run_ios(
    _udid: &str,
    _sink: Arc<dyn Sink>,
    _stop: &mut watch::Receiver<bool>,
) -> AppResult<()> {
    Err(mac_only())
}

pub async fn press_ios_power(_udid: String) -> AppResult<()> {
    Err(mac_only())
}

/// 안드로이드 SDK의 기본 자리(Android Studio).
pub fn sdk_roots(_home: &Path, env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let local = env("LOCALAPPDATA").map(|dir| Path::new(&dir).join(r"Android\Sdk"));
    local.into_iter().collect()
}

/// 시스템에 딸린 `curl`.
pub fn curl() -> PathBuf {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(windows).join("System32").join("curl.exe")
}
