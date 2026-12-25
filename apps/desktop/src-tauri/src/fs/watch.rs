//! 감시. 열린 워크스페이스의 작업 공간 뿌리 전부와 뿌리 밖 항목 · 구성 파일, core 설정 파일을 지켜보고, 바뀐 경로를 100ms씩 묶어 구독한 채널에
//! `{ workspacePath, changes: [{ path, kind, isDir? }] }`로 보낸다. 설정 파일의 변경은 `workspacePath: null`이다.
//!
//! 감시 알림은 링크를 푼 실제 경로로 오므로 화면이 알린 뿌리 경로로 옮겨 보낸다. 한 경로가 두 워크스페이스의 뿌리에
//! 들면 둘 다에 보낸다. VS Code 기본 `files.exclude`(`.git` 등) 안의 변경은 큐에 넣기 전에 버린다.
//! 종류는 묶음을 낼 때 디스크를 보고 정한다: 없으면 `remove`, 있고 그 사이 만들어지거나 이름이 바뀌어 들어왔으면 `create`,
//! 그 밖은 `modify`. 있는 항목은 `isDir`(링크는 따라간 결과)을 함께 싣는다 — 화면이 같은 이름의 파일↔폴더 교체를 알아본다.
//!
//! 다시 읽기(`rescan`): 큐나 묶음이 상한을 넘거나, FSEvents가 '놓쳤으니 다시 훑어라'(need_rescan)를 보내거나, 걸지 못했던
//! 감시가 다시 걸리면 경로마다 보지 않고 그 폴더를 알린다. 그 폴더와 겹치는 뿌리(아래든 위든) 모두에 보내고, 설정 파일이 그
//! 아래면 설정 파일의 변경으로 알린다. 넘칠 때는 뿌리마다 하나만 쌓는다.
//!
//! 감시할 경로는 경로마다 하나로 합친다(뿌리의 재귀 감시가 같은 폴더의 설정 파일 감시를 품는다). 감시를 걸지 못한 경로(아직
//! 없는 core 폴더 등)는 2초마다 다시 건다.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::{Value, json};

use super::access::{Root, has_excluded, resolve_entry};

/// 묶는 시간.
const BATCH: Duration = Duration::from_millis(100);
/// 큐와 묶음 하나에 경로마다 쌓는 변경 수의 상한. 넘으면 뿌리를 다시 읽으라고 알린다.
pub const BATCH_LIMIT: usize = 10_000;
/// 걸지 못한 감시를 다시 거는 간격.
const RETRY: Duration = Duration::from_secs(2);

/// 감시할 것 하나. `workspace`가 `None`이면 설정 파일이다.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub workspace: Option<String>,
    pub root: Root,
    /// 그 경로 하나만 본다(설정 파일, 구성 파일, 섹션에 넣은 뿌리 밖 항목). 아직 없어도 된다.
    pub single: bool,
}

impl Target {
    /// 경로 하나만 보는 대상. 있든 없든 그 자리의 실제 경로로 건다.
    pub fn single(workspace: Option<String>, path: &Path) -> Self {
        Self {
            workspace,
            root: Root {
                given: path.to_path_buf(),
                real: resolve_entry(path).unwrap_or_else(|_| path.to_path_buf()),
            },
            single: true,
        }
    }
}

type Sink = Box<dyn Fn(&Value) -> bool + Send + Sync>;

/// 감시가 알린 것 하나. `rescan`이면 `path` 아래(없으면 전부)를 다시 읽어야 한다.
#[derive(Debug, PartialEq)]
pub(super) struct Raw {
    pub(super) path: Option<PathBuf>,
    pub(super) created: bool,
    pub(super) rescan: bool,
}

impl Raw {
    pub(super) fn rescan(path: Option<PathBuf>) -> Self {
        Self {
            path,
            created: false,
            rescan: true,
        }
    }
}

