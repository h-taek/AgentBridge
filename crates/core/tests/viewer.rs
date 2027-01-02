//! 뷰어 통합 시험(plan 2-6): 줄 도장·경로 판정·HTTP 서빙은 동결한 정답 파일(`golden/viewer/`)과 비교한다. 정답을 만든 생성기(`scripts/golden`)는 지웠다(이력 ed5627d). 정답은 동결본이다.
//! 감시(rename·삭제·이웃·.tmp·내보낸 파일)와 닫기·연결 끊김은 실제 파일 변경과 `viewer.fileChanged` 이벤트로 본다.
//! 서버 출처 `http://127.0.0.1:<port>`는 정답과 같게 `<origin>`으로 가린다.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Client, TestCore};
use ergane_core::assets::PICKER_JS;
use ergane_core::viewer::path::{resolve_serve_path, resolve_served_page};
use ergane_core::viewer::stamp::stamp_lines;
use ergane_core::viewer::{self, OpenGate};
use serde_json::{Value, json};

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/viewer");
const EVENT_WAIT: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_millis(1500);

fn golden(name: &str) -> Value {
    let text = std::fs::read_to_string(format!("{GOLDEN}/{name}")).expect("golden");
    serde_json::from_str(&text).expect("golden json")
}

// ─── 정답 대조 ───

#[test]
fn golden_stamp_lines() {
    let g = golden("stamp.json");
    let cases = g["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for c in cases {
        let input = c["input"].as_str().unwrap();
        let want = c["output"].as_str().unwrap();
        assert_eq!(stamp_lines(input), want, "줄 도장 {}", c["name"]);
    }
}

#[test]
fn golden_resolve_paths() {
    let g = golden("resolve.json");
    let root = PathBuf::from(g["root"].as_str().unwrap());
    for c in g["cases"].as_array().unwrap() {
        let url = c["url"].as_str().unwrap();
        let want = c["path"].as_str().map(PathBuf::from);
        assert_eq!(resolve_serve_path(&root, url), want, "경로 판정 {url:?}");
    }
    for c in g["servedCases"].as_array().unwrap() {
        let url = c["url"].as_str().unwrap();
        let served: std::collections::HashSet<PathBuf> = c["served"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| PathBuf::from(s.as_str().unwrap()))
            .collect();
        let want = c["file"].as_str().map(PathBuf::from);
        assert_eq!(
            resolve_served_page(&root, url, &served),
            want,
            "내보낸 페이지 {url:?}"
        );
    }
}

/// 정답의 `files`·`outside`·`links`로 임시 폴더를 만든다. 반환: (루트, 바깥 폴더 경로 base).
fn materialize(g: &Value, base: &Path) -> PathBuf {
    let root = base.join("root");
    let outside = base.join("outside");
    for (rel, body) in g["files"].as_object().unwrap() {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body.as_str().unwrap()).unwrap();
    }
    for (rel, body) in g["outside"].as_object().unwrap() {
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join(rel), body.as_str().unwrap()).unwrap();
    }
    for l in g["links"].as_array().unwrap() {
        let at = root.join(l["at"].as_str().unwrap());
        ergane_platform::testing::symlink(l["to"].as_str().unwrap(), at).unwrap();
    }
    root
}

struct Resp {
    status: u16,
    content_type: Option<String>,
    body: Vec<u8>,
}

/// 날 것의 HTTP/1.1 요청 한 번. `host`가 `None`이면 Host 헤더를 보내지 않는다.
fn raw(port: u16, method: &str, path: &str, host: Option<&str>) -> Resp {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let host_line = host.map(|h| format!("Host: {h}\r\n")).unwrap_or_default();
    let req = format!("{method} {path} HTTP/1.1\r\n{host_line}Connection: close\r\n\r\n");
    s.write_all(req.as_bytes()).unwrap();
    let mut all = Vec::new();
    s.read_to_end(&mut all).unwrap();
    let split = all
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("header end");
    let head = String::from_utf8_lossy(&all[..split]).into_owned();
    let status: u16 = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    let content_type = head
        .lines()
        .find_map(|l| {
            l.strip_prefix("Content-Type: ")
                .or_else(|| l.strip_prefix("content-type: "))
        })
        .map(str::to_owned);
    Resp {
        status,
        content_type,
        body: all[split + 4..].to_vec(),
    }
}

