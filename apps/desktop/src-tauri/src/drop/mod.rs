//! `drop_*` 명령: 메인 창에 끌어 놓은 파일을 읽는다(세션 탭이 core `attachment.save`로 저장하고 돌려받은 경로를 입력에 넣는다).
//!
//! 웹뷰는 아무 경로나 읽을 수 없어야 한다. 그래서 백엔드가 메인 창의 끌어 놓기 이벤트에서 받은 경로만 기억하고
//! (끌어 놓기마다 묶음 하나), `drop_read`는 묶음에 든 경로만, 묶음 안에서 경로마다 한 번 읽는다. 끌어 놓기가 겹쳐도 앞 묶음의
//! 아직 안 읽은 경로는 그대로 읽을 수 있다. 다 읽었거나 5분이 지난 묶음은 버린다.
//! - 묶음 밖 경로, 심볼릭 링크를 따라간 결과가 묶음 밖인 것은 `outside-root`로 거절한다.
//! - 확인한 파일을 링크를 따라가지 않고(O_NOFOLLOW) 열고, 그 핸들에서 종류·크기를 보고 읽는다(검사와 읽는 파일이 같다).
//! - 폴더는 읽지 않고 `{ kind: 'dir' }`로 답한다(화면은 경로를 그대로 입력에 넣는다).
//! - 파일은 core 한 줄 상한(16MiB)에 base64로 들어가는 크기까지만 읽는다(익스텐션 chatPanel의 MAX_ATTACHMENT_BYTES와 같다).
//! - 읽기는 작업 스레드에서 한다.

use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{
    AppHandle, DragDropEvent, Manager, Runtime, State, WebviewEvent, WindowEvent, ipc::Invoke,
};

use crate::error::{AppError, AppResult, INVALID, IO, OUTSIDE_ROOT};

const MAIN: &str = "main";
/// core가 받는 한 줄 상한(spec/03 5.1절)에서 요청의 나머지 몫 64KiB를 빼고 base64로 늘어나는 몫(4/3)을 덜어낸 크기.
pub const MAX_DROP_BYTES: u64 = ((16 * 1024 * 1024 - 64 * 1024) / 4 * 3) as u64;
/// 끌어 놓기 묶음을 쥐고 있는 시간. 화면은 놓자마자 읽는다(파일마다 저장을 기다리므로 넉넉히).
const BATCH_TTL: Duration = Duration::from_secs(5 * 60);
/// 쥐고 있는 묶음 수의 상한(읽지 않는 끌어 놓기 — 터미널 탭·탭 밖 — 가 쌓이지 않게).
const MAX_BATCHES: usize = 16;

/// 끌어 놓은 경로 하나. `real`은 부모 폴더의 심볼릭 링크만 풀고 마지막 이름은 그대로 둔 경로다 — 묶음에 든 것이 링크면
/// 링크 자신이 `real`이라, 링크를 따라간 결과는 그 링크가 가리키는 것이 같은 묶음에 들어 있을 때만 맞는다.
struct Entry {
    given: PathBuf,
    real: Option<PathBuf>,
    read: bool,
}

struct Batch {
    at: Instant,
    entries: Vec<Entry>,
}

#[derive(Default)]
pub struct Drops(Mutex<Vec<Batch>>);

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

fn outside(path: &Path) -> AppError {
    AppError::new(
        OUTSIDE_ROOT,
        format!("끌어 놓은 파일이 아니다: {}", path.display()),
    )
}

impl Drops {
    /// 새 끌어 놓기 묶음을 더한다.
    pub fn record(&self, paths: &[PathBuf]) {
        self.record_at(paths, Instant::now());
    }

    fn record_at(&self, paths: &[PathBuf], at: Instant) {
        let entries = paths
            .iter()
            .map(|p| Entry {
                given: p.clone(),
                real: resolve_parent(p),
                read: false,
            })
            .collect();
        let mut batches = self.0.lock().unwrap_or_else(|e| e.into_inner());
        batches.retain(|b| at.duration_since(b.at) < BATCH_TTL);
        batches.push(Batch { at, entries });
        let over = batches.len().saturating_sub(MAX_BATCHES);
        batches.drain(..over);
    }

    /// 그 경로의 읽기 권한을 쓴다(묶음 안 한 번). 돌려주는 것은 그 묶음의 경로들(링크를 따라간 결과를 대조한다).
    fn grant(&self, path: &Path, now: Instant) -> AppResult<Vec<PathBuf>> {
        let mut batches = self.0.lock().unwrap_or_else(|e| e.into_inner());
        batches.retain(|b| now.duration_since(b.at) < BATCH_TTL);
        let (i, j) = batches
            .iter()
            .enumerate()
            .find_map(|(i, b)| {
                b.entries
                    .iter()
                    .position(|e| !e.read && e.given == path)
                    .map(|j| (i, j))
            })
            .ok_or_else(|| outside(path))?;
        batches[i].entries[j].read = true;
        let reals = batches[i]
            .entries
            .iter()
            .filter_map(|e| e.real.clone())
            .collect();
        if batches[i].entries.iter().all(|e| e.read) {
            batches.remove(i);
        }
        Ok(reals)
    }

