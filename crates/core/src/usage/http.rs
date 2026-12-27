use std::future::Future;
use std::time::Duration;

use reqwest::{Client, RequestBuilder, StatusCode, header::USER_AGENT};

use crate::{
    error::CoreError,
    harness::Harness,
    types::{UsageSnapshot, UsageStatus},
};

use super::{Ticket, boxed, normalize, now_ms};

const MAX_BODY_BYTES: usize = 1024 * 1024;

pub fn http_client() -> Result<Client, CoreError> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|err| {
            tracing::warn!(
                reason = error_kind(&err),
                "사용량 HTTP 클라이언트를 만들지 못했다"
            );
            CoreError::failed("사용량 HTTP 클라이언트를 만들지 못했다")
        })
}

// 헤더는 각 CLI가 실제로 보내는 것에 맞춘 고정값이다. 발행 전에 `scripts/compare-usage-requests.mjs`로 CLI와 견준다.
pub(super) fn request(
    client: &Client,
    cli: Harness,
    agy_base: Option<&str>,
    ticket: &Ticket,
) -> RequestBuilder {
    let req = match cli {
        Harness::Claude => client
            .get("https://api.anthropic.com/api/oauth/usage")
            .header("anthropic-beta", "oauth-2025-04-20")
            .header(USER_AGENT, "claude-cli/2.1.358 (external, sdk-cli)"),
        Harness::Codex => {
            let req = client
                .get("https://chatgpt.com/backend-api/wham/usage")
                .header(USER_AGENT, "codex-tui/0.180.0 (Mac OS 27.2.1; arm64)");
            if let Some(account) = &ticket.account_id {
                req.header("ChatGPT-Account-Id", account)
            } else {
                req
            }
        }
        Harness::Opencode | Harness::Hermes => unreachable!("사용량을 조회하지 않는다"),
        Harness::Agy => {
            let base = agy_base
                .filter(|s| !s.is_empty())
                .unwrap_or("https://daily-cloudcode-pa.googleapis.com");
            client
                .post(format!(
                    "{}/v1internal:retrieveUserQuotaSummary",
                    base.trim_end_matches('/')
                ))
                .header(
                    USER_AGENT,
                    "antigravity/cli/1.6.4 (aidev_client; os_type=darwin; arch=arm64; cl=1051926885; auth_method=consumer)",
                )
                // 이 헤더가 없으면 서버가 때에 따라 한도 대신 모델마다 100%인 목록을 준다(research/06).
                .header("X-Aicode-Account-Track", "consumer")
                .header("Content-Type", "application/json")
                .body("{}")
        }
    };
    req.bearer_auth(&ticket.access_token)
}

enum Attempt {
    Normalized(UsageSnapshot),
    Status(UsageStatus),
}

// Log only fixed classifications and the numeric status. An HTTP error can
// contain the URL, and a JSON error can depend on the contents of the body.
fn error_kind(err: &reqwest::Error) -> &'static str {
    if err.is_timeout() {
        "timeout"
    } else if err.is_builder() {
        "builder"
    } else if err.is_connect() {
        "connect"
    } else if err.is_body() {
        "body"
    } else if err.is_decode() {
        "decode"
    } else {
        "request"
    }
}

fn log_failure(cli: Harness, status: UsageStatus, reason: &'static str, http: Option<StatusCode>) {
    tracing::warn!(
        harness = %cli,
        usage_status = ?status,
        http_status = http.map(|code| code.as_u16()),
        reason,
        "사용량 HTTP 조회 실패"
    );
}

async fn attempt(cli: Harness, req: RequestBuilder) -> Attempt {
    match req.send().await {
        Ok(response) => read_response(cli, response).await,
        Err(err) => {
            let status = UsageStatus::Unavailable;
            log_failure(cli, status, error_kind(&err), err.status());
            Attempt::Status(status)
        }
    }
}

async fn read_response(cli: Harness, mut response: reqwest::Response) -> Attempt {
    use UsageStatus::{Unauthenticated, Unavailable, Unsupported};
    let fail = |status, reason, http| {
        log_failure(cli, status, reason, http);
        Attempt::Status(status)
    };
    let http = Some(response.status());
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            return fail(Unauthenticated, "http_status", http);
        }
        status if !status.is_success() => return fail(Unavailable, "http_status", http),
        _ => {}
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if chunk.len() <= MAX_BODY_BYTES - bytes.len() => {
                bytes.extend_from_slice(&chunk)
            }
            Ok(Some(_)) => return fail(Unsupported, "body_too_large", http),
            Ok(None) => break,
            Err(err) => return fail(Unavailable, error_kind(&err), http),
        }
    }
    let raw = match serde_json::from_slice(&bytes) {
        Ok(raw) => raw,
        Err(_) => return fail(Unsupported, "invalid_json", http),
    };
    let snapshot = normalize(cli, &raw, now_ms());
    if snapshot.status == Unsupported {
        log_failure(cli, Unsupported, "unrecognized_response", http);
    }
    Attempt::Normalized(snapshot)
}

