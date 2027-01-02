//! 붙인 호스트들의 연결 상태(spec/02 6.12절 '연결 상태', spec/03 14.1절 '붙는 순서' · '끊김').
//!
//! 호스트마다 작업 하나가 붙고, 지키고, 다시 붙는다. 사용자가 붙인 것(`by_user`)이면 물음 창을 띄우고 꺼진 원격 앱도 띄운다. 저절로
//! 붙을 때는 둘 다 하지 않는다.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};

use super::askpass::{self, Kind};
use super::ssh::{Master, Program, SocketDir};
use super::wire::{Caller, Hello, VERSION_MISMATCH, gone};
use crate::error::{AppError, AppResult};

/// 다시 붙는 간격. 다 쓰면 마지막 값을 되풀이한다.
const RETRY: [u64; 5] = [1, 2, 5, 10, 30];
const LAUNCH_LIMIT: Duration = Duration::from_secs(30);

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
    pub master: tokio::sync::Mutex<Master>,
    /// 이은 포트. 열쇠는 원격 포트다.
    ports: tokio::sync::Mutex<HashMap<u16, Port>>,
}

/// 이 기기에서 누가 듣고 있는 포트인가. `ssh`는 겹쳐도 성공으로 답하며 있던 서버를 가리므로(research/17 2절) 직접 본다.
async fn taken(port: u16) -> bool {
    let on = |ip: &'static str| tokio::net::TcpStream::connect((ip, port));
    on("127.0.0.1").await.is_ok() || on("::1").await.is_ok()
}

/// `want`가 비어 있으면 그대로, 아니면 빈 포트.
async fn open_port(want: u16) -> AppResult<u16> {
    // 1024 아래는 관리자만 열 수 있다.
    if want >= 1024 && !taken(want).await {
        return Ok(want);
    }
    Ok(tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await?
        .local_addr()?
        .port())
}

/// 원격 포트 하나를 이은 것.
struct Port {
    local: u16,
    /// 탭이 가려던 포트가 아니라 함께 연 포트다.
    beside: bool,
}

impl Live {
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
                self.forward(local, port).await?;
                let beside = false;
                ports.insert(port, Port { local, beside });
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
        let gone: Vec<u16> = ports
            .iter()
            .filter(|(remote, p)| p.beside && !there.contains(remote))
            .map(|(remote, _)| *remote)
            .collect();
        for remote in gone {
            self.unforward(remote, remote).await;
            ports.remove(&remote);
        }
        for remote in there {
            if ports.contains_key(&remote) || taken(remote).await {
                continue;
            }
            if self.forward(remote, remote).await.is_ok() {
                let (local, beside) = (remote, true);
                ports.insert(remote, Port { local, beside });
            }
        }
        Ok(local)
    }

    /// 이은 포트를 모두 거둔다.
    pub async fn close_ports(&self) {
        let mut ports = self.ports.lock().await;
        for (remote, p) in ports.drain() {
            self.unforward(p.local, remote).await;
        }
    }

    async fn forward(&self, local: u16, remote: u16) -> AppResult<()> {
        let to = format!("localhost:{remote}");
        let master = self.master.lock().await;
        master.forward(&local.to_string(), &to).await
    }

    async fn unforward(&self, local: u16, remote: u16) {
        let to = format!("localhost:{remote}");
        let master = self.master.lock().await;
        let _ = master.unforward(&local.to_string(), &to).await;
    }
}

struct Host {
    dir: SocketDir,
    live: Mutex<Option<Arc<Live>>>,
    client_id: Mutex<Option<String>>,
    /// 마지막으로 알린 상태(새로 구독한 화면에 준다).
    state: Mutex<Value>,
    /// 지금 도는 작업. 새로 붙이거나 놓을 때 끝낸다.
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    ssh_pid: Mutex<Option<u32>>,
    /// 연결을 놓을 때마다 는다. 그 전에 시작한 붙기는 버린다.
    turn: AtomicU64,
}

pub struct Settings {
    pub me: Hello,
    pub program: Program,
    /// 원격 저장 루트. `/`로 시작하지 않으면 원격 홈 아래다.
    pub root: String,
    pub bundle: String,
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
            dir: SocketDir::new()?,
            live: Mutex::default(),
            client_id: Mutex::default(),
            state: Mutex::new(json!({ "type": "state", "host": name, "state": "offline" })),
            task: Mutex::default(),
            ssh_pid: Mutex::default(),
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

