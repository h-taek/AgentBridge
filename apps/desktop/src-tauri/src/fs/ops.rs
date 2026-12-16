//! 파일 동작. 허용 판정(access.rs)을 마친 경로만 받는다.

use std::hash::Hasher;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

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
        let is_symlink = item.file_type().map(|t| t.is_symlink()).unwrap_or(false);
        // 링크는 따라간 결과로 폴더인지 본다(끊긴 링크는 파일로 보인다).
        let is_dir = std::fs::metadata(&path)
            .map(|m| m.is_dir())
            .unwrap_or(false);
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
    // FIFO를 열어도 기다리지 않게 막지 않고 연다(종류는 연 핸들에서 본다).
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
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

/// `expected`가 있으면 디스크 버전이 같을 때만 쓴다(다르면 `conflict { diskVersion }`, 덮어쓰지 않는다). 제자리에 쓴다
/// (링크·권한이 그대로 남는다).
pub fn write(path: &Path, content: &str, expected: Option<&str>) -> AppResult<String> {
    if let Some(expected) = expected {
        let disk = disk_version(path)?;
        if disk.as_deref() != Some(expected) {
            return Err(AppError::new(
                CONFLICT,
                format!("마지막으로 읽은 뒤 파일이 바뀌었다: {}", path.display()),
            )
            .with_data(json!({ "diskVersion": disk })));
        }
    }
    if std::fs::metadata(path).is_ok_and(|m| !m.is_file()) {
        return Err(not_a_file(path));
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    file.write_all(content.as_bytes())?;
    file.flush()?;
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

fn same_entry(a: &Path, b: &Path) -> bool {
    match (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// 이름을 바꾼다. 받을 이름이 이미 있으면 거절한다(대소문자만 바꾸는 같은 항목은 된다).
pub fn rename(from: &Path, to: &Path) -> AppResult<()> {
    std::fs::symlink_metadata(from)?;
    if std::fs::symlink_metadata(to).is_ok() && !same_entry(from, to) {
        return Err(exists_error(to));
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(from, to)?;
    Ok(())
}

pub fn trash(path: &Path) -> AppResult<()> {
    std::fs::symlink_metadata(path)?;
    trash::delete(path).map_err(|e| AppError::new(IO, e.to_string()))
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
