//! 감시. 열린 워크스페이스의 작업 공간 뿌리 전부와 core 설정 파일을 지켜보고, 바뀐 경로를 100ms씩 묶어 구독한 채널에
//! `{ workspacePath, changes: [{ path, kind }] }`로 보낸다. 설정 파일의 변경은 `workspacePath: null`이다.
//!
//! 감시 알림은 링크를 푼 실제 경로로 오므로 화면이 알린 뿌리 경로로 옮겨 보낸다. 한 경로가 두 워크스페이스의 뿌리에
//! 들면 둘 다에 보낸다. VS Code 기본 `files.exclude`(`.git` 등) 안의 변경은 묶음에 넣기 전에 버린다.
//! 종류는 묶음을 낼 때 디스크를 보고 정한다: 없으면 `remove`, 있고 그 사이 만들어지거나 이름이 바뀌어 들어왔으면 `create`,
//! 그 밖은 `modify`. 묶음 하나가 상한을 넘거나 FSEvents가 '놓쳤으니 다시 훑어라'(need_rescan)를 보내면 경로마다 보지 않고
//! 그 폴더(넘친 것은 뿌리)를 `rescan`으로 알린다 — 화면은 그 아래 펼친 폴더를 다시 읽는다.
//!
//! 감시할 경로는 경로마다 하나로 합친다(뿌리의 재귀 감시가 같은 폴더의 설정 파일 감시를 품는다). 감시를 걸지 못한 경로(아직
//! 없는 core 폴더 등)는 2초마다 다시 건다.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::{Value, json};

use super::access::{Root, has_excluded};

/// 묶는 시간.
const BATCH: Duration = Duration::from_millis(100);
/// 묶음 하나에 경로마다 쌓는 변경 수의 상한. 넘으면 뿌리를 다시 읽으라고 알린다.
pub const BATCH_LIMIT: usize = 10_000;
/// 걸지 못한 감시를 다시 거는 간격.
const RETRY: Duration = Duration::from_secs(2);

/// 감시할 것 하나. `workspace`가 `None`이면 설정 파일(파일 하나)이다.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub workspace: Option<String>,
    pub root: Root,
}

type Sink = Box<dyn Fn(&Value) -> bool + Send + Sync>;

/// 감시가 알린 것 하나. `rescan`이면 `path` 아래(없으면 전부)를 다시 읽어야 한다.
pub(super) struct Raw {
    path: Option<PathBuf>,
    created: bool,
    rescan: bool,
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

#[derive(Default)]
struct State {
    targets: Vec<Target>,
    /// 건 감시(경로 → 재귀인지).
    watched: HashMap<PathBuf, bool>,
    /// 걸지 못한 경로가 있다(다시 건다).
    missing: bool,
    watcher: Option<RecommendedWatcher>,
}

struct Shared {
    state: Mutex<State>,
    sinks: Mutex<Vec<Sink>>,
    tx: Mutex<Sender<Raw>>,
    /// 워크스페이스 뿌리의 실제 경로(감시 콜백이 빼는 이름을 거를 때 본다). 감시를 거는 동안 잡지 않는 따로 된 자물쇠다 —
    /// 콜백이 `state`를 기다리면 감시를 다시 거는 쪽과 서로 막힐 수 있다.
    roots: Arc<Mutex<Vec<PathBuf>>>,
    limit: usize,
}

pub struct Watch(Arc<Shared>);

impl Watch {
    pub fn new(limit: usize) -> Self {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            sinks: Mutex::default(),
            tx: Mutex::new(tx),
            roots: Arc::default(),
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
        *lock(&self.0.roots) = targets
            .iter()
            .filter(|t| t.workspace.is_some())
            .map(|t| t.root.real.clone())
            .collect();
        let mut st = lock(&self.0.state);
        st.targets = targets;
        apply(&self.0, &mut st);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 뿌리는 그 폴더를 통째로, 설정 파일은 그 폴더 한 층만 지켜본다(파일이 바꿔 넣어져도 놓치지 않게).
fn watch_path(t: &Target) -> Option<(PathBuf, bool)> {
    match t.workspace {
        Some(_) => Some((t.root.real.clone(), true)),
        None => t.root.real.parent().map(|p| (p.to_path_buf(), false)),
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

/// 건 감시를 원하는 것에 맞춘다. 걸지 못한 것은 `missing`으로 남겨 다시 건다.
fn apply(shared: &Shared, st: &mut State) {
    let want = wanted(&st.targets);
    if st.watcher.is_none() && !want.is_empty() {
        let tx = lock(&shared.tx).clone();
        let roots = Arc::clone(&shared.roots);
        match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(event) = res {
                send_raw(&tx, &roots, event);
            }
        }) {
            Ok(w) => st.watcher = Some(w),
            Err(e) => {
                tracing::warn!("파일 감시를 열지 못했다: {e}");
                st.missing = true;
                return;
            }
        }
    }
    let State {
        watched,
        watcher,
        missing,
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
    let was_missing = *missing;
    *missing = false;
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
                watched.insert(path, recursive);
            }
            Err(e) => {
                if !was_missing {
                    tracing::warn!("{}를 감시하지 못했다(다시 건다): {e}", path.display());
                }
                *missing = true;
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

fn send_raw(tx: &Sender<Raw>, roots: &Mutex<Vec<PathBuf>>, event: notify::Event) {
    if event.need_rescan() {
        let _ = tx.send(Raw::rescan(event.paths.into_iter().next()));
        return;
    }
    let created = match event.kind {
        EventKind::Access(_) => return,
        EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_)) => true,
        _ => false,
    };
    let roots = lock(roots).clone();
    for path in event.paths {
        if excluded(&roots, &path) {
            continue;
        }
        let _ = tx.send(Raw {
            path: Some(path),
            created,
            rescan: false,
        });
    }
}

/// 묶음 하나. 상한을 넘으면 그 뒤로는 경로마다 쌓지 않고 그 뿌리의 다시 읽기로 바꾼다.
struct Batch<'a> {
    targets: &'a [Target],
    limit: usize,
    raws: Vec<Raw>,
    over: bool,
}

impl Batch<'_> {
    fn push(&mut self, raw: Raw) {
        if raw.rescan {
            self.raws.push(raw);
            return;
        }
        if !self.over && self.raws.len() < self.limit {
            self.raws.push(raw);
            return;
        }
        if !self.over {
            self.over = true;
            let raws = std::mem::take(&mut self.raws);
            for r in raws {
                let r = self.overflowed(r);
                self.raws.push(r);
            }
        }
        let r = self.overflowed(raw);
        self.raws.push(r);
    }