    /// 포워딩한 소켓이 놓이는 자리. 끊겨도 바뀌지 않는다.
    pub fn socket(&self, name: &str, which: &str) -> AppResult<PathBuf> {
        Ok(self.host(name)?.dir.path(which))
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
        *live = None;
        drop(live);
        if let Some(pid) = host.ssh_pid.lock().expect("pid").take() {
            // SAFETY: 우리가 띄운 `ssh`에 끝내라는 신호를 보낸다.
            unsafe { libc::kill(pid as i32, libc::SIGTERM) };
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
            // 그 `ssh`는 끝났다. 같은 번호를 받은 다른 프로세스에 신호를 보내지 않게 잊는다.
            host.ssh_pid.lock().expect("pid").take();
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
        // 포워딩을 더할 때 마스터를 쓰므로 오래 잠그지 않는다.
        let ended = async {
            while !live.master.lock().await.has_ended() {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        tokio::select! {
            () = ended => return network,
            () = live.caller.closed() => {}
        }
        // 원격 앱의 소켓이 닫혔다. 네트워크가 끊겨 `ssh`가 곧 끝나는 것이면 그쪽이 이유다.
        for _ in 0..5 {
            tokio::time::sleep(self.set.second / 5).await;
            if live.master.lock().await.has_ended() {
                return network;
            }
        }
        reason("app-off")
    }

    async fn attach(
        self: &Arc<Self>,
        name: &str,
        host: &Arc<Host>,
        by_user: bool,
        launch: bool,
    ) -> Result<Arc<Live>, Reason> {
        let fail = |e: AppError| unreachable(&e.message);
        let turn = host.turn.load(Ordering::Relaxed);
        let stopped: Arc<Mutex<Option<&'static str>>> = Arc::default();
        let give_up = Arc::new(Notify::new());
        let asked: Arc<Mutex<HashSet<String>>> = Arc::default();
        let (me, n, st, gu) = (
            self.clone(),
            name.to_owned(),
            stopped.clone(),
            give_up.clone(),
        );
        let asking = askpass::listen(&host.dir.path("a"), move |prompt| {
            let (me, n, st, gu, asked) =
                (me.clone(), n.clone(), st.clone(), gu.clone(), asked.clone());
            async move {
                let again = !asked.lock().expect("asked").insert(prompt.clone());
                let r = me.resolve(&n, prompt, again, by_user).await;
                if let Err(why) = r {
                    *st.lock().expect("stopped") = Some(why);
                    gu.notify_one();
                }
                r.ok()
            }
        })
        .map_err(|e| fail(e.into()))?;
        let _asking = AbortOnDrop(asking);

        let started = tokio::select! {
            r = Master::start(&self.set.program, name, &host.dir) => r.map_err(fail)?,
            () = give_up.notified() => {
                let why = stopped.lock().expect("stopped").unwrap_or("cancelled");
                return Err(reason(why));
            }
        };
        let master = started.map_err(|e| {
            if let Some(why) = *stopped.lock().expect("stopped") {
                reason(why)
            } else if e.0.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
                reason("host-key-changed")
            } else if e.0.contains("Permission denied") {
                reason("auth")
            } else {
                unreachable(&e.0)
            }
        })?;
        *host.ssh_pid.lock().expect("pid") = master.pid();

        let (home, info) = self.find_app(&master, launch).await?;
        let id = info["clientId"].as_str().unwrap_or_default().to_owned();
        self.check_device(name, &id)?;
        let version = info["version"].as_str().unwrap_or_default();
        if version != self.set.me.version {
            return Err(self.version_reason(version));
        }

        let root = if self.set.root.starts_with('/') {
            self.set.root.clone()
        } else {
            format!("{home}/{}", self.set.root)
        };
        for sock in ["desktop", "core"] {
            let from = host.dir.path(sock);
            let _ = std::fs::remove_file(&from);
            master
                .forward(&from.to_string_lossy(), &format!("{root}/{sock}.sock"))
                .await
                .map_err(fail)?;
        }
        let caller = Caller::connect(&host.dir.path("desktop"), &self.set.me)
            .await
            .map_err(|e| {
                if e.kind == VERSION_MISMATCH {
                    self.version_reason(
                        e.data
                            .as_ref()
                            .and_then(|d| d["version"].as_str())
                            .unwrap_or_default(),
                    )
                } else {
                    fail(e)
                }
            })?;
        *host.client_id.lock().expect("client id") = Some(id);
        let live = Arc::new(Live {
            caller,
            master: tokio::sync::Mutex::new(master),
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
            json!({ "state": "ready", "home": home, "byUser": by_user }),
        );
        Ok(live)
    }

    /// 도는 원격 앱의 정보. 꺼져 있으면 `launch`일 때만 띄우고 기다린다.
    async fn find_app(&self, master: &Master, launch: bool) -> Result<(String, Value), Reason> {
        let fail = |e: AppError| unreachable(&e.message);
        let root = if self.set.root.starts_with('/') {
            self.set.root.clone()
        } else {
            format!("$HOME/{}", self.set.root)
        };
        // 첫 줄은 홈, 둘째 줄은 도는 앱의 정보(없으면 없다).
        let look = format!(
            "echo \"$HOME\"\nf=\"{root}/desktop.json\"\npid=$(sed -n 's/.*\"pid\":\\([0-9]*\\).*/\\1/p' \"$f\" 2>/dev/null)\n[ -n \"$pid\" ] && kill -0 \"$pid\" 2>/dev/null && [ -S \"{root}/desktop.sock\" ] && cat \"$f\"\nexit 0\n"
        );
        let read = async || -> Result<(String, Option<Value>), Reason> {
            let (_, out, err) = master.sh(&look).await.map_err(fail)?;
            let mut lines = out.lines();
            let home = lines.next().unwrap_or_default().to_owned();
            if home.is_empty() {
                return Err(unreachable(&err));
            }
            let info = lines.next().and_then(|l| serde_json::from_str(l).ok());
            Ok((home, info))
        };
        let (home, info) = read().await?;
        if let Some(info) = info {
            return Ok((home, info));
        }
        if !launch {
            return Err(reason("app-off"));
        }
        let (ok, _, err) = master
            .sh(&format!("open -g -b {}\n", self.set.bundle))
            .await
            .map_err(fail)?;
        if !ok {
            return Err(reason(if err.contains("Unable to find application") {
                "app-missing"
            } else {
                "app-launch"
            }));
        }
        let until = tokio::time::Instant::now() + LAUNCH_LIMIT;
        while tokio::time::Instant::now() < until {
            tokio::time::sleep(self.set.second / 2).await;
            if let (home, Some(info)) = read().await? {
                return Ok((home, info));
            }
        }
        Err(reason("app-launch"))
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

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
