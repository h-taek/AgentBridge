//! 다른 기기의 앱에 이 기기의 명령을 여는 문(spec/03 14.1절 `desktop.sock`). 붙은 앱(`clientId`)마다 `Client` 하나를 둔다. 연결이 끊기면
//! 감시 · 구독 · 모바일 화면은 버리고 커널만 남겨, 같은 앱이 다시 붙으면 잇는다.

use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ergane_platform::ipc::{self, Endpoint, Listener};
use ergane_platform::net;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufReader};
use tokio::sync::{Notify, mpsc};

use super::wire::{self, Hello, NOT_ALLOWED, Request, VERSION_MISMATCH, line, read_json, reply};
use crate::error::{AppError, AppResult, CONFLICT, IO};
use crate::fs::Op;
use crate::kernel::Kernels;
use crate::mobile::{Mobile, Streaming};
use crate::service::{self, Client, Event, Sink};

struct Attached {
    serial: u64,
    kernels: Kernels,
    /// 같은 앱이 새 연결로 붙으면 이 연결을 끝낸다.
    replaced: Arc<Notify>,
}

/// 정해진 자리에 통로를 열고 `info`에 그 내용과 붙을 곳을 적는다. 앞 앱이 남긴 소켓은 치우고, 살아 있는 앱이 열어 두었으면
/// `AddrInUse`다.
pub async fn listen(sock: &Path, info: &Path, mut body: Value) -> std::io::Result<Listener> {
    if let Ok(there) = Endpoint::find(sock, info)
        && ipc::connect(&there).await.is_ok()
    {
        return Err(std::io::ErrorKind::AddrInUse.into());
    }
    let _ = std::fs::remove_file(sock);
    let listener = Listener::bind(sock)?;
    if let Some(endpoint) = listener.endpoint().published() {
        body["endpoint"] = json!(endpoint);
    }
    std::fs::write(info, body.to_string())?;
    Ok(listener)
}

pub struct Hub {
    me: Hello,
    settings: Option<PathBuf>,
    mobile: Arc<Mobile>,
    attached: Mutex<HashMap<String, Attached>>,
    serial: AtomicU64,
    files: Mutex<Vec<PathBuf>>,
}

impl Hub {
    pub fn new(me: Hello, settings: Option<PathBuf>, mobile: Arc<Mobile>) -> Arc<Hub> {
        Arc::new(Hub {
            me,
            settings,
            mobile,
            attached: Mutex::default(),
            serial: AtomicU64::new(0),
            files: Mutex::default(),
        })
    }

    pub fn me(&self) -> &Hello {
        &self.me
    }

