//! 자식에게 보내는 신호와 이 기기의 정체.

use std::path::PathBuf;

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
