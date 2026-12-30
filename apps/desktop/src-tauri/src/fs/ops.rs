//! 파일 동작. 허용 판정(access.rs)을 마친 경로만 받는다.

use std::ffi::{CString, OsStr};
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde_json::json;

use crate::error::{AppError, AppResult, CONFLICT, INVALID, IO};

use super::access::is_excluded_name;

/// 이보다 큰 파일은 확인 없이는 내용을 싣지 않는다(편집기의 큰 파일 확인, spec/02 6.3절).
pub const MAX_READ_BYTES: u64 = 500 * 1024 * 1024;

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
    /// `too_large`이고 확인해도 열 수 없는 크기(`MAX_TEXT_BYTES`)다.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub too_large_to_open: bool,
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
        .with_text("fs.not-file", [("path", path.display().to_string())])
}

/// 이보다 큰 글은 확인해도 싣지 않는다. CodeMirror가 글자 위치 10억을 '끝없음'으로 써서, 그보다 긴 글을 열면 화면이 영원히 멈춘다.
pub const MAX_TEXT_BYTES: u64 = 999_999_999;

/// 이진 파일인지 볼 앞부분의 크기. git과 같다.
const HEAD_BYTES: u64 = 8000;

fn too_large(meta: &std::fs::Metadata) -> ReadResult {
    ReadResult {
        content: None,
        version: large_version(meta),
        binary: false,
        too_large: true,
        too_large_to_open: meta.len() > MAX_TEXT_BYTES,
    }
}

/// `force`면 큰 파일 확인 기준을 넘어도 내용을 싣는다(사용자가 큰 파일 열기를 확인했다). 앞부분에 NUL이 있으면 크기와 상관없이
/// 나머지를 읽지 않고 이진 파일로 답한다.
pub fn read(path: &Path, force: bool) -> AppResult<ReadResult> {
    // FIFO를 열어도 기다리지 않게 막지 않고 연다(종류는 연 핸들에서 본다). `path`는 판정이 푼 실제 자리라 마지막 이름의
    // 링크는 따라가지 않는다(설정 파일 자리의 링크).
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(not_a_file(path));
    }
    let mut bytes = Vec::new();
    (&mut file).take(HEAD_BYTES).read_to_end(&mut bytes)?;
    if bytes.contains(&0) {
        return Ok(ReadResult {
            content: None,
            version: large_version(&meta),
            binary: true,
            too_large: false,
            too_large_to_open: false,
        });
    }
    let limit = if force {
        MAX_TEXT_BYTES
    } else {
        MAX_READ_BYTES
    };
    if meta.len() > limit {
        return Ok(too_large(&meta));
    }
    bytes.reserve_exact((meta.len() as usize).saturating_sub(bytes.len()));
    file.take(limit + 1 - bytes.len() as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        // 연 뒤에 커졌다.
        return Ok(too_large(&std::fs::metadata(path)?));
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
        too_large_to_open: false,
    })
}

