//! 스크롤이 마우스 휠에서 왔는지 트랙패드에서 왔는지 화면에 알린다(spec/02 6.13절).
//!
//! 웹뷰의 `wheel` 이벤트에는 그 구분이 없다. macOS는 손가락으로 미는 스크롤(트랙패드, Magic Mouse)에 단계(`phase`, 손을 뗀 뒤에는
//! `momentumPhase`)를 붙이고 바퀴에는 붙이지 않는다. 입력은 바꾸지 않고 그대로 웹뷰에 넘긴다.

use std::sync::atomic::{AtomicU8, Ordering};

use tauri::webview::{PageLoadEvent, PageLoadPayload};
use tauri::{AppHandle, Emitter, Runtime, Webview};

const MAIN: &str = "main";
/// 값은 `Device`의 이름이다. 바뀔 때만 보낸다.
const DEVICE_EVENT: &str = "wheel:device";

/// 화면이 아는 장치. 새 문서는 트랙패드로 본다.
static KNOWN: AtomicU8 = AtomicU8::new(Device::Trackpad as u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Device {
    Trackpad,
    /// 한 칸씩 도는 바퀴. 값이 칸 단위다.
    Wheel,
    /// 픽셀 단위로 잘게 보내는 바퀴.
    SmoothWheel,
}

impl Device {
    fn of(phase: usize, momentum: usize, precise: bool) -> Device {
        match (phase | momentum, precise) {
            (0, false) => Device::Wheel,
            (0, true) => Device::SmoothWheel,
            _ => Device::Trackpad,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Device::Trackpad => "trackpad",
            Device::Wheel => "wheel",
            Device::SmoothWheel => "smooth-wheel",
        }
    }
}

pub fn on_page_load<R: Runtime>(webview: &Webview<R>, payload: &PageLoadPayload<'_>) {
    if webview.label() == MAIN && payload.event() == PageLoadEvent::Started {
        KNOWN.store(Device::Trackpad as u8, Ordering::Relaxed);
    }
}

/// 스크롤 모니터를 건다. 앱의 `setup`(메인 스레드)에서 한 번 부르고 앱이 사는 동안 둔다.
#[cfg(target_os = "macos")]
pub fn watch<R: Runtime>(app: &AppHandle<R>) {
    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    /// NSEventMaskScrollWheel
    const SCROLL_MASK: u64 = 1 << 22;

    let app = app.clone();
    let block = RcBlock::new(move |event: *mut AnyObject| -> *mut AnyObject {
        if event.is_null() {
            return event;
        }
        // AppKit이 넘긴 event는 살아 있는 스크롤 NSEvent다.
        let device = unsafe {
            let e = &*event;
            let phase: usize = msg_send![e, phase];
            let momentum: usize = msg_send![e, momentumPhase];
            let precise: bool = msg_send![e, hasPreciseScrollingDeltas];
            Device::of(phase, momentum, precise)
        };
        if KNOWN.swap(device as u8, Ordering::Relaxed) != device as u8
            && let Err(e) = app.emit_to(MAIN, DEVICE_EVENT, device.name())
        {
            tracing::warn!("스크롤 장치를 화면에 알리지 못했다: {e}");
        }
        event
    });
    unsafe {
        let monitor: *mut AnyObject = msg_send![
            class!(NSEvent),
            addLocalMonitorForEventsMatchingMask: SCROLL_MASK,
            handler: &*block
        ];
        if monitor.is_null() {
            tracing::warn!("스크롤 모니터를 걸지 못했다");
            return;
        }
        let _: *mut AnyObject = msg_send![&*monitor, retain];
    }
    std::mem::forget(block);
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 트랙패드에서 손을 뗀 뒤의 관성 스크롤이 바퀴로 읽혀, 밀던 그래프가 갑자기 확대된다.
    // 기대값 출처: AppKit NSEvent.phase · momentumPhase(NSEventPhaseChanged = 1 << 2).
    #[test]
    fn momentum_is_still_the_trackpad() {
        assert_eq!(Device::of(0, 1 << 2, true), Device::Trackpad);
        assert_eq!(Device::of(0, 0, false), Device::Wheel);
    }
}
