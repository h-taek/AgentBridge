//! `drop_*` 명령: 메인 창에 끌어 놓은 파일을 읽는다(세션 탭이 core `attachment.save`로 저장하고 돌려받은 경로를 입력에 넣는다).
//!
//! 웹뷰는 아무 경로나 읽을 수 없어야 한다. 그래서 백엔드가 메인 창의 끌어 놓기 이벤트에서 받은 경로만 기억하고(마지막
//! 끌어 놓기 묶음 하나, 다음 끌어 놓기에서 바뀐다), `drop_read`는 그 묶음에 든 경로만 읽는다.
//! - 묶음 밖 경로, 심볼릭 링크를 따라간 결과가 묶음 밖인 것은 `outside-root`로 거절한다.
//! - 폴더는 읽지 않고 `{ kind: 'dir' }`로 답한다(화면은 경로를 그대로 입력에 넣는다 — VS Code 터미널과 같다).
//! - 파일은 core 한 줄 상한(16MiB)에 base64로 들어가는 크기까지만 읽는다(익스텐션 chatPanel의 MAX_ATTACHMENT_BYTES와 같다).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use tauri::{
    AppHandle, DragDropEvent, Manager, Runtime, State, WebviewEvent, WindowEvent, ipc::Invoke,
};

use crate::error::{AppError, AppResult, INVALID, OUTSIDE_ROOT};

const MAIN: &str = "main";
/// core가 받는 한 줄 상한(spec/03 5.1절)에서 요청의 나머지 몫 64KiB를 빼고 base64로 늘어나는 몫(4/3)을 덜어낸 크기.
pub const MAX_DROP_BYTES: u64 = ((16 * 1024 * 1024 - 64 * 1024) / 4 * 3) as u64;

/// 끌어 놓은 경로 하나. `real`은 부모 폴더의 심볼릭 링크만 풀고 마지막 이름은 그대로 둔 경로다 — 묶음에 든 것이 링크면
/// 링크 자신이 `real`이라, 링크를 따라간 결과는 그 링크가 가리키는 것이 묶음에 들어 있을 때만 맞는다.
struct Entry {
    given: PathBuf,
    real: Option<PathBuf>,
}

#[derive(Default)]
pub struct Drops(Mutex<Vec<Entry>>);

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Dropped {
    #[serde(rename_all = "camelCase")]
    File {
        data_base64: String,
    },
    Dir,
}

fn resolve_parent(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?;
    let parent = path.parent()?;
    Some(std::fs::canonicalize(parent).ok()?.join(name))
}

impl Drops {
    /// 새 끌어 놓기 묶음으로 바꾼다.
    pub fn record(&self, paths: &[PathBuf]) {
        let entries = paths
            .iter()
            .map(|p| Entry {
                given: p.clone(),
                real: resolve_parent(p),
            })
            .collect();
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = entries;
    }

    pub fn read(&self, path: &Path) -> AppResult<Dropped> {
        self.read_limited(path, MAX_DROP_BYTES)
    }

