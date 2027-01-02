//! Ergane 데스크톱 앱 백엔드.
//!
//! 명령은 `<모듈>_<동사>` 이름이고, 아래 디스패처가 접두사(`<모듈>_`)로 모듈의 handler를 고른다. 모듈마다
//! `handler`(명령), `init`(앱을 만들 때 한 번: 관리 상태·백그라운드 작업), `on_exit`(앱이 끝날 때 한 번)를 내보내므로
//! 모듈을 채우는 배치는 이 파일을 고치지 않는다.

pub mod app_store;
pub mod browser;
pub mod compare;
pub mod core_link;
pub mod diag;
pub mod display;
pub mod drop;
pub mod env;
pub mod error;
pub mod fs;
pub mod git;
pub mod github;
pub mod glass;
pub mod kernel;
pub mod keys;
pub mod media;
pub mod mobile;
mod platform;
pub mod probe;
pub mod procs;
pub mod quit;
pub mod recover;
pub mod remote;
pub mod service;
pub mod updater;
mod watcher;
pub mod windows;

use tauri::{AppHandle, Manager, RunEvent, Runtime, Url, WebviewWindowBuilder, ipc::Invoke};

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
    Quit,
    Keys,
    Kernel,
    Updater,
    Remote,
    Diag,
    Glass,
    Windows,
}

const PREFIXES: [(&str, Module); 17] = [
    ("core_link_", Module::CoreLink),
    ("app_store_", Module::AppStore),
    ("env_", Module::Env),
    ("probe_", Module::Probe),
    ("fs_", Module::Fs),
    ("git_", Module::Git),
    ("github_", Module::Github),
    ("browser_", Module::Browser),
    ("mobile_", Module::Mobile),
    ("quit_", Module::Quit),
    ("keys_", Module::Keys),
    ("kernel_", Module::Kernel),
    ("updater_", Module::Updater),
    ("remote_", Module::Remote),
    ("diag_", Module::Diag),
    ("glass_", Module::Glass),
    ("window_", Module::Windows),
];

/// 명령 이름의 접두사로 모듈을 고른다. 어느 모듈의 것도 아니면 `None`이다.
pub fn route(command: &str) -> Option<Module> {
    PREFIXES
        .iter()
        .find(|(prefix, _)| command.starts_with(prefix))
        .map(|(_, module)| *module)
}

const MAIN: &str = "main";

/// 앱 명령을 부를 수 있는 웹뷰. 메인 웹뷰(라벨 `main`)만 앱 명령 전부를 쓴다. 그 밖의 웹뷰(브라우저 탭 등)는
/// `browser::allows`가 허락한 명령만 쓴다(계획 4.5절).
pub fn caller_allowed(label: &str, command: &str) -> bool {
    label == MAIN || browser::allows(label, command)
}

/// `Builder::invoke_handler`에 넣는 디스패처. 부른 웹뷰가 허락되지 않았거나 모르는 명령이면 `false`를 돌려
/// Tauri가 '명령 없음'으로 거절하게 한다.
pub fn dispatcher<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    let core_link = core_link::handler::<R>();
    let app_store = app_store::handler::<R>();
    let env = env::handler::<R>();
    let service = service::handler::<R>();
    let probe = probe::handler::<R>();
    let browser = browser::handler::<R>();
    let quit = quit::handler::<R>();
    let keys = keys::handler::<R>();
    let updater = updater::handler::<R>();
    let remote = remote::handler::<R>();
    let diag = diag::handler::<R>();
    let glass = glass::handler::<R>();
    let windows = windows::handler::<R>();
    move |invoke| {
        let command = invoke.message.command().to_string();
        let label = invoke.message.webview().label().to_string();
        if !caller_allowed(&label, &command) {
            return false;
        }
        match route(&command) {
            Some(Module::CoreLink) => core_link(invoke),
            Some(Module::AppStore) => app_store(invoke),
            Some(Module::Env) => env(invoke),
            Some(Module::Fs | Module::Git | Module::Github | Module::Kernel | Module::Mobile) => {
                service(invoke)
            }
            Some(Module::Probe) => probe(invoke),
            Some(Module::Browser) => browser(invoke),
            Some(Module::Quit) => quit(invoke),
            Some(Module::Keys) => keys(invoke),
            Some(Module::Updater) => updater(invoke),
            Some(Module::Remote) => remote(invoke),
            Some(Module::Diag) => diag(invoke),
            Some(Module::Glass) => glass(invoke),
            Some(Module::Windows) => windows(invoke),
            None => false,
        }
    }
}

