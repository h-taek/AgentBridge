//! 그림 · 영상 · 소리 · PDF를 앱 화면에 주는 앱 프로토콜(spec/03 14절). 영상 탐색에 쓰는 범위 요청을 받는다.
//!
//! - 이 기기 파일: `abmedia://localhost/<열쇠>/local/<경로>`
//! - 원격 파일: `abmedia://localhost/<열쇠>/ssh/<호스트>/<경로>`
//!
//! 앱 화면만 쓴다. 프로토콜은 앱의 모든 웹뷰와 그 안의 모든 틀에서 부를 수 있으므로, 메인 웹뷰인지와 함께 열쇠를 본다. 열쇠는 앱을
//! 켤 때마다 새로 만들어 메인 웹뷰의 최상위 문서에만 알린다. 미디어가 아닌 파일은 주지 않고, 종류를 내용이 아니라 확장자로 정해
//! 문서로 열려도 스크립트가 돌지 않게 한다.

use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::json;
use tauri::http::{Request, Response, StatusCode, header};
use tauri::{AppHandle, Manager, Runtime, UriSchemeContext, UriSchemeResponder};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::error::{AppError, AppResult};
use crate::remote::host::Hosts;
use crate::remote::{Remotes, wire};

pub const SCHEME: &str = "abmedia";
/// 범위 요청 하나에 주는 상한. 웹 엔진이 이어서 다시 부른다.
const CHUNK: u64 = 4 * 1024 * 1024;
/// 확장자로 모르는 파일의 종류를 알아볼 만큼의 앞부분.
const HEAD: u64 = 8 * 1024;
/// SVG가 문서로 열려도 스크립트를 돌리거나 다른 것을 불러오지 못하게 한다. `<img>`로 그릴 때는 상관없다.
const SVG_POLICY: &str =
    "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:";

/// 앱 화면만 아는 열쇠.
struct Key(String);

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Key(ergane_platform::random::hex(32)?));
    Ok(())
}

/// 메인 웹뷰의 최상위 문서에만 열쇠를 알리는 스크립트(`core/mediaSrc.ts`가 읽는다). 웹 엔진에 따라 초기화 스크립트가 하위 틀에서도 돈다.
pub fn key_script<R: Runtime>(app: &AppHandle<R>) -> String {
    format!(
        "if (window === window.top) window.__ERGANE_MEDIA_KEY__ = {};",
        json!(app.state::<Key>().0)
    )
}

/// 앱이 보이는 형식(`tabs/editor/media.tsx`의 `KINDS`와 같다).
fn known_type(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next()?;
    Some(
        match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "jpg" | "jpe" | "jpeg" => "image/jpeg",
            "png" => "image/png",
            "bmp" => "image/bmp",
            "gif" => "image/gif",
            "ico" => "image/vnd.microsoft.icon",
            "webp" => "image/webp",
            "avif" => "image/avif",
            "svg" => "image/svg+xml",
            "mp4" => "video/mp4",
            "webm" => "video/webm",
            "mp3" => "audio/mpeg",
            "wav" => "audio/wav",
            "ogg" | "oga" => "audio/ogg",
            "pdf" => "application/pdf",
            _ => return None,
        },
    )
}

/// 확장자로 모르는 파일(md 문서가 가리키는 tiff · 확장자 없는 그림 등)은 내용이 그림 · 영상 · 소리일 때만 그 종류로 준다.
fn sniffed_type(head: &[u8]) -> Option<&'static str> {
    use infer::MatcherType::{Audio, Image, Video};
    let t = infer::get(head)?;
    matches!(t.matcher_type(), Audio | Image | Video).then(|| t.mime_type())
}

/// `bytes=<시작>-[<끝>]`. 끝은 포함하지 않는 값으로 바꾼다. 다른 모양이면 범위가 없는 것으로 본다.
fn range(value: &str) -> Option<(u64, Option<u64>)> {
    let (start, end) = value.strip_prefix("bytes=")?.split_once('-')?;
    let end = match end {
        "" => None,
        e => Some(e.parse::<u64>().ok()? + 1),
    };
    Some((start.parse().ok()?, end))
}

fn decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut b = s.bytes();
    while let Some(c) = b.next() {
        if c == b'%' {
            let hex = [b.next()?, b.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(c);
        }
    }
    String::from_utf8(out).ok()
}

/// 어느 기기의 어느 파일인가.
#[derive(Debug, PartialEq)]
pub(crate) struct Source {
    pub host: Option<String>,
    pub path: String,
}

