//! `drop_*` 명령: 메인 창에 끌어 놓은 파일을 읽는다(세션 탭이 core `attachment.save`로 저장하고 돌려받은 경로를 입력에 넣는다).
//!
//! 웹뷰는 아무 경로나 읽을 수 없어야 한다. 그래서 백엔드가 메인 웹뷰의 끌어 놓기마다 묶음(id·경로 집합)을 만들어 화면에
//! `drop:dropped { batch, paths, position }`으로 알리고, 읽기는 묶음 id와 경로를 함께 받아 승인한다. 끌어 놓기는 메인 웹뷰
//! (label main)의 웹뷰 이벤트 한 곳에서만 받는다(init의 주석 — 브라우저 탭 같은 다른 웹뷰의 끌어 놓기는 받지 않는다).
//! 메인 웹뷰가 새 문서를 불러오면 앞 문서의 묶음(접수한 것 포함)을 모두 회수한다.
//! - 세션 탭만 그 묶음을 첨부로 접수한다(`drop_accept`). 접수하지 않은 묶음(터미널 탭·탭 밖에 놓음)은 읽을 수 없고, 5분이
//!   지나거나 접수 안 된 묶음이 16개를 넘으면 오래된 것부터 버린다. 접수한 묶음은 완료(`drop_done`)까지 남는다.
//! - 묶음 안 경로마다 한 번 읽는다(같은 경로가 두 번 와도 한 번). 묶음 밖 경로, 심볼릭 링크를 따라간 결과가 묶음 밖인 것은
//!   `outside-root`로 거절한다.
//! - 확인한 파일을 링크를 따라가지 않고 막히지 않게(O_NOFOLLOW·O_NONBLOCK) 열고, 그 핸들에서 일반 파일·폴더만 받는다(FIFO 등은
//!   거절 — 열기나 읽기가 영영 멈추지 않게). 폴더는 읽지 않고 `{ kind: 'dir' }`로 답한다.
//! - 파일은 조각(4MiB)씩 읽는다(크기 상한 없음 — 화면이 조각마다 core `attachment.save`로 이어 보낸다). 첫 읽기가 권한을 쓰고
//!   연 핸들에서 남은 것이 있으면 그 핸들을 묶음에 쥐어 두고, 같은 경로의 다음 읽기는 그 핸들에서 이어 읽는다(`more`).
//! - 읽기는 작업 스레드에서 한다.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;
use tauri::{
    AppHandle, DragDropEvent, Emitter, Manager, PhysicalPosition, Runtime, State, WebviewEvent,
    ipc::Invoke, webview::PageLoadEvent,
};

use crate::error::{AppError, AppResult, IO, OUTSIDE_ROOT};

const MAIN: &str = "main";
/// 화면에 알리는 끌어 놓기 이벤트.
pub const DROPPED_EVENT: &str = "drop:dropped";
/// 한 번에 읽는 조각 크기. base64로 늘어도 core 한 줄 상한(16MiB)에 넉넉히 든다.
pub const PART_BYTES: u64 = 4 * 1024 * 1024;
/// 접수되지 않은 묶음을 쥐고 있는 시간. 세션 탭은 받자마자 접수한다.
const PENDING_TTL: Duration = Duration::from_secs(5 * 60);
/// 접수되지 않은 묶음 수의 상한(터미널 탭·탭 밖에 놓은 묶음이 쌓이지 않게).
const MAX_PENDING: usize = 16;

struct Batch {
    id: u64,
    at: Instant,
    accepted: bool,
    /// 부모 폴더의 심볼릭 링크만 풀고 마지막 이름은 그대로 둔 경로들 — 묶음에 든 것이 링크면 링크 자신이 들어 있어, 링크를
    /// 따라간 결과는 그 링크가 가리키는 것이 같은 묶음에 들어 있을 때만 맞는다.
    reals: Vec<PathBuf>,
    /// 아직 읽지 않은 경로.
    unread: HashSet<PathBuf>,
    /// 읽기 시작해 남은 것이 있는 파일의 핸들(다음 조각을 여기서 이어 읽는다).
    open: HashMap<PathBuf, std::fs::File>,
}

#[derive(Default)]
struct Inner {
    next: u64,
    batches: Vec<Batch>,
    /// 메인 웹뷰의 끌어 놓기 이벤트에 붙었는가.
    listening: bool,
}

#[derive(Default)]
pub struct Drops(Mutex<Inner>);

