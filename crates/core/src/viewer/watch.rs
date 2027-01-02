//! 내보낸 파일 감시(spec/02 5.4절·spec/03 3.10절). TS `viewerWatch`와 같은 규칙.
//!
//! 감시 대상은 서버가 내보낸 파일 집합이다. 파일마다 감시자를 달지 않고 상위 폴더마다 하나를 단다(폴더는 파일이
//! rename으로 갈려도 남는다). 알림 이벤트마다 대상 파일의 (수정 시각, 크기)를 다시 보고, 바뀐 것만 통과시킨다.
//! 이웃 파일과 `.tmp`는 대상이 아니라 무시한다. 여러 변화는 120ms 묶어 한 번 알린다.
//!
//! 감시 집합은 현재 페이지 기준이다. `set_files`가 집합을 통째로 바꾸고(지난 페이지의 파일과 쓸모없는 폴더 감시는 푼다),
//! `add`는 확인된 페이지가 살아 있는 동안 내보낸 리소스를 한 개씩 더한다. 집합은 `MAX_WATCHED`개를 넘지 않는다.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc::UnboundedSender;

/// 감시 파일 수 상한. 넘으면 더하지 않고 로그를 남긴다(요청마다 자원이 쌓이는 것을 막는다).
pub const MAX_WATCHED: usize = 500;

struct Inner {
    /// 감시 대상 파일(실제 경로) → 마지막으로 본 상태.
    seen: HashMap<PathBuf, String>,
    /// 감시자를 단 폴더.
    dirs: HashSet<PathBuf>,
    tx: Option<UnboundedSender<()>>,
    closed: bool,
}

pub struct FileWatch {
    inner: Arc<Mutex<Inner>>,
    /// 감시 집합과 OS 감시를 바꾸는 작업은 이 잠금으로 직렬화한다. 콜백은 `inner`만 잡는다.
    /// 감시자를 못 걸었으면 `None`. 뷰어는 계속 산다(그 폴더의 변화만 놓친다).
    watcher: Mutex<Option<RecommendedWatcher>>,
}

fn sig(p: &Path) -> String {
    match std::fs::metadata(p) {
        Ok(m) => format!("{:?}:{}", m.modified().ok(), m.len()),
        Err(_) => "missing".to_owned(),
    }
}

fn is_tmp(p: &Path) -> bool {
    p.file_name()
        .is_some_and(|n| n.to_string_lossy().ends_with(".tmp"))
}

fn real_key(p: &Path) -> PathBuf {
    ergane_platform::path::real(p).unwrap_or_else(|_| p.to_path_buf())
}

