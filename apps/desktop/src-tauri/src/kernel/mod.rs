//! `kernel_*` 명령: 노트북 탭의 Jupyter 커널(spec/02 6.3절 노트북 탭). 데스크톱 백엔드가 커널 프로세스를 띄우고 Jupyter
//! 메시지 규약(ZeroMQ 위, wire.rs)으로 말한다. 노트북 탭 하나에 커널 하나이고, 탭이 닫히거나 앱이 끝나면 끈다.
//!
//! - `kernel_specs { cwd }`: 고를 수 있는 커널(spec.rs). Python 환경은 `ipykernel`이 들어 있을 때만 올린다.
//! - `kernel_start { spec, cwd, onEvent }` → id: 연결 파일(포트 5개, 서명 키)을 임시 폴더에 쓰고 커널을 띄운 뒤 shell ·
//!   iopub · control 소켓을 붙인다. iopub 구독이 실제로 닿을 때까지(`kernel_info_request`의 상태 알림이 올 때까지) 기다린 뒤
//!   돌아온다 — 그 전에 실행하면 출력 앞부분을 잃는다.
//! - `onEvent`로 보내는 것: `{kind:'iopub'|'reply', msgType, parentId, content}`, 커널이 끝나면 `{kind:'exit', code}`.
//! - `kernel_execute { id, code }` → msg_id(출력의 parentId와 맞춰 셀을 찾는다). `kernel_interrupt`는 도는 셀을 멈추고,
//!   `kernel_restart`는 끄고 같은 정의로 다시 띄운다, `kernel_shutdown`은 `shutdown_request` 뒤 2초 안에 안 끝나면 죽인다.
//! - 메인 문서를 다시 불러오거나 앱이 끝나면 모든 커널을 죽인다(그 탭들은 정리 없이 사라진다).

mod spec;
mod wire;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ergane_platform::env::HOME_VAR;
use ergane_platform::process::{Group, Launch, Prepare, alive};
use ergane_platform::random;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, Runtime};
use tokio::io::AsyncReadExt;
use tokio::sync::Mutex as AsyncMutex;
use zeromq::{DealerSocket, Socket, SocketOptions, SocketRecv, SocketSend, SubSocket, ZmqMessage};

pub use spec::KernelSpec;

use crate::error::{AppError, AppResult, NOT_FOUND, UNAVAILABLE};
use crate::platform::kernel as platform;
use crate::service::{Args, Client, Event, Sink, out, unknown};

/// 커널을 띄우거나 말하지 못했다.
fn fail(message: impl Into<String>) -> AppError {
    AppError::new(UNAVAILABLE, message)
}

const READY_LIMIT: Duration = Duration::from_secs(60);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

#[derive(Default, Clone)]
pub struct Kernels {
    all: Arc<Mutex<HashMap<String, Arc<Kernel>>>>,
    /// 다른 기기의 앱이 띄운 커널이다. 출력을 남겨 두었다가 다시 붙으면 이어 보낸다.
    keep: bool,
}

pub struct Kernel {
    spec: KernelSpec,
    cwd: PathBuf,
    output: Arc<Output>,
    live: AsyncMutex<Option<Live>>,
    /// 띄울 때마다 는다. 지난 프로세스의 끝 알림을 버린다(다시 시작).
    generation: AtomicU64,
    /// 지금 프로세스(묶음 대표). 앱이 끝날 때 잠금 없이 죽이려고 따로 둔다.
    pid: AtomicU32,
}

/// 다시 붙을 쪽을 위해 남겨 두는 출력의 크기. 넘으면 오래된 것부터 버린다.
const KEEP_BYTES: usize = 32 * 1024 * 1024;

/// 커널 출력이 나가는 곳. 메시지마다 번호(`seq`)를 단다. 다른 기기가 띄운 커널이면 보낸 것도 남겨 두었다가, 다시 붙은 쪽이 받은 번호
/// 뒤부터 다시 보낸다 — 네트워크가 끊긴 것은 한참 뒤에야 알 수 있어, 보내기에 성공했다고 닿은 것이 아니다.
pub struct Output {
    keep: bool,
    inner: Mutex<OutputState>,
}

struct OutputState {
    sink: Sink,
    seq: u64,
    kept: VecDeque<(u64, usize, Value)>,
    bytes: usize,
}

