//! `fs_*` 명령: 파일 패널·편집기·검색 창의 파일 읽기·쓰기와 이름 찾기, 감시(계획 6절 D4.1).
//!
//! - 경로 제한은 없다(spec/03 14절, access.rs). 화면이 `fs_watch_set`으로 알린 워크스페이스 뿌리는 감시 대상과 이름 찾기
//!   범위다.
//! - 메인 웹뷰가 새 문서를 불러오면 앞 문서가 알린 뿌리·구독을 지우고 세대를 올린다(새 문서가 `fs_generation`으로 세대를
//!   받아 다시 알린다). 지난 세대의 `fs_watch_set`은 버린다.
//! - 디스크를 만지는 일은 작업 스레드에서 한다.

mod access;
mod find;
mod ops;
mod pieces;
mod watch;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ergane_platform::path;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, Runtime, webview::PageLoadEvent};

use crate::compare::Compared;
use crate::error::{AppError, AppResult, IO, NOT_FOUND};
use crate::platform::fs::join;
use crate::service::{Args, Client, Event, Sink, out, unknown};
use crate::watcher::Hub;

pub use crate::platform::fs::has_memory;
use access::Root;
pub use access::{Access, EXCLUDED, Op};
pub use find::Found;
pub use ops::{Entry, MAX_READ_BYTES, ReadResult};
use pieces::{Reading, Saving};

const MAIN: &str = "main";

#[derive(Debug, PartialEq, serde::Serialize)]
pub struct MovedEntry {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// 옮긴 것들. 도중에 멈췄으면 `failed`에 이유를 싣는다(앞서 옮긴 것은 그대로 옮겨져 있다).
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Moved {
    pub moved: Vec<MovedEntry>,
    pub failed: Option<String>,
}

struct Inner {
    access: Mutex<Access>,
    watcher: Hub,
    watch: watch::Watch,
    /// 쓰기의 버전 확인과 쓰기를 한 줄로 세운다(두 저장이 같은 버전을 보고 둘 다 쓰지 않게).
    writing: Mutex<()>,
    /// 화면이 조각으로 읽는 중인 파일과 조각으로 보내는 중인 저장.
    reading: Mutex<HashMap<u64, Reading>>,
    saving: Mutex<HashMap<u64, Saving>>,
    next: AtomicU64,
    /// 찾기 차례. 새 찾기가 오면 늘어 앞 찾기가 멈춘다.
    finding: AtomicU64,
}

#[derive(Clone)]
pub struct Fs(Arc<Inner>);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Fs {
    /// `settings`: core 설정 파일 경로(없으면 허용하지 않고 감시하지 않는다).
    pub fn new(settings: Option<PathBuf>) -> Self {
        Self::with_batch_limit(settings, watch::BATCH_LIMIT)
    }

    /// `limit`: 감시 묶음 하나에 쌓는 변경 수의 상한(넘치면 뿌리를 다시 읽으라고 알린다).
    pub(crate) fn with_batch_limit(settings: Option<PathBuf>, limit: usize) -> Self {
        let mut access = Access::default();
        access.set_settings(settings);
        let watcher = Hub::default();
        let fs = Self(Arc::new(Inner {
            access: Mutex::new(access),
            watch: watch::Watch::new(&watcher, limit),
            watcher,
            writing: Mutex::default(),
            reading: Mutex::default(),
            saving: Mutex::default(),
            next: AtomicU64::new(1),
            finding: AtomicU64::new(0),
        }));
        fs.retarget();
        fs
    }

    /// 이 파일 감시와 나눠 쓸 감시.
    pub fn watcher(&self) -> Hub {
        self.0.watcher.clone()
    }

    fn access(&self) -> std::sync::MutexGuard<'_, Access> {
        lock(&self.0.access)
    }

