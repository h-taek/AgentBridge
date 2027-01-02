//! 붙인 호스트들의 연결 상태(spec/02 6.12절 '연결 상태', spec/03 14.1절 '붙는 순서' · '끊김').
//!
//! 호스트마다 작업 하나가 붙고, 지키고, 다시 붙는다. 사용자가 붙인 것(`by_user`)이면 물음 창을 띄우고 꺼진 원격 앱도 띄운다. 저절로
//! 붙을 때는 둘 다 하지 않는다.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ergane_shared::relay::{App, Hello as Relay, Mux, To, UNSUPPORTED, bridge};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};

use super::askpass::{self, Kind};
use super::ssh::{Failed, Program, Ssh};
use super::wire::{Caller, Hello, VERSION_MISMATCH, gone};
use crate::error::{AppError, AppResult};

/// 다시 붙는 간격. 다 쓰면 마지막 값을 되풀이한다.
const RETRY: [u64; 5] = [1, 2, 5, 10, 30];
/// `ssh`를 띄우고 중계의 첫 줄을 기다리는 시간(`Settings.second`의 배수).
const FIRST_LINE: u32 = 15;
/// 루프백은 듣는 쪽이 있으면 바로 붙는다. Windows는 없는 포트를 거절하는 데 2초가 걸린다.
const LOOPBACK_LIMIT: Duration = Duration::from_millis(200);

