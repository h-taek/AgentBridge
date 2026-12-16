//! 감시. 열린 워크스페이스의 작업 공간 뿌리 전부와 core 설정 파일을 지켜보고, 바뀐 경로를 100ms씩 묶어 구독한 채널에
//! `{ workspacePath, changes: [{ path, kind }] }`로 보낸다. 설정 파일의 변경은 `workspacePath: null`이다.
//!
//! 감시 알림은 링크를 푼 실제 경로로 오므로 화면이 알린 뿌리 경로로 옮겨 보낸다. 한 경로가 두 워크스페이스의 뿌리에
//! 들면 둘 다에 보낸다. VS Code 기본 `files.exclude`(`.git` 등) 안의 변경은 보내지 않는다.
//! 종류는 묶음을 낼 때 디스크를 보고 정한다: 없으면 `remove`, 있고 그 사이 만들어지거나 이름이 바뀌어 들어왔으면 `create`,
//! 그 밖은 `modify`.

use std::collections::{BTreeMap, HashSet};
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

/// 감시할 것 하나. `workspace`가 `None`이면 설정 파일(파일 하나)이다.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub workspace: Option<String>,
    pub root: Root,
}

type Sink = Box<dyn Fn(&Value) -> bool + Send + Sync>;

struct Raw {
    path: PathBuf,
    created: bool,
}

#[derive(Default)]
struct State {
    targets: Vec<Target>,
    watched: HashSet<(PathBuf, bool)>,
    watcher: Option<RecommendedWatcher>,
}

struct Shared {
    state: Mutex<State>,
    sinks: Mutex<Vec<Sink>>,
    tx: Mutex<Sender<Raw>>,
}

pub struct Watch(Arc<Shared>);

impl Default for Watch {
    fn default() -> Self {
        Self::new()
    }
}

impl Watch {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            sinks: Mutex::default(),
            tx: Mutex::new(tx),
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

    /// 감시할 것을 통째로 바꾼다. 감시를 걸지 못한 경로(없는 폴더 등)는 건너뛴다.
    pub fn set_targets(&self, targets: Vec<Target>) {
        let want: HashSet<(PathBuf, bool)> = targets.iter().filter_map(watch_path).collect();
        let mut st = lock(&self.0.state);
        st.targets = targets;
        if st.watcher.is_none() && !want.is_empty() {
            let tx = lock(&self.0.tx).clone();
            match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(event) = res {
                    send_raw(&tx, event);
                }
            }) {
                Ok(w) => st.watcher = Some(w),
                Err(e) => {
                    tracing::warn!("파일 감시를 열지 못했다: {e}");
                    return;
                }
            }
        }
        let State {
            watched, watcher, ..
        } = &mut *st;
        let Some(watcher) = watcher.as_mut() else {
            return;
        };
        for (path, recursive) in watched.difference(&want).cloned().collect::<Vec<_>>() {
            let _ = watcher.unwatch(&path);
            watched.remove(&(path, recursive));
        }
        for (path, recursive) in want {
            if watched.contains(&(path.clone(), recursive)) {
                continue;
            }
            let mode = if recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            match watcher.watch(&path, mode) {
                Ok(()) => {
                    watched.insert((path, recursive));
                }
                Err(e) => tracing::warn!("{}를 감시하지 못했다: {e}", path.display()),
            }
        }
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

fn send_raw(tx: &Sender<Raw>, event: notify::Event) {
    let created = match event.kind {
        EventKind::Access(_) => return,
        EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_)) => true,
        _ => false,
    };
    for path in event.paths {
        let _ = tx.send(Raw { path, created });
    }
}

fn flush_loop(rx: Receiver<Raw>, shared: Weak<Shared>) {
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        let until = Instant::now() + BATCH;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(raw) => batch.push(raw),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let targets = lock(&shared.state).targets.clone();
        let messages = group(&targets, batch);
        if messages.is_empty() {
            continue;
        }
        let mut sinks = lock(&shared.sinks);
        for message in &messages {
            sinks.retain(|sink| sink(message));
        }
    }
}

/// 실제 경로들을 워크스페이스별 알림으로 묶는다.
fn group(targets: &[Target], batch: Vec<Raw>) -> Vec<Value> {
    // 경로마다 그 사이 만들어지거나 들어왔는지.
    let mut paths: BTreeMap<PathBuf, bool> = BTreeMap::new();
    for raw in batch {
        *paths.entry(raw.path).or_default() |= raw.created;
    }
    let mut out: BTreeMap<Option<String>, Vec<Value>> = BTreeMap::new();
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
