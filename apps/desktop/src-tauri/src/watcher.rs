//! 운영체제의 파일 감시 하나를 여러 곳(파일 감시와 git 감시)이 나눠 쓴다.
//!
//! Windows는 감시 중인 폴더의 위 폴더를 누구도 옮기거나 이름을 바꾸지 못하게 한다(탐색기와 다른 프로그램도 그렇다). 그래서 통째로
//! 지켜보는 폴더가 있으면 그 안쪽은 따로 걸지 않고 그 감시의 알림을 나눠 받는다.
//!
//! 걸지 못했거나 지켜보던 폴더가 사라진 경로는 2초마다 다시 걸고, 걸리면 그 사이 놓친 것이 있을 수 있어 다시 읽기(rescan)를 알린다.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use notify::event::Flag;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// 걸지 못한 감시를 다시 거는 간격.
const RETRY: Duration = Duration::from_secs(2);

/// 지켜볼 폴더 → 통째로 보는지(아니면 한 층만).
pub type Wants = HashMap<PathBuf, bool>;

type Hear = Arc<dyn Fn(Event) + Send + Sync>;

struct Client {
    wants: Wants,
    hear: Hear,
}

/// 알림을 나누는 쪽. 감시의 콜백이 쥐므로 감시 자신을 품지 않는다(콜백에서 감시를 버리면 자기 스레드를 기다리며 멈춘다).
#[derive(Default)]
struct Ears {
    clients: Mutex<HashMap<u64, Client>>,
    /// 더 지켜보지 못하게 된 경로.
    lost: Mutex<HashSet<PathBuf>>,
}

#[derive(Default)]
struct Watched {
    watcher: Option<RecommendedWatcher>,
    on: Wants,
    failed: HashSet<PathBuf>,
}

#[derive(Default)]
struct Inner {
    ears: Arc<Ears>,
    watched: Mutex<Watched>,
}

#[derive(Clone)]
pub struct Hub(Arc<Inner>);

/// 한 곳이 받는 감시. 버리면 그만 받는다.
pub struct Watching {
    hub: Hub,
    id: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn rescan(path: PathBuf) -> Event {
    Event::new(EventKind::Other)
        .set_flag(Flag::Rescan)
        .add_path(path)
}

/// 같은 경로는 하나로(통째로 보는 것이 이긴다) 합치고, 통째로 보는 폴더의 안쪽은 뺀다.
fn merged<'a>(all: impl Iterator<Item = &'a Wants>) -> Wants {
    let mut out = Wants::new();
    for (path, recursive) in all.flatten() {
        *out.entry(path.clone()).or_default() |= recursive;
    }
    let whole: Vec<PathBuf> = out
        .iter()
        .filter(|(_, recursive)| **recursive)
        .map(|(path, _)| path.clone())
        .collect();
    out.retain(|path, _| !whole.iter().any(|w| path != w && path.starts_with(w)));
    out
}

impl Client {
    fn sees(&self, path: &Path) -> bool {
        self.wants.iter().any(|(want, recursive)| {
            path == want || path.parent() == Some(want) || (*recursive && path.starts_with(want))
        })
    }

    /// 이 곳이 받을 만큼만 남긴 알림.
    fn share(&self, event: &Event) -> Option<Event> {
        if event.need_rescan() {
            let near = |p: &PathBuf| {
                self.wants
                    .keys()
                    .any(|w| p.starts_with(w) || w.starts_with(p))
            };
            return (event.paths.is_empty() || event.paths.iter().any(near)).then(|| event.clone());
        }
        let mut event = event.clone();
        event.paths.retain(|p| self.sees(p));
        (!event.paths.is_empty()).then_some(event)
    }
}

impl Ears {
    fn deliver(&self, event: &Event) {
        let shares: Vec<(Hear, Event)> = lock(&self.clients)
            .values()
            .filter_map(|c| Some((c.hear.clone(), c.share(event)?)))
            .collect();
        for (hear, event) in shares {
            hear(event);
        }
    }

    fn handle(&self, result: notify::Result<Event>) {
        match result {
            Ok(event) => {
                // 지켜보던 폴더 자신이 사라졌으면 그 감시는 끝났다.
                if matches!(event.kind, EventKind::Remove(_)) {
                    let clients = lock(&self.clients);
                    let wanted = |p: &&PathBuf| clients.values().any(|c| c.wants.contains_key(*p));
                    lock(&self.lost).extend(event.paths.iter().filter(wanted).cloned());
                }
                self.deliver(&event);
            }
            Err(e) => lock(&self.lost).extend(e.paths),
        }
    }
}

