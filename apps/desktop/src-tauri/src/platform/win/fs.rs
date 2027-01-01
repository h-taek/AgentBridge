//! 편집기의 파일 저장과 옮기기에 쓰는 것.

use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use ergane_platform::path::stored;
use windows::Win32::Foundation::{ERROR_CANT_RESOLVE_FILENAME, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES,
    FileIdInfo, GetFileInformationByHandleEx, GetLogicalDrives, MOVE_FILE_FLAGS, MoveFileExW,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::HSTRING;

/// Win32가 준 오류를 그 번호 그대로.
fn win32(e: windows::core::Error) -> io::Error {
    // 0x8007xxxx는 Win32 오류 번호를 담은 HRESULT다.
    io::Error::from_raw_os_error(e.code().0 & 0xFFFF)
}

/// `path` 자신을 연다. 마지막 이름이 링크면 따라가지 않고 실패한다. 폴더도 열린다 — 부르는 쪽이 종류를 본다.
pub fn open_here(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    // 링크를 따라가지 않는 플래그로 열면 OneDrive의 파일이 내용 대신 자리표시로 열린다.
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return Err(link_loop());
    }
    options
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
}

/// 이 계정이 쓸 수 있는 파일인가.
pub fn can_write(_path: &Path, meta: &Metadata) -> bool {
    !meta.permissions().readonly()
}

/// 두 이름이 디스크의 같은 항목인가. 링크는 링크 자신을 본다.
pub fn same_entry(a: &Path, b: &Path) -> bool {
    let id = |path: &Path| -> io::Result<FILE_ID_INFO> {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(path)?;
        let mut id = FILE_ID_INFO::default();
        // SAFETY: 살아 있는 손잡이와 그 종류의 구조체, 그 크기를 함께 넘긴다.
        unsafe {
            GetFileInformationByHandleEx(
                HANDLE(file.as_raw_handle()),
                FileIdInfo,
                (&raw mut id).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        }
        .map_err(win32)?;
        Ok(id)
    };
    matches!(
        (id(a), id(b)),
        (Ok(x), Ok(y)) if x.VolumeSerialNumber == y.VolumeSerialNumber
            && x.FileId.Identifier == y.FileId.Identifier
    )
}

/// 링크가 끝없이 이어질 때의 오류.
pub fn link_loop() -> io::Error {
    io::Error::from_raw_os_error(ERROR_CANT_RESOLVE_FILENAME.0 as i32)
}

/// 이 기기에 `bytes`만큼 쓸 메모리가 남았는가.
pub fn has_memory(bytes: u64) -> bool {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: 크기를 적은 이 함수의 구조체를 넘긴다.
    match unsafe { GlobalMemoryStatusEx(&mut status) } {
        Ok(()) => bytes <= status.ullAvailPhys,
        // 알 수 없으면 막지 않는다.
        Err(_) => true,
    }
}

/// 소유자와 접근 목록은 옮기지 않는다(spec/03 15.6절).
pub fn copy_metadata(_src: &Path, _meta: &Metadata, _dst: &File) -> io::Result<bool> {
    Ok(true)
}

/// 덮어쓰지 않고 바꿔 넣는다. 받을 이름이 있으면 `AlreadyExists`.
pub fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    // 같은 파일의 다른 이름(하드 링크) 위로 옮기면 Windows는 아무 일도 하지 않고 성공으로 답한다.
    if same_entry(from, to) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let (from, to) = (long(from)?, long(to)?);
    // SAFETY: 글은 호출 동안 살아 있다.
    unsafe { MoveFileExW(&from, &to, MOVE_FILE_FLAGS(0)) }.map_err(win32)
}

/// Win32에 직접 넘길 경로. `\\?\`가 없으면 260자를 넘는 경로를 받지 않는다(표준 라이브러리의 파일 함수는 스스로 붙인다).
fn long(path: &Path) -> io::Result<HSTRING> {
    let full = std::path::absolute(path)?.into_os_string().into_string();
    let full = full.map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    if full.starts_with(r"\\?\") {
        return Ok(HSTRING::from(full));
    }
    Ok(HSTRING::from(match full.strip_prefix(r"\\") {
        Some(share) => format!(r"\\?\UNC\{share}"),
        None => format!(r"\\?\{full}"),
    }))
}

/// NTFS는 파일을 복제하지 못한다.
pub fn clone_file(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// 권한 비트가 없다.
pub fn mode(_meta: &Metadata) -> Option<u32> {
    None
}

pub fn set_mode(_file: &File, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// 드라이브 뿌리들(`C:/`).
pub fn drives() -> Vec<String> {
    // SAFETY: 인자가 없다. 아래 비트부터 A, B, C, …다.
    let found = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| found & (1 << i) != 0)
        .map(|i| format!("{}:/", char::from(b'A' + i)))
        .collect()
}

/// 화면이 아는 폴더 아래의 경로. 화면에 그대로 보내므로 `/`로 잇는다(spec/03 15.3절).
pub fn join(dir: &Path, rest: impl AsRef<Path>) -> PathBuf {
    stored(&dir.join(rest)).into()
}

/// 폴더 아래의 상대 경로를 글로. git과 화면처럼 `/`로 적는다.
pub fn slashed(rest: &Path) -> String {
    stored(rest)
}