    /// 저장 루트에 `desktop.sock`과 `desktop.json`을 두고 받기 시작한다. 이미 다른 앱이 열어 두었으면 건드리지 않는다.
    pub async fn open(self: &Arc<Self>, root: &Path, home: &Path) -> AppResult<()> {
        let (sock, info) = (root.join("desktop.sock"), root.join("desktop.json"));
        let body = json!({
            "pid": std::process::id(), "version": self.me.version, "home": ergane_platform::path::stored(home), "clientId": self.me.client_id,
        });
        let mut listener = listen(&sock, &info, body).await.map_err(|e| {
            if e.kind() == std::io::ErrorKind::AddrInUse {
                AppError::new(CONFLICT, "다른 앱이 이미 열어 두었다")
            } else {
                e.into()
            }
        })?;
        *self.files.lock().expect("files") = vec![sock, info];
        let hub = self.clone();
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok(s) => {
                        tokio::spawn(hub.clone().serve(s));
                    }
                    Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
                }
            }
        });
        Ok(())
    }

    /// 앱이 끝날 때: 문을 닫고 남은 커널을 끈다.
    pub fn close(&self) {
        for f in self.files.lock().expect("files").drain(..) {
            let _ = std::fs::remove_file(f);
        }
        for a in self.attached.lock().expect("attached").values() {
            a.kernels.kill_all();
        }
    }

    fn check(&self, hello: &Hello) -> AppResult<()> {
        if hello.version == self.me.version {
            return Ok(());
        }
        Err(AppError::new(VERSION_MISMATCH, "앱 버전이 다르다")
            .with_data(json!({ "version": self.me.version })))
    }

    async fn serve(self: Arc<Self>, stream: ipc::Stream) {
        let mut s = BufReader::new(stream);
        let Ok(Some(first)) = read_json(&mut s).await else {
            return;
        };
        if first["method"] == "hello" {
            self.commands(s, first).await;
        } else {
            let r = self.bytes(&mut s, first).await;
            if let Err(e) = r {
                let _ = s.write_all(&line(&reply(0, &Err(e)))).await;
            }
            let _ = s.shutdown().await;
        }
    }

    // ─── 명령 연결 ───

    async fn commands(self: Arc<Self>, s: BufReader<ipc::Stream>, first: Value) {
        let (mut rd, mut wr) = tokio::io::split(s);
        let hello: AppResult<Hello> = serde_json::from_value(first["params"].clone())
            .map_err(AppError::from)
            .and_then(|h| self.check(&h).map(|()| h));
        let id = first["id"].as_u64().unwrap_or_default();
        let answer = reply(id, &hello.as_ref().map(|_| json!({})).map_err(Clone::clone));
        if wr.write_all(&line(&answer)).await.is_err() {
            return;
        }
        let Ok(hello) = hello else {
            let _ = wr.shutdown().await;
            return;
        };

        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        let replaced = Arc::new(Notify::new());
        let mut client = Client::new(self.settings.clone(), self.mobile.clone(), &hello.client_id);
        client.kernels = Kernels::kept();
        {
            let mut all = self.attached.lock().expect("attached");
            if let Some(old) = all.remove(&hello.client_id) {
                old.replaced.notify_one();
                client.kernels = old.kernels;
            }
            all.insert(
                hello.client_id.clone(),
                Attached {
                    serial,
                    kernels: client.kernels.clone(),
                    replaced: replaced.clone(),
                },
            );
        }

        let (out, mut lines) = mpsc::unbounded_channel::<Vec<u8>>();
        let writer = tokio::spawn(async move {
            while let Some(l) = lines.recv().await {
                if wr.write_all(&l).await.is_err() {
                    break;
                }
            }
        });
        let mut rd = BufReader::new(&mut rd);
        loop {
            let v = tokio::select! {
                v = read_json(&mut rd) => v,
                () = replaced.notified() => break,
            };
            let Ok(Some(v)) = v else { break };
            let Ok(req) = serde_json::from_value::<Request>(v) else {
                break;
            };
            // 새 문서가 뒤이어 거는 구독보다 먼저 끝나야 한다.
            if req.method == "page.loaded" {
                let r = command(&client, &req.method, req.params, req.id, &out).await;
                let _ = out.send(line(&reply(req.id, &r)));
                continue;
            }
            let (client, out) = (client.clone(), out.clone());
            tokio::spawn(async move {
                let r = Box::pin(command(&client, &req.method, req.params, req.id, &out)).await;
                let _ = out.send(line(&reply(req.id, &r)));
            });
        }
        // 구독이 `out`을 쥐고 있어도 연결을 닫는다. 커널의 출력은 커널이 남겨 두었다가 다시 붙은 쪽에 보낸다.
        writer.abort();
        client.git.clear();
        client.fs.page_loaded();
        let mut all = self.attached.lock().expect("attached");
        if all
            .get(&hello.client_id)
            .is_some_and(|a| a.serial == serial)
        {
            client.mobile.stop_all();
            if client.kernels.is_empty() {
                all.remove(&hello.client_id);
            }
        }
    }

    // ─── 바이트 연결 ───

    async fn bytes(&self, s: &mut BufReader<ipc::Stream>, first: Value) -> AppResult<()> {
        let hello: Hello = serde_json::from_value(first.clone())?;
        self.check(&hello)?;
        let params = first["params"].clone();
        match first["method"].as_str().unwrap_or_default() {
            "file.read" => read_file(s, serde_json::from_value(params)?).await,
            "file.write" => write_file(s, serde_json::from_value(params)?).await,
            "mobile.stream" => {
                let mobile = Streaming::new(self.mobile.clone(), &hello.client_id);
                stream_mobile(s, &mobile, serde_json::from_value(params)?).await
            }
            other => Err(AppError::new(
                NOT_ALLOWED,
                format!("없는 요청이다: {other}"),
            )),
        }
    }
}

