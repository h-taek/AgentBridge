//! 모니터와 스크롤 막대(spec/02 6.1절).
//!
//! 모니터를 연결하거나 끊으면 macOS가 창을 옮기고 줄인다. 배치가 가라앉은 뒤 창 크기를 1pt 줄였다 되돌려 웹뷰가 화면을 새로 그리게
//! 하고, 화면에 `display:changed`를 알려 터미널의 그래픽 가속 그림을 새로 만들게 한다.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Emitter, PhysicalSize, Runtime};

const MAIN: &str = "main";
pub const CHANGED_EVENT: &str = "display:changed";
/// 모니터 하나를 빼도 알림이 여러 번 온다. 마지막 알림 뒤 이만큼 조용하면 다시 그린다.
const SETTLE: Duration = Duration::from_millis(800);
/// 줄인 크기가 그려질 시간.
const NUDGE: Duration = Duration::from_millis(100);

/// 이 앱의 스크롤 막대를 스크롤하는 동안만 뜨는 방식으로 고정한다. 웹뷰는 AppKit의 막대 방식을 따르고, 시스템 설정이 '자동'이면 마우스를
/// 연결할 때 늘 보이는 막대로 바뀐다. 앱 자신의 설정값이 시스템 값보다 앞선다. 첫 창을 만들기 전에 부른다.
#[cfg(target_os = "macos")]
pub fn use_overlay_scrollbars() {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let value = NSString::from_str("WhenScrolling");
    let key = NSString::from_str("AppleShowScrollBars");
    unsafe {
        let defaults: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
        let _: () = msg_send![defaults, setObject: &*value, forKey: &*key];
    }
}

/// 모니터 구성이 바뀌는 알림을 듣는다. 앱을 만들 때(메인 스레드) 한 번 부른다. 앱이 끝날 때까지 듣는다.
#[cfg(target_os = "macos")]
pub fn watch<R: Runtime>(app: &AppHandle<R>) {
    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let app = app.clone();
    let latest = Arc::new(AtomicU64::new(0));
    let block = RcBlock::new(move |_note: *mut AnyObject| {
        let mine = latest.fetch_add(1, Ordering::Relaxed) + 1;
        let (app, latest) = (app.clone(), latest.clone());
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(SETTLE).await;
            if latest.load(Ordering::Relaxed) == mine {
                redraw(&app).await;
            }
        });
    });
    let name = NSString::from_str("NSApplicationDidChangeScreenParametersNotification");
    // 알림 센터가 블록을 복사해 쥐고, 돌려준 관찰자도 센터가 붙잡는다.
    unsafe {
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        let _: *mut AnyObject = msg_send![
            center,
            addObserverForName: &*name,
            object: std::ptr::null_mut::<AnyObject>(),
            queue: std::ptr::null_mut::<AnyObject>(),
            usingBlock: &*block,
        ];
    }
}

async fn redraw<R: Runtime>(app: &AppHandle<R>) {
    for window in crate::windows::hosts(app) {
        if window.is_fullscreen().unwrap_or(true) {
            continue;
        }
        let (Ok(size), Ok(scale)) = (window.inner_size(), window.scale_factor()) else {
            continue;
        };
        let step = scale.ceil() as u32;
        let smaller = PhysicalSize::new(size.width.saturating_sub(step), size.height);
        if window.set_size(smaller).is_ok() {
            tokio::time::sleep(NUDGE).await;
            if let Err(e) = window.set_size(size) {
                tracing::warn!("창 크기를 되돌리지 못했다: {e}");
            }
        }
    }
    let _ = app.emit_to(MAIN, CHANGED_EVENT, ());
}
