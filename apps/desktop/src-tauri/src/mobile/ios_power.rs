//! iOS 시뮬레이터 전원(잠금) 단추. serve-sim 0.1.47(Apache-2.0, Copyright Evan Bacon, https://github.com/EvanBacon/serve-sim)의
//! `Sources/SimNative/HIDInjector.swift` 중 `setup`의 HID 클라이언트 만들기와 `sendButton("lock")`만 Rust(objc2)로 옮긴 것이다.
//! 터치·키보드·회전·홈은 옮기지 않았다(홈은 `simctl`이 한다). `simctl`에는 전원·잠금 명령이 없어서 이 방법뿐이다.
//!
//! `SimulatorKit`의 `SimDeviceLegacyHIDClient`를 기기로 만들고, `IndigoHIDMessageForButton(lock, down|up, hardware)`로 만든
//! 메시지를 보낸다. Apache License 2.0 전문과 고지는 앱 묶음의 NOTICE에 있다.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::ptr::null_mut;

use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
use objc2::{msg_send, sel};

use super::ios_capture::{find_device, load_frameworks};

unsafe extern "C" {
    fn class_getMethodImplementation(cls: *const AnyClass, name: Sel) -> *const c_void;
}

/// `IndigoHIDMessageForButton`의 `eventSource`(잠금), 방향(누름·뗌), 대상(하드웨어).
const SOURCE_LOCK: i32 = 0x1;
const DIRECTION_DOWN: i32 = 1;
const DIRECTION_UP: i32 = 2;
const TARGET_HARDWARE: i32 = 0x33;

type ButtonFn = unsafe extern "C" fn(i32, i32, i32) -> *mut c_void;
type InitFn = unsafe extern "C" fn(
    *mut AnyObject,
    Sel,
    *mut AnyObject,
    *mut *mut AnyObject,
) -> *mut AnyObject;
type SendFn =
    unsafe extern "C" fn(*mut AnyObject, Sel, *mut c_void, Bool, *mut AnyObject, *mut AnyObject);

/// 켜진 시뮬레이터(`udid`)의 전원 단추를 한 번 누른다.
pub fn press_power(udid: &str) -> Result<(), String> {
    load_frameworks();
    autoreleasepool(|_| unsafe {
        let device =
            find_device(udid).ok_or_else(|| format!("시뮬레이터 {udid}을(를) 찾지 못했다"))?;
        let button = libc::dlsym(libc::RTLD_DEFAULT, c"IndigoHIDMessageForButton".as_ptr());
        if button.is_null() {
            return Err("IndigoHIDMessageForButton을 찾지 못했다".into());
        }
        let button: ButtonFn = std::mem::transmute(button);
        let class = AnyClass::get(c"_TtC12SimulatorKit24SimDeviceLegacyHIDClient")
            .ok_or("SimDeviceLegacyHIDClient를 찾지 못했다")?;

        let init_sel = sel!(initWithDevice:error:);
        let init_imp = class_getMethodImplementation(class, init_sel);
        if init_imp.is_null() {
            return Err("HID 클라이언트 init을 찾지 못했다".into());
        }
        let init: InitFn = std::mem::transmute(init_imp);
        let allocated: *mut AnyObject = msg_send![class, alloc];
        let mut error: *mut AnyObject = null_mut();
        let client = init(
            allocated,
            init_sel,
            objc2::rc::Retained::as_ptr(&device) as *mut AnyObject,
            &mut error,
        );
        if client.is_null() {
            return Err("HID 클라이언트를 만들지 못했다".into());
        }

        let send_sel = sel!(sendWithMessage:freeWhenDone:completionQueue:completion:);
        let send_imp = class_getMethodImplementation(
            AnyClass::get(c"_TtC12SimulatorKit24SimDeviceLegacyHIDClient").expect("checked"),
            send_sel,
        );
        let result = if send_imp.is_null() {
            Err("HID 전송 메서드를 찾지 못했다".to_string())
        } else {
            let send: SendFn = std::mem::transmute(send_imp);
            let mut outcome = Ok(());
            for direction in [DIRECTION_DOWN, DIRECTION_UP] {
                let message = button(SOURCE_LOCK, direction, TARGET_HARDWARE);
                if message.is_null() {
                    outcome = Err("전원 단추 메시지를 만들지 못했다".to_string());
                    break;
                }
                // freeWhenDone: true — 메시지는 클라이언트가 해제한다.
                send(client, send_sel, message, Bool::YES, null_mut(), null_mut());
            }
            outcome
        };
        // alloc/init으로 만든 소유 참조 하나를 돌려준다.
        let _: () = msg_send![client, release];
        result
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::super::ios_capture::{IosCapture, Options};
    use super::*;

    /// 전원 단추가 실제로 눌리는지 본다: 눌러서 화면이 잠금 화면으로 바뀌면 JPEG이 눈에 띄게 달라진다. 끝나면 시뮬레이터는 잠금 화면에
    /// 남는다(전원을 두 번 눌러도 깨어난 잠금 화면이다. 잠금 해제는 위로 쓸기라 이 단추로는 안 된다).
    /// `AB_SIM_UDID=<UDID> cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml live_power -- --ignored --nocapture`
    #[test]
    #[ignore = "켜진 시뮬레이터가 필요하다. 화면을 껐다 켠다"]
    fn live_power_press_toggles_the_screen() {
        let udid = std::env::var("AB_SIM_UDID").expect("AB_SIM_UDID");
        let last: Arc<Mutex<usize>> = Arc::default();
        let sink = last.clone();
        let mut capture = IosCapture::start(&udid, Options::default(), move |f| {
            *sink.lock().unwrap() = f.jpeg.len()
        })
        .expect("start");
        let size = || {
            std::thread::sleep(Duration::from_millis(1500));
            *last.lock().unwrap()
        };
        let before = size();
        press_power(&udid).expect("press 1");
        let during = size();
        press_power(&udid).expect("press 2");
        let after = size();
        capture.stop();
        println!("[power] before={before}B during={during}B after={after}B");
        assert!(during.abs_diff(before) * 5 > before, "화면이 바뀌지 않았다");
    }
}
