use std::time::Duration;

use tokio::process::Command;

use crate::proc;

/// 사용량 요청에 싣는 CLI의 이름과 운영체제. CLI가 이 운영체제에서 보내는 글자 그대로다.
pub const CODEX_AGENT: &str = "codex-tui/0.180.0 (Mac OS 27.2.1; arm64)";
pub const AGY_AGENT: &str = "antigravity/cli/1.6.4 (aidev_client; os_type=darwin; arch=arm64; cl=1051926885; auth_method=consumer)";

/// 키체인 항목의 값.
pub async fn secret(service: &str, account: Option<&str>) -> Option<Vec<u8>> {
    let mut command = Command::new("/usr/bin/security");
    command.args(["find-generic-password", "-s", service, "-w"]);
    if let Some(account) = account {
        command.args(["-a", account]);
    }
    let output = proc::capture(&mut command, Duration::from_secs(5))
        .await
        .ok()?;
    output.status.success().then_some(output.stdout)
}
