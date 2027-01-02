//! 훅 헬퍼(spec/03 10.3절): stdin(TTY면 빈 값, 아니면 최대 200ms·1MiB)을 읽어 `hook.event`로 core에 보내고,
//! core가 준 응답 JSON을 stdout에 낸다. 붙지 못하거나 실패하면 spec/05 3.2절의 빈 응답을 낸다. 종료 코드는 늘 0.
//! `ERGANE_WS_DIR`가 없거나 저장소 루트 밖이면 stdin을 읽지 않고 바로 빈 응답을 낸다.

use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ergane_core::VERSION;
use ergane_core::harness::Harness;
use ergane_core::paths::{HomeEnv, Paths};
use ergane_core::protocol::{
    ClientKind, HelloParams, HelloSession, HookEnv, HookEventParams, HookOutput, PROTOCOL,
};
use serde_json::Value;

use crate::client;

/// 훅 stdin을 기다리는 상한.
pub const STDIN_LIMIT: Duration = Duration::from_millis(200);
/// 훅 stdin을 읽는 크기 상한. 넘는 부분은 읽지 않는다.
pub const STDIN_MAX: usize = 1024 * 1024;
/// core 답을 기다리는 상한.
const CALL_LIMIT: Duration = Duration::from_secs(10);

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn env_nonempty(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

/// TTY면 읽지 않는다. 아니면 끝(EOF)·`limit`·`max` 바이트 중 먼저 오는 것까지 읽은 만큼.
///
/// 시한을 걸 수 없는 읽기라 따로 도는 스레드가 읽는다. 시한이 지나도 멈춰 있는 읽기는 그대로 두고, 이 프로세스가 끝날 때 함께 끝난다.
pub fn read_stdin(limit: Duration, max: usize) -> String {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return String::new();
    }
    let deadline = Instant::now() + limit;
    let (to, pieces) = mpsc::channel();
    std::thread::spawn(move || {
        let mut stdin = stdin.lock().take(max as u64);
        let mut piece = [0u8; 8192];
        while let Ok(n @ 1..) = stdin.read(&mut piece) {
            if to.send(piece[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut buf: Vec<u8> = Vec::new();
    // 끝까지 읽으면 보내는 쪽이 사라져 기다리기가 끝난다.
    while let Ok(piece) = pieces.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        buf.extend(piece);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// 신원·경로를 먼저 확인하고(맞지 않으면 stdin을 읽지 않는다) stdin을 읽어 core에 묻는다.
fn ask_core(agent: Harness, event: &str, ws_dir: PathBuf) -> Option<Value> {
    let home = HomeEnv::from_env().ok()?;
    let (paths, _id) = Paths::from_ws_dir(&home, &ws_dir)?;
    let stdin = read_stdin(STDIN_LIMIT, STDIN_MAX);
    let hello = HelloParams {
        client: ClientKind::Hook,
        app: None,
        version: VERSION.to_owned(),
        protocol: PROTOCOL,
        app_version: None,
        remote: None,
        client_id: None,
        session: Some(HelloSession {
            workspace_dir: ws_dir.to_string_lossy().into_owned(),
            session_id: env_nonempty("ERGANE_WS_SESSION"),
        }),
    };
    let params = HookEventParams {
        agent,
        event: event.to_owned(),
        stdin,
        env: HookEnv {
            codex_thread_id: env_nonempty("CODEX_THREAD_ID"),
            antigravity_conversation_id: env_nonempty("ANTIGRAVITY_CONVERSATION_ID"),
            claude_code_entrypoint: env_nonempty("CLAUDE_CODE_ENTRYPOINT"),
        },
    };
    let params = serde_json::to_value(params).ok()?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    rt.block_on(async {
        tokio::time::timeout(
            CALL_LIMIT,
            client::call(&paths, &hello, "hook.event", params),
        )
        .await
        .ok()?
        .ok()
    })
}

pub fn run(args: &[String]) -> i32 {
    let agent = arg(args, "--agent").as_deref().and_then(Harness::parse);
    let event = arg(args, "--event").unwrap_or_default();
    let ws_dir = env_nonempty("ERGANE_WS_DIR").map(PathBuf::from);
    let out = match agent {
        None => serde_json::to_value(HookOutput::default()).ok(),
        Some(a) => ws_dir
            .and_then(|d| ask_core(a, &event, d))
            .filter(Value::is_object)
            .or_else(|| serde_json::to_value(HookOutput::empty_for(a, &event)).ok()),
    };
    println!("{}", out.unwrap_or(Value::Object(Default::default())));
    0
}
