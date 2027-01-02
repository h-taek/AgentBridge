//! `core_link_*` 명령: core 상주 프로세스에 붙는 연결(계획 3.2·4.1절). 흐름은 `link.rs`, 실행 파일 다루기는 `install.rs`다.
//!
//! 개발 빌드(`debug_assertions`)는 개발 HOME의 개발 core(`<개발 HOME>/ergane/dev`)에 붙고, 앱에 실린 실행 파일
//! (`src-tauri/bin/ergane`)을 `serve --dev`로 띄운다. 그래서 F5 창과 개발 앱이 같은 개발 core에 붙는다.
//! 배포 빌드는 실제 HOME과 리소스 폴더의 `bin/ergane`를 쓴다.
//!
//! 문서 세대: 메인 웹뷰가 문서를 불러오기 시작할 때마다(이 모듈이 더하는 플러그인의 페이지 로드 훅) 세대가 오른다. 화면은 로드된 뒤
//! `core_link_generation`으로 자기 세대를 받아 모든 명령에 싣는다. 지난 세대의 명령은 버린다(subscribe·request·set_workspaces는
//! `data.reason: 'generation'`인 unavailable 오류로 알린다).

pub mod install;
mod link;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ergane_platform::ipc::Endpoint;
use ergane_shared::relay::{BoxPipe, To};
use serde_json::Value;
use tauri::ipc::{Channel, Invoke};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, Runtime, State, WindowEvent};

use crate::env::{ShellEnv, shell_env};
use crate::error::{AppError, AppResult};
use crate::remote::Remotes;
use crate::remote::host::Hosts;
use install::{InstallOutcome, Location, ServeHandle};
use link::{BoxFuture, Link, LinkHost, Timing};

/// 기기마다 하나인 core 연결과 이 기기의 core 저장 루트(설치본 `~/ergane`, 개발 `~/ergane/dev`).
pub struct CoreLink {
    local: Arc<Link>,
    root: PathBuf,
    /// 다른 기기(SSH 호스트 이름)의 core 연결. 화면이 처음 부를 때 만든다.
    remote: Mutex<HashMap<String, Arc<Link>>>,
    loc: Location,
    app_version: String,
}

impl CoreLink {
    /// core 저장 루트(fs 모듈이 그 아래 `settings.json` 하나를 허용 경로로 둔다).
    /// 개발 실행인가(개발 루트의 core에 붙는다).
    pub fn is_dev(&self) -> bool {
        self.loc.dev
    }

    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    fn all(&self) -> Vec<Arc<Link>> {
        let remote = self.remote.lock().expect("links");
        std::iter::once(&self.local)
            .chain(remote.values())
            .cloned()
            .collect()
    }

    /// 그 기기의 연결. `device`가 없거나 비면 이 기기다.
    fn get(&self, device: Option<&str>, remotes: Option<&Remotes>) -> AppResult<Arc<Link>> {
        let Some(name) = device.filter(|d| !d.is_empty()) else {
            return Ok(self.local.clone());
        };
        let mut all = self.remote.lock().expect("links");
        if let Some(l) = all.get(name) {
            return Ok(l.clone());
        }
        let hosts = &remotes
            .ok_or_else(|| {
                AppError::new(crate::error::UNAVAILABLE, "원격 연결이 없다")
                    .with_text("remote.disconnected", [])
            })?
            .hosts;
        let link = Link::new(
            Box::new(RemoteHost {
                hosts: hosts.clone(),
                name: name.to_owned(),
                local: RealHost {
                    loc: self.loc.clone(),
                    app_version: self.app_version.clone(),
                },
            }),
            Timing {
                retry: Duration::from_secs(1),
                ..Timing::default()
            },
            tauri::async_runtime::handle().inner().clone(),
        );
        link.set_focused(self.local.is_focused());
        all.insert(name.to_owned(), link.clone());
        Ok(link)
    }

    /// 호스트를 목록에서 뺐다.
    pub fn forget(&self, name: &str) {
        if let Some(l) = self.remote.lock().expect("links").remove(name) {
            l.dispose();
        }
    }
}

/// 다른 기기의 core. SSH의 통로로 붙기만 한다.
struct RemoteHost {
    hosts: Arc<Hosts>,
    name: String,
    /// 싣고 온 core의 버전을 읽는 데만 쓴다.
    local: RealHost,
}

impl LinkHost for RemoteHost {
    fn connect(&self) -> BoxFuture<std::io::Result<BoxPipe>> {
        let live = self.hosts.live(&self.name);
        Box::pin(async move {
            let live = live.map_err(|_| std::io::ErrorKind::NotConnected)?;
            Ok(Box::new(live.mux().open(To::Core)) as BoxPipe)
        })
    }

    fn version(&self) -> BoxFuture<Result<String, String>> {
        self.local.version()
    }

    fn app_version(&self) -> String {
        self.local.app_version()
    }

