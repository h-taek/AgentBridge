//! 색인 프로세스 띄우기 · 줄 세우기 · 멈추기와 파일 감시(spec/03 3.11절).
//!
//! 색인은 기기에서 한 번에 하나만 돈다. 부탁은 줄에 서고, 명령이나 화면이 기다리는 것은 앞으로 간다. 부탁한 뒤에 시작한
//! 색인이 끝나야 그 부탁이 끝난다. 도는 중에 온 부탁은 그 색인이 못 본 변경이 있을 수 있어 한 번 더 돈다.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ergane_platform::process::{Launch, Prepare as _};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Notify, mpsc, oneshot};

use super::index::{Progress, remove};
use super::lang::resolve::is_manifest;
use super::lang::source_of;
use crate::core::{Core, HostId, WeakCore};
use crate::protocol::{Event, GraphChanged, GraphState};

/// 색인 프로세스로 띄울 실행 파일을 바꾸는 환경 변수. 없으면 이 core의 실행 파일이다.
pub const INDEXER_ENV: &str = "ERGANE_GRAPH_INDEXER";
/// 화면에 진행을 알리는 간격.
const TELL_EVERY: Duration = Duration::from_millis(200);
/// 파일 변경이 이만큼 멈추면 갱신한다.
const QUIET: Duration = Duration::from_millis(300);
/// 실패 문구에 싣는 표준 오류의 상한.
const STDERR_MAX: u64 = 4_000;

/// 색인할 폴더와 색인 파일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub ws: String,
    pub root: PathBuf,
    pub db: PathBuf,
    /// 색인이 없으면 복사해 시작할 색인(격리 서브).
    pub from: Option<PathBuf>,
}

/// 색인이 끝나지 않은 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// 설정이 꺼졌거나, 지우는 중이거나, core가 내려간다.
    Off,
    Failed(String),
}

struct Job {
    target: Target,
    waiters: Vec<oneshot::Sender<Result<(), Stop>>>,
}

struct Running {
    target: Target,
    cancel: Arc<Notify>,
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<Job>,
    running: Option<Running>,
    /// 줄을 비우는 작업이 떠 있다.
    working: bool,
    closed: bool,
    /// 색인 파일마다 읽은 수와 전체 수.
    counts: HashMap<PathBuf, (usize, usize)>,
    /// 화면마다 연 워크스페이스.
    hosts: HashMap<HostId, Vec<String>>,
    /// 코드 그래프 화면을 연 (화면, 워크스페이스).
    opens: Vec<(HostId, String)>,
    watchers: HashMap<String, notify::RecommendedWatcher>,
}

#[derive(Default)]
pub struct Jobs {
    inner: Mutex<Inner>,
    /// 색인 프로세스가 도는 동안 쥔다.
    turn: tokio::sync::Mutex<()>,
}

