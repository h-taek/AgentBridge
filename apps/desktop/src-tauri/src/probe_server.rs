use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use ergane_platform::ipc::{Stream, WriteHalf};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, Runtime, State, ipc::Invoke};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::oneshot;

use crate::core_link::install::dev_home;
use crate::error::AppResult;
use crate::remote::server::listen;

const EVAL_LIMIT: Duration = Duration::from_secs(30);
const MAIN: &str = "main";

/// 돌려받기를 기다리는 eval. `probe_result`가 id로 찾아 깨운다.
#[derive(Default)]
pub struct Probe {
    pending: Mutex<HashMap<String, oneshot::Sender<String>>>,
    /// 통로의 소켓과 정보 파일. 앱이 끝날 때 지운다.
    files: Mutex<Vec<PathBuf>>,
}

#[derive(Deserialize)]
struct Request {
    id: String,
    eval: Option<String>,
    shot: Option<String>,
    /// `shot`이 찍을 새 창의 id. 없으면 메인 창이다.
    window: Option<String>,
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
    crate::platform::window::shot(&window, Path::new(path)).await
}

async fn answer(write: &mut WriteHalf, body: Value) -> std::io::Result<()> {
    let mut line = body.to_string();
    line.push('\n');
    write.write_all(line.as_bytes()).await
}

/// 요청을 읽기 전에 접속자를 확인한다. 다른 사용자의 요청은 읽지 않고 끊는다.
async fn serve_connection<R: Runtime>(app: AppHandle<R>, stream: Stream) -> std::io::Result<()> {
    if !stream.peer_is_me().unwrap_or(false) {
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
    init_at(app, dev_home().map(|home| home.join("ergane").join("dev")))
}

/// 앱을 만드는 동기 `setup`에서 부르는 진입점. 이 안에는 tokio 런타임이 없으므로 소켓은 Tauri 비동기 런타임의 작업 안에서 연다.
fn init_at<R: Runtime>(app: &AppHandle<R>, root: Option<PathBuf>) -> AppResult<()> {
    app.manage(Probe::default());
    let Some(root) = root else {
        tracing::warn!("HOME을 몰라 검사 통로를 열지 않는다");
        return Ok(());
    };
    std::fs::create_dir_all(&root)?;
    let (sock, info) = (
        root.join("desktop-probe.sock"),
        root.join("desktop-probe.json"),
    );
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let body = json!({ "pid": std::process::id() });
        let mut listener = match listen(&sock, &info, body).await {
            Ok(listener) => listener,
            Err(e) => {
                // 개발 앱은 한 기기에 하나다. 이미 떠 있으면 이 앱은 검사 통로 없이 계속 돈다.
                tracing::warn!("검사 통로를 열지 못했다({}): {e}", sock.display());
                return;
            }
        };
        *app.state::<Probe>().files.lock().unwrap() = vec![sock, info];
        loop {
            match listener.accept().await {
                Ok(stream) => {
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
    if let Some(probe) = app.try_state::<Probe>() {
        for file in probe.files.lock().unwrap().drain(..) {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ergane_platform::ipc::{Endpoint, connect_blocking};
    use std::io::{BufRead, Write};
    use std::time::Instant;
    use tauri::test::{mock_builder, mock_context, noop_assets};

    // 잡는 결함: 앱을 만드는 동기 `setup`에서 부르면 tokio 런타임이 없어 앱이 시작하자마자 패닉한다.
    // (`#[tokio::test]`는 런타임을 깔아 줘서 이 결함을 못 잡는다. 이 시험은 일반 `#[test]`에서 실제 시작 진입점을 부른다.)
    #[test]
    fn starting_from_synchronous_setup_opens_a_door_that_answers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("dev");
        let app = mock_builder().build(mock_context(noop_assets())).unwrap();

        init_at(app.handle(), Some(root.clone())).unwrap();

        let (sock, info) = (
            root.join("desktop-probe.sock"),
            root.join("desktop-probe.json"),
        );
        let started = Instant::now();
        let mut stream = loop {
            if info.exists()
                && let Ok(s) = Endpoint::find(&sock, &info).and_then(|to| connect_blocking(&to))
            {
                break s;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "통로가 열리지 않았다"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        // main 웹뷰가 없는 mock 앱이라 eval은 오류로 답한다. 접속·줄 읽기·답 쓰기가 이어지는지만 본다.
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
}
