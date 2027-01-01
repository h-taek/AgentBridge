//! 기본 프로그램과 Finder로 열기.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

fn open(args: &[&OsStr]) -> io::Result<()> {
    let status = Command::new("/usr/bin/open")
        .args(args)
        .stdin(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("open이 실패했다: {status}")))
    }
}

/// 주소나 폴더를 그것을 여는 기본 프로그램으로 연다.
pub fn default(target: &OsStr) -> io::Result<()> {
    open(&[target])
}

/// Finder에서 항목을 골라 보인다.
pub fn reveal(path: &Path) -> io::Result<()> {
    open(&["-R".as_ref(), path.as_os_str()])
}
