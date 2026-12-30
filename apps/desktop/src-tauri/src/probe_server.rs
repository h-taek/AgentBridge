use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, Runtime, State, ipc::Invoke};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream, unix::OwnedWriteHalf};
use tokio::sync::oneshot;

use crate::error::AppResult;

const EVAL_LIMIT: Duration = Duration::from_secs(30);
const MAIN: &str = "main";

/// 돌려받기를 기다리는 eval. `probe_result`가 id로 찾아 깨운다.
#[derive(Default)]
pub struct Probe {
    pending: Mutex<HashMap<String, oneshot::Sender<String>>>,
    socket: Mutex<Option<PathBuf>>,
}

#[derive(Deserialize)]
struct Request {
    id: String,
    eval: Option<String>,
    shot: Option<String>,
    /// `shot`이 찍을 새 창의 id. 없으면 메인 창이다.
    window: Option<String>,
}

/// 개발 HOME. `ERGANE_DEV_HOME`이 있으면 그것이고, 없으면 `$HOME/ergane-devhome`이다
/// (`apps/desktop/scripts/dev.mjs`·`scripts/probe-desktop.mjs`와 같은 규칙, `scripts/dev-home.mjs`).
fn dev_home_from(dev_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    match dev_home.filter(|v| !v.is_empty()) {
        Some(dev_home) => Some(PathBuf::from(dev_home)),
        None => home
            .filter(|v| !v.is_empty())
            .map(|home| PathBuf::from(home).join("ergane-devhome")),
    }
}

/// 개발 core 루트(`<개발 HOME>/ergane/dev`).
fn dev_root() -> Option<PathBuf> {
    dev_home_from(
        std::env::var_os("ERGANE_DEV_HOME"),
        std::env::var_os("HOME"),
    )
    .map(|home| home.join("ergane/dev"))
}

fn my_uid() -> u32 {
    // SAFETY: geteuid는 인자도 실패도 없는 시스템 호출이다.
    unsafe { libc::geteuid() }
}

/// 앞 앱이 남긴 죽은 소켓 파일을 치운다. 소켓이 아니거나 다른 사용자의 것이면 건드리지 않고 오류를 낸다.
/// 살아 있는 앱이 쥔 소켓은 뺏지 않는다.
fn clear_stale(path: &Path) -> std::io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !meta.file_type().is_socket() || meta.uid() != my_uid() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "소켓이 아니거나 내 것이 아닌 파일이라 지우지 않는다",
        ));
    }
    if std::os::unix::net::UnixStream::connect(path).is_ok() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            "다른 개발 앱이 검사 통로를 쓰고 있다",
        ));
    }
    std::fs::remove_file(path)
}

/// 소켓을 열고 권한을 0600으로 한다. 소유자만 드나드는 임시 폴더(0700)에서 만들고 chmod한 뒤 제자리로 옮겨,
/// 만든 순간부터 다른 사용자가 접속할 수 있는 틈이 없다. 만든 뒤 실패하면 만든 것을 모두 치운다.
/// tokio 소켓이라 tokio 런타임 안(Tauri 비동기 런타임의 작업)에서 불러야 한다.
fn bind_private(path: &Path) -> std::io::Result<UnixListener> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("소켓 경로에 폴더가 없다"))?;
    clear_stale(path)?;
    let stage = dir.join(format!(".desktop-probe-{}", std::process::id()));
    match std::fs::DirBuilder::new().mode(0o700).create(&stage) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            // 같은 pid로 죽은 앞 실행의 찌꺼기. 내가 만든 이름 규칙의 폴더만 치운다.
            std::fs::remove_dir_all(&stage)?;
            std::fs::DirBuilder::new().mode(0o700).create(&stage)?;
        }
        Err(e) => return Err(e),
    }
    let staged = stage.join("s");
    let result = UnixListener::bind(&staged).and_then(|listener| {
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&staged, path)?;
        Ok(listener)
    });
    let _ = std::fs::remove_dir_all(&stage);
    result
}