fn init_modules<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app_store::init(app)?;
    media::init(app)?;
    env::init(app)?;
    core_link::init(app)?;
    diag::init(app)?;
    service::init(app)?;
    fs::init(app)?;
    git::init(app)?;
    github::init(app)?;
    keys::init(app)?;
    browser::init(app)?;
    windows::init(app)?;
    quit::init(app)?;
    recover::init(app)?;
    kernel::init(app)?;
    updater::init(app)?;
    remote::init(app)?;
    probe::init(app)
}

/// 앱을 세운다. 순서가 중요하다: 메인 웹뷰가 필요 없는 모듈을 먼저 세우고, 메인 창을 만든 뒤에, 메인 웹뷰에 붙는 모듈(끌어 놓기)을 세운다.
/// 설정이 창을 만들던 때(`create: true`)와 달리 창을 `setup`에서 만들므로, 창을 찾는 `init`은 창 뒤에 와야 한다.
fn setup_app<R: Runtime>(
    app: &AppHandle<R>,
    create_main_window: impl FnOnce(&AppHandle<R>) -> tauri::Result<()>,
) -> Result<(), Box<dyn std::error::Error>> {
    init_modules(app)?;
    create_main_window(app)?;
    drop::init(app)?;
    Ok(())
}

fn exit_modules<R: Runtime>(app: &AppHandle<R>) {
    updater::on_exit(app);
    remote::on_exit(app);
    probe::on_exit(app);
    quit::on_exit(app);
    drop::on_exit(app);
    keys::on_exit(app);
    mobile::on_exit(app);
    kernel::on_exit(app);
    browser::on_exit(app);
    // 도는 git·gh 명령을 끝낸다(읽기는 바로, 쓰기는 짧게 기다린 뒤).
    procs::on_exit();
    github::on_exit(app);
    git::on_exit(app);
    fs::on_exit(app);
    core_link::on_exit(app);
    env::on_exit(app);
    app_store::on_exit(app);
}

/// 메인 웹뷰가 이동해도 되는 주소인가. 앱 문서(배포: `tauri://localhost`·`http://tauri.localhost`, 개발: 개발 서버의 출처)만 된다.
/// 그 밖의 주소로 가면 앱 화면이 통째로 웹 페이지로 바뀌어 작업 화면과 앱에만 붙은 PTY 연결이 사라진다. 페이지 안의 링크는
/// 화면이 시스템 브라우저로 연다(`browser_open_external`).
///
/// 이 훅은 메인 웹뷰의 모든 프레임이 받는다(wry는 최상위 프레임만 가리지 않는다). 워크스페이스 HTML 뷰어는 메인 DOM의 iframe이라 그
/// 서버(`http://127.0.0.1:<포트>`)와 빈 문서(`about:`)를 막으면 뷰어가 아예 뜨지 않는다. 앱 문서의 CSP `frame-src http://127.0.0.1:*`가 이미
/// 허용하는 같은 범위를 여기서도 통과시킨다. 편집기 탭의 PDF 보기도 iframe이 미디어 프로토콜(`abmedia://localhost`)로 파일을
/// 여므로 같이 통과시킨다(CSP `frame-src`와 같은 범위). Windows는 그 주소가 `http://abmedia.localhost`다.
pub fn is_app_url(url: &Url, dev_url: Option<&Url>) -> bool {
    let bundled = match url.scheme() {
        "tauri" => url.host_str() == Some("localhost"),
        "http" | "https" => url.host_str() == Some("tauri.localhost"),
        _ => false,
    };
    let frame_content = match url.scheme() {
        "about" => true,
        media::SCHEME => url.host_str() == Some("localhost"),
        "http" => matches!(url.host_str(), Some("127.0.0.1" | "abmedia.localhost")),
        _ => false,
    };
    bundled
        || frame_content
        || dev_url.is_some_and(|dev| {
            url.scheme() == dev.scheme()
                && url.host_str() == dev.host_str()
                && url.port_or_known_default() == dev.port_or_known_default()
        })
}

/// 메인 창을 만든다. 설정(`tauri.conf.json`)의 창 정의는 그대로 쓰되(`create: false`로 자동 생성을 끄고), 앱 출처 밖으로 가는 이동을
/// 막는 훅을 단다 — Tauri에는 설정이 만드는 창에 훅을 거는 길이 없다.
fn create_main_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let Some(config) = app.config().app.windows.iter().find(|w| w.label == MAIN) else {
        return Ok(());
    };
    let dev_url = if tauri::is_dev() {
        app.config().build.dev_url.clone()
    } else {
        None
    };
    let opener = app.clone();
    WebviewWindowBuilder::from_config(app, config)?
        .additional_browser_args(platform::window::ENGINE_ARGS)
        .scroll_bar_style(platform::window::SCROLL_BARS)
        .initialization_script(media::key_script(app))
        .on_navigation(move |url| is_app_url(url, dev_url.as_ref()))
        .on_new_window(move |url, features| windows::on_new_window(&opener, &url, features))
        .build()?
        .with_webview(|webview| platform::window::prepare_host(platform::view(&webview)))
}

