//! 세션·화면·보드 시험 도우미: 가짜 PTY(쓴 시각 기록), 가짜 하니스(`claude`·`codex`·`agy` 스크립트)를 가리키는 자리,
//! 임시 HOME core와 화면 연결.
//!
//! PTY는 `contracts::fake::FakePtyHost`를 감싸 쓴 바이트와 시각을 적는다. 가짜 하니스 스크립트는 실제 PTY(List B)에서
//! 돌고, 여기서는 `run_script`로 보통 자식 프로세스로 돌려 인자·훅·transcript 흐름을 본다(훅은 `hook-relay`가 core 소켓에
//! `hook.event`로 보낸다 — 실행 파일의 `hook` 하위 명령과 같은 요청).
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agentbridge_core::adapter::HarnessLocator;
use agentbridge_core::contracts::fake::{FakePtyHandle, FakePtyHost};
use agentbridge_core::contracts::{
    ExitInfo, OutputSubscription, PtyHandle, PtyHost, PtySnapshot, SpawnPlan,
};
use agentbridge_core::harness::Harness;
use agentbridge_core::registry::{BoxFuture, Registry};
use agentbridge_core::{Core, CoreError};
use serde_json::{Value, json};

use crate::common::Client;

pub fn scripts_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_harness")
}

// ─── PTY ───

/// 쓴 바이트와 시각을 적는 PTY 손잡이(나머지는 `FakePtyHandle`).
pub struct RecHandle {
    pub fake: Arc<FakePtyHandle>,
    pub writes: Mutex<Vec<(Instant, Vec<u8>)>>,
}

impl PtyHandle for RecHandle {
    fn pid(&self) -> u32 {
        self.fake.pid()
    }
    fn write(&self, data: &[u8]) -> Result<(), CoreError> {
        self.writes
            .lock()
            .unwrap()
            .push((Instant::now(), data.to_vec()));
        self.fake.write(data)
    }
    fn resize(&self, cols: u16, rows: u16) -> Result<(), CoreError> {
        self.fake.resize(cols, rows)
    }
    fn size(&self) -> (u16, u16) {
        self.fake.size()
    }
    fn snapshot(&self) -> PtySnapshot {
        self.fake.snapshot()
    }
    fn subscribe(&self, from_seq: u64) -> Result<OutputSubscription, CoreError> {
        self.fake.subscribe(from_seq)
    }
    fn close_replay(&self) -> BoxFuture<'static, Result<(), CoreError>> {
        self.fake.close_replay()
    }
    fn terminate(&self) -> BoxFuture<'static, ExitInfo> {
        self.fake.terminate()
    }
    fn wait(&self) -> BoxFuture<'static, ExitInfo> {
        self.fake.wait()
    }
    fn screen_text(&self) -> String {
        self.fake.screen_text()
    }
    fn last_output_at(&self) -> Option<std::time::SystemTime> {
        self.fake.last_output_at()
    }
}

#[derive(Default)]
pub struct RecPtyHost {
    pub fake: FakePtyHost,
    pub handles: Mutex<Vec<Arc<RecHandle>>>,
}

impl PtyHost for RecPtyHost {
    fn spawn(&self, plan: SpawnPlan) -> Result<Arc<dyn PtyHandle>, CoreError> {
        self.fake.spawn(plan)?;
        let fake = self.fake.handles.lock().unwrap().last().unwrap().clone();
        let h = Arc::new(RecHandle {
            fake,
            writes: Mutex::new(vec![]),
        });
        self.handles.lock().unwrap().push(h.clone());
        Ok(h)
    }
    fn screen_text_from_replay(&self, dir: &Path) -> Result<String, CoreError> {
        self.fake.screen_text_from_replay(dir)
    }
}

impl RecPtyHost {
    pub fn plans(&self) -> Vec<SpawnPlan> {
        self.fake.spawns.lock().unwrap().clone()
    }
    pub fn last_plan(&self) -> SpawnPlan {
        self.plans().last().cloned().expect("띄운 것이 없다")
    }
    pub fn last(&self) -> Arc<RecHandle> {
        self.handles
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("띄운 것이 없다")
    }
    pub fn fail(&self, on: bool) {
        *self.fake.fail_spawn.lock().unwrap() = on;
    }
}

// ─── 하니스 자리 ───

/// 가짜 하니스 스크립트와 고정 환경(`PATH`, `HOME`)을 준다.
pub struct FakeLocator {
    pub home: PathBuf,
}

impl HarnessLocator for FakeLocator {
    fn resolve(&self, harness: Harness) -> BoxFuture<'static, Option<PathBuf>> {
        let p = scripts_dir().join(harness.as_str());
        Box::pin(async move { Some(p) })
    }
    fn env(&self) -> BoxFuture<'static, BTreeMap<String, String>> {
        let env = BTreeMap::from([
            (
                "PATH".to_owned(),
                "/usr/bin:/bin:/usr/sbin:/sbin".to_owned(),
            ),
            ("HOME".to_owned(), self.home.to_string_lossy().into_owned()),
        ]);
        Box::pin(async move { env })
    }
}

// ─── core ───

pub struct Rig {
    pub home: tempfile::TempDir,
    pub core: Core,
    pub pty: Arc<RecPtyHost>,
    /// 시험 워크스페이스 폴더(`<HOME>/proj`).
    pub proj: PathBuf,
}