#[test]
fn golden_serve_http() {
    let g = golden("serve.json");
    let base = tempfile::tempdir().unwrap();
    let root = materialize(&g, base.path());
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let tc = TestCore::start().await;
        let mut host = tc.host().await;
        let opened = host
            .request(
                "viewer.open",
                json!({ "root": root, "file": "index.html", "webviewOrigin": "http://127.0.0.1:0" }),
            )
            .await
            .expect("open");
        let origin = opened["url"]
            .as_str()
            .unwrap()
            .rsplit_once('/')
            .unwrap()
            .0
            .to_owned();
        let port: u16 = origin.rsplit(':').next().unwrap().parse().unwrap();
        for c in g["cases"].as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            let host_hdr = match c["host"].as_str().unwrap() {
                "ok" => Some(format!("127.0.0.1:{port}")),
                "evil" => Some("evil.example".to_owned()),
                _ => None,
            };
            let r = raw(
                port,
                c["method"].as_str().unwrap(),
                c["path"].as_str().unwrap(),
                host_hdr.as_deref(),
            );
            assert_eq!(
                r.status as u64,
                c["status"].as_u64().unwrap(),
                "상태 {name}"
            );
            let want_ct = c["contentType"].as_str().map(str::to_owned);
            assert_eq!(r.content_type, want_ct, "형식 {name}");
            if let Some(want_body) = c["body"].as_str() {
                let body = String::from_utf8(r.body.clone())
                    .unwrap()
                    .replace("http://127.0.0.1:0", "<origin>")
                    .replace(&origin, "<origin>");
                assert_eq!(body, want_body, "본문 {name}");
            } else if c["method"] != "HEAD" {
                assert_eq!(
                    r.body.len() as u64,
                    c["bodyBytes"].as_u64().unwrap(),
                    "길이 {name}"
                );
            }
            if name == "picker-js" {
                assert_eq!(r.body, PICKER_JS.as_bytes(), "짚기 스크립트 본문");
            }
        }
        host.request("viewer.close", json!({ "viewerId": opened["viewerId"] }))
            .await
            .unwrap();
    });
}

// ─── 감시·닫기·연결 끊김 (실제 파일과 viewer.fileChanged 이벤트) ───

struct Page {
    host: Client,
    viewer_id: String,
    port: u16,
    root: PathBuf,
    _base: tempfile::TempDir,
}

/// 루트에 `page.html`·`style.css`·`neighbor.txt`를 두고 뷰어를 열어 페이지와 CSS를 내보낸 뒤 감시 대상으로 넣는다.
async fn open_page(tc: &TestCore) -> Page {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("page.html"),
        "<p>one</p>\n<link rel=\"stylesheet\" href=\"style.css\">",
    )
    .unwrap();
    std::fs::write(root.join("style.css"), "p{color:red}").unwrap();
    std::fs::write(root.join("neighbor.txt"), "n").unwrap();
    let mut host = tc.host().await;
    let opened = host
        .request("viewer.open", json!({ "root": root, "file": "page.html" }))
        .await
        .expect("open");
    let url = opened["url"].as_str().unwrap().to_owned();
    let port: u16 = url
        .split('/')
        .nth(2)
        .unwrap()
        .rsplit(':')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let viewer_id = opened["viewerId"].as_str().unwrap().to_owned();
    assert_eq!(
        raw(
            port,
            "GET",
            "/page.html",
            Some(&format!("127.0.0.1:{port}"))
        )
        .status,
        200
    );
    assert_eq!(
        raw(
            port,
            "GET",
            "/style.css",
            Some(&format!("127.0.0.1:{port}"))
        )
        .status,
        200
    );
    let resolved = host
        .request(
            "viewer.resolve",
            json!({ "viewerId": viewer_id, "url": "/page.html" }),
        )
        .await
        .expect("resolve");
    let real = ergane_platform::path::real(&root)
        .unwrap()
        .join("page.html");
    assert_eq!(resolved["file"], ergane_platform::path::stored(&real));
    Page {
        host,
        viewer_id,
        port,
        root,
        _base: base,
    }
}

