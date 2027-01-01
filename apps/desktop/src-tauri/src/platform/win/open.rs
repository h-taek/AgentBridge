//! 기본 프로그램과 파일 탐색기로 열기.

use std::ffi::OsStr;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use ergane_platform::path::native;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

use super::wide;

/// 주소나 폴더를 그것을 여는 기본 프로그램으로 연다.
pub fn default(target: &OsStr) -> io::Result<()> {
    let target = wide(target);
    // SAFETY: 글은 호출 동안 살아 있다.
    let code = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // 32보다 크면 연 것이다.
    if code.0 as usize > 32 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// 파일 탐색기에서 항목을 골라 보인다. 탐색기의 종료 코드는 성공해도 1이라 보지 않는다.
pub fn reveal(path: &Path) -> io::Result<()> {
    Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", native(path).display()))
        .spawn()
        .map(drop)
}
