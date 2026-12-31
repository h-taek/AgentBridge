//! 진단(spec/02 6.8절 '진단' 페이지): 실행 중인 앱의 버전 · 켜 둔 시간, 로그 파일과 폴더, 웹 인스펙터 허용.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime, State, ipc::Invoke};

use crate::core_link::CoreLink;
use crate::error::{AppError, AppResult, IO, NOT_FOUND};

const MAX_LOG_BYTES: u64 = 1024 * 1024;

static STARTED: OnceLock<Instant> = OnceLock::new();
static LOG: Mutex<Log> = Mutex::new(Log::Waiting(Vec::new()));

/// 로그 파일. 한도를 넘으면 `<이름>.1`로 옮기고 새로 쓴다(core.log와 같은 규칙).
struct RotatingLog {
    path: PathBuf,
    max: u64,
    file: File,
    size: u64,
}

impl RotatingLog {
    fn open(path: PathBuf, max: u64) -> std::io::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = append(&path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path,
            max,
            file,
            size,
        })
    }

    fn write(&mut self, buf: &[u8]) -> std::io::Result<()> {
        if self.size > 0 && self.size + buf.len() as u64 > self.max {
            let mut old = self.path.clone().into_os_string();
            old.push(".1");
            std::fs::rename(&self.path, old)?;
            self.file = append(&self.path)?;
            self.size = 0;
        }
        self.file.write_all(buf)?;
        self.size += buf.len() as u64;
        Ok(())
    }
}

fn append(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

/// 로그 파일의 상태. 저장 루트가 생기기 전(첫 실행)의 기록은 들고 있다가 파일을 열 때 먼저 쓴다.
enum Log {
    Waiting(Vec<u8>),
    Open(RotatingLog),
    /// 열지 못했다. 표준 오류에만 남는다.
    Failed,
}

impl Log {
    /// 저장 루트가 없으면 만들지 않고 계속 들고 있는다(`core_link::root_made`).
    fn open(&mut self, root: &Path) -> std::io::Result<()> {
        let Log::Waiting(kept) = self else {
            return Ok(());
        };
        if !root.is_dir() {
            return Ok(());
        }
        let opened = RotatingLog::open(root.join("logs").join("desktop.log"), MAX_LOG_BYTES)
            .and_then(|mut file| file.write(kept).map(|()| file));
        match opened {
            Ok(file) => {
                *self = Log::Open(file);
                Ok(())
            }
            Err(e) => {
                *self = Log::Failed;
                Err(e)
            }
        }
    }

    fn write(&mut self, buf: &[u8]) {
        match self {
            Log::Waiting(kept) if kept.len() + buf.len() <= MAX_LOG_BYTES as usize => {
                kept.extend_from_slice(buf);
            }
            Log::Open(file) => {
                let _ = file.write(buf);
            }
            _ => {}
        }
    }
}

/// tracing이 쓰는 곳: 표준 오류와 로그 파일. 파일에 못 써도 앱은 그대로 돈다.
struct LogWriter;

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        if let Ok(mut log) = LOG.lock() {
            log.write(buf);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 앱을 만들기 전에 한 번: 켠 시각을 적고 로그를 건다.
pub fn start() {
    let _ = STARTED.set(Instant::now());
    let _ = tracing_subscriber::fmt()
        .with_writer(|| LogWriter)
        .try_init();
}

fn logs_dir(link: &CoreLink) -> PathBuf {
    link.root().join("logs")
}

/// core 저장 루트 아래의 로그 파일을 연다(한 번). 루트가 아직 없으면 열지 않는다. core 연결보다 먼저 남길 것(켤 때 업데이트
/// 바꾸기)이 있으면 이것을 먼저 부른다.
pub fn open_log(root: &Path) {
    // tracing이 같은 잠금을 잡으므로 놓은 뒤에 알린다.
    let opened = LOG.lock().map_or(Ok(()), |mut log| log.open(root));
    if let Err(e) = opened {
        tracing::warn!("로그 파일을 열지 못했다: {e}");
    }
}

/// 로그 파일을 열고 켠 것을 적는다. 첫 실행이면 core를 설치해 저장 루트가 생긴 뒤에 연다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    let root = app.state::<CoreLink>().root().to_path_buf();
    open_log(&root);
    tauri::async_runtime::spawn(async move {
        crate::core_link::root_made(&root).await;
        open_log(&root);
    });
    tracing::info!("앱 {} ({})을 켰다", app.package_info().version, commit());
    Ok(())
}

/// 빌드한 커밋(build.rs). git 없이 빌드했으면 빈 글자다.
fn commit() -> &'static str {
    env!("ERGANE_COMMIT")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    version: String,
    commit: &'static str,
    uptime_secs: u64,
}

