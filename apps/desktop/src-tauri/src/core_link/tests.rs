//! core 연결 — 가짜 core(유닉스 소켓 서버)로 붙기·버전 교체·다시 붙기·시한·줄 상한을 본다(spec/03 2.1~2.3·5·7.3절).
//! 익스텐션 `apps/extension/test/coreClient.test.ts`의 경우를 같은 기대값으로 옮겼다. 화면 쪽(snapshot·resync 문·처리기 예외)은
//! 프런트 `src/core/link.test.ts`다. 익스텐션의 `onConnected`·`onDisconnected`는 여기서 채널의 상태 메시지와 `epoch`다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ergane_platform::ipc::{Endpoint, Listener, Stream};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;

use super::install::{InstallOutcome, ServeHandle};
use super::link::{BoxFuture, Link, LinkHost, MAX_LINE_BYTES, Sink, Timing, connect};
use ergane_shared::relay::BoxPipe;
use ergane_shared::version::compare_versions;

const OLD: &str = "0.12.2";
const NEW: &str = "0.13.0";

type Tx = mpsc::UnboundedSender<Vec<u8>>;
/// 요청 처리기. `None`이면 답하지 않는다.
type Handler = Arc<dyn Fn(&Value, &Tx, u64) -> Option<Value> + Send + Sync>;
type SplitAt = Arc<dyn Fn(&[u8]) -> usize + Send + Sync>;
type Release = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

fn send(tx: &Tx, msgs: &[Value]) {
    let mut bytes = Vec::new();
    for m in msgs {
        bytes.extend(serde_json::to_vec(m).unwrap());
        bytes.push(b'\n');
    }
    let _ = tx.send(bytes);
}

fn ok(id: u64, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn err(id: u64, data: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": "fake", "data": data } })
}

fn ev(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

fn later(ms: u64, f: impl FnOnce() + Send + 'static) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(ms)).await;
        f();
    });
}

async fn sleep(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

async fn wait_for(cond: impl Fn() -> bool, what: &str) {
    wait_ms(cond, what, 3000).await;
}

async fn wait_ms(cond: impl Fn() -> bool, what: &str, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while !cond() {
        assert!(Instant::now() < end, "기다림 시한: {what}");
        sleep(5).await;
    }
}

// ─── 가짜 core ───

#[derive(Default)]
struct CoreState {
    received: Vec<String>,
    handlers: HashMap<String, Handler>,
    running: u64,
    closing: bool,
    close_reason: Option<&'static str>,
    /// search.query에 이 원문을 그대로 답한다(줄 상한·쪼개진 글자 시험용).
    raw_reply: Option<Arc<dyn Fn(u64) -> Vec<u8> + Send + Sync>>,
    /// raw_reply를 이 바이트 자리에서 두 번에 나눠 쓴다.
    split_at: Option<SplitAt>,
    hosts: Vec<Tx>,
    tasks: Vec<AbortHandle>,
    stopped: bool,
    /// 메시지 규약 세대(spec/03 2.2절). 없으면 1.
    protocol: Option<u64>,
    /// 마지막으로 받은 hello 인자.
    hello: Option<Value>,
}

/// 가짜 core. hello 버전 판정, host.workspaces.set, core.replace(도는 세션 수 비교 뒤 내려가기)를 흉내 낸다.
#[derive(Clone)]
struct FakeCore {
    st: Arc<Mutex<CoreState>>,
    sock: PathBuf,
    version: String,
    /// 거짓이면 받은 줄을 읽지 않는다(화면의 쓰기 대기열이 쌓이는 경우).
    reading: Arc<watch::Sender<bool>>,
}

impl FakeCore {
    fn start(sock: &Path, version: &str) -> FakeCore {
        let mut listener = Listener::bind(sock).unwrap();
        if let Some(endpoint) = listener.endpoint().published() {
            let info = json!({ "endpoint": endpoint }).to_string();
            std::fs::write(sock.with_file_name("core.json"), info).unwrap();
        }
        let core = FakeCore {
            st: Arc::default(),
            sock: sock.to_path_buf(),
            version: version.into(),
            reading: Arc::new(watch::channel(true).0),
        };
        let c = core.clone();
        let accept = tokio::spawn(async move {
            while let Ok(s) = listener.accept().await {
                c.accept(s);
            }
        });
        core.lock().tasks.push(accept.abort_handle());
        core
    }

    fn lock(&self) -> MutexGuard<'_, CoreState> {
        self.st.lock().unwrap()
    }

    fn received(&self) -> Vec<String> {
        self.lock().received.clone()
    }

    fn count(&self, method: &str) -> usize {
        self.lock().received.iter().filter(|m| *m == method).count()
    }

    fn stopped(&self) -> bool {
        self.lock().stopped
    }

    fn handle_with(
        &self,
        method: &str,
        h: impl Fn(&Value, &Tx, u64) -> Option<Value> + Send + Sync + 'static,
    ) {
        self.lock().handlers.insert(method.into(), Arc::new(h));
    }

    fn emit(&self, method: &str, params: Value) {
        let hosts = self.lock().hosts.clone();
        for h in hosts {
            send(&h, &[ev(method, params.clone())]);
        }
    }

    /// core.replace 뒤나 마지막 화면이 떠났을 때처럼 내려간다.
    fn shutdown(&self) {
        let mut st = self.lock();
        if st.stopped {
            return;
        }
        st.closing = true;
        st.stopped = true;
        for t in st.tasks.drain(..) {
            t.abort();
        }
        st.hosts.clear();
        let _ = std::fs::remove_file(&self.sock);
    }

    fn accept(&self, s: Stream) {
        let (mut rd, mut wr) = s.into_split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let writer = tokio::spawn(async move {
            // 빈 줄 묶음은 쓰기 쪽을 닫으라는 뜻이다(답을 쓴 바로 뒤 소켓이 닫히는 경우).
            while let Some(b) = rx.recv().await {
                if b.is_empty() || wr.write_all(&b).await.is_err() {
                    break;
                }
            }
        });
        let me = self.clone();
        let mut reading = self.reading.subscribe();
        let reader = tokio::spawn(async move {
            let mut buf = Vec::new();
            let mut chunk = vec![0u8; 1 << 20];
            loop {
                let _ = reading.wait_for(|r| *r).await;
                let n = match rd.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                // 새로 받은 조각에서만 개행을 찾는다(큰 줄을 조각마다 처음부터 다시 훑지 않게).
                let mut from = buf.len();
                buf.extend_from_slice(&chunk[..n]);
                while let Some(i) = buf[from..].iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=from + i).collect();
                    me.handle(&tx, serde_json::from_slice(&line).unwrap());
                    from = 0;
                }
            }
            me.lock().hosts.retain(|h| !h.same_channel(&tx));
        });
        let mut st = self.lock();
        st.tasks.push(writer.abort_handle());
        st.tasks.push(reader.abort_handle());
    }

    fn handle(&self, tx: &Tx, msg: Value) {
        let method = msg["method"].as_str().unwrap().to_owned();
        let id = msg["id"].as_u64().unwrap();
        let params = &msg["params"];
        let mut st = self.lock();
        st.received.push(method.clone());
        if st.closing {
            let reason = st.close_reason;
            return send(
                tx,
                &[err(id, json!({ "kind": "closing", "reason": reason }))],
            );
        }
        if method == "search.query"
            && let Some(raw) = st.raw_reply.clone()
        {
            let buf = raw(id);
            let at = st.split_at.as_ref().map_or(buf.len(), |f| f(&buf));
            let _ = tx.send(buf[..at].to_vec());
            if at < buf.len() {
                let (tx, rest) = (tx.clone(), buf[at..].to_vec());
                later(20, move || {
                    let _ = tx.send(rest);
                });
            }
            return;
        }
        if let Some(h) = st.handlers.get(&method).cloned() {
            drop(st);
            if let Some(r) = h(params, tx, id) {
                send(tx, &[ok(id, r)]);
            }
            return;
        }
        if method == "hello" {
            st.hello = Some(params.clone());
        }
        match method.as_str() {
            // 화면이 더 새것이거나 세대가 다르면 거절, 같거나 옛것이고 세대가 같으면 붙인다(spec/03 5.2절).
            "hello"
                if compare_versions(params["version"].as_str().unwrap_or(""), &self.version)
                    .is_gt()
                    || params["protocol"] != json!(st.protocol.unwrap_or(1)) =>
            {
                send(
                    tx,
                    &[err(
                        id,
                        json!({ "kind": "version-mismatch", "coreVersion": self.version, "runningSessions": st.running }),
                    )],
                )
            }
            "hello" => {
                st.hosts.push(tx.clone());
                let r = json!({ "coreVersion": self.version, "protocol": 1, "hostId": format!("h{}", st.hosts.len()), "scratchpadPath": "/ab/scratchpad", "runningSessions": st.running, "platform": { "os": "windows", "build": 26100 } });
                send(tx, &[ok(id, r)]);
            }
            "core.replace" if params["expectedSessions"] != json!(st.running) => send(
                tx,
                &[err(
                    id,
                    json!({ "kind": "sessions-changed", "runningSessions": st.running }),
                )],
            ),
            "core.replace" => {
                drop(st);
                send(tx, &[ok(id, json!({}))]);
                self.emit("core.closing", json!({ "reason": "replace" }));
                let mut st = self.lock();
                st.closing = true;
                st.close_reason = Some("replace");
                let me = self.clone();
                later(30, move || me.shutdown()); // 도는 PTY를 끝내는 시간
            }
            "host.workspaces.set" => send(tx, &[ok(id, workspaces_result(params))]),
            _ => send(tx, &[ok(id, json!({}))]),
        }
    }
}

fn workspaces_result(params: &Value) -> Value {
    let list: Vec<Value> = params["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| json!({ "path": p, "workspaceId": "ws-1" }))
        .collect();
    json!({ "workspaces": list })
}

/// 응답 처리기에서 core 자신을 내려가게 한다(`closing` 오류로 답하고 잠시 뒤 내려감).
fn closing_then_down(core: &FakeCore, method: &str, reason: &'static str) {
    let c = core.clone();
    core.handle_with(method, move |_, tx, id| {
        send(
            tx,
            &[err(id, json!({ "kind": "closing", "reason": reason }))],
        );
        let c = c.clone();
        later(30, move || c.shutdown());
        None
    });
}

// ─── 설치본·잠금을 흉내 낸 기기 하나. 도는 core가 잠금을 쥔다(spec/03 12.1절) ───

struct Machine {
    sock: PathBuf,
    installed: String,
    /// 설치본으로 띄운 core의 메시지 규약 세대(`CoreState::protocol`).
    protocol: Option<u64>,
    installs: u32,
    spawns: u32,
    cores_started: u32,
    core: Option<FakeCore>,
    spawn_override: Option<Box<dyn FnMut() -> Option<ServeHandle> + Send>>,
    /// 떠 있는 serve(끝나지 않는 손잡이).
    live: Vec<oneshot::Sender<()>>,
}

#[derive(Clone)]
struct M(Arc<Mutex<Machine>>);

impl M {
    fn new(sock: &Path, installed: &str) -> M {
        M(Arc::new(Mutex::new(Machine {
            sock: sock.into(),
            installed: installed.into(),
            protocol: None,
            installs: 0,
            spawns: 0,
            cores_started: 0,
            core: None,
            spawn_override: None,
            live: Vec::new(),
        })))
    }

    fn lock(&self) -> MutexGuard<'_, Machine> {
        self.0.lock().unwrap()
    }

    fn start_core(&self, version: &str) -> FakeCore {
        let sock = self.lock().sock.clone();
        let core = FakeCore::start(&sock, version);
        let mut m = self.lock();
        m.core = Some(core.clone());
        m.cores_started += 1;
        core
    }

    fn old_core(&self, running: u64) -> FakeCore {
        let core = self.start_core(OLD);
        core.lock().running = running;
        core
    }

    fn core(&self) -> FakeCore {
        self.lock().core.clone().unwrap()
    }

    fn core_up(&self) -> bool {
        self.lock().core.as_ref().is_some_and(|c| !c.stopped())
    }

    fn installs(&self) -> u32 {
        self.lock().installs
    }
}

