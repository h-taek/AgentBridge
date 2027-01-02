//! 편집기의 파일 저장과 옮기기에 쓰는 것.

use std::ffi::CString;
use std::fs::{File, Metadata, OpenOptions, Permissions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

/// `path` 자신을 연다. 마지막 이름이 링크면 따라가지 않고 실패하고, FIFO를 열어도 기다리지 않는다.
pub fn open_here(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    options
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
}

/// 이 계정이 쓸 수 있는 파일인가.
pub fn can_write(path: &Path, _meta: &Metadata) -> bool {
    // SAFETY: NUL로 끝나는 C 문자열이다.
    c_path(path).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0)
}

/// 두 이름이 디스크의 같은 항목인가. 링크는 링크 자신을 본다.
pub fn same_entry(a: &Path, b: &Path) -> bool {
    matches!(
        (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)),
        (Ok(x), Ok(y)) if x.dev() == y.dev() && x.ino() == y.ino()
    )
}

/// 링크가 끝없이 이어질 때의 오류.
pub fn link_loop() -> io::Error {
    io::Error::from_raw_os_error(libc::ELOOP)
}

/// 이 기기에 `bytes`만큼 쓸 메모리가 남았는가.
pub fn has_memory(bytes: u64) -> bool {
    let number = |name: &std::ffi::CStr| -> Option<u64> {
        let mut value = 0u64;
        let mut len = std::mem::size_of::<u64>();
        // SAFETY: 받을 자리와 그 크기를 함께 주고, 새 값은 주지 않는다. 작은 정수(32비트)는 아래 바이트에 담긴다(리틀 엔디언).
        let rc = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&raw mut value).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (rc == 0).then_some(value)
    };
    // 알 수 없으면 막지 않는다.
    let (Some(total), Some(free)) = (number(c"hw.memsize"), number(c"kern.memorystatus_level"))
    else {
        return true;
    };
    bytes <= total / 100 * free
}

/// 원본의 소유자·그룹·권한·ACL·확장 속성을 새 파일에 옮긴다. 소유자를 옮길 수 없거나(남의 파일) ACL·확장 속성을 옮기지
/// 못하면 `false` — 바꿔 넣으면 그것들을 잃으므로 제자리 쓰기로 저장한다. 권한을 옮기지 못하면 저장 오류다.
pub fn copy_metadata(src: &Path, meta: &Metadata, dst: &File) -> io::Result<bool> {
    let fd = dst.as_raw_fd();
    // SAFETY: fd는 호출 동안 열려 있는 파일이다.
    if unsafe { libc::fchown(fd, meta.uid(), meta.gid()) } != 0 {
        return Ok(false);
    }
    dst.set_permissions(Permissions::from_mode(meta.permissions().mode() & 0o7777))?;
    let Ok(from) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(src)
    else {
        return Ok(false);
    };
    // SAFETY: 두 fd 모두 호출 동안 열려 있고, 상태 인자는 쓰지 않는다(null).
    let rc = unsafe {
        libc::fcopyfile(
            from.as_raw_fd(),
            fd,
            std::ptr::null_mut(),
            libc::COPYFILE_ACL | libc::COPYFILE_XATTR,
        )
    };
    Ok(rc == 0)
}

/// 덮어쓰지 않고 바꿔 넣는다. 받을 이름이 있으면 `AlreadyExists`.
pub fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (c_path(from)?, c_path(to)?);
    // SAFETY: 두 인자 모두 NUL로 끝나는 C 문자열이고 호출 동안 살아 있다.
    let rc = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `from`을 새 파일 `to`로 복제한다(APFS는 내용을 다시 쓰지 않는다). 다른 볼륨이거나 복제를 못 하는 볼륨이면 실패하고 `to`를 만들지
/// 않는다.
pub fn clone_file(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (c_path(from)?, c_path(to)?);
    // SAFETY: 두 인자 모두 NUL로 끝나는 C 문자열이고 호출 동안 살아 있다. 받을 이름이 있으면 실패한다.
    if unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// 다른 기기에 함께 보낼 권한 비트.
pub fn mode(meta: &Metadata) -> Option<u32> {
    Some(meta.permissions().mode() & 0o777)
}

/// 다른 기기에서 받은 권한 비트를 새 파일에 건다.
pub fn set_mode(file: &File, mode: u32) -> io::Result<()> {
    file.set_permissions(Permissions::from_mode(mode & 0o777))
}

/// 드라이브가 없다.
pub fn drives() -> Vec<String> {
    Vec::new()
}

/// 화면이 아는 폴더 아래의 경로. 화면에 그대로 보낸다.
pub fn join(dir: &Path, rest: impl AsRef<Path>) -> PathBuf {
    dir.join(rest)
}

/// 폴더 아래의 상대 경로를 글로.
pub fn slashed(rest: &Path) -> String {
    rest.to_string_lossy().into_owned()
}
