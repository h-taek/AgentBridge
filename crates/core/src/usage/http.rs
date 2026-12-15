use std::future::Future;
use std::time::Duration;

use reqwest::{Client, RequestBuilder, StatusCode, header::USER_AGENT};

use crate::{
    error::CoreError,
    harness::Harness,
    types::{UsageSnapshot, UsageStatus},
};

use super::{Ticket, normalize, now_ms};

const MAX_BODY_BYTES: usize = 1024 * 1024;

pub fn http_client() -> Result<Client, CoreError> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| CoreError::failed("사용량 HTTP 클라이언트를 만들지 못했다"))
}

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
            .header(USER_AGENT, "claude-code/2.1.0"),
        Harness::Codex => {
            let req = client
                .get("https://chatgpt.com/backend-api/wham/usage")
                .header(USER_AGENT, "codex-cli")
                .header("OpenAI-Beta", "codex-1")
                .header("originator", "Codex Desktop");
            if let Some(account) = &ticket.account_id {
                req.header("ChatGPT-Account-Id", account)
            } else {
                req
            }
        }
        Harness::Agy => {
            let base = agy_base
                .filter(|s| !s.is_empty())
                .unwrap_or("https://daily-cloudcode-pa.googleapis.com");
            client
                .post(format!(
                    "{}/v1internal:retrieveUserQuotaSummary",
                    base.trim_end_matches('/')
                ))
                .header(USER_AGENT, "antigravity/cli/1.4.0")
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

async fn attempt(cli: Harness, req: RequestBuilder) -> Attempt {
    use UsageStatus::{Unauthenticated, Unavailable, Unsupported};
    let Ok(mut response) = req.send().await else {
        return Attempt::Status(Unavailable);
    };
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            return Attempt::Status(Unauthenticated);
        }
        status if !status.is_success() => return Attempt::Status(Unavailable),
        _ => {}
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if chunk.len() <= MAX_BODY_BYTES - bytes.len() => {
                bytes.extend_from_slice(&chunk)
            }
            Ok(Some(_)) => return Attempt::Status(Unsupported),
            Ok(None) => break,
            Err(_) => return Attempt::Status(Unavailable),
        }
    }
    match serde_json::from_slice(&bytes) {
        Ok(raw) => Attempt::Normalized(normalize(cli, &raw, now_ms())),
        Err(_) => Attempt::Status(Unsupported),
    }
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
    let Some(mut ticket) = read().await else {
        return Ok(None);
    };
    let mut refresh = Some(refresh);
    if ticket.expires_at.is_some_and(|expires| expires <= now_ms()) {
        if refresh.take().expect("one refresh")().await == RefreshOutcome::InProgress {
            return Err(RefreshInProgress);
        }
        let Some(renewed) = read().await else {
            return Ok(Some(failed(cli, Unauthenticated, ticket)));
        };
        ticket = renewed;
    }
    let mut result = attempt(cli, request(&ticket)).await;
    if matches!(result, Attempt::Status(Unauthenticated))
        && let Some(refresh) = refresh
    {
        if refresh().await == RefreshOutcome::InProgress {
            return Err(RefreshInProgress);
        }
        let Some(renewed) = read().await else {
            return Ok(Some(failed(cli, Unauthenticated, ticket)));
        };
        ticket = renewed;
        result = attempt(cli, request(&ticket)).await;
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
        assert_eq!(agy.headers()["user-agent"], "antigravity/cli/1.4.0");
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