    fn install(&self) -> BoxFuture<Result<InstallOutcome, String>> {
        Box::pin(async { Err("원격 core는 설치하지 않는다".into()) })
    }

    fn spawn_serve(&self) -> ServeHandle {
        unreachable!("원격 core는 띄우지 않는다")
    }

    fn remote(&self) -> Option<String> {
        Some(self.hosts.me().client_id.clone())
    }
}

/// 명령이 가리킨 기기의 연결.
fn pick<R: Runtime>(app: &AppHandle<R>, device: Option<&str>) -> AppResult<Arc<Link>> {
    let remotes = app.try_state::<Arc<Remotes>>();
    app.state::<CoreLink>()
        .get(device, remotes.as_ref().map(|r| r.inner().as_ref()))
}

struct RealHost {
    loc: Location,
    app_version: String,
}

impl RealHost {
    /// 실행 파일에 줄 환경: 로그인 셸의 PATH 등에 core 자리의 HOME(`Location.home`)을 얹는다.
    fn env(&self) -> impl Future<Output = ShellEnv> + Send + 'static {
        let (home, dev) = (self.loc.home.clone(), self.loc.dev);
        async move { install::child_env(&*shell_env().await, &home, dev) }
    }
}

impl LinkHost for RealHost {
    fn connect(&self) -> BoxFuture<std::io::Result<BoxPipe>> {
        link::connect(Endpoint::find(
            &self.loc.sock,
            &self.loc.root.join("core.json"),
        ))
    }

    fn version(&self) -> BoxFuture<Result<String, String>> {
        let (exe, env) = (self.loc.bundled_exe.clone(), self.env());
        Box::pin(async move { install::read_version(&exe, &env.await).await })
    }

    fn app_version(&self) -> String {
        self.app_version.clone()
    }

    fn install(&self) -> BoxFuture<Result<InstallOutcome, String>> {
        // 개발 core는 싣고 온 실행 파일로 바로 띄운다. self-install은 설치본 루트의 잠금과 실행 파일을 다루므로 부르지 않는다.
        if self.loc.dev {
            return Box::pin(async { Ok(InstallOutcome::Unchanged) });
        }
        let (exe, env) = (self.loc.bundled_exe.clone(), self.env());
        Box::pin(async move { install::self_install(&exe, &env.await).await })
    }

    fn spawn_serve(&self) -> ServeHandle {
        let exe = if self.loc.dev {
            self.loc.bundled_exe.clone()
        } else {
            self.loc.installed_exe.clone()
        };
        install::spawn_serve(exe, self.loc.dev, self.env())
    }
}

/// 이 앱이 붙는 core의 저장 루트. 연결을 만들기 전에도 안다.
pub fn root_of<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    locate(app).ok().map(|loc| loc.root)
}

const ROOT_POLL: Duration = Duration::from_millis(200);

/// 저장 루트가 생기기를 기다린다. 루트는 core를 설치하는 쪽만 만든다. 앱이 먼저 만들면 core가 이미 옮긴 것으로 보고
/// AgentBridge 데이터를 옮기지 않는다(spec/03 12.3절). 루트 아래에 쓰는 것은 모두 이 뒤에 한다.
pub async fn root_made(root: &Path) {
    while !root.is_dir() {
        tokio::time::sleep(ROOT_POLL).await;
    }
}

fn locate<R: Runtime>(app: &AppHandle<R>) -> AppResult<Location> {
    let no_home = || AppError::new(crate::error::IO, "HOME 폴더를 알 수 없다");
    if cfg!(debug_assertions) {
        let home = install::dev_home().ok_or_else(no_home)?;
        let bundled = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("bin")
            .join(install::EXE);
        return Ok(install::location(home, true, bundled));
    }
    let home = app.path().home_dir().map_err(|_| no_home())?;
    let bundled = app
        .path()
        .resource_dir()
        .map_err(|e| AppError::external(crate::error::IO, e.to_string()))?
        .join("bin")
        .join(install::EXE);
    Ok(install::location(home, false, bundled))
}

const MAIN: &str = "main";

#[tauri::command]
fn core_link_generation<R: Runtime>(app: AppHandle<R>, device: Option<String>) -> AppResult<u64> {
    Ok(pick(&app, device.as_deref())?.generation())
}

/// core 저장 루트. 화면이 그 아래 `settings.json`을 연다(`settings-invalid` 알림의 '파일 열기').
#[tauri::command]
fn core_link_root(link: State<'_, CoreLink>) -> String {
    ergane_platform::path::stored(&link.root)
}

#[tauri::command]
fn core_link_subscribe<R: Runtime>(
    app: AppHandle<R>,
    device: Option<String>,
    generation: u64,
    channel: Channel<Value>,
) -> AppResult<()> {
    pick(&app, device.as_deref())?
        .subscribe(generation, Arc::new(move |msg| channel.send(msg).is_ok()))
}