impl Drops {
    /// `init`이 메인 웹뷰를 찾아 끌어 놓기 이벤트에 붙었는가. 메인 창을 만들기 전에 `init`이 돌면 거짓이다.
    pub fn listening(&self) -> bool {
        self.0.lock().unwrap().listening
    }
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Dropped {
    #[serde(rename_all = "camelCase")]
    File {
        data_base64: String,
        /// 남은 조각이 있다(같은 경로로 다시 읽는다).
        more: bool,
    },
    Dir,
}

/// 다음 조각을 읽을 곳: 처음이면 권한을 쓴 묶음 경로들(열어 검사한다), 이어 읽기면 쥐어 둔 핸들.
enum Source {
    Fresh(Vec<PathBuf>),
    Open(std::fs::File),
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

fn no_batch(batch: u64) -> AppError {
    AppError::new(OUTSIDE_ROOT, format!("끌어 놓기 묶음 {batch}이 없다"))
}

impl Inner {
    /// 접수되지 않은 묶음 중 오래된 것과 넘치는 것을 버린다.
    fn prune(&mut self, now: Instant) {
        self.batches
            .retain(|b| b.accepted || now.duration_since(b.at) < PENDING_TTL);
        let pending = self.batches.iter().filter(|b| !b.accepted).count();
        let mut over = pending.saturating_sub(MAX_PENDING);
        self.batches.retain(|b| {
            if over > 0 && !b.accepted {
                over -= 1;
                return false;
            }
            true
        });
    }
}

impl Drops {
    /// 새 끌어 놓기 묶음을 만들고 그 id를 돌려준다.
    pub fn record(&self, paths: &[PathBuf]) -> u64 {
        self.record_at(paths, Instant::now())
    }

    fn record_at(&self, paths: &[PathBuf], now: Instant) -> u64 {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        inner.next += 1;
        let id = inner.next;
        inner.batches.push(Batch {
            id,
            at: now,
            accepted: false,
            reals: paths.iter().filter_map(|p| resolve_parent(p)).collect(),
            unread: paths.iter().cloned().collect(),
            open: HashMap::new(),
        });
        id
    }

    /// 첨부로 접수한다. 그 뒤로는 완료까지 버리지 않는다.
    pub fn accept(&self, batch: u64) -> AppResult<()> {
        self.accept_at(batch, Instant::now())
    }

    fn accept_at(&self, batch: u64, now: Instant) -> AppResult<()> {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.prune(now);
        let b = inner
            .batches
            .iter_mut()
            .find(|b| b.id == batch)
            .ok_or_else(|| no_batch(batch))?;
        b.accepted = true;
        Ok(())
    }

    /// 메인 웹뷰가 새 문서를 불러오기 시작했다. 앞 문서의 묶음은 그 문서가 끝내지 못하므로 모두 회수한다.
    pub fn page_loaded(&self) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .batches
            .clear();
    }

    /// 묶음을 끝낸다(다 읽었거나 그만둠).
    pub fn done(&self, batch: u64) {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.batches.retain(|b| b.id != batch);
    }

    /// 접수한 묶음에서 그 경로의 다음 조각을 읽을 곳을 꺼낸다. 이어 읽는 핸들이 있으면 그것을, 없으면 읽기 권한을 쓴다(한 번).
    /// 권한이면 그 묶음의 경로들을 준다(링크를 따라간 결과를 대조한다).
    fn take(&self, batch: u64, path: &Path) -> AppResult<Source> {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let b = inner
            .batches
            .iter_mut()
            .find(|b| b.id == batch && b.accepted)
            .ok_or_else(|| no_batch(batch))?;
        if let Some(f) = b.open.remove(path) {
            return Ok(Source::Open(f));
        }
        if !b.unread.remove(path) {
            return Err(outside(path));
        }
        Ok(Source::Fresh(b.reals.clone()))
    }

    /// 남은 것이 있는 핸들을 쥐어 둔다. 그사이 묶음이 끝났으면 버린다.
    fn keep(&self, batch: u64, path: PathBuf, file: std::fs::File) {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = inner.batches.iter_mut().find(|b| b.id == batch) {
            b.open.insert(path, file);
        }
    }