/// 디스크에 있는 지금 버전. 파일이 없으면 `None`.
fn disk_version(path: &Path) -> AppResult<Option<String>> {
    // 크기와 상관없이 내용으로 버전을 낸다 — 확인하고 연 큰 파일의 버전(내용 기준)과 맞아야 저장이 충돌로 보지 않는다.
    match read(path, true) {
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
    .with_text("fs.changed", [("path", path.display().to_string())])
    .with_data(json!({ "diskVersion": disk }))
}

/// 저장 임시 파일 이름: 이 앞붙이 + 16자리 16진수. 원본 이름을 붙이지 않아 길이가 일정하다. 이 저장이 만든 임시 파일만
/// (실패했을 때) 지운다 — 이름이 비슷한 다른 파일은 남의 것일 수 있으므로 건드리지 않는다.
const TEMP_PREFIX: &str = ".abtmp-";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 같은 폴더에 임시 파일을 새로 만든다. 이름이 겹치면 다른 이름으로 다시 한다(남의 파일은 열지도 지우지도 않는다).
fn create_temp(dir: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    let mut last = None;
    for _ in 0..8 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(TEMP_SEQ.fetch_add(1, Ordering::Relaxed));
        h.write_u32(std::process::id());
        let temp = dir.join(format!("{TEMP_PREFIX}{:016x}", h.finish()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o666)
            .open(&temp)
        {
            Ok(file) => return Ok((temp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::ErrorKind::AlreadyExists.into()))
}

/// 내용을 읽지 못하는 항목(폴더 등)의 버전.
fn stat_version(meta: &std::fs::Metadata) -> String {
    format!(
        "S{:x}-{:x}.{:x}-{:x}",
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ino()
    )
}

/// 원본의 소유자·그룹·권한·ACL·확장 속성을 새 파일에 옮긴다. 소유자를 옮길 수 없거나(남의 파일) ACL·확장 속성을 옮기지
/// 못하면 `false` — 바꿔 넣으면 그것들을 잃으므로 제자리 쓰기로 저장한다. 권한을 옮기지 못하면 저장 오류다.
fn copy_metadata(src: &Path, meta: &std::fs::Metadata, dst: &std::fs::File) -> AppResult<bool> {
    use std::os::fd::AsRawFd;
    let fd = dst.as_raw_fd();
    // SAFETY: fd는 호출 동안 열려 있는 파일이다.
    if unsafe { libc::fchown(fd, meta.uid(), meta.gid()) } != 0 {
        return Ok(false);
    }
    dst.set_permissions(std::fs::Permissions::from_mode(
        meta.permissions().mode() & 0o7777,
    ))?;
    #[cfg(target_os = "macos")]
    {
        let Ok(from) = std::fs::OpenOptions::new()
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
        if rc != 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 원래 파일(같은 inode)에 덮어쓴다. 소유자·ACL·확장 속성·하드 링크가 그대로 남지만 쓰다 멈추면 반쯤 쓴 내용이 남는다.
fn write_in_place(path: &Path, content: &str) -> AppResult<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_a_file(path));
    }
    file.set_len(0)?;
    file.write_all(content.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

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

/// 저장. `path`는 링크를 푼 실제 자리다. `expected`가 있으면 디스크 버전이 같을 때만, 없으면 그 자리에 아무것도 없을 때만
/// 쓴다(어긋나면 `conflict { diskVersion }`, 덮어쓰지 않는다 — 내용을 못 읽는 항목은 stat으로 지은 버전). 쓰기 권한이 없는
/// 파일은 거절한다. 같은 폴더의 임시 파일에 원본의 소유자·권한·ACL·확장 속성을 옮기고 전부 쓴 뒤 fsync하고 바꿔 넣는다 — 쓰다
/// 멈춰도 반쯤 쓴 파일이 남지 않는다. 하드 링크는 끊어진다(VS Code 원자 저장과 같다). 소유자·ACL·확장 속성을 옮길 수 없으면
/// 원래 파일에 제자리로 쓴다. 저장 대상 자체는 어떤 경우에도 지우지 않는다.
pub fn write(path: &Path, content: &str, expected: Option<&str>) -> AppResult<String> {
    let existing = match std::fs::symlink_metadata(path) {
        Ok(m) => Some(m),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    match (expected, &existing) {
        (None, Some(meta)) => {
            let disk = disk_version(path).ok().flatten();
            return Err(conflict(
                path,
                Some(disk.unwrap_or_else(|| stat_version(meta))),
            ));
        }
        (None, None) => {}
        (Some(expected), _) => {
            let disk = disk_version(path)?;
            if disk.as_deref() != Some(expected) {
                return Err(conflict(path, disk));
            }
        }
    }
    let Some(dir) = path.parent() else {
        return Err(not_a_file(path));
    };
    if let Some(meta) = &existing {
        if !meta.is_file() {
            return Err(not_a_file(path));
        }
        let c = CString::new(path.as_os_str().as_bytes()).map_err(|_| not_a_file(path))?;
        // SAFETY: NUL로 끝나는 C 문자열이다.
        if unsafe { libc::access(c.as_ptr(), libc::W_OK) } != 0 {
            return Err(AppError::new(
                IO,
                format!("쓰기 권한이 없는 파일이다: {}", path.display()),
            )
            .with_text("fs.no-permission", [("path", path.display().to_string())]));
        }
    }
    let (temp, mut file) = create_temp(dir)?;
    let mut in_place = false;
    let mut put = || -> AppResult<()> {
        if let Some(meta) = &existing
            && !copy_metadata(path, meta, &file)?
        {
            in_place = true;
            return Ok(());
        }
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        if expected.is_some() {
            std::fs::rename(&temp, path)?;
            return Ok(());
        }
        match rename_exclusive(&temp, path) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let disk = disk_version(path).ok().flatten();
                let meta = std::fs::symlink_metadata(path)?;
                Err(conflict(
                    path,
                    Some(disk.unwrap_or_else(|| stat_version(&meta))),
                ))
            }
            r => Ok(r?),
        }
    };
    let result = put();
    if result.is_err() || in_place {
        // 이 저장이 만든 임시 파일만 지운다.
        let _ = std::fs::remove_file(&temp);
    }
    result?;
    if in_place {
        write_in_place(path, content)?;
    }
    Ok(version_of(content.as_bytes()))
}

fn exists_error(path: &Path) -> AppError {
    AppError::new(INVALID, format!("이미 있다: {}", path.display()))
        .with_text("fs.exists", [("path", path.display().to_string())])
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

/// 대소문자만 바꾸는 이름 바꾸기인지: 이름이 대소문자만 다르고, 같은 폴더의 같은 항목으로 보이며, 받을 이름이 폴더에 따로
/// 적힌 항목이 아니어야 한다(대소문자를 가리는 볼륨에서 a·A가 같은 파일의 하드 링크면 둘은 별개 항목이다).
pub(super) fn is_case_change(from: &OsStr, to: &OsStr, same_entry: bool, to_listed: bool) -> bool {
    from != to
        && from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase()
        && same_entry
        && !to_listed
}

fn case_change(from: &Path, to: &Path) -> bool {
    let (Some(a), Some(b)) = (from.file_name(), to.file_name()) else {
        return false;
    };
    let same_entry = from.parent() == to.parent()
        && matches!(
            (std::fs::symlink_metadata(from), std::fs::symlink_metadata(to)),
            (Ok(x), Ok(y)) if x.dev() == y.dev() && x.ino() == y.ino()
        );
    if !is_case_change(a, b, same_entry, false) {
        return false;
    }
    let listed = to.parent().is_some_and(|dir| {
        std::fs::read_dir(dir).is_ok_and(|items| items.flatten().any(|i| i.file_name() == b))
    });
    is_case_change(a, b, same_entry, listed)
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

/// 항목 하나를 `to`로 복사한다. 폴더는 안까지, 링크는 링크 그대로 복사한다.
fn copy_entry(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        std::os::unix::fs::symlink(std::fs::read_link(from)?, to)
    } else if meta.is_dir() {
        std::fs::create_dir(to)?;
        std::fs::set_permissions(to, meta.permissions())?;
        for item in std::fs::read_dir(from)? {
            let item = item?;
            copy_entry(&item.path(), &to.join(item.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// `dir`에 놓을 것과 받을 자리. 원래 자리(`dir`)에 다시 놓은 항목은 건너뛰고, 폴더를 자기 안으로는 놓지 않는다(`invalid`). 같은
/// 이름이 있으면 `replace`가 아닐 때 `invalid`(`data.reason: 'exists'`, `data.names`)로 거절한다. 놓을 것끼리 이름이 같으면
/// 하나가 다른 하나를 덮으므로 늘 거절한다.
fn plan_into(sources: &[PathBuf], dir: &Path, replace: bool) -> AppResult<Vec<(PathBuf, PathBuf)>> {
    if !std::fs::metadata(dir)?.is_dir() {
        return Err(
            AppError::new(INVALID, format!("폴더가 아니다: {}", dir.display()))
                .with_text("fs.not-folder", [("path", dir.display().to_string())]),
        );
    }
    let mut plan: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut taken = Vec::new();
    for from in sources {
        std::fs::symlink_metadata(from)?;
        let Some(name) = from.file_name() else {
            return Err(AppError::new(
                INVALID,
                format!("이름이 없다: {}", from.display()),
            ));
        };
        if from.parent() == Some(dir) {
            continue;
        }
        if dir.starts_with(from) {
            return Err(AppError::new(
                INVALID,
                format!("폴더를 자기 안에 넣을 수 없다: {}", from.display()),
            )
            .with_text("fs.inside-itself", [("path", from.display().to_string())])
            .with_data(json!({ "reason": "inside" })));
        }
        let to = dir.join(name);
        // 받을 자리의 폴더가 놓을 것을 품고 있으면(`a/x/x`를 `a`에) 바꾸면서 놓을 것까지 치운다.
        if from.starts_with(&to) {
            return Err(AppError::new(
                INVALID,
                format!("같은 이름의 폴더 안에 있는 항목이다: {}", from.display()),
            )
            .with_text("fs.inside-itself", [("path", from.display().to_string())])
            .with_data(json!({ "reason": "inside" })));
        }
        // macOS의 기본 볼륨은 대소문자를 가리지 않는다.
        let same =
            |p: &Path| p.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
        if plan.iter().any(|(_, p)| same(p)) {
            return Err(AppError::new(
                INVALID,
                format!("이름이 같은 항목이 둘 이상이다: {}", name.to_string_lossy()),
            )
            .with_text(
                "fs.duplicate",
                [("name", name.to_string_lossy().into_owned())],
            )
            .with_data(json!({ "reason": "duplicate" })));
        }
        if std::fs::symlink_metadata(&to).is_ok() {
            taken.push(name.to_string_lossy().into_owned());
        }
        plan.push((from.clone(), to));
    }
    if !taken.is_empty() && !replace {
        return Err(AppError::new(
            INVALID,
            format!("이미 같은 이름이 있다: {}", taken.join(", ")),
        )
        .with_text("fs.exists", [("path", taken.join(", "))])
        .with_data(json!({ "reason": "exists", "names": taken })));
    }
    Ok(plan)
}

/// 항목들을 폴더 `dir`로 복사한다(파일 트리에 놓기, spec/02 6.3절). `replace`면 있던 것을 휴지통으로 옮긴 뒤 복사한다. 거절할
/// 것이 있으면 아무것도 복사하지 않는다(plan_into). 복사한 경로를 돌려준다.
pub fn copy_into(sources: &[PathBuf], dir: &Path, replace: bool) -> AppResult<Vec<PathBuf>> {
    let mut done = Vec::new();
    for (from, to) in plan_into(sources, dir, replace)? {
        if std::fs::symlink_metadata(&to).is_ok() {
            trash(&to)?;
        }
        copy_entry(&from, &to)?;
        done.push(to);
    }
    Ok(done)
}

/// 항목 하나를 옮긴다. 받을 자리에 있던 것은 휴지통으로 간다. 볼륨이 다르면 복사를 마친 뒤 원본을 휴지통에 넣는다.
fn move_entry(from: &Path, to: &Path) -> AppResult<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        trash(to)?;
    }
    match rename_exclusive(from, to) {
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            copy_entry(from, to)?;
            trash(from)
        }
        r => Ok(r?),
    }
}

/// 항목들을 폴더 `dir`로 옮긴다(spec/02 6.3절). 거절할 것이 있으면 아무것도 옮기지 않는다(plan_into). 옮긴 원래 경로들과, 도중에
/// 멈췄으면 그 오류를 돌려준다.
pub fn move_into(
    sources: &[PathBuf],
    dir: &Path,
    replace: bool,
) -> AppResult<(Vec<PathBuf>, Option<AppError>)> {
    let mut done = Vec::new();
    for (from, to) in plan_into(sources, dir, replace)? {
        if let Err(e) = move_entry(&from, &to) {
            return Ok((done, Some(e)));
        }
        done.push(from);
    }
    Ok((done, None))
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
        .map_err(|e| AppError::external(IO, e.to_string()))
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
