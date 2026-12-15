//! HTML 뷰어(spec/03 3.10절, spec/03 5.3절). `viewer.open`·`close`·`resolve`와 `viewer.fileChanged`.
//!
//! 뷰어 하나가 서버 하나와 감시자 하나를 가진다. 연 화면(owner)만 알림을 받는다. 그 화면이 `viewer.close`를 보내거나
//! 연결이 끊기면(`on_host_detached`) 서버와 감시를 닫는다. core가 내려갈 때(`on_shutdown`)도 모두 닫는다.
//! 저장소를 쓰지 않으므로 쓰기 줄을 잡지 않는다.

pub mod path;
pub mod serve;
pub mod stamp;
pub mod watch;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{Barrier, mpsc};
use tokio::task::JoinHandle;

use crate::core::{HostId, WeakCore};
use crate::error::CoreError;
use crate::protocol::methods;
use crate::protocol::{
    CloseReason, Empty, Event, ViewerOpenParams, ViewerOpenResult, ViewerRef, ViewerResolveParams,
    ViewerResolveResult,
};
use crate::registry::Registry;

use path::encode_uri_component;
use serve::ViewerServer;
use watch::FileWatch;

/// 감시 알림을 묶는 간격(TS `DEBOUNCE_MS`).
const DEBOUNCE: Duration = Duration::from_millis(120);

/// 시험용 장벽: `open`이 서버를 띄운 뒤 등록 직전에 멈추게 한다(순서 고정). 운영 경로는 쓰지 않는다.
#[derive(Clone)]
pub struct OpenGate {
    pub reached: Arc<Barrier>,
    pub proceed: Arc<Barrier>,
    port: Arc<Mutex<Option<u16>>>,
}

impl OpenGate {
    pub fn new() -> OpenGate {
        OpenGate {
            reached: Arc::new(Barrier::new(2)),
            proceed: Arc::new(Barrier::new(2)),
            port: Arc::new(Mutex::new(None)),
        }
    }

    /// `open`이 띄운 서버의 포트(장벽 전에 적힌다).
    pub fn started_port(&self) -> Option<u16> {
        *self.port.lock().expect("gate")
    }
}

impl Default for OpenGate {
    fn default() -> Self {
        Self::new()
    }
}

struct Viewer {
    owner: HostId,
    root: PathBuf,
    server: ViewerServer,
    watch: Arc<FileWatch>,
    debounce: JoinHandle<()>,
}

impl Viewer {
    async fn close(mut self) {
        self.watch.close();
        self.debounce.abort();
        self.server.close().await;
    }
}

type Table = Arc<Mutex<HashMap<String, Viewer>>>;

pub fn register(r: &mut Registry) {
    register_with_gate(r, None);
}

/// `register`와 같고, `gate`가 있으면 `viewer.open`에 장벽을 건다(시험 전용).
pub fn register_with_gate(r: &mut Registry, gate: Option<OpenGate>) {
    let table: Table = Arc::new(Mutex::new(HashMap::new()));

    let t = table.clone();
    r.handle::<methods::ViewerOpen, _, _>(move |ctx, p: ViewerOpenParams| {
        let t = t.clone();
        let gate = gate.clone();
        async move { open(ctx.core.downgrade(), ctx.conn.host_id.clone(), t, gate, p).await }
    });

    let t = table.clone();
    r.handle::<methods::ViewerClose, _, _>(move |_ctx, p| {
        let t = t.clone();
        async move {
            let removed = t.lock().expect("viewers").remove(&p.viewer_id);
            if let Some(v) = removed {
                v.close().await;
            }
            Ok(Empty {})
        }
    });

    let t = table.clone();
    r.handle::<methods::ViewerResolve, _, _>(move |_ctx, p: ViewerResolveParams| {
        let t = t.clone();
        async move { resolve(t, p) }
    });

    let t = table.clone();
    r.on_host_detached(move |_core, host| {
        let t = t.clone();
        async move { close_where(&t, |v| v.owner == host).await }
    });

    let t = table.clone();
    r.on_shutdown(move |_core, _reason: CloseReason| {
        let t = t.clone();
        async move { close_where(&t, |_| true).await }
    });
}

/// 조건에 맞는 뷰어를 표에서 빼고 닫는다. 잠금은 닫기 전에 놓는다.
async fn close_where(t: &Table, pred: impl Fn(&Viewer) -> bool) {
    let gone: Vec<Viewer> = {
        let mut m = t.lock().expect("viewers");
        let ids: Vec<String> = m
            .iter()
            .filter(|(_, v)| pred(v))
            .map(|(k, _)| k.clone())
            .collect();
        ids.iter().filter_map(|id| m.remove(id)).collect()
    };
    for v in gone {
        v.close().await;
    }
}