pub struct RigOptions {
    /// 뜨기 전에 쓸 `settings.json`.
    pub settings: Option<Value>,
    pub configure: Box<dyn FnOnce(&mut Registry) + Send>,
}

impl Default for RigOptions {
    fn default() -> Self {
        RigOptions {
            settings: None,
            configure: Box::new(|_| {}),
        }
    }
}

impl Rig {
    pub async fn start() -> Rig {
        Rig::start_with(RigOptions::default()).await
    }

    pub async fn start_with(o: RigOptions) -> Rig {
        let home = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in("/tmp")
            .unwrap();
        Rig::start_in(home, o).await
    }

    /// 이미 있는 HOME(앞 core가 남긴 저장소)으로 띄운다.
    pub async fn start_in(home: tempfile::TempDir, o: RigOptions) -> Rig {
        let root = home.path().join("agentbridge");
        std::fs::create_dir_all(&root).unwrap();
        if let Some(s) = &o.settings {
            std::fs::write(root.join("settings.json"), s.to_string()).unwrap();
        }
        let proj = home.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let pty = Arc::new(RecPtyHost::default());
        let p2 = pty.clone();
        let configure = o.configure;
        let core = Core::start_in_process_with(home.path(), false, move |r| {
            r.provide_pty_host(p2);
            configure(r);
        })
        .await
        .unwrap();
        agentbridge_core::sessions::set_locator(
            &core,
            Arc::new(FakeLocator {
                home: home.path().to_path_buf(),
            }),
        );
        Rig {
            home,
            core,
            pty,
            proj,
        }
    }

    pub fn sock(&self) -> PathBuf {
        self.core.paths().core_sock()
    }

    pub fn proj_str(&self) -> String {
        self.proj.to_string_lossy().into_owned()
    }

    /// 화면 하나. `open`이면 시험 워크스페이스를 연 화면으로 알린다.
    pub async fn host(&self, open: bool) -> (Client, String) {
        self.host_app("vscode", open).await
    }

    pub async fn host_app(&self, app: &str, open: bool) -> (Client, String) {
        let mut c = Client::connect(&self.sock()).await;
        let r = c
            .hello(json!({ "client": "host", "app": app, "version": agentbridge_core::VERSION, "protocol": agentbridge_core::protocol::PROTOCOL }))
            .await
            .unwrap();
        c.host_id = r["hostId"].as_str().map(str::to_owned);
        let folders: Vec<String> = if open { vec![self.proj_str()] } else { vec![] };
        let r = c
            .request("host.workspaces.set", json!({ "workspaces": folders }))
            .await
            .unwrap();
        let ws = r["workspaces"][0]["workspaceId"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| {
                agentbridge_core::workspace_id::workspace_id(
                    &std::fs::canonicalize(&self.proj).unwrap(),
                )
            });
        (c, ws)
    }

    /// 세션을 하나 만든다(`session.create`). 세션 id와 답.
    pub async fn create(&self, c: &mut Client, harness: &str, extra: Value) -> (String, Value) {
        let mut p = json!({ "workspacePath": self.proj_str(), "kind": "cli", "harness": harness, "cols": 100, "rows": 30 });
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            p[k] = v;
        }
        let r = c.request("session.create", p).await.unwrap();
        (r["sessionId"].as_str().unwrap().to_owned(), r)
    }

    pub fn workspace_json(&self, ws: &str) -> Value {
        serde_json::from_slice(&std::fs::read(self.core.paths().workspace_json(ws)).unwrap())
            .unwrap()
    }

    pub fn session_json(&self, ws: &str, sid: &str) -> Value {
        self.workspace_json(ws)["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["sessionId"] == sid)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// 훅 연결로 `hook.event` 하나(세션 환경에서 온 것처럼).
    pub async fn hook(&self, ws: &str, sid: &str, agent: &str, event: &str, stdin: Value) -> Value {
        let mut c = Client::connect(&self.sock()).await;
        c.hello_hook(&self.core.paths().workspace_dir(ws), sid)
            .await
            .unwrap();
        c.request(
            "hook.event",
            json!({ "agent": agent, "event": event, "stdin": stdin.to_string(), "env": {} }),
        )
        .await
        .unwrap()
    }
}

/// 가짜 하니스 스크립트를 실행 계획 그대로(보통 자식 프로세스로) 돌린다. 받은 인자 목록을 돌려준다.
pub async fn run_script(plan: &SpawnPlan, args_file: &Path) -> Vec<String> {
    let status = tokio::process::Command::new(&plan.program)
        .args(&plan.args)
        .env_clear()
        .envs(&plan.env)
        .env("AB_FAKE_ARGS", args_file)
        .env("AB_FAKE_HOOK", scripts_dir().join("hook-relay"))
        .current_dir(&plan.cwd)
        .stdin(std::process::Stdio::null())
        .status()
        .await
        .unwrap();
    assert!(status.success(), "가짜 하니스가 실패했다: {status}");
    std::fs::read_to_string(args_file)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// 조건이 설 때까지(최대 5초).
pub async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..500 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("기다렸지만 오지 않았다: {what}");
}

/// 그 인자 뒤의 값.
pub fn after<'a>(args: &'a [String], opt: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == opt)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}
