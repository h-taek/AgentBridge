//! 원격 파일을 메인 웹뷰에 주는 앱 프로토콜(`abremote://localhost/<호스트>/<경로>`, spec/03 14.1절). 영상 탐색에 쓰는 범위 요청을 받는다.

use std::sync::Arc;

use serde_json::json;
use tauri::http::{Request, Response, StatusCode, header};
use tauri::utils::mime_type::MimeType;
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};
use tokio::io::AsyncReadExt;

use super::{Remotes, wire};
use crate::error::{AppError, AppResult};

pub const SCHEME: &str = "abremote";
/// 범위 요청 하나에 주는 상한. 웹 엔진이 이어서 다시 부른다.
const CHUNK: u64 = 4 * 1024 * 1024;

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

async fn serve(remotes: &Remotes, req: &Request<Vec<u8>>) -> AppResult<Response<Vec<u8>>> {
    let bad = || AppError::invalid("주소가 올바르지 않다");
    let (host, path) = req.uri().path()[1..].split_once('/').ok_or_else(bad)?;
    let (host, path) = (decode(host).ok_or_else(bad)?, decode(path).ok_or_else(bad)?);
    remotes.hosts.live(&host)?;
    let asked = req
        .headers()
        .get(header::RANGE)
        .and_then(|v| range(v.to_str().ok()?));
    let mut params = json!({ "path": path });
    if let Some((start, end)) = asked {
        let most = start.saturating_add(CHUNK);
        params["start"] = json!(start);
        params["end"] = json!(end.map_or(most, |e| e.min(most)));
    }
    let sock = remotes.hosts.socket(&host, "desktop")?;
    let (head, s) = wire::open_bytes(&sock, remotes.hosts.me(), "file.read", params).await?;
    let at = |k: &str| head[k].as_u64().unwrap_or_default();
    let (size, start, end) = (at("size"), at("start"), at("end"));
    let mut body = Vec::new();
    s.take(end - start).read_to_end(&mut body).await?;
    if body.len() as u64 != end - start {
        return Err(wire::gone());
    }
    let mut r = Response::builder()
        .header(header::CONTENT_TYPE, MimeType::parse(&body, &path))
        .header(header::ACCEPT_RANGES, "bytes");
    if asked.is_some() {
        if start >= size {
            return Ok(r
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                .body(vec![])
                .unwrap_or_default());
        }
        r = r.status(StatusCode::PARTIAL_CONTENT).header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{size}", end - 1),
        );
    }
    Ok(r.body(body).unwrap_or_default())
}

/// 메인 웹뷰만 쓴다(브라우저 탭의 페이지가 원격 파일을 읽지 못하게).
pub fn handle<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    req: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let refuse = |code: StatusCode| {
        let mut r = Response::new(vec![]);
        *r.status_mut() = code;
        r
    };
    let remotes = ctx.app_handle().try_state::<Arc<Remotes>>();
    let (true, Some(remotes)) = (ctx.webview_label() == "main", remotes) else {
        responder.respond(refuse(StatusCode::FORBIDDEN));
        return;
    };
    let remotes = remotes.inner().clone();
    tauri::async_runtime::spawn(async move {
        let r = serve(&remotes, &req).await;
        responder.respond(r.unwrap_or_else(|e| {
            tracing::debug!("원격 파일을 읽지 못했다: {e}");
            refuse(StatusCode::NOT_FOUND)
        }));
    });
}