async fn open(
    core: WeakCore,
    host: Option<HostId>,
    t: Table,
    gate: Option<OpenGate>,
    p: ViewerOpenParams,
) -> Result<ViewerOpenResult, CoreError> {
    let owner =
        host.ok_or_else(|| CoreError::not_allowed("viewer.open은 화면 연결에서만 부른다"))?;
    let root_in = PathBuf::from(&p.root);
    if !root_in.is_absolute() {
        return Err(CoreError::invalid("root는 절대 경로여야 한다"));
    }
    let real_root =
        std::fs::canonicalize(&root_in).map_err(|_| CoreError::invalid("root 폴더가 없다"))?;
    let file_in = PathBuf::from(&p.file);
    let file_abs = if file_in.is_absolute() {
        file_in
    } else {
        real_root.join(file_in)
    };
    let real_file =
        std::fs::canonicalize(&file_abs).map_err(|_| CoreError::not_found("파일이 없다"))?;
    let rel = real_file
        .strip_prefix(&real_root)
        .map_err(|_| CoreError::invalid("뷰어는 루트 폴더 안의 파일만 연다"))?
        .to_path_buf();
    if !real_file.is_file() {
        return Err(CoreError::invalid("파일이 아니다"));
    }

    let server = serve::start(real_root.clone(), p.webview_origin.clone())
        .await
        .map_err(|e| CoreError::failed(format!("뷰어 서버를 띄우지 못했다: {e}")))?;
    let url = format!(
        "{}/{}",
        server.origin,
        rel.components()
            .map(|c| encode_uri_component(&c.as_os_str().to_string_lossy()))
            .collect::<Vec<_>>()
            .join("/")
    );

    let viewer_id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = mpsc::unbounded_channel::<()>();
    let watch = Arc::new(FileWatch::new(tx));
    if let Some(g) = &gate {
        *g.port.lock().expect("gate") = Some(server.port);
        g.reached.wait().await;
        g.proceed.wait().await;
    }

    // 등록은 화면이 아직 붙어 있을 때만 한다(`if_host_alive`가 끊김 처리와 같은 잠금을 쓴다). 떨어졌으면 방금 만든
    // 서버와 감시를 닫는다. 등록 뒤의 끊김은 `on_host_detached`가 닫는다.
    let mut pending = Some((server, real_root, watch.clone(), rx));
    let alive = match core.upgrade() {
        Some(c) => c.if_host_alive(&owner, || {
            let (server, root, watch, mut rx) = pending.take().expect("pending");
            let debounce = {
                let watch = watch.clone();
                let vid = viewer_id.clone();
                let host = owner.clone();
                let core = core.clone();
                tokio::spawn(async move {
                    while rx.recv().await.is_some() {
                        tokio::time::sleep(DEBOUNCE).await;
                        while rx.try_recv().is_ok() {}
                        if watch.is_closed() {
                            break;
                        }
                        if let Some(c) = core.upgrade() {
                            c.emit_to(
                                &host,
                                Event::ViewerFileChanged(ViewerRef {
                                    viewer_id: vid.clone(),
                                }),
                            );
                        }
                    }
                })
            };
            t.lock().expect("viewers").insert(
                viewer_id.clone(),
                Viewer {
                    owner: owner.clone(),
                    root,
                    server,
                    watch,
                    debounce,
                },
            );
        }),
        None => None,
    };
    if alive.is_none() {
        let (server, _root, watch, _rx) = pending.take().expect("pending");
        watch.close();
        let mut server = server;
        server.close().await;
        return Err(CoreError::not_allowed(
            "화면 연결이 끊겨 뷰어를 열지 않았다",
        ));
    }
    Ok(ViewerOpenResult { viewer_id, url })
}

fn resolve(t: Table, p: ViewerResolveParams) -> Result<ViewerResolveResult, CoreError> {
    let m = t.lock().expect("viewers");
    let v = m
        .get(&p.viewer_id)
        .ok_or_else(|| CoreError::not_found("뷰어가 없다"))?;
    let mut served = v.server.served.lock().expect("served");
    let page = path::resolve_served_page(&v.root, &p.url, &served.set)
        .ok_or_else(|| CoreError::not_found("내보낸 HTML 파일이 아니다"))?;
    // 페이지를 확인한 뒤로 내보내는 파일(지연 로드된 CSS·이미지)도 감시 대상에 더한다.
    served.sink = Some(v.watch.clone());
    let files = served.page_files(&page);
    drop(served);
    v.watch.set_files(&files);
    Ok(ViewerResolveResult {
        file: page.to_string_lossy().into_owned(),
    })
}