#[tauri::command]
fn core_link_request<R: Runtime>(
    app: AppHandle<R>,
    device: Option<String>,
    generation: u64,
    req_id: u64,
    method: String,
    params: Value,
) -> AppResult<()> {
    pick(&app, device.as_deref())?.request(generation, req_id, method, params)
}

#[tauri::command]
fn core_link_answer<R: Runtime>(
    app: AppHandle<R>,
    device: Option<String>,
    generation: u64,
    question_id: String,
    accept: bool,
) -> AppResult<()> {
    pick(&app, device.as_deref())?.answer(generation, &question_id, accept);
    Ok(())
}

#[tauri::command]
async fn core_link_set_workspaces<R: Runtime>(
    app: AppHandle<R>,
    device: Option<String>,
    generation: u64,
    paths: Vec<String>,
    known: Vec<String>,
) -> AppResult<Value> {
    let answer = pick(&app, device.as_deref())?.set_workspaces(generation, paths, known);
    answer.await
}

#[tauri::command]
fn core_link_ack<R: Runtime>(
    app: AppHandle<R>,
    device: Option<String>,
    generation: u64,
    session_id: String,
    seq: u64,
    open_gen: u64,
) -> AppResult<()> {
    pick(&app, device.as_deref())?.ack(generation, &session_id, seq, open_gen);
    Ok(())
}

#[tauri::command]
fn core_link_notice_action<R: Runtime>(
    app: AppHandle<R>,
    device: Option<String>,
    generation: u64,
    epoch: u64,
    notice_id: String,
    action_id: String,
) -> AppResult<()> {
    pick(&app, device.as_deref())?.notice_action(generation, epoch, notice_id, action_id);
    Ok(())
}

/// 시한으로 끝났다가 늦게 성공한 붙기(채널 `late`)를 뗀다. 그 연결·붙기 번호가 맞을 때만 떼고, core가 뗀 뒤에 끝난다.
#[tauri::command]
async fn core_link_detach_late<R: Runtime>(
    app: AppHandle<R>,
    device: Option<String>,
    generation: u64,
    epoch: u64,
    session_id: String,
    open_gen: u64,
) -> AppResult<()> {
    let done = pick(&app, device.as_deref())?.detach_late(generation, epoch, session_id, open_gen);
    done.await
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        core_link_generation,
        core_link_root,
        core_link_subscribe,
        core_link_request,
        core_link_answer,
        core_link_set_workspaces,
        core_link_ack,
        core_link_notice_action,
        core_link_detach_late
    ]
}

/// 앱 창(메인 창과 새 창)의 초점을 core에 알리게 한다. 창 사이를 옮기면 초점을 잃은 알림 뒤에 얻은 알림이 온다.
pub fn follow_focus<R: Runtime>(window: &tauri::Window<R>) {
    let app = window.app_handle().clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Focused(focused) = event {
            for link in app.state::<CoreLink>().all() {
                link.set_focused(*focused);
            }
        }
    });
}

/// 연결을 만든다. 붙기는 화면이 채널을 걸 때 시작한다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    let rt = tauri::async_runtime::handle().inner().clone();
    let loc = locate(app)?;
    let root = loc.root.clone();
    let app_version = app.package_info().version.to_string();
    let link = Link::new(
        Box::new(RealHost {
            loc: loc.clone(),
            app_version: app_version.clone(),
        }),
        Timing::default(),
        rt,
    );
    // 메인 웹뷰가 문서를 불러오기 시작하면 문서 세대를 올린다. lib.rs의 페이지 로드 훅은 quit이 쓰므로 플러그인 훅으로 받는다.
    // 등록에 실패해도 앱은 띄운다(세대가 오르지 않아 다시 불러온 문서가 앞 문서와 같은 세대로 남는다).
    let plugin = tauri::plugin::Builder::<R>::new("core-link")
        .on_page_load(|webview, payload| {
            if webview.label() == MAIN && payload.event() == PageLoadEvent::Started {
                for link in webview.state::<CoreLink>().all() {
                    link.page_loading();
                }
            }
        })
        .build();
    if let Err(e) = app.plugin(plugin) {
        tracing::warn!("core 연결의 페이지 로드 훅을 걸지 못했다: {e}");
    }
    // 자식 웹뷰가 붙은 창에서는 get_webview_window가 None이라 창으로 찾는다(계획 4.4절 끝).
    if let Some(window) = app.get_window(MAIN) {
        link.set_focused(window.is_focused().unwrap_or(false));
        follow_focus(&window);
    }
    app.manage(CoreLink {
        local: link,
        root,
        remote: Mutex::default(),
        loc,
        app_version,
    });
    Ok(())
}

/// 앱이 끝날 때 연결을 닫는다. core는 붙은 화면이 모두 떠나면 스스로 내려간다.
pub fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(link) = app.try_state::<CoreLink>() {
        for l in link.all() {
            l.dispose();
        }
    }
}