impl FileWatch {
    /// 바뀐 파일이 있으면 `tx`로 한 번 알린다(묶기는 호출자가 한다).
    pub fn new(tx: UnboundedSender<()>) -> FileWatch {
        let inner = Arc::new(Mutex::new(Inner {
            seen: HashMap::new(),
            dirs: HashSet::new(),
            tx: Some(tx),
            closed: false,
        }));
        let cb_inner = inner.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            let mut g = cb_inner.lock().expect("watch");
            if g.closed {
                return;
            }
            let targets: Vec<PathBuf> = if ev.paths.is_empty() {
                g.seen.keys().cloned().collect()
            } else {
                ev.paths.clone()
            };
            let mut hit = false;
            for p in targets {
                if is_tmp(&p) {
                    continue;
                }
                let Some(old) = g.seen.get(&p).cloned() else {
                    continue;
                };
                let now = sig(&p);
                if now != old {
                    g.seen.insert(p, now);
                    hit = true;
                }
            }
            if hit && let Some(tx) = &g.tx {
                let _ = tx.send(());
            }
        })
        .map_err(|e| tracing::warn!("뷰어 감시자를 만들지 못했다: {e}"))
        .ok();
        FileWatch {
            inner,
            watcher: Mutex::new(watcher),
        }
    }

    /// 감시 집합을 `files`로 바꾼다. 집합에서 빠진 파일은 더 알리지 않고, 더 필요 없는 폴더 감시는 푼다.
    /// `MAX_WATCHED`를 넘는 몫은 버리고 로그를 남긴다.
    pub fn set_files(&self, files: &[PathBuf]) {
        self.replace_files(
            files,
            #[cfg(test)]
            || {},
        );
    }

    fn replace_files(&self, files: &[PathBuf], #[cfg(test)] before_os: impl FnOnce()) {
        let mut watcher = self.watcher.lock().expect("watcher");
        let (added, removed) = {
            let mut g = self.inner.lock().expect("watch");
            if g.closed {
                return;
            }
            let mut seen = HashMap::new();
            let mut dirs = HashSet::new();
            for file in files {
                if seen.len() >= MAX_WATCHED {
                    tracing::warn!(
                        "뷰어 감시 상한 {MAX_WATCHED}개에 닿아 나머지는 감시하지 않는다"
                    );
                    break;
                }
                let key = real_key(file);
                if let Some(d) = key.parent() {
                    dirs.insert(d.to_path_buf());
                }
                seen.entry(key.clone())
                    .or_insert_with(|| g.seen.remove(&key).unwrap_or_else(|| sig(&key)));
            }
            let added: Vec<PathBuf> = dirs.difference(&g.dirs).cloned().collect();
            let removed: Vec<PathBuf> = g.dirs.difference(&dirs).cloned().collect();
            g.seen = seen;
            g.dirs = dirs;
            (added, removed)
        };
        #[cfg(test)]
        before_os();
        // 감시자 호출은 상태 잠금 밖에서 한다(플랫폼 감시가 콜백 스레드를 기다릴 수 있다).
        if let Some(w) = watcher.as_mut() {
            for d in added {
                if let Err(e) = w.watch(&d, RecursiveMode::NonRecursive) {
                    tracing::warn!("뷰어 폴더 감시 실패 {}: {e}", d.display());
                }
            }
            for d in removed {
                let _ = w.unwatch(&d);
            }
        }
    }

    /// 파일 하나를 감시 집합에 더한다. 이미 있으면 그대로이고, 상한에 닿았으면 더하지 않는다.
    pub fn add(&self, file: &Path) {
        let key = real_key(file);
        let mut watcher = self.watcher.lock().expect("watcher");
        let new_dir = {
            let mut g = self.inner.lock().expect("watch");
            if g.closed || g.seen.contains_key(&key) {
                return;
            }
            if g.seen.len() >= MAX_WATCHED {
                tracing::warn!(
                    "뷰어 감시 상한 {MAX_WATCHED}개에 닿아 {} 는 감시하지 않는다",
                    key.display()
                );
                return;
            }
            let s = sig(&key);
            g.seen.insert(key.clone(), s);
            match key.parent().map(Path::to_path_buf) {
                Some(d) if g.dirs.insert(d.clone()) => Some(d),
                _ => None,
            }
        };
        if let Some(d) = new_dir
            && let Some(w) = watcher.as_mut()
            && let Err(e) = w.watch(&d, RecursiveMode::NonRecursive)
        {
            tracing::warn!("뷰어 폴더 감시 실패 {}: {e}", d.display());
        }
    }

    /// 감시를 끝낸다. 이 뒤로 알림이 나가지 않는다.
    pub fn close(&self) {
        let mut watcher = self.watcher.lock().expect("watcher");
        {
            let mut g = self.inner.lock().expect("watch");
            g.closed = true;
            g.tx = None;
            g.seen.clear();
            g.dirs.clear();
        }
        let taken = watcher.take();
        drop(taken);
    }

    pub fn is_closed(&self) -> bool {
        self.inner.lock().expect("watch").closed
    }

    /// 지금 감시 중인 파일 수(시험과 진단용).
    pub fn len(&self) -> usize {
        self.inner.lock().expect("watch").seen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readded_directory_survives_the_earlier_unwatch() {
        let root = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(root.path()).unwrap();
        let file = dir.join("late.css");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let watch = FileWatch::new(tx);
        watch.add(&file);
        let mut add_pending = true;

        watch.replace_files(&[], || {
            let can_add = watch.watcher.try_lock().is_ok();
            if can_add {
                watch.add(&file);
                add_pending = false;
            }
        });
        if add_pending {
            watch.add(&file);
        }

        assert_eq!(watch.len(), 1);
        let watcher = watch.watcher.lock().unwrap();
        let paths = watcher.as_ref().unwrap().watched_paths().unwrap();
        assert!(paths.iter().any(|entry| entry.path == dir));
    }

    #[test]
    fn replacing_watch_set_keeps_the_baseline_for_retained_files() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("same.css");
        // Use an inert watcher so an OS callback cannot consume the pending edit.
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut watch = FileWatch::new(tx);
        *watch.watcher.get_mut().unwrap() = None;
        std::fs::write(&file, "before").unwrap();
        let before = sig(&file);
        watch.add(&file);
        std::fs::write(&file, "after edit").unwrap();

        watch.set_files(std::slice::from_ref(&file));

        assert_eq!(watch.inner.lock().unwrap().seen[&real_key(&file)], before);
    }
}