impl Jobs {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().expect("graph jobs")
    }

    /// 읽은 수와 전체 수.
    pub fn count(&self, db: &Path) -> (usize, usize) {
        self.lock().counts.get(db).copied().unwrap_or_default()
    }

    /// 색인을 부탁한다. `front`면 줄의 맨 앞에 세운다.
    pub fn request(
        self: &Arc<Self>,
        core: &Core,
        target: Target,
        front: bool,
    ) -> oneshot::Receiver<Result<(), Stop>> {
        let (tx, rx) = oneshot::channel();
        let mut i = self.lock();
        if i.closed || !core.settings().code_graph_enabled {
            let _ = tx.send(Err(Stop::Off));
            return rx;
        }
        let at = i.queue.iter().position(|j| j.target.db == target.db);
        let mut job = at.and_then(|at| i.queue.remove(at)).unwrap_or(Job {
            target,
            waiters: Vec::new(),
        });
        job.waiters.push(tx);
        match at {
            _ if front => i.queue.push_front(job),
            Some(at) => i.queue.insert(at, job),
            None => i.queue.push_back(job),
        }
        if !i.working {
            i.working = true;
            tokio::spawn(work(self.clone(), core.downgrade()));
        }
        rx
    }

    /// `which`에 맞는 색인을 줄에서 빼고, 돌고 있으면 멈춘다.
    /// 돌던 것이 있었으면 그것이 끝날 때까지 기다린다.
    async fn cancel(&self, which: impl Fn(&Target) -> bool) {
        if self.signal(which) {
            drop(self.turn.lock().await);
        }
    }

    /// `cancel`과 같고 기다리지 않는다. 돌던 것이 있었으면 참이다.
    fn signal(&self, which: impl Fn(&Target) -> bool) -> bool {
        let mut i = self.lock();
        let (gone, kept) = std::mem::take(&mut i.queue)
            .into_iter()
            .partition::<Vec<_>, _>(|j| which(&j.target));
        i.queue = kept.into();
        for w in gone.into_iter().flat_map(|j| j.waiters) {
            let _ = w.send(Err(Stop::Off));
        }
        let running = i.running.as_ref().filter(|r| which(&r.target));
        if let Some(r) = running {
            r.cancel.notify_one();
        }
        running.is_some()
    }

    /// 색인을 멈추고 색인 파일을 지운다.
    pub async fn forget(&self, db: &Path) {
        self.cancel(|t| t.db == db).await;
        self.lock().counts.remove(db);
        remove(db);
    }

    /// 워크스페이스를 지우기 전에 그 색인을 모두 멈춘다.
    pub async fn leave(&self, ws: &str) {
        self.lock().watchers.remove(ws);
        self.cancel(|t| t.ws == ws).await;
    }

    /// core가 내려간다.
    pub async fn close(&self) {
        {
            let mut i = self.lock();
            i.closed = true;
            i.watchers.clear();
        }
        self.cancel(|_| true).await;
    }

    /// 화면이 연 워크스페이스. 새로 열린 것을 연 순서대로 색인한다.
    pub fn host_workspaces(self: &Arc<Self>, core: &Core, host: HostId, all: Vec<String>) {
        // 이미 끊긴 화면이면 적지 않는다(끊김 처리가 이 뒤에 와야 치운다).
        let new = core.if_host_alive(&host, || {
            let mut i = self.lock();
            let known = |ws: &String| i.hosts.values().flatten().any(|w| w == ws);
            let new: Vec<String> = all.iter().filter(|ws| !known(ws)).cloned().collect();
            i.hosts.insert(host.clone(), all);
            new
        });
        for ws in new.unwrap_or_default() {
            self.start(core, &ws);
        }
    }

    fn start(self: &Arc<Self>, core: &Core, ws: &str) {
        // 지우는 중인 워크스페이스는 색인하지 않는다 — 색인 쓰기가 지운 폴더를 다시 만든다.
        if core.workspace_deleting(ws) {
            return;
        }
        if let Some(t) = super::workspace_target(core, ws) {
            drop(self.request(core, t, false));
        }
    }

    pub fn detach(&self, host: &str) {
        let mut i = self.lock();
        i.hosts.remove(host);
        i.opens.retain(|(h, _)| h != host);
        i.stop_unwatched();
    }

    /// 코드 그래프 화면을 열었다. 그 워크스페이스의 파일을 감시하고 바로 갱신한다.
    pub fn open(self: &Arc<Self>, core: &Core, host: HostId, target: Target) {
        let ws = target.ws.clone();
        let alive = core.if_host_alive(&host, || {
            let mut i = self.lock();
            if !i.opens.iter().any(|(h, w)| *h == host && *w == ws) {
                i.opens.push((host.clone(), ws));
            }
        });
        if alive.is_none() {
            return;
        }
        self.watch(core, &target);
        drop(self.request(core, target, true));
    }

    pub fn close_view(&self, host: &str, ws: &str) {
        let mut i = self.lock();
        i.opens.retain(|(h, w)| !(h == host && w == ws));
        i.stop_unwatched();
    }

    fn watch(self: &Arc<Self>, core: &Core, target: &Target) {
        let mut i = self.lock();
        // 그사이 화면이 닫혔으면 걸지 않는다.
        let open = i.opens.iter().any(|(_, w)| *w == target.ws);
        if i.closed || !open || i.watchers.contains_key(&target.ws) {
            return;
        }
        let (tx, rx) = mpsc::unbounded_channel();
        match watcher(&target.root, tx) {
            Ok(w) => {
                i.watchers.insert(target.ws.clone(), w);
                tokio::spawn(follow(self.clone(), core.downgrade(), target.clone(), rx));
            }
            Err(e) => tracing::warn!(ws = target.ws, "코드 그래프의 파일 감시를 걸지 못했다: {e}"),
        }
    }

    /// 설정이 바뀌었다. 끄면 모두 멈추고, 켜면 열린 워크스페이스를 색인한다.
    pub fn settings_changed(self: &Arc<Self>, core: &Core, was_on: bool) {
        let on = core.settings().code_graph_enabled;
        if on == was_on {
            return;
        }
        if !on {
            self.signal(|_| true);
        }
        let (all, views) = {
            let i = self.lock();
            let all: BTreeSet<String> = i.hosts.values().flatten().cloned().collect();
            let views: BTreeSet<String> = i.opens.iter().map(|(_, w)| w.clone()).collect();
            (all, views)
        };
        for ws in all.iter().filter(|_| on) {
            self.start(core, ws);
        }
        for ws in views.iter().filter(|_| !on) {
            self.tell(core, ws, GraphState::Off, (0, 0));
        }
    }

    /// 코드 그래프 화면을 연 화면에만 알린다.
    fn tell(&self, core: &Core, ws: &str, state: GraphState, (done, total): (usize, usize)) {
        let hosts: Vec<HostId> = {
            let i = self.lock();
            let of = i.opens.iter().filter(|(_, w)| w == ws);
            of.map(|(h, _)| h.clone()).collect()
        };
        for h in hosts {
            core.emit_to(
                &h,
                Event::GraphChanged(GraphChanged {
                    workspace_id: ws.to_owned(),
                    state,
                    done,
                    total,
                }),
            );
        }
    }
}

