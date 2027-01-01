//! 원자 쓰기(spec/03 6.2절): `<파일>.<pid>.<ms>.tmp`에 쓴 뒤 rename한다. 감시기는 `.tmp`로 끝나는 이름을 건너뛴다. 저장 파일과 화면에
//! 쓰는 시각도 여기 있다.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ergane_platform::fs::{Access, create_temp};
use time::{Date, OffsetDateTime, PrimitiveDateTime, Time};

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

/// 같은 폴더의 임시 파일에 쓰고 fsync한 뒤 대상 이름으로 바꾼다. 부모 폴더가 없으면 만든다.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write(path, bytes, Access::Normal)
}

/// 하니스 쪽 파일(설정·훅·스킬·신뢰 기록)을 다시 쓴다(spec/03 6.2절). `atomic_write`와 같되 기존 파일의 권한을 임시 파일에
/// 옮기고(`~/.codex/config.toml`의 0600이 0644가 되지 않게), `path`가 심링크면(dotfiles) 링크는 두고 그 대상 파일을 같은 방식으로 바꾼다.
pub fn atomic_write_preserving(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let target = resolve_symlinks(path)?;
    let access = match std::fs::metadata(&target) {
        Ok(meta) => Access::Like(meta.permissions()),
        Err(_) => Access::Normal,
    };
    write(&target, bytes, access)
}

/// 심링크를 끝까지 따라간 경로. 가리키는 곳이 아직 없는 링크도 그 자리를 돌려준다. 고리는 오류다.
fn resolve_symlinks(path: &Path) -> std::io::Result<PathBuf> {
    let mut cur = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => {
                let link = std::fs::read_link(&cur)?;
                cur = match cur.parent() {
                    Some(parent) => parent.join(link),
                    None => link,
                };
            }
            _ => return Ok(cur),
        }
    }
    Err(std::io::Error::other(format!(
        "심링크가 너무 깊거나 고리다: {}",
        path.display()
    )))
}

fn write(path: &Path, bytes: &[u8], access: Access) -> std::io::Result<()> {
    create_parent(path)?;
    ergane_platform::fs::write_atomic(path, bytes, access)
}

fn create_parent(path: &Path) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("부모 폴더가 없는 경로다"))?;
    std::fs::create_dir_all(parent)
}