/// 앱 화면이 부른 주소를 푼다. 다른 웹뷰가 불렀거나 열쇠가 다르면 `None`이다.
fn admit(label: &str, key: &str, uri_path: &str) -> Option<Source> {
    if label != crate::MAIN {
        return None;
    }
    let mut parts = uri_path.strip_prefix('/')?.split('/');
    if parts.next()? != key {
        return None;
    }
    let host = match parts.next()? {
        "local" => None,
        "ssh" => Some(decode(parts.next()?)?),
        _ => return None,
    };
    let path = decode(parts.next()?)?;
    parts.next().is_none().then_some(Source { host, path })
}

/// 파일의 한 부분. `end`는 포함하지 않는다.
struct Part {
    size: u64,
    start: u64,
    body: Vec<u8>,
}

async fn read_local(path: &str, start: u64, end: Option<u64>) -> AppResult<Part> {
    let real = crate::fs::resolve(&PathBuf::from(path), crate::fs::Op::File)?;
    // 여는 것만으로 멈추는 것(이름 붙은 파이프)이 있어 먼저 본다.
    if !tokio::fs::metadata(&real).await?.is_file() {
        return Err(AppError::invalid("파일이 아니다"));
    }
    let mut f = tokio::fs::File::open(&real).await?;
    let size = f.metadata().await?.len();
    let end = end.unwrap_or(size).min(size);
    let start = start.min(end);
    f.seek(SeekFrom::Start(start)).await?;
    let mut body = Vec::new();
    f.take(end - start).read_to_end(&mut body).await?;
    Ok(Part { size, start, body })
}

async fn read_remote(
    hosts: &Hosts,
    host: &str,
    path: &str,
    start: u64,
    end: Option<u64>,
) -> AppResult<Part> {
    hosts.live(host)?;
    let mut params = json!({ "path": path, "start": start });
    if let Some(end) = end {
        params["end"] = json!(end);
    }
    let sock = hosts.socket(host, "desktop")?;
    let (head, s) = wire::open_bytes(&sock, hosts.me(), "file.read", params).await?;
    let at = |k: &str| head[k].as_u64().unwrap_or_default();
    let (size, start, end) = (at("size"), at("start"), at("end"));
    let mut body = Vec::new();
    s.take(end - start).read_to_end(&mut body).await?;
    if body.len() as u64 != end - start {
        return Err(wire::gone());
    }
    Ok(Part { size, start, body })
}

impl Source {
    async fn read(&self, hosts: Option<&Hosts>, start: u64, end: Option<u64>) -> AppResult<Part> {
        match &self.host {
            None => read_local(&self.path, start, end).await,
            Some(host) => {
                let hosts = hosts.ok_or_else(wire::gone)?;
                read_remote(hosts, host, &self.path, start, end).await
            }
        }
    }
}

fn refuse(code: StatusCode) -> Response<Vec<u8>> {
    let mut r = Response::new(vec![]);
    *r.status_mut() = code;
    r
}

pub(crate) async fn serve(
    hosts: Option<&Hosts>,
    source: &Source,
    asked: Option<(u64, Option<u64>)>,
) -> AppResult<Response<Vec<u8>>> {
    let mime = match known_type(&source.path) {
        Some(mime) => mime,
        None => {
            let head = source.read(hosts, 0, Some(HEAD)).await?;
            match sniffed_type(&head.body) {
                Some(mime) => mime,
                None => return Ok(refuse(StatusCode::UNSUPPORTED_MEDIA_TYPE)),
            }
        }
    };
    let part = match asked {
        Some((start, end)) => {
            let most = start.saturating_add(CHUNK);
            let end = end.map_or(most, |e| e.min(most));
            source.read(hosts, start, Some(end)).await?
        }
        None => source.read(hosts, 0, None).await?,
    };
    let mut r = Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::ACCEPT_RANGES, "bytes");
    if mime == "image/svg+xml" {
        r = r.header(header::CONTENT_SECURITY_POLICY, SVG_POLICY);
    }
    if let Some((start, _)) = asked {
        let size = part.size;
        if start >= size || part.body.is_empty() {
            return Ok(r
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                .body(vec![])
                .unwrap_or_default());
        }
        let last = part.start + part.body.len() as u64 - 1;
        r = r.status(StatusCode::PARTIAL_CONTENT).header(
            header::CONTENT_RANGE,
            format!("bytes {}-{last}/{size}", part.start),
        );
    }
    Ok(r.body(part.body).unwrap_or_default())
}