/// `path`를 품은 워크스페이스 뿌리(실제 경로)들. 없으면(설정 파일 폴더) `path` 자신.
fn roots_holding(roots: &[PathBuf], path: &Path) -> Vec<PathBuf> {
    let held: Vec<PathBuf> = roots
        .iter()
        .filter(|r| path.starts_with(r))
        .cloned()
        .collect();
    if held.is_empty() {
        vec![path.to_path_buf()]
    } else {
        held
    }
}

/// 고정 대상: 워크스페이스 뿌리와 설정 파일의 실제 경로.
#[derive(Clone, Default)]
struct Fixed {
    roots: Vec<PathBuf>,
    settings: Option<PathBuf>,
}

/// 감시 콜백(과 감시 복구)에서 큐로 넣는 쪽. 넣는 것은 무엇이든(경로 변경·다시 읽기·뿌리 밖 경로) 상한까지만 넣고, 넘치면
/// 그 경로와 겹치는 고정 대상(뿌리·설정 파일)마다 다시 읽기 하나만 넣는다. 어느 고정 대상과도 겹치지 않는 경로는 버린다.
pub(super) struct Intake {
    tx: Sender<Raw>,
    /// 감시를 거는 동안 잡지 않는 따로 된 자물쇠다 — 콜백이 감시 상태를 기다리면 감시를 다시 거는 쪽과 서로 막힐 수 있다.
    fixed: Mutex<Fixed>,
    limit: usize,
    /// 큐에 있는 것 수.
    pending: AtomicUsize,
    /// 이번 묶음에서 넘쳐 다시 읽기를 넣은 고정 대상.
    flooded: Mutex<HashSet<PathBuf>>,
}

impl Intake {
    pub(super) fn new(
        tx: Sender<Raw>,
        roots: Vec<PathBuf>,
        settings: Option<PathBuf>,
        limit: usize,
    ) -> Self {
        Self {
            tx,
            fixed: Mutex::new(Fixed { roots, settings }),
            limit,
            pending: AtomicUsize::new(0),
            flooded: Mutex::default(),
        }
    }

    fn set_fixed(&self, fixed: Fixed) {
        *lock(&self.fixed) = fixed;
    }

    /// 하나 넣는다. 상한에 닿았으면 겹치는 고정 대상마다 다시 읽기 하나로 바꾼다(묶음마다 한 번).
    fn push(&self, raw: Raw) {
        if self.pending.load(Ordering::SeqCst) < self.limit {
            self.pending.fetch_add(1, Ordering::SeqCst);
            let _ = self.tx.send(raw);
            return;
        }
        let fixed = lock(&self.fixed).clone();
        let all = fixed.roots.iter().chain(fixed.settings.iter());
        let hit: Vec<PathBuf> = match &raw.path {
            None => all.cloned().collect(),
            Some(p) => all
                .filter(|t| p.starts_with(t) || t.starts_with(p))
                .cloned()
                .collect(),
        };
        for t in hit {
            if lock(&self.flooded).insert(t.clone()) {
                self.pending.fetch_add(1, Ordering::SeqCst);
                let _ = self.tx.send(Raw::rescan(Some(t)));
            }
        }
    }

    /// 다시 읽기를 넣는다.
    fn rescan(&self, path: Option<PathBuf>) {
        self.push(Raw::rescan(path));
    }

    pub(super) fn send(&self, event: notify::Event) {
        if event.need_rescan() {
            self.rescan(event.paths.into_iter().next());
            return;
        }
        let created = match event.kind {
            EventKind::Access(_) => return,
            EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_)) => true,
            _ => false,
        };
        let roots = lock(&self.fixed).roots.clone();
        for path in event.paths {
            if excluded(&roots, &path) {
                continue;
            }
            self.push(Raw {
                path: Some(path),
                created,
                rescan: false,
            });
        }
    }

    /// 흐름 쪽이 큐에서 하나 꺼냈다.
    fn took(&self) {
        self.pending.fetch_sub(1, Ordering::SeqCst);
    }

    /// 묶음을 냈다. 넘침 표시를 지운다(다음에 또 넘치면 다시 알린다).
    fn flushed(&self) {
        lock(&self.flooded).clear();
    }
}