pub fn run() {
    diag::start();
    platform::display::use_overlay_scrollbars();
    let builder = tauri::Builder::default()
        .plugin(browser::dialog::plugin())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_asynchronous_uri_scheme_protocol(media::SCHEME, media::handle)
        .invoke_handler(dispatcher())
        .on_window_event(|window, event| {
            quit::on_window_event(window, event);
            windows::on_window_event(window, event);
        })
        .on_page_load(|webview, payload| {
            platform::wheel::on_page_load(webview, payload);
            quit::on_page_load(webview, payload);
            browser::on_page_load(webview, payload);
            mobile::on_page_load(webview, payload);
            windows::on_page_load(webview, payload);
        })
        .on_menu_event(quit::on_menu_event)
        .setup(|app| {
            if let Some(root) = core_link::root_of(app.handle())
                && !platform::instance::claim(&app.config().identifier, &root)
            {
                std::process::exit(0);
            }
            // 받아 둔 업데이트는 core에 붙기 · 창 띄우기 · 창 상태 쓰기보다 먼저 바꿔 넣는다.
            updater::apply_on_launch(app.handle());
            setup_app(app.handle(), create_main_window)?;
            platform::window::set_menu(app.handle())?;
            glass::apply(app.handle(), true);
            keys::watch(app.handle());
            display::watch(app.handle());
            platform::wheel::watch(app.handle());
            browser::learn_user_agent(app.handle());
            Ok(())
        });
    platform::window::on_web_process_gone(builder, recover::on_web_content_process_terminate)
        .build(tauri::generate_context!())
        .expect("Ergane 앱을 만들지 못했다")
        .run(|app, event| match event {
            RunEvent::ExitRequested { api, code, .. } => quit::on_exit_requested(app, &api, code),
            RunEvent::Exit => {
                exit_modules(app);
                // 업데이트 뒤 재시작(spec/02 6.11절). 모듈 정리를 마친 뒤 새로 설치된 앱을 띄우고 끝난다.
                if quit::restart_requested(app) {
                    platform::instance::release();
                    tauri::process::restart(&app.env());
                }
            }
            _ => {}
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

    // 잡는 결함: 메인 창을 `setup`에서 만들면서 끌어 놓기 `init`이 창보다 먼저 돌아 메인 웹뷰를 못 찾고 파일 끌어 놓기가 통째로 끊긴다.
    #[test]
    fn the_drop_module_is_set_up_after_the_main_window_exists() {
        let app = mock_builder()
            .invoke_handler(dispatcher())
            .build(mock_context(noop_assets()))
            .unwrap();
        // 메인 창을 만드는 단계는 시험이 대신한다(진짜 창 만들기는 설정과 `from_config`가 한다).
        setup_app(app.handle(), |app| {
            WebviewWindowBuilder::new(app, "main", Default::default()).build()?;
            Ok(())
        })
        .unwrap();
        assert!(app.state::<drop::Drops>().listening());
    }

    // 잡는 결함: 메인 웹뷰가 앱 문서가 아닌 주소(문서 안 링크가 가리키는 웹 페이지, `file:`)로 이동해 작업 화면이 사라진다.
    // 반대로 이 훅이 iframe의 이동까지 받는다는 것을 잊고 뷰어 서버 주소를 막아 워크스페이스 HTML 뷰어가 아예 뜨지 않는다.
    // 이름만 닮은 호스트(`tauri.localhost.evil.com`)와 개발 서버의 다른 포트도 앱이 아니다.
    #[test]
    fn the_main_webview_may_only_navigate_to_the_app_origin() {
        let url = |s: &str| Url::parse(s).unwrap();
        let dev = url("http://localhost:1420");
        for app in [
            "tauri://localhost/index.html",
            "http://tauri.localhost/",
            "https://tauri.localhost/a",
        ] {
            assert!(is_app_url(&url(app), None), "{app}");
        }
        assert!(is_app_url(&url("http://localhost:1420/#x"), Some(&dev)));
        // 워크스페이스 HTML 뷰어 iframe의 서버와 빈 문서: 막으면 뷰어가 뜨지 않는다.
        for frame in [
            "http://127.0.0.1:18765/docs/a.html",
            "about:blank",
            "about:srcdoc",
            // 편집기 탭의 PDF 보기: 막으면 PDF가 빈 틀로 남는다.
            "abmedia://localhost/key/local/%2Ftmp%2Fa.pdf",
            "http://abmedia.localhost/key/local/C%3A%2Fa.pdf",
        ] {
            assert!(is_app_url(&url(frame), None), "{frame}");
        }
        for outside in [
            "https://example.com/",
            "file:///etc/hosts",
            "http://tauri.localhost.evil.com/",
            "tauri://evil/",
            "http://localhost:1420/",
            "http://localhost:3000/",
            "https://127.0.0.1/",
            "http://127.0.0.1.evil.com/",
            "abmedia://evil/",
        ] {
            assert!(!is_app_url(&url(outside), None), "{outside}");
        }
        assert!(!is_app_url(&url("http://localhost:3000/"), Some(&dev)));
        assert!(!is_app_url(&url("https://example.com/"), Some(&dev)));
    }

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
        assert_eq!(route("quit_continue"), Some(Module::Quit));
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
                url: crate::platform::window::APP_URL.parse().unwrap(),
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

    // 잡는 결함: 메인 웹뷰가 아닌 웹뷰(브라우저 탭에 띄운 원격 페이지 등)가 앱 명령을 불러 저장소·파일·git에 닿는다.
    #[test]
    fn only_the_main_webview_can_call_app_commands() {
        let dir = tempfile::tempdir().unwrap();
        let app = mock_builder()
            .manage(app_store::Store::new(dir.path().to_path_buf()))
            .manage(service::Client::new(None, Default::default(), "window"))
            .invoke_handler(dispatcher())
            .build(mock_context(noop_assets()))
            .unwrap();
        let main = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let other = WebviewWindowBuilder::new(&app, "browser-1", Default::default())
            .build()
            .unwrap();
        // 파일 명령: 메인이 뿌리를 알린 뒤에도 브라우저 웹뷰는 그 뿌리를 읽거나 뿌리를 알리지 못한다.
        let root = json!({ "generation": 0, "workspacePath": dir.path(), "roots": [dir.path()] });
        assert!(invoke(&other, "fs_watch_set", root.clone()).is_err());
        assert_eq!(invoke(&main, "fs_watch_set", root), Ok(Value::Null));
        assert!(invoke(&other, "fs_list", json!({ "dir": dir.path() })).is_err());
        assert!(invoke(&main, "fs_list", json!({ "dir": dir.path() })).is_ok());
        let value = json!({ "version": 1, "language": "en" });
        let write = json!({ "name": "app-settings", "value": value });

        assert!(invoke(&other, "app_store_write", write.clone()).is_err());
        assert!(invoke(&other, "app_store_read", json!({ "name": "app-settings" })).is_err());
        // 거절된 쓰기는 저장소에 아무것도 남기지 않는다.
        assert_eq!(
            invoke(&main, "app_store_read", json!({ "name": "app-settings" })),
            Ok(Value::Null)
        );
        assert_eq!(invoke(&main, "app_store_write", write), Ok(Value::Null));
        assert!(invoke(&other, "app_store_read", json!({ "name": "app-settings" })).is_err());
    }

    // 잡는 결함: 권한 파일이 창 단위(windows)나 넓은 묶음(core:default)으로 되돌아가 창에 붙는 자식 웹뷰까지 같은 권한을 받는다.
    #[test]
    fn main_capability_is_scoped_to_the_main_webview_with_narrow_permissions() {
        let capability: Value =
            serde_json::from_str(include_str!("../capabilities/main.json")).unwrap();

        assert_eq!(capability["webviews"], json!(["main"]));
        assert!(capability.get("windows").is_none());
        for permission in capability["permissions"].as_array().unwrap() {
            let permission = permission.as_str().unwrap();
            assert!(!permission.ends_with(":default"), "{permission}");
        }
    }

    #[test]
    fn quit_guard_command_is_reachable_through_the_dispatcher() {
        let app = mock_builder()
            .manage(quit::Quit::default())
            .invoke_handler(dispatcher())
            .build(mock_context(noop_assets()))
            .unwrap();
        let main = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();

        assert_eq!(invoke(&main, "quit_generation", json!({})), Ok(json!(0)));
        for (command, args, answer) in [
            (
                "quit_set_guard",
                json!({ "enabled": true, "generation": 0 }),
                json!(true),
            ),
            ("quit_ack", json!({ "id": 1 }), json!(false)),
            ("quit_cancel", json!({ "id": 1 }), Value::Null),
            ("quit_continue", json!({ "id": 1 }), Value::Null),
        ] {
            assert_eq!(invoke(&main, command, args), Ok(answer), "{command}");
        }
    }
}
