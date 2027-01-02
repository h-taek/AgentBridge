use std::fs::{OpenOptions, Permissions};
use std::io;
use std::os::windows::fs::{FileTypeExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS,
    FILE_READ_ATTRIBUTES, FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx,
};

use super::{FileId, Stat};
use crate::win::check;

const RETRY_LIMIT: Duration = Duration::from_secs(5);
const RETRY_FIRST: Duration = Duration::from_millis(10);
const RETRY_MOST: Duration = Duration::from_millis(100);

/// 백신이나 편집기가 잠깐 잡은 것은 기다리면 풀린다.
pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    replace_within(from, to, RETRY_LIMIT)
}

fn replace_within(from: &Path, to: &Path, limit: Duration) -> io::Result<()> {
    let since = Instant::now();
    let mut wait = RETRY_FIRST;
    loop {
        match std::fs::rename(from, to) {
            Err(e) if held(&e) && since.elapsed() < limit => {
                std::thread::sleep(wait);
                wait = (wait * 2).min(RETRY_MOST);
            }
            done => return done,
        }
    }
}

fn held(e: &io::Error) -> bool {
    [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION]
        .map(|code| Some(code as i32))
        .contains(&e.raw_os_error())
}

/// 새로 만들려는 이름의 파일이 지워지는 중일 수 있는가. Windows는 그때 '이미 있다'가 아니라 '접근 거부'를 준다.
pub fn maybe_leaving(e: &io::Error) -> bool {
    e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32)
}

pub fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    options
}

pub fn like(_options: &mut OpenOptions, _permissions: &Permissions) {}

pub fn private_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

pub fn stat(path: &Path) -> io::Result<Stat> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        // 폴더도 연다.
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let id: FILE_ID_INFO = info(&file, FileIdInfo)?;
    let basic: FILE_BASIC_INFO = info(&file, FileBasicInfo)?;
    Ok(Stat {
        id: FileId {
            volume: id.VolumeSerialNumber,
            file: u128::from_le_bytes(id.FileId.Identifier),
        },
        changed_ns: unix_ns(basic.ChangeTime),
        created_ns: unix_ns(basic.CreationTime),
    })
}

fn info<T: Default>(file: &std::fs::File, class: FILE_INFO_BY_HANDLE_CLASS) -> io::Result<T> {
    let mut out = T::default();
    // SAFETY: 살아 있는 손잡이와 그 종류의 구조체, 그 크기를 함께 넘긴다.
    check(unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            class,
            (&raw mut out).cast(),
            size_of::<T>() as u32,
        )
    })?;
    Ok(out)
}

/// 1601년부터의 100ns 단위 → 1970년부터의 ns.
fn unix_ns(ticks: i64) -> i128 {
    (i128::from(ticks) - 116_444_736_000_000_000) * 100
}

/// 개발자 모드가 꺼진 일반 계정은 링크를 만들 권한이 없어 실패한다.
pub fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    let target = std::fs::read_link(from)?;
    if from.symlink_metadata()?.file_type().is_symlink_dir() {
        std::os::windows::fs::symlink_dir(target, to)
    } else {
        std::os::windows::fs::symlink_file(target, to)
    }
}

pub fn trash(path: &Path) -> Result<(), trash::Error> {
    trash::delete(crate::path::native(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

    // 잡는 결함: 백신이나 편집기가 잠깐 잡은 파일을 저장하지 못한다. 계속 잡고 있으면 끝없이 기다리거나 원본을 잃는다.
    #[test]
    fn a_held_file_is_replaced_once_it_is_let_go() {
        let dir = tempfile::tempdir().unwrap();
        let (new, old) = (dir.path().join("new"), dir.path().join("old"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&old, "old").unwrap();
        // 지우기를 허락하지 않고 여는 프로그램.
        let hold = || {
            let mut options = OpenOptions::new();
            options.read(true).share_mode(FILE_SHARE_READ);
            options.open(&old).unwrap()
        };

        let held = hold();
        let e = replace_within(&new, &old, Duration::from_millis(300)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "old");
        drop(held);

        let held = hold();
        let letting_go = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        replace(&new, &old).unwrap();
        letting_go.join().unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "new");
    }
}
