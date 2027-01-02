/// 초를 현지 시각으로 푼다. 풀지 못하면 없다.
pub fn local(seconds: i64) -> Option<libc::tm> {
    let mut tm = std::mem::MaybeUninit::uninit();
    // SAFETY: localtime_r는 성공하면 넘긴 tm을 채우고 공유 버퍼를 쓰지 않는다. null이 아니면 채운 것이다.
    unsafe {
        let filled = !libc::localtime_r(&seconds, tm.as_mut_ptr()).is_null();
        filled.then(|| tm.assume_init())
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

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
}