/// 사용자 JS를 메인 웹뷰에서 돌리고 결과를 `probe_result`로 돌려주는 코드. 사용자 JS는 `(async () => <JS>)()`의 `<JS>` 자리다.
fn eval_script(id: &str, js: &str) -> String {
    let id = Value::String(id.to_string());
    format!(
        "(async () => {{\n\
         let out;\n\
         try {{\n\
           const value = await (async () => {js}\n\
           )();\n\
           out = {{ ok: true, value: value === undefined ? null : value }};\n\
         }} catch (e) {{\n\
           out = {{ ok: false, error: String((e && e.stack) || e) }};\n\
         }}\n\
         let json;\n\
         try {{ json = JSON.stringify(out); }} catch (e) {{ json = JSON.stringify({{ ok: false, error: 'result is not serializable: ' + e }}); }}\n\
         await window.__TAURI_INTERNALS__.invoke('probe_result', {{ id: {id}, json }});\n\
         }})();"
    )
}

#[tauri::command]
async fn probe_result(probe: State<'_, Probe>, id: String, json: String) -> AppResult<()> {
    let waiter = probe.pending.lock().unwrap().remove(&id);
    if let Some(tx) = waiter {
        let _ = tx.send(json);
    }
    Ok(())
}

async fn run_eval<R: Runtime>(app: &AppHandle<R>, id: &str, js: &str) -> Result<Value, String> {
    // 자식 웹뷰가 붙은 창에서는 get_webview_window가 None이라 웹뷰·창을 따로 찾는다(계획 4.4절 끝).
    let window = app.get_webview(MAIN).ok_or("main 웹뷰가 없다")?;
    let (tx, rx) = oneshot::channel();
    app.state::<Probe>()
        .pending
        .lock()
        .unwrap()
        .insert(id.to_string(), tx);
    if let Err(e) = window.eval(eval_script(id, js)) {
        app.state::<Probe>().pending.lock().unwrap().remove(id);
        return Err(e.to_string());
    }
    let json = match tokio::time::timeout(EVAL_LIMIT, rx).await {
        Ok(Ok(json)) => json,
        Ok(Err(_)) => return Err("결과를 받기 전에 통로가 닫혔다".into()),
        Err(_) => {
            app.state::<Probe>().pending.lock().unwrap().remove(id);
            return Err(format!(
                "{}초 안에 결과가 오지 않았다",
                EVAL_LIMIT.as_secs()
            ));
        }
    };
    let out: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    if out["ok"] == true {
        Ok(out["value"].clone())
    } else {
        Err(out["error"]
            .as_str()
            .unwrap_or("알 수 없는 오류")
            .to_string())
    }
}

async fn run_shot<R: Runtime>(
    app: &AppHandle<R>,
    path: &str,
    window: Option<&str>,
) -> Result<(), String> {
    if !Path::new(path).is_absolute() {
        return Err("shot 경로는 절대 경로여야 한다".into());
    }
    let label = crate::windows::host_label(window).map_err(|e| format!("{e:?}"))?;
    let window = app.get_window(&label).ok_or("그 창이 없다")?;
    let ns_window = window.ns_window().map_err(|e| e.to_string())? as usize;
    let (tx, rx) = oneshot::channel();
    app.run_on_main_thread(move || {
        // NSWindow.windowNumber가 CGWindowID와 같다. AppKit 객체는 메인 스레드에서 읽는다.
        let number: isize =
            unsafe { objc2::msg_send![ns_window as *mut objc2::runtime::AnyObject, windowNumber] };
        let _ = tx.send(number);
    })
    .map_err(|e| e.to_string())?;
    let number = rx.await.map_err(|e| e.to_string())?;
    let status = tokio::process::Command::new("screencapture")
        .args(["-x", "-o", "-l", &number.to_string(), path])
        .status()
        .await
        .map_err(|e| e.to_string())?;
    if status.success() && Path::new(path).is_file() {
        Ok(())
    } else {
        Err(format!(
            "screencapture가 사진을 만들지 못했다({status}). 화면 기록 권한이 필요할 수 있다"
        ))
    }
}

async fn answer(write: &mut OwnedWriteHalf, body: Value) -> std::io::Result<()> {
    let mut line = body.to_string();
    line.push('\n');
    write.write_all(line.as_bytes()).await
}

/// 접속자의 유효 UID가 앱의 것일 때만 받는다. 조회에 실패해도 받지 않는다.
fn peer_allowed(peer_uid: std::io::Result<u32>, app_uid: u32) -> bool {
    peer_uid.is_ok_and(|uid| uid == app_uid)
}