/// Runs one vendor lookup with at most one credential renewal. The caller pairs
/// the request builder with the redirect-disabled client from [http_client].
pub async fn fetch_one<R, F>(
    cli: Harness,
    mut read: impl FnMut() -> R,
    refresh: impl FnOnce() -> F,
    request: impl Fn(&Ticket) -> RequestBuilder,
) -> Result<Option<UsageSnapshot>, RefreshInProgress>
where
    R: Future<Output = Option<Ticket>>,
    F: Future<Output = RefreshOutcome>,
{
    use UsageStatus::Unauthenticated;
    let Some(mut ticket) = boxed(&mut read).await else {
        return Ok(None);
    };
    let mut refresh = Some(refresh);
    if ticket.expires_at.is_some_and(|expires| expires <= now_ms()) {
        if boxed(refresh.take().expect("one refresh")).await == RefreshOutcome::InProgress {
            return Err(RefreshInProgress);
        }
        let Some(renewed) = boxed(&mut read).await else {
            log_failure(
                cli,
                Unauthenticated,
                "credential_missing_after_refresh",
                None,
            );
            return Ok(Some(failed(cli, Unauthenticated, ticket)));
        };
        ticket = renewed;
    }
    let mut result = boxed(|| attempt(cli, request(&ticket))).await;
    if matches!(result, Attempt::Status(Unauthenticated))
        && let Some(refresh) = refresh
    {
        if boxed(refresh).await == RefreshOutcome::InProgress {
            return Err(RefreshInProgress);
        }
        let Some(renewed) = boxed(&mut read).await else {
            log_failure(
                cli,
                Unauthenticated,
                "credential_missing_after_refresh",
                None,
            );
            return Ok(Some(failed(cli, Unauthenticated, ticket)));
        };
        ticket = renewed;
        result = boxed(|| attempt(cli, request(&ticket))).await;
    }
    Ok(Some(match result {
        Attempt::Normalized(mut snap) => {
            snap.plan_name = ticket.plan_name.or(snap.plan_name);
            snap
        }
        Attempt::Status(status) => failed(cli, status, ticket),
    }))
}

fn failed(cli: Harness, status: UsageStatus, ticket: Ticket) -> UsageSnapshot {
    UsageSnapshot {
        cli,
        status,
        fetched_at: now_ms(),
        plan_name: ticket.plan_name,
        windows: Vec::new(),
        groups: None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RefreshOutcome {
    Finished,
    InProgress,
}

#[derive(Debug)]
pub struct RefreshInProgress;

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[tokio::test]
    async fn http_failure_logs_status_or_kind_without_secrets() {
        use std::{
            io::Write,
            sync::{Arc, Mutex},
        };
        #[derive(Clone)]
        struct Log(Arc<Mutex<Vec<u8>>>);
        impl Write for Log {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().write(bytes)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let bytes = Arc::new(Mutex::new(Vec::new()));
        let log = Log(bytes.clone());
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(move || log.clone())
            .finish();
        let _scope = tracing::subscriber::set_default(subscriber);

        let secret = "fixture-secret-token";
        let result = attempt(
            Harness::Claude,
            http_client().unwrap().get(secret).bearer_auth(secret),
        )
        .await;
        assert!(matches!(result, Attempt::Status(UsageStatus::Unavailable)));
        for (status, expected) in [
            (429, UsageStatus::Unavailable),
            (401, UsageStatus::Unauthenticated),
            (200, UsageStatus::Unsupported),
        ] {
            let response = axum::http::Response::builder()
                .status(status)
                .body("fixture-private-body")
                .unwrap();
            let result = read_response(Harness::Claude, response.into()).await;
            assert!(matches!(result, Attempt::Status(status) if status == expected));
        }
        let logged = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert!(
            logged.contains("claude") && logged.contains("builder"),
            "{logged}"
        );
        assert!(
            logged.contains("http_status=429") && logged.contains("http_status=401"),
            "{logged}"
        );
        assert!(logged.contains("invalid_json"), "{logged}");
        assert!(
            !logged.contains(secret) && !logged.contains("fixture-private-body"),
            "{logged}"
        );
    }

    #[test]
    fn vendor_requests_keep_endpoint_and_account_specific_headers() {
        let client = http_client().unwrap();
        let ticket = Ticket {
            access_token: "fixture".to_owned(),
            account_id: Some("account".to_owned()),
            ..Ticket::default()
        };
        let claude = request(&client, Harness::Claude, None, &ticket)
            .build()
            .unwrap();
        assert_eq!(
            claude.url().as_str(),
            "https://api.anthropic.com/api/oauth/usage"
        );
        assert_eq!(claude.headers()["anthropic-beta"], "oauth-2025-04-20");
        let codex = request(&client, Harness::Codex, None, &ticket)
            .build()
            .unwrap();
        assert_eq!(
            codex.url().as_str(),
            "https://chatgpt.com/backend-api/wham/usage"
        );
        assert_eq!(codex.headers()["chatgpt-account-id"], "account");
        let agy = request(
            &client,
            Harness::Agy,
            Some("https://example.test///"),
            &ticket,
        )
        .build()
        .unwrap();
        assert_eq!(agy.method(), reqwest::Method::POST);
        assert_eq!(
            agy.url().as_str(),
            "https://example.test/v1internal:retrieveUserQuotaSummary"
        );
        assert_eq!(agy.headers()["x-aicode-account-track"], "consumer");
        assert_eq!(
            agy.body().and_then(reqwest::Body::as_bytes),
            Some(b"{}".as_slice())
        );
    }

    #[tokio::test]
    async fn expired_agy_credentials_are_renewed_before_any_http_request() {
        let refreshed = Cell::new(false);
        let snap = fetch_one(
            Harness::Agy,
            || {
                std::future::ready((!refreshed.get()).then(|| Ticket {
                    access_token: "stale".to_owned(),
                    expires_at: Some(0),
                    ..Ticket::default()
                }))
            },
            || async {
                refreshed.set(true);
                RefreshOutcome::Finished
            },
            |_| panic!("a request with the stale token must never be constructed"),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(refreshed.get());
        assert_eq!(snap.status, UsageStatus::Unauthenticated);
    }
}