impl Inner {
    fn stop_unwatched(&mut self) {
        let opens = &self.opens;
        self.watchers
            .retain(|ws, _| opens.iter().any(|(_, w)| w == ws));
    }
}

/// 줄이 빌 때까지 하나씩 돌린다.
async fn work(jobs: Arc<Jobs>, weak: WeakCore) {
    loop {
        let turn = jobs.turn.lock().await;
        let cancel = Arc::new(Notify::new());
        let job = {
            let mut i = jobs.lock();
            let Some(job) = i.queue.pop_front() else {
                i.working = false;
                return;
            };
            i.running = Some(Running {
                target: job.target.clone(),
                cancel: cancel.clone(),
            });
            job
        };
        let done = run(&jobs, &weak, &job.target, &cancel).await;
        jobs.lock().running = None;
        if let Err(Stop::Failed(why)) = &done {
            tracing::warn!(ws = job.target.ws, "코드 색인 실패: {why}");
        }
        for w in job.waiters {
            let _ = w.send(done.clone());
        }
        drop(turn);
    }
}

/// 색인 프로세스가 끝날 때까지. 파일을 읽다 중단되면 읽던 파일을 건너뛰게 해 다시 띄운다.
async fn run(jobs: &Jobs, weak: &WeakCore, t: &Target, cancel: &Notify) -> Result<(), Stop> {
    let mut skip = BTreeSet::new();
    loop {
        let (program, first) = {
            let core = weak.upgrade().ok_or(Stop::Off)?;
            let given = core.process_env().get(INDEXER_ENV).map(PathBuf::from);
            let db = t.db.clone();
            let ready = tokio::task::spawn_blocking(move || super::query::is_ready(&db)).await;
            (
                given.unwrap_or_else(|| core.exe_path()),
                !ready.unwrap_or(false),
            )
        };
        let reading = once(jobs, weak, t, cancel, &program, &skip, first).await?;
        if reading.is_empty() {
            return Ok(());
        }
        tracing::warn!(
            ws = t.ws,
            "색인이 중단되어 읽던 파일을 건너뛴다: {reading:?}"
        );
        // 건너뛰라고 한 파일은 다시 읽지 않으므로 되풀이는 파일 수를 넘지 않는다.
        let before = skip.len();
        skip.extend(reading);
        if skip.len() == before {
            return Err(Stop::Failed("같은 파일에서 다시 중단됐다".to_owned()));
        }
    }
}

