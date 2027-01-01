//! 저장소의 git 디렉터리 감시(VS Code와 같다). HEAD · index · refs/ · packed-refs · MERGE_HEAD 같은 파일이 바뀌면
//! 300ms 묶어 한 번 알린다(끊임없이 이벤트가 와도 첫 이벤트에서 1초를 넘기지 않는다). 연결된 worktree는 자기 git
//! 디렉터리와 공통 git 디렉터리를 둘 다 본다.
//! 작업 트리의 파일 변경은 보지 않는다(D4 파일 감시가 알린다). 다만 `work_tree`를 주면(열린 워크스페이스 뿌리 밖 폴더, 곧
//! 격리 서브의 worktree) 작업 트리도 지켜본다 — `.git` 안과 `.gitignore`가 거르는 경로는 뺀다. 거르기는 D4 찾기와 같은
//! 규칙이다: 하위 폴더의 `.gitignore`, `info/exclude`, 전역 무시 파일까지 따르고 가까운 파일이 먼저다. 다만 추적 중인
//! 파일(인덱스에 있는 파일)은 무시 패턴에 걸려도 알린다.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::{Value, json};

use crate::platform::fs::slashed;

/// 묶는 시간(이만큼 조용해지면 알린다).
pub const QUIET: Duration = Duration::from_millis(300);
/// 첫 이벤트부터 알리기까지 걸리는 최대 시간.
pub const MAX_DELAY: Duration = Duration::from_secs(1);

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
    ergane_platform::path::real(p).unwrap_or_else(|_| p.to_path_buf())
}

/// 추적 목록을 다시 읽는 함수. 오래 걸릴 수 있어 알림과 따로 다른 스레드에서 돈다.
pub type Reloader = Arc<dyn Fn() -> HashSet<String> + Send + Sync + 'static>;

/// 작업 트리 감시에 필요한 것. `tracked`는 인덱스에 있는 경로(맨 위 기준 `/` 구분)이고, 인덱스가 바뀌면 `reload`로 다시 읽는다.
pub struct WorkTree {
    pub top: PathBuf,
    pub tracked: HashSet<String>,
    pub reload: Reloader,
}

/// 추적 목록 갱신 하나만 돌리고, 도는 중에 또 요청이 오면 끝난 뒤 한 번 더 돈다. 갱신 중에는 앞 목록으로 거른다.
struct Refresher {
    tracked: Arc<Mutex<HashSet<String>>>,
    load: Reloader,
    /// (도는 중, 도는 중에 또 요청이 왔음)
    state: Mutex<(bool, bool)>,
    /// 최근 무시 규칙에 걸려 알리지 않은 경로(저장소 맨 위 기준). 갱신이 끝나 그 경로가 추적 목록에 들어왔으면 그때 알린다 —
    /// `git add -f` 직후의 편집이 앞 목록 때문에 사라지지 않게. 개수와 나이에 상한이 있다.
    recent: Mutex<VecDeque<(Instant, String)>>,
    tx: Sender<()>,
}

/// 걸러진 경로를 기억하는 시간과 개수.
const RECENT_FOR: Duration = Duration::from_secs(5);
const RECENT_MAX: usize = 2000;

impl Refresher {
    fn note_ignored(&self, rel: &str) {
        let mut r = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        if r.len() >= RECENT_MAX {
            r.pop_front();
        }
        r.push_back((Instant::now(), rel.to_string()));
    }

    fn request(self: &Arc<Self>) {
        {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if s.0 {
                s.1 = true;
                return;
            }
            s.0 = true;
        }
        let me = Arc::clone(self);
        std::thread::spawn(move || {
            loop {
                let fresh = (me.load)();
                let missed = {
                    let mut r = me.recent.lock().unwrap_or_else(|e| e.into_inner());
                    r.retain(|(at, _)| at.elapsed() < RECENT_FOR);
                    r.iter().any(|(_, p)| fresh.contains(p))
                };
                *me.tracked.lock().unwrap_or_else(|e| e.into_inner()) = fresh;
                if missed {
                    let _ = me.tx.send(());
                }
                let mut s = me.state.lock().unwrap_or_else(|e| e.into_inner());
                if s.1 {
                    s.1 = false;
                    continue;
                }
                s.0 = false;
                break;
            }
        });
    }
}

