//! 자식에게 보내는 신호와 이 기기의 정체.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use ergane_platform::process::Group;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::w;

/// 자식 하나를 끝낸다. 끝내 달라고 알릴 방법이 없다.
pub fn terminate(pid: u32) {
    Group::of(pid).kill();
}

pub fn interrupt(_pid: u32) {}

pub fn short_temp_dir() -> PathBuf {
    std::env::temp_dir()
}

/// 이 기기의 id(Windows를 설치할 때 만들어진다).
pub fn machine_id() -> String {
    let mut text = [0u16; 64];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: 버퍼와 그 크기를 함께 넘긴다.
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Cryptography"),
            w!("MachineGuid"),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if read.is_err() {
        return String::new();
    }
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

/// Windows에 딸린 `ssh`. 그 기능을 지웠으면 `PATH`에서 찾는다.
pub fn ssh() -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let own = Path::new(&root).join(r"System32\OpenSSH\ssh.exe");
    if own.is_file() { own } else { "ssh.exe".into() }
}

/// `ssh`가 물음에 `exe`를 부르게 하는 환경 변수. Windows의 `ssh`는 한글이 든 경로를 실행하지 못해, 이름만 주고 그 폴더를 `PATH` 맨
/// 앞에 둔다.
pub fn askpass_env(exe: &Path, path: Option<&str>) -> Vec<(&'static str, OsString)> {
    let mut dirs = exe.parent().unwrap_or(Path::new("")).as_os_str().to_owned();
    dirs.push(";");
    dirs.push(path.unwrap_or_default());
    let name = exe.file_name().unwrap_or_default().to_owned();
    vec![("SSH_ASKPASS", name), ("PATH", dirs)]
}
