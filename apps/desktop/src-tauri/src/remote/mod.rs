//! SSH 원격 연결(spec/02 6.12절, spec/03 14.1절).
//!
//! - `server`: 다른 기기의 앱이 이 기기의 명령을 부르는 문(`desktop.sock`).
//! - `wire`: 그 규약과 부르는 쪽.
//! - `identity`: 이 앱의 `clientId`.
//! - `config` · `ssh` · `askpass` · `host`: 붙이는 쪽의 호스트 목록, `ssh` 연결, 물음, 연결 상태.

pub mod askpass;
pub mod config;
pub mod copy;
pub mod host;
pub mod identity;
pub mod server;
pub mod ssh;
pub mod wire;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::ipc::{Channel, Invoke};
use tauri::{AppHandle, Manager, Runtime, State};

use crate::app_store::{ReadOutcome, Store};
use crate::error::{AppError, AppResult};
use host::Hosts;

pub fn random_hex(n: usize) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; n];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut buf);
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// 붙인 호스트 하나(앱 저장소 `remote-hosts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    name: String,
    /// '연결 끊기'로 놓았다. 다시 연결할 때까지 저절로 붙지 않는다.
    #[serde(default)]
    paused: bool,
}

const STORE_NAME: &str = "remote-hosts";

/// 붙인 호스트의 목록과 연결.
pub struct Remotes {
    pub hosts: Arc<Hosts>,
    config: PathBuf,
    store: Store,
    saved: Mutex<Vec<Saved>>,
    channel: Mutex<Option<Channel<Value>>>,
}

impl Remotes {
    /// 화면의 명령을 그 호스트의 앱에서 돌린다. 끊겨 있으면 바로 `unavailable`이다.
    pub async fn run(
        &self,
        host: &str,
        command: &str,
        params: Value,
        sink: Option<crate::service::Sink>,
    ) -> AppResult<Value> {
        let live = self.hosts.live(host)?;
        if command == "mobile_stream_start" {
            let sink = sink.ok_or_else(|| AppError::invalid("채널이 없다"))?;
            let sock = self.hosts.socket(host, "desktop")?;
            return wire::mobile_stream(&sock, self.hosts.me(), params, sink).await;
        }
        live.caller.call(command, params, sink).await
    }

    /// 이 기기의 파일을 원격으로 올린다. `dir`이 없으면 임시 폴더다.
    async fn copy(
        &self,
        host: &str,
        sources: Vec<PathBuf>,
        dir: Option<PathBuf>,
        replace: bool,
    ) -> AppResult<Vec<Value>> {
        let live = self.hosts.live(host)?;
        let sock = self.hosts.socket(host, "desktop")?;
        let dest = copy::Dest {
            caller: &live.caller,
            sock: &sock,
            me: self.hosts.me(),
        };
        if let Some(dir) = dir {
            copy::into_dir(&dest, sources, &dir, replace).await?;
            return Ok(vec![]);
        }
        let mut out = vec![];
        for s in sources {
            out.push(copy::to_temp(&dest, &s).await?);
        }
        Ok(out)
    }

    /// 원격 파일 하나를 읽는다.
    pub async fn read(&self, host: &str, path: &str) -> AppResult<Vec<u8>> {
        use tokio::io::AsyncReadExt;
        self.hosts.live(host)?;
        let sock = self.hosts.socket(host, "desktop")?;
        let (head, s) =
            wire::open_bytes(&sock, self.hosts.me(), "file.read", json!({ "path": path })).await?;
        let size = head["size"].as_u64().unwrap_or_default();
        let mut out = vec![];
        s.take(size).read_to_end(&mut out).await?;
        if out.len() as u64 != size {
            return Err(wire::gone());
        }
        Ok(out)
    }

    /// 화면이 새 문서를 불러왔다. 붙어 있는 앱들이 앞 문서의 감시 · 구독 · 커널을 버리게 한다.
    fn page_loaded(&self) {
        for live in self.hosts.all_live() {
            tauri::async_runtime::spawn(async move {
                let _ = live.caller.call("page.loaded", json!({}), None).await;
            });
        }
    }

    fn tell(&self) {
        let v = json!({ "type": "hosts", "hosts": *self.saved.lock().expect("saved") });
        if let Some(c) = &*self.channel.lock().expect("channel") {
            let _ = c.send(v);
        }
    }