/// 한 번 띄운다. 끝까지 갔으면 빈 목록, 파일을 읽다 중단됐으면 읽던 파일들.
async fn once(
    jobs: &Jobs,
    weak: &WeakCore,
    t: &Target,
    cancel: &Notify,
    program: &Path,
    skip: &BTreeSet<String>,
    first: bool,
) -> Result<BTreeSet<String>, Stop> {
    let failed = |e: std::io::Error| Stop::Failed(e.to_string());
    let mut cmd = Command::new(program);
    cmd.arg("graph-index").arg("--root").arg(&t.root);
    cmd.arg("--db").arg(&t.db);
    if let Some(from) = &t.from {
        cmd.arg("--from").arg(from);
    }
    for p in skip {
        cmd.arg("--skip").arg(p);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .prepare(Launch::Child)
        .spawn()
        .map_err(failed)?;
    let mut lines = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
    let mut stderr = child.stderr.take().expect("piped stderr");
    let mut reading = BTreeSet::new();
    let watch = async {
        let mut told: Option<Instant> = None;
        while let Some(line) = lines.next_line().await? {
            match serde_json::from_str(&line) {
                Ok(Progress::Begin(p)) => {
                    reading.insert(p);
                }
                Ok(Progress::End(p)) => {
                    reading.remove(&p);
                }
                Ok(Progress::Count { done, total }) => {
                    jobs.lock().counts.insert(t.db.clone(), (done, total));
                    if first && told.is_none_or(|x| x.elapsed() >= TELL_EVERY) {
                        told = Some(Instant::now());
                        if let Some(core) = weak.upgrade() {
                            jobs.tell(&core, &t.ws, GraphState::Indexing, (done, total));
                        }
                    }
                }
                Ok(Progress::Finished { changed }) => {
                    let n = jobs.count(&t.db);
                    if let Some(core) = weak.upgrade().filter(|_| changed || first) {
                        jobs.tell(&core, &t.ws, GraphState::Ready, n);
                    }
                }
                Err(_) => {}
            }
        }
        Ok(())
    };
    let errors = async {
        let mut text = Vec::new();
        (&mut stderr)
            .take(STDERR_MAX)
            .read_to_end(&mut text)
            .await?;
        // 남은 것도 읽어 버려야 프로세스가 쓰다가 막히지 않는다.
        tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await?;
        Ok::<_, std::io::Error>(text)
    };
    let read = async { tokio::try_join!(watch, errors) };
    let ((), text) = tokio::select! {
        r = read => r.map_err(failed)?,
        () = cancel.notified() => {
            // 끝난 것까지 본다. 색인 파일을 지우려고 멈춘 것일 수 있다.
            let _ = child.kill().await;
            return Err(Stop::Off);
        }
    };
    let status = child.wait().await.map_err(failed)?;
    if status.success() {
        return Ok(BTreeSet::new());
    }
    // 신호로 죽었거나(Windows에서는 음수인 예외 번호) 패닉(101)이면 읽던 파일 탓이다. 나머지 종료 코드는 스스로 알린 오류다.
    if status.code().is_none_or(|c| c == 101 || c < 0) && !reading.is_empty() {
        return Ok(reading);
    }
    let text = String::from_utf8_lossy(&text);
    Err(Stop::Failed(match text.trim() {
        "" => format!("색인 프로세스가 {status}로 끝났다"),
        why => why.to_owned(),
    }))
}

/// 색인에 드는 파일이 바뀔 때마다 알리는 감시.
fn watcher(
    root: &Path,
    tx: mpsc::UnboundedSender<()>,
) -> notify::Result<notify::RecommendedWatcher> {
    use notify::Watcher;
    // 감시가 주는 경로는 링크를 푼 것이다.
    let real = ergane_platform::path::real(root).unwrap_or_else(|_| root.to_owned());
    let base = real.clone();
    let mut w = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
        let Ok(ev) = ev else { return };
        if !ev.kind.is_access() && ev.paths.iter().any(|p| matters(&base, p)) {
            let _ = tx.send(());
        }
    })?;
    w.watch(&real, notify::RecursiveMode::Recursive)?;
    Ok(w)
}

/// 이 파일이 바뀌면 색인이 달라질 수 있는가. 숨김 폴더(`.git` 등)는 색인하지 않는다.
fn matters(root: &Path, path: &Path) -> bool {
    let Some(p) = path.strip_prefix(root).ok().and_then(super::slashed) else {
        return false;
    };
    let hidden = p.split('/').any(|part| part.starts_with('.'));
    p.ends_with(".gitignore") || !hidden && (source_of(&p).is_some() || is_manifest(&p))
}

/// 변경이 멈출 때마다 갱신을 부탁한다. 감시가 사라지면 끝난다.
async fn follow(
    jobs: Arc<Jobs>,
    weak: WeakCore,
    target: Target,
    mut rx: mpsc::UnboundedReceiver<()>,
) {
    while rx.recv().await.is_some() {
        while let Ok(Some(())) = tokio::time::timeout(QUIET, rx.recv()).await {}
        let Some(core) = weak.upgrade() else { return };
        drop(jobs.request(&core, target.clone(), true));
    }
}

#[cfg(test)]
mod tests;