/// 요청을 읽기 전에 접속자를 확인한다. 소켓 파일 권한이 뚫려도 다른 사용자의 요청은 읽지 않고 끊는다.
async fn serve_connection<R: Runtime>(
    app: AppHandle<R>,
    stream: UnixStream,
    app_uid: u32,
) -> std::io::Result<()> {
    if !peer_allowed(stream.peer_cred().map(|cred| cred.uid()), app_uid) {
        return Ok(());
    }
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let request: Request = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(e) => {
                answer(
                    &mut write,
                    json!({ "id": null, "ok": false, "error": format!("요청을 읽지 못했다: {e}") }),
                )
                .await?;
                continue;
            }
        };
        let body = match (&request.eval, &request.shot) {
            (Some(js), None) => match run_eval(&app, &request.id, js).await {
                Ok(value) => json!({ "id": request.id, "ok": true, "result": value }),
                Err(error) => json!({ "id": request.id, "ok": false, "error": error }),
            },
            (None, Some(path)) => match run_shot(&app, path, request.window.as_deref()).await {
                Ok(()) => json!({ "id": request.id, "ok": true, "path": path }),
                Err(error) => json!({ "id": request.id, "ok": false, "error": error }),
            },
            _ => {
                json!({ "id": request.id, "ok": false, "error": "eval이나 shot 중 하나만 있어야 한다" })
            }
        };
        answer(&mut write, body).await?;
    }
    Ok(())
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![probe_result]
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    init_at(app, dev_root())
}

/// 앱을 만드는 동기 `setup`에서 부르는 진입점. 이 안에는 tokio 런타임이 없으므로 소켓은 Tauri 비동기 런타임의 작업 안에서 연다.
fn init_at<R: Runtime>(app: &AppHandle<R>, root: Option<PathBuf>) -> AppResult<()> {
    app.manage(Probe::default());
    let Some(root) = root else {
        tracing::warn!("HOME을 몰라 검사 통로를 열지 않는다");
        return Ok(());
    };
    std::fs::create_dir_all(&root)?;
    let socket = root.join("desktop-probe.sock");
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let listener = match bind_private(&socket) {
            Ok(listener) => listener,
            Err(e) => {
                // 개발 앱은 한 기기에 하나다. 이미 떠 있으면 이 앱은 검사 통로 없이 계속 돈다.
                tracing::warn!("검사 통로를 열지 못했다({}): {e}", socket.display());
                return;
            }
        };
        *app.state::<Probe>().socket.lock().unwrap() = Some(socket);
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = serve_connection(app, stream, my_uid()).await {
                            tracing::debug!("검사 통로 연결이 끝났다: {e}");
                        }
                    });
                }
                Err(e) => {
                    tracing::warn!("검사 통로 accept 실패: {e}");
                    break;
                }
            }
        }
    });
    Ok(())
}