fn exited_now() -> ServeHandle {
    let (tx, exited) = oneshot::channel();
    let _ = tx.send(());
    ServeHandle {
        exited,
        cancel: None,
    }
}

#[derive(Default)]
struct Calls {
    install: u32,
    spawn: u32,
    confirm: Vec<u64>,
}

type Answer = Arc<dyn Fn(u64) -> Option<bool> + Send + Sync>;

struct TestHost {
    m: M,
    version: String,
    calls: Arc<Mutex<Calls>>,
    install: Option<Arc<dyn Fn() -> InstallOutcome + Send + Sync>>,
    install_delay: Duration,
}

impl LinkHost for TestHost {
    fn connect(&self) -> BoxFuture<std::io::Result<BoxPipe>> {
        let sock = self.m.lock().sock.clone();
        connect(Endpoint::find(&sock, &sock.with_file_name("core.json")))
    }

    fn version(&self) -> BoxFuture<Result<String, String>> {
        let v = self.version.clone();
        Box::pin(async move { Ok(v) })
    }

    fn app_version(&self) -> String {
        "1.2.3".into()
    }

    fn install(&self) -> BoxFuture<Result<InstallOutcome, String>> {
        self.calls.lock().unwrap().install += 1;
        let outcome = match &self.install {
            Some(f) => f(),
            None if self.m.core_up() => InstallOutcome::CoreRunning,
            None => {
                let mut m = self.m.lock();
                if m.installed == self.version {
                    InstallOutcome::Unchanged
                } else if m.installed > self.version {
                    InstallOutcome::NewerInstalled
                } else {
                    m.installs += 1;
                    m.installed = self.version.clone();
                    InstallOutcome::Installed
                }
            }
        };
        let delay = self.install_delay;
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            Ok(outcome)
        })
    }

    fn spawn_serve(&self) -> ServeHandle {
        self.calls.lock().unwrap().spawn += 1;
        let overridden = {
            let mut m = self.m.lock();
            m.spawns += 1;
            m.spawn_override.as_mut().and_then(|f| f())
        };
        if let Some(h) = overridden {
            return h;
        }
        if self.m.core_up() {
            return exited_now(); // 잠금을 못 잡아 바로 끝남
        }
        let (installed, protocol) = {
            let m = self.m.lock();
            (m.installed.clone(), m.protocol)
        };
        self.m.start_core(&installed).lock().protocol = protocol;
        let (tx, exited) = oneshot::channel();
        self.m.lock().live.push(tx);
        ServeHandle {
            exited,
            cancel: None,
        }
    }
}

const TIMING: Timing = Timing {
    retry: Duration::from_millis(10),
    connect_limit: Duration::from_millis(3000),
    respawn_delay: Duration::from_millis(50),
    core_running_retry: Duration::from_millis(50),
    request_timeout: Duration::from_millis(3000),
    slow_request_timeout: Duration::from_secs(120),
    leave_limit: Duration::from_secs(30),
    handover_limit: Duration::from_millis(200),
};

fn timing(f: impl FnOnce(&mut Timing)) -> Timing {
    let mut t = TIMING;
    f(&mut t);
    t
}

struct Opts {
    timing: Timing,
    answer: Answer,
    install: Option<Arc<dyn Fn() -> InstallOutcome + Send + Sync>>,
    /// self-install이 걸리는 시간.
    install_delay: Duration,
    workspaces: Vec<String>,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            timing: TIMING,
            answer: Arc::new(|_| Some(true)),
            install: None,
            install_delay: Duration::ZERO,
            workspaces: vec!["/w/project".into()],
        }
    }
}

/// 화면 하나. 채널 메시지를 모두 모으고, 교체 질문에는 `answer`대로 답한다.
struct Client {
    link: Arc<Link>,
    sink: Sink,
    msgs: Arc<Mutex<Vec<Value>>>,
    calls: Arc<Mutex<Calls>>,
    next: AtomicU64,
    /// 이 화면 문서의 세대.
    generation: AtomicU64,
}

fn client(m: &M, version: &str, opts: Opts) -> Client {
    let calls = Arc::new(Mutex::new(Calls::default()));
    let host = TestHost {
        m: m.clone(),
        version: version.into(),
        calls: Arc::clone(&calls),
        install: opts.install,
        install_delay: opts.install_delay,
    };
    let link = Link::new(Box::new(host), opts.timing, Handle::current());
    let msgs = Arc::new(Mutex::new(Vec::new()));
    let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
    let (l, ms, cs, answer) = (
        Arc::clone(&link),
        Arc::clone(&msgs),
        Arc::clone(&calls),
        opts.answer,
    );
    tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            ms.lock().unwrap().push(msg.clone());
            if msg["type"] == "state" && msg["state"] == "confirm-replace" {
                let n = msg["runningSessions"].as_u64().unwrap();
                cs.lock().unwrap().confirm.push(n);
                if let Some(a) = answer(n) {
                    l.answer(l.generation(), msg["questionId"].as_str().unwrap(), a);
                }
            }
        }
    });
    let c = Client {
        link,
        sink: Arc::new(move |m| tx.send(m).is_ok()),
        msgs,
        calls,
        next: AtomicU64::new(1),
        generation: AtomicU64::new(0),
    };
    c.generation.store(c.link.generation(), Ordering::SeqCst);
    drop(
        c.link
            .set_workspaces(c.generation(), opts.workspaces, vec![]),
    );
    c
}

impl Client {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn start(&self) {
        self.link
            .subscribe(self.generation(), Arc::clone(&self.sink))
            .unwrap();
    }

    /// 메인 웹뷰가 문서를 다시 불러온다(앞 문서 세대가 끝난다). 새 문서는 아직 채널을 걸지 않았다.
    fn page_loading(&self) -> u64 {
        let old = self.generation();
        self.generation
            .store(self.link.page_loading(), Ordering::SeqCst);
        old
    }

    /// 다시 불러온 새 문서가 채널을 건다.
    fn reload(&self) {
        self.page_loading();
        self.start();
    }

    fn link_set_workspaces(
        &self,
        paths: &[&str],
    ) -> impl Future<Output = crate::error::AppResult<Value>> + use<> {
        self.link.set_workspaces(
            self.generation(),
            paths.iter().map(|p| p.to_string()).collect(),
            vec![],
        )
    }

    /// 그 요청(session.open·create)의 답에 실린 붙기 번호.
    fn open_gen(&self, id: u64) -> u64 {
        let reply = self
            .msgs()
            .into_iter()
            .find(|m| m["reqId"] == json!(id) && m["type"] == "reply")
            .unwrap();
        reply["openGen"].as_u64().unwrap()
    }

    fn msgs(&self) -> Vec<Value> {
        self.msgs.lock().unwrap().clone()
    }

    fn states(&self) -> Vec<Value> {
        self.msgs()
            .into_iter()
            .filter(|m| m["type"] == "state")
            .collect()
    }

    fn state(&self) -> String {
        self.states()
            .last()
            .map_or(String::new(), |m| m["state"].as_str().unwrap().to_owned())
    }

    fn ready(&self) -> bool {
        self.state() == "ready"
    }

    fn ready_epochs(&self) -> Vec<u64> {
        self.states()
            .iter()
            .filter(|m| m["state"] == "ready")
            .map(|m| m["epoch"].as_u64().unwrap())
            .collect()
    }

    fn count_state(&self, state: &str) -> usize {
        self.states().iter().filter(|m| m["state"] == state).count()
    }

    fn events(&self, method: &str) -> Vec<Value> {
        self.msgs()
            .into_iter()
            .filter(|m| m["type"] == "event" && m["method"] == method)
            .collect()
    }

    fn install(&self) -> u32 {
        self.calls.lock().unwrap().install
    }

    fn spawn(&self) -> u32 {
        self.calls.lock().unwrap().spawn
    }

    fn confirm(&self) -> Vec<u64> {
        self.calls.lock().unwrap().confirm.clone()
    }

    fn send(&self, method: &str, params: Value) -> u64 {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        self.link
            .request(self.generation(), id, method.into(), params)
            .unwrap();
        id
    }