async fn expect_change(p: &mut Page) {
    let ev = p
        .host
        .next_event_named("viewer.fileChanged", EVENT_WAIT)
        .await;
    let ev = ev.expect("viewer.fileChanged 이벤트가 와야 한다");
    assert_eq!(ev["params"]["viewerId"], p.viewer_id.as_str());
}

async fn expect_quiet(p: &mut Page) {
    assert!(
        p.host
            .next_event_named("viewer.fileChanged", QUIET)
            .await
            .is_none(),
        "이벤트가 오면 안 된다"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn watch_notifies_on_atomic_rename_of_exported_css() {
    let tc = TestCore::start().await;
    let mut p = open_page(&tc).await;
    for i in 0..3 {
        let tmp = p.root.join(format!("style.css.{i}.tmp"));
        std::fs::write(&tmp, format!("p{{color:rgb({i},0,0)}}")).unwrap();
        std::fs::rename(&tmp, p.root.join("style.css")).unwrap();
    }
    expect_change(&mut p).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn watch_notifies_on_delete_then_recreate() {
    let tc = TestCore::start().await;
    let mut p = open_page(&tc).await;
    std::fs::remove_file(p.root.join("style.css")).unwrap();
    expect_change(&mut p).await;
    std::fs::write(p.root.join("style.css"), "p{color:blue}").unwrap();
    expect_change(&mut p).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn watch_ignores_neighbor_and_tmp_files() {
    let tc = TestCore::start().await;
    let mut p = open_page(&tc).await;
    std::fs::write(p.root.join("neighbor.txt"), "changed").unwrap();
    std::fs::write(p.root.join("style.css.9.tmp"), "x").unwrap();
    expect_quiet(&mut p).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn close_stops_events() {
    let tc = TestCore::start().await;
    let mut p = open_page(&tc).await;
    p.host
        .request("viewer.close", json!({ "viewerId": p.viewer_id }))
        .await
        .expect("close");
    std::fs::write(p.root.join("style.css"), "p{color:green}").unwrap();
    expect_quiet(&mut p).await;
    let gone = p
        .host
        .request(
            "viewer.resolve",
            json!({ "viewerId": p.viewer_id, "url": "/page.html" }),
        )
        .await;
    assert_eq!(gone.unwrap_err()["data"]["kind"], "not-found");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_detach_closes_server() {
    let tc = TestCore::start().await;
    let p = open_page(&tc).await;
    let port = p.port;
    drop(p.host);
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_err() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "화면이 끊긴 뒤에도 서버가 닫히지 않았다"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn open_rejects_file_outside_root() {
    let tc = TestCore::start().await;
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("ws");
    let outside = base.path().join("out.html");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(&outside, "<p>x</p>").unwrap();
    let mut host = tc.host().await;
    let err = host
        .request("viewer.open", json!({ "root": root, "file": outside }))
        .await
        .unwrap_err();
    assert_eq!(err["data"]["kind"], "invalid");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn watch_follows_resources_requested_after_resolve() {
    let tc = TestCore::start().await;
    let mut p = open_page(&tc).await;
    // 페이지 확인 뒤에 로드되는 CSS와 이미지(지연 로드 상황)
    std::fs::write(p.root.join("lazy.png"), "PNG1").unwrap();
    std::fs::write(p.root.join("lazy.css"), "p{}").unwrap();
    assert_eq!(
        raw(
            p.port,
            "GET",
            "/lazy.css",
            Some(&format!("127.0.0.1:{}", p.port))
        )
        .status,
        200
    );
    assert_eq!(
        raw(
            p.port,
            "GET",
            "/lazy.png",
            Some(&format!("127.0.0.1:{}", p.port))
        )
        .status,
        200
    );
    std::fs::write(p.root.join("lazy.css"), "p{color:blue}").unwrap();
    expect_change(&mut p).await;
    std::fs::write(p.root.join("lazy.png"), "PNG2").unwrap();
    expect_change(&mut p).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn webview_origin_is_used_and_escaped_in_picker_tag() {
    let tc = TestCore::start().await;
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("page.html"), "<p>x</p>").unwrap();
    let mut host = tc.host().await;
    let opened = host
        .request(
            "viewer.open",
            json!({ "root": root, "file": "page.html", "webviewOrigin": "vscode-webview://a\"><script>x</script>" }),
        )
        .await
        .expect("open");
    let port: u16 = opened["url"]
        .as_str()
        .unwrap()
        .split('/')
        .nth(2)
        .unwrap()
        .rsplit(':')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let body = String::from_utf8(
        raw(
            port,
            "GET",
            "/page.html",
            Some(&format!("127.0.0.1:{port}")),
        )
        .body,
    )
    .unwrap();
    assert!(
        body.contains(
            r#"data-ab-origin="vscode-webview://a&quot;&gt;&lt;script&gt;x&lt;/script&gt;""#
        ),
        "{body}"
    );
    assert!(!body.contains("\"><script>x"));
}

// 잡는 결함: webviewOrigin 없이 연 HTML에도 짚기 태그가 들어가 iframe 전용 동작이 실행된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn html_without_webview_origin_has_no_picker_tag() {
    let tc = TestCore::start().await;
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("page.html"), "<p>x</p>").unwrap();
    let mut host = tc.host().await;
    let opened = host
        .request("viewer.open", json!({ "root": root, "file": "page.html" }))
        .await
        .expect("open");
    let port: u16 = opened["url"]
        .as_str()
        .unwrap()
        .split('/')
        .nth(2)
        .unwrap()
        .rsplit(':')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let body = String::from_utf8(
        raw(
            port,
            "GET",
            "/page.html",
            Some(&format!("127.0.0.1:{port}")),
        )
        .body,
    )
    .unwrap();
    assert!(body.contains("data-ab-line=\"1\""), "{body}");
    assert!(!body.contains("/__ergane/picker.js"), "{body}");
}

// 잡는 결함(2차 검토): open이 등록 전에 화면이 끊기면 서버와 감시가 남는다. 장벽으로 "서버를 띄운 뒤, 등록 전"에
// 끊김을 고정한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_detach_during_open_closes_new_server() {
    let gate = OpenGate::new();
    let tc = TestCore::start_with(|r| viewer::register_with_gate(r, Some(gate.clone()))).await;
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("page.html"), "<p>x</p>").unwrap();

    let mut host = tc.host().await;
    let line = json!({
        "jsonrpc": "2.0",
        "id": 9001,
        "method": "viewer.open",
        "params": { "root": root, "file": "page.html" }
    });
    host.send_raw(format!("{line}\n").as_bytes()).await.unwrap();
    gate.reached.wait().await; // open이 서버를 띄우고 등록 직전에 멈춘다
    let port = gate.started_port().expect("서버가 떠 있어야 한다");
    drop(host);
    let deadline = Instant::now() + Duration::from_secs(3);
    while tc.core.host_count() != 0 {
        assert!(Instant::now() < deadline, "화면이 떨어지지 않았다");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    gate.proceed.wait().await; // 끊긴 뒤 등록으로 간다
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_err() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "끊긴 화면의 open이 만든 서버가 남았다"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn get_ok(port: u16, path: &str) {
    assert_eq!(
        raw(port, "GET", path, Some(&format!("127.0.0.1:{port}"))).status,
        200,
        "GET {path}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn watch_drops_previous_page_resources_after_navigation() {
    let tc = TestCore::start().await;
    let mut p = open_page(&tc).await;
    // 두 번째 페이지와 그 CSS
    std::fs::write(
        p.root.join("page2.html"),
        "<p>two</p><link rel=\"stylesheet\" href=\"css2.css\">",
    )
    .unwrap();
    std::fs::write(p.root.join("css2.css"), "p{}").unwrap();
    get_ok(p.port, "/page2.html");
    get_ok(p.port, "/css2.css");
    p.host
        .request(
            "viewer.resolve",
            json!({ "viewerId": p.viewer_id, "url": "/page2.html" }),
        )
        .await
        .expect("resolve page2");
    tokio::time::sleep(QUIET).await; // 설정 중 쓴 파일의 늦은 이벤트를 흘려보낸다
    // 지난 페이지의 CSS는 더 이상 감시하지 않는다
    std::fs::write(p.root.join("style.css"), "p{color:green}").unwrap();
    expect_quiet(&mut p).await;
    // 현재 페이지의 CSS는 감시한다
    std::fs::write(p.root.join("css2.css"), "p{color:navy}").unwrap();
    expect_change(&mut p).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn watch_set_is_capped_so_requests_do_not_pile_up() {
    let tc = TestCore::start().await;
    let mut p = open_page(&tc).await;
    // 페이지 확인 뒤 600개 파일을 요청한다. 감시 집합은 상한(500)에서 멈춘다.
    for i in 0..600 {
        std::fs::write(p.root.join(format!("f{i}.png")), "x").unwrap();
    }
    for i in 0..600 {
        get_ok(p.port, &format!("/f{i}.png"));
    }
    tokio::time::sleep(QUIET).await; // 설정 중 쓴 파일의 늦은 이벤트를 흘려보낸다
    // 상한을 넘은 뒤에 요청한 파일은 감시하지 않는다
    std::fs::write(p.root.join("f599.png"), "changed").unwrap();
    expect_quiet(&mut p).await;
    // 상한 안에 든 파일은 여전히 감시한다
    std::fs::write(p.root.join("f0.png"), "changed").unwrap();
    expect_change(&mut p).await;
}

/// 날 것의 요청 한 번의 응답 머리(상태 줄과 헤더). `extra`는 요청 헤더 줄들(`\r\n` 포함)이다.
fn raw_head(port: u16, method: &str, path: &str, extra: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}Connection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).unwrap();
    let mut all = Vec::new();
    s.read_to_end(&mut all).unwrap();
    let split = all
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("header end");
    String::from_utf8_lossy(&all[..split]).into_owned()
}

// 잡는 결함(spec/02 5.4): 뷰어 서버가 CORS 허용 헤더를 내면 다른 출처의 웹 페이지가 사용자의 프로젝트 파일을 읽어 가고,
// 모든 인터페이스에 묶이면 같은 네트워크의 남이 그 파일을 읽는다.
#[tokio::test(flavor = "multi_thread")]
async fn viewer_server_sends_no_cors_headers_and_listens_on_loopback_only() {
    let tc = TestCore::start().await;
    let p = open_page(&tc).await;
    let evil = "Origin: http://evil.example\r\n";
    for (method, path, extra) in [
        ("GET", "/page.html", evil.to_owned()),
        ("GET", "/style.css", evil.to_owned()),
        ("GET", "/missing.html", evil.to_owned()),
        (
            "OPTIONS",
            "/page.html",
            format!("{evil}Access-Control-Request-Method: GET\r\n"),
        ),
    ] {
        let head = raw_head(p.port, method, path, &extra).to_ascii_lowercase();
        assert!(!head.contains("access-control-"), "{method} {path}: {head}");
    }

    let (tool, args) = if cfg!(windows) {
        ("netstat", ["-a", "-n", "-p", "tcp"])
    } else {
        ("lsof", ["-nP", "-iTCP", "-sTCP:LISTEN", "-a"])
    };
    let out = std::process::Command::new(tool)
        .args(args)
        .output()
        .expect(tool);
    let text = String::from_utf8_lossy(&out.stdout);
    let listens: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("LISTEN"))
        .flat_map(str::split_whitespace)
        .filter(|w| w.ends_with(&format!(":{}", p.port)))
        .collect();
    assert!(!listens.is_empty(), "듣는 소켓을 찾지 못했다: {text}");
    for l in listens {
        assert_eq!(l, format!("127.0.0.1:{}", p.port));
    }
}
