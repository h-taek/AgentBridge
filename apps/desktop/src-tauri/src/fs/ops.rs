//! 파일 동작. 허용 판정(access.rs)을 마친 경로만 받는다.

use std::ffi::CString;
use std::hash::Hasher;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde_json::json;

use crate::error::{AppError, AppResult, CONFLICT, INVALID, IO};

use super::access::is_excluded_name;

/// 이보다 큰 파일은 내용을 싣지 않는다(편집기의 큰 파일 안내).
pub const MAX_READ_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    /// 링크면 따라간 결과가 폴더인지.
    pub is_dir: bool,
    pub is_symlink: bool,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadResult {
    pub content: Option<String>,
    pub version: String,
    pub binary: bool,
    pub too_large: bool,
}

/// 내용의 버전. 내용이 같으면 같다 — 자기 저장의 감시 메아리나 내용이 그대로인 변경은 바뀐 것으로 보지 않는다.
pub fn version_of(bytes: &[u8]) -> String {
    let mut h = std::hash::DefaultHasher::new();
    h.write(bytes);
    format!("{:x}-{:016x}", bytes.len(), h.finish())
}

/// 큰 파일은 내용을 읽지 않으므로 크기·고친 시각으로 버전을 짓는다.
fn large_version(meta: &std::fs::Metadata) -> String {
    format!(
        "L{:x}-{:x}.{:x}",
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec()
    )
}

/// 폴더 목록(빼는 이름 제외). `dir`은 화면이 준 경로이고, 항목 경로도 그 아래로 짓는다.
pub fn list(dir: &Path) -> AppResult<Vec<Entry>> {
    let mut out = Vec::new();
    for item in std::fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name();
        if is_excluded_name(&name) {
            continue;
        }
        let path = dir.join(&name);
        // 항목 종류는 폴더 읽기가 함께 준다(항목마다 stat하지 않는다). 링크만 따라가 폴더인지 본다(끊긴 링크는 파일로 보인다).
        let kind = item.file_type().ok();
        let is_symlink = kind.is_some_and(|t| t.is_symlink());
        let is_dir = if is_symlink {
            std::fs::metadata(&path).is_ok_and(|m| m.is_dir())
        } else {
            kind.is_some_and(|t| t.is_dir())
        };
        out.push(Entry {
            name: name.to_string_lossy().into_owned(),
            path,
            is_dir,
            is_symlink,
        });
    }
    Ok(out)
}

fn not_a_file(path: &Path) -> AppError {
    AppError::invalid(format!("파일이 아니다: {}", path.display()))
}

pub fn read(path: &Path) -> AppResult<ReadResult> {
    // FIFO를 열어도 기다리지 않게 막지 않고 연다(종류는 연 핸들에서 본다). `path`는 판정이 푼 실제 자리라 마지막 이름의
    // 링크는 따라가지 않는다(설정 파일 자리의 링크).
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(not_a_file(path));
    }
    if meta.len() > MAX_READ_BYTES {
        return Ok(ReadResult {
            content: None,
            version: large_version(&meta),
            binary: false,
            too_large: true,
        });
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_READ_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_READ_BYTES {
        // 연 뒤에 커졌다.
        return Ok(ReadResult {
            content: None,
            version: large_version(&std::fs::metadata(path)?),
            binary: false,
            too_large: true,
        });
    }
    let version = version_of(&bytes);
    let text = if bytes.contains(&0) {
        None
    } else {
        String::from_utf8(bytes).ok()
    };
    Ok(ReadResult {
        binary: text.is_none(),
        content: text,
        version,
        too_large: false,
    })
}

/// 디스크에 있는 지금 버전. 파일이 없으면 `None`.
fn disk_version(path: &Path) -> AppResult<Option<String>> {
    match read(path) {
        Ok(r) => Ok(Some(r.version)),
        Err(e) if e.kind == crate::error::NOT_FOUND => Ok(None),
        Err(e) => Err(e),
    }
}