impl Output {
    fn new(sink: Sink, keep: bool) -> Output {
        Output {
            keep,
            inner: Mutex::new(OutputState {
                sink,
                seq: 0,
                kept: VecDeque::new(),
                bytes: 0,
            }),
        }
    }

    fn send(&self, mut v: Value) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.seq += 1;
        v["seq"] = json!(g.seq);
        if self.keep {
            let (seq, size) = (g.seq, v.to_string().len());
            g.bytes += size;
            g.kept.push_back((seq, size, v.clone()));
            while g.bytes > KEEP_BYTES {
                let Some((_, size, _)) = g.kept.pop_front() else {
                    break;
                };
                g.bytes -= size;
            }
        }
        (g.sink)(Event::Json(v));
    }

    fn attach(&self, sink: Sink, after: u64) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.sink = sink;
        for (_, _, v) in g.kept.iter().filter(|(seq, _, _)| *seq > after) {
            (g.sink)(Event::Json(v.clone()));
        }
    }
}

struct Live {
    pid: u32,
    interrupt: platform::Interrupt,
    key: Vec<u8>,
    session: String,
    shell: zeromq::DealerSendHalf,
    control: DealerSocket,
    conn_file: PathBuf,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for Live {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
        let _ = std::fs::remove_file(&self.conn_file);
    }
}