    /// 감시 대상을 허용 경로에 맞춘다.
    fn retarget(&self) {
        let targets = {
            let access = self.access();
            let mut t: Vec<watch::Target> = access
                .all_workspaces()
                .flat_map(|(ws, w)| {
                    let whole = |root: Root| watch::Target {
                        workspace: Some(ws.clone()),
                        root,
                        single: false,
                    };
                    let one = |p: &PathBuf| watch::Target::single(Some(ws.clone()), p);
                    // 뿌리 밖 항목이 폴더면 안까지 본다. 항목 자신이 생기고 없어지는 것은 `one`이 본다.
                    let dirs = w.items.iter().cloned().filter_map(Root::new);
                    w.roots
                        .iter()
                        .cloned()
                        .chain(dirs)
                        .map(whole)
                        .chain(w.items.iter().chain(&w.layout).map(one))
                        .collect::<Vec<_>>()
                })
                .collect();
            if let Some(settings) = access.settings() {
                t.push(watch::Target::single(None, settings));
            }
            t
        };
        self.0.watch.set_targets(targets);
    }

    pub fn generation(&self) -> u64 {
        self.access().generation()
    }

    /// 워크스페이스의 뿌리와 뿌리 밖 항목, 구성 파일을 알린다. 지난 세대(앞 문서)의 알리기는 `unavailable`로 버린다.
    pub fn watch_set(
        &self,
        generation: u64,
        workspace: &str,
        roots: Vec<PathBuf>,
        items: Vec<PathBuf>,
        layout: Option<PathBuf>,
    ) -> AppResult<()> {
        {
            let mut access = self.access();
            access.check_generation(generation)?;
            access.set_workspace(workspace, roots, items, layout)?;
        }
        self.retarget();
        Ok(())
    }

    pub fn subscribe(&self, sink: impl Fn(&Value) -> bool + Send + Sync + 'static) {
        self.0.watch.subscribe(sink);
    }

    pub fn page_loaded(&self) {
        self.access().clear();
        lock(&self.0.reading).clear();
        lock(&self.0.saving).clear();
        self.0.watch.clear_sinks();
        self.retarget();
    }

    fn check(&self, path: &std::path::Path, op: Op) -> AppResult<PathBuf> {
        self.access().check(path, op)
    }

    pub fn list(&self, dir: PathBuf) -> AppResult<Vec<Entry>> {
        self.check(&dir, Op::List)?;
        ops::list(&dir)
    }

    /// 파일의 글(큰 파일은 첫 조각). `force`면 큰 파일 확인 기준(`MAX_READ_BYTES`)을 넘어도 싣는다. `known`은 화면이 아는 버전이다.
    pub fn read(&self, path: PathBuf, force: bool, known: Option<&str>) -> AppResult<ReadResult> {
        let real = self.check(&path, Op::File)?;
        ops::read(&real, force, known)
    }

    /// 화면에 보낼 답. 조각이 남았으면 `more`에 `read_more`로 이어 읽을 번호를 싣는다.
    fn read_start(&self, path: PathBuf, force: bool, known: Option<&str>) -> AppResult<Value> {
        let mut result = self.read(path, force, known)?;
        let reading = result.reading.take();
        let mut value = serde_json::to_value(result)?;
        if let Some(reading) = reading {
            let id = self.0.next.fetch_add(1, Ordering::Relaxed);
            lock(&self.0.reading).insert(id, reading);
            value["more"] = json!(id);
        }
        Ok(value)
    }

    /// 다음 조각. 마지막 조각에는 `version`이 있다. `content`가 null이면 글이 아니다. 둘 다 읽기가 끝난 것이다.
    pub fn read_more(&self, id: u64) -> AppResult<Value> {
        let mut reading = lock(&self.0.reading)
            .remove(&id)
            .ok_or_else(|| AppError::new(NOT_FOUND, "읽던 파일이 없다"))?;
        let piece = reading.next()?;
        if piece.version.is_none() && piece.text.is_some() {
            lock(&self.0.reading).insert(id, reading);
        }
        Ok(json!({ "content": piece.text, "version": piece.version }))
    }