async fn command(
    client: &Client,
    method: &str,
    params: Value,
    id: u64,
    out: &mpsc::UnboundedSender<Vec<u8>>,
) -> AppResult<Value> {
    // 부르는 쪽의 화면이 새 문서를 불러왔다: 이 창이 다시 불러올 때와 같이 앞 문서의 것을 버린다.
    if method == "page.loaded" {
        client.fs.page_loaded();
        client.git.clear();
        client.mobile.stop_all();
        client.kernels.kill_all();
        return Ok(Value::Null);
    }
    if method == "part.remove" {
        return remove_part(&params).await;
    }
    if method == "ports.listening" {
        return Ok(json!(listening().await?));
    }
    if !service::exposed(method) {
        return Err(AppError::new(
            NOT_ALLOWED,
            format!("받지 않는 명령이다: {method}"),
        ));
    }
    let sink = service::channel_arg(method).map(|_| {
        let out = out.clone();
        let sink: Sink = Arc::new(move |e| match e {
            Event::Json(v) => {
                let ev = json!({ "jsonrpc": "2.0", "method": "event", "params": { "stream": id, "event": v } });
                out.send(line(&ev)).is_ok()
            }
            // 바이트는 바이트 연결로만 보낸다.
            Event::Bytes(_) => false,
        });
        sink
    });
    service::run(client, method, params, sink).await
}

/// 올리다 만 임시 항목(`copy.rs`가 지은 이름)만 지운다.
async fn remove_part(params: &Value) -> AppResult<Value> {
    let path = PathBuf::from(params["path"].as_str().unwrap_or_default());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if !path.is_absolute() || !name.starts_with(".ergane-") || !name.ends_with(".part") {
        return Err(AppError::invalid("올리다 만 항목이 아니다"));
    }
    if tokio::fs::symlink_metadata(&path).await?.is_dir() {
        tokio::fs::remove_dir_all(&path).await?;
    } else {
        tokio::fs::remove_file(&path).await?;
    }
    Ok(Value::Null)
}

/// 이 계정의 프로세스가 듣는 1024 이상의 TCP 포트.
async fn listening() -> AppResult<Vec<u16>> {
    let mut ports: Vec<u16> = net::tcp(net::Scope::Mine)
        .await?
        .into_iter()
        .filter(|t| t.listening && t.local_port >= 1024)
        .map(|t| t.local_port)
        .collect();
    ports.sort_unstable();
    ports.dedup();
    Ok(ports)
}

fn io(e: &std::io::Error) -> AppError {
    AppError::external(IO, e.to_string())
}

#[derive(Deserialize)]
struct Read {
    path: PathBuf,
    #[serde(default)]
    start: u64,
    /// 끝(포함하지 않음).
    end: Option<u64>,
}

async fn read_file(s: &mut BufReader<ipc::Stream>, p: Read) -> AppResult<()> {
    let real = crate::fs::resolve(&p.path, Op::File)?;
    let mut f = tokio::fs::File::open(&real).await?;
    let meta = f.metadata().await?;
    if !meta.is_file() {
        return Err(AppError::invalid("파일이 아니다"));
    }
    let size = meta.len();
    let end = p.end.unwrap_or(size).min(size);
    let start = p.start.min(end);
    f.seek(SeekFrom::Start(start)).await?;
    let head = json!({ "size": size, "start": start, "end": end });
    s.write_all(&line(&reply(0, &Ok(head)))).await?;
    // 답을 보낸 뒤의 실패는 연결을 닫는 것으로 알린다(받는 쪽이 길이로 안다).
    let _ = tokio::io::copy(&mut f.take(end - start), s).await;
    let _ = s.flush().await;
    Ok(())
}

