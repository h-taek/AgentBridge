//! 창 흐림(vibrancy).

use tauri::{Manager, Runtime, WebviewWindowBuilder};

/// 투명한 창은 설정(`tauri.conf.json`)이 만든다.
pub fn prepare<'a, R: Runtime, M: Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
    builder
}

/// 창 전체에 흐림을 깔거나(`on`) 걷고 불투명하게 한다. 메인 스레드에서만 부른다.
pub fn apply<R: tauri::Runtime>(window: &tauri::Window<R>, on: bool) {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use window_vibrancy::{
        NSVisualEffectMaterial, NSVisualEffectState, apply_vibrancy, clear_vibrancy,
    };

    // 다시 켤 때 흐림이 겹쳐 깔리지 않게 늘 걷고 시작한다.
    let result = clear_vibrancy(window).and_then(|_| {
        if !on {
            return Ok(());
        }
        apply_vibrancy(
            window,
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
