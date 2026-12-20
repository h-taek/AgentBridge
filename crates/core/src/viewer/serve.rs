//! 뷰어 정적 서버(spec/02 5.4절·spec/03 3.10절). 뷰어 하나가 서버 하나를 가진다.
//! `127.0.0.1`에만 묶고 포트는 커널이 준다. Host가 `127.0.0.1:<port>`가 아니면 403이다.
//! 경로 판정은 `path.rs`, 줄 도장은 `stamp.rs`를 쓴다. 짚기 스크립트는 `assets::PICKER_JS`다.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, Method, Request, Response, StatusCode, header};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::path::{resolve_serve_path, resolve_served_page};
use super::stamp::stamp_lines;
use super::watch::FileWatch;
use crate::error::CoreError;

/// 내보낸 파일 집합과 방문 기록(TS `served`·`history`). 기록은 5000개까지.
/// `sink`는 페이지를 확인한(`viewer.resolve`) 뒤에만 붙는다. 그 뒤로 내보내는 파일은 감시 대상에 더한다.
#[derive(Default)]
pub struct Served {
    pub set: HashSet<PathBuf>,
    history: Vec<PathBuf>,
    pub sink: Option<Arc<FileWatch>>,
}

const HISTORY_MAX: usize = 5000;

impl Served {
    /// `follow`가 참이면(GET 응답) 페이지가 확인된 뒤라면 감시 집합에도 더한다. HEAD 확인은 더하지 않는다.
    fn record(&mut self, p: PathBuf, follow: bool) {
        if follow && let Some(w) = &self.sink {
            w.add(&p);
        }
        self.set.insert(p.clone());
        self.history.push(p);
        if self.history.len() > HISTORY_MAX {
            self.history.remove(0);
        }
    }

    /// `page`를 마지막으로 내보낸 뒤 내보낸 파일(중복 없이, 처음 나온 순서). 그 뒤 기록이 없으면 빈 목록.
    pub fn page_files(&self, page: &Path) -> Vec<PathBuf> {
        let Some(idx) = self.history.iter().rposition(|p| p == page) else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        self.history[idx..]
            .iter()
            .filter(|p| seen.insert((*p).clone()))
            .cloned()
            .collect()
    }
}

pub struct ViewerServer {
    pub port: u16,
    pub origin: String,
    pub served: Arc<Mutex<Served>>,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

struct State {
    root: PathBuf,
    /// 화면이 준 경우에만 짚기 스크립트를 넣는다.
    picker_origin: Option<String>,
    host: String,
    served: Arc<Mutex<Served>>,
}

const PICKER_PATH: &str = "/__agentbridge/picker.js";

fn mime_for(ext: &str) -> &'static str {
    match ext {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "txt" => "text/plain; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn plain(status: StatusCode, text: &'static str, head: bool) -> Response<Body> {
    let body = if head {
        Body::empty()
    } else {
        Body::from(text)
    };
    let mut r = Response::new(body);
    *r.status_mut() = status;
    r
}

fn bytes_response(status: StatusCode, ct: &str, data: Vec<u8>, head: bool) -> Response<Body> {
    let len = data.len();
    let mut r = Response::new(if head {
        Body::empty()
    } else {
        Body::from(data)
    });
    *r.status_mut() = status;
    r.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_str(ct).expect("ct"));
    r.headers_mut()
        .insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    r
}

/// 속성값에 넣기 전 이스케이프(출처는 우리가 만든 값이지만 태그를 깨지 않게 한다).
fn escape_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