    /// 그 요청의 답(`reply`의 result 또는 `error`의 오류).
    async fn result(&self, id: u64) -> Result<Value, Value> {
        let find = || {
            self.msgs()
                .into_iter()
                .find(|m| m["reqId"] == json!(id) && (m["type"] == "reply" || m["type"] == "error"))
        };
        wait_ms(|| find().is_some(), "요청의 답", 5000).await;
        let m = find().unwrap();
        if m["type"] == "reply" {
            Ok(m["result"].clone())
        } else {
            Err(m["error"].clone())
        }
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, Value> {
        let id = self.send(method, params);
        self.result(id).await
    }
}

fn kind(r: Result<Value, Value>) -> String {
    r.expect_err("오류여야 한다")["kind"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn setup() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("core.sock");
    (dir, sock)
}

#[tokio::test]
async fn without_a_core_it_installs_then_spawns_and_respawns_a_serve_that_exits_at_once() {
    let (_d, sock) = setup();
    let m = M::new(&sock, OLD);
    let mut first = true;
    m.lock().spawn_override = Some(Box::new(move || {
        // 다른 설치가 잠금을 쥐고 있던 경우
        std::mem::take(&mut first).then(exited_now)
    }));
    let c = client(&m, NEW, Opts::default());
    c.start();
    let pinged = c.send("core.ping", json!({}));
    c.result(pinged).await.unwrap();
    assert!(c.ready());
    assert_eq!(m.installs(), 1);
    assert_eq!(m.lock().spawns, 2);
    let ws: Vec<Value> = c
        .msgs()
        .into_iter()
        .filter(|x| x["type"] == "workspaces")
        .collect();
    assert_eq!(
        ws[0]["result"],
        json!({ "workspaces": [{ "path": "/w/project", "workspaceId": "ws-1" }] })
    );
    assert_eq!(
        m.core().received(),
        ["hello", "host.workspaces.set", "core.ping"]
    );
    // 화면은 ready 상태에서 '폴더 없음' 워크스페이스 폴더를 받는다(spec/02 2.9절).
    assert_eq!(
        c.states().last().unwrap()["scratchpadPath"],
        "/ab/scratchpad"
    );
    // 터미널과 경로 규칙이 core의 운영체제를 따른다(spec/03 5.2절).
    assert_eq!(
        c.states().last().unwrap()["platform"],
        json!({ "os": "windows", "build": 26100 })
    );
}

#[tokio::test]
async fn an_old_core_without_running_sessions_is_replaced_without_asking() {
    let (_d, sock) = setup();
    let m = M::new(&sock, OLD);
    let old = m.old_core(0);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    assert!(c.confirm().is_empty());
    assert!(old.received().contains(&"core.replace".into()));
    assert_eq!(m.core().version, NEW);
    assert_eq!(m.installs(), 1);
}

#[tokio::test]
async fn running_sessions_are_asked_about_and_asked_again_when_the_count_changes() {
    let (_d, sock) = setup();
    let m = M::new(&sock, OLD);
    let old = m.old_core(1);
    let o = old.clone();
    let c = client(
        &m,
        NEW,
        Opts {
            answer: Arc::new(move |n| {
                if n == 1 {
                    o.lock().running = 2; // 질문 창이 떠 있는 사이 세션이 하나 더 떴다
                }
                Some(true)
            }),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.ready(), "ready").await;
    assert_eq!(c.confirm(), [1, 2]);
    assert_eq!(m.core().version, NEW);
}

#[tokio::test]
async fn a_deferred_replace_waits_unattached_and_retries_when_the_old_core_goes_down() {
    let (_d, sock) = setup();
    let m = M::new(&sock, OLD);
    let old = m.old_core(2);
    let c = client(
        &m,
        NEW,
        Opts {
            answer: Arc::new(|_| Some(false)),
            ..Opts::default()
        },
    );
    c.start();
    let pinged = c.send("core.ping", json!({}));
    wait_for(
        || c.state() == "waiting-replace" && c.confirm().len() == 1,
        "질문",
    )
    .await;
    sleep(100).await;
    assert_eq!(c.state(), "waiting-replace");
    assert!(!old.received().contains(&"core.replace".into()));

    old.shutdown(); // 옛 창이 모두 닫혀 옛 core가 내려갔다
    c.result(pinged).await.unwrap();
    assert_eq!(m.core().version, NEW);
    assert!(m.core().received().contains(&"core.ping".into()));
    assert_eq!(c.confirm(), [2]);
}

// 잡는 결함: 세대가 다른 새 core를 옛 화면이 내리거나 그대로 쓴다.
#[tokio::test]
async fn an_older_app_does_not_take_down_a_newer_core_of_another_generation_and_asks_for_an_update()
{
    for (mine, theirs) in [
        (OLD, NEW),
        // 같은 semver의 개발 빌드 시각
        (
            "0.13.0+dev.20261216100000000.ab12",
            "0.13.0+dev.20261216110000000.cd34",
        ),
    ] {
        let (_d, sock) = setup();
        let m = M::new(&sock, theirs);
        let core = m.start_core(theirs);
        core.lock().protocol = Some(2);
        let c = client(&m, mine, Opts::default());
        c.start();
        wait_for(|| c.count_state("update-needed") == 1, "업데이트 안내").await;
        let update = c
            .states()
            .into_iter()
            .find(|s| s["state"] == "update-needed")
            .unwrap();
        assert_eq!(update["coreVersion"], json!(theirs), "{mine}");
        assert!(!core.received().contains(&"core.replace".into()));
        assert_eq!(kind(c.request("core.ping", json!({})).await), "unavailable");

        // 안내한 뒤에도 지켜보다가, 그 core가 내려가면 앱을 다시 켜지 않고 붙는다(spec/03 2.2절). 그사이 연 폴더도 보낸다.
        assert!(c.link_set_workspaces(&["/w/late"]).await.is_err());
        core.shutdown();
        wait_for(|| c.ready(), "ready").await;
        wait_for(
            || {
                c.msgs()
                    .iter()
                    .any(|m| m["type"] == "workspaces" && m.to_string().contains("/w/late"))
            },
            "목록 전달",
        )
        .await;
    }
}

// 잡는 결함: 앱을 껐다가 바로 켜 아직 내려가지 않은 옛 core를 만나면, 끝나는 중인 세션을 두고 교체를 묻거나
// 업데이트 안내를 띄운다(spec/03 2.2절).
#[tokio::test]
async fn an_old_core_on_its_way_out_is_neither_asked_about_nor_announced() {
    // 새 앱: 앞 앱의 세션이 끝나면 묻지 않고 바꾼다.
    let (_d, sock) = setup();
    let m = M::new(&sock, OLD);
    let old = m.old_core(1);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| old.count("hello") >= 1, "옛 core를 만남").await;
    old.lock().running = 0;
    wait_for(|| c.ready(), "ready").await;
    assert!(c.confirm().is_empty());
    assert_eq!(m.core().version, NEW);

    // 옛 앱: 세대가 다른 새 core가 곧 내려가면 안내하지 않고 붙는다.
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    core.lock().protocol = Some(2);
    let c = client(&m, OLD, Opts::default());
    c.start();
    wait_for(|| core.count("hello") >= 1, "새 core를 만남").await;
    core.shutdown();
    wait_for(|| c.ready(), "ready").await;
    assert_eq!(c.count_state("update-needed"), 0);
}

// 잡는 결함: 설치본의 세대가 달라 붙을 수 없는데, 그 core가 내려갈 때마다 다시 띄우기를 끝없이 되풀이한다.
#[tokio::test]
async fn an_installed_core_this_app_cannot_join_is_started_only_once() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    m.lock().protocol = Some(2);
    let c = client(&m, OLD, Opts::default());
    c.start();
    wait_for(|| c.count_state("update-needed") == 1, "업데이트 안내").await;
    m.core().shutdown(); // 붙은 화면이 없어 띄운 core가 내려간다
    m.lock().live.clear(); // 그 프로세스도 끝난다
    sleep(500).await;
    assert_eq!(c.spawn(), 1);
}

// 잡는 결함: 같은 세대의 더 새 core를 옛 화면이 쓰지 못하거나 내린다(spec/03 2.2절), 제품 버전을 hello에 싣지 않는다.
#[tokio::test]
async fn an_older_app_joins_a_newer_core_of_the_same_generation_and_sends_its_app_version() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let c = client(&m, OLD, Opts::default());
    c.start();
    c.request("core.ping", json!({})).await.unwrap();
    assert!(c.ready());
    assert_eq!(c.count_state("update-needed"), 0);
    assert!(!core.received().contains(&"core.replace".into()));
    assert_eq!(
        core.lock().hello.as_ref().unwrap()["appVersion"],
        json!("1.2.3")
    );
}

// 잡는 결함: core가 내려가 있고 설치본이 더 새것일 때 옛 화면이 업데이트 안내에서 멈춘다(spec/03 12.1절).
#[tokio::test]
async fn a_newer_installed_core_is_started_and_joined_instead_of_asking_for_an_update() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let c = client(&m, OLD, Opts::default());
    c.start();
    c.request("core.ping", json!({})).await.unwrap();
    assert!(c.ready());
    assert_eq!(c.count_state("update-needed"), 0);
    assert_eq!(m.lock().installs, 0);
    assert_eq!(m.core().version, NEW);
}

#[tokio::test]
async fn a_lost_connection_fails_requests_in_flight_and_events_keep_flowing_after_reconnecting() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let first = m.start_core(NEW);
    first.handle_with("context.get", |_, _, _| None);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;

    let inflight = c.send("context.get", json!({ "workspaceId": "ws-1" }));
    wait_for(
        || first.received().contains(&"context.get".into()),
        "context.get 도착",
    )
    .await;
    first.shutdown(); // core가 죽었다
    assert_eq!(kind(c.result(inflight).await), "disconnected");

    wait_for(|| c.ready_epochs().len() == 2, "다시 붙음").await;
    assert_eq!(c.ready_epochs(), [1, 2]);
    let second = m.core();
    assert_eq!(m.lock().cores_started, 2);
    assert!(second.received().contains(&"host.workspaces.set".into()));
    second.emit("sessions.changed", json!({ "workspaceId": "ws-1" }));
    wait_for(|| c.events("sessions.changed").len() == 1, "이벤트").await;
    assert_eq!(c.events("sessions.changed")[0]["epoch"], 2);
}

// 익스텐션의 onDisconnected(같은 연결의 끝을 한 번만 알림)는 상태 메시지다: 연결마다 ready 한 번, 끝나면 connecting 한 번.
#[tokio::test]
async fn each_connection_is_announced_once_as_ready_and_once_as_lost() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let first = m.start_core(NEW);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "붙음").await;

    first.emit("core.closing", json!({ "reason": "idle" }));
    // 소켓이 닫히기 전, 내려간다는 알림을 받은 때 끊김을 알린다.
    wait_for(|| c.state() == "connecting", "closing 단계의 끊김 통지").await;
    assert_eq!(c.events("core.closing").len(), 1);
    first.shutdown();
    wait_for(|| c.ready_epochs().len() == 2, "다시 붙음").await;
    m.core().shutdown();
    wait_for(|| c.states().len() == 5, "두 번째 연결이 닫힘").await;
    let seen: Vec<(String, u64)> = c
        .states()
        .iter()
        .map(|s| {
            (
                s["state"].as_str().unwrap().into(),
                s["epoch"].as_u64().unwrap(),
            )
        })
        .collect();
    let want = [
        ("connecting", 0),
        ("ready", 1),
        ("connecting", 1),
        ("ready", 2),
        ("connecting", 2),
    ];
    assert_eq!(seen, want.map(|(s, e)| (s.to_owned(), e)));
}

#[tokio::test]
async fn a_request_without_an_answer_times_out_and_the_connection_stays() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    core.handle_with("session.list", |_, _, _| None);
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| t.request_timeout = Duration::from_millis(100)),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let started = Instant::now();
    assert_eq!(
        kind(
            c.request("session.list", json!({ "workspaceId": "ws-1" }))
                .await
        ),
        "timeout"
    );
    assert!(started.elapsed() >= Duration::from_millis(90));
    c.request("core.ping", json!({})).await.unwrap();
}

#[tokio::test]
async fn two_apps_replacing_an_old_core_at_once_install_once_and_share_one_new_core() {
    let (_d, sock) = setup();
    let m = M::new(&sock, OLD);
    let old = m.old_core(0);
    let a = client(&m, NEW, Opts::default());
    let b = client(&m, NEW, Opts::default());
    a.start();
    b.start();
    wait_for(|| a.ready() && b.ready(), "둘 다 ready").await;
    assert!(old.stopped());
    assert_eq!(m.installs(), 1);
    assert_eq!(m.lock().cores_started, 2); // 옛 core + 새 core 하나
    assert_eq!(m.core().count("hello"), 2);
    assert!(
        a.spawn() <= 1 && b.spawn() <= 1,
        "serve 띄우기 {}·{}번",
        a.spawn(),
        b.spawn()
    );
}

