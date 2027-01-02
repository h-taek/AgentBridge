//! 기억 폴더 감시(spec/03 6.4절). 정리 스킬·편집기가 `global/` 아래 `.md`를 직접 고치면 150ms 모아 한 번 알린다.
//! core는 기억을 들고 있지 않으므로 알림(`memory.changed`)만 보내고, 화면이 다시 조회한다.

use std::path::Path;
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use crate::error::CoreError;
use crate::fsutil::is_tmp_name;

/// 마지막 변경 뒤 이만큼 조용하면 알린다.
pub const DEBOUNCE: Duration = Duration::from_millis(150);

/// 알릴 변경인가: 원자 쓰기의 임시 파일이 아닌 `.md`.
pub fn is_memory_change(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| !is_tmp_name(n) && n.to_string_lossy().ends_with(".md"))
}

/// `dir`(없으면 만든다)을 재귀로 감시하고, 변경이 멎을 때마다 `on_change`를 부른다. 돌려준 감시기를 놓으면 멈춘다.
pub fn spawn_watch(
    dir: &Path,
    on_change: impl Fn() + Send + 'static,
) -> Result<RecommendedWatcher, CoreError> {
    std::fs::create_dir_all(dir)?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res
            && ev.paths.iter().any(|p| is_memory_change(p))
        {
            let _ = tx.send(());
        }
    })
    .map_err(|e| CoreError::failed(format!("기억 폴더 감시를 걸지 못했다: {e}")))?;
    watcher
        .watch(dir, RecursiveMode::Recursive)
        .map_err(|e| CoreError::failed(format!("기억 폴더 감시를 걸지 못했다: {e}")))?;
    tokio::spawn(async move {
        while rx.recv().await.is_some() {
            loop {
                match tokio::time::timeout(DEBOUNCE, rx.recv()).await {
                    Ok(Some(())) => continue,
                    Ok(None) => return,
                    Err(_) => break,
                }
            }
            on_change();
        }
    });
    Ok(watcher)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn settle() {
        tokio::time::sleep(Duration::from_millis(600)).await;
    }

    // 잡는 결함: 정리 스킬이 기억 파일을 직접 고쳐도 화면이 모르거나, 원자 쓰기 한 번(임시 파일 + rename)과
    // 연달은 고침마다 알림이 여러 번 나간다. 하위 폴더(프로젝트 기억)의 변경을 놓친다.
    #[tokio::test]
    async fn md_changes_notify_after_quiet() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("global");
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        let _w = spawn_watch(&dir, move || {
            n2.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        settle().await;
        let docs = dir.join("projects/p-1/docs");
        std::fs::create_dir_all(&docs).unwrap();
        for i in 0..10 {
            crate::fsutil::atomic_write(&docs.join("a.md"), format!("{i}").as_bytes()).unwrap();
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        settle().await;
        // 보통 하나다. macOS가 변경을 늦게 나눠 주거나 기기가 느리면 한둘 더 나간다. 모으지 않으면 고침 수만큼 나간다.
        let told = n.load(Ordering::SeqCst);
        assert!((1..=4).contains(&told), "{told}");

        // `.md`가 아닌 파일(workspaces.json)과 임시 파일만 바뀌면 알리지 않는다.
        std::fs::write(dir.join("projects/p-1/workspaces.json"), "{}").unwrap();
        std::fs::write(docs.join("b.md.1.2.tmp"), "x").unwrap();
        settle().await;
        assert_eq!(n.load(Ordering::SeqCst), told);
    }
}