    /// 다음 조각을 바로 읽는다(시험용 — 명령은 읽기를 작업 스레드로 넘긴다).
    #[cfg(test)]
    fn read(&self, batch: u64, path: &Path, part: u64) -> AppResult<Dropped> {
        let src = self.take(batch, path)?;
        let (dropped, rest) = read_from(src, path, part)?;
        if let Some(f) = rest {
            self.keep(batch, path.to_path_buf(), f);
        }
        Ok(dropped)
    }
}

/// 다음 조각을 읽는다. 남은 것이 있으면 이어 읽을 핸들도 돌려준다.
fn read_from(src: Source, path: &Path, part: u64) -> AppResult<(Dropped, Option<std::fs::File>)> {
    let file = match src {
        Source::Open(f) => f,
        Source::Fresh(reals) => match open_granted(path, &reals)? {
            Some(f) => f,
            None => return Ok((Dropped::Dir, None)),
        },
    };
    let mut bytes = Vec::new();
    let mut file = file;
    (&mut file).take(part).read_to_end(&mut bytes)?;
    // 조각을 꽉 채웠으면 남은 것이 있을 수 있다(딱 나누어떨어지면 다음 조각이 비어 끝난다).
    let more = bytes.len() as u64 == part;
    Ok((
        Dropped::File {
            data_base64: base64(&bytes),
            more,
        },
        more.then_some(file),
    ))
}

/// 링크를 따라가지 않고, 막히지 않게 연다. 마지막 이름이 링크면 실패하고, FIFO를 열어도 기다리지 않는다.
fn open_checked(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

/// 묶음 경로(`reals`)에 드는 파일을 연다. 검사한 경로를 열어 그 핸들에서 종류를 본다. 폴더면 `None`.
fn open_granted(path: &Path, reals: &[PathBuf]) -> AppResult<Option<std::fs::File>> {
    let target = std::fs::canonicalize(path)?;
    if !reals.contains(&target) {
        return Err(outside(path));
    }
    let file = open_checked(&target)?;
    let meta = file.metadata()?;
    if meta.is_dir() {
        return Ok(None);
    }
    if !meta.is_file() {
        return Err(AppError::invalid(format!(
            "일반 파일이 아니다: {}",
            path.display()
        )));
    }
    Ok(Some(file))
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
fn drop_accept(drops: State<'_, Drops>, batch: u64) -> AppResult<()> {
    drops.accept(batch)
}

#[tauri::command]
async fn drop_read(drops: State<'_, Drops>, batch: u64, path: PathBuf) -> AppResult<Dropped> {
    let src = drops.take(batch, &path)?;
    let p = path.clone();
    let (dropped, rest) =
        tauri::async_runtime::spawn_blocking(move || read_from(src, &p, PART_BYTES))
            .await
            .map_err(|e| AppError::new(IO, e.to_string()))??;
    if let Some(f) = rest {
        drops.keep(batch, path, f);
    }
    Ok(dropped)
}

#[tauri::command]
fn drop_done(drops: State<'_, Drops>, batch: u64) {
    drops.done(batch);
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![drop_accept, drop_read, drop_done]
}

fn dropped<R: Runtime>(app: &AppHandle<R>, paths: &[PathBuf], position: &PhysicalPosition<f64>) {
    let batch = app.state::<Drops>().record(paths);
    let payload =
        json!({ "batch": batch, "paths": paths, "position": { "x": position.x, "y": position.y } });
    if let Err(e) = app.emit_to(MAIN, DROPPED_EVENT, payload) {
        tracing::warn!("끌어 놓기를 화면에 알리지 못했다: {e}");
    }
}

/// 메인 웹뷰의 끌어 놓기를 묶음으로 기록하고 화면에 알린다. 메인 웹뷰가 새 문서를 불러오면 묶음을 회수한다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Drops::default());
    let plugin = tauri::plugin::Builder::<R>::new("agentbridge-drop")
        .on_page_load(|webview, payload| {
            if webview.label() == MAIN && payload.event() == PageLoadEvent::Started {
                webview.state::<Drops>().page_loaded();
            }
        })
        .build();
    if let Err(e) = app.plugin(plugin) {
        tracing::warn!("끌어 놓기의 페이지 로드 훅을 걸지 못했다: {e}");
    }
    // 이 앱은 tauri `unstable`을 켜서 메인 웹뷰도 창의 자식(WindowChild)이고, 그 끌어 놓기는 웹뷰 이벤트로만 온다
    // (tauri-runtime-wry 2.14 lib.rs 4321·4595줄). 창 이벤트로는 오지 않으므로 여기 한 곳에서만 받는다.
    if let Some(webview) = app.get_webview(MAIN) {
        webview.state::<Drops>().0.lock().unwrap().listening = true;
        let handle = app.clone();
        webview.on_webview_event(move |event| {
            if let WebviewEvent::DragDrop(DragDropEvent::Drop { paths, position }) = event {
                dropped(&handle, paths, position);
            }
        });
    } else {
        tracing::warn!("메인 웹뷰가 없어 끌어 놓기를 받지 못한다");
    }
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::INVALID;

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn kind(e: AppError) -> String {
        e.kind
    }

    /// 묶음을 만들고 접수한다(세션 탭이 받은 끌어 놓기).
    fn accepted(drops: &Drops, paths: &[PathBuf]) -> u64 {
        let id = drops.record(paths);
        drops.accept(id).unwrap();
        id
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

    // 잡는 결함: 터미널 탭·탭 밖에 놓은(첨부로 접수하지 않은) 파일을 읽거나, 경로만으로 다른 묶음의 권한을 쓰거나, 한 묶음에
    // 같은 경로가 두 번 오면 두 번 읽는다.
    #[test]
    fn reads_only_accepted_batches_once_per_path() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(dir.path(), "a.txt", b"foobar");
        let b = write(dir.path(), "b.txt", b"b");
        let drops = Drops::default();

        let not_accepted = drops.record(std::slice::from_ref(&a));
        assert_eq!(
            kind(drops.read(not_accepted, &a, PART_BYTES).unwrap_err()),
            OUTSIDE_ROOT
        );
        let first = accepted(&drops, &[a.clone(), a.clone()]);
        let second = accepted(&drops, std::slice::from_ref(&b));
        assert_eq!(
            kind(drops.read(second, &a, PART_BYTES).unwrap_err()),
            OUTSIDE_ROOT
        );
        assert_eq!(
            drops.read(first, &a, PART_BYTES).unwrap(),
            Dropped::File {
                data_base64: "Zm9vYmFy".into(),
                more: false
            }
        );
        assert_eq!(
            kind(drops.read(first, &a, PART_BYTES).unwrap_err()),
            OUTSIDE_ROOT
        );
        assert!(drops.read(second, &b, PART_BYTES).is_ok());
    }

    // 잡는 결함: 처리 중인(접수한) 끌어 놓기가 5분·묶음 수 상한에 걸려 남은 파일이 거절되거나, 접수 안 된 묶음이 쌓인다.
    #[test]
    fn accepted_batches_stay_until_done_and_pending_ones_are_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(dir.path(), "a.txt", b"a");
        let drops = Drops::default();
        let start = Instant::now();
        let kept = drops.record_at(std::slice::from_ref(&a), start);
        drops.accept_at(kept, start).unwrap();
        let stale = drops.record_at(&[dir.path().join("x")], start);
        let later = start + PENDING_TTL;
        assert!(drops.accept_at(stale, later).is_err());
        for i in 0..=MAX_PENDING {
            drops.record_at(&[dir.path().join(format!("p{i}"))], later);
        }
        assert!(drops.accept_at(stale + 1, later).is_err());
        assert!(drops.accept_at(stale + 2, later).is_ok());

        assert!(drops.read(kept, &a, PART_BYTES).is_ok());
        drops.done(kept);
        assert!(drops.accept(kept).is_err());
    }

    // 잡는 결함: 같은 파일을 빠르게 두 번 놓으면 두 번째 끌어 놓기가 앞 것과 합쳐져 사라진다.
    #[test]
    fn dropping_the_same_file_twice_makes_two_batches() {
        let drops = Drops::default();
        let p = vec![PathBuf::from("/tmp/a")];
        assert_ne!(drops.record(&p), drops.record(&p));
    }

    // 잡는 결함: 접수한 뒤 메인 웹뷰를 다시 불러오면 drop_done이 오지 않아 그 묶음(읽기 권한)이 앱이 끝날 때까지 남는다.
    #[test]
    fn a_new_document_takes_back_the_batches_of_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(dir.path(), "a.txt", b"a");
        let drops = Drops::default();
        let kept = accepted(&drops, std::slice::from_ref(&a));
        let pending = drops.record(std::slice::from_ref(&a));
        drops.page_loaded();

        assert_eq!(
            kind(drops.read(kept, &a, PART_BYTES).unwrap_err()),
            OUTSIDE_ROOT
        );
        assert!(drops.accept(pending).is_err());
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
        let id = accepted(
            &drops,
            &[
                to_secret.clone(),
                to_inner.clone(),
                inner.clone(),
                folder.clone(),
            ],
        );

        assert_eq!(
            kind(drops.read(id, &to_secret, PART_BYTES).unwrap_err()),
            OUTSIDE_ROOT
        );
        assert!(drops.read(id, &to_inner, PART_BYTES).is_ok());
        assert_eq!(drops.read(id, &folder, PART_BYTES).unwrap(), Dropped::Dir);
    }