pub fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(probe) = app.try_state::<Probe>()
        && let Some(socket) = probe.socket.lock().unwrap().take()
    {
        let _ = std::fs::remove_file(socket);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, Write};
    use std::time::Instant;
    use tauri::test::{mock_builder, mock_context, noop_assets};

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    // 잡는 결함: 앱을 만드는 동기 `setup`에서 부르면 tokio 런타임이 없어 앱이 시작하자마자 패닉한다.
    // (`#[tokio::test]`는 런타임을 깔아 줘서 이 결함을 못 잡는다. 이 시험은 일반 `#[test]`에서 실제 시작 진입점을 부른다.)
    #[test]
    fn starting_from_synchronous_setup_opens_a_socket_that_answers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("dev");
        let app = mock_builder().build(mock_context(noop_assets())).unwrap();

        init_at(app.handle(), Some(root.clone())).unwrap();

        let socket = root.join("desktop-probe.sock");
        let started = Instant::now();
        while !std::fs::symlink_metadata(&socket).is_ok_and(|m| m.file_type().is_socket()) {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "소켓이 열리지 않았다"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // main 웹뷰가 없는 mock 앱이라 eval은 오류로 답한다. 접속·줄 읽기·답 쓰기가 이어지는지만 본다.
        let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
            .write_all(b"{\"id\":\"t1\",\"eval\":\"1\"}\n")
            .unwrap();
        let mut reply = String::new();
        std::io::BufReader::new(stream)
            .read_line(&mut reply)
            .unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(
            (reply["id"].as_str(), reply["ok"].as_bool()),
            (Some("t1"), Some(false))
        );
    }

    // 잡는 결함: 소켓이 만들어진 순간 다른 사용자가 접속할 수 있는 권한이거나, 만들다 남은 임시 폴더가 개발 루트에 쌓인다.
    #[tokio::test]
    async fn socket_is_owner_only_and_no_staging_folder_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-probe.sock");

        let _listener = bind_private(&path).unwrap();

        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(entries(dir.path()), ["desktop-probe.sock"]);
        // 제자리로 옮긴 소켓에 실제로 접속된다.
        assert!(UnixStream::connect(&path).await.is_ok());
    }

    // 잡는 결함: 죽은 앱의 소켓 파일 때문에 다음 앱이 못 열거나, 떠 있는 앱의 소켓·소켓이 아닌 파일을 지운다.
    #[tokio::test]
    async fn only_dead_sockets_are_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-probe.sock");
        drop(bind_private(&path).unwrap());
        assert!(
            path.exists(),
            "닫힌 리스너가 소켓 파일을 남겨야 시험이 된다"
        );

        // 다른 시험이 그 사이 프로세스를 띄우면 자식이 닫기 전 소켓 fd를 잠깐 쥐고 있어 접속이 되므로, 정말 죽을 때까지 기다린다.
        let started = Instant::now();
        while std::os::unix::net::UnixStream::connect(&path).is_ok() {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "소켓이 닫히지 않았다"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        let live = bind_private(&path).expect("죽은 소켓은 치우고 다시 연다");
        let err = bind_private(&path).expect_err("떠 있는 소켓은 뺏지 않는다");
        assert_eq!(err.kind(), std::io::ErrorKind::AddrInUse);
        drop(live);

        let file = dir.path().join("other.sock");
        std::fs::write(&file, "내 파일").unwrap();
        assert!(bind_private(&file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "내 파일");
    }

    // 잡는 결함: 접속자의 UID를 안 봐서 소켓 파일 권한이 뚫리면 다른 사용자가 앱 웹뷰에서 JS를 돌린다.
    // 같은 프로세스의 소켓 쌍은 접속자 UID가 내 UID이므로, 앱 UID를 다른 값으로 주면 '다른 사용자의 접속'이 된다.
    #[tokio::test]
    async fn connections_from_another_uid_are_dropped_before_reading() {
        let app = mock_builder().build(mock_context(noop_assets())).unwrap();
        let request = b"{\"id\":\"x\",\"eval\":\"1\"}\n";

        for (app_uid, answered) in [(my_uid(), true), (my_uid() + 1, false)] {
            let (mut client, server) = UnixStream::pair().unwrap();
            client.write_all(request).await.unwrap();
            let served = tokio::spawn(serve_connection(app.handle().clone(), server, app_uid));
            let mut reply = String::new();
            let mut reader = tokio::io::BufReader::new(&mut client);
            // 받는 쪽은 답을 쓰고, 끊는 쪽은 바로 닫아 EOF(0바이트)가 온다.
            let got = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut reply))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(got > 0, answered, "app_uid={app_uid} reply={reply:?}");
            drop(client);
            served.await.unwrap().unwrap();
        }
    }

    #[test]
    fn peer_lookup_failure_or_mismatch_is_refused() {
        assert!(peer_allowed(Ok(501), 501));
        assert!(!peer_allowed(Ok(0), 501));
        assert!(!peer_allowed(Err(std::io::Error::other("no cred")), 501));
    }

    // 잡는 결함: 개발 HOME 기본값이 개발 실행·검사 CLI와 달라 앱과 CLI가 서로 다른 소켓을 본다.
    #[test]
    fn dev_home_follows_the_shared_rule() {
        let os = |s: &str| Some(OsString::from(s));
        assert_eq!(
            dev_home_from(os("/dev/home"), os("/Users/x")),
            Some("/dev/home".into())
        );
        assert_eq!(
            dev_home_from(None, os("/Users/x")),
            Some("/Users/x/ergane-devhome".into())
        );
        assert_eq!(
            dev_home_from(os(""), os("/Users/x")),
            Some("/Users/x/ergane-devhome".into())
        );
        assert_eq!(dev_home_from(None, None), None);
    }
}