    pub fn write(&self, path: PathBuf, content: &str, expected: Option<&str>) -> AppResult<String> {
        self.put(path, &ops::Content::Text(content), expected)
    }

    fn put(
        &self,
        path: PathBuf,
        content: &ops::Content,
        expected: Option<&str>,
    ) -> AppResult<String> {
        let real = self.check(&path, Op::File)?;
        let _one = lock(&self.0.writing);
        ops::write(&real, content, expected)
    }

    /// 조각으로 저장하기를 시작한다. `write_more`로 조각을 차례로 보내고 `write_end`로 바꿔 넣는다. 그 전에는 원래 파일을 건드리지 않는다.
    pub fn write_start(&self) -> AppResult<u64> {
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.0.saving).insert(id, Saving::begin()?);
        Ok(id)
    }

    fn take_saving(&self, id: u64) -> AppResult<Saving> {
        lock(&self.0.saving)
            .remove(&id)
            .ok_or_else(|| AppError::new(NOT_FOUND, "보내던 저장이 없다"))
    }

    pub fn write_more(&self, id: u64, content: &str) -> AppResult<()> {
        // 실패하면 받던 것을 버린다.
        let mut saving = self.take_saving(id)?;
        saving.add(content)?;
        lock(&self.0.saving).insert(id, saving);
        Ok(())
    }

    pub fn write_end(&self, id: u64, path: PathBuf, expected: Option<&str>) -> AppResult<String> {
        let saving = self.take_saving(id)?;
        self.put(path, &ops::Content::Received(&saving), expected)
    }

    /// 조각으로 받은 두 글을 줄로 견준다(편집기의 충돌 비교). 줄이 너무 많아 메모리가 모자라면 `changes`가 null이다.
    pub fn compare(&self, old: u64, new: u64) -> AppResult<Value> {
        let (old, new) = (self.take_saving(old)?, self.take_saving(new)?);
        let done = Compared::new(old.into_content()?, new.into_content()?);
        Ok(json!({ "changes": done.map(|c| c.script()) }))
    }

    /// 읽거나 보내다 그만둔다.
    pub fn drop_pieces(&self, id: u64) {
        lock(&self.0.reading).remove(&id);
        lock(&self.0.saving).remove(&id);
    }

    pub fn create(&self, path: PathBuf, is_dir: bool) -> AppResult<()> {
        let real = self.check(&path, Op::Entry)?;
        ops::create(&real, is_dir)
    }

    pub fn rename(&self, from: PathBuf, to: PathBuf) -> AppResult<()> {
        let real_from = self.check(&from, Op::Entry)?;
        self.access().reject_root(&real_from)?;
        let real_to = self.check(&to, Op::Entry)?;
        ops::rename(&real_from, &real_to)
    }

    /// 항목들을 폴더로 복사한다(파일 트리에 놓기). 받을 폴더와 받을 이름은 항목 만들기와 같은 허용을 본다.
    pub fn copy_into(
        &self,
        sources: Vec<PathBuf>,
        dir: PathBuf,
        replace: bool,
    ) -> AppResult<Vec<PathBuf>> {
        let real_dir = self.check(&dir, Op::Entry)?;
        let mut real = Vec::with_capacity(sources.len());
        for source in &sources {
            real.push(self.check(source, Op::Entry)?);
            if let Some(name) = source.file_name() {
                self.check(&real_dir.join(name), Op::Entry)?;
            }
        }
        // 화면이 넘긴 폴더 기준 경로로 돌려준다(실제 경로로 풀면 `/private/var`처럼 화면의 트리 경로와 어긋난다).
        let done = ops::copy_into(&real, &real_dir, replace)?;
        Ok(done
            .iter()
            .filter_map(|p| p.file_name())
            .map(|name| join(&dir, name))
            .collect())
    }

    /// 항목들을 폴더로 옮긴다(파일 트리 줄을 트리에 놓기). 뿌리는 옮기지 않는다.
    pub fn move_into(
        &self,
        sources: Vec<PathBuf>,
        dir: PathBuf,
        replace: bool,
    ) -> AppResult<Moved> {
        let real_dir = path::real(&self.check(&dir, Op::Entry)?)?;
        let mut real = Vec::with_capacity(sources.len());
        for source in &sources {
            let from = self.check(source, Op::Entry)?;
            self.access().reject_root(&from)?;
            // 바꾸기로 치울 자리도 뿌리면 안 된다.
            if let Some(name) = from.file_name() {
                self.access().reject_root(&real_dir.join(name))?;
            }
            real.push(from);
        }
        let (done, failed) = ops::move_into(&real, &real_dir, replace)?;
        // 화면이 넘긴 경로로 돌려준다(copy_into와 같다).
        let moved = done
            .iter()
            .filter_map(|from| {
                let i = real.iter().position(|r| r == from)?;
                Some(MovedEntry {
                    from: sources[i].clone(),
                    to: join(&dir, from.file_name()?),
                })
            })
            .collect();
        Ok(Moved {
            moved,
            failed: failed.map(|e| e.message),
        })
    }

    pub fn trash(&self, path: PathBuf) -> AppResult<()> {
        let real = self.check(&path, Op::Entry)?;
        self.access().reject_root(&real)?;
        ops::trash(&real)
    }

    /// 파일 크기(바이트). 새 세션 화면의 파일 이름표가 쓴다.
    pub fn size(&self, path: PathBuf) -> AppResult<u64> {
        let real = self.check(&path, Op::File)?;
        Ok(std::fs::metadata(real)?.len())
    }

    pub fn reveal(&self, path: PathBuf) -> AppResult<()> {
        // 아직 만들어지지 않은 기억 폴더는 있는 가장 가까운 위 폴더를 연다.
        let path = self
            .access()
            .nearest_existing_in_core_home(&path)
            .unwrap_or(path);
        let real = self.check(&path, Op::Reveal)?;
        ops::reveal(&real)
    }

    /// 도는 찾기를 멈춘다(검색을 지웠거나 창을 닫았다). 도는 것이 없으면 아무 일도 없다.
    pub fn cancel_find(&self) {
        self.0.finding.fetch_add(1, Ordering::SeqCst);
    }

    pub fn find(&self, workspace: &str, query: &str, limit: usize) -> AppResult<Vec<Found>> {
        let me = self.0.finding.fetch_add(1, Ordering::SeqCst) + 1;
        let w = self.access().workspace(workspace)?;
        let (dirs, files): (Vec<_>, Vec<_>) = w.items.into_iter().partition(|p| p.is_dir());
        let mut roots = w.roots;
        roots.extend(dirs.into_iter().filter_map(Root::new));
        find::find(&roots, &files, query, limit, &|| {
            self.0.finding.load(Ordering::SeqCst) != me
        })
    }
}