/// 지금 UTC 시각(ISO 8601, 메시지 header의 date).
fn now_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    // 날짜 계산: Howard Hinnant의 civil_from_days.
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn free_ports() -> AppResult<[u16; 5]> {
    let listeners = (0..5)
        .map(|_| std::net::TcpListener::bind("127.0.0.1:0"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut ports = [0u16; 5];
    for (i, l) in listeners.iter().enumerate() {
        ports[i] = l.local_addr()?.port();
    }
    Ok(ports)
}

fn frames_of(m: &ZmqMessage) -> Vec<&[u8]> {
    m.iter().map(|b| b.as_ref()).collect()
}

fn to_zmq(frames: Vec<Vec<u8>>) -> AppResult<ZmqMessage> {
    ZmqMessage::try_from(
        frames
            .into_iter()
            .map(bytes::Bytes::from)
            .collect::<Vec<_>>(),
    )
    .map_err(|e| fail(format!("빈 메시지: {e:?}")))
}

fn event(kind: &str, m: &wire::Message) -> Value {
    json!({ "kind": kind, "msgType": m.msg_type(), "parentId": m.parent_id(), "content": m.content })
}

async fn connect<S: Socket>(socket: &mut S, port: u16) -> AppResult<()> {
    socket
        .connect(&format!("tcp://127.0.0.1:{port}"))
        .await
        .map_err(|e| {
            fail(format!("커널에 붙지 못했다: {e}"))
                .with_text("kernel.send-failed", [("detail", e.to_string())])
        })
}

fn options() -> SocketOptions {
    let mut o = SocketOptions::default();
    o.connect_timeout(READY_LIMIT);
    o
}

/// 커널을 띄우고 붙는다. 준비될 때까지(iopub이 닿을 때까지) 기다린다.
async fn launch(k: &Arc<Kernel>) -> AppResult<Live> {
    let ports = free_ports()?;
    let key = random::hex(16)?;
    let conn_file = std::env::temp_dir().join(format!("ergane-kernel-{}.json", random::hex(6)?));
    let conn = json!({
        "shell_port": ports[0], "iopub_port": ports[1], "stdin_port": ports[2],
        "control_port": ports[3], "hb_port": ports[4], "ip": "127.0.0.1", "key": key,
        "transport": "tcp", "signature_scheme": "hmac-sha256", "kernel_name": k.spec.spec_name,
    });
    std::fs::write(&conn_file, conn.to_string())?;

    let env = crate::env::shell_env().await;
    let argv: Vec<String> = k
        .spec
        .argv
        .iter()
        .map(|a| a.replace("{connection_file}", &conn_file.to_string_lossy()))
        .collect();
    let mut command = if Path::new(&argv[0]).is_absolute() {
        let mut command = tokio::process::Command::new(&argv[0]);
        command.env_clear().envs(env.iter());
        command
    } else {
        crate::env::command(&argv[0], &env)?
    };
    command
        .args(&argv[1..])
        .current_dir(ergane_platform::path::native(&k.cwd))
        .prepare(Launch::Group)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(false);
    let (mut child, interrupt) = platform::spawn(&mut command).map_err(|e| {
        fail(format!("커널을 띄우지 못했다: {e}"))
            .with_text("kernel.start-failed", [("detail", e.to_string())])
    })?;
    let pid = child.id().unwrap_or(0);
    k.pid.store(pid, Ordering::SeqCst);
    let generation = k.generation.fetch_add(1, Ordering::SeqCst) + 1;

    // 시작 오류(모듈 없음 등)를 알리려고 stderr 끝부분을 모은다.
    let stderr_tail = Arc::new(Mutex::new(String::new()));
    let mut tasks = Vec::new();
    if let Some(mut err) = child.stderr.take() {
        let tail = stderr_tail.clone();
        tasks.push(tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let mut t = tail.lock().unwrap();
                t.push_str(&String::from_utf8_lossy(&buf[..n]));
                if t.len() > 4000 {
                    let cut = t.len() - 4000;
                    let cut = (cut..t.len())
                        .find(|i| t.is_char_boundary(*i))
                        .unwrap_or(t.len());
                    t.drain(..cut);
                }
            }
        }));
    }
    let (exited_tx, mut exited_rx) = tokio::sync::watch::channel::<Option<i32>>(None);
    {
        let k = k.clone();
        tasks.push(tokio::spawn(async move {
            let code = child.wait().await.ok().and_then(|s| s.code()).unwrap_or(-1);
            let _ = exited_tx.send(Some(code));
            if k.generation.load(Ordering::SeqCst) == generation {
                k.output.send(json!({ "kind": "exit", "code": code }));
            }
        }));
    }
    let died = |code: Option<i32>, tail: &Arc<Mutex<String>>| {
        let tail = tail.lock().unwrap().trim().to_owned();
        fail(format!(
            "커널이 시작하다 끝났다(종료 코드 {}): {tail}",
            code.unwrap_or(-1)
        ))
        .with_text("kernel.start-failed", [("detail", tail.to_string())])
    };

    let key_bytes = key.into_bytes();
    let session = random::hex(8)?;
    let mut iopub = SubSocket::with_options(options());
    let mut shell = DealerSocket::with_options(options());
    let mut control = DealerSocket::with_options(options());
    let connected = async {
        connect(&mut iopub, ports[1]).await?;
        iopub.subscribe("").await.map_err(|e| {
            fail(format!("iopub 구독 실패: {e}"))
                .with_text("kernel.send-failed", [("detail", e.to_string())])
        })?;
        connect(&mut shell, ports[0]).await?;
        connect(&mut control, ports[3]).await
    };
    tokio::select! {
        r = connected => r?,
        code = exited_rx.wait_for(Option::is_some) => {
            let code = code.ok().and_then(|c| *c);
            return Err(died(code, &stderr_tail));
        }
    }
    let (mut shell_tx, mut shell_rx) = shell.split();

    // 준비 확인: kernel_info_request를 보내고, 그 부모 id가 달린 iopub 알림이 올 때까지 다시 보낸다(구독이 늦게 닿으면 앞
    // 알림을 놓친다 — ZeroMQ PUB/SUB의 늦은 합류).
    let ready = async {
        loop {
            let id = random::hex(8)?;
            let frames = wire::encode(
                &key_bytes,
                &session,
                &id,
                "kernel_info_request",
                &json!({}),
                &now_iso(),
            );
            shell_tx.send(to_zmq(frames)?).await.map_err(|e| {
                fail(format!("커널에 보내지 못했다: {e}"))
                    .with_text("kernel.send-failed", [("detail", e.to_string())])
            })?;
            let wait = async {
                loop {
                    let Ok(m) = iopub.recv().await else {
                        return false;
                    };
                    if wire::decode(&key_bytes, &frames_of(&m))
                        .is_some_and(|m| m.parent_id() == Some(id.as_str()))
                    {
                        return true;
                    }
                }
            };
            if let Ok(true) = tokio::time::timeout(Duration::from_millis(500), wait).await {
                return Ok::<(), AppError>(());
            }
        }
    };
    tokio::select! {
        r = tokio::time::timeout(READY_LIMIT, ready) => {
            r.map_err(|_| fail("커널이 시한 안에 준비되지 않았다").with_text("kernel.not-ready", []))??;
        }
        code = exited_rx.wait_for(Option::is_some) => {
            let code = code.ok().and_then(|c| *c);
            return Err(died(code, &stderr_tail));
        }
    }

    {
        let (output, key) = (k.output.clone(), key_bytes.clone());
        tasks.push(tokio::spawn(async move {
            while let Ok(m) = iopub.recv().await {
                if let Some(m) = wire::decode(&key, &frames_of(&m)) {
                    output.send(event("iopub", &m));
                }
            }
        }));
    }
    {
        let (output, key) = (k.output.clone(), key_bytes.clone());
        tasks.push(tokio::spawn(async move {
            while let Ok(m) = shell_rx.recv().await {
                if let Some(m) = wire::decode(&key, &frames_of(&m)) {
                    output.send(event("reply", &m));
                }
            }
        }));
    }
    Ok(Live {
        pid,
        interrupt,
        key: key_bytes,
        session,
        shell: shell_tx,
        control,
        conn_file,
        tasks,
    })
}

