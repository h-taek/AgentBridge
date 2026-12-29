//! 에이전트용 CLI(spec/02 4.1절): 신원 확인 → 명령 하나를 `cli.run`으로 core에 넘기고 답을 그대로 낸다.

use std::path::PathBuf;

use ergane_core::cli_dispatch::{needs_identity, usage, valid_session_id};
use ergane_core::paths::{HomeEnv, Paths};
use ergane_core::protocol::{
    CliRunParams, CliRunResult, ClientKind, HelloParams, HelloSession, PROTOCOL,
};
use ergane_core::{ErrorKind, VERSION};

use crate::client::{self, CallError};
use crate::limits::{check_later, limit_for};

const OUTSIDE: &str = "Ergane: 이 세션은 Ergane 밖에서 열렸다. 낼 맥락이 없다.";
const NO_CORE: &str = "Ergane core가 떠 있지 않다. Ergane 화면(VS Code·데스크톱)을 연다.";
const PROTOCOL_MISMATCH: &str = "CLI와 core의 버전이 맞지 않는다. Ergane 화면을 다시 연다.";

fn fail(msg: &str, code: i32) -> i32 {
    eprintln!("ergane: {msg}");
    code
}

/// Hermes 대화의 셸에서 불렸다. 환경의 `ERGANE_WS_*`는 대화를 만든 세션의 것이라, 그 대화를 지금 보는 세션을 먼저 쓴다
/// (spec/03 10.5절). 보는 화면이 없으면 `None`이다.
fn hermes_screen(
    home: &HomeEnv,
    conversation: &str,
    maker: Option<&str>,
) -> Option<(PathBuf, String)> {
    let sid = ergane_core::hermes_tabs::viewer(home, conversation, maker)?;
    if !valid_session_id(&sid) {
        return None;
    }
    [false, true].into_iter().find_map(|dev| {
        let paths = Paths::new(home, dev);
        let ws = paths.workspace_of_session(&sid)?;
        Some((paths.workspace_dir(&ws), sid.clone()))
    })
}

pub fn run(args: &[String]) -> i32 {
    let var = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
    let bound = std::env::var_os("ERGANE_WS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let conversation = var("HERMES_SESSION_ID");
    if bound.is_none() && conversation.is_none() {
        println!("{OUTSIDE}");
        return 0;
    }
    let home = match HomeEnv::from_env() {
        Ok(h) => h,
        Err(e) => return fail(&e.to_string(), 1),
    };
    let mut session_id = var("ERGANE_WS_SESSION");
    let mut ws_dir = bound;
    if let Some((dir, sid)) =
        conversation.and_then(|id| hermes_screen(&home, &id, session_id.as_deref()))
    {
        ws_dir = Some(dir);
        session_id = Some(sid);
    }
    let Some(ws_dir) = ws_dir else {
        println!("{OUTSIDE}");
        return 0;
    };
    let Some((paths, _id)) = Paths::from_ws_dir(&home, &ws_dir) else {
        return fail("ERGANE_WS_DIR가 저장소 루트 밖을 가리킨다", 2);
    };
    if args.is_empty() {
        eprintln!("{}", usage());
        return 2;
    }
    // 경로 구분자 등 세션 id로 쓸 수 없는 값은 신원을 모르는 것으로 거절한다(spec/02 4.1절 문구).
    if let Some(s) = &session_id
        && !valid_session_id(s)
    {
        return fail("이 세션의 신원을 알 수 없다", 2);
    }
    if needs_identity(args) && session_id.is_none() {
        return fail("이 세션의 신원을 알 수 없다", 2);
    }
    let limit = match limit_for(args) {
        Ok(l) => l,
        Err(m) => return fail(&m, 2),
    };
    let hello = HelloParams {
        client: ClientKind::Cli,
        app: None,
        version: VERSION.to_owned(),
        protocol: PROTOCOL,
        app_version: None,
        remote: None,
        client_id: None,
        session: Some(HelloSession {
            workspace_dir: ws_dir.to_string_lossy().into_owned(),
            session_id,
        }),
    };
    let params = serde_json::to_value(CliRunParams {
        argv: args.to_vec(),
    })
    .expect("params serialize");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let result = rt.block_on(async {
        tokio::time::timeout(
            limit,
            client::call(&paths.core_sock(), &hello, "cli.run", params),
        )
        .await
    });
    match result {
        Err(_) => {
            let late = format!("core가 {}초 안에 답하지 않았다", limit.as_secs());
            match check_later(args) {
                Some(how) => fail(
                    &format!("{late}. 하던 일은 core에서 계속된다. 다시 부르지 말고 {how}"),
                    4,
                ),
                None => fail(&late, 1),
            }
        }
        Ok(Err(CallError::Connect)) => {
            eprintln!("{NO_CORE}");
            1
        }
        Ok(Err(CallError::Rpc(e))) if e.kind == ErrorKind::ProtocolMismatch => {
            eprintln!("{PROTOCOL_MISMATCH}");
            1
        }
        // 신원·인자를 core가 거절한 것(`invalid`)은 CLI가 먼저 거절하는 같은 경우와 같게 2, 그 밖은 1이다(spec/02 4.1절).
        Ok(Err(CallError::Rpc(e))) => {
            fail(&e.message, if e.kind == ErrorKind::Invalid { 2 } else { 1 })
        }
        Ok(Err(CallError::Io(m))) => fail(&m, 1),
        Ok(Ok(v)) => match serde_json::from_value::<CliRunResult>(v) {
            Ok(r) => {
                print!("{}", r.stdout);
                eprint!("{}", r.stderr);
                r.exit_code
            }
            Err(e) => fail(&format!("core 답을 읽지 못했다: {e}"), 1),
        },
    }
}