/// 파일이 없을 때만 만든다(배타 생성). 임시 파일을 다 쓴 뒤 `link`로 붙이므로 반쯤 쓴 파일이 보이지 않는다.
/// 이미 있으면 거짓.
pub fn exclusive_write(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    create_parent(path)?;
    let (tmp, mut f) = create_temp(path, &Access::Normal)?;
    let result = (|| {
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

/// 1970년부터의 초를 이 기기의 현지 시각으로. 시간대를 모르면 UTC다.
pub fn local_time(seconds: i64) -> PrimitiveDateTime {
    let utc = OffsetDateTime::from_unix_timestamp(seconds).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    imp::local(seconds)
        .and_then(|tm| {
            let part = |n| u8::try_from(n).ok();
            let month = part(tm.tm_mon + 1)?.try_into().ok()?;
            let date = Date::from_calendar_date(tm.tm_year + 1900, month, part(tm.tm_mday)?);
            // 윤초는 60초로 온다.
            let time = Time::from_hms(
                part(tm.tm_hour)?,
                part(tm.tm_min)?,
                part(tm.tm_sec)?.min(59),
            );
            Some(PrimitiveDateTime::new(date.ok()?, time.ok()?))
        })
        .unwrap_or(PrimitiveDateTime::new(utc.date(), utc.time()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 임시 파일+rename이 기존 권한을 잃어 ~/.codex/config.toml(0600)이 0644로 풀린다.
    #[test]
    fn preserving_write_keeps_existing_mode() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("config.toml");
        std::fs::write(&f, "old").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        atomic_write_preserving(&f, b"new").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        let mode = std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // 잡는 결함(F2-1): 임시 파일을 기본 모드(0644)로 만들어 내용을 쓴 뒤에야 권한을 옮겨, 원본이 0600이어도 쓰는 동안 남이 읽을 수 있다.
    // 기존 시험은 다 쓴 뒤의 최종 모드만 봐서 못 잡는다. 기대값: 쓰는 동안 보이는 임시 파일의 모드가 늘 원본의 0600이다.
    // 큰 내용을 쓰는 동안 다른 스레드가 임시 파일 모드를 계속 읽는다.
    #[test]
    fn preserving_write_never_shows_a_wider_mode_while_writing() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("config.toml");
        std::fs::write(&f, "old").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let watcher = {
            let (dir, done) = (d.path().to_path_buf(), done.clone());
            std::thread::spawn(move || {
                let mut seen = std::collections::BTreeSet::new();
                while !done.load(std::sync::atomic::Ordering::SeqCst) {
                    for e in std::fs::read_dir(&dir).unwrap().flatten() {
                        if is_tmp_name(&e.file_name())
                            && let Ok(m) = e.metadata()
                        {
                            seen.insert(m.permissions().mode() & 0o777);
                        }
                    }
                }
                seen
            })
        };
        atomic_write_preserving(&f, &vec![b'x'; 128 * 1024 * 1024]).unwrap();
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        let seen = watcher.join().unwrap();
        assert!(!seen.is_empty(), "쓰는 동안 임시 파일을 한 번도 못 봤다");
        assert_eq!(
            seen,
            [0o600].into(),
            "임시 파일 모드(십진수, 0o600은 384): {seen:?}"
        );
    }

    // 잡는 결함: 심링크(dotfiles)된 설정 파일을 다시 쓰면 링크가 일반 파일로 바뀌어 dotfiles 쪽 원본은 그대로 남는다.
    #[test]
    fn preserving_write_follows_symlink_and_keeps_link_and_mode() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let dots = d.path().join("dotfiles");
        std::fs::create_dir(&dots).unwrap();
        let real = dots.join("hooks.json");
        std::fs::write(&real, "old").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        let home = d.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let link = home.join("hooks.json");
        std::os::unix::fs::symlink("../dotfiles/hooks.json", &link).unwrap();

        atomic_write_preserving(&link, b"new").unwrap();

        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "링크는 그대로"
        );
        assert_eq!(std::fs::read(&real).unwrap(), b"new");
        let mode = std::fs::metadata(&real).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let tmp_left = std::fs::read_dir(&dots)
            .unwrap()
            .flatten()
            .any(|e| is_tmp_name(&e.file_name()));
        assert!(!tmp_left);
    }

    // 잡는 결함(검토 2-1): 같은 대상에 동시에 쓰면 같은 임시 파일을 같이 열어 한쪽 rename이 실패하거나 내용이 섞인다.
    #[test]
    fn concurrent_writes_to_same_target_all_succeed_whole() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("same.txt");
        let n = 16;
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(n));
        let payloads: Vec<Vec<u8>> = (0..n).map(|i| vec![b'a' + i as u8; 200_000]).collect();
        let handles: Vec<_> = payloads
            .iter()
            .cloned()
            .map(|p| {
                let (t, b) = (target.clone(), barrier.clone());
                std::thread::spawn(move || {
                    b.wait();
                    atomic_write(&t, &p)
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap().expect("모든 쓰기가 성공해야 한다");
        }
        let got = std::fs::read(&target).unwrap();
        assert!(
            payloads.contains(&got),
            "한 쓰기의 내용이 통째로 남아야 한다"
        );
        let leftovers: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .filter(|e| is_tmp_name(&e.file_name()))
            .collect();
        assert!(leftovers.is_empty(), "임시 파일이 남지 않는다");
    }

    // 잡는 결함: 배타 생성이 같은 밀리초의 다른 호출과 임시 이름이 겹쳐 실패한다.
    #[test]
    fn exclusive_write_has_one_winner_without_errors() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("once.txt");
        let n = 16;
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(n));
        let handles: Vec<_> = (0..n)
            .map(|i| {
                let (t, b) = (target.clone(), barrier.clone());
                std::thread::spawn(move || {
                    b.wait();
                    exclusive_write(&t, format!("{i}").as_bytes())
                })
            })
            .collect();
        let wins: usize = handles
            .into_iter()
            .map(|h| h.join().unwrap().expect("오류 없이 이기거나 진다") as usize)
            .sum();
        assert_eq!(wins, 1);
    }
}
