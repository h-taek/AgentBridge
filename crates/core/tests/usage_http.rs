//! List B: vendor HTTP behavior against a local socket, without launching any harness.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use agentbridge_core::{
    harness::Harness,
    types::UsageStatus,
    usage::{RefreshOutcome, Ticket, fetch_one, http_client},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
};

type Reply = Box<dyn Fn(&str) -> Vec<u8> + Send + Sync>;

struct Server {
    url: String,
    calls: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn start(route: impl FnOnce(&str) -> Reply) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let reply = route(&url);
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let task = tokio::spawn(async move {
            loop {
                let (mut conn, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut chunk = [0; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = conn.read(&mut chunk).await.unwrap();
                    if n == 0 {
                        break;
                    }
                    request.extend_from_slice(&chunk[..n]);
                }
                count.fetch_add(1, Ordering::SeqCst);
                let response = reply(&String::from_utf8_lossy(&request));
                // A size limiter may close the connection during the write.
                let _ = conn.write_all(&response).await;
            }
        });
        Self { url, calls, task }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

fn response(status: &str, headers: &str, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status}\r\nConnection: close\r\n{headers}\r\n{body}").into_bytes()
}

fn usage_body() -> &'static str {
    r#"{"five_hour":{"utilization":17}}"#
}

fn ticket(token: &str) -> Ticket {
    Ticket {
        access_token: token.to_owned(),
        ..Ticket::default()
    }
}

async fn lookup(server: &Server) -> UsageStatus {
    let client = http_client().unwrap();
    fetch_one(
        Harness::Claude,
        || std::future::ready(Some(ticket("fixture"))),
        || async { panic!("this response must not refresh credentials") },
        |ticket| client.get(&server.url).bearer_auth(&ticket.access_token),
    )
    .await
    .unwrap()
    .unwrap()
    .status
}

#[tokio::test]
async fn rejects_a_body_over_one_mib_without_content_length() {
    let server = Server::start(|_| {
        Box::new(|_| {
            let mut body = usage_body().to_owned();
            body.push_str(&" ".repeat(1024 * 1024 + 1 - body.len()));
            // The body would normalize successfully if read without a size cap.
            response("200 OK", "", &body)
        })
    })
    .await;
    assert_eq!(lookup(&server).await, UsageStatus::Unsupported);
    assert_eq!(server.calls(), 1);
}

#[tokio::test]
async fn refuses_to_follow_redirects() {
    let server = Server::start(|url| {
        let location = format!("Location: {url}/redirect-target\r\n");
        Box::new(move |request| {
            if request.starts_with("GET /redirect-target ") {
                response("200 OK", "", usage_body())
            } else {
                response("302 Found", &location, "")
            }
        })
    })
    .await;
    assert_eq!(lookup(&server).await, UsageStatus::Unavailable);
    assert_eq!(server.calls(), 1);
}

#[tokio::test]
async fn unauthorized_refreshes_once_and_retries_with_the_reread_token() {
    for accepts_renewed in [true, false] {
        let server = Server::start(|_| {
            Box::new(move |request| {
                let request = request.to_ascii_lowercase();
                if accepts_renewed && request.contains("\r\nauthorization: bearer renewed\r\n") {
                    response("200 OK", "", usage_body())
                } else {
                    response("401 Unauthorized", "", "")
                }
            })
        })
        .await;
        let client = http_client().unwrap();
        let renewals = AtomicUsize::new(0);
        let snap = fetch_one(
            Harness::Claude,
            || {
                std::future::ready(Some(ticket(if renewals.load(Ordering::SeqCst) == 0 {
                    "old"
                } else {
                    "renewed"
                })))
            },
            || async {
                renewals.fetch_add(1, Ordering::SeqCst);
                RefreshOutcome::Finished
            },
            |ticket| client.get(&server.url).bearer_auth(&ticket.access_token),
        )
        .await
        .unwrap()
        .unwrap();
        if accepts_renewed {
            assert_eq!(snap.status, UsageStatus::Ok);
            assert_eq!(snap.windows[0].used_percent, 17.0);
        } else {
            assert_eq!(snap.status, UsageStatus::Unauthenticated);
        }
        assert_eq!(renewals.load(Ordering::SeqCst), 1);
        assert_eq!(server.calls(), 2);
    }
}