#[tauri::command]
fn diag_info<R: Runtime>(app: AppHandle<R>) -> Info {
    Info {
        version: app.package_info().version.to_string(),
        commit: commit(),
        uptime_secs: STARTED.get().map_or(0, |t| t.elapsed().as_secs()),
    }
}

#[tauri::command]
fn diag_open_logs(link: State<'_, CoreLink>) -> AppResult<()> {
    let status = std::process::Command::new("/usr/bin/open")
        .arg(logs_dir(&link))
        .status()
        .map_err(|e| AppError::external(IO, e.to_string()))?;
    if status.success() {
        Ok(())
    } else {
        Err(AppError::new(IO, "로그 폴더를 열지 못했다"))
    }
}

/// 앱 화면(메인 웹뷰)에만 건다. 브라우저 탭의 웹뷰는 건드리지 않는다.
#[tauri::command]
fn diag_set_inspectable<R: Runtime>(app: AppHandle<R>, on: bool) -> AppResult<()> {
    let main = app
        .get_webview("main")
        .ok_or_else(|| AppError::new(NOT_FOUND, "메인 웹뷰가 없다"))?;
    main.with_webview(move |platform| set_inspectable(platform.inner(), on))
        .map_err(|e| AppError::external(IO, e.to_string()))
}

#[cfg(target_os = "macos")]
fn set_inspectable(webview: *mut std::ffi::c_void, on: bool) {
    use objc2::runtime::AnyObject;
    use objc2::{msg_send, sel};
    // with_webview가 준 살아 있는 WKWebView다. `setInspectable:`은 macOS 13.3부터 있다.
    unsafe {
        let webview = webview as *mut AnyObject;
        let known: bool = msg_send![webview, respondsToSelector: sel!(setInspectable:)];
        if known {
            let _: () = msg_send![webview, setInspectable: on];
        }
    }
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![diag_info, diag_open_logs, diag_set_inspectable]
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 로그가 끝없이 자라거나, 넘길 때 앞 기록을 잃는다. 앱을 다시 켜면 앞 기록을 지우고 새로 쓴다.
    #[test]
    fn the_log_rolls_over_and_continues_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs/desktop.log");
        RotatingLog::open(path.clone(), 100)
            .unwrap()
            .write(&[b'a'; 60])
            .unwrap();
        let mut log = RotatingLog::open(path.clone(), 100).unwrap();
        log.write(&[b'b'; 30]).unwrap();
        log.write(&[b'c'; 60]).unwrap();
        let old = std::fs::read(dir.path().join("logs/desktop.log.1")).unwrap();
        assert_eq!(old, [vec![b'a'; 60], vec![b'b'; 30]].concat());
        assert_eq!(std::fs::read(&path).unwrap(), vec![b'c'; 60]);
    }

    // 잡는 결함: 앱이 저장 루트를 core보다 먼저 만들어 core가 AgentBridge 데이터를 옮기지 않는다. 첫 실행에서 루트가 생기기 전의
    // 기록이 사라진다.
    #[test]
    fn the_log_never_makes_the_root_and_keeps_what_came_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ergane");
        let mut log = Log::Waiting(Vec::new());
        log.write(b"before\n");
        log.open(&root).unwrap();
        assert!(!root.exists());
        std::fs::create_dir(&root).unwrap();
        log.open(&root).unwrap();
        log.write(b"after\n");
        assert_eq!(
            std::fs::read_to_string(root.join("logs/desktop.log")).unwrap(),
            "before\nafter\n"
        );
    }
}
