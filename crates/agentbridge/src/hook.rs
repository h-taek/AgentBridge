//! 훅 헬퍼(spec/03 10.3절): stdin(TTY면 빈 값, 아니면 최대 200ms·1MiB)을 읽어 `hook.event`로 core에 보내고,
//! core가 준 응답 JSON을 stdout에 낸다. 붙지 못하거나 실패하면 spec/05 3.2절의 빈 응답을 낸다. 종료 코드는 늘 0.
//! `AGENTBRIDGE_WS_DIR`가 없으면(우리 앱 밖 세션) stdin을 읽지 않고 바로 빈 응답을 낸다.

use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentbridge_core::VERSION;
use agentbridge_core::harness::Harness;
use agentbridge_core::paths::{HomeEnv, Paths};
use agentbridge_core::protocol::{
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
pub fn read_stdin(limit: Duration, max: usize) -> String {
    // SAFETY: isatty는 fd 번호만 본다.
    if unsafe { libc::isatty(0) } == 1 {
        return String::new();
    }
    let buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let b2 = buf.clone();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        let mut stdin = std::io::stdin().lock();
        loop {
            let room = max - b2.lock().expect("stdin buf").len();
            if room == 0 {
                break;
            }
            let want = room.min(chunk.len());
            match stdin.read(&mut chunk[..want]) {
                Ok(0) | Err(_) => break,
                Ok(n) => b2.lock().expect("stdin buf").extend_from_slice(&chunk[..n]),
            }
        }
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(limit);
    let bytes = buf.lock().expect("stdin buf").clone();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn ask_core(agent: Harness, event: &str, ws_dir: PathBuf) -> Option<Value> {
    let stdin = read_stdin(STDIN_LIMIT, STDIN_MAX);
    let home = HomeEnv::from_env().ok()?;
    let (paths, _id) = Paths::from_ws_dir(&home, &ws_dir)?;
    let hello = HelloParams {
        client: ClientKind::Hook,
        app: None,
        version: VERSION.to_owned(),
        protocol: PROTOCOL,
        session: Some(HelloSession {
            workspace_dir: ws_dir.to_string_lossy().into_owned(),
            session_id: env_nonempty("AGENTBRIDGE_WS_SESSION"),
        }),
    };
    let params = HookEventParams {
        agent,
        event: event.to_owned(),
        stdin,
        env: HookEnv {
            codex_thread_id: env_nonempty("CODEX_THREAD_ID"),
            antigravity_conversation_id: env_nonempty("ANTIGRAVITY_CONVERSATION_ID"),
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
            client::call(&paths.core_sock(), &hello, "hook.event", params),
        )
        .await
        .ok()?
        .ok()
    })
}

pub fn run(args: &[String]) -> i32 {
    let agent = arg(args, "--agent").as_deref().and_then(Harness::parse);
    let event = arg(args, "--event").unwrap_or_default();
    let ws_dir = env_nonempty("AGENTBRIDGE_WS_DIR").map(PathBuf::from);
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
