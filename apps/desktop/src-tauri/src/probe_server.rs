use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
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
}

/// 개발 core 루트(`<HOME>/agentbridge/dev`). `AGENTBRIDGE_DEV_HOME`이 있으면 그 HOME이다(F5의 `.vscode/launch.json`과 같다).
fn dev_root() -> Option<PathBuf> {
    let home = std::env::var_os("AGENTBRIDGE_DEV_HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join("agentbridge/dev"))
}

/// 소켓을 열고 권한을 0600으로 한다. 앞 앱이 남긴 죽은 소켓 파일은 치우고, 살아 있는 앱이 쥔 소켓은 뺏지 않는다.
fn bind_private(path: &Path) -> std::io::Result<UnixListener> {
    if path.exists() {
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                "다른 개발 앱이 검사 통로를 쓰고 있다",
            ));
        }
        std::fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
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
    let window = app.get_webview_window(MAIN).ok_or("main 웹뷰가 없다")?;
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

async fn run_shot<R: Runtime>(app: &AppHandle<R>, path: &str) -> Result<(), String> {
    if !Path::new(path).is_absolute() {
        return Err("shot 경로는 절대 경로여야 한다".into());
    }
    let window = app.get_webview_window(MAIN).ok_or("main 웹뷰가 없다")?;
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

async fn serve_connection<R: Runtime>(
    app: AppHandle<R>,
    stream: UnixStream,
) -> std::io::Result<()> {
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
            (None, Some(path)) => match run_shot(&app, path).await {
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
    app.manage(Probe::default());
    let Some(root) = dev_root() else {
        tracing::warn!("HOME을 몰라 검사 통로를 열지 않는다");
        return Ok(());
    };
    std::fs::create_dir_all(&root)?;
    let socket = root.join("desktop-probe.sock");
    let listener = match bind_private(&socket) {
        Ok(listener) => listener,
        Err(e) => {
            // 개발 앱은 한 기기에 하나다. 이미 떠 있으면 이 앱은 검사 통로 없이 계속 돈다.
            tracing::warn!("검사 통로를 열지 못했다({}): {e}", socket.display());
            return Ok(());
        }
    };
    *app.state::<Probe>().socket.lock().unwrap() = Some(socket);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = serve_connection(app, stream).await {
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

    // 잡는 결함: 소켓이 다른 사용자가 읽고 쓸 수 있는 권한으로 열려, 같은 기기의 아무 프로세스가 앱 웹뷰에서 JS를 돌린다.
    #[tokio::test]
    async fn socket_is_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-probe.sock");

        let _listener = bind_private(&path).unwrap();

        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    // 잡는 결함: 앞 앱이 죽으며 남긴 소켓 파일 때문에 다음 개발 앱이 검사 통로를 못 열거나, 떠 있는 앱의 소켓을 뺏는다.
    #[tokio::test]
    async fn stale_socket_is_replaced_but_a_live_one_is_not_taken() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-probe.sock");
        drop(bind_private(&path).unwrap());
        assert!(
            path.exists(),
            "닫힌 리스너가 소켓 파일을 남겨야 시험이 된다"
        );

        let live = bind_private(&path).expect("죽은 소켓은 치우고 다시 연다");
        let err = bind_private(&path).expect_err("떠 있는 소켓은 뺏지 않는다");

        assert_eq!(err.kind(), std::io::ErrorKind::AddrInUse);
        drop(live);
    }
}
