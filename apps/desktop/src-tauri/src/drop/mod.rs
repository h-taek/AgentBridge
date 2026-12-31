//! 앱 창(메인 창과 새 창)에 끈 파일(Finder 등)을 화면에 알린다(spec/02 6.3절 파일 끌어 놓기, spec/03 14절).
//!
//! 웹 표준 끌어 놓기는 파일의 실제 경로를 주지 않아서 Tauri가 운영체제 끌어 놓기를 먼저 받는다. 이 모듈은 그것을
//! `drop:drag { phase, window, paths?, dirs?, position?, shift }`로 화면에 넘기기만 한다 — 들어옴(`enter`, 경로 포함) · 움직임(`over`) ·
//! 놓음(`drop`, 경로 포함) · 나감(`leave`). 놓은 뒤의 일(탭으로 열기, 세션 입력에 넣기, core 첨부로 복사)은 화면이 정한다.
//! `shift`는 그 순간 Shift가 눌려 있는지다. 끄는 동안에는 Finder가 앞에 있어 키 입력이 창에 오지 않으므로 macOS에
//! 지금 눌린 키를 묻는다(`NSEvent.modifierFlags`). 위치는 창 안 포인트다 — 런타임은 `PhysicalPosition`에 담지만 macOS wry가
//! `draggingLocation`을 그대로 넘긴 값이다(research 13 8절). 화면이 앱 배율로 나눠 CSS 픽셀로 바꾼다.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use tauri::{
    AppHandle, DragDropEvent, Emitter, Manager, PhysicalPosition, Runtime, Webview, WebviewEvent,
};

use crate::error::AppResult;

const MAIN: &str = "main";
/// 화면에 알리는 끌어 놓기 이벤트.
pub const DRAG_EVENT: &str = "drop:drag";

/// 메인 웹뷰의 끌어 놓기에 붙었는가(앱 세우기 시험이 본다).
#[derive(Default)]
pub struct Drops {
    listening: AtomicBool,
}

impl Drops {
    pub fn listening(&self) -> bool {
        self.listening.load(Ordering::Relaxed)
    }
}

/// 지금 Shift가 눌려 있는가(NSEventModifierFlagShift = 1 << 17).
#[cfg(target_os = "macos")]
fn shift_down() -> bool {
    use objc2::{class, msg_send};
    let flags: usize = unsafe { msg_send![class!(NSEvent), modifierFlags] };
    flags & (1 << 17) != 0
}

#[cfg(not(target_os = "macos"))]
fn shift_down() -> bool {
    false
}

fn position(p: &PhysicalPosition<f64>) -> Value {
    json!({ "x": p.x, "y": p.y })
}

