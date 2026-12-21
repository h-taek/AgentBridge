//! `core_link_*` 명령: core 상주 프로세스에 붙는 연결(계획 3.2·4.1절). 흐름은 `link.rs`, 실행 파일 다루기는 `install.rs`다.
//!
//! 개발 빌드(`debug_assertions`)는 개발 HOME의 개발 core(`<개발 HOME>/agentbridge/dev`)에 붙고, 앱에 실린 실행 파일
//! (`src-tauri/bin/agentbridge`)을 `serve --dev`로 띄운다. 그래서 F5 창과 개발 앱이 같은 개발 core에 붙는다.
//! 배포 빌드는 실제 HOME과 리소스 폴더의 `bin/agentbridge`를 쓴다.
//!
//! 문서 세대: 메인 웹뷰가 문서를 불러오기 시작할 때마다(이 모듈이 더하는 플러그인의 페이지 로드 훅) 세대가 오른다. 화면은 로드된 뒤
//! `core_link_generation`으로 자기 세대를 받아 모든 명령에 싣는다. 지난 세대의 명령은 버린다(subscribe·request·set_workspaces는
//! `data.reason: 'generation'`인 unavailable 오류로 알린다).

mod install;
mod link;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use tauri::ipc::{Channel, Invoke};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, Runtime, State, WindowEvent};

use crate::env::{ShellEnv, shell_env};
use crate::error::{AppError, AppResult};
use install::{InstallOutcome, Location, ServeHandle};
use link::{BoxFuture, Link, LinkHost, Timing};

/// 연결과 core 저장 루트(설치본 `~/agentbridge`, 개발 `~/agentbridge/dev`).
pub struct CoreLink(Arc<Link>, PathBuf);

impl CoreLink {
    /// core 저장 루트(fs 모듈이 그 아래 `settings.json` 하나를 허용 경로로 둔다).
    pub fn root(&self) -> &std::path::Path {
        &self.1
    }
}

struct RealHost {
    loc: Location,
    app_version: String,
}

impl RealHost {
    /// 실행 파일에 줄 환경: 로그인 셸의 PATH 등에 core 자리의 HOME(`Location.home`)을 얹는다.
    fn env(&self) -> impl Future<Output = ShellEnv> + Send + 'static {
        let home = self.loc.home.clone();
        async move { install::child_env(&*shell_env().await, &home) }
    }
}

impl LinkHost for RealHost {
    fn sock_path(&self) -> PathBuf {
        self.loc.sock.clone()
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

fn locate<R: Runtime>(app: &AppHandle<R>) -> AppResult<Location> {
    let no_home = || AppError::new(crate::error::IO, "HOME 폴더를 알 수 없다");
    if cfg!(debug_assertions) {
        let home = install::dev_home_from(
            std::env::var_os("AGENTBRIDGE_DEV_HOME"),
            std::env::var_os("HOME"),
        )
        .ok_or_else(no_home)?;
        let bundled = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("bin/agentbridge");
        return Ok(install::location(home, true, bundled));
    }
    let home = app.path().home_dir().map_err(|_| no_home())?;
    let bundled = app
        .path()
        .resource_dir()
        .map_err(|e| AppError::new(crate::error::IO, e.to_string()))?
        .join("bin/agentbridge");
    Ok(install::location(home, false, bundled))
}

const MAIN: &str = "main";

#[tauri::command]
fn core_link_generation(link: State<'_, CoreLink>) -> u64 {
    link.0.generation()
}

/// core 저장 루트. 화면이 그 아래 `settings.json`을 연다(`settings-invalid` 알림의 '파일 열기').
#[tauri::command]
fn core_link_root(link: State<'_, CoreLink>) -> PathBuf {
    link.1.clone()
}

#[tauri::command]
fn core_link_subscribe(
    link: State<'_, CoreLink>,
    generation: u64,
    channel: Channel<Value>,
) -> AppResult<()> {
    link.0
        .subscribe(generation, Arc::new(move |msg| channel.send(msg).is_ok()))
}

#[tauri::command]
fn core_link_request(
    link: State<'_, CoreLink>,
    generation: u64,
    req_id: u64,
    method: String,
    params: Value,
) -> AppResult<()> {
    link.0.request(generation, req_id, method, params)
}

#[tauri::command]
fn core_link_answer(link: State<'_, CoreLink>, generation: u64, question_id: String, accept: bool) {
    link.0.answer(generation, &question_id, accept);
}

#[tauri::command]
async fn core_link_set_workspaces(
    link: State<'_, CoreLink>,
    generation: u64,
    paths: Vec<String>,
) -> AppResult<Value> {
    let answer = link.0.set_workspaces(generation, paths);
    answer.await
}

#[tauri::command]
fn core_link_ack(
    link: State<'_, CoreLink>,
    generation: u64,
    session_id: String,
    seq: u64,
    open_gen: u64,
) {
    link.0.ack(generation, &session_id, seq, open_gen);
}

#[tauri::command]
fn core_link_notice_action(
    link: State<'_, CoreLink>,
    generation: u64,
    epoch: u64,
    notice_id: String,
    action_id: String,
) {
    link.0
        .notice_action(generation, epoch, notice_id, action_id);
}

/// 시한으로 끝났다가 늦게 성공한 붙기(채널 `late`)를 뗀다. 그 연결·붙기 번호가 맞을 때만 떼고, core가 뗀 뒤에 끝난다.
#[tauri::command]
async fn core_link_detach_late(
    link: State<'_, CoreLink>,
    generation: u64,
    epoch: u64,
    session_id: String,
    open_gen: u64,
) -> AppResult<()> {
    let done = link.0.detach_late(generation, epoch, session_id, open_gen);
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

/// 연결을 만든다. 붙기는 화면이 채널을 걸 때 시작한다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    let rt = tauri::async_runtime::handle().inner().clone();
    let loc = locate(app)?;
    let root = loc.root.clone();
    let app_version = app.package_info().version.to_string();
    let link = Link::new(
        Box::new(RealHost { loc, app_version }),
        Timing::default(),
        rt,
    );
    // 메인 웹뷰가 문서를 불러오기 시작하면 문서 세대를 올린다. lib.rs의 페이지 로드 훅은 quit이 쓰므로 플러그인 훅으로 받는다.
    // 등록에 실패해도 앱은 띄운다(세대가 오르지 않아 다시 불러온 문서가 앞 문서와 같은 세대로 남는다).
    let on_load = Arc::clone(&link);
    let plugin = tauri::plugin::Builder::<R>::new("core-link")
        .on_page_load(move |webview, payload| {
            if webview.label() == MAIN && payload.event() == PageLoadEvent::Started {
                on_load.page_loading();
            }
        })
        .build();
    if let Err(e) = app.plugin(plugin) {
        tracing::warn!("core 연결의 페이지 로드 훅을 걸지 못했다: {e}");
    }
    // 자식 웹뷰가 붙은 창에서는 get_webview_window가 None이라 창으로 찾는다(계획 4.4절 끝).
    if let Some(window) = app.get_window(MAIN) {
        link.set_focused(window.is_focused().unwrap_or(false));
        let on_focus = Arc::clone(&link);
        window.on_window_event(move |event| {
            if let WindowEvent::Focused(focused) = event {
                on_focus.set_focused(*focused);
            }
        });
    }
    app.manage(CoreLink(link, root));
    Ok(())
}

/// 앱이 끝날 때 연결을 닫는다. core는 붙은 화면이 모두 떠나면 스스로 내려간다.
pub fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(link) = app.try_state::<CoreLink>() {
        link.0.dispose();
    }
}