/// 무시 규칙. 폴더마다 `.gitignore`를 처음 필요할 때 읽어 두고, `.gitignore`가 바뀌면 버린다.
pub struct Rules {
    top: PathBuf,
    global: Gitignore,
    exclude: Gitignore,
    per_dir: Mutex<HashMap<PathBuf, Option<Arc<Gitignore>>>>,
}

impl Rules {
    pub fn new(top: &Path, common_dir: &Path) -> Self {
        let mut exclude = GitignoreBuilder::new(top);
        let _ = exclude.add(common_dir.join("info").join("exclude"));
        let (global, _) = Gitignore::global();
        Self {
            top: top.to_path_buf(),
            global,
            exclude: exclude.build().unwrap_or_else(|_| Gitignore::empty()),
            per_dir: Mutex::default(),
        }
    }

    pub fn forget(&self) {
        self.per_dir
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    fn dir_rules(&self, dir: &Path) -> Option<Arc<Gitignore>> {
        let mut cache = self.per_dir.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .entry(dir.to_path_buf())
            .or_insert_with(|| {
                let file = dir.join(".gitignore");
                if !file.is_file() {
                    return None;
                }
                let mut b = GitignoreBuilder::new(dir);
                let _ = b.add(&file);
                b.build().ok().map(Arc::new)
            })
            .clone()
    }

    /// 이 경로(맨 위 아래)를 규칙 하나하나에 대 본 결과. 낮은 우선순위(전역 → exclude → 위 폴더 → 아래 폴더) 순으로
    /// 덮어쓴다 — 가까운 `.gitignore`가 먼저다.
    fn decide(&self, path: &Path, is_dir: bool) -> bool {
        let mut ignored = false;
        let rel = path.strip_prefix(&self.top).unwrap_or(path);
        // 전역 무시 파일은 어느 폴더 기준도 아니라 맨 위 기준 경로로 대 본다.
        for (g, p) in [(&self.global, rel), (&self.exclude, path)] {
            match g.matched(p, is_dir) {
                Match::Ignore(_) => ignored = true,
                Match::Whitelist(_) => ignored = false,
                Match::None => {}
            }
        }
        let mut dir = self.top.clone();
        let mut comps: Vec<_> = rel.components().collect();
        comps.pop();
        let mut chain = vec![dir.clone()];
        for c in comps {
            dir.push(c);
            chain.push(dir.clone());
        }
        for d in chain {
            if let Some(g) = self.dir_rules(&d) {
                match g.matched(path, is_dir) {
                    Match::Ignore(_) => ignored = true,
                    Match::Whitelist(_) => ignored = false,
                    Match::None => {}
                }
            }
        }
        ignored
    }

    /// 경로나 그 위 폴더 하나라도 무시되면 무시다(무시된 폴더 안은 다시 포함할 수 없다).
    pub fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        let rel = path.strip_prefix(&self.top).unwrap_or(path);
        let mut dir = self.top.clone();
        let comps: Vec<_> = rel.components().collect();
        for c in comps.iter().take(comps.len().saturating_sub(1)) {
            dir.push(c);
            if self.decide(&dir, true) {
                return true;
            }
        }
        self.decide(path, is_dir)
    }
}

/// 작업 트리 안에서 바뀐 경로의 판정.
#[derive(Debug, PartialEq)]
pub enum Verdict {
    /// 알린다.
    Notify,
    /// 저장소 밖이거나 `.git` 안이라 상관없다.
    Skip,
    /// 무시 규칙에 걸려 알리지 않는다(맨 위 기준 경로).
    Ignored(String),
}