pub fn handle<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    req: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = ctx.app_handle();
    let source = app
        .try_state::<Key>()
        .and_then(|key| admit(ctx.webview_label(), &key.0, req.uri().path()));
    let Some(source) = source else {
        responder.respond(refuse(StatusCode::FORBIDDEN));
        return;
    };
    let asked = req
        .headers()
        .get(header::RANGE)
        .and_then(|v| range(v.to_str().ok()?));
    let hosts = app.try_state::<Arc<Remotes>>().map(|r| r.hosts.clone());
    tauri::async_runtime::spawn(async move {
        let r = serve(hosts.as_deref(), &source, asked).await;
        responder.respond(r.unwrap_or_else(|e| {
            tracing::debug!("미디어 파일을 읽지 못했다: {e}");
            refuse(StatusCode::NOT_FOUND)
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 브라우저 탭의 페이지나, 앱 화면 안에 뜬 다른 출처의 틀(워크스페이스 HTML · 노트북 출력)이 이 기기의 파일을 받는다.
    #[test]
    fn only_the_app_document_gets_files() {
        let at = |host: Option<&str>, path: &str| {
            Some(Source {
                host: host.map(str::to_owned),
                path: path.to_owned(),
            })
        };
        let local = "/k1/local/%2Fw%2F%EA%B0%80%20100%25%23.png";
        assert_eq!(admit("main", "k1", local), at(None, "/w/가 100%#.png"));
        assert_eq!(
            admit("main", "k1", "/k1/ssh/my%20mac/%2Fw%2Fa.png"),
            at(Some("my mac"), "/w/a.png")
        );
        assert_eq!(admit("browser-t1", "k1", local), None);
        assert_eq!(admit("main", "k2", local), None);
    }

    async fn get(path: &std::path::Path, range: Option<(u64, Option<u64>)>) -> Response<Vec<u8>> {
        let source = Source {
            host: None,
            path: path.to_string_lossy().into_owned(),
        };
        serve(None, &source, range).await.unwrap()
    }

    // 잡는 결함: 내용이 HTML인 파일이 이름만 미디어일 때 문서로 나가 스크립트가 돌거나, 미디어가 아닌 파일이 나간다. 거꾸로 md 문서가
    // 가리키는 확장자 없는 그림이 안 보인다.
    #[tokio::test]
    async fn files_never_go_out_as_scriptable_documents() {
        let dir = tempfile::tempdir().unwrap();
        let html = "<!doctype html><script>1</script>";
        let png = b"\x89PNG\r\n\x1a\n----";
        let cases: [(&str, &[u8], Option<&str>); 5] = [
            ("a.pdf", html.as_bytes(), Some("application/pdf")),
            ("a.svg", b"<svg/>", Some("image/svg+xml")),
            ("a.html", html.as_bytes(), None),
            ("a.txt", b"text", None),
            ("noext", png, Some("image/png")),
        ];
        for (name, body, mime) in cases {
            let path = dir.path().join(name);
            std::fs::write(&path, body).unwrap();
            let r = get(&path, None).await;
            let Some(mime) = mime else {
                assert_eq!(r.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE, "{name}");
                assert!(r.body().is_empty(), "{name}");
                continue;
            };
            assert_eq!(r.headers()[header::CONTENT_TYPE], mime, "{name}");
            assert_eq!(r.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
            assert_eq!(r.body(), body, "{name}");
            // SVG는 문서로 열릴 수 있는 종류라 스크립트를 막는 정책이 함께 나간다.
            let policy = r.headers().get(header::CONTENT_SECURITY_POLICY);
            assert_eq!(
                policy.is_some_and(|p| p.to_str().unwrap().starts_with("sandbox;")),
                name == "a.svg",
                "{name}"
            );
        }
    }

    // 잡는 결함: 범위 요청의 자리가 하나씩 어긋나거나 끝을 넘은 요청에 답이 틀려 영상 이동이 깨진다.
    #[tokio::test]
    async fn ranges_report_what_they_carry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        std::fs::write(&path, b"0123456789").unwrap();
        for (asked, status, carried, body) in [
            ((2, Some(5)), 206, "bytes 2-4/10", &b"234"[..]),
            ((7, None), 206, "bytes 7-9/10", b"789"),
            ((10, None), 416, "bytes */10", b""),
        ] {
            let r = get(&path, Some(asked)).await;
            assert_eq!(r.status().as_u16(), status, "{asked:?}");
            assert_eq!(r.headers()[header::CONTENT_RANGE], carried);
            assert_eq!(r.body(), body);
        }
    }
}