    /// 목록을 고치고 적고 알린다.
    fn change(&self, f: impl FnOnce(&mut Vec<Saved>)) {
        let list = {
            let mut g = self.saved.lock().expect("saved");
            let before = g.clone();
            f(&mut g);
            if *g == before {
                return;
            }
            g.clone()
        };
        let body = json!({ "version": crate::app_store::FORMAT_VERSION, "hosts": list });
        if let Err(e) = self.store.write(STORE_NAME, &body) {
            tracing::warn!("붙인 호스트를 적지 못했다: {e}");
        }
        self.tell();
    }

    fn set_paused(&self, name: &str, paused: bool) {
        self.change(|l| match l.iter_mut().find(|s| s.name == name) {
            Some(s) => s.paused = paused,
            None if !paused => l.push(Saved {
                name: name.to_owned(),
                paused,
            }),
            None => {}
        });
    }
}

/// `~/.ssh/config`의 호스트 이름.
#[tauri::command]
async fn remote_config_hosts(remotes: State<'_, Arc<Remotes>>) -> AppResult<Vec<String>> {
    Ok(config::hosts(&remotes.config))
}

#[tauri::command]
async fn remote_config_add(
    remotes: State<'_, Arc<Remotes>>,
    name: String,
    address: String,
    port: Option<u16>,
    key: Option<String>,
) -> AppResult<()> {
    config::add(&remotes.config, &name, &address, port, key.as_deref())
}

#[tauri::command]
async fn remote_connect(remotes: State<'_, Arc<Remotes>>, host: String) -> AppResult<()> {
    if host.is_empty() || host.starts_with('-') {
        return Err(AppError::invalid("호스트 이름이 올바르지 않다"));
    }
    remotes.hosts.connect(&host, true)
}

#[tauri::command]
async fn remote_disconnect(remotes: State<'_, Arc<Remotes>>, host: String) -> AppResult<()> {
    remotes.set_paused(&host, true);
    remotes.hosts.release(&host);
    Ok(())
}

#[tauri::command]
async fn remote_forget(
    remotes: State<'_, Arc<Remotes>>,
    link: State<'_, crate::core_link::CoreLink>,
    host: String,
) -> AppResult<()> {
    link.forget(&host);
    remotes.hosts.forget(&host);
    remotes.change(|l| l.retain(|s| s.name != host));
    Ok(())
}

/// `answer`가 없으면 취소다.
#[tauri::command]
async fn remote_answer(
    remotes: State<'_, Arc<Remotes>>,
    id: u64,
    answer: Option<String>,
) -> AppResult<()> {
    remotes.hosts.answer(id, answer);
    Ok(())
}

/// 이 기기의 파일을 그 호스트로 올린다. `dir`이 없으면 그 기기의 임시 폴더에 두고 놓인 경로들을 돌려준다.
#[tauri::command]
async fn remote_copy(
    remotes: State<'_, Arc<Remotes>>,
    host: String,
    sources: Vec<PathBuf>,
    dir: Option<PathBuf>,
    replace: Option<bool>,
) -> AppResult<Vec<Value>> {
    let remotes = remotes.inner().clone();
    remotes
        .copy(&host, sources, dir, replace.unwrap_or(false))
        .await
}

/// 그 호스트의 `localhost:port`를 이 기기의 포트로 잇고 그 포트를 돌려준다.
#[tauri::command]
async fn remote_port(
    remotes: State<'_, Arc<Remotes>>,
    host: String,
    port: u16,
    prefer: Option<u16>,
) -> AppResult<u16> {
    remotes.hosts.live(&host)?.port(port, prefer).await
}

/// 그 호스트에 이은 포트를 모두 거둔다(`localhost`를 보던 마지막 탭이 닫혔다).
#[tauri::command]
async fn remote_ports_close(remotes: State<'_, Arc<Remotes>>, host: String) -> AppResult<()> {
    if let Ok(live) = remotes.hosts.live(&host) {
        live.close_ports().await;
    }
    Ok(())
}

/// 붙인 호스트 목록 · 연결 상태 · `ssh`의 물음을 받는다. 지금 것부터 온다.
#[tauri::command]
async fn remote_subscribe(
    remotes: State<'_, Arc<Remotes>>,
    channel: Channel<Value>,
) -> AppResult<()> {
    *remotes.channel.lock().expect("channel") = Some(channel.clone());
    remotes.tell();
    remotes
        .hosts
        .listen(Arc::new(move |v| channel.send(v).is_ok()));
    Ok(())
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        remote_config_hosts,
        remote_config_add,
        remote_connect,
        remote_disconnect,
        remote_forget,
        remote_answer,
        remote_copy,
        remote_port,
        remote_ports_close,
        remote_subscribe
    ]
}