#[derive(Deserialize)]
struct Write {
    /// 놓을 자리. 없으면 `name`으로 이 기기의 임시 폴더에 둔다.
    path: Option<PathBuf>,
    name: Option<String>,
    size: u64,
    #[serde(default)]
    replace: bool,
    /// 실행 권한 등(하위 9비트).
    mode: Option<u32>,
}

/// 받다가 그만두면 임시 파일을 지운다.
struct Partial(PathBuf);

impl Drop for Partial {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn write_file(s: &mut BufReader<ipc::Stream>, p: Write) -> AppResult<()> {
    let to = match (&p.path, &p.name) {
        (Some(path), _) => crate::fs::resolve(path, Op::Entry)?,
        (None, Some(name))
            if Path::new(name)
                .file_name()
                .is_some_and(|n| n == name.as_str()) =>
        {
            let dir = std::env::temp_dir().join(format!(
                "ergane-upload-{}",
                ergane_platform::random::hex(8)?
            ));
            std::fs::create_dir_all(&dir)?;
            dir.join(name)
        }
        _ => return Err(AppError::invalid("놓을 자리가 없다")),
    };
    let taken = || match std::fs::symlink_metadata(&to) {
        Ok(m) if m.is_dir() || !p.replace => Err(AppError::new(CONFLICT, "같은 이름이 있다")
            .with_text("fs.exists", [("path", to.display().to_string())])
            .with_data(json!({ "reason": "exists" }))),
        _ => Ok(()),
    };
    taken()?;
    let dir = to
        .parent()
        .ok_or_else(|| AppError::invalid("놓을 폴더가 없다").with_text("fs.no-folder", []))?;
    let part = Partial(dir.join(format!(".ergane-{}.part", ergane_platform::random::hex(8)?)));
    let mut f = tokio::fs::File::create_new(&part.0).await?;
    s.write_all(&line(&reply(0, &Ok(json!({}))))).await?;
    let got = tokio::io::copy(&mut (&mut *s).take(p.size), &mut f)
        .await
        .map_err(|e| io(&e))?;
    if let Some(mode) = p.mode {
        f = {
            let f = f.into_std().await;
            crate::platform::fs::set_mode(&f, mode)?;
            tokio::fs::File::from_std(f)
        };
    }
    f.sync_all().await?;
    drop(f);
    if got != p.size {
        return Err(wire::gone());
    }
    taken()?;
    ergane_platform::fs::replace(&part.0, &to)?;
    let at = p.path.as_ref().unwrap_or(&to);
    s.write_all(&line(&reply(0, &Ok(json!({ "path": at })))))
        .await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stream {
    tab_id: String,
    device: Value,
}

/// 느린 네트워크에서 쌓아 둘 화면 바이트. 넘으면 다음 온전한 화면(JPEG · 키 프레임)까지 버린다.
const VIDEO_BACKLOG: usize = 4 * 1024 * 1024;

async fn stream_mobile(
    s: &mut BufReader<ipc::Stream>,
    mobile: &Streaming,
    p: Stream,
) -> AppResult<()> {
    let (tx, mut rx) = mpsc::unbounded_channel::<bytes::Bytes>();
    let queued = Arc::new(AtomicUsize::new(0));
    let (count, skipping) = (queued.clone(), std::sync::atomic::AtomicBool::new(false));
    let sink: Sink = Arc::new(move |e| {
        let Event::Bytes(b) = e else { return true };
        let kind = crate::mobile::frame_kind(&b);
        if kind != crate::mobile::Frame::Control {
            let full = count.load(Ordering::Relaxed) > VIDEO_BACKLOG;
            let whole = kind == crate::mobile::Frame::Whole;
            if full || (skipping.load(Ordering::Relaxed) && !whole) {
                skipping.store(true, Ordering::Relaxed);
                return !tx.is_closed();
            }
            skipping.store(false, Ordering::Relaxed);
        }
        count.fetch_add(b.len(), Ordering::Relaxed);
        tx.send(b).is_ok()
    });
    let id = mobile.start(p.tab_id.clone(), serde_json::from_value(p.device)?, sink)?;
    let r = async {
        s.write_all(&line(&reply(0, &Ok(json!(id))))).await?;
        let mut byte = [0u8; 1];
        loop {
            let b = tokio::select! {
                b = rx.recv() => b,
                _ = s.read(&mut byte) => None,
            };
            let Some(b) = b else { return Ok(()) };
            queued.fetch_sub(b.len(), Ordering::Relaxed);
            let len = u32::try_from(b.len()).unwrap_or(u32::MAX);
            s.write_all(&len.to_be_bytes()).await?;
            s.write_all(&b).await?;
            s.flush().await?;
        }
    }
    .await;
    mobile.stop(p.tab_id, id)?;
    r
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ergane_shared::relay::BoxPipe;
    use tokio::time::timeout;

    use super::*;
    use crate::remote::wire::{Caller, Door, open_bytes};

    impl Door for Endpoint {
        async fn open(&self) -> std::io::Result<BoxPipe> {
            Ok(Box::new(ipc::connect(self).await?))
        }
    }

    fn hello(id: &str) -> Hello {
        Hello {
            version: "1.0.0".into(),
            client_id: id.into(),
        }
    }

    async fn hub(dir: &Path) -> Endpoint {
        let hub = Hub::new(hello("main"), None, Arc::default());
        hub.open(dir, dir).await.unwrap();
        Endpoint::find(&dir.join("desktop.sock"), &dir.join("desktop.json")).unwrap()
    }

    // 잡는 결함: 다른 기기의 앱이 이 앱을 끄거나 앱 저장소 · 브라우저를 조작한다. 버전이 다른 앱의 명령이 돈다.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_the_shared_commands_of_the_same_version_get_in() {
        let dir = tempfile::tempdir().unwrap();
        let sock = hub(dir.path()).await;
        let c = Caller::connect(&sock, &hello("laptop")).await.unwrap();
        let listed = c
            .call("fs_list", json!({ "dir": dir.path() }), None)
            .await
            .unwrap();
        assert!(!listed.as_array().unwrap().is_empty());
        for command in [
            "quit_continue",
            "app_store_read",
            "browser_open",
            "fs_reveal",
        ] {
            let e = c.call(command, json!({}), None).await.unwrap_err();
            assert_eq!(e.kind, NOT_ALLOWED, "{command}");
        }
        let old = Hello {
            version: "0.9.0".into(),
            client_id: "old".into(),
        };
        let e = Caller::connect(&sock, &old).await.err().unwrap();
        assert_eq!(e.kind, VERSION_MISMATCH);
        assert_eq!(e.data, Some(json!({ "version": "1.0.0" })));
    }

