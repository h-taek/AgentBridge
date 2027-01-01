//! 훅 헬퍼(spec/03 10.3절): stdin(TTY면 빈 값, 아니면 최대 200ms·1MiB)을 읽어 `hook.event`로 core에 보내고,
//! core가 준 응답 JSON을 stdout에 낸다. 붙지 못하거나 실패하면 spec/05 3.2절의 빈 응답을 낸다. 종료 코드는 늘 0.
//! `ERGANE_WS_DIR`가 없거나 저장소 루트 밖이면 stdin을 읽지 않고 바로 빈 응답을 낸다.

use std::path::PathBuf;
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
/// 스레드 없이 fd 0을 `poll`로 남은 시한만큼만 기다렸다 읽고, 시한이 되면 읽기를 끝낸다.
/// `O_NONBLOCK`은 켜지 않는다(stdin의 파일 설명을 하니스와 함께 써 하니스 쪽 동작까지 바뀐다). 그래서 `poll`이 읽을 것이
/// 있다고 한 뒤 같은 파이프를 읽는 다른 소비자가 먼저 가져가면 `read`가 시한을 넘겨 기다릴 수 있다. 이 틈은 받아들인다.
pub fn read_stdin(limit: Duration, max: usize) -> String {
    // SAFETY: isatty는 fd 번호만 본다.
    if unsafe { libc::isatty(0) } == 1 {
        return String::new();
    }
    let deadline = Instant::now() + limit;
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    while buf.len() < max {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let mut pfd = libc::pollfd {
            fd: 0,
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = left.as_millis().clamp(1, i32::MAX as u128) as i32;
        // SAFETY: pfd 하나짜리 배열을 넘긴다.
        let rc = unsafe { libc::poll(&mut pfd, 1, ms) };
        if rc < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if rc == 0 || Instant::now() >= deadline {
            break; // 시한(poll이 돌아온 뒤 시한이 지났으면 읽지 않는다)
        }
        let want = (max - buf.len()).min(chunk.len());
        // SAFETY: chunk의 앞 want 바이트에 쓴다.
        let n = unsafe { libc::read(0, chunk.as_mut_ptr().cast(), want) };
        if n < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if n == 0 {
            break; // EOF
        }
        buf.extend_from_slice(&chunk[..n as usize]);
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