#[derive(Default)]
struct State {
    targets: Vec<Target>,
    /// 건 감시(경로 → 재귀인지).
    watched: HashMap<PathBuf, bool>,
    /// 걸지 못한 경로(다시 건다).
    failed: HashSet<PathBuf>,
    watcher: Option<RecommendedWatcher>,
}

struct Shared {
    state: Mutex<State>,
    sinks: Mutex<Vec<Sink>>,
    intake: Arc<Intake>,
    limit: usize,
}

pub struct Watch(Arc<Shared>);

impl Watch {
    pub fn new(limit: usize) -> Self {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            sinks: Mutex::default(),
            intake: Arc::new(Intake::new(tx, Vec::new(), None, limit)),
            limit,
        });
        let weak = Arc::downgrade(&shared);
        std::thread::Builder::new()
            .name("fs-watch".into())
            .spawn(move || flush_loop(rx, weak))
            .expect("감시 스레드를 띄우지 못했다");
        Self(shared)
    }

    /// 변경을 받을 곳을 더한다. `false`를 돌려주는 곳(닫힌 채널)은 뺀다.
    pub fn subscribe(&self, sink: impl Fn(&Value) -> bool + Send + Sync + 'static) {
        lock(&self.0.sinks).push(Box::new(sink));
    }

    pub fn clear_sinks(&self) {
        lock(&self.0.sinks).clear();
    }

    /// 감시할 것을 통째로 바꾼다.
    pub fn set_targets(&self, targets: Vec<Target>) {
        self.0.intake.set_fixed(Fixed {
            roots: targets
                .iter()
                .filter(|t| t.workspace.is_some())
                .map(|t| t.root.real.clone())
                .collect(),
            settings: targets
                .iter()
                .find(|t| t.workspace.is_none())
                .map(|t| t.root.real.clone()),
        });
        let mut st = lock(&self.0.state);
        st.targets = targets;
        apply(&self.0, &mut st);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 뿌리는 그 폴더를 통째로, 경로 하나만 보는 대상은 그것이 든 폴더 한 층만 지켜본다(파일이 바꿔 넣어져도 놓치지 않게).
fn watch_path(t: &Target) -> Option<(PathBuf, bool)> {
    if t.single {
        t.root.real.parent().map(|p| (p.to_path_buf(), false))
    } else {
        Some((t.root.real.clone(), true))
    }
}

/// 감시할 경로: 같은 경로는 하나로(재귀가 이긴다), 재귀 감시 아래 경로는 뺀다.
fn wanted(targets: &[Target]) -> HashMap<PathBuf, bool> {
    let mut want: HashMap<PathBuf, bool> = HashMap::new();
    for (path, recursive) in targets.iter().filter_map(watch_path) {
        *want.entry(path).or_default() |= recursive;
    }
    let covered: Vec<PathBuf> = want
        .keys()
        .filter(|p| {
            want.iter()
                .any(|(q, &rec)| rec && *p != q && p.starts_with(q))
        })
        .cloned()
        .collect();
    for p in covered {
        want.remove(&p);
    }
    want
}

/// 건 감시를 원하는 것에 맞춘다. 걸지 못한 것은 `failed`에 남겨 다시 걸고, 다시 걸린 경로는 그 사이 놓친 변경이 있을 수
/// 있으므로 다시 읽기를 알린다.
fn apply(shared: &Shared, st: &mut State) {
    let want = wanted(&st.targets);
    st.failed.retain(|p| want.contains_key(p));
    if st.watcher.is_none() && !want.is_empty() {
        let intake = Arc::clone(&shared.intake);
        match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(event) = res {
                intake.send(event);
            }
        }) {
            Ok(w) => st.watcher = Some(w),
            Err(e) => {
                tracing::warn!("파일 감시를 열지 못했다: {e}");
                st.failed.extend(want.into_keys());
                return;
            }
        }
    }
    let State {
        watched,
        watcher,
        failed,
        ..
    } = st;
    let Some(watcher) = watcher.as_mut() else {
        return;
    };
    let stale: Vec<PathBuf> = watched
        .iter()
        .filter(|(p, rec)| want.get(*p) != Some(rec))
        .map(|(p, _)| p.clone())
        .collect();
    for path in stale {
        let _ = watcher.unwatch(&path);
        watched.remove(&path);
    }
    for (path, recursive) in want {
        if watched.contains_key(&path) {
            continue;
        }
        let mode = if recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        match watcher.watch(&path, mode) {
            Ok(()) => {
                if failed.remove(&path) {
                    shared.intake.rescan(Some(path.clone()));
                }
                watched.insert(path, recursive);
            }
            Err(e) => {
                if failed.insert(path.clone()) {
                    tracing::warn!("{}를 감시하지 못했다(다시 건다): {e}", path.display());
                }
            }
        }
    }
}