impl Inner {
    /// 건 감시를 지금 바라는 것에 맞춘다. 새것을 먼저 걸고 남는 것을 푼다(그 사이의 알림을 놓치지 않는다).
    fn apply(&self) {
        let mut watched = lock(&self.watched);
        let Watched {
            watcher,
            on,
            failed,
        } = &mut *watched;
        for path in std::mem::take(&mut *lock(&self.ears.lost)) {
            if !path.is_dir() && on.remove(&path).is_some() {
                failed.insert(path);
            }
        }
        let want = merged(lock(&self.ears.clients).values().map(|c| &c.wants));
        failed.retain(|p| want.contains_key(p));
        if watcher.is_none() && !want.is_empty() {
            let ears = self.ears.clone();
            match notify::recommended_watcher(move |result| ears.handle(result)) {
                Ok(w) => *watcher = Some(w),
                Err(e) => {
                    tracing::warn!("파일 감시를 열지 못했다: {e}");
                    failed.extend(want.into_keys());
                    return;
                }
            }
        }
        let Some(watcher) = watcher.as_mut() else {
            return;
        };
        for (path, recursive) in &want {
            if on.get(path) == Some(recursive) {
                continue;
            }
            let mode = if *recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            match watcher.watch(path, mode) {
                Ok(()) => {
                    on.insert(path.clone(), *recursive);
                    if failed.remove(path) {
                        self.ears.deliver(&rescan(path.clone()));
                    }
                }
                Err(e) => {
                    on.remove(path);
                    // 아직 없는 폴더는 생기면 건다. 처음 켤 때의 저장 루트가 그렇다.
                    let missing = matches!(e.kind, notify::ErrorKind::PathNotFound);
                    if failed.insert(path.clone()) && !missing {
                        tracing::warn!("{}를 감시하지 못했다(다시 건다): {e}", path.display());
                    }
                }
            }
        }
        on.retain(|path, _| {
            let keep = want.contains_key(path);
            if !keep {
                let _ = watcher.unwatch(path);
            }
            keep
        });
    }

    fn retry(&self) {
        if !lock(&self.ears.lost).is_empty() || !lock(&self.watched).failed.is_empty() {
            self.apply();
        }
    }
}

impl Default for Hub {
    fn default() -> Self {
        let inner = Arc::new(Inner::default());
        let weak = Arc::downgrade(&inner);
        std::thread::Builder::new()
            .name("watch-retry".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(RETRY);
                    match weak.upgrade() {
                        Some(inner) => inner.retry(),
                        None => return,
                    }
                }
            })
            .expect("감시 스레드를 띄우지 못했다");
        Self(inner)
    }
}

impl Hub {
    /// 받을 곳을 더한다. 지켜볼 것은 `Watching::set`으로 정한다. `hear`는 감시의 스레드에서 불린다.
    pub fn join(&self, hear: impl Fn(Event) + Send + Sync + 'static) -> Watching {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let client = Client {
            wants: Wants::new(),
            hear: Arc::new(hear),
        };
        lock(&self.0.ears.clients).insert(id, client);
        Watching {
            hub: self.clone(),
            id,
        }
    }
}

impl Watching {
    /// 지켜볼 것을 통째로 바꾼다.
    pub fn set(&self, wants: Wants) {
        if let Some(client) = lock(&self.hub.0.ears.clients).get_mut(&self.id) {
            client.wants = wants;
        }
        self.hub.0.apply();
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        lock(&self.hub.0.ears.clients).remove(&self.id);
        self.hub.0.apply();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    // 잡는 결함: 열린 프로젝트 안쪽의 저장소를 따로 감시해 Windows에서 그 폴더의 이름을 바꿀 수 없다. 반대로 따로 걸지 않으면서
    // 알림도 나눠 주지 않아 그 저장소의 커밋이 화면에 보이지 않거나, 보지 않기로 한 곳(객체)까지 알린다.
    #[test]
    fn a_repository_inside_a_watched_root_is_heard_through_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = ergane_platform::path::real(dir.path()).unwrap();
        let git = root.join("pkg/.git");
        std::fs::create_dir_all(git.join("objects/ab")).unwrap();
        let hub = Hub::default();
        let files = hub.join(|_| ());
        files.set(Wants::from([(root.clone(), true)]));
        let (tx, rx) = channel();
        let commits = hub.join(move |event| {
            let _ = tx.send(event.paths);
        });
        commits.set(Wants::from([(git.clone(), false)]));

        std::fs::write(git.join("objects/ab/cd"), "x").unwrap();
        std::fs::write(git.join("HEAD"), "ref").unwrap();
        let wait = Duration::from_secs(5);
        let mut heard = Vec::new();
        while !heard.contains(&git.join("HEAD")) {
            heard.extend(rx.recv_timeout(wait).expect("HEAD가 바뀐 알림"));
        }
        assert!(!heard.contains(&git.join("objects/ab/cd")), "{heard:?}");
        std::fs::rename(root.join("pkg"), root.join("moved")).unwrap();
    }
}
