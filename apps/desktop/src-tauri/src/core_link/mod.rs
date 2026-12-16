//! `core_link_*` 명령: core 상주 프로세스에 붙는 연결(계획 3.2·4.1절). 흐름은 `link.rs`, 실행 파일 다루기는 `install.rs`다.
//!
//! 개발 빌드(`debug_assertions`)는 개발 HOME의 개발 core(`<개발 HOME>/agentbridge/dev`)에 붙고, 앱에 실린 실행 파일
//! (`src-tauri/bin/agentbridge`)을 `serve --dev`로 띄운다. 그래서 F5 창과 개발 앱이 같은 개발 core에 붙는다.
//! 배포 빌드는 실제 HOME과 리소스 폴더의 `bin/agentbridge`를 쓴다.

mod install;
mod link;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use tauri::ipc::{Channel, Invoke};
use tauri::{AppHandle, Manager, Runtime, State, WindowEvent};

use crate::env::{ShellEnv, shell_env};
use crate::error::{AppError, AppResult};
use install::{InstallOutcome, Location, ServeHandle};
use link::{BoxFuture, Link, LinkHost, Timing};

pub struct CoreLink(Arc<Link>);

struct RealHost {
    loc: Location,
}

impl RealHost {
    /// 실행 파일에 줄 환경: 로그인 셸 환경(Finder로 띄운 앱도 PATH가 맞게). 개발 빌드는 HOME을 개발 HOME으로 둔다.
    fn env(&self) -> impl Future<Output = ShellEnv> + Send + 'static {
        let home = self.loc.dev.then(|| self.loc.home.clone());
        async move {
            let mut env = (*shell_env().await).clone();
            if let Some(home) = home {
                env.insert("HOME".into(), home.to_string_lossy().into_owned());
            }
            env
        }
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

#[tauri::command]
fn core_link_subscribe(link: State<'_, CoreLink>, channel: Channel<Value>) {
    link.0.subscribe(Arc::new(move |msg| {
        let _ = channel.send(msg);
    }));
}

#[tauri::command]
fn core_link_request(link: State<'_, CoreLink>, req_id: u64, method: String, params: Value) {
    link.0.request(req_id, method, params);
}

#[tauri::command]
fn core_link_answer(link: State<'_, CoreLink>, question_id: String, accept: bool) {
    link.0.answer(&question_id, accept);
}

#[tauri::command]
async fn core_link_set_workspaces(
    link: State<'_, CoreLink>,
    paths: Vec<String>,
) -> AppResult<Value> {
    let answer = link.0.set_workspaces(paths);
    answer.await
}

#[tauri::command]
fn core_link_ack(link: State<'_, CoreLink>, session_id: String, seq: u64) {
    link.0.ack(&session_id, seq);
}

#[tauri::command]
fn core_link_notice_action(
    link: State<'_, CoreLink>,
    epoch: u64,
    notice_id: String,
    action_id: String,
) {
    link.0.notice_action(epoch, notice_id, action_id);
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        core_link_subscribe,
        core_link_request,
        core_link_answer,
        core_link_set_workspaces,
        core_link_ack,
        core_link_notice_action
    ]
}

/// 연결을 만든다. 붙기는 화면이 채널을 걸 때 시작한다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    let rt = tauri::async_runtime::handle().inner().clone();
    let link = Link::new(
        Box::new(RealHost { loc: locate(app)? }),
        Timing::default(),
        rt,
    );
    // 자식 웹뷰가 붙은 창에서는 get_webview_window가 None이라 창으로 찾는다(계획 4.4절 끝).
    if let Some(window) = app.get_window("main") {
        link.set_focused(window.is_focused().unwrap_or(false));
        let on_focus = Arc::clone(&link);
        window.on_window_event(move |event| {
            if let WindowEvent::Focused(focused) = event {
                on_focus.set_focused(*focused);
            }
        });
    }
    app.manage(CoreLink(link));
    Ok(())
}

/// 앱이 끝날 때 연결을 닫는다. core는 붙은 화면이 모두 떠나면 스스로 내려간다.
pub fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(link) = app.try_state::<CoreLink>() {
        link.0.dispose();
    }
}