    // 잡는 결함: 검사한 뒤 그 자리가 링크로 바뀌면 링크를 따라가 다른 파일을 읽거나, FIFO를 놓으면 열기에서 영영 멈춰 작업 스레드를
    // 잡아 둔다.
    #[test]
    fn opening_does_not_follow_links_or_block_on_fifos() {
        let dir = tempfile::tempdir().unwrap();
        let secret = write(dir.path(), "secret.txt", b"s");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        assert!(open_checked(&link).is_err());

        let fifo = dir.path().join("fifo");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let drops = Drops::default();
        let id = accepted(&drops, std::slice::from_ref(&fifo));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(drops.read(id, &fifo, PART_BYTES).map_err(|e| e.kind));
        });
        let got = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("FIFO 읽기가 멈췄다");
        assert_eq!(got, Err(INVALID.to_string()));
    }

    // 잡는 결함: 조각 크기를 넘는 파일을 거절하거나, 이어 읽기가 처음부터 다시 읽거나 조각을 건너뛰거나, 끝을 알리지 않거나,
    // 다 읽은 뒤에도 같은 경로를 또 읽게 한다(권한은 경로당 한 번).
    // 기대값 출처: 모듈 머리 주석(조각 읽기), 바이트는 손으로 쓴 값.
    #[test]
    fn reads_large_files_in_parts_through_one_grant() {
        let dir = tempfile::tempdir().unwrap();
        let big = write(dir.path(), "big.bin", b"abcdefg");
        let drops = Drops::default();
        let id = accepted(&drops, std::slice::from_ref(&big));

        let mut got = vec![];
        loop {
            match drops.read(id, &big, 3).unwrap() {
                Dropped::File { data_base64, more } => {
                    got.push(data_base64);
                    if !more {
                        break;
                    }
                }
                Dropped::Dir => panic!("파일이다"),
            }
        }
        assert_eq!(got, [base64(b"abc"), base64(b"def"), base64(b"g")]);
        assert_eq!(kind(drops.read(id, &big, 3).unwrap_err()), OUTSIDE_ROOT);
    }

    // 잡는 결함: 끌어 놓기를 받는 자리가 런타임의 전달 경로와 어긋나 메인 창 파일 드롭이 하나도 오지 않는다. 이 앱은 tauri의
    // `unstable` 기능을 켜고(Cargo.toml), 그러면 tauri-runtime-wry 2.14가 창의 웹뷰도 WindowChild로 만들어(lib.rs 4321줄)
    // 그 끌어 놓기를 WebviewEvent::DragDrop으로만 보낸다(lib.rs 4595줄 — 창 이벤트는 WindowContent일 때만). 그래서 메인 웹뷰의
    // 웹뷰 이벤트 한 곳에서만 받는다. 기능을 바꾸면 이 시험이 받는 자리를 다시 보게 한다.
    #[test]
    fn drops_are_taken_from_the_main_webview_event_because_unstable_is_on() {
        let cargo = include_str!("../../Cargo.toml");
        let tauri_line = cargo.lines().find(|l| l.starts_with("tauri = ")).unwrap();
        assert!(tauri_line.contains("\"unstable\""), "{tauri_line}");
        let source = include_str!("mod.rs");
        let init =
            &source[source.find("pub fn init<").unwrap()..source.find("pub fn on_exit<").unwrap()];
        assert!(init.contains("get_webview(MAIN)") && init.contains("WebviewEvent::DragDrop"));
        assert!(!init.contains("WindowEvent::DragDrop"));
    }

    // 잡는 결함: 브라우저 탭 웹뷰(원격 페이지)가 끌어 놓은 파일을 읽어 간다(계획 4.5절의 명령 경계).
    #[test]
    fn only_the_main_webview_can_read_drops() {
        use tauri::ipc::{CallbackFn, InvokeBody};
        use tauri::test::{INVOKE_KEY, mock_builder, mock_context, noop_assets};
        use tauri::webview::InvokeRequest;

        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), "a.txt", b"foo");
        let drops = Drops::default();
        let id = accepted(&drops, std::slice::from_ref(&p));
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
                    body: InvokeBody::Json(json!({ "batch": id, "path": p })),
                    headers: Default::default(),
                    invoke_key: INVOKE_KEY.to_string(),
                },
            )
            .map(|r| r.deserialize::<serde_json::Value>().unwrap())
        };

        assert!(invoke("browser-1").is_err());
        assert_eq!(
            invoke("main").unwrap(),
            json!({ "kind": "file", "dataBase64": "Zm9v", "more": false })
        );
    }
}