fn paths(list: &[PathBuf]) -> Vec<String> {
    list.iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

/// 경로마다 폴더인가(폴더는 프로젝트로 열고 첨부로 복사하지 않는다).
fn dirs(list: &[PathBuf]) -> Vec<bool> {
    list.iter().map(|p| p.is_dir()).collect()
}

/// 런타임 끌어 놓기 이벤트 → 화면에 보낼 값. 모르는 종류는 보내지 않는다.
pub fn payload(event: &DragDropEvent, shift: bool) -> Option<Value> {
    Some(match event {
        DragDropEvent::Enter {
            paths: p,
            position: at,
        } => {
            json!({ "phase": "enter", "paths": paths(p), "dirs": dirs(p), "position": position(at), "shift": shift })
        }
        DragDropEvent::Over { position: at } => {
            json!({ "phase": "over", "position": position(at), "shift": shift })
        }
        DragDropEvent::Drop {
            paths: p,
            position: at,
        } => {
            json!({ "phase": "drop", "paths": paths(p), "dirs": dirs(p), "position": position(at), "shift": shift })
        }
        DragDropEvent::Leave => json!({ "phase": "leave", "shift": shift }),
        _ => return None,
    })
}

/// 그 창에 끈 파일을 화면에 알린다. `window`는 새 창의 id이고 메인 창이면 null이다.
pub fn listen<R: Runtime>(webview: &Webview<R>) {
    let handle = webview.app_handle().clone();
    let window = crate::windows::id_of(webview.label()).map(str::to_string);
    webview.on_webview_event(move |event| {
        if let WebviewEvent::DragDrop(drag) = event
            && let Some(mut value) = payload(drag, shift_down())
        {
            value["window"] = json!(window);
            if let Err(e) = handle.emit_to(MAIN, DRAG_EVENT, value) {
                tracing::warn!("끌어 놓기를 화면에 알리지 못했다: {e}");
            }
        }
    });
}

/// 메인 웹뷰의 끌어 놓기를 화면에 알린다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Drops::default());
    // 이 앱은 tauri `unstable`을 켜서 메인 웹뷰도 창의 자식(WindowChild)이고, 그 끌어 놓기는 웹뷰 이벤트로만 온다
    // (tauri-runtime-wry 2.14 lib.rs 4321·4595줄). 창 이벤트로는 오지 않으므로 여기 한 곳에서만 받는다.
    if let Some(webview) = app.get_webview(MAIN) {
        webview
            .state::<Drops>()
            .listening
            .store(true, Ordering::Relaxed);
        listen(&webview);
    } else {
        tracing::warn!("메인 웹뷰가 없어 끌어 놓기를 받지 못한다");
    }
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 끌어 놓기를 받는 자리가 런타임의 전달 경로와 어긋나 메인 창 파일 드롭이 하나도 오지 않는다. 이 앱은 tauri의
    // `unstable` 기능을 켜고(Cargo.toml), 그러면 tauri-runtime-wry 2.14가 창의 웹뷰도 WindowChild로 만들어(lib.rs 4321줄)
    // 그 끌어 놓기를 WebviewEvent::DragDrop으로만 보낸다(lib.rs 4595줄 — 창 이벤트는 WindowContent일 때만). 그래서 메인 웹뷰의
    // 웹뷰 이벤트 한 곳에서만 받는다. 기능을 바꾸면 이 시험이 받는 자리를 다시 보게 한다.
    #[test]
    fn drops_are_taken_from_the_main_webview_event_because_unstable_is_on() {
        let cargo = include_str!("../../Cargo.toml");
        let tauri_line = cargo.lines().find(|l| l.starts_with("tauri = ")).unwrap();
        assert!(tauri_line.contains("\"unstable\""), "{tauri_line}");
        let source = include_str!("mod.rs");
        let init = &source
            [source.find("pub fn listen<").unwrap()..source.find("pub fn on_exit<").unwrap()];
        assert!(init.contains("get_webview(MAIN)") && init.contains("WebviewEvent::DragDrop"));
        assert!(!init.contains("WindowEvent::DragDrop"));
    }

    // 잡는 결함: 들어옴 · 놓음에 경로가 빠져 화면이 끄는 것의 종류(파일 · 폴더)나 놓을 경로를 모르거나, Shift 상태가 빠져
    // 놓기가 늘 탭 열기로만 간다(spec/02 6.3절).
    #[test]
    fn every_phase_carries_shift_and_enter_and_drop_carry_paths() {
        let at = PhysicalPosition::new(10.0, 20.0);
        let p = vec![PathBuf::from("/x/a b.png")];
        let enter = payload(
            &DragDropEvent::Enter {
                paths: p.clone(),
                position: at,
            },
            true,
        )
        .unwrap();
        assert_eq!(
            enter,
            json!({ "phase": "enter", "paths": ["/x/a b.png"], "dirs": [false], "position": { "x": 10.0, "y": 20.0 }, "shift": true })
        );
        let dropped = payload(
            &DragDropEvent::Drop {
                paths: p,
                position: at,
            },
            false,
        )
        .unwrap();
        assert_eq!(dropped["paths"], json!(["/x/a b.png"]));
        assert_eq!(dropped["shift"], json!(false));
        assert_eq!(
            payload(&DragDropEvent::Leave, false).unwrap()["phase"],
            "leave"
        );
    }
}