/// 바이트 연결(`remote::server`)이 파일을 열 자리. 화면의 파일 명령과 같은 판정이다.
pub fn resolve(path: &std::path::Path, op: Op) -> AppResult<PathBuf> {
    Access::default().check(path, op)
}

/// 작업 스레드에서 돌린다.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::external(IO, e.to_string()))?
}

async fn fs_list(fs: &Fs, dir: PathBuf) -> AppResult<Vec<Entry>> {
    let fs = fs.clone();
    blocking(move || fs.list(dir)).await
}

async fn fs_read(
    fs: &Fs,
    path: PathBuf,
    force: Option<bool>,
    known: Option<String>,
) -> AppResult<Value> {
    let fs = fs.clone();
    blocking(move || fs.read_start(path, force.unwrap_or(false), known.as_deref())).await
}

async fn fs_read_more(fs: &Fs, id: u64) -> AppResult<Value> {
    let fs = fs.clone();
    blocking(move || fs.read_more(id)).await
}

/// macOS의 SF Mono 글꼴 파일. 이름으로는 웹뷰에서 찾을 수 없게 숨겨져 있어, 파일을 읽어 웹 글꼴로 건다
/// (터미널·편집기 기본 글꼴). 정해진 이 경로 하나만 읽는다.
const SF_MONO: &str = "/System/Library/Fonts/SFNSMono.ttf";
const SF_MONO_LIMIT: u64 = 8 * 1024 * 1024;