/// `path`가 든 뿌리 기준으로 빼는 이름 아래인지.
fn excluded(roots: &[PathBuf], path: &Path) -> bool {
    roots
        .iter()
        .any(|r| path.strip_prefix(r).is_ok_and(has_excluded))
}

/// 묶음 하나. 경로 변경은 상한까지만 쌓고, 넘으면 쌓은 것과 그 뒤의 것을 그 뿌리의 다시 읽기(뿌리마다 하나)로 바꾼다.
pub(super) struct Batch {
    roots: Vec<PathBuf>,
    limit: usize,
    raws: Vec<Raw>,
    over: bool,
    /// 다시 읽을 실제 경로. `None`은 전부.
    rescans: BTreeSet<Option<PathBuf>>,
}

impl Batch {
    pub(super) fn new(targets: &[Target], limit: usize) -> Self {
        Self {
            roots: targets
                .iter()
                .filter(|t| t.workspace.is_some())
                .map(|t| t.root.real.clone())
                .collect(),
            limit,
            raws: Vec::new(),
            over: false,
            rescans: BTreeSet::new(),
        }
    }

    pub(super) fn push(&mut self, raw: Raw) {
        // '전부 다시 읽기'는 하나로 늘 남긴다.
        if raw.rescan && raw.path.is_none() {
            self.rescans.insert(None);
            return;
        }
        if !self.over && self.raws.len() + self.rescans.len() < self.limit {
            if raw.rescan {
                self.rescans.insert(raw.path);
            } else {
                self.raws.push(raw);
            }
            return;
        }
        if !self.over {
            // 경로 변경과 폴더별 다시 읽기를 합쳐 상한을 넘었다: 쌓은 것을 모두 그 뿌리의 다시 읽기로 바꾼다.
            self.over = true;
            for r in std::mem::take(&mut self.raws) {
                self.overflow(r);
            }
            for path in std::mem::take(&mut self.rescans) {
                match path {
                    None => {
                        self.rescans.insert(None);
                    }
                    Some(p) => self.overflow(Raw::rescan(Some(p))),
                }
            }
        }
        self.overflow(raw);
    }

    fn overflow(&mut self, raw: Raw) {
        let Some(path) = raw.path else {
            return;
        };
        for root in roots_holding(&self.roots, &path) {
            self.rescans.insert(Some(root));
        }
    }

    /// 쌓인 것 수(경로 변경 + 다시 읽기).
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.raws.len() + self.rescans.len()
    }

    pub(super) fn into_raws(self) -> Vec<Raw> {
        let mut out = self.raws;
        out.extend(self.rescans.into_iter().map(Raw::rescan));
        out
    }
}

/// 걸지 못한 감시가 있으면 다시 건다(이벤트가 계속 와도 `RETRY`마다).
fn retry(shared: &Weak<Shared>, last: &mut Instant) -> bool {
    if last.elapsed() < RETRY {
        return true;
    }
    *last = Instant::now();
    let Some(shared) = shared.upgrade() else {
        return false;
    };
    let mut st = lock(&shared.state);
    if !st.failed.is_empty() {
        apply(&shared, &mut st);
    }
    true
}