    /// 넘친 변경 하나를 그 뿌리의 다시 읽기로 바꾼다(뿌리 밖이면 — 설정 파일 — 그 경로 그대로).
    fn overflowed(&self, raw: Raw) -> Raw {
        if raw.rescan {
            return raw;
        }
        let Some(path) = raw.path else {
            return raw;
        };
        let root = self
            .targets
            .iter()
            .filter(|t| t.workspace.is_some() && path.starts_with(&t.root.real))
            .map(|t| t.root.real.clone())
            .next();
        Raw::rescan(Some(root.unwrap_or(path)))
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
    if st.missing {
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
        let (targets, limit) = (lock(&strong.state).targets.clone(), strong.limit);
        drop(strong);
        let mut batch = Batch {
            targets: &targets,
            limit,
            raws: Vec::new(),
            over: false,
        };
        batch.push(first);
        let until = Instant::now() + BATCH;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(raw) => batch.push(raw),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        let messages = group(&targets, batch.raws);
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
                (Some(_), None) => {
                    rescans
                        .entry(t.workspace.clone())
                        .or_default()
                        .insert(t.root.given.clone());
                }
                (Some(_), Some(p)) => {
                    if let Some(given) = t.root.to_given(p) {
                        rescans
                            .entry(t.workspace.clone())
                            .or_default()
                            .insert(given);
                    }
                }
                // 설정 파일: 그 폴더나 파일을 다시 훑어야 하면 설정 파일이 바뀌었다고 본다.
                (None, p) => {
                    let hit = p.as_ref().is_none_or(|p| {
                        *p == t.root.real || Some(p.as_path()) == t.root.real.parent()
                    });
                    if hit {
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
        let kind = if std::fs::symlink_metadata(&real).is_err() {
            "remove"
        } else if created {
            "create"
        } else {
            "modify"
        };
        for t in targets {
            let Some(given) = route(t, &real) else {
                continue;
            };
            if has_excluded(given.strip_prefix(&t.root.given).unwrap_or(&given)) {
                continue;
            }
            out.entry(t.workspace.clone())
                .or_default()
                .push(json!({ "path": given, "kind": kind }));
        }
    }
    out.into_iter()
        .map(|(ws, changes)| json!({ "workspacePath": ws, "changes": changes }))
        .collect()
}

fn route(t: &Target, real: &Path) -> Option<PathBuf> {
    match t.workspace {
        Some(_) => t.root.to_given(real),
        None => (real == t.root.real).then(|| t.root.given.clone()),
    }
}