async fn fs_system_mono_font() -> AppResult<String> {
    blocking(|| {
        use base64::Engine;
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(SF_MONO)?
            .take(SF_MONO_LIMIT)
            .read_to_end(&mut bytes)?;
        Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
    })
    .await
}

async fn fs_write(
    fs: &Fs,
    path: PathBuf,
    content: String,
    expected_version: Option<String>,
) -> AppResult<Value> {
    let fs = fs.clone();
    let version = blocking(move || fs.write(path, &content, expected_version.as_deref())).await?;
    Ok(json!({ "version": version }))
}

async fn fs_write_start(fs: &Fs) -> AppResult<u64> {
    let fs = fs.clone();
    blocking(move || fs.write_start()).await
}

async fn fs_write_more(fs: &Fs, id: u64, content: String) -> AppResult<()> {
    let fs = fs.clone();
    blocking(move || fs.write_more(id, &content)).await
}

async fn fs_write_end(
    fs: &Fs,
    id: u64,
    path: PathBuf,
    expected_version: Option<String>,
) -> AppResult<Value> {
    let fs = fs.clone();
    let version = blocking(move || fs.write_end(id, path, expected_version.as_deref())).await?;
    Ok(json!({ "version": version }))
}

async fn fs_create(fs: &Fs, path: PathBuf, is_dir: bool) -> AppResult<()> {
    let fs = fs.clone();
    blocking(move || fs.create(path, is_dir)).await
}

async fn fs_rename(fs: &Fs, from: PathBuf, to: PathBuf) -> AppResult<()> {
    let fs = fs.clone();
    blocking(move || fs.rename(from, to)).await
}

async fn fs_copy(
    fs: &Fs,
    sources: Vec<PathBuf>,
    dir: PathBuf,
    replace: bool,
) -> AppResult<Vec<PathBuf>> {
    let fs = fs.clone();
    blocking(move || fs.copy_into(sources, dir, replace)).await
}

async fn fs_move(fs: &Fs, sources: Vec<PathBuf>, dir: PathBuf, replace: bool) -> AppResult<Moved> {
    let fs = fs.clone();
    blocking(move || fs.move_into(sources, dir, replace)).await
}

async fn fs_trash(fs: &Fs, path: PathBuf) -> AppResult<()> {
    let fs = fs.clone();
    blocking(move || fs.trash(path)).await
}

async fn fs_size(fs: &Fs, path: PathBuf) -> AppResult<u64> {
    let fs = fs.clone();
    blocking(move || fs.size(path)).await
}

/// 폴더의 실제 경로(심볼릭 링크를 푼 것). 워크스페이스 HTML 뷰어가 돌려주는 실제 경로를 등록한 뿌리 기준 경로로 되돌리는 데 쓴다.
async fn fs_real_path(path: PathBuf) -> AppResult<PathBuf> {
    blocking(move || Ok(path::real(&path)?)).await
}

async fn fs_reveal(fs: &Fs, path: PathBuf) -> AppResult<()> {
    let fs = fs.clone();
    blocking(move || fs.reveal(path)).await
}

async fn fs_find(
    fs: &Fs,
    workspace_path: String,
    query: String,
    limit: usize,
) -> AppResult<Vec<Found>> {
    let fs = fs.clone();
    blocking(move || fs.find(&workspace_path, &query, limit)).await
}

fn fs_generation(fs: &Fs) -> u64 {
    fs.generation()
}

async fn fs_watch_set(
    fs: &Fs,
    generation: u64,
    workspace_path: String,
    roots: Vec<PathBuf>,
    items: Vec<PathBuf>,
    layout: Option<PathBuf>,
) -> AppResult<()> {
    let fs = fs.clone();
    blocking(move || fs.watch_set(generation, &workspace_path, roots, items, layout)).await
}

