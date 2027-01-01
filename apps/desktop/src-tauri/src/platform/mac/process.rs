//! 자식에게 보내는 신호와 이 기기의 정체.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// 자식 하나에 끝내라고 알린다.
pub fn terminate(pid: u32) {
    // SAFETY: 우리가 띄운 자식의 번호다.
    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
}

/// 도는 셀을 멈추라고 알린다(Ctrl+C).
pub fn interrupt(pid: u32) {
    // SAFETY: 우리가 띄운 자식의 번호다.
    unsafe { libc::kill(pid as i32, libc::SIGINT) };
}

/// 짧은 임시 폴더. Unix 소켓 경로는 104바이트를 넘지 못한다.
pub fn short_temp_dir() -> PathBuf {
    "/tmp".into()
}

/// 이 기기의 하드웨어 id.
pub fn machine_id() -> String {
    let mut id = [0u8; 16];
    let wait = libc::timespec {
        tv_sec: 1,
        tv_nsec: 0,
    };
    // SAFETY: 16바이트 버퍼와 유효한 timespec을 넘긴다.
    unsafe { libc::gethostuuid(id.as_mut_ptr(), &wait) };
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// 시스템 `ssh`.
pub fn ssh() -> PathBuf {
    "/usr/bin/ssh".into()
}

/// `ssh`가 물음에 `exe`를 부르게 하는 환경 변수.
pub fn askpass_env(exe: &Path, _path: Option<&str>) -> Vec<(&'static str, OsString)> {
    vec![("SSH_ASKPASS", exe.into())]
}
