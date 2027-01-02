//! 파일 바꾸기와 파일의 정체(spec/03 15.7절).

use std::ffi::OsString;
use std::fs::{File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

/// 새 파일의 접근 권한.
#[derive(Clone, Debug)]
pub enum Access {
    /// 운영체제의 기본값.
    Normal,
    /// 이 계정만. Windows는 사용자 폴더가 물려주는 접근 목록이 이미 그렇다.
    Private,
    /// 이 권한 그대로(있던 파일을 다시 쓸 때).
    Like(Permissions),
}

/// `from`을 `to`로 옮긴다. 있던 `to`는 바뀐다. Windows에서 다른 프로그램이 잡고 있으면 5초까지 다시 해 본다(그동안 이 스레드가
/// 멈춘다).
pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    imp::replace(from, to)
}

/// 같은 폴더의 임시 파일에 다 쓰고 디스크에 내린 뒤 `path`로 바꾼다. 실패하면 있던 파일은 그대로다. 부모 폴더가 없으면 실패다.
pub fn write_atomic(path: &Path, bytes: &[u8], access: Access) -> io::Result<()> {
    let (temp, mut file) = create_temp(path, &access)?;
    let result = (|| {
        file.write_all(bytes)?;
        if let Access::Like(permissions) = access {
            file.set_permissions(permissions)?;
        }
        file.sync_all()?;
        // 우리가 연 손잡이가 바꾸기를 막지 않게 먼저 닫는다.
        drop(file);
        replace(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// 임시 이름이 겹칠 때 다시 시도하는 상한.
const TEMP_ATTEMPTS: u32 = 100;

/// `path` 옆에 임시 파일을 새로 만든다. 이름은 `<파일>.<pid>.<ms>.tmp`다 — 감시기는 `.tmp`로 끝나는 이름을 건너뛴다. 같은 이름이
/// 이미 있거나 지워지는 중이면(같은 밀리초의 다른 쓰기) 밀리초를 올린다. 그래서 같은 대상에 동시에 써도 임시 파일을 같이 쓰지 않는다.
pub fn create_temp(path: &Path, access: &Access) -> io::Result<(PathBuf, File)> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    create_temp_at(path, now.map_or(0, |d| d.as_millis()), access)
}

/// `create_temp`의 본체. 시작 밀리초를 받아 시험이 시각과 무관하게 고정할 수 있다.
fn create_temp_at(path: &Path, mut ms: u128, access: &Access) -> io::Result<(PathBuf, File)> {
    let name = path.file_name().map(OsString::from).unwrap_or_default();
    let mut refused = None;
    for _ in 0..TEMP_ATTEMPTS {
        let mut temp = name.clone();
        temp.push(format!(".{}.{ms}.tmp", std::process::id()));
        let temp = path.with_file_name(temp);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        match access {
            Access::Normal => {}
            Access::Private => {
                private(&mut options);
            }
            // 다 쓴 뒤에야 권한을 맞추면 쓰는 동안 원본보다 넓게 읽힌다.
            Access::Like(permissions) => imp::like(&mut options, permissions),
        }
        match options.open(&temp) {
            Ok(file) => return Ok((temp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => ms += 1,
            Err(e) if imp::maybe_leaving(&e) => {
                ms += 1;
                refused = Some(e);
            }
            Err(e) => return Err(e),
        }
    }
    // 이름을 바꿔도 거부되면 쓸 수 없는 폴더다.
    Err(refused.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "임시 파일 이름을 {TEMP_ATTEMPTS}번 시도해도 모두 이미 있다: {}",
                path.display()
            ),
        )
    }))
}

/// 새로 만들 파일을 이 계정만 읽고 쓰게 한다.
pub fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    imp::private(options)
}

/// 이 계정만 드나드는 폴더를 만든다(부모까지). 이미 있으면 권한을 맞춘다.
pub fn private_dir(path: &Path) -> io::Result<()> {
    imp::private_dir(path)
}

/// 이름과 무관한 파일의 정체. 이름을 바꾸거나 같은 볼륨 안에서 옮겨도 그대로다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileId {
    pub volume: u64,
    pub file: u128,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    pub id: FileId,
    /// 내용이나 속성이 마지막으로 바뀐 시각(1970년부터의 ns). 프로그램이 되돌릴 수 있는 수정 시각과 다르다.
    pub changed_ns: i128,
    /// 만든 시각(1970년부터의 ns).
    pub created_ns: i128,
}

/// 링크를 따라간 파일이나 폴더의 정체와 시각.
pub fn stat(path: &Path) -> io::Result<Stat> {
    imp::stat(path)
}

/// 링크 `from`과 같은 곳을 가리키는 링크를 `to`에 만든다. 가리키는 곳은 보지 않는다.
pub fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    imp::copy_link(from, to)
}

/// 운영체제의 휴지통으로 옮긴다. 링크는 링크 자신을 옮긴다.
pub fn trash(path: &Path) -> io::Result<()> {
    imp::trash(path).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함(재검토 2-1): 임시 이름 충돌이 계속되면 밀리초만 올리며 끝없이 돈다. 상한 뒤에는 오류여야 한다.
    // 시작 밀리초를 고정해 시각과 무관하게 충돌 파일을 정확히 상한만큼(경계 둘: 99개면 성공, 100개면 실패) 만든다.
    #[test]
    fn temp_name_collisions_give_up_after_a_limit() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("busy.txt");
        let temp_of = |ms: u128| {
            dir.path()
                .join(format!("busy.txt.{}.{ms}.tmp", std::process::id()))
        };
        let start = 1_000_000;
        for ms in start..start + u128::from(TEMP_ATTEMPTS) - 1 {
            std::fs::write(temp_of(ms), "x").unwrap();
        }
        let (got, _file) = create_temp_at(&target, start, &Access::Normal).unwrap();
        assert_eq!(got, temp_of(start + 99));
        let e = create_temp_at(&target, start, &Access::Normal).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert!(!target.exists());
    }
}