fn flush_loop(rx: Receiver<Raw>, shared: Weak<Shared>) {
    let mut last = Instant::now();
    loop {
        if !retry(&shared, &mut last) {
            return;
        }
        let first = match rx.recv_timeout(RETRY) {
            Ok(raw) => raw,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let Some(strong) = shared.upgrade() else {
            return;
        };
        let targets = lock(&strong.state).targets.clone();
        let intake = Arc::clone(&strong.intake);
        let mut batch = Batch::new(&targets, strong.limit);
        drop(strong);
        intake.took();
        batch.push(first);
        let until = Instant::now() + BATCH;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(raw) => {
                    intake.took();
                    batch.push(raw);
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        intake.flushed();
        let messages = group(&targets, batch.into_raws());
        if messages.is_empty() {
            continue;
        }
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let mut sinks = lock(&shared.sinks);
        for message in &messages {
            sinks.retain(|sink| sink(message));
        }
    }
}

/// 실제 경로들을 워크스페이스별 알림으로 묶는다. 워크스페이스마다 `rescan`을 앞에 둔다.
pub(super) fn group(targets: &[Target], batch: Vec<Raw>) -> Vec<Value> {
    // 경로마다 그 사이 만들어지거나 들어왔는지.
    let mut paths: BTreeMap<PathBuf, bool> = BTreeMap::new();
    // 워크스페이스마다 다시 읽을 폴더(화면 경로).
    let mut rescans: BTreeMap<Option<String>, BTreeSet<PathBuf>> = BTreeMap::new();
    for raw in batch {
        if !raw.rescan {
            if let Some(path) = raw.path {
                *paths.entry(path).or_default() |= raw.created;
            }
            continue;
        }
        for t in targets {
            match (&t.workspace, &raw.path) {
                // 경로 하나만 보는 대상: 그 자리나 그 위 폴더를 다시 훑어야 하면 그 경로를 알린다.
                (Some(_), p) if t.single => {
                    if p.as_ref().is_none_or(|p| t.root.real.starts_with(p)) {
                        rescans
                            .entry(t.workspace.clone())
                            .or_default()
                            .insert(t.root.given.clone());
                    }
                }
                // 뿌리 안이면 그 폴더, 뿌리를 품은 위 폴더면 뿌리 전체를 다시 읽는다.
                (Some(_), p) => {
                    let dir = match p {
                        None => Some(t.root.given.clone()),
                        Some(p) if t.root.real.starts_with(p) => Some(t.root.given.clone()),
                        Some(p) => t.root.to_given(p),
                    };
                    if let Some(dir) = dir {
                        rescans.entry(t.workspace.clone()).or_default().insert(dir);
                    }
                }
                // 설정 파일: 그 위 폴더를 다시 훑어야 하면 설정 파일이 바뀌었다고 본다.
                (None, p) => {
                    if p.as_ref().is_none_or(|p| t.root.real.starts_with(p)) {
                        paths.entry(t.root.real.clone()).or_default();
                    }
                }
            }
        }
    }
    let mut out: BTreeMap<Option<String>, Vec<Value>> = BTreeMap::new();
    for (ws, dirs) in rescans {
        let list = out.entry(ws).or_default();
        for dir in dirs {
            list.push(json!({ "path": dir, "kind": "rescan" }));
        }
    }
    for (real, created) in paths {
        let is_dir = std::fs::metadata(&real).is_ok_and(|m| m.is_dir());
        let change = if std::fs::symlink_metadata(&real).is_err() {
            json!({ "kind": "remove" })
        } else if created {
            json!({ "kind": "create", "isDir": is_dir })
        } else {
            json!({ "kind": "modify", "isDir": is_dir })
        };
        for t in targets {
            let Some(given) = route(t, &real) else {
                continue;
            };
            if has_excluded(given.strip_prefix(&t.root.given).unwrap_or(&given)) {
                continue;
            }
            let mut c = change.clone();
            c["path"] = json!(given);
            out.entry(t.workspace.clone()).or_default().push(c);
        }
    }
    out.into_iter()
        .map(|(ws, changes)| json!({ "workspacePath": ws, "changes": changes }))
        .collect()
}

fn route(t: &Target, real: &Path) -> Option<PathBuf> {
    if t.single {
        (real == t.root.real).then(|| t.root.given.clone())
    } else {
        t.root.to_given(real)
    }
}
