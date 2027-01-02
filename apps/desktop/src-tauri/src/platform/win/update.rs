//! 업데이트 적용에 필요한 것.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

/// 설치된 앱인가. 설치 파일이 앱 옆에 지우개를 놓는다.
pub fn installed(exe: &Path) -> bool {
    exe.with_file_name("uninstall.exe").is_file()
}

/// 새 앱은 설치 파일이 띄운다. 플러그인의 `install`이 설치 파일을 띄우고 이 프로세스를 끝내므로 여기까지 오지 않는다.
pub fn relaunch(_exe: &Path, _args: &[OsString]) -> bool {
    false
}

/// `dir` 바로 아래의 실행 파일로 도는 다른 프로세스(`own`이 아닌 것)가 있는가.
pub fn running_from(dir: &Path, own: u32) -> bool {
    let Ok(dir) = dir.canonicalize() else {
        return false;
    };
    let mut pids = vec![0u32; 1024];
    let count = loop {
        let size = size_of_val(&pids[..]) as u32;
        let mut used = 0;
        // SAFETY: `pids`는 `size` 바이트를 가진다.
        if let Err(e) = unsafe { EnumProcesses(pids.as_mut_ptr(), size, &mut used) } {
            tracing::warn!("켜진 프로세스를 보지 못했다: {e}");
            return false;
        }
        // 꽉 찼으면 더 있을 수 있다.
        if used < size {
            break used as usize / size_of::<u32>();
        }
        pids.resize(pids.len() * 2, 0);
    };
    pids[..count]
        .iter()
        .filter(|&&pid| pid != own)
        .filter_map(|&pid| image(pid))
        .any(|path| {
            path.canonicalize()
                .is_ok_and(|p| p.parent() == Some(dir.as_path()))
        })
}

/// 프로세스의 실행 파일. 열 수 없는 것(시스템, 다른 계정)은 없다 — 앱은 계정마다 따로 설치된다.
pub(super) fn image(pid: u32) -> Option<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    // SAFETY: 방금 연 손잡이는 여기서만 쥐고, `buf`는 `len` 글자를 가진다.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let process = OwnedHandle::from_raw_handle(process.0);
        QueryFullProcessImageNameW(
            HANDLE(process.as_raw_handle()),
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
    }
    Some(OsString::from_wide(&buf[..len as usize]).into())
}