/// 개발 빌드에서만 읽는 환경 변수(한 맥에서 두 앱을 붙여 볼 때).
fn dev_env(name: &str) -> Option<String> {
    cfg!(debug_assertions)
        .then(|| std::env::var(name).ok())
        .flatten()
        .filter(|v| !v.is_empty())
}

/// 앱을 만들 때 한 번 부른다. `service::init` 뒤에 부른다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    let data_dir = app
        .path()
        .data_dir()
        .map_err(|e| AppError::external(crate::error::IO, e.to_string()))?;
    let data_root = crate::app_store::default_root(&data_dir);
    let me = wire::Hello {
        version: app.package_info().version.to_string(),
        client_id: identity::load(&data_root),
    };
    let (Some(link), Some(client)) = (
        app.try_state::<crate::core_link::CoreLink>(),
        app.try_state::<crate::service::Client>(),
    ) else {
        return Ok(());
    };
    let root = link.root().to_path_buf();
    let home = std::env::var_os("HOME").map_or_else(|| root.clone(), PathBuf::from);
    open_door(app, &me, &root, &home, client.mobile.shared());
    connect_saved(app, me, data_root, &home)
}

/// 다른 기기의 앱이 들어오는 문을 연다. 첫 실행이면 저장 루트가 생긴 뒤에 연다.
fn open_door<R: Runtime>(
    app: &AppHandle<R>,
    me: &wire::Hello,
    root: &Path,
    home: &Path,
    mobile: Arc<crate::mobile::Mobile>,
) {
    let hub = server::Hub::new(me.clone(), Some(root.join("settings.json")), mobile);
    app.manage(hub.clone());
    let (root, home) = (root.to_path_buf(), home.to_path_buf());
    tauri::async_runtime::spawn(async move {
        crate::core_link::root_made(&root).await;
        if let Err(e) = hub.open(&root, &home).await {
            tracing::warn!("desktop.sock을 열지 못했다: {e}");
        }
    });
}

/// 붙인 호스트들에 저절로 붙기 시작한다. 기다리지 않는다.
fn connect_saved<R: Runtime>(
    app: &AppHandle<R>,
    me: wire::Hello,
    data_root: PathBuf,
    home: &Path,
) -> AppResult<()> {
    let store = Store::new(data_root);
    let saved: Vec<Saved> = match store.read(STORE_NAME)? {
        ReadOutcome::Value(v) => serde_json::from_value(v["hosts"].clone()).unwrap_or_default(),
        _ => vec![],
    };
    let dev_config = dev_env("ERGANE_REMOTE_DEV_SSH_CONFIG").map(PathBuf::from);
    let handle = app.clone();
    let hosts = Hosts::new(host::Settings {
        me,
        program: ssh::Program {
            exe: "/usr/bin/ssh".into(),
            config: dev_config.clone(),
            env: None,
            askpass: std::env::current_exe()?,
        },
        root: dev_env("ERGANE_REMOTE_DEV_ROOT").unwrap_or_else(|| "ergane".into()),
        bundle: "com.h-taek.ergane".into(),
        second: Duration::from_secs(1),
        on_ready: Box::new(move |name| {
            if let Some(r) = handle.try_state::<Arc<Remotes>>() {
                r.set_paused(name, false);
            }
        }),
    });
    let remotes = Arc::new(Remotes {
        hosts: hosts.clone(),
        config: dev_config.unwrap_or_else(|| ssh::user_config(home)),
        store,
        saved: Mutex::new(saved.clone()),
        channel: Mutex::default(),
    });
    app.manage(remotes);
    let plugin = tauri::plugin::Builder::<R>::new("ergane-remote")
        .on_page_load(|webview, payload| {
            if webview.label() == "main"
                && payload.event() == tauri::webview::PageLoadEvent::Started
                && let Some(r) = webview.try_state::<Arc<Remotes>>()
            {
                r.page_loaded();
            }
        })
        .build();
    if let Err(e) = app.plugin(plugin) {
        tracing::warn!("원격 모듈의 페이지 로드 훅을 걸지 못했다: {e}");
    }
    tauri::async_runtime::spawn(async move {
        for s in saved {
            let r = if s.paused {
                hosts.add_paused(&s.name)
            } else {
                hosts.connect(&s.name, false)
            };
            if let Err(e) = r {
                tracing::warn!("{}에 붙기 시작하지 못했다: {e}", s.name);
            }
        }
    });
    Ok(())
}

/// 앱이 끝날 때 한 번 부른다.
pub fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(r) = app.try_state::<Arc<Remotes>>() {
        r.hosts.close();
    }
    if let Some(hub) = app.try_state::<Arc<server::Hub>>() {
        hub.close();
    }
}