/// 원격에서 중계를 띄우는 명령. 앞의 것이 없으면 뒤의 것을 해 본다: `sh` · PowerShell의 것, `cmd`의 것.
pub fn relay_commands(dev: bool) -> Vec<String> {
    let flag = if dev { " --dev" } else { "" };
    vec![
        format!("ergane/bin/ergane relay{flag}"),
        format!(r#""ergane\bin\ergane.exe" relay{flag}"#),
    ]
}

/// 붙지 못했거나 끊긴 이유. 화면이 문구로 바꾼다(spec/02 6.12절 표).
#[derive(Debug, Clone, PartialEq)]
pub struct Reason {
    pub kind: &'static str,
    /// 다시 붙어 볼 만한 이유다(네트워크).
    pub retry: bool,
    pub data: Value,
}

fn reason(kind: &'static str) -> Reason {
    Reason {
        kind,
        retry: false,
        data: Value::Null,
    }
}

fn unreachable(detail: &str) -> Reason {
    let last = detail.lines().rfind(|l| !l.trim().is_empty());
    Reason {
        kind: "unreachable",
        retry: true,
        data: json!({ "detail": last }),
    }
}

/// 붙은 연결.
pub struct Live {
    pub caller: Arc<Caller>,
    ssh: Ssh,
    /// 이은 포트. 열쇠는 원격 포트다.
    ports: tokio::sync::Mutex<HashMap<u16, Port>>,
}

/// 이 기기에서 누가 듣고 있는 포트인가. Windows는 `0.0.0.0`에서 듣는 포트의 `127.0.0.1`을 겹쳐 열 수 있어, 열어 보는 것으로는 모른다.
async fn taken(port: u16) -> bool {
    let on = async |ip: &str| {
        let r = tokio::time::timeout(LOOPBACK_LIMIT, TcpStream::connect((ip, port))).await;
        matches!(r, Ok(Ok(_)))
    };
    let (v4, v6) = tokio::join!(on("127.0.0.1"), on("::1"));
    v4 || v6
}

/// `want`가 비어 있으면 그대로, 아니면 빈 포트.
async fn open_port(want: u16) -> AppResult<u16> {
    // 1024 아래는 관리자만 열 수 있다.
    if want >= 1024 && !taken(want).await {
        return Ok(want);
    }
    Ok(TcpListener::bind(("127.0.0.1", 0))
        .await?
        .local_addr()?
        .port())
}

/// 원격 포트 하나를 이은 것. 버리면 듣던 것과 이어진 연결을 함께 닫는다.
struct Port {
    local: u16,
    /// 탭이 가려던 포트가 아니라 함께 연 포트다.
    beside: bool,
    _listening: Vec<AbortOnDrop>,
}

impl Port {
    /// 이 기기의 루프백에서 `local`을 듣고, 들어온 연결마다 원격 `remote`로 통로를 연다.
    async fn open(mux: &Mux, local: u16, remote: u16, beside: bool) -> AppResult<Port> {
        let mut listeners = vec![TcpListener::bind(("127.0.0.1", local)).await?];
        // IPv6를 끈 기기도 있다.
        listeners.extend(TcpListener::bind(("::1", local)).await.ok());
        let serve = |listener: TcpListener| {
            let mux = mux.clone();
            AbortOnDrop(tokio::spawn(async move {
                let mut open = JoinSet::new();
                loop {
                    match listener.accept().await {
                        Ok((s, _)) => {
                            open.spawn(bridge(s, mux.open(To::Tcp { port: remote })));
                            while open.try_join_next().is_some() {}
                        }
                        Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                    }
                }
            }))
        };
        Ok(Port {
            local,
            beside,
            _listening: listeners.into_iter().map(serve).collect(),
        })
    }
}

impl Live {
    /// 이 호스트로 통로를 여는 곳.
    pub fn mux(&self) -> &Mux {
        &self.ssh.mux
    }

    /// 원격 `port`를 이 기기의 포트로 잇고 그 포트를 돌려준다. 이미 이었으면 그것이다. `prefer`: 끊기기 전에 쓰던 포트.
    /// 원격에서 듣는 다른 포트도 이때 함께 맞춘다(페이지가 다른 포트의 API를 부르는 경우).
    pub async fn port(&self, port: u16, prefer: Option<u16>) -> AppResult<u16> {
        let mut ports = self.ports.lock().await;
        let local = match ports.get_mut(&port) {
            Some(p) => {
                p.beside = false;
                p.local
            }
            None => {
                let local = open_port(prefer.unwrap_or(port)).await?;
                let opened = Port::open(self.mux(), local, port, false).await?;
                ports.insert(port, opened);
                local
            }
        };
        // 함께 여는 포트를 읽지 못해도 탭은 연다.
        let r = self.caller.call("ports.listening", json!({}), None).await;
        let Some(there) = r
            .ok()
            .and_then(|v| serde_json::from_value::<Vec<u16>>(v).ok())
        else {
            return Ok(local);
        };
        ports.retain(|remote, p| !p.beside || there.contains(remote));
        let mut free = JoinSet::new();
        for remote in there.into_iter().filter(|r| !ports.contains_key(r)) {
            free.spawn(async move { (!taken(remote).await).then_some(remote) });
        }
        for remote in free.join_all().await.into_iter().flatten() {
            if let Ok(p) = Port::open(self.mux(), remote, remote, true).await {
                ports.insert(remote, p);
            }
        }
        Ok(local)
    }

    /// 이은 포트를 모두 거둔다.
    pub async fn close_ports(&self) {
        self.ports.lock().await.clear();
    }
}

/// 물음을 받는 소켓의 폴더. Unix 소켓 경로는 104바이트를 넘지 못해 짧은 곳에 둔다.
struct AskDir(PathBuf);

impl AskDir {
    fn new() -> std::io::Result<AskDir> {
        let dir = crate::platform::process::short_temp_dir()
            .join(format!("ab-{}", ergane_platform::random::hex(6)?));
        ergane_platform::fs::private_dir(&dir)?;
        Ok(AskDir(dir))
    }

    fn sock(&self) -> PathBuf {
        self.0.join("a")
    }
}

impl Drop for AskDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Host {
    dir: AskDir,
    live: Mutex<Option<Arc<Live>>>,
    client_id: Mutex<Option<String>>,
    /// 마지막으로 알린 상태(새로 구독한 화면에 준다).
    state: Mutex<Value>,
    /// 지금 도는 작업. 새로 붙이거나 놓을 때 끝낸다.
    task: Mutex<Option<JoinHandle<()>>>,
    /// 중계를 띄운 명령의 자리(`Settings.commands`).
    command: AtomicUsize,
    /// 연결을 놓을 때마다 는다. 그 전에 시작한 붙기는 버린다.
    turn: AtomicU64,
}

pub struct Settings {
    pub me: Hello,
    pub program: Program,
    /// 원격에서 중계를 띄우는 명령. 차례로 해 본다.
    pub commands: Vec<String>,
    /// 다시 붙는 간격의 단위(시험은 줄인다).
    pub second: Duration,
    /// 붙을 때마다 부른다.
    pub on_ready: Box<dyn Fn(&str) + Send + Sync>,
}

/// 화면에 보낸 물음과 답을 받을 곳.
type Question = (Value, oneshot::Sender<Option<String>>);
type Listener = Arc<dyn Fn(Value) -> bool + Send + Sync>;

pub struct Hosts {
    set: Settings,
    all: Mutex<HashMap<String, Arc<Host>>>,
    /// 비밀번호 · 키 암호. 앱이 켜져 있는 동안 메모리에만 둔다.
    secrets: Mutex<HashMap<(String, String), String>>,
    questions: Mutex<HashMap<u64, Question>>,
    next: AtomicU64,
    listener: Mutex<Option<Listener>>,
}

impl Hosts {
    pub fn new(set: Settings) -> Arc<Hosts> {
        Arc::new(Hosts {
            set,
            all: Mutex::default(),
            secrets: Mutex::default(),
            questions: Mutex::default(),
            next: AtomicU64::new(1),
            listener: Mutex::default(),
        })
    }

    pub fn me(&self) -> &Hello {
        &self.set.me
    }

    pub fn all_live(&self) -> Vec<Arc<Live>> {
        self.all
            .lock()
            .expect("hosts")
            .values()
            .filter_map(|h| h.live.lock().expect("live").clone())
            .collect()
    }

    /// 상태와 물음을 받는다. 지금 상태와 답을 기다리는 물음부터 보낸다.
    pub fn listen(&self, f: Listener) {
        for h in self.all.lock().expect("hosts").values() {
            f(h.state.lock().expect("state").clone());
        }
        for (q, _) in self.questions.lock().expect("questions").values() {
            f(q.clone());
        }
        *self.listener.lock().expect("listener") = Some(f);
    }

    fn emit(&self, v: Value) {
        let f = self.listener.lock().expect("listener").clone();
        if let Some(f) = f {
            f(v);
        }
    }

    fn set_state(&self, name: &str, host: &Host, v: Value) {
        let mut v = v;
        v["type"] = json!("state");
        v["host"] = json!(name);
        *host.state.lock().expect("state") = v.clone();
        self.emit(v);
    }

    fn offline(&self, name: &str, host: &Host, why: &Reason, by_user: bool) {
        self.set_state(
            name,
            host,
            json!({
                "state": "offline", "reason": why.kind, "data": why.data, "retrying": why.retry, "byUser": by_user,
            }),
        );
    }

    fn host(&self, name: &str) -> AppResult<Arc<Host>> {
        let mut all = self.all.lock().expect("hosts");
        if let Some(h) = all.get(name) {
            return Ok(h.clone());
        }
        let h = Arc::new(Host {
            dir: AskDir::new()?,
            live: Mutex::default(),
            client_id: Mutex::default(),
            state: Mutex::new(json!({ "type": "state", "host": name, "state": "offline" })),
            task: Mutex::default(),
            command: AtomicUsize::new(0),
            turn: AtomicU64::new(0),
        });
        all.insert(name.to_owned(), h.clone());
        Ok(h)
    }

    /// 붙은 연결. 끊겼으면 `unavailable`.
    pub fn live(&self, name: &str) -> AppResult<Arc<Live>> {
        self.all
            .lock()
            .expect("hosts")
            .get(name)
            .and_then(|h| h.live.lock().expect("live").clone())
            .ok_or_else(gone)
    }

    /// 붙이기 시작한다. 이미 붙었거나 붙는 중이면, 사용자가 누른 것일 때만 처음부터 다시 한다. 꺼진 원격 앱은 여기서 시작한 첫 연결에서만
    /// 띄운다(끊긴 뒤 저절로 다시 붙을 때는 띄우지 않는다).
    pub fn connect(self: &Arc<Self>, name: &str, by_user: bool) -> AppResult<()> {
        let host = self.host(name)?;
        let mut task = host.task.lock().expect("task");
        let running = task.as_ref().is_some_and(|t| !t.is_finished());
        if running && (!by_user || host.live.lock().expect("live").is_some()) {
            return Ok(());
        }
        if let Some(t) = task.take() {
            t.abort();
        }
        let (me, name, h) = (self.clone(), name.to_owned(), host.clone());
        *task = Some(tokio::spawn(
            async move { me.keep(&name, &h, by_user).await },
        ));
        Ok(())
    }

    /// 놓아 둔 호스트를 목록에만 둔다.
    pub fn add_paused(&self, name: &str) -> AppResult<()> {
        let host = self.host(name)?;
        self.offline(name, &host, &reason("user"), false);
        Ok(())
    }

    /// 연결을 놓는다. 다시 붙지 않는다.
    pub fn release(&self, name: &str) {
        let Some(host) = self.all.lock().expect("hosts").get(name).cloned() else {
            return;
        };
        self.stop(&host);
        self.offline(name, &host, &reason("user"), true);
    }

    /// 연결을 놓고 목록에서 뺀다. 기억한 비밀번호도 버린다.
    pub fn forget(&self, name: &str) {
        self.release(name);
        self.all.lock().expect("hosts").remove(name);
        self.secrets
            .lock()
            .expect("secrets")
            .retain(|(h, _), _| h != name);
    }

    fn stop(&self, host: &Host) {
        if let Some(t) = host.task.lock().expect("task").take() {
            t.abort();
        }
        let mut live = host.live.lock().expect("live");
        host.turn.fetch_add(1, Ordering::Relaxed);
        if let Some(live) = live.take() {
            // 아직 답을 기다리는 명령이 이 연결을 쥐고 있어도 끝낸다.
            live.ssh.end();
        }
    }

    /// 앱이 끝날 때.
    pub fn close(&self) {
        for (_, h) in self.all.lock().expect("hosts").drain() {
            self.stop(&h);
        }
    }

    pub fn answer(&self, id: u64, answer: Option<String>) {
        if let Some((_, tx)) = self.questions.lock().expect("questions").remove(&id) {
            let _ = tx.send(answer);
        }
    }

    /// 붙이고, 지키고, 네트워크가 끊기면 다시 붙인다.
    async fn keep(self: &Arc<Self>, name: &str, host: &Arc<Host>, by_user: bool) {
        let mut by_user = by_user;
        let mut launch = true;
        let mut failures = 0;
        loop {
            if failures == 0 {
                self.set_state(
                    name,
                    host,
                    json!({ "state": "connecting", "byUser": by_user }),
                );
            }
            let why = match self.attach(name, host, by_user, launch).await {
                Ok(live) => {
                    failures = 0;
                    launch = false;
                    let why = self.watch(&live).await;
                    *host.live.lock().expect("live") = None;
                    why
                }
                Err(why) => why,
            };
            // 사용자가 누른 첫 시도가 실패하면 되풀이하지 않는다. 한 번 붙었던 연결과 저절로 붙는 연결은 계속 해 본다.
            let retry = why.retry && !(by_user && failures == 0 && why.kind != "network");
            self.offline(name, host, &Reason { retry, ..why }, by_user);
            if !retry {
                return;
            }
            let wait = RETRY[failures.min(RETRY.len() - 1)];
            tokio::time::sleep(self.set.second * wait as u32).await;
            failures += 1;
            by_user = false;
        }
    }

    /// 붙은 연결이 끝날 때까지 지켜본다.
    async fn watch(&self, live: &Live) -> Reason {
        let network = Reason {
            kind: "network",
            retry: true,
            data: Value::Null,
        };
        tokio::select! {
            () = live.mux().closed() => return network,
            () = live.caller.closed() => {}
        }
        // 원격 앱의 통로가 닫혔다. 네트워크가 끊겨 `ssh`가 곧 끝나는 것이면 그쪽이 이유다.
        let ended = tokio::time::timeout(self.set.second, live.mux().closed());
        if ended.await.is_ok() {
            return network;
        }
        live.ssh.end();
        reason("app-off")
    }

    async fn attach(
        self: &Arc<Self>,
        name: &str,
        host: &Arc<Host>,
        by_user: bool,
        launch: bool,
    ) -> Result<Arc<Live>, Reason> {
        let turn = host.turn.load(Ordering::Relaxed);
        let (ssh, hello) = self.dial(name, host, by_user).await?;
        let app = match hello.app {
            Some(app) => app,
            None if launch => self.launch(&ssh.mux).await?,
            None => return Err(reason("app-off")),
        };
        self.check_device(name, &app.client_id)?;
        if app.version != self.set.me.version {
            return Err(self.version_reason(&app.version));
        }
        let caller = Caller::connect(&ssh.mux, &self.set.me).await.map_err(|e| {
            if e.kind == VERSION_MISMATCH {
                let theirs = e.data.as_ref().and_then(|d| d["version"].as_str());
                self.version_reason(theirs.unwrap_or_default())
            } else {
                unreachable(&e.message)
            }
        })?;
        *host.client_id.lock().expect("client id") = Some(app.client_id);
        let live = Arc::new(Live {
            caller,
            ssh,
            ports: tokio::sync::Mutex::default(),
        });
        {
            let mut slot = host.live.lock().expect("live");
            // 붙는 사이 사용자가 연결을 끊었다.
            if host.turn.load(Ordering::Relaxed) != turn {
                return Err(reason("user"));
            }
            *slot = Some(live.clone());
        }
        (self.set.on_ready)(name);
        self.set_state(
            name,
            host,
            json!({ "state": "ready", "home": app.home, "byUser": by_user }),
        );
        Ok(live)
    }

    /// 중계와 잇는다. 지난번에 된 명령부터 해 본다.
    async fn dial(
        self: &Arc<Self>,
        name: &str,
        host: &Host,
        by_user: bool,
    ) -> Result<(Ssh, Relay), Reason> {
        let known = host.command.load(Ordering::Relaxed);
        let rest = (0..self.set.commands.len()).filter(|i| *i != known);
        for i in std::iter::once(known).chain(rest) {
            let command = &self.set.commands[i];
            match self.start(name, &host.dir.sock(), command, by_user).await? {
                Ok(started) => {
                    host.command.store(i, Ordering::Relaxed);
                    return Ok(started);
                }
                Err(Failed::NoCommand) => {}
                Err(Failed::Version) => return Err(self.version_reason("")),
                Err(Failed::Ssh(e)) => {
                    return Err(if e.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
                        reason("host-key-changed")
                    } else if e.contains("Permission denied") {
                        reason("auth")
                    } else {
                        unreachable(&e)
                    });
                }
            }
        }
        Err(reason("app-missing"))
    }

    /// `ssh` 하나를 띄우고, 중계의 첫 줄이 올 때까지 그 물음에 답한다.
    async fn start(
        self: &Arc<Self>,
        name: &str,
        sock: &Path,
        command: &str,
        by_user: bool,
    ) -> Result<Result<(Ssh, Relay), Failed>, Reason> {
        let fail = |e: AppError| unreachable(&e.message);
        let stopped: Arc<Mutex<Option<&'static str>>> = Arc::default();
        let give_up = Arc::new(Notify::new());
        let asked: Arc<Mutex<HashSet<String>>> = Arc::default();
        let (asking, waiting) = watch::channel(0);
        let (me, n, st, gu) = (
            self.clone(),
            name.to_owned(),
            stopped.clone(),
            give_up.clone(),
        );
        let (asks, task) = askpass::listen(sock, move |prompt| {
            let (me, n, st, gu, asked) =
                (me.clone(), n.clone(), st.clone(), gu.clone(), asked.clone());
            let asking = asking.clone();
            async move {
                asking.send_modify(|n| *n += 1);
                let again = !asked.lock().expect("asked").insert(prompt.clone());
                let r = me.resolve(&n, prompt, again, by_user).await;
                if let Err(why) = r {
                    *st.lock().expect("stopped") = Some(why);
                    gu.notify_one();
                }
                asking.send_modify(|n| *n -= 1);
                r.ok()
            }
        })
        .map_err(|e| fail(e.into()))?;
        let _asks = AbortOnDrop(task);

        let limit = self.set.second * FIRST_LINE;
        let started = tokio::select! {
            r = Ssh::start(&self.set.program, name, command, &asks, waiting, limit) => r.map_err(fail)?,
            () = give_up.notified() => {
                let why = stopped.lock().expect("stopped").unwrap_or("cancelled");
                return Err(reason(why));
            }
        };
        // 답을 주지 않아 `ssh`가 먼저 끝났으면 그것이 이유다.
        match *stopped.lock().expect("stopped") {
            Some(why) if started.is_err() => Err(reason(why)),
            _ => Ok(started),
        }
    }

    /// 꺼져 있는 원격 앱을 띄운다.
    async fn launch(&self, mux: &Mux) -> Result<App, Reason> {
        mux.launch().await.map_err(|why| match why.as_str() {
            _ if mux.is_closed() => unreachable("원격 연결이 끊겼다"),
            UNSUPPORTED => reason("app-off"),
            "app-missing" => reason("app-missing"),
            _ => reason("app-launch"),
        })
    }

    /// 버전이 다르다. 어느 쪽을 업데이트해야 하는지(`hostOlder`)까지 정해 보낸다.
    fn version_reason(&self, theirs: &str) -> Reason {
        let mine = &self.set.me.version;
        let older = ergane_shared::version::compare_versions(theirs, mine).is_lt();
        Reason {
            data: json!({ "version": theirs, "mine": mine, "hostOlder": older }),
            ..reason("version")
        }
    }

    fn check_device(&self, name: &str, id: &str) -> Result<(), Reason> {
        if id == self.set.me.client_id {
            return Err(reason("same-device"));
        }
        let other = self
            .all
            .lock()
            .expect("hosts")
            .iter()
            .find(|(n, h)| {
                *n != name
                    && h.live.lock().expect("live").is_some()
                    && h.client_id.lock().expect("client id").as_deref() == Some(id)
            })
            .map(|(n, _)| n.clone());
        match other {
            Some(n) => Err(Reason {
                data: json!({ "as": n }),
                ..reason("same-device")
            }),
            None => Ok(()),
        }
    }

    /// `ssh`의 물음 하나에 답을 찾는다. `again`: 이번 시도에서 같은 물음이 또 왔다(앞 답이 틀렸다).
    async fn resolve(
        &self,
        host: &str,
        prompt: String,
        again: bool,
        by_user: bool,
    ) -> Result<String, &'static str> {
        let kind = askpass::kind_of(&prompt);
        let key = (host.to_owned(), prompt.clone());
        if kind == Kind::Secret {
            let mut secrets = self.secrets.lock().expect("secrets");
            if again {
                secrets.remove(&key);
            } else if let Some(s) = secrets.get(&key) {
                return Ok(s.clone());
            }
        }
        if !by_user {
            return Err("login-needed");
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        let q = json!({
            "type": "question", "id": id, "host": host, "prompt": prompt, "again": again,
            "kind": if kind == Kind::Secret { "secret" } else { "host-key" },
        });
        self.questions
            .lock()
            .expect("questions")
            .insert(id, (q.clone(), tx));
        let _drop = Asked(self, id);
        self.emit(q);
        let answer = rx.await.ok().flatten().ok_or("cancelled")?;
        if kind == Kind::Secret {
            self.secrets
                .lock()
                .expect("secrets")
                .insert(key, answer.clone());
        }
        Ok(answer)
    }
}

/// 물음이 답 없이 끝나면(연결을 그만둠) 화면의 창도 닫는다.
struct Asked<'a>(&'a Hosts, u64);

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        self.0.questions.lock().expect("questions").remove(&self.1);
        self.0
            .emit(json!({ "type": "question-closed", "id": self.1 }));
    }
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