#[tokio::test]
async fn an_old_app_that_sees_a_replace_reconnects_without_installing_and_joins_the_new_core_of_the_same_generation()
 {
    let (_d, sock) = setup();
    let m = M::new(&sock, OLD);
    m.old_core(0);
    let old_win = client(&m, OLD, Opts::default());
    old_win.start();
    wait_for(|| old_win.ready(), "옛 창 ready").await;
    let new_win = client(&m, NEW, Opts::default());
    new_win.start();
    wait_for(|| new_win.ready() && m.lock().cores_started == 2, "교체").await;
    wait_for(
        || old_win.ready() && m.core().count("hello") == 2,
        "옛 창이 새 core에 붙음",
    )
    .await;
    assert_eq!(old_win.count_state("update-needed"), 0);
    assert_eq!(old_win.install(), 0);
    assert_eq!(old_win.spawn(), 0);
    assert_eq!(m.lock().cores_started, 2);
}

#[tokio::test]
async fn when_no_new_core_appears_after_a_replace_notice_it_recovers_normally_after_the_limit() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| t.connect_limit = Duration::from_millis(300)),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.ready(), "ready").await;
    core.emit("core.closing", json!({ "reason": "replace" }));
    sleep(20).await;
    core.shutdown();
    sleep(150).await;
    assert_eq!(c.install(), 0);
    wait_for(|| c.ready_epochs().len() == 2, "일반 복구").await;
    assert_eq!(c.install(), 1);
}

#[tokio::test]
async fn when_another_app_finishes_the_replace_during_the_question_it_attaches_without_an_answer() {
    let (_d, sock) = setup();
    let m = M::new(&sock, OLD);
    let old = m.old_core(1);
    let c = client(
        &m,
        NEW,
        Opts {
            answer: Arc::new(|_| None),
            ..Opts::default()
        },
    ); // 질문 창은 닫히지 않는다
    c.start();
    wait_for(|| c.confirm().len() == 1, "질문").await;
    m.lock().installed = NEW.into(); // 다른 창이 설치하고 옛 core를 내린 뒤 새 core를 띄웠다
    old.shutdown();
    m.start_core(NEW);
    wait_for(|| c.ready(), "새 core에 붙음").await;
    assert_eq!(c.confirm(), [1]);
}

#[tokio::test]
async fn a_permanent_core_replace_error_fails_without_asking_again() {
    let (_d, sock) = setup();
    let m = M::new(&sock, OLD);
    let old = m.old_core(0);
    old.handle_with("core.replace", |_, tx, id| {
        send(tx, &[err(id, json!({ "kind": "invalid" }))]);
        None
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.count_state("failed") == 1, "실패").await;
    sleep(100).await;
    assert_eq!(old.count("core.replace"), 1);
    assert_eq!(c.state(), "failed");
}

#[tokio::test]
async fn an_unanswered_hello_closes_the_socket_after_the_limit_and_reconnects() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    core.handle_with("hello", |_, _, _| None);
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| t.request_timeout = Duration::from_millis(100)),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| core.received().contains(&"hello".into()), "첫 hello").await;
    core.lock().handlers.remove("hello");
    wait_for(|| c.ready(), "ready").await;
    assert!(core.count("hello") >= 2);
}

// 잡는 결함: 옛 이름의 창이 남은 동안 core를 띄워 빈 저장소로 시작하거나, 화면에 알리지 않거나, 창이 없어져도 붙지 않는다.
#[tokio::test]
async fn old_windows_are_reported_and_connecting_resumes_when_they_are_gone() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    m.lock().installed = NEW.into();
    let left = Arc::new(AtomicU64::new(3));
    let l = Arc::clone(&left);
    let c = client(
        &m,
        NEW,
        Opts {
            install: Some(Arc::new(move || {
                if l.load(Ordering::SeqCst) == 0 {
                    return InstallOutcome::Unchanged;
                }
                l.fetch_sub(1, Ordering::SeqCst);
                InstallOutcome::OldWindows
            })),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| left.load(Ordering::SeqCst) == 0, "세 번 시도").await;
    let states = || -> Vec<String> {
        let msgs = c.msgs.lock().unwrap();
        msgs.iter()
            .filter(|m| m["type"] == "state")
            .map(|m| m["state"].as_str().unwrap().to_owned())
            .collect()
    };
    wait_for(|| states().last().is_some_and(|s| s == "ready"), "ready").await;
    assert_eq!(states(), ["connecting", "old-windows", "ready"]);
}

#[tokio::test]
async fn dispose_while_connecting_leaves_no_retry_behind() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let c = client(
        &m,
        NEW,
        Opts {
            install: Some(Arc::new(|| InstallOutcome::CoreRunning)),
            timing: timing(|t| t.core_running_retry = Duration::from_secs(60)),
            ..Opts::default()
        },
    );
    let before = alive_tasks();
    c.start();
    wait_for(|| c.install() == 1, "설치 시도").await;
    sleep(10).await;
    c.link.dispose();
    sleep(10).await;
    assert_eq!(
        alive_tasks(),
        before,
        "재시도를 기다리는 작업이 남지 않는다"
    );
    assert_eq!(c.install(), 1);
}

#[tokio::test]
async fn incoming_lines_up_to_16mib_are_read_and_longer_ones_close_the_connection_at_once() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    // 개행을 뺀 길이가 len 바이트인 답 줄
    fn line(id: u64, len: usize) -> Vec<u8> {
        let empty = format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{{"pad":""}}}}"#);
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"result":{{"pad":"{}"}}}}"#,
            "x".repeat(len - empty.len())
        )
        .into_bytes()
    }
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let query = json!({ "text": "a", "workspaceIds": [] });
    let raw = |f: fn(u64) -> Vec<u8>| core.lock().raw_reply = Some(Arc::new(f));

    raw(|id| [line(id, MAX_LINE_BYTES), b"\n".to_vec()].concat());
    c.request("search.query", query.clone()).await.unwrap();

    raw(|id| [line(id, MAX_LINE_BYTES + 1), b"\n".to_vec()].concat());
    assert_eq!(
        kind(c.request("search.query", query.clone()).await),
        "disconnected"
    );
    wait_for(|| c.ready_epochs().len() == 2, "다시 붙음").await;

    raw(|id| line(id, MAX_LINE_BYTES + 1)); // 개행 없이 상한 + 1바이트
    assert_eq!(kind(c.request("search.query", query).await), "disconnected");
}

#[tokio::test]
async fn a_line_split_inside_a_utf8_character_is_read_intact() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    core.lock().raw_reply = Some(Arc::new(|id| {
        format!(
            "{}\n",
            json!({ "jsonrpc": "2.0", "id": id, "result": { "t": "한글" } })
        )
        .into_bytes()
    }));
    let han = "한".as_bytes();
    core.lock().split_at = Some(Arc::new(move |buf| {
        buf.windows(han.len()).position(|w| w == han).unwrap() + 1
    }));
    let r = c
        .request("search.query", json!({ "text": "a", "workspaceIds": [] }))
        .await
        .unwrap();
    assert_eq!(r["t"], "한글");
}

#[tokio::test]
async fn a_replace_notice_before_the_workspaces_answer_waits_for_the_new_core_without_installing() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let old = m.start_core(NEW);
    let o = old.clone();
    old.handle_with("host.workspaces.set", move |_, _, _| {
        o.emit("core.closing", json!({ "reason": "replace" }));
        let o = o.clone();
        later(10, move || o.shutdown());
        None
    });
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| t.connect_limit = Duration::from_millis(1000)),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| old.stopped(), "옛 core 내려감").await;
    sleep(100).await;
    assert_eq!(c.install(), 0);
    assert_eq!(c.spawn(), 0);
    m.start_core(NEW); // 바꾸는 화면이 띄운 새 core
    wait_for(|| c.ready(), "새 core에 붙음").await;
    assert_eq!(c.install(), 0);
}

#[tokio::test]
async fn a_serve_still_alive_after_the_start_limit_is_not_spawned_again() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let exit: Arc<Mutex<Option<oneshot::Sender<()>>>> = Arc::default();
    let e = Arc::clone(&exit);
    m.lock().spawn_override = Some(Box::new(move || {
        // 떴지만 소켓을 아직 못 연 serve
        let (tx, exited) = oneshot::channel();
        *e.lock().unwrap() = Some(tx);
        Some(ServeHandle {
            exited,
            cancel: None,
        })
    }));
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| {
                t.connect_limit = Duration::from_millis(100);
                t.request_timeout = Duration::from_millis(300);
            }),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.count_state("failed") == 1, "첫 실패").await;
    assert!(c.request("core.ping", json!({})).await.is_err()); // 다음 요청이 다시 붙기를 시작한다
    assert_eq!(c.spawn(), 1);
    drop(exit.lock().unwrap().take()); // 그 serve가 끝나면 다음 시도는 새로 띄운다
    m.lock().spawn_override = None;
    sleep(10).await;
    c.request("core.ping", json!({})).await.unwrap();
    assert_eq!(c.spawn(), 2);
}

#[tokio::test]
async fn a_core_going_down_during_the_handshake_is_never_announced_ready_and_queued_requests_wait()
{
    for closing_answer in [true, false] {
        let (_d, sock) = setup();
        let m = M::new(&sock, NEW);
        let old = m.start_core(NEW);
        let o = old.clone();
        old.handle_with("host.workspaces.set", move |p, tx, id| {
            if closing_answer {
                send(
                    tx,
                    &[err(id, json!({ "kind": "closing", "reason": "replace" }))],
                );
            } else {
                o.emit("core.closing", json!({ "reason": "replace" }));
                send(tx, &[ok(id, workspaces_result(p))]);
            }
            let o = o.clone();
            later(30, move || o.shutdown());
            None
        });
        let c = client(
            &m,
            NEW,
            Opts {
                timing: timing(|t| t.connect_limit = Duration::from_millis(1000)),
                ..Opts::default()
            },
        );
        c.start();
        let ping = c.send("core.ping", json!({}));
        wait_for(|| old.stopped(), "옛 core 내려감").await;
        sleep(50).await;
        assert!(c.ready_epochs().is_empty(), "closing 답 {closing_answer}");
        assert!(!old.received().contains(&"core.ping".into()));
        let fresh = m.start_core(NEW);
        c.result(ping).await.unwrap();
        assert!(fresh.received().contains(&"core.ping".into()));
        assert_eq!(c.install(), 0);
        assert_eq!(c.spawn(), 0);
    }
}

#[tokio::test]
async fn a_closing_replace_hello_answer_waits_for_the_new_core_without_installing() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let old = m.start_core(NEW);
    closing_then_down(&old, "hello", "replace");
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| t.connect_limit = Duration::from_millis(1000)),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| old.stopped(), "옛 core 내려감").await;
    sleep(100).await;
    assert_eq!(c.install(), 0);
    assert_eq!(c.spawn(), 0);
    m.start_core(NEW); // 바꾸는 화면이 띄운 새 core
    wait_for(|| c.ready(), "새 core에 붙음").await;
    assert_eq!(c.install(), 0);
}

