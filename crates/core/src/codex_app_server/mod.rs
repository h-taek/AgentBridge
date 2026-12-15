//! One Codex app-server client for RPC requests and credential refresh.

use std::time::Duration;

use serde_json::{Value, json};

use crate::{
    env_probe,
    error::CoreError,
    harness::Harness,
    proc::{self, LineIo, QuietError, TimeoutSignal},
    registry::{BoxFuture, Registry},
};

pub fn register(_r: &mut Registry) {}

fn initialize(version: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": {"name": "agentbridge", "title": null, "version": version},
            "capabilities": null
        }
    })
}

fn response(message: &Value, id: u64, method: &str) -> Option<Result<Value, CoreError>> {
    if message["id"].as_u64() != Some(id) {
        return None;
    }
    Some(if let Some(error) = message.get("error") {
        Err(CoreError::failed(
            error["message"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("codex {method} 실패")),
        ))
    } else {
        message
            .get("result")
            .cloned()
            .ok_or_else(|| CoreError::failed(format!("codex {method} 응답 형식이 다르다")))
    })
}

pub struct Client<'a> {
    io: &'a mut LineIo,
    next_id: u64,
}

impl Client<'_> {
    async fn receive(&mut self, id: u64, method: &str) -> Result<Value, CoreError> {
        while let Some(line) = self.io.next_line().await? {
            if let Ok(message) = serde_json::from_str(&line)
                && let Some(result) = response(&message, id, method)
            {
                return result;
            }
        }
        Err(CoreError::failed(format!(
            "codex app-server가 {method} 응답 없이 끝났다"
        )))
    }

    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, CoreError> {
        let id = self.next_id;
        self.next_id += 1;
        self.io
            .send_json(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        self.receive(id, method).await
    }
}

pub async fn connect<T>(
    version: &str,
    limit: Duration,
    exchange: impl for<'a> FnOnce(Client<'a>) -> BoxFuture<'a, Result<T, CoreError>> + Send + 'static,
) -> Result<T, CoreError> {
    let start = tokio::time::Instant::now();
    let mut command = tokio::time::timeout(limit, env_probe::command(Harness::Codex))
        .await
        .map_err(|_| proc::timeout_error(limit))??;
    let init = initialize(version);
    let remaining = limit.saturating_sub(start.elapsed());
    proc::line_session(command.arg("app-server"), remaining, move |io| {
        Box::pin(async move {
            let mut client = Client { io, next_id: 2 };
            client.io.send_json(&init).await?;
            client.receive(1, "initialize").await?;
            client
                .io
                .send_json(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}))
                .await?;
            exchange(client).await
        })
    })
    .await
    .map_err(|err| {
        if err == proc::timeout_error(remaining) {
            proc::timeout_error(limit)
        } else {
            err
        }
    })
}

pub async fn request(
    version: &str,
    limit: Duration,
    method: &str,
    params: Value,
) -> Result<Value, CoreError> {
    let method = method.to_owned();
    connect(version, limit, move |mut client| {
        Box::pin(async move { client.request(&method, params).await })
    })
    .await
}

/// For refresh the server receives only initialize, then EOF.
pub async fn refresh(version: &str, limit: Duration) -> Result<(), CoreError> {
    let mut command = env_probe::command(Harness::Codex).await?;
    refresh_command(&mut command, version, limit)
        .await
        .map_err(CoreError::from)
}

pub(crate) async fn refresh_command(
    command: &mut tokio::process::Command,
    version: &str,
    limit: Duration,
) -> Result<(), QuietError> {
    proc::run_quiet_classified(
        command.arg("app-server"),
        Some(&initialize(version)),
        limit,
        TimeoutSignal::Kill,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_the_active_rpc_response_and_reports_rpc_error() {
        assert!(response(&json!({"method": "notice"}), 2, "model/list").is_none());
        assert!(response(&json!({"id": 1, "result": {}}), 2, "model/list").is_none());
        assert_eq!(
            response(
                &json!({"id": 2, "error": {"message": "model error"}}),
                2,
                "model/list"
            )
            .unwrap()
            .unwrap_err()
            .message,
            "model error",
        );
    }
}
