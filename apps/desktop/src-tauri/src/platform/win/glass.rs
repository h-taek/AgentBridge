//! 창 효과. 창은 불투명하다(spec/03 15.6절). 디버그 빌드는 `ERGANE_DEV_WINDOW_EFFECT`에 `mica`나 `acrylic`을 주어 그 효과를 깔고 볼 수
//! 있다.

use tauri::window::Color;
use tauri::{Manager, Runtime, WebviewWindowBuilder};
use window_vibrancy::{apply_acrylic, apply_mica};

/// 효과가 비치게 창 바탕(`--glass`)을 반투명하게 한다. 화면은 Windows에서 늘 불투명으로 칠한다.
const SEE_THROUGH: &str = "if (window === window.top) addEventListener('DOMContentLoaded', () => {
  const style = document.createElement('style');
  style.textContent = ':root { --glass: rgba(16, 16, 16, 0.6) !important }';
  document.head.append(style);
});";

#[derive(Clone, Copy)]
enum Effect {
    Mica,
    Acrylic,
}

fn chosen() -> Option<Effect> {
    if !cfg!(debug_assertions) {
        return None;
    }
    match std::env::var("ERGANE_DEV_WINDOW_EFFECT").ok()?.as_str() {
        "mica" => Some(Effect::Mica),
        "acrylic" => Some(Effect::Acrylic),
        _ => None,
    }
}

/// 앱 화면을 그리는 창을 만들 때 부른다. 효과를 깔 창이면 투명하게 만든다.
pub fn prepare<'a, R: Runtime, M: Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
    if chosen().is_none() {
        return builder;
    }
    builder
        .transparent(true)
        .background_color(Color(0, 0, 0, 0))
        .initialization_script(SEE_THROUGH)
}

pub fn apply<R: Runtime>(window: &tauri::Window<R>, _on: bool) {
    let applied = match chosen() {
        None => return,
        Some(Effect::Mica) => apply_mica(window, Some(true)),
        // 어두운 모양은 Mica를 거는 함수만 정한다. 효과는 나중에 건 것 하나만 남는다.
        Some(Effect::Acrylic) => {
            apply_mica(window, Some(true)).and_then(|()| apply_acrylic(window, None))
        }
    };
    if let Err(e) = applied {
        tracing::warn!("창 효과를 깔지 못했다: {e}");
    }
}
