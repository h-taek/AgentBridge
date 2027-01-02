//! 같은 저장소를 쓰는 앱을 하나만 켠다. macOS는 LaunchServices가 켜져 있는 앱을 앞으로 내지만 Windows는 누를 때마다 새로 켠다.

use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::{BOOL, HSTRING};

use super::update::image;

/// 앞 앱이 켜지는 중이거나 꺼지는 중이라 창이 없을 때 기다리는 시간.
const WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(100);

/// 이 앱이 켜져 있다는 표시. 프로세스가 끝나면 사라진다.
static HELD: Mutex<Option<OwnedHandle>> = Mutex::new(None);

/// 이 저장소의 앱으로 켜도 되는가. 켜져 있는 앱이 있으면 그 창을 앞으로 내고 거짓이다.
pub fn claim(identifier: &str, root: &Path) -> bool {
    // 이름에는 `\`를 쓸 수 없다.
    let root = root.to_string_lossy().replace(['\\', '/'], "-");
    let name = format!("Local\\{identifier} {}", root.to_lowercase());
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(held) = hold(&name) {
            *HELD.lock().unwrap() = Some(held);
            return true;
        }
        if let Some(window) = other_window() {
            raise(window);
            return false;
        }
        if Instant::now() >= deadline {
            tracing::warn!("켜져 있는 앱의 창을 찾지 못해 그냥 켠다");
            return true;
        }
        std::thread::sleep(POLL);
    }
}

/// 표시를 거둔다. 스스로 다시 켤 때 새 앱이 이 앱을 보고 끝나지 않게 먼저 부른다.
pub fn release() {
    HELD.lock().unwrap().take();
}

/// 이미 누가 쥐고 있으면 없다.
fn hold(name: &str) -> Option<OwnedHandle> {
    // SAFETY: 이름은 부르는 동안 살고, 받은 손잡이는 여기서만 쥔다.
    unsafe {
        let handle = CreateMutexW(None, false, &HSTRING::from(name));
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        let held = OwnedHandle::from_raw_handle(handle.ok()?.0);
        (!taken).then_some(held)
    }
}

/// 이 실행 파일로 켠 다른 앱의 창 가운데 맨 위의 것.
fn other_window() -> Option<HWND> {
    unsafe extern "system" fn visit(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found`는 아래에서 넘긴 살아 있는 자리다.
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            let ours = pid != GetCurrentProcessId()
                && IsWindowVisible(window).as_bool()
                && GetWindow(window, GW_OWNER).is_err()
                && image(pid)
                    .is_some_and(|exe| std::env::current_exe().is_ok_and(|own| own == exe));
            if ours {
                *(found.0 as *mut Option<HWND>) = Some(window);
            }
            (!ours).into()
        }
    }
    let mut found: Option<HWND> = None;
    // SAFETY: 부르는 동안 `found`가 산다. 찾아서 멈추면 오류로 돌아온다.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut found as isize)) };
    found
}

fn raise(window: HWND) {
    // SAFETY: 창이 그사이 사라졌으면 실패만 한다.
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 켜져 있는 앱을 알아보지 못해 둘이 뜨거나, 다시 켤 때 거두지 않은 표시 때문에 새 앱이 스스로 끝난다.
    #[test]
    fn a_name_is_held_once_until_it_is_dropped() {
        let name = format!("Local\\ergane-test-{}", std::process::id());
        let first = hold(&name).expect("처음");
        assert!(hold(&name).is_none());
        drop(first);
        assert!(hold(&name).is_some());
    }
}
