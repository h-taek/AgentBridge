//! AgentBridge 데스크톱 앱 백엔드.
//!
//! 명령은 `<모듈>_<동사>` 이름이고, 아래 디스패처가 접두사(`<모듈>_`)로 모듈의 handler를 고른다. 모듈마다
//! `handler`(명령), `init`(앱을 만들 때 한 번: 관리 상태·백그라운드 작업), `on_exit`(앱이 끝날 때 한 번)를 내보내므로
//! 모듈을 채우는 배치는 이 파일을 고치지 않는다.

pub mod app_store;
pub mod browser;
pub mod core_link;
pub mod env;
pub mod error;
pub mod fs;
pub mod git;
pub mod github;
pub mod mobile;
pub mod probe;

use tauri::{AppHandle, Manager, RunEvent, Runtime, ipc::Invoke, menu::Menu};

use crate::error::AppResult;

/// 명령 이름 접두사를 쥔 모듈.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Module {
    CoreLink,
    AppStore,
    Env,
    Probe,
    Fs,
    Git,
    Github,
    Browser,
    Mobile,
}

const PREFIXES: [(&str, Module); 9] = [
    ("core_link_", Module::CoreLink),
    ("app_store_", Module::AppStore),
    ("env_", Module::Env),
    ("probe_", Module::Probe),
    ("fs_", Module::Fs),
    ("git_", Module::Git),
    ("github_", Module::Github),
    ("browser_", Module::Browser),
    ("mobile_", Module::Mobile),
];

/// 명령 이름의 접두사로 모듈을 고른다. 어느 모듈의 것도 아니면 `None`이다.
pub fn route(command: &str) -> Option<Module> {
    PREFIXES
        .iter()
        .find(|(prefix, _)| command.starts_with(prefix))
        .map(|(_, module)| *module)
}

/// `Builder::invoke_handler`에 넣는 디스패처. 모르는 명령은 `false`를 돌려 Tauri가 '명령 없음'으로 거절하게 한다.
pub fn dispatcher<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    let core_link = core_link::handler::<R>();
    let app_store = app_store::handler::<R>();
    let env = env::handler::<R>();
    let probe = probe::handler::<R>();
    let fs = fs::handler::<R>();
    let git = git::handler::<R>();
    let github = github::handler::<R>();
    let browser = browser::handler::<R>();
    let mobile = mobile::handler::<R>();
    move |invoke| match route(invoke.message.command()) {
        Some(Module::CoreLink) => core_link(invoke),
        Some(Module::AppStore) => app_store(invoke),
        Some(Module::Env) => env(invoke),
        Some(Module::Probe) => probe(invoke),
        Some(Module::Fs) => fs(invoke),
        Some(Module::Git) => git(invoke),
        Some(Module::Github) => github(invoke),
        Some(Module::Browser) => browser(invoke),
        Some(Module::Mobile) => mobile(invoke),
        None => false,
    }
}

fn init_modules<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app_store::init(app)?;
    env::init(app)?;
    core_link::init(app)?;
    fs::init(app)?;
    git::init(app)?;
    github::init(app)?;
    browser::init(app)?;
    mobile::init(app)?;
    probe::init(app)
}

fn exit_modules<R: Runtime>(app: &AppHandle<R>) {
    probe::on_exit(app);
    mobile::on_exit(app);
    browser::on_exit(app);
    github::on_exit(app);
    git::on_exit(app);
    fs::on_exit(app);
    core_link::on_exit(app);
    env::on_exit(app);
    app_store::on_exit(app);
}

/// 창 전체에 macOS 창 흐림(vibrancy)을 깐다. 창 바탕색(rgba(16,16,16,.94))은 웹 쪽 CSS가 얹는다.
#[cfg(target_os = "macos")]
fn apply_window_vibrancy<R: Runtime>(app: &AppHandle<R>) {
    use window_vibrancy::{NSVisualEffectMaterial, NSVisualEffectState, apply_vibrancy};

    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if let Err(e) = apply_vibrancy(
        &window,
        NSVisualEffectMaterial::HudWindow,
        Some(NSVisualEffectState::Active),
        None,
    ) {
        tracing::warn!("창 흐림을 적용하지 못했다: {e}");
    }
}

pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .try_init();
    tauri::Builder::default()
        .invoke_handler(dispatcher())
        .setup(|app| {
            init_modules(app.handle())?;
            // 편집 메뉴(⌘C·⌘V·⌘X·⌘A·⌘Z)가 있어야 WKWebView가 그 단축키를 처리한다.
            app.set_menu(Menu::default(app.handle())?)?;
            #[cfg(target_os = "macos")]
            apply_window_vibrancy(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("AgentBridge 앱을 만들지 못했다")
        .run(|app, event| {
            if matches!(event, RunEvent::Exit) {
                exit_modules(app);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tauri::test::{INVOKE_KEY, MockRuntime, mock_builder, mock_context, noop_assets};
    use tauri::webview::InvokeRequest;
    use tauri::{
        WebviewWindow, WebviewWindowBuilder,
        ipc::{CallbackFn, InvokeBody},
    };

    // 잡는 결함: 모듈 접두사가 겹쳐 한 모듈의 명령이 다른 모듈로 가거나(`git_` ↔ `github_`), 접두사 없는 명령이 어느 모듈로든 샌다.
    #[test]
    fn route_picks_the_module_by_prefix() {
        assert_eq!(route("core_link_request"), Some(Module::CoreLink));
        assert_eq!(route("app_store_read"), Some(Module::AppStore));
        assert_eq!(route("env_status"), Some(Module::Env));
        assert_eq!(route("probe_result"), Some(Module::Probe));
        assert_eq!(route("fs_read"), Some(Module::Fs));
        assert_eq!(route("git_status"), Some(Module::Git));
        assert_eq!(route("github_pr_list"), Some(Module::Github));
        assert_eq!(route("browser_open"), Some(Module::Browser));
        assert_eq!(route("mobile_screen"), Some(Module::Mobile));
        for unknown in [
            "",
            "core_request",
            "app_storage",
            "gitx_status",
            "gith",
            "fs",
            "plugin:window|close",
        ] {
            assert_eq!(route(unknown), None, "{unknown:?}");
        }
        for (a, _) in PREFIXES {
            for (b, _) in PREFIXES {
                assert!(
                    a == b || !a.starts_with(b),
                    "{b}가 {a}의 앞부분이라 모듈이 가려진다"
                );
            }
        }
    }

    fn invoke(
        webview: &WebviewWindow<MockRuntime>,
        cmd: &str,
        body: Value,
    ) -> Result<Value, Value> {
        tauri::test::get_ipc_response(
            webview,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|response| response.deserialize::<Value>().unwrap())
    }

    // 잡는 결함: 디스패처가 모듈의 명령을 못 찾아 실제 명령이 '없는 명령'으로 거절되거나, 모르는 명령이 조용히 성공한다.
    #[test]
    fn dispatcher_reaches_module_commands_and_rejects_unknown_ones() {
        let dir = tempfile::tempdir().unwrap();
        let app = mock_builder()
            .manage(app_store::Store::new(dir.path().to_path_buf()))
            .invoke_handler(dispatcher())
            .build(mock_context(noop_assets()))
            .unwrap();
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();

        assert_eq!(
            invoke(
                &webview,
                "app_store_read",
                json!({ "name": "app-settings" })
            ),
            Ok(Value::Null)
        );
        let value = json!({ "version": 1, "language": "en" });
        assert_eq!(
            invoke(
                &webview,
                "app_store_write",
                json!({ "name": "app-settings", "value": value })
            ),
            Ok(Value::Null)
        );
        assert_eq!(
            invoke(
                &webview,
                "app_store_read",
                json!({ "name": "app-settings" })
            ),
            Ok(value)
        );

        // 모듈은 고르지만 아직 명령이 없는 경우와, 어느 모듈도 아닌 경우.
        assert!(invoke(&webview, "browser_open", json!({})).is_err());
        assert!(invoke(&webview, "nobody_knows", json!({})).is_err());
    }
}