    /// 권한을 쓰고 바로 읽는다(시험용 — 명령은 읽기를 작업 스레드로 넘긴다).
    #[cfg(test)]
    fn read(&self, path: &Path, limit: u64) -> AppResult<Dropped> {
        let reals = self.grant(path, Instant::now())?;
        read_granted(path, &reals, limit)
    }
}

/// 링크를 따라가지 않고 연다. 마지막 이름이 링크면 실패한다.
fn open_nofollow(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// 묶음 경로(`reals`)에 드는 파일을 읽는다. 검사한 경로를 링크를 따라가지 않고 열어 그 핸들에서 종류·크기를 본다.
fn read_granted(path: &Path, reals: &[PathBuf], limit: u64) -> AppResult<Dropped> {
    let target = std::fs::canonicalize(path)?;
    if !reals.contains(&target) {
        return Err(outside(path));
    }
    let file = open_nofollow(&target)?;
    let meta = file.metadata()?;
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
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(too_large());
    }
    Ok(Dropped::File {
        data_base64: base64(&bytes),
    })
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
async fn drop_read(drops: State<'_, Drops>, path: PathBuf) -> AppResult<Dropped> {
    let reals = drops.grant(&path, Instant::now())?;
    tauri::async_runtime::spawn_blocking(move || read_granted(&path, &reals, MAX_DROP_BYTES))
        .await
        .map_err(|e| AppError::new(IO, e.to_string()))?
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

    // 잡는 결함: 화면(웹뷰)이 끌어 놓지 않은 아무 경로나 읽어 가거나, 한 번 놓은 파일을 몇 번이고 다시 읽거나,
    // 끌어 놓기가 겹치면 앞 묶음의 아직 안 읽은 파일이 거절되어 첨부가 빠진다.
    #[test]
    fn reads_each_dropped_path_once_even_when_drops_overlap() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(dir.path(), "a.txt", b"foobar");
        let b = write(dir.path(), "b.txt", b"b");
        let c = write(dir.path(), "c.txt", b"c");
        let drops = Drops::default();

        assert_eq!(
            kind(drops.read(&a, MAX_DROP_BYTES).unwrap_err()),
            OUTSIDE_ROOT
        );
        drops.record(std::slice::from_ref(&a));
        drops.record(std::slice::from_ref(&b));
        assert_eq!(
            drops.read(&a, MAX_DROP_BYTES).unwrap(),
            Dropped::File {
                data_base64: "Zm9vYmFy".into()
            }
        );
        assert_eq!(
            kind(drops.read(&a, MAX_DROP_BYTES).unwrap_err()),
            OUTSIDE_ROOT
        );
        assert!(drops.read(&b, MAX_DROP_BYTES).is_ok());
        assert_eq!(
            kind(drops.read(&c, MAX_DROP_BYTES).unwrap_err()),
            OUTSIDE_ROOT
        );
    }

    // 잡는 결함: 읽지 않는 끌어 놓기(터미널 탭·탭 밖)가 권한으로 계속 남아, 오래전에 놓은 경로를 나중에 읽어 간다.
    #[test]
    fn drops_expire() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(dir.path(), "a.txt", b"a");
        let drops = Drops::default();
        let start = Instant::now();
        drops.record_at(std::slice::from_ref(&a), start);

        assert!(drops.grant(&a, start + BATCH_TTL).is_err());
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

        assert_eq!(
            kind(drops.read(&to_secret, MAX_DROP_BYTES).unwrap_err()),
            OUTSIDE_ROOT
        );
        assert!(drops.read(&to_inner, MAX_DROP_BYTES).is_ok());
        assert_eq!(drops.read(&folder, MAX_DROP_BYTES).unwrap(), Dropped::Dir);
    }

    // 잡는 결함: 검사한 뒤 그 자리가 링크로 바뀌면 링크를 따라가 다른 파일을 읽는다(검사와 여는 파일이 다름).
    #[test]
    fn opening_does_not_follow_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let secret = write(dir.path(), "secret.txt", b"s");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&secret, &link).unwrap();

        assert!(open_nofollow(&link).is_err());
        assert!(open_nofollow(&secret).is_ok());
    }

    // 잡는 결함: core 한 줄 상한을 넘는 파일을 읽어 보내 core가 연결을 닫고 이 앱의 세션이 모두 떨어진다.
    #[test]
    fn refuses_files_over_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), "big.bin", &[7; 11]);
        let drops = Drops::default();
        drops.record(&[p.clone(), p.clone()]);

        assert!(drops.read(&p, 11).is_ok());
        let e = drops.read(&p, 10).unwrap_err();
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