async fn handle(st: Arc<State>, req: Request<Body>) -> Response<Body> {
    let head = req.method() == Method::HEAD;
    if req.method() != Method::GET && !head {
        return plain(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed", false);
    }

    // 1. Host 검사(DNS 리바인딩 방지)
    let host_ok = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|h| h == st.host);
    if !host_ok {
        return plain(StatusCode::FORBIDDEN, "Forbidden", head);
    }

    let url = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_owned())
        .unwrap_or_else(|| "/".to_owned());
    let clean = url.split(['?', '#']).next().unwrap_or("");

    // 2. 짚기 스크립트: 내보낸 파일 목록에는 넣지 않는다.
    if clean == PICKER_PATH {
        return bytes_response(
            StatusCode::OK,
            "text/javascript; charset=utf-8",
            crate::assets::PICKER_JS.as_bytes().to_vec(),
            head,
        );
    }

    // 3. 경로 판정
    let Some(file_path) = resolve_serve_path(&st.root, &url) else {
        return plain(StatusCode::FORBIDDEN, "Forbidden", head);
    };

    // 4. realpath 검사: 심볼릭 링크로 루트 밖·숨김 폴더를 가리키는 것을 거절한다.
    let real_root = tokio::fs::canonicalize(&st.root)
        .await
        .unwrap_or_else(|_| st.root.clone());
    let Ok(real_target) = tokio::fs::canonicalize(&file_path).await else {
        return plain(StatusCode::NOT_FOUND, "Not Found", head);
    };
    let Ok(rel) = real_target.strip_prefix(&real_root) else {
        return plain(StatusCode::FORBIDDEN, "Forbidden", head);
    };
    for comp in rel.components() {
        if let std::path::Component::Normal(seg) = comp {
            let s = seg.to_string_lossy();
            if s.starts_with('.') || s == "node_modules" {
                return plain(StatusCode::FORBIDDEN, "Forbidden", head);
            }
        }
    }

    // 5. 디렉터리는 404
    match tokio::fs::metadata(&real_target).await {
        Ok(m) if !m.is_dir() => {}
        _ => return plain(StatusCode::NOT_FOUND, "Not Found", head),
    }

    // 6. 확장자별 타입
    let ext = file_path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let ct = mime_for(&ext);

    // 7. HTML은 줄 도장을 찍고 짚기 스크립트를 끼운다. 내보낸 파일로 기록한다.
    if ext == "html" {
        let Ok(raw) = tokio::fs::read(&real_target).await else {
            return plain(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal Server Error",
                head,
            );
        };
        let content = String::from_utf8_lossy(&raw).into_owned();
        let stamped = stamp_lines(&content);
        let body = if let Some(picker_origin) = &st.picker_origin {
            let tag = format!(
                "<script src=\"{PICKER_PATH}\" data-ab-origin=\"{}\"></script>",
                escape_attr(picker_origin)
            );
            if stamped.ends_with('\n') {
                format!("{stamped}{tag}\n")
            } else {
                format!("{stamped}\n{tag}")
            }
        } else {
            stamped
        };
        st.served.lock().expect("served").record(file_path, !head);
        return bytes_response(StatusCode::OK, ct, body.into_bytes(), head);
    }

    // 나머지 정적 파일
    match tokio::fs::read(&real_target).await {
        Ok(data) => {
            st.served.lock().expect("served").record(file_path, !head);
            bytes_response(StatusCode::OK, ct, data, head)
        }
        Err(_) => plain(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Internal Server Error",
            head,
        ),
    }
}

/// 루트 `root`를 서빙하는 서버를 127.0.0.1의 빈 포트에 띄운다. `webview_origin`이 있으면 짚기 스크립트가 그 출처로 보낸다.
pub async fn start(root: PathBuf, webview_origin: Option<String>) -> std::io::Result<ViewerServer> {
    let std_listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    std_listener.set_nonblocking(true)?;
    let port = std_listener.local_addr()?.port();
    let listener = tokio::net::TcpListener::from_std(std_listener)?;

    let origin = format!("http://127.0.0.1:{port}");
    let served = Arc::new(Mutex::new(Served::default()));
    let state = Arc::new(State {
        root,
        picker_origin: webview_origin,
        host: format!("127.0.0.1:{port}"),
        served: served.clone(),
    });
    let app = Router::new().fallback(move |req: Request<Body>| {
        let state = state.clone();
        async move { handle(state, req).await }
    });

    let (tx, rx) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await;
    });
    Ok(ViewerServer {
        port,
        origin,
        served,
        shutdown: Some(tx),
        task: Some(task),
    })
}

impl ViewerServer {
    pub(super) fn resolve_page(
        &self,
        root: &Path,
        url: &str,
        watch: &Arc<FileWatch>,
    ) -> Result<PathBuf, CoreError> {
        resolve_page(
            &self.served,
            root,
            url,
            watch,
            #[cfg(test)]
            || {},
        )
    }

    /// 서버를 닫는다. 진행 중 요청을 기다리되 2초가 지나면 끊는다. 닫은 뒤 포트는 더 받지 않는다.
    pub async fn close(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(mut task) = self.task.take()
            && tokio::time::timeout(Duration::from_secs(2), &mut task)
                .await
                .is_err()
        {
            task.abort();
        }
    }
}

impl Drop for ViewerServer {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

fn resolve_page(
    records: &Mutex<Served>,
    root: &Path,
    url: &str,
    watch: &Arc<FileWatch>,
    #[cfg(test)] before_set_files: impl FnOnce(),
) -> Result<PathBuf, CoreError> {
    let mut served = records.lock().expect("served");
    let page = resolve_served_page(root, url, &served.set)
        .ok_or_else(|| CoreError::not_found("내보낸 HTML 파일이 아니다"))?;
    // Keep GET recording and watch installation in the same order.
    served.sink = Some(watch.clone());
    let files = served.page_files(&page);
    #[cfg(test)]
    before_set_files();
    watch.set_files(&files);
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_during_resolve_keeps_the_late_asset_watched() {
        let root = tempfile::tempdir().unwrap();
        let page = root.path().join("index.html");
        let asset = root.path().join("late.css");
        let records = Mutex::new(Served::default());
        records.lock().unwrap().record(page, true);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let watch = Arc::new(FileWatch::new(tx));
        let mut get_pending = true;

        resolve_page(&records, root.path(), "/index.html", &watch, || {
            // Make the GET attempt between the snapshot and installation of the watch set.
            if let Ok(mut served) = records.try_lock() {
                served.record(asset.clone(), true);
                get_pending = false;
            }
        })
        .unwrap();
        if get_pending {
            records.lock().unwrap().record(asset, true);
        }

        assert_eq!(
            watch.len(),
            2,
            "the page and the late asset are both watched"
        );
    }
}