    fn read_limited(&self, path: &Path, limit: u64) -> AppResult<Dropped> {
        let outside = || {
            AppError::new(
                OUTSIDE_ROOT,
                format!("끌어 놓은 파일이 아니다: {}", path.display()),
            )
        };
        let target = {
            let entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if !entries.iter().any(|e| e.given == path) {
                return Err(outside());
            }
            let target = std::fs::canonicalize(path)?;
            if !entries
                .iter()
                .any(|e| e.real.as_deref() == Some(target.as_path()))
            {
                return Err(outside());
            }
            target
        };
        let meta = std::fs::metadata(&target)?;
        if meta.is_dir() {
            return Ok(Dropped::Dir);
        }
        if !meta.is_file() {
            return Err(AppError::invalid(format!(
                "일반 파일이 아니다: {}",
                path.display()
            )));
        }
        let too_large = || {
            AppError::new(INVALID, format!("파일이 너무 크다: {}", path.display()))
                .with_data(serde_json::json!({ "reason": "too-large", "limit": limit }))
        };
        if meta.len() > limit {
            return Err(too_large());
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        std::fs::File::open(&target)?
            .take(limit + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err(too_large());
        }
        Ok(Dropped::File {
            data_base64: base64(&bytes),
        })
    }
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// 표준 base64(RFC 4648, 채움 있음).
fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[tauri::command]
fn drop_read(drops: State<'_, Drops>, path: PathBuf) -> AppResult<Dropped> {
    drops.read(&path)
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![drop_read]
}

/// 메인 창(과 그 웹뷰)의 끌어 놓기를 기록한다. Tauri는 웹뷰에 이벤트를 보낸 뒤 이 청취자를 부르고, 둘 다 메인 스레드에서
/// 차례로 돌아 화면이 이벤트를 받고 `drop_read`를 부르기 전에 기록이 끝난다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Drops::default());
    if let Some(window) = app.get_window(MAIN) {
        let handle = app.clone();
        window.on_window_event(move |event| {
            if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
                handle.state::<Drops>().record(paths);
            }
        });
    }
    // 창에 자식 웹뷰가 붙으면 끌어 놓기가 웹뷰 이벤트로 온다.
    if let Some(webview) = app.get_webview(MAIN) {
        let handle = app.clone();
        webview.on_webview_event(move |event| {
            if let WebviewEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
                handle.state::<Drops>().record(paths);
            }
        });
    }
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn kind(e: AppError) -> String {
        e.kind
    }

    // 잡는 결함: 인코딩이 틀려 core가 다른 내용의 파일을 저장한다(채움 자리·끝 조각).
    #[test]
    fn base64_matches_rfc_4648_vectors() {
        for (input, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), expected, "{input:?}");
        }
        assert_eq!(base64(&[0xff, 0xfe, 0x00]), "//4A");
    }

    // 잡는 결함: 화면(웹뷰)이 끌어 놓지 않은 아무 경로나 읽어 가거나, 앞 끌어 놓기의 경로를 계속 읽는다.
    #[test]
    fn reads_only_paths_of_the_last_drop() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(dir.path(), "a.txt", b"foobar");
        let b = write(dir.path(), "b.txt", b"b");
        let drops = Drops::default();

        assert_eq!(kind(drops.read(&a).unwrap_err()), OUTSIDE_ROOT);
        drops.record(std::slice::from_ref(&a));
        assert_eq!(
            drops.read(&a).unwrap(),
            Dropped::File {
                data_base64: "Zm9vYmFy".into()
            }
        );
        assert_eq!(kind(drops.read(&b).unwrap_err()), OUTSIDE_ROOT);
        drops.record(std::slice::from_ref(&b));
        assert_eq!(kind(drops.read(&a).unwrap_err()), OUTSIDE_ROOT);
        assert!(drops.read(&b).is_ok());
    }

    // 잡는 결함: 끌어 놓은 심볼릭 링크를 따라가 묶음 밖 파일(링크가 가리키는 아무 파일)을 읽거나, 폴더를 파일처럼 읽으려다 실패한다.
    #[test]
    fn rejects_links_leading_outside_and_answers_dir_for_folders() {
        let dir = tempfile::tempdir().unwrap();
        let secret = write(dir.path(), "secret.txt", b"s");
        let inner = write(dir.path(), "inner.txt", b"i");
        let to_secret = dir.path().join("to-secret");
        let to_inner = dir.path().join("to-inner");
        std::os::unix::fs::symlink(&secret, &to_secret).unwrap();
        std::os::unix::fs::symlink(&inner, &to_inner).unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let drops = Drops::default();
        drops.record(&[
            to_secret.clone(),
            to_inner.clone(),
            inner.clone(),
            folder.clone(),
        ]);

        assert_eq!(kind(drops.read(&to_secret).unwrap_err()), OUTSIDE_ROOT);
        assert!(drops.read(&to_inner).is_ok());
        assert_eq!(drops.read(&folder).unwrap(), Dropped::Dir);
    }

    // 잡는 결함: core 한 줄 상한을 넘는 파일을 읽어 보내 core가 연결을 닫고 이 앱의 세션이 모두 떨어진다.
    #[test]
    fn refuses_files_over_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), "big.bin", &[7; 11]);
        let drops = Drops::default();
        drops.record(std::slice::from_ref(&p));

        assert!(drops.read_limited(&p, 11).is_ok());
        let e = drops.read_limited(&p, 10).unwrap_err();
        assert_eq!(e.kind, INVALID);
        assert_eq!(e.data.unwrap()["reason"], "too-large");
    }

    // 잡는 결함: 브라우저 탭 웹뷰(원격 페이지)가 끌어 놓은 파일을 읽어 간다(계획 4.5절의 명령 경계).
    #[test]
    fn only_the_main_webview_can_read_drops() {
        use serde_json::json;
        use tauri::ipc::{CallbackFn, InvokeBody};
        use tauri::test::{INVOKE_KEY, mock_builder, mock_context, noop_assets};
        use tauri::webview::InvokeRequest;

        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), "a.txt", b"foo");
        let drops = Drops::default();
        drops.record(std::slice::from_ref(&p));
        let app = mock_builder()
            .manage(drops)
            .invoke_handler(crate::dispatcher())
            .build(mock_context(noop_assets()))
            .unwrap();
        let invoke = |label: &str| {
            let webview = tauri::WebviewWindowBuilder::new(&app, label, Default::default())
                .build()
                .unwrap();
            tauri::test::get_ipc_response(
                &webview,
                InvokeRequest {
                    cmd: "drop_read".into(),
                    callback: CallbackFn(0),
                    error: CallbackFn(1),
                    url: "tauri://localhost".parse().unwrap(),
                    body: InvokeBody::Json(json!({ "path": p })),
                    headers: Default::default(),
                    invoke_key: INVOKE_KEY.to_string(),
                },
            )
            .map(|r| r.deserialize::<serde_json::Value>().unwrap())
        };

        assert!(invoke("browser-1").is_err());
        assert_eq!(
            invoke("main").unwrap(),
            json!({ "kind": "file", "dataBase64": "Zm9v" })
        );
    }
}