// 두 화면이 동시에 옛 core를 바꾸려 할 때 늦은 화면의 core.replace가 closing(replace)을 받으면 새 core를 기다린다.
#[tokio::test]
async fn a_closing_core_replace_answer_waits_for_replace_and_spawns_at_once_for_idle() {
    for idle in [false, true] {
        let (_d, sock) = setup();
        let m = M::new(&sock, OLD);
        let old = m.old_core(0);
        closing_then_down(&old, "core.replace", if idle { "idle" } else { "replace" });
        let c = client(
            &m,
            NEW,
            Opts {
                timing: timing(|t| t.connect_limit = Duration::from_secs(10)),
                ..Opts::default()
            },
        );
        c.start();
        wait_for(|| old.stopped(), "옛 core 내려감").await;
        if idle {
            // 일반 종료는 이 화면이 새 core를 띄운다
            wait_ms(|| c.spawn() >= 1, "새 core 띄움", 5000).await;
            continue;
        }
        sleep(150).await;
        assert_eq!(c.install(), 0);
        assert_eq!(c.spawn(), 0);
        m.lock().installed = NEW.into();
        m.start_core(NEW); // 먼저 바꾼 화면이 띄운 새 core
        wait_for(|| c.ready(), "새 core에 붙음").await;
        assert_eq!(c.install(), 0);
        assert_eq!(c.spawn(), 0);
    }
}

// core가 일반 종료(idle)로 내려가는 중에 붙은 화면이 교체로 보고 한도(10초) 동안 아무것도 띄우지 않는 결함.
#[tokio::test]
async fn a_closing_idle_answer_spawns_a_new_core_at_once() {
    for method in ["hello", "host.workspaces.set"] {
        let (_d, sock) = setup();
        let m = M::new(&sock, NEW);
        let old = m.start_core(NEW);
        closing_then_down(&old, method, "idle");
        let c = client(
            &m,
            NEW,
            Opts {
                timing: timing(|t| t.connect_limit = Duration::from_secs(10)),
                ..Opts::default()
            },
        );
        let t0 = Instant::now();
        c.start();
        wait_ms(
            || c.ready() && m.lock().cores_started == 2,
            "새 core에 붙음",
            5000,
        )
        .await;
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "{method}: 교체 대기 한도를 기다리지 않는다"
        );
        assert_eq!(c.spawn(), 1, "{method}");
    }
}

#[tokio::test]
async fn a_closing_replace_hello_answer_without_a_new_core_recovers_only_after_the_limit() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let old = m.start_core(NEW);
    closing_then_down(&old, "hello", "replace");
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| t.connect_limit = Duration::from_millis(700)),
            ..Opts::default()
        },
    );
    let started = Instant::now();
    c.start();
    wait_for(|| old.stopped(), "옛 core 내려감").await;
    wait_ms(|| c.spawn() >= 1, "대기 한도 뒤 띄움", 5000).await;
    assert!(
        started.elapsed() >= Duration::from_millis(700),
        "한도(700ms)가 지나기 전에 띄우지 않는다({:?})",
        started.elapsed()
    );
}

// 익스텐션은 준비 전에 받은 알림의 연결이 끝나면 onDisconnected로 알렸다. 데스크톱은 알림에 그 연결의 epoch를 싣고,
// 다음 연결은 새 epoch로 ready가 된다.
#[tokio::test]
async fn a_notice_received_before_ready_carries_the_epoch_of_its_connection() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let old = m.start_core(NEW);
    let o = old.clone();
    old.handle_with("host.workspaces.set", move |_, _, _| {
        o.emit(
            "notice",
            json!({ "noticeId": "notice-1", "kind": "hook-failed", "message": "m" }),
        );
        let o = o.clone();
        later(10, move || o.shutdown());
        None
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "새 core에 붙음").await;
    assert_eq!(c.events("notice")[0]["epoch"], 1);
    assert_eq!(c.ready_epochs(), [2]);
    // 그 알림의 단추(지난 epoch)는 다음 core로 가지 않는다.
    c.link
        .notice_action(c.generation(), 1, "notice-1".into(), "reinstall".into());
    c.request("core.ping", json!({})).await.unwrap();
    assert!(!m.core().received().contains(&"notice.action".into()));
}

// 준비 전에 받은 알림의 단추를 연결이 닫히기 전에 누르면, 그 요청이 대기열에 있다가 다음 core가 ready일 때 나가는 결함.
#[tokio::test]
async fn a_notice_button_pressed_before_ready_never_reaches_the_next_core() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let old = m.start_core(NEW);
    let o = old.clone();
    old.handle_with("host.workspaces.set", move |_, _, _| {
        o.emit(
            "notice",
            json!({ "noticeId": "notice-1", "kind": "hook-failed", "message": "m", "actions": [{ "id": "reinstall", "label": "다시 설치" }] }),
        );
        None // 준비 전에 머문다
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.events("notice").len() == 1, "알림").await;
    let epoch = c.events("notice")[0]["epoch"].as_u64().unwrap();
    c.link
        .notice_action(c.generation(), epoch, "notice-1".into(), "reinstall".into());
    assert_ne!(c.state(), "ready");
    old.shutdown(); // 준비 전에 연결이 닫힌다
    wait_for(|| c.ready(), "새 core에 붙음").await;
    c.request("core.ping", json!({})).await.unwrap(); // 왕복: 앞서 보낸 줄이 있었다면 새 core가 이미 받았다
    assert!(
        !m.core().received().contains(&"notice.action".into()),
        "{:?}",
        m.core().received()
    );
}

// 잡는 결함(덧붙임): 다시 불러오기 전 문서가 누른 알림 단추가 늦게 접수돼 core에 간다.
#[tokio::test]
async fn a_notice_button_goes_to_its_connection_once_that_connection_is_ready() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let release: Release = Arc::default();
    let (o, r) = (core.clone(), Arc::clone(&release));
    core.handle_with("host.workspaces.set", move |p, tx, id| {
        o.emit(
            "notice",
            json!({ "noticeId": "notice-1", "kind": "hook-failed", "message": "m" }),
        );
        let (tx, answer) = (tx.clone(), ok(id, workspaces_result(p)));
        *r.lock().unwrap() = Some(Box::new(move || send(&tx, &[answer])));
        None
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.events("notice").len() == 1, "알림").await;
    let epoch = c.events("notice")[0]["epoch"].as_u64().unwrap();
    // 다시 불러오기 전 문서가 누른 단추는 버린다.
    let stale = c.page_loading();
    c.link
        .notice_action(stale, epoch, "notice-1".into(), "reinstall".into());
    c.link
        .notice_action(c.generation(), epoch, "notice-1".into(), "reinstall".into());
    (release.lock().unwrap().take().unwrap())();
    wait_for(
        || core.received().contains(&"notice.action".into()),
        "notice.action",
    )
    .await;
    sleep(100).await;
    assert_eq!(core.count("notice.action"), 1);
}

#[tokio::test]
async fn a_request_over_16mib_is_not_sent_and_only_it_fails_as_invalid() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let big = "A".repeat(16 * 1024 * 1024);
    let r = c
        .request(
            "attachment.save",
            json!({ "workspaceId": "ws-1", "name": "big.bin", "dataBase64": big }),
        )
        .await;
    assert_eq!(kind(r), "invalid");
    c.request("core.ping", json!({})).await.unwrap();
    assert!(!core.received().contains(&"attachment.save".into()));
    assert!(c.ready());
}

#[tokio::test]
async fn open_create_and_refine_use_the_long_limit_and_the_rest_the_default() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let delayed = |result: Value| {
        move |_: &Value, tx: &Tx, id: u64| {
            let (tx, answer) = (tx.clone(), ok(id, result.clone()));
            later(150, move || send(&tx, &[answer]));
            None
        }
    };
    core.handle_with("session.open", delayed(json!({ "snapshot": { "seq": 0, "dataBase64": "" }, "cols": 80, "rows": 24, "running": true })));
    core.handle_with(
        "session.create",
        delayed(json!({ "sessionId": "s9", "snapshot": { "seq": 0, "dataBase64": "" } })),
    );
    core.handle_with("context.refine", delayed(json!({})));
    core.handle_with("session.list", delayed(json!([])));
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| {
                t.request_timeout = Duration::from_millis(50);
                t.slow_request_timeout = Duration::from_millis(1000);
            }),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let slow = [
        c.send("session.open", json!({ "sessionId": "s1", "cols": 80, "rows": 24 })),
        c.send("session.create", json!({ "workspacePath": "/w/project", "kind": "cli", "harness": "claude", "cols": 80, "rows": 24 })),
        c.send("context.refine", json!({ "workspaceId": "ws-1" })),
    ];
    for id in slow {
        c.result(id).await.unwrap();
    }
    assert_eq!(
        kind(
            c.request("session.list", json!({ "workspaceId": "ws-1" }))
                .await
        ),
        "timeout"
    );
}

// ─── 데스크톱에서 새로 생긴 경계 ───

