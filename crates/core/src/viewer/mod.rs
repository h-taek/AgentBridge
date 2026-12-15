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

use tokio::sync::mpsc;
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
    let table: Table = Arc::new(Mutex::new(HashMap::new()));

    let t = table.clone();
    r.handle::<methods::ViewerOpen, _, _>(move |ctx, p: ViewerOpenParams| {
        let t = t.clone();
        async move { open(ctx.core.downgrade(), ctx.conn.host_id.clone(), t, p).await }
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

    let server = serve::start(real_root.clone())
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
    let (tx, mut rx) = mpsc::unbounded_channel::<()>();
    let watch = Arc::new(FileWatch::new(tx));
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
            owner,
            root: real_root,
            server,
            watch,
            debounce,
        },
    );
    Ok(ViewerOpenResult { viewer_id, url })
}

fn resolve(t: Table, p: ViewerResolveParams) -> Result<ViewerResolveResult, CoreError> {
    let m = t.lock().expect("viewers");
    let v = m
        .get(&p.viewer_id)
        .ok_or_else(|| CoreError::not_found("뷰어가 없다"))?;
    let served = v.server.served.lock().expect("served");
    let page = path::resolve_served_page(&v.root, &p.url, &served.set)
        .ok_or_else(|| CoreError::not_found("내보낸 HTML 파일이 아니다"))?;
    let files = served.page_files(&page);
    drop(served);
    v.watch.update(&files);
    Ok(ViewerResolveResult {
        file: page.to_string_lossy().into_owned(),
    })
}