/// 명령 하나를 돌린다(`service::run`이 부른다).
pub async fn run(
    fs: &Fs,
    command: &str,
    a: Args,
    sink: impl Fn() -> AppResult<Sink>,
) -> AppResult<Value> {
    match command {
        "fs_list" => out(fs_list(fs, a.get("dir")?).await),
        "fs_read" => fs_read(fs, a.get("path")?, a.get("force")?, a.get("known")?).await,
        "fs_read_more" => fs_read_more(fs, a.get("id")?).await,
        "fs_drives" => out(blocking(|| Ok(crate::platform::fs::drives())).await),
        "fs_fits" => out(Ok(ops::fits(a.get("size")?))),
        "fs_pieces_drop" => {
            fs.drop_pieces(a.get("id")?);
            Ok(Value::Null)
        }
        "fs_system_mono_font" => out(fs_system_mono_font().await),
        "fs_write" => out(fs_write(
            fs,
            a.get("path")?,
            a.get("content")?,
            a.get("expectedVersion")?,
        )
        .await),
        "fs_write_start" => out(fs_write_start(fs).await),
        "fs_write_more" => out(fs_write_more(fs, a.get("id")?, a.get("content")?).await),
        "fs_write_end" => {
            fs_write_end(fs, a.get("id")?, a.get("path")?, a.get("expectedVersion")?).await
        }
        "fs_compare" => {
            let (fs, old, new) = (fs.clone(), a.get("old")?, a.get("new")?);
            blocking(move || fs.compare(old, new)).await
        }
        "fs_create" => out(fs_create(fs, a.get("path")?, a.get("isDir")?).await),
        "fs_rename" => out(fs_rename(fs, a.get("from")?, a.get("to")?).await),
        "fs_copy" => out(fs_copy(fs, a.get("sources")?, a.get("dir")?, a.get("replace")?).await),
        "fs_move" => out(fs_move(fs, a.get("sources")?, a.get("dir")?, a.get("replace")?).await),
        "fs_trash" => out(fs_trash(fs, a.get("path")?).await),
        "fs_size" => out(fs_size(fs, a.get("path")?).await),
        "fs_real_path" => out(fs_real_path(a.get("path")?).await),
        "fs_reveal" => out(fs_reveal(fs, a.get("path")?).await),
        "fs_find" => out(fs_find(
            fs,
            a.get("workspacePath")?,
            a.get("query")?,
            a.get("limit")?,
        )
        .await),
        "fs_find_cancel" => {
            fs.cancel_find();
            Ok(Value::Null)
        }
        "fs_generation" => out(Ok(fs_generation(fs))),
        "fs_watch_set" => out(fs_watch_set(
            fs,
            a.get("generation")?,
            a.get("workspacePath")?,
            a.get("roots")?,
            a.get::<Option<_>>("itemPaths")?.unwrap_or_default(),
            a.get("layoutPath")?,
        )
        .await),
        "fs_subscribe" => {
            let sink = sink()?;
            fs.subscribe(move |msg| sink(Event::Json(msg.clone())));
            Ok(Value::Null)
        }
        _ => Err(unknown(command)),
    }
}

/// 메인 웹뷰가 새 문서를 불러오면 앞 문서가 알린 것을 지운다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    let plugin = tauri::plugin::Builder::<R>::new("ergane-fs")
        .on_page_load(|webview, payload| {
            if webview.label() == MAIN && payload.event() == PageLoadEvent::Started {
                webview.state::<Client>().fs.page_loaded();
            }
        })
        .build();
    if let Err(e) = app.plugin(plugin) {
        tracing::warn!("파일 모듈의 페이지 로드 훅을 걸지 못했다: {e}");
    }
    Ok(())
}

/// 앱이 끝날 때 한 번 부른다.
pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}