// 잡는 결함: 답과 이벤트를 다른 길(명령의 돌려받는 값과 채널)로 보내, snapshot 답보다 그 뒤 출력이 먼저 화면에 닿는다.
#[tokio::test]
async fn a_reply_and_the_output_after_it_reach_the_channel_in_socket_order() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    core.handle_with("session.open", |p, tx, id| {
        send(
            tx,
            &[
                ok(id, json!({ "snapshot": { "seq": 5, "dataBase64": "" }, "cols": 80, "rows": 24, "running": true })),
                ev("session.output", json!({ "sessionId": p["sessionId"], "seq": 6, "dataBase64": "" })),
            ],
        );
        None
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let id = c.send(
        "session.open",
        json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
    );
    wait_for(|| c.events("session.output").len() == 1, "출력").await;
    let msgs = c.msgs();
    let reply = msgs.iter().position(|m| m["reqId"] == json!(id)).unwrap();
    let output = msgs
        .iter()
        .position(|m| m["method"] == "session.output")
        .unwrap();
    assert!(reply < output);
}

// 잡는 결함: 교체 질문이 바뀐 뒤 들어온 지난 질문의 답(다른 questionId)이나 다시 불러오기 전 문서의 답으로 core를 내린다.
#[tokio::test]
async fn an_answer_to_another_question_is_ignored() {
    let (_d, sock) = setup();
    let m = M::new(&sock, OLD);
    let old = m.old_core(1);
    let c = client(
        &m,
        NEW,
        Opts {
            answer: Arc::new(|_| None),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.confirm().len() == 1, "질문").await;
    c.link.answer(c.generation(), "q0", true);
    sleep(100).await;
    assert!(!old.received().contains(&"core.replace".into()));
    let q = c.states().last().unwrap()["questionId"]
        .as_str()
        .unwrap()
        .to_owned();
    // 다시 불러오기 전 문서의 답도 버린다.
    let stale = c.page_loading();
    c.link.answer(stale, &q, true);
    sleep(100).await;
    assert!(!old.received().contains(&"core.replace".into()));
    c.link.answer(c.generation(), &q, true);
    wait_for(|| c.ready(), "교체 뒤 ready").await;
}

// 잡는 결함: 다시 붙어 목록을 또 보낼 때 앞서 답으로 받은 id를 싣지 않아, 그사이 지운 프로젝트를 core가 다시 만든다.
#[tokio::test]
async fn a_resent_workspace_list_carries_the_ids_already_answered() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let first = m.start_core(NEW);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    c.link_set_workspaces(&["/a"]).await.unwrap();

    first.shutdown();
    let second = m.start_core(NEW);
    let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
    let s = Arc::clone(&sent);
    second.handle_with("host.workspaces.set", move |p, tx, id| {
        s.lock().unwrap().push(p.clone());
        send(tx, &[ok(id, workspaces_result(p))]);
        None
    });
    wait_for(|| c.ready_epochs().len() == 2, "다시 붙음").await;
    assert_eq!(
        *sent.lock().unwrap(),
        [json!({ "workspaces": ["/a"], "known": ["ws-1"] })]
    );
}

// 잡는 결함: 목록을 바꿀 때마다 그대로 보내 core가 낡은 목록을 늦게 받거나, 건너뛴 목록의 명령이 끝나지 않는다.
#[tokio::test]
async fn workspace_lists_sent_while_one_is_in_flight_collapse_to_the_last() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let lists: Arc<Mutex<Vec<Value>>> = Arc::default();
    let l = Arc::clone(&lists);
    core.handle_with("host.workspaces.set", move |p, tx, id| {
        l.lock().unwrap().push(p["workspaces"].clone());
        let (tx, answer) = (tx.clone(), ok(id, workspaces_result(p)));
        later(100, move || send(&tx, &[answer]));
        None
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let a = c
        .link
        .set_workspaces(c.generation(), vec!["/a".into()], vec![]);
    let b = c
        .link
        .set_workspaces(c.generation(), vec!["/b".into()], vec![]);
    let last = c
        .link
        .set_workspaces(c.generation(), vec!["/c".into()], vec![]);
    let (a, b, last) = tokio::join!(a, b, last);
    assert_eq!(
        *lists.lock().unwrap(),
        [json!(["/w/project"]), json!(["/a"]), json!(["/c"])]
    );
    let want = json!({ "workspaces": [{ "path": "/c", "workspaceId": "ws-1" }] });
    assert_eq!(
        [a.unwrap(), b.unwrap(), last.unwrap()],
        [want.clone(), want.clone(), want]
    );
}

// 잡는 결함: 화면이 그리지 못하는 세션 출력을 백엔드가 끝없이 쌓거나(앱 메모리), ack를 무시해 그린 출력까지 세어 멀쩡한 세션을
// 다시 열게 하거나, 넘친 뒤 다시 연 답이 와도 출력을 계속 버린다.
#[tokio::test]
async fn undrawn_output_over_4mib_is_dropped_with_a_resync_until_the_session_is_opened_again() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    core.handle_with("session.open", |_, _, _| {
        Some(json!({ "snapshot": { "seq": 4, "dataBase64": "" }, "cols": 80, "rows": 24, "running": true }))
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let open = c.send(
        "session.open",
        json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
    );
    c.result(open).await.unwrap();
    let open_gen = c.open_gen(open);
    // 디코딩하면 n MiB인 base64
    let mib = |n: usize| "A".repeat(n * 1024 * 1024 / 3 * 4);
    let output = |seq: u64, data: String| {
        core.emit(
            "session.output",
            json!({ "sessionId": "s1", "seq": seq, "dataBase64": data }),
        )
    };
    let outputs = || {
        c.events("session.output")
            .iter()
            .map(|e| e["params"]["seq"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };

    output(1, mib(3));
    wait_for(|| outputs().len() == 1, "첫 출력").await;
    c.link.ack(c.generation(), "s1", 1, open_gen);
    output(2, mib(3)); // 그린 3MiB는 세지 않는다
    output(3, mib(2)); // 그리지 않은 5MiB — 넘친다
    output(4, "QQ==".into());
    wait_for(|| c.msgs().iter().any(|m| m["type"] == "resync"), "resync").await;
    c.request(
        "session.open",
        json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    output(5, "QQ==".into());
    wait_for(|| outputs().contains(&5), "다시 연 뒤 출력").await;
    assert_eq!(outputs(), [1, 2, 5]);
    let resyncs: Vec<Value> = c
        .msgs()
        .into_iter()
        .filter(|m| m["type"] == "resync")
        .collect();
    assert_eq!(resyncs, [json!({ "type": "resync", "sessionId": "s1" })]);
}

// 잡는 결함: 지워진 세션은 화면이 core에 떼지 않고(release) 놓으므로, 백엔드가 그 세션의 붙음·붙기 번호·그리지 않은 출력을
// 계속 쥐어 세션을 지울 때마다 쌓인다.
#[tokio::test]
async fn a_removed_session_is_no_longer_tracked() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    core.handle_with("session.open", |_, _, _| {
        Some(json!({ "snapshot": { "seq": 0, "dataBase64": "" }, "cols": 80, "rows": 24, "running": true }))
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let open = c.send(
        "session.open",
        json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
    );
    c.result(open).await.unwrap();
    core.emit(
        "session.output",
        json!({ "sessionId": "s1", "seq": 1, "dataBase64": "QQ==" }),
    );
    wait_for(|| !c.events("session.output").is_empty(), "출력").await;
    assert!(c.link.tracks_session("s1"));

    core.emit("session.removed", json!({ "sessionId": "s1" }));
    wait_for(|| !c.events("session.removed").is_empty(), "삭제 알림").await;
    assert!(!c.link.tracks_session("s1"));
    // 지운 뒤 늦게 온 출력은 붙어 있지 않은 세션의 것이라 세지 않는다.
    core.emit(
        "session.output",
        json!({ "sessionId": "s1", "seq": 2, "dataBase64": "QQ==" }),
    );
    wait_for(|| c.events("session.output").len() == 2, "늦은 출력").await;
    assert!(!c.link.tracks_session("s1"));
}

// ─── 검토 라운드 1 ───

fn alive_tasks() -> usize {
    Handle::current().metrics().num_alive_tasks()
}

// 잡는 결함: core.replace 답 바로 뒤 소켓이 닫혀 끊김 표시를 아무도 구독하지 않은 채 보내면 그 값이 남지 않아, 닫힘을 기다리는
// 붙기 흐름이 영영 멈추고 새 core를 설치·기동하지 못한다.
#[tokio::test]
async fn a_socket_closed_right_after_the_replace_answer_still_moves_on_to_the_new_core() {
    let (_d, sock) = setup();
    let m = M::new(&sock, OLD);
    let old = m.old_core(0);
    let o = old.clone();
    old.handle_with("core.replace", move |_, tx, id| {
        send(tx, &[ok(id, json!({}))]);
        let _ = tx.send(Vec::new()); // 답을 쓴 바로 뒤 닫는다
        o.lock().closing = true;
        let o = o.clone();
        later(50, move || o.shutdown());
        None
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_ms(|| c.ready(), "새 core에 붙음", 5000).await;
    assert_eq!(m.core().version, NEW);
}

// 잡는 결함: 붙는 중(hello 답 전) dispose한 연결이 끝난 줄 모르고 다시 붙어 hello를 또 보내 core에 화면을 남긴다.
#[tokio::test]
async fn dispose_during_the_handshake_does_not_connect_again() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    core.handle_with("hello", |_, _, _| None);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| core.count("hello") == 1, "hello").await;
    c.link.dispose();
    sleep(200).await;
    assert_eq!(core.count("hello"), 1);
}

// 잡는 결함: 화면이 붙지 못하는 동안 요청이 끝없이 쌓여(건수·바이트) 앱 메모리를 다 쓴다.
#[tokio::test]
async fn requests_waiting_for_a_connection_are_capped_by_count_and_bytes() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let c = client(
        &m,
        NEW,
        Opts {
            install: Some(Arc::new(|| InstallOutcome::CoreRunning)),
            ..Opts::default()
        },
    );
    c.start();
    let ids: Vec<u64> = (0..1025).map(|_| c.send("core.ping", json!({}))).collect();
    assert_eq!(kind(c.result(ids[1024]).await), "unavailable");
    assert!(
        c.msgs().iter().all(|m| m["reqId"] != json!(ids[1023])),
        "상한 안의 요청은 기다린다"
    );

    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let c = client(
        &m,
        NEW,
        Opts {
            install: Some(Arc::new(|| InstallOutcome::CoreRunning)),
            ..Opts::default()
        },
    );
    c.start();
    let big =
        json!({ "workspaceId": "ws-1", "name": "b", "dataBase64": "A".repeat(15 * 1024 * 1024) });
    let ids: Vec<u64> = (0..5)
        .map(|_| c.send("attachment.save", big.clone()))
        .collect();
    assert_eq!(kind(c.result(ids[4]).await), "unavailable");
    assert!(
        c.msgs().iter().all(|m| m["reqId"] != json!(ids[3])),
        "상한 안의 요청은 기다린다"
    );
}

// 잡는 결함: core가 줄을 읽지 않는 동안 소켓 쓰기 대기열이 끝없이 쌓인다.
#[tokio::test]
async fn the_socket_write_queue_is_capped() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    core.reading.send_replace(false);
    let big =
        json!({ "workspaceId": "ws-1", "name": "b", "dataBase64": "A".repeat(15 * 1024 * 1024) });
    let ids: Vec<u64> = (0..5)
        .map(|_| c.send("attachment.save", big.clone()))
        .collect();
    assert_eq!(kind(c.result(ids[4]).await), "unavailable");
    assert!(c.msgs().iter().all(|m| m["reqId"] != json!(ids[3])));
    core.reading.send_replace(true);
}

// 잡는 결함: 시한이 지나 화면에는 실패로 알린 요청을 쓰기 대기열에서 뒤늦게 core에 보내 실제로 실행한다.
#[tokio::test]
async fn a_queued_line_past_its_deadline_is_not_written() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| t.request_timeout = Duration::from_millis(500)),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.ready(), "ready").await;
    core.reading.send_replace(false);
    // core가 1MiB만 읽고 멈춰, 이 줄을 쓰는 동안 뒤 줄이 대기열에서 시한을 넘긴다.
    let big =
        json!({ "workspaceId": "ws-1", "name": "b", "dataBase64": "A".repeat(4 * 1024 * 1024) });
    c.send("attachment.save", big);
    let ping = c.send("session.rename", json!({ "sessionId": "s1", "title": "t" }));
    assert_eq!(kind(c.result(ping).await), "timeout");
    core.reading.send_replace(true);
    wait_for(
        || core.received().contains(&"attachment.save".into()),
        "앞 줄",
    )
    .await;
    c.request("core.ping", json!({})).await.unwrap();
    assert!(!core.received().contains(&"session.rename".into()));
}

// 잡는 결함: 답을 받은 요청의 시한 타이머가 시한까지 살아 있어(기본 30초) 요청마다 작업과 연결 참조가 쌓인다.
#[tokio::test]
async fn answered_requests_leave_no_timer_behind() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    m.start_core(NEW);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    c.request("core.ping", json!({})).await.unwrap();
    sleep(20).await;
    let before = alive_tasks();
    for _ in 0..20 {
        c.request("core.ping", json!({})).await.unwrap();
    }
    sleep(20).await;
    assert!(alive_tasks() <= before, "{} → {}", before, alive_tasks());
}

// 잡는 결함: 갱신 하나가 로컬 시한을 넘겼다고 끝난 것으로 보고 다음 목록을 보내, core에서 앞 목록이 뒤 목록보다 늦게 처리된다.
#[tokio::test]
async fn a_slow_workspace_update_is_followed_only_after_it_completes() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let lists: Arc<Mutex<Vec<Value>>> = Arc::default();
    let l = Arc::clone(&lists);
    core.handle_with("host.workspaces.set", move |p, tx, id| {
        l.lock().unwrap().push(p["workspaces"].clone());
        let delay = if p["workspaces"] == json!(["/a"]) {
            300
        } else {
            0
        };
        let (tx, answer) = (tx.clone(), ok(id, workspaces_result(p)));
        later(delay, move || send(&tx, &[answer]));
        None
    });
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| t.request_timeout = Duration::from_millis(100)),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.ready(), "ready").await;
    assert_eq!(
        kind_of(
            c.link
                .set_workspaces(c.generation(), vec!["/a".into()], vec![])
                .await
        ),
        "timeout"
    );
    drop(
        c.link
            .set_workspaces(c.generation(), vec!["/b".into()], vec![]),
    );
    sleep(100).await;
    assert_eq!(
        lists.lock().unwrap().len(),
        2,
        "앞 갱신이 끝나기 전에 보내지 않는다"
    );
    wait_for(|| lists.lock().unwrap().len() == 3, "앞 갱신 뒤 최신 목록").await;
    assert_eq!(lists.lock().unwrap()[2], json!(["/b"]));
}

