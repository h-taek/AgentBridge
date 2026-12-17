//! 저장소의 git 디렉터리 감시(VS Code와 같다). HEAD · index · refs/ · packed-refs · MERGE_HEAD 같은 파일이 바뀌면
//! 300ms 묶어 한 번 알린다. 연결된 worktree는 자기 git 디렉터리와 공통 git 디렉터리를 둘 다 본다.
//! 작업 트리의 파일 변경은 보지 않는다(D4 파일 감시가 알린다). 다만 `work_tree`를 주면(패널이 열린 워크스페이스 뿌리 밖의
//! 폴더, 곧 격리 서브의 worktree를 볼 때) 작업 트리도 지켜본다 — `.git` 안과 `.gitignore`·`info/exclude`가 거르는 경로는 뺀다.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::{Value, json};

/// 묶는 시간.
pub const QUIET: Duration = Duration::from_millis(300);

/// 변경으로 세지 않는 git 디렉터리 안 항목(객체·기록·훅은 잡음이다, `*.lock`은 곧 바뀔 파일의 임시 자리다).
const IGNORED: [&str; 6] = ["objects", "logs", "hooks", "info", "lfs", "FETCH_HEAD"];

type Sink = Box<dyn Fn(&Value) -> bool + Send + Sync>;

/// 건 감시. 버리면 감시와 묶음 스레드가 끝난다.
pub struct Handle {
    _watchers: Vec<RecommendedWatcher>,
}

#[derive(Default, Clone)]
pub struct Sinks(Arc<Mutex<Vec<Sink>>>);

impl Sinks {
    pub fn replace(&self, sink: impl Fn(&Value) -> bool + Send + Sync + 'static) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.clear();
        g.push(Box::new(sink));
    }
    pub fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    fn send(&self, msg: &Value) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|s| s(msg));
    }
}

/// git 디렉터리 안에서 바뀐 경로가 알릴 만한 것인지.
pub fn relevant(rel: &Path) -> bool {
    let mut comps = rel.components();
    let Some(first) = comps.next() else {
        return true;
    };
    let first = first.as_os_str().to_string_lossy();
    if IGNORED.contains(&first.as_ref()) {
        return false;
    }
    !rel.file_name()
        .is_some_and(|n| n.to_string_lossy().ends_with(".lock"))
}

fn real(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// `git_dir`·`common_dir`를 지켜보고 바뀌면 `{ cwd }`를 `sinks`로 보낸다. 감시를 하나도 못 걸면 `None`.
pub fn start(
    cwd: String,
    git_dir: &Path,
    common_dir: &Path,
    work_tree: Option<&Path>,
    sinks: Sinks,
) -> Option<Handle> {
    let dirs: Vec<PathBuf> = if real(git_dir) == real(common_dir) {
        vec![real(git_dir)]
    } else {
        vec![real(git_dir), real(common_dir)]
    };
    let (tx, rx) = channel::<()>();
    let mut watchers = Vec::new();
    for dir in &dirs {
        let tx: Sender<()> = tx.clone();
        let dirs = dirs.clone();
        let handler = move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            let hit = ev.paths.iter().any(|p| {
                let p = real(p);
                dirs.iter().any(|d| p.strip_prefix(d).is_ok_and(relevant))
            });
            if hit {
                let _ = tx.send(());
            }
        };
        let Ok(mut w) = notify::recommended_watcher(handler) else {
            continue;
        };
        if w.watch(dir, RecursiveMode::NonRecursive).is_err() {
            continue;
        }
        let refs = dir.join("refs");
        if refs.is_dir() {
            let _ = w.watch(&refs, RecursiveMode::Recursive);
        }
        watchers.push(w);
    }
    if let Some(top) = work_tree {
        let top = real(top);
        let ignored = ignore_rules(&top, common_dir);
        let tx = tx.clone();
        let root = top.clone();
        let handler = move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            if ev.paths.iter().any(|p| work_change(&root, &ignored, p)) {
                let _ = tx.send(());
            }
        };
        if let Ok(mut w) = notify::recommended_watcher(handler)
            && w.watch(&top, RecursiveMode::Recursive).is_ok()
        {
            watchers.push(w);
        }
    }
    drop(tx);
    if watchers.is_empty() {
        return None;
    }
    std::thread::spawn(move || {
        // 첫 알림을 기다린 뒤, 300ms 동안 조용해질 때까지 더 들어온 것을 합친다.
        while rx.recv().is_ok() {
            while rx.recv_timeout(QUIET).is_ok() {}
            sinks.send(&json!({ "cwd": cwd }));
        }
    });
    Some(Handle {
        _watchers: watchers,
    })
}

/// 작업 트리 맨 위의 `.gitignore`와 `info/exclude`. 하위 폴더의 `.gitignore`는 보지 않는다(거르지 못한 변경은 한 번 더 읽을 뿐이다).
fn ignore_rules(top: &Path, common_dir: &Path) -> Gitignore {
    let mut b = GitignoreBuilder::new(top);
    let _ = b.add(top.join(".gitignore"));
    let _ = b.add(common_dir.join("info").join("exclude"));
    b.build().unwrap_or_else(|_| Gitignore::empty())
}

/// 작업 트리 안에서 바뀐 경로가 알릴 만한지: 저장소 안이고, `.git` 밑이 아니고, 무시 규칙에 안 걸린다.
pub fn work_change(top: &Path, ignored: &Gitignore, changed: &Path) -> bool {
    let Ok(rel) = real(changed).strip_prefix(top).map(Path::to_path_buf) else {
        return false;
    };
    if rel.as_os_str().is_empty() || rel.components().any(|c| c.as_os_str() == ".git") {
        return false;
    }
    !ignored
        .matched_path_or_any_parents(&rel, changed.is_dir())
        .is_ignore()
}
