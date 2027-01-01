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

pub struct Gate(PathBuf);

impl Gate {
    /// 쓰는 쪽이 없는 파이프는 읽으려는 쪽을 멈춘다.
    pub fn at(path: &Path) -> Gate {
        let made = std::process::Command::new("/usr/bin/mkfifo")
            .arg(path)
            .status();
        assert!(made.expect("mkfifo").success());
        Gate(path.to_owned())
    }

    pub fn opened(self) -> std::fs::File {
        let file = std::fs::File::options().write(true).open(self.0);
        file.expect("파이프 열기")
    }
}

pub fn mark_read_only(dir: &Path) {
    chmod(dir, 0o500);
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