fn kind_of(r: crate::error::AppResult<Value>) -> String {
    r.expect_err("오류여야 한다").kind
}

// 잡는 결함: 연 워크스페이스가 없을 때 붙으면 workspaces 메시지가 없어 화면이 목록 상태(비었음)를 모른다.
#[tokio::test]
async fn an_empty_workspace_list_is_still_reported_on_connect() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let c = client(
        &m,
        NEW,
        Opts {
            workspaces: Vec::new(),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.ready(), "ready").await;
    wait_for(
        || c.msgs().iter().any(|m| m["type"] == "workspaces"),
        "workspaces",
    )
    .await;
    let ws = c
        .msgs()
        .into_iter()
        .find(|m| m["type"] == "workspaces")
        .unwrap();
    assert_eq!(ws["result"], json!({ "workspaces": [] }));
    assert!(!core.received().contains(&"host.workspaces.set".into()));
}

// 잡는 결함: base64 끝 패딩까지 바이트로 세어 4MiB 경계에서 멀쩡한 세션을 다시 열게 한다.
#[tokio::test]
async fn undrawn_output_counts_decoded_bytes_at_the_4mib_boundary() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    core.handle_with("session.open", |_, _, _| {
        Some(json!({ "snapshot": { "seq": 0, "dataBase64": "" }, "cols": 80, "rows": 24, "running": true }))
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    c.request(
        "session.open",
        json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    // 디코딩하면 정확히 4MiB(4194304 = 3 × 1398101 + 1)
    let four_mib = format!("{}AA==", "A".repeat(1_398_101 * 4));
    core.emit(
        "session.output",
        json!({ "sessionId": "s1", "seq": 1, "dataBase64": four_mib }),
    );
    core.emit(
        "session.output",
        json!({ "sessionId": "s1", "seq": 2, "dataBase64": "" }),
    );
    wait_for(|| c.events("session.output").len() == 2, "경계 안 출력").await;
    core.emit(
        "session.output",
        json!({ "sessionId": "s1", "seq": 3, "dataBase64": "AA==" }),
    );
    wait_for(
        || c.msgs().iter().any(|m| m["type"] == "resync"),
        "1바이트 넘침",
    )
    .await;
}

// 잡는 결함: 메인 웹뷰를 다시 불러와도 core 화면 연결을 그대로 두어, 앞 문서가 붙였던 세션이 떠나지 않는다(유일한 화면이던
// 셸 세션이 계속 돈다). 같은 문서가 채널을 다시 거는 것(등록 재시도)은 연결을 끊지 않는다.
#[tokio::test]
async fn a_reloaded_document_reconnects_so_the_old_page_sessions_are_left() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    c.start(); // 같은 문서의 재등록 — 지금 상태만 다시 받는다
    sleep(50).await;
    assert_eq!(core.count("hello"), 1);

    core.handle_with("context.get", |_, _, _| None);
    let late = c.send("context.get", json!({ "workspaceId": "ws-1" }));
    wait_for(
        || core.received().contains(&"context.get".into()),
        "앞 문서 요청 도착",
    )
    .await;
    c.reload();
    wait_for(|| c.ready_epochs().contains(&2), "새 연결").await;
    assert_eq!(core.count("hello"), 2);
    assert_eq!(core.lock().hosts.len(), 1, "앞 연결은 닫혔다");
    sleep(20).await;
    assert!(
        c.msgs().iter().all(|m| m["reqId"] != json!(late)),
        "앞 문서의 요청 답은 새 채널에 가지 않는다"
    );
}

/// 세션 `s1`·`s2`에 붙은 문서를 다시 불러와 새 연결이 선 상태. 가짜 core의 `hosts`는 아직 떠나지 않은 화면이다.
async fn reloaded_with_two_sessions(
    leave_limit: Duration,
) -> (tempfile::TempDir, FakeCore, Client) {
    let (d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    core.handle_with("session.open", |_, _, _| {
        Some(json!({ "snapshot": { "seq": 0, "dataBase64": "" }, "cols": 80, "rows": 24, "running": true }))
    });
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| t.leave_limit = leave_limit),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.ready(), "ready").await;
    for s in ["s1", "s2"] {
        c.request("session.open", json!({ "sessionId": s }))
            .await
            .unwrap();
    }
    c.reload();
    wait_for(|| c.ready_epochs().contains(&2), "새 연결").await;
    (d, core, c)
}

// 잡는 결함: 창을 다시 불러오면 새 문서가 세션을 다시 열기 전에 앞 연결이 떠나, core가 마지막 화면이 떠난 것으로 보고 도는 하니스와 셸을
// 끝낸다. 모두 다시 연 뒤에는 앞 연결이 남아 떠난 화면이 세션을 계속 붙들지 않는다.
#[tokio::test]
async fn the_old_connection_leaves_only_after_the_new_document_reopened_its_sessions() {
    let (_d, core, c) = reloaded_with_two_sessions(Duration::from_secs(30)).await;
    c.request("session.open", json!({ "sessionId": "s1" }))
        .await
        .unwrap();
    sleep(50).await;
    assert_eq!(core.lock().hosts.len(), 2, "s2를 아직 다시 열지 않았다");
    c.request("session.open", json!({ "sessionId": "s2" }))
        .await
        .unwrap();
    wait_for(|| core.lock().hosts.len() == 1, "앞 연결이 떠남").await;
}

// 잡는 결함: 새 문서가 되살리지 않은 세션(닫힌 탭)을 앞 연결이 끝없이 붙들어 하니스와 셸이 화면 없이 계속 돈다.
#[tokio::test]
async fn the_old_connection_leaves_at_the_limit_when_a_session_is_not_reopened() {
    let (_d, core, c) = reloaded_with_two_sessions(Duration::from_millis(300)).await;
    c.request("session.open", json!({ "sessionId": "s1" }))
        .await
        .unwrap();
    assert_eq!(core.lock().hosts.len(), 2);
    wait_for(|| core.lock().hosts.len() == 1, "한도 뒤 앞 연결이 떠남").await;
}

// 잡는 결함: 다시 연(이어 연) 세션에서 앞 붙기의 큰 seq로 온 늦은 ack가 새 PTY의 출력을 그린 것으로 쳐, 화면이 못 그린 출력이
// 4MiB를 넘어도 resync를 보내지 않는다.
#[tokio::test]
async fn an_ack_from_an_earlier_open_does_not_count_for_the_current_one() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    core.handle_with("session.open", |_, _, _| {
        Some(json!({ "snapshot": { "seq": 0, "dataBase64": "" }, "cols": 80, "rows": 24, "running": true }))
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let first = c.send(
        "session.open",
        json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
    );
    c.result(first).await.unwrap();
    let old = c.open_gen(first);
    let again = c.send(
        "session.open",
        json!({ "sessionId": "s1", "cols": 80, "rows": 24 }),
    );
    c.result(again).await.unwrap();
    assert_ne!(c.open_gen(again), old);
    let mib = |n: usize| "A".repeat(n * 1024 * 1024 / 3 * 4);
    core.emit(
        "session.output",
        json!({ "sessionId": "s1", "seq": 1, "dataBase64": mib(3) }),
    );
    wait_for(|| c.events("session.output").len() == 1, "출력").await;
    c.link.ack(c.generation(), "s1", 1000, old);
    core.emit(
        "session.output",
        json!({ "sessionId": "s1", "seq": 2, "dataBase64": mib(2) }),
    );
    wait_for(|| c.msgs().iter().any(|m| m["type"] == "resync"), "resync").await;
}

// 잡는 결함: 앱이 끝날 때 아직 프로세스를 띄우지 않은 serve 기동(로그인 셸 환경을 읽는 중)이 남아, 앱이 끝난 뒤 core를 띄운다.
#[tokio::test]
async fn dispose_cancels_a_serve_start_that_has_not_spawned_yet() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let mm = m.clone();
    m.lock().spawn_override = Some(Box::new(move || {
        let (tx, exited) = oneshot::channel();
        let mm = mm.clone();
        let start = tokio::spawn(async move {
            sleep(100).await; // 환경을 읽는 사이
            mm.start_core(NEW);
            let _ = tx.send(());
        });
        Some(ServeHandle {
            exited,
            cancel: Some(start.abort_handle()),
        })
    }));
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.spawn() == 1, "기동").await;
    c.link.dispose();
    sleep(200).await;
    assert_eq!(m.lock().cores_started, 0);
}

// 잡는 결함: 설치(self-install) 도중 dispose하면 그 종료 표시를 아무도 구독하지 않아 값이 남지 않고, 설치가 끝난 뒤 시작한 재시도
// 대기(core-running 재시도)가 종료를 못 보고 한참 살아 있다.
#[tokio::test]
async fn dispose_during_the_install_leaves_no_retry_behind() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let c = client(
        &m,
        NEW,
        Opts {
            install: Some(Arc::new(|| InstallOutcome::CoreRunning)),
            install_delay: Duration::from_millis(50),
            timing: timing(|t| t.core_running_retry = Duration::from_secs(60)),
            ..Opts::default()
        },
    );
    let before = alive_tasks();
    c.start();
    wait_for(|| c.install() == 1, "설치 시작").await;
    c.link.dispose();
    sleep(100).await;
    assert_eq!(
        alive_tasks(),
        before,
        "재시도를 기다리는 작업이 남지 않는다"
    );
}