/// 커널을 끈다: control로 shutdown_request, 시한 안에 안 끝나면 SIGKILL.
async fn stop(mut live: Live) {
    let request = random::hex(8).map_err(AppError::from).and_then(|id| {
        to_zmq(wire::encode(
            &live.key,
            &live.session,
            &id,
            "shutdown_request",
            &json!({ "restart": false }),
            &now_iso(),
        ))
    });
    if let Ok(m) = request {
        let _ = tokio::time::timeout(Duration::from_millis(500), live.control.send(m)).await;
    }
    let deadline = tokio::time::Instant::now() + SHUTDOWN_GRACE;
    while alive(live.pid) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if alive(live.pid) {
        Group::of(live.pid).kill();
    }
}

impl Kernels {
    pub fn kept() -> Kernels {
        Kernels {
            keep: true,
            ..Kernels::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.all.lock().unwrap().is_empty()
    }

    fn get(&self, id: &str) -> AppResult<Arc<Kernel>> {
        self.all.lock().unwrap().get(id).cloned().ok_or_else(|| {
            AppError::new(NOT_FOUND, format!("커널이 없다: {id}")).with_text("kernel.off", [])
        })
    }

    /// 앱이 끝날 때: 모든 커널 프로세스 묶음을 죽인다(기다리지 않는다).
    pub fn kill_all(&self) {
        for k in self.all.lock().unwrap().drain().map(|(_, k)| k) {
            k.generation.fetch_add(1, Ordering::SeqCst);
            let pid = k.pid.load(Ordering::SeqCst);
            if pid > 0 {
                Group::of(pid).kill();
            }
        }
    }
}

async fn kernel_specs(cwd: String) -> AppResult<Vec<KernelSpec>> {
    let env = crate::env::shell_env().await;
    let home = PathBuf::from(env.get(HOME_VAR).cloned().unwrap_or_default());
    let var = |name: &str| env.get(name).cloned().or_else(|| std::env::var(name).ok());
    let mut specs = spec::installed(&spec::spec_dirs(&home, var));
    let candidates =
        spec::python_candidates(Path::new(&cwd), env.get("PATH").map_or("", String::as_str));
    let checks = candidates.into_iter().map(|py| {
        let env = env.clone();
        async move {
            let out = tokio::time::timeout(
                Duration::from_secs(15),
                tokio::process::Command::new(&py)
                    .args(["-c", "import ipykernel"])
                    .env_clear()
                    .envs(env.iter())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .prepare(Launch::Child)
                    .status(),
            )
            .await;
            matches!(out, Ok(Ok(s)) if s.success()).then_some(py)
        }
    });
    let handles: Vec<_> = checks.map(tokio::spawn).collect();
    let mut envs = Vec::new();
    for h in handles {
        if let Ok(Some(py)) = h.await {
            envs.push(spec::from_python(&py));
        }
    }
    // 환경에서 만든 커널을 앞에 둔다(프로젝트 .venv가 첫째다).
    specs.splice(0..0, envs);
    Ok(specs)
}

async fn kernel_start(
    kernels: &Kernels,
    spec: KernelSpec,
    cwd: String,
    on_event: Sink,
) -> AppResult<String> {
    let id = random::hex(8)?;
    let k = Arc::new(Kernel {
        spec,
        cwd: PathBuf::from(cwd),
        output: Arc::new(Output::new(on_event, kernels.keep)),
        live: AsyncMutex::new(None),
        generation: AtomicU64::new(0),
        pid: AtomicU32::new(0),
    });
    let live = launch(&k).await?;
    *k.live.lock().await = Some(live);
    kernels.all.lock().unwrap().insert(id.clone(), k);
    Ok(id)
}

async fn kernel_execute(kernels: &Kernels, id: String, code: String) -> AppResult<String> {
    let k = kernels.get(&id)?;
    let mut live = k.live.lock().await;
    let live = live
        .as_mut()
        .ok_or_else(|| AppError::new(NOT_FOUND, "커널이 꺼져 있다").with_text("kernel.off", []))?;
    let msg_id = random::hex(8)?;
    let content = json!({
        "code": code, "silent": false, "store_history": true, "user_expressions": {},
        "allow_stdin": false, "stop_on_error": true,
    });
    let frames = wire::encode(
        &live.key,
        &live.session,
        &msg_id,
        "execute_request",
        &content,
        &now_iso(),
    );
    live.shell.send(to_zmq(frames)?).await.map_err(|e| {
        fail(format!("커널에 보내지 못했다: {e}"))
            .with_text("kernel.send-failed", [("detail", e.to_string())])
    })?;
    Ok(msg_id)
}

async fn kernel_interrupt(kernels: &Kernels, id: String) -> AppResult<()> {
    let k = kernels.get(&id)?;
    if let Some(live) = k.live.lock().await.as_ref() {
        live.interrupt.send();
    }
    Ok(())
}

async fn kernel_restart(kernels: &Kernels, id: String) -> AppResult<()> {
    let k = kernels.get(&id)?;
    let mut slot = k.live.lock().await;
    // 지난 프로세스의 끝 알림이 '커널 끝남'으로 가지 않게 세대를 먼저 올린다.
    k.generation.fetch_add(1, Ordering::SeqCst);
    if let Some(old) = slot.take() {
        stop(old).await;
    }
    *slot = Some(launch(&k).await?);
    Ok(())
}

async fn kernel_shutdown(kernels: &Kernels, id: String) -> AppResult<()> {
    let Some(k) = kernels.all.lock().unwrap().remove(&id) else {
        return Ok(());
    };
    k.generation.fetch_add(1, Ordering::SeqCst);
    if let Some(live) = k.live.lock().await.take() {
        stop(live).await;
    }
    Ok(())
}

/// 다시 붙은 쪽이 그 커널의 출력을 `after`번 뒤부터 이어 받는다.
fn kernel_attach(kernels: &Kernels, id: String, after: u64, sink: Sink) -> AppResult<()> {
    kernels.get(&id)?.output.attach(sink, after);
    Ok(())
}

/// 명령 하나를 돌린다(`service::run`이 부른다).
pub async fn run(
    kernels: &Kernels,
    command: &str,
    a: Args,
    sink: impl Fn() -> AppResult<Sink>,
) -> AppResult<Value> {
    match command {
        "kernel_specs" => out(kernel_specs(a.get("cwd")?).await),
        "kernel_execute" => out(kernel_execute(kernels, a.get("id")?, a.get("code")?).await),
        "kernel_interrupt" => out(kernel_interrupt(kernels, a.get("id")?).await),
        "kernel_restart" => out(kernel_restart(kernels, a.get("id")?).await),
        "kernel_shutdown" => out(kernel_shutdown(kernels, a.get("id")?).await),
        "kernel_start" => out(kernel_start(kernels, a.get("spec")?, a.get("cwd")?, sink()?).await),
        "kernel_attach" => out(kernel_attach(
            kernels,
            a.get("id")?,
            a.get("after")?,
            sink()?,
        )),
        _ => Err(unknown(command)),
    }
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    // 메인 문서를 다시 불러오면 앞 문서의 노트북 탭은 정리 없이 사라진다 — 그 탭들이 띄운 커널을 끈다.
    let plugin = tauri::plugin::Builder::<R>::new("ergane-kernel")
        .on_page_load(|webview, payload| {
            if webview.label() == "main"
                && payload.event() == tauri::webview::PageLoadEvent::Started
            {
                webview.state::<Client>().kernels.kill_all();
            }
        })
        .build();
    if let Err(e) = app.plugin(plugin) {
        tracing::warn!("커널 모듈의 페이지 로드 훅을 걸지 못했다: {e}");
    }
    Ok(())
}

pub fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(c) = app.try_state::<Client>() {
        c.kernels.kill_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 네트워크가 끊긴 줄 모르고 보낸 셀 출력이 사라져, 다시 붙은 노트북의 셀이 도는 채로 남는다. 이미 받은 출력이 두 번 붙는다.
    #[test]
    fn a_reattached_screen_gets_exactly_what_it_missed() {
        // 끊겼지만 아직 모르는 연결: 받는 척하고 버린다.
        let out = Output::new(Arc::new(|_| true), true);
        for n in 1..=3 {
            out.send(json!({ "n": n }));
        }
        let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
        let log = seen.clone();
        let sink: Sink = Arc::new(move |e| {
            if let Event::Json(v) = e {
                log.lock().unwrap().push(v["n"].clone());
            }
            true
        });
        out.attach(sink, 1);
        out.send(json!({ "n": 4 }));
        assert_eq!(*seen.lock().unwrap(), [json!(2), json!(3), json!(4)]);
    }

    // 잡는 결함: 연결 파일 · 서명 · 소켓 종류 · 준비 확인 중 하나가 틀려 실제 커널이 실행 요청을 버리거나 출력이 오지 않는다,
    // 또는 다시 시작한 뒤 붙지 못한다. 중단을 눌러도 셀이 끝까지 돈다. 실제 ipykernel이 필요해 기본으로는 돌지 않는다:
    // ERGANE_TEST_KERNEL_PYTHON=<ipykernel이 든 python> cargo test --lib kernel -- --ignored
    #[tokio::test]
    #[ignore = "실제 ipykernel이 필요하다"]
    async fn runs_code_on_a_real_ipykernel_and_restarts() {
        let python = std::env::var("ERGANE_TEST_KERNEL_PYTHON").expect("ERGANE_TEST_KERNEL_PYTHON");
        let events: Arc<Mutex<Vec<Value>>> = Arc::default();
        let seen = events.clone();
        let sink: Sink = Arc::new(move |e| {
            if let Event::Json(v) = e {
                seen.lock().unwrap().push(v);
            }
            true
        });
        let dir = tempfile::tempdir().unwrap();
        let k = Arc::new(Kernel {
            spec: spec::from_python(Path::new(&python)),
            cwd: dir.path().to_path_buf(),
            output: Arc::new(Output::new(sink, false)),
            live: AsyncMutex::new(None),
            generation: AtomicU64::new(0),
            pid: AtomicU32::new(0),
        });
        for round in 0..2 {
            let mut live = launch(&k).await.unwrap();
            let id = "exec-1";
            let frames = wire::encode(
                &live.key,
                &live.session,
                id,
                "execute_request",
                &json!({ "code": "print(6*7)", "silent": false }),
                &now_iso(),
            );
            live.shell.send(to_zmq(frames).unwrap()).await.unwrap();
            let got = async {
                loop {
                    let found = events.lock().unwrap().iter().any(|e| {
                        e["parentId"] == id
                            && e["msgType"] == "stream"
                            && e["content"]["text"] == "42\n"
                    });
                    if found {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            };
            tokio::time::timeout(Duration::from_secs(20), got)
                .await
                .unwrap_or_else(|_| panic!("round {round}: {:?}", events.lock().unwrap()));
            events.lock().unwrap().clear();
            // 중단하면 도는 셀이 멈춘다. Windows의 파이썬은 `sleep` 하나가 끝나야 중단을 알아채므로 짧게 되풀이한다.
            let frames = wire::encode(
                &live.key,
                &live.session,
                "exec-2",
                "execute_request",
                &json!({ "code": "print('on', flush=True)\nimport time\nwhile True: time.sleep(0.1)", "silent": false }),
                &now_iso(),
            );
            live.shell.send(to_zmq(frames).unwrap()).await.unwrap();
            for (kind, field, value) in [
                ("stream", "text", "on\n"),
                ("error", "ename", "KeyboardInterrupt"),
            ] {
                let came = async {
                    while !events.lock().unwrap().iter().any(|e| {
                        e["parentId"] == "exec-2"
                            && e["msgType"] == kind
                            && e["content"][field] == value
                    }) {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                };
                tokio::time::timeout(Duration::from_secs(10), came)
                    .await
                    .unwrap_or_else(|_| panic!("{value}: {:?}", events.lock().unwrap()));
                live.interrupt.send();
            }
            events.lock().unwrap().clear();
            k.generation.fetch_add(1, Ordering::SeqCst);
            stop(live).await;
        }
    }
}
