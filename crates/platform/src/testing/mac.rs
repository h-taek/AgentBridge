use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub fn short_tmp() -> PathBuf {
    "/tmp".into()
}

pub fn symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, Permissions::from_mode(mode)).expect("권한 바꾸기");
}

pub fn deny_read(path: &Path) {
    chmod(path, 0o000);
}

pub fn deny_write(path: &Path) {
    chmod(path, 0o555);
}

pub fn allow(path: &Path) {
    chmod(path, if path.is_dir() { 0o755 } else { 0o644 });
}

pub struct Stalled(std::fs::File);

impl Stalled {
    /// 읽는 쪽을 먼저 열어 둬야 쓰는 쪽 열기가 막히지 않는다.
    pub fn at(path: &Path) -> Stalled {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::OpenOptionsExt;
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("경로");
        // SAFETY: 끝이 NUL인 경로다.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let file = std::fs::File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path);
        Stalled(file.expect("파이프 열기"))
    }

    pub fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        std::io::Read::read(&mut self.0, buf)
    }
}

pub struct Frozen(PathBuf);

fn chflags(flag: &str, path: &Path) {
    let done = std::process::Command::new("/usr/bin/chflags")
        .arg(flag)
        .arg(path)
        .status();
    assert!(done.expect("chflags").success());
}

pub fn freeze(path: &Path) -> Frozen {
    chflags("uchg", path);
    Frozen(path.to_owned())
}

impl Drop for Frozen {
    fn drop(&mut self) {
        chflags("nouchg", &self.0);
    }
}

pub fn make_private(path: &Path) {
    chmod(path, 0o600);
}

pub fn make_executable(path: &Path) -> bool {
    chmod(path, 0o755);
    true
}

pub fn is_private(path: &Path) -> bool {
    let meta = std::fs::metadata(path).expect("권한 읽기");
    meta.permissions().mode() & 0o077 == 0
}
