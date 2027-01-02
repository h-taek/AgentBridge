//! 7일 넘은 `replay.log` 정리(spec/02 5.5절). core가 뜰 때 한 번, 소켓을 연 뒤 따로 돈다.
//!
//! 주인: B3-2. 대상은 `workspaces/*/sessions/*/replay.log`(세션 명부에 없는 폴더 포함)이고 도는 세션의 기록은 뺀다.
//! 도는 세션인지는 세션마다 그때 본다(정리 도중 이어 연 세션의 기록을 지우지 않게). 워크스페이스·sessions·세션 폴더 자리의
//! 심링크는 따라가지 않는다. 결과(지운 수·용량·실패 경로)는 core 로그에만 남긴다. 정리 중 이미 사라진 파일은 실패로 세지
//! 않는다.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::core::Core;
use crate::registry::Registry;

pub const RETENTION: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SweepResult {
    pub removed: u32,
    pub bytes: u64,
    pub failed: Vec<PathBuf>,
}

fn names(dir: &Path, failed: &mut Vec<PathBuf>) -> Vec<String> {
    match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => vec![],
        Err(_) => {
            failed.push(dir.to_path_buf());
            vec![]
        }
    }
}

/// 심링크가 아닌 폴더인가.
fn real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// 수정 시각이 `now`보다 7일 넘게 앞선 기록을 지운다. `running(세션 id)`이 참인 세션은 건너뛴다(세션마다 부른다).
pub fn sweep(
    workspaces_dir: &Path,
    now: SystemTime,
    running: impl Fn(&str) -> bool,
) -> SweepResult {
    let mut r = SweepResult::default();
    for ws in names(workspaces_dir, &mut r.failed) {
        let ws_dir = workspaces_dir.join(&ws);
        let sessions = ws_dir.join("sessions");
        if !real_dir(&ws_dir) || !real_dir(&sessions) {
            continue;
        }
        for sid in names(&sessions, &mut r.failed) {
            if !real_dir(&sessions.join(&sid)) || running(&sid) {
                continue;
            }
            let log = sessions.join(&sid).join("replay.log");
            let meta = match std::fs::symlink_metadata(&log) {
                Ok(m) => m,
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                    continue;
                }
                Err(_) => {
                    r.failed.push(log);
                    continue;
                }
            };
            let old = meta
                .modified()
                .ok()
                .and_then(|m| now.duration_since(m).ok())
                .is_some_and(|age| age > RETENTION);
            if !old || !meta.is_file() {
                continue;
            }
            match std::fs::remove_file(&log) {
                Ok(()) => {
                    r.removed += 1;
                    r.bytes += meta.len();
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(_) => r.failed.push(log),
            }
        }
    }
    r
}

pub fn register(r: &mut Registry) {
    r.on_startup(|core: Core| async move {
        if core.readonly_reason().is_some() {
            return Ok(());
        }
        let dir = core.paths().workspaces_dir();
        let running = core.running_sessions();
        tokio::task::spawn_blocking(move || {
            let r = sweep(&dir, SystemTime::now(), |sid| {
                running.list().iter().any(|s| s.session_id == sid)
            });
            if r.removed > 0 || !r.failed.is_empty() {
                tracing::info!(
                    removed = r.removed,
                    bytes = r.bytes,
                    failed = ?r.failed,
                    "7일 넘은 화면 기록을 정리했다"
                );
            }
        });
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 7일 안의 기록이나 도는 세션의 기록을 지우거나, 화면 기록 아닌 파일까지 지운다. 세션 명부에 없는 폴더의
    // 기록을 남긴다.
    #[test]
    fn removes_only_old_unowned_replay_logs() {
        let root = tempfile::tempdir().unwrap();
        let ws = root.path().join("w1").join("sessions");
        let now = SystemTime::now();
        let old = now - RETENTION - Duration::from_secs(60);
        let mk = |sid: &str, at: SystemTime| {
            let d = ws.join(sid);
            std::fs::create_dir_all(&d).unwrap();
            let f = d.join("replay.log");
            std::fs::write(&f, b"12345").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&f)
                .unwrap()
                .set_modified(at)
                .unwrap();
            std::fs::write(d.join("turns.jsonl"), b"x").unwrap();
            std::fs::File::options()
                .write(true)
                .open(d.join("turns.jsonl"))
                .unwrap()
                .set_modified(old)
                .unwrap();
            f
        };
        let gone = mk("old", old);
        let kept_recent = mk("recent", now - RETENTION + Duration::from_secs(60));
        let kept_running = mk("running", old);
        let r = sweep(root.path(), now, |s| s == "running");
        assert_eq!((r.removed, r.bytes, r.failed.len()), (1, 5, 0));
        assert!(!gone.exists());
        assert!(kept_recent.exists() && kept_running.exists());
        assert!(
            ws.join("old").join("turns.jsonl").exists(),
            "화면 기록 외 파일은 지우지 않는다"
        );
    }

    // 잡는 결함: 워크스페이스·sessions·세션 폴더 자리에 놓인 심링크를 따라가 저장소 밖의 `replay.log`를 지운다.
    #[test]
    fn symlinked_folders_are_not_followed() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let old = SystemTime::now() - RETENTION - Duration::from_secs(60);
        let log_in = |d: &Path| {
            std::fs::create_dir_all(d).unwrap();
            let f = d.join("replay.log");
            std::fs::write(&f, b"x").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&f)
                .unwrap()
                .set_modified(old)
                .unwrap();
            f
        };
        // 1) 워크스페이스 폴더가 심링크 2) sessions가 심링크 3) 세션 폴더가 심링크
        let a = log_in(&outside.path().join("wa/sessions/s1"));
        ergane_platform::testing::symlink(outside.path().join("wa"), root.path().join("wa"))
            .unwrap();
        let b = log_in(&outside.path().join("sb/s2"));
        std::fs::create_dir_all(root.path().join("wb")).unwrap();
        ergane_platform::testing::symlink(
            outside.path().join("sb"),
            root.path().join("wb/sessions"),
        )
        .unwrap();
        let c = log_in(&outside.path().join("s3"));
        std::fs::create_dir_all(root.path().join("wc/sessions")).unwrap();
        ergane_platform::testing::symlink(
            outside.path().join("s3"),
            root.path().join("wc/sessions/s3"),
        )
        .unwrap();
        let r = sweep(root.path(), SystemTime::now(), |_| false);
        assert_eq!(r.removed, 0);
        assert!(a.exists() && b.exists() && c.exists());
    }
}
