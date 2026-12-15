//! 원자 쓰기(spec/03 6.2절): `<파일>.<pid>.<ms>.tmp`에 쓴 뒤 rename한다. 감시기는 `.tmp`로 끝나는 이름을 건너뛴다.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 같은 폴더의 임시 파일에 쓰고 fsync한 뒤 대상 이름으로 바꾼다. 부모 폴더가 없으면 만든다.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("부모 폴더가 없는 경로다"))?;
    std::fs::create_dir_all(parent)?;
    let tmp = tmp_path(path);
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// 파일이 없을 때만 만든다(배타 생성). 임시 파일을 다 쓴 뒤 `link`로 붙이므로 반쯤 쓴 파일이 보이지 않는다.
/// 이미 있으면 거짓.
pub fn exclusive_write(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("부모 폴더가 없는 경로다"))?;
    std::fs::create_dir_all(parent)?;
    let tmp = tmp_path(path);
    let result = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        match std::fs::hard_link(&tmp, path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e),
        }
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

fn tmp_path(path: &Path) -> PathBuf {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(format!(".{}.{}.tmp", std::process::id(), ms));
    path.with_file_name(name)
}

/// 감시기가 건너뛸 임시 파일 이름인가.
pub fn is_tmp_name(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().ends_with(".tmp")
}

/// 지금 시각의 ISO 8601(UTC, 밀리초) 문자열. 저장 파일의 시각 칸이 모두 이 모양이다.
pub fn now_iso() -> String {
    iso_from(SystemTime::now())
}

pub fn iso_from(t: SystemTime) -> String {
    let dt = time::OffsetDateTime::from(t);
    let fmt = time::macros::format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z"
    );
    dt.format(&fmt).unwrap_or_default()
}
