use std::io;
use std::process::Stdio;

use super::{Scope, Tcp};

pub async fn tcp(scope: Scope) -> io::Result<Vec<Tcp>> {
    let mut command = tokio::process::Command::new("/usr/sbin/lsof");
    command.args(["-nP", "-a", "-sTCP:LISTEN,ESTABLISHED", "-FpnT"]);
    match scope {
        Scope::Pid(pid) => command.args(["-iTCP", "-p", &pid.to_string()]),
        Scope::Port(port) => command.arg(format!("-iTCP:{port}")),
        // SAFETY: getuid는 실패하지 않는다.
        Scope::Mine => command.args(["-iTCP", "-u", &unsafe { libc::getuid() }.to_string()]),
    };
    // 찾은 것이 없어도 1로 끝나므로 종료 코드를 보지 않는다.
    let out = command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await?;
    Ok(parse(&String::from_utf8_lossy(&out.stdout)))
}

/// 프로세스마다 `p<번호>` 한 줄, 연결마다 `n<이쪽>[-><저쪽>]`과 `TST=<상태>`가 차례로 온다. 주소는 `127.0.0.1:3000` · `*:3000` ·
/// `[::1]:3000` 꼴이다.
fn parse(text: &str) -> Vec<Tcp> {
    let (mut pid, mut port, mut found) = (None, None, Vec::new());
    for line in text.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.parse().ok();
        } else if let Some(name) = line.strip_prefix('n') {
            let local = name.split("->").next().unwrap_or(name);
            port = local.rsplit_once(':').and_then(|(_, p)| p.parse().ok());
        } else if let Some(state) = line.strip_prefix("TST=")
            && let (Some(pid), Some(local_port)) = (pid, port)
        {
            found.push(Tcp {
                pid,
                local_port,
                listening: state == "LISTEN",
            });
        }
    }
    found
}
