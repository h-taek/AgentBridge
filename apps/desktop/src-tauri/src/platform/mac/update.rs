//! 업데이트 적용에 필요한 것.

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// 앱 묶음으로 켠 앱인가.
pub fn installed(exe: &Path) -> bool {
    exe.ancestors()
        .nth(3)
        .and_then(Path::extension)
        .is_some_and(|e| e == "app")
}

/// 바꾼 앱을 새로 띄운다. `tauri::process::restart`는 앞으로 나오지 않게(`open -g`) 띄워 방금 켠 앱이 뒤에 남으므로 쓰지 않는다.
pub fn relaunch(exe: &Path, args: &[OsString]) -> bool {
    let opened = exe.ancestors().nth(3).is_some_and(|bundle| {
        Command::new("/usr/bin/open")
            .arg("-n")
            .arg(bundle)
            .arg("--args")
            .args(args)
            .stdin(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    });
    opened || Command::new(exe).args(args).spawn().is_ok()
}

/// `dir` 바로 아래의 실행 파일로 도는 다른 프로세스(`own`이 아닌 것)가 있는가. 다른 계정의 것도 본다.
pub fn running_from(dir: &Path, own: u32) -> bool {
    let Ok(dir) = dir.canonicalize() else {
        return false;
    };
    // SAFETY: 크기 0의 빈 버퍼는 프로세스 수만 묻는다.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let mut pids = vec![0i32; count.max(0) as usize + 64];
    let size = std::mem::size_of_val(&pids[..]) as i32;
    // SAFETY: `pids`는 `size` 바이트를 가진다.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    pids.iter()
        .take(count.max(0) as usize)
        .filter(|&&pid| pid > 0 && pid as u32 != own)
        .any(|&pid| {
            // SAFETY: `buf`는 알려 준 길이만큼 있다.
            let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
            let path = Path::new(std::ffi::OsStr::from_bytes(&buf[..len.max(0) as usize]));
            path.parent() == Some(dir.as_path())
        })
}