// ─── 검토 라운드 2 ───

// 잡는 결함: 새 문서가 채널을 걸어 소켓을 닫는 순간 상태가 ready로 남아, 그 사이 새 페이지의 요청이 대기열이 아니라 끊김으로 실패한다.
#[tokio::test]
async fn requests_right_after_a_new_document_registers_wait_for_the_new_connection() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    m.start_core(NEW);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    c.reload();
    c.request("core.ping", json!({})).await.unwrap();
}

// 잡는 결함: core가 목록 갱신에 늦게 답하는 동안 연결을 닫고 다시 붙어, core가 이 화면이 떠난 것으로 보고 이 화면만 보던 셸을
// 끝낸다. 갱신은 소켓을 닫지 않고 답을 기다리며, 그 사이 들어온 목록은 마지막 것만 답 뒤에 보낸다.
#[tokio::test]
async fn a_late_workspace_answer_keeps_the_connection_and_the_last_list_follows_it() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let lists: Arc<Mutex<Vec<Value>>> = Arc::default();
    let l = Arc::clone(&lists);
    core.handle_with("host.workspaces.set", move |p, tx, id| {
        l.lock().unwrap().push(p["workspaces"].clone());
        let delay = if p["workspaces"] == json!(["/a"]) {
            600
        } else {
            0
        };
        let (tx, answer) = (tx.clone(), ok(id, workspaces_result(p)));
        later(delay, move || send(&tx, &[answer]));
        None
    });
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| t.request_timeout = Duration::from_millis(200)),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.ready(), "ready").await;
    assert_eq!(kind_of(c.link_set_workspaces(&["/a"]).await), "timeout");
    drop(c.link_set_workspaces(&["/b"]));
    drop(c.link_set_workspaces(&["/c"]));
    wait_for(|| lists.lock().unwrap().len() == 3, "답 뒤 마지막 목록").await;
    sleep(100).await;
    assert_eq!(
        *lists.lock().unwrap(),
        [json!(["/w/project"]), json!(["/a"]), json!(["/c"])]
    );
    assert_eq!(c.ready_epochs(), [1]);
}

// 잡는 결함: 목록 한 줄이 16MiB를 넘으면 갱신이 조용히 버려져 명령이 시한까지 매달린다.
#[tokio::test]
async fn an_oversized_workspace_list_fails_at_once_as_invalid() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    m.start_core(NEW);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let started = Instant::now();
    let r = c
        .link_set_workspaces(&[&"p".repeat(16 * 1024 * 1024)])
        .await;
    assert_eq!(kind_of(r), "invalid");
    assert!(started.elapsed() < Duration::from_secs(2));
}

// 잡는 결함: 쓰기 대기열이 찼을 때 목록 갱신을 조용히 버려, 대기열이 비어도 core가 최신 목록을 받지 못한다.
#[tokio::test]
async fn a_workspace_update_refused_by_a_full_write_queue_is_sent_once_there_is_room() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    core.reading.send_replace(false);
    // 쓰기 대기열을 64MiB 가까이 채운다(한 줄 16MiB 상한 안의 줄 넷)
    let big = json!({ "workspaceId": "ws-1", "name": "b", "dataBase64": "A".repeat(16 * 1024 * 1024 - 200) });
    for _ in 0..4 {
        c.send("attachment.save", big.clone());
    }
    let long = "/x".repeat(500);
    let update = c.link_set_workspaces(&[&long]);
    sleep(100).await;
    core.reading.send_replace(true);
    update.await.unwrap();
    assert!(core.received().contains(&"host.workspaces.set".into()));
}

// 잡는 결함: 시한으로 끝난 session.open·create가 core에서 늦게 성공하면 화면 없는 세션에 이 화면이 붙은 채 남거나(탭을 닫아도 세션이
// 끝나지 않는다), 그 붙기를 떼는 detach가 그 사이 새 탭이 연 붙기까지 뗀다. 늦은 성공은 화면에 알리고, 화면이 떼 달라고 할 때
// 그 붙기가 아직 그 세션의 마지막 붙기일 때만 뗀다.
#[tokio::test]
async fn a_late_success_of_a_timed_out_open_or_create_is_reported_and_detached_only_while_current()
{
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    core.handle_with("session.open", move |p, tx, id| {
        let answer = ok(id, json!({ "snapshot": { "seq": 0, "dataBase64": "" }, "cols": 80, "rows": 24, "running": true }));
        // 세션마다 첫 open만 늦게 답한다
        let mut seen = seen.lock().unwrap();
        if !seen.contains(&p["sessionId"]) {
            seen.push(p["sessionId"].clone());
            let tx = tx.clone();
            later(300, move || send(&tx, &[answer]));
            return None;
        }
        Some(answer["result"].clone())
    });
    core.handle_with("session.create", |_, tx, id| {
        let (tx, answer) = (
            tx.clone(),
            ok(
                id,
                json!({ "sessionId": "s9", "snapshot": { "seq": 0, "dataBase64": "" } }),
            ),
        );
        later(300, move || send(&tx, &[answer]));
        None
    });
    let c = client(
        &m,
        NEW,
        Opts {
            timing: timing(|t| t.slow_request_timeout = Duration::from_millis(100)),
            ..Opts::default()
        },
    );
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let open = |s: &str| json!({ "sessionId": s, "cols": 80, "rows": 24 });
    // s1: 시한 실패 뒤 다시 열어 붙었다 — 알리지 않는다. s2·create(s9): 붙은 화면이 없다 — 알린다.
    assert_eq!(kind(c.request("session.open", open("s1")).await), "timeout");
    c.request("session.open", open("s1")).await.unwrap();
    assert_eq!(kind(c.request("session.open", open("s2")).await), "timeout");
    let create = json!({ "workspacePath": "/w/project", "kind": "cli", "harness": "claude", "cols": 80, "rows": 24 });
    assert_eq!(kind(c.request("session.create", create).await), "timeout");
    let lates = || -> Vec<Value> {
        c.msgs()
            .into_iter()
            .filter(|m| m["type"] == "late")
            .collect()
    };
    wait_for(|| lates().len() == 2, "늦은 성공 알림").await;
    let late = lates();
    assert_eq!(
        (late[0]["sessionId"].clone(), late[1]["sessionId"].clone()),
        (json!("s2"), json!("s9"))
    );
    let gen_of = |m: &Value| m["openGen"].as_u64().unwrap();
    // 화면이 떼 달라고 하기 전에는 떼지 않는다. 그 사이 새 탭이 s2를 열어 붙었으면 앞 붙기의 떼기는 버린다.
    assert_eq!(core.count("session.detach"), 0);
    c.request("session.open", open("s2")).await.unwrap();
    c.link
        .detach_late(c.generation(), 1, "s2".into(), gen_of(&late[0]))
        .await
        .unwrap();
    c.link
        .detach_late(c.generation(), 1, "s9".into(), gen_of(&late[1]))
        .await
        .unwrap();
    assert_eq!(core.count("session.detach"), 1);
}

// 잡는 결함: core가 답하지 않는 동안 보낸 요청의 답 대기가 끝없이 쌓인다.
#[tokio::test]
async fn requests_waiting_for_an_answer_are_capped() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    core.handle_with("core.ping", |_, _, _| None);
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let ids: Vec<u64> = (0..1025).map(|_| c.send("core.ping", json!({}))).collect();
    assert_eq!(kind(c.result(ids[1024]).await), "unavailable");
    assert!(c.msgs().iter().all(|m| m["reqId"] != json!(ids[1023])));
}

// 잡는 결함: 다시 불러오기 전 문서의 명령이 늦게 접수되면(같은 문서 id를 쓰는 다른 페이지 포함) 새 문서의 상태를 바꾼다 —
// 앞 페이지의 요청이 core에 가고, 앞 페이지의 목록이 새 목록을 덮고, 앞 페이지의 채널이 다시 걸린다.
#[tokio::test]
async fn commands_from_the_document_before_a_reload_are_dropped() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    let core = m.start_core(NEW);
    let lists: Arc<Mutex<Vec<Value>>> = Arc::default();
    let l = Arc::clone(&lists);
    core.handle_with("host.workspaces.set", move |p, _, _| {
        l.lock().unwrap().push(p["workspaces"].clone());
        Some(workspaces_result(p))
    });
    let c = client(&m, NEW, Opts::default());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    let old = c.page_loading();
    let stale = c
        .link
        .request(old, 99, "core.ping".into(), json!({}))
        .unwrap_err();
    // 화면은 이 표시를 보고 세대를 다시 받아 다시 건다.
    assert_eq!(stale.data, Some(json!({ "reason": "generation" })));
    assert!(c.link.subscribe(old, Arc::clone(&c.sink)).is_err());
    assert_eq!(
        kind_of(
            c.link
                .set_workspaces(old, vec!["/old".into()], vec![])
                .await
        ),
        "unavailable"
    );
    c.start();
    wait_for(|| c.ready_epochs().contains(&2), "새 문서로 다시 붙음").await;
    c.request("core.ping", json!({})).await.unwrap();
    assert_eq!(core.count("core.ping"), 1);
    assert_eq!(
        *lists.lock().unwrap(),
        [json!(["/w/project"]), json!(["/w/project"])]
    );
}

// 잡는 결함: 채널이 죽으면(첫 상태도 못 보냄, 또는 그 뒤 전송 실패) 화면이 모른 채 요청이 영영 답을 받지 못한다.
#[tokio::test]
async fn a_dead_channel_fails_registration_and_later_requests_until_registered_again() {
    let (_d, sock) = setup();
    let m = M::new(&sock, NEW);
    m.start_core(NEW);
    let c = client(&m, NEW, Opts::default());
    let dead: Sink = Arc::new(|_| false);
    assert!(c.link.subscribe(c.generation(), Arc::clone(&dead)).is_err());
    c.start();
    wait_for(|| c.ready(), "ready").await;
    // 그 뒤 채널이 죽는다: 다음 메시지에서 등록이 풀리고, 요청은 받지 않는다(화면이 다시 건다).
    let alive = Arc::new(AtomicBool::new(true));
    let a = Arc::clone(&alive);
    let sink = Arc::clone(&c.sink);
    let flaky: Sink = Arc::new(move |m| a.load(Ordering::SeqCst) && sink(m));
    c.link.subscribe(c.generation(), flaky).unwrap();
    alive.store(false, Ordering::SeqCst);
    c.link.set_focused(true);
    let _ = c
        .link
        .request(c.generation(), 500, "core.ping".into(), json!({}));
    sleep(100).await;
    assert!(
        c.link
            .request(c.generation(), 501, "core.ping".into(), json!({}))
            .is_err()
    );
    c.start();
    c.request("core.ping", json!({})).await.unwrap();
}