/// 작업 트리 안에서 바뀐 경로가 알릴 만한지: 저장소 안이고, `.git` 밑이 아니고, 무시 규칙에 안 걸리거나 추적 중이다.
pub fn work_change(
    top: &Path,
    rules: &Rules,
    tracked: &HashSet<String>,
    changed: &Path,
) -> Verdict {
    let changed = real(changed);
    let Ok(rel) = changed.strip_prefix(top) else {
        return Verdict::Skip;
    };
    if rel.as_os_str().is_empty() || rel.components().any(|c| c.as_os_str() == ".git") {
        return Verdict::Skip;
    }
    if rel.file_name().is_some_and(|n| n == ".gitignore") {
        rules.forget();
    }
    let key = slashed(rel);
    if tracked.contains(&key) || !rules.is_ignored(&changed, changed.is_dir()) {
        Verdict::Notify
    } else {
        Verdict::Ignored(key)
    }
}

/// `git_dir`·`common_dir`를 지켜보고 바뀌면 `{ cwd }`를 `sinks`로 보낸다. 감시를 하나도 못 걸면 `None`.
pub fn start(
    cwd: String,
    git_dir: &Path,
    common_dir: &Path,
    work_tree: Option<WorkTree>,
    sinks: Sinks,
) -> Option<Handle> {
    let dirs: Vec<PathBuf> = if real(git_dir) == real(common_dir) {
        vec![real(git_dir)]
    } else {
        vec![real(git_dir), real(common_dir)]
    };
    let index_changed = Arc::new(AtomicBool::new(false));
    let index_files: Vec<PathBuf> = dirs.iter().map(|d| d.join("index")).collect();
    let (tx, rx) = channel::<()>();
    let mut watchers = Vec::new();
    for dir in &dirs {
        let tx: Sender<()> = tx.clone();
        let dirs = dirs.clone();
        let index_changed = Arc::clone(&index_changed);
        let index_files = index_files.clone();
        let handler = move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            let mut hit = false;
            for p in &ev.paths {
                let p = real(p);
                if dirs.iter().any(|d| p.strip_prefix(d).is_ok_and(relevant)) {
                    hit = true;
                    if index_files.contains(&p) {
                        index_changed.store(true, Ordering::SeqCst);
                    }
                }
            }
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
    let mut reload = None;
    if let Some(wt) = work_tree {
        let top = real(&wt.top);
        let rules = Arc::new(Rules::new(&top, common_dir));
        let tracked = Arc::new(Mutex::new(wt.tracked));
        let refresher = Arc::new(Refresher {
            tracked: Arc::clone(&tracked),
            load: wt.reload,
            state: Mutex::new((false, false)),
            recent: Mutex::default(),
            tx: tx.clone(),
        });
        reload = Some(Arc::clone(&refresher));
        let tx = tx.clone();
        let handler = move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            let tracked = tracked.lock().unwrap_or_else(|e| e.into_inner());
            let mut notify_now = false;
            for p in &ev.paths {
                match work_change(&top, &rules, &tracked, p) {
                    Verdict::Notify => notify_now = true,
                    Verdict::Ignored(rel) => refresher.note_ignored(&rel),
                    Verdict::Skip => {}
                }
            }
            if notify_now {
                let _ = tx.send(());
            }
        };
        if let Ok(mut w) = notify::recommended_watcher(handler)
            && w.watch(&real(&wt.top), RecursiveMode::Recursive).is_ok()
        {
            watchers.push(w);
        }
    }
    drop(tx);
    if watchers.is_empty() {
        return None;
    }
    std::thread::spawn(move || {
        // 첫 알림을 기다린 뒤, 300ms 조용해질 때까지 더 들어온 것을 합친다. 끊임없이 들어와도 첫 알림에서 1초를 넘기지 않는다.
        while rx.recv().is_ok() {
            let first = Instant::now();
            loop {
                let left = MAX_DELAY.saturating_sub(first.elapsed());
                if left.is_zero() || rx.recv_timeout(QUIET.min(left)).is_err() {
                    break;
                }
            }
            // 추적 목록 갱신은 따로 돌린다 — 알림은 기한대로 나가고, 갱신이 끝날 때까지는 앞 목록으로 거른다.
            if let Some(refresher) = &reload
                && index_changed.swap(false, Ordering::SeqCst)
            {
                refresher.request();
            }
            sinks.send(&json!({ "cwd": cwd }));
        }
    });
    Some(Handle {
        _watchers: watchers,
    })
}
