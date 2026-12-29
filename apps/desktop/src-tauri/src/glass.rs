//! `glass_*` 명령: 창 전체에 까는 macOS 창 흐림(vibrancy, spec/02 6.1절).
//!
//! 흐림이 깔린 투명 창은 화면이 조금만 움직여도 macOS가 흐림까지 다시 합성한다(research 13 20절). 투명 효과를 끄면 흐림을 걷고 창을
//! 불투명하게 바꾼다. 창 바탕색은 웹 쪽 CSS(`--glass`)가 얹는다.

use tauri::{AppHandle, Runtime, ipc::Invoke};

use crate::error::AppResult;

/// 흐림을 깔거나 걷는다. 앱을 만들 때는 깔린 채로 시작하고, 화면이 설정을 읽은 뒤와 바꿀 때 부른다.
#[tauri::command]
fn glass_set<R: Runtime>(app: AppHandle<R>, on: bool) -> AppResult<()> {
    #[cfg(target_os = "macos")]
    {
        let handle = app.clone();
        if let Err(e) = app.run_on_main_thread(move || apply(&handle, on)) {
            tracing::warn!("창 흐림을 바꾸지 못했다: {e}");
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, on);
    Ok(())
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![glass_set]
}

/// 메인 스레드에서만 부른다.
#[cfg(target_os = "macos")]
pub fn apply<R: Runtime>(app: &AppHandle<R>, on: bool) {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use tauri::Manager;
    use window_vibrancy::{
        NSVisualEffectMaterial, NSVisualEffectState, apply_vibrancy, clear_vibrancy,
    };

    // 자식 웹뷰가 붙은 창에서는 get_webview_window가 None이라 창으로 찾는다(계획 4.4절 끝).
    let Some(window) = app.get_window("main") else {
        return;
    };
    // 다시 켤 때 흐림이 겹쳐 깔리지 않게 늘 걷고 시작한다.
    let result = clear_vibrancy(&window).and_then(|_| {
        if !on {
            return Ok(());
        }
        apply_vibrancy(
            &window,
            NSVisualEffectMaterial::HudWindow,
            Some(NSVisualEffectState::Active),
            None,
        )
    });
    if let Err(e) = result {
        tracing::warn!("창 흐림을 적용하지 못했다: {e}");
        return;
    }
    let Ok(ns_window) = window.ns_window() else {
        return;
    };
    let ns_window = ns_window.cast::<AnyObject>();
    unsafe {
        let color: *mut AnyObject = if on {
            msg_send![class!(NSColor), clearColor]
        } else {
            // 웹 바탕의 불투명 값(#101010)과 같다.
            msg_send![class!(NSColor), colorWithSRGBRed: 16.0 / 255.0, green: 16.0 / 255.0, blue: 16.0 / 255.0, alpha: 1.0]
        };
        let _: () = msg_send![ns_window, setOpaque: !on];
        let _: () = msg_send![ns_window, setBackgroundColor: color];
    }
}