    // 잡는 결함: 올리다 끊긴 파일이 반쪽으로 남아 원래 파일을 덮거나, 물어보지 않고 덮어쓴다.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_upload_cut_short_leaves_the_old_file_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let sock = hub(dir.path()).await;
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "old").unwrap();
        let me = hello("laptop");
        let put = |replace: bool| json!({ "path": file, "size": 10, "replace": replace });

        let e = open_bytes(&sock, &me, "file.write", put(false))
            .await
            .err()
            .unwrap();
        assert_eq!(e.kind, CONFLICT);

        let (_, mut s) = open_bytes(&sock, &me, "file.write", put(true))
            .await
            .unwrap();
        s.write_all(b"half").await.unwrap();
        drop(s);
        let left = || {
            std::fs::read_dir(dir.path())
                .unwrap()
                .any(|e| e.unwrap().path().extension().is_some_and(|x| x == "part"))
        };
        let cleaned = async {
            while left() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(Duration::from_secs(5), cleaned).await.unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");

        wire::upload(&sock, &me, put(true), &b"0123456789"[..])
            .await
            .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "0123456789");
    }

    #[cfg(unix)]
    fn mode(bits: u32) -> std::fs::Permissions {
        std::os::unix::fs::PermissionsExt::from_mode(bits)
    }

    /// 다른 곳에서 읽을 수 없게 한다. 돌려준 것을 쥐고 있는 동안이다.
    #[cfg(unix)]
    fn lock(file: &Path) -> std::fs::File {
        let open = std::fs::File::open(file).unwrap();
        open.set_permissions(mode(0)).unwrap();
        open
    }

    #[cfg(windows)]
    fn lock(file: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        let alone = std::fs::File::options().read(true).share_mode(0).open(file);
        alone.unwrap()
    }

    // 잡는 결함: Finder에서 놓은 폴더의 안이 빠지거나 실행 권한이 사라지고, 같은 이름이 있는데 묻지 않고 덮는다.
    #[tokio::test(flavor = "multi_thread")]
    async fn copying_in_brings_folders_whole_and_asks_before_replacing() {
        use crate::remote::copy::{Dest, into_dir};
        let dir = tempfile::tempdir().unwrap();
        let sock = hub(dir.path()).await;
        let (from, to) = (dir.path().join("from/d"), dir.path().join("to"));
        std::fs::create_dir_all(from.join("sub")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(from.join("sub/run.sh"), "new").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(from.join("sub/run.sh"), mode(0o755)).unwrap();
        let me = hello("laptop");
        let caller = Caller::connect(&sock, &me).await.unwrap();
        let dest = Dest {
            caller: &caller,
            door: &sock,
            me: &me,
        };
        into_dir(&dest, vec![from.clone()], &to, false)
            .await
            .unwrap();
        let there = to.join("d/sub/run.sh");
        assert_eq!(std::fs::read_to_string(&there).unwrap(), "new");
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(
                &std::fs::metadata(&there).unwrap().permissions()
            ) & 0o777,
            0o755
        );

        std::fs::write(&there, "mine").unwrap();
        let again = vec![from.clone()];
        let e = into_dir(&dest, again, &to, false).await.unwrap_err();
        assert_eq!(e.data.unwrap()["names"], json!(["d"]));
        assert_eq!(std::fs::read_to_string(&there).unwrap(), "mine");

        // 바꾸기가 도중에 실패하면 있던 것이 그대로다.
        let _locked = lock(&from.join("sub/run.sh"));
        into_dir(&dest, vec![from], &to, true).await.unwrap_err();
        assert_eq!(std::fs::read_to_string(&there).unwrap(), "mine");
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 1);
    }

    // 잡는 결함: 커밋 같은 쓰는 명령의 답을 못 받은 채 끊기면 화면이 끝없이 기다리거나, 다시 붙은 뒤 한 번 더 실행된다.
    #[tokio::test]
    async fn a_call_cut_off_fails_once_and_is_never_sent_again() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("s");
        let mut listener = Listener::bind(&sock).unwrap();
        let sock = listener.endpoint().clone();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let s = listener.accept().await.unwrap();
                let mut s = BufReader::new(s);
                read_json(&mut s).await.unwrap();
                s.write_all(&line(&reply(1, &Ok(json!({}))))).await.unwrap();
                if let Ok(Some(v)) = read_json(&mut s).await {
                    log.lock().unwrap().push(v["method"].clone());
                }
            }
        });
        let me = hello("laptop");
        let c = Caller::connect(&sock, &me).await.unwrap();
        let e = c.call("git_commit", json!({}), None).await.unwrap_err();
        assert_eq!(e.kind, crate::error::UNAVAILABLE);
        let e = c.call("git_push", json!({}), None).await.unwrap_err();
        assert_eq!(e.kind, crate::error::UNAVAILABLE);
        let again = Caller::connect(&sock, &me).await.unwrap();
        let _ = again.call("git_status", json!({}), None).await;
        assert_eq!(*seen.lock().unwrap(), ["git_commit", "git_status"]);
    }
}