fn conflict(path: &Path, disk: Option<String>) -> AppError {
    AppError::new(
        CONFLICT,
        format!("마지막으로 읽은 뒤 파일이 바뀌었다: {}", path.display()),
    )
    .with_data(json!({ "diskVersion": disk }))
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 덮어쓰지 않고 바꿔 넣는다. 받을 이름이 있으면 `AlreadyExists`.
fn rename_exclusive(from: &Path, to: &Path) -> std::io::Result<()> {
    let c = |p: &Path| {
        CString::new(p.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))
    };
    let (from, to) = (c(from)?, c(to)?);
    #[cfg(target_os = "macos")]
    // SAFETY: 두 인자 모두 NUL로 끝나는 C 문자열이고 호출 동안 살아 있다.
    let rc = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    // SAFETY: 위와 같다.
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// 저장. `path`는 링크를 푼 실제 자리다. `expected`가 있으면 디스크 버전이 같을 때만, 없으면 파일이 없을 때만 쓴다(어긋나면
/// `conflict { diskVersion }`, 덮어쓰지 않는다). 같은 폴더의 임시 파일에 권한을 맞춰 전부 쓰고 fsync한 뒤 바꿔 넣는다 — 쓰다
/// 멈춰도 반쯤 쓴 파일이 남지 않는다. 하드 링크는 끊어진다(VS Code 원자 저장과 같다).
pub fn write(path: &Path, content: &str, expected: Option<&str>) -> AppResult<String> {
    let disk = disk_version(path)?;
    if disk.as_deref() != expected {
        return Err(conflict(path, disk));
    }
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(not_a_file(path));
    };
    let mode = match std::fs::metadata(path) {
        Ok(m) => Some(m.permissions().mode() & 0o7777),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let temp = dir.join(format!(
        ".{}.{}-{}.abtmp",
        name.to_string_lossy(),
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let put = || -> AppResult<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o666)
            .open(&temp)?;
        if let Some(mode) = mode {
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        if expected.is_some() {
            std::fs::rename(&temp, path)?;
            return Ok(());
        }
        match rename_exclusive(&temp, path) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                Err(conflict(path, disk_version(path)?))
            }
            r => Ok(r?),
        }
    };
    let result = put();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result?;
    Ok(version_of(content.as_bytes()))
}

fn exists_error(path: &Path) -> AppError {
    AppError::new(INVALID, format!("이미 있다: {}", path.display()))
        .with_data(json!({ "reason": "exists" }))
}

/// 만든다. 이미 있으면 거절한다. 이름에 든 중간 폴더는 함께 만든다(VS Code 새 파일의 `a/b.txt`).
pub fn create(path: &Path, is_dir: bool) -> AppResult<()> {
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(exists_error(path));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if is_dir {
        std::fs::create_dir(path)?;
    } else {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    exists_error(path)
                } else {
                    e.into()
                }
            })?;
    }
    Ok(())
}

/// 같은 폴더에서 대소문자만 바꾸는 이름 바꾸기인지(대소문자를 가리지 않는 볼륨에서 받을 이름이 같은 항목으로 보인다).
fn case_change(from: &Path, to: &Path) -> bool {
    let same_name = match (from.file_name(), to.file_name()) {
        (Some(a), Some(b)) => {
            a != b && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        }
        _ => false,
    };
    same_name
        && from.parent() == to.parent()
        && matches!(
            (std::fs::symlink_metadata(from), std::fs::symlink_metadata(to)),
            (Ok(a), Ok(b)) if a.dev() == b.dev() && a.ino() == b.ino()
        )
}

/// 이름을 바꾼다. 받을 이름이 이미 있으면 거절한다(확인과 바꾸기를 한 번에 — 그 사이 생긴 파일도 덮지 않는다). 같은 폴더에서
/// 대소문자만 바꾸는 것은 된다.
pub fn rename(from: &Path, to: &Path) -> AppResult<()> {
    std::fs::symlink_metadata(from)?;
    if case_change(from, to) {
        std::fs::rename(from, to)?;
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    rename_exclusive(from, to).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            exists_error(to)
        } else {
            e.into()
        }
    })
}

/// 휴지통으로 옮긴다. Finder 자동화(승인 창)가 아니라 NSFileManager로 옮기고, 실패하면 지우지 않고 오류로 돌려준다.
pub fn trash(path: &Path) -> AppResult<()> {
    std::fs::symlink_metadata(path)?;
    let mut ctx = trash::TrashContext::default();
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        ctx.set_delete_method(DeleteMethod::NsFileManager);
    }
    ctx.delete(path)
        .map_err(|e| AppError::new(IO, e.to_string()))
}

pub fn reveal(path: &Path) -> AppResult<()> {
    std::fs::symlink_metadata(path)?;
    let status = std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .status()?;
    if !status.success() {
        return Err(AppError::new(IO, format!("open -R이 실패했다: {status}")));
    }
    Ok(())
}
