//! 내보낸 파일 감시(spec/02 5.4절·spec/03 3.10절). TS `viewerWatch`와 같은 규칙.
//!
//! 감시 대상은 서버가 내보낸 파일 집합이다. 파일마다 감시자를 달지 않고 상위 폴더마다 하나를 단다(폴더는 파일이
//! rename으로 갈려도 남는다). 알림 이벤트마다 대상 파일의 (수정 시각, 크기)를 다시 보고, 바뀐 것만 통과시킨다.
//! 이웃 파일과 `.tmp`는 대상이 아니라 무시한다. 여러 변화는 120ms 묶어 한 번 알린다.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc::UnboundedSender;

struct Inner {
    /// 감시 대상 파일(실제 경로) → 마지막으로 본 상태.
    seen: HashMap<PathBuf, String>,
    dirs: HashSet<PathBuf>,
    tx: Option<UnboundedSender<()>>,
    closed: bool,
}

pub struct FileWatch {
    inner: Arc<Mutex<Inner>>,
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
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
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

    /// 감시 대상을 이 목록으로 더한다(이미 있는 것은 그대로). 폴더마다 감시자를 한 번 단다.
    pub fn update(&self, files: &[PathBuf]) {
        let mut new_dirs = Vec::new();
        {
            let mut g = self.inner.lock().expect("watch");
            if g.closed {
                return;
            }
            for f in files {
                let key = real_key(f);
                if !g.seen.contains_key(&key) {
                    let s = sig(&key);
                    g.seen.insert(key.clone(), s);
                }
                if let Some(dir) = key.parent().map(Path::to_path_buf)
                    && g.dirs.insert(dir.clone())
                {
                    new_dirs.push(dir);
                }
            }
        }
        // 감시자 호출은 상태 잠금 밖에서 한다(플랫폼 감시가 콜백 스레드를 기다릴 수 있다).
        if new_dirs.is_empty() {
            return;
        }
        if let Some(w) = self.watcher.lock().expect("watcher").as_mut() {
            for d in new_dirs {
                if let Err(e) = w.watch(&d, RecursiveMode::NonRecursive) {
                    tracing::warn!("뷰어 폴더 감시 실패 {}: {e}", d.display());
                }
            }
        }
    }

    /// 감시를 끝낸다. 이 뒤로 알림이 나가지 않는다.
    pub fn close(&self) {
        {
            let mut g = self.inner.lock().expect("watch");
            g.closed = true;
            g.tx = None;
            g.seen.clear();
        }
        let taken = self.watcher.lock().expect("watcher").take();
        drop(taken);
    }

    pub fn is_closed(&self) -> bool {
        self.inner.lock().expect("watch").closed
    }
}
