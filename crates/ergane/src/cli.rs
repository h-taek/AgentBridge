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

/// 글을 파일로 받는 짝이 있는 옵션(spec/02 4.1절).
fn text_option(args: &[String]) -> Option<&'static str> {
    let word = |i: usize| args.get(i).map(String::as_str);
    match (word(0)?, word(1)?) {
        ("agent", "start" | "send") => Some("--prompt"),
        ("memory", "add" | "update") => Some("--body"),
        ("monitor", "set") | ("browser", "batch") => Some("--json"),
        ("monitor", "watch") => Some("--cmd"),
        _ => None,
    }
}

/// `<옵션>-file <경로>`를 `<옵션> <그 파일의 글>`로 바꾼다. 셸이 인자의 따옴표를 없애도 글이 그대로 간다.
fn read_text_files(args: &[String]) -> Result<Vec<String>, String> {
    let mut args = args.to_vec();
    let Some(option) = text_option(&args) else {
        return Ok(args);
    };
    let from_file = format!("{option}-file");
    let Some(at) = args.iter().position(|a| *a == from_file) else {
        return Ok(args);
    };
    if args.iter().any(|a| a == option) {
        return Err(format!("{option}과 {from_file}은 함께 쓸 수 없다"));
    }
    let Some(path) = args.get(at + 1).filter(|v| !v.starts_with("--")) else {
        return Err(format!("{from_file}에 값이 없다"));
    };
    let text = std::fs::read_to_string(path).map_err(|_| format!("{path}를 읽을 수 없다"))?;
    args[at + 1] = text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_owned();
    args[at] = option.to_owned();
    Ok(args)
}

pub fn run(args: &[String]) -> i32 {
    let Some(ws_dir) = std::env::var_os("ERGANE_WS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    else {
        println!("{OUTSIDE}");
        return 0;
    };
    let home = match HomeEnv::from_env() {
        Ok(h) => h,
        Err(e) => return fail(&e.to_string(), 1),
    };
    let Some((paths, _id)) = Paths::from_ws_dir(&home, &ws_dir) else {
        return fail("ERGANE_WS_DIR가 저장소 루트 밖을 가리킨다", 2);
    };
    if args.is_empty() {
        eprintln!("{}", usage());
        return 2;
    }
    let session_id = std::env::var("ERGANE_WS_SESSION")
        .ok()
        .filter(|s| !s.is_empty());
    // 경로 구분자 등 세션 id로 쓸 수 없는 값은 신원을 모르는 것으로 거절한다(spec/02 4.1절 문구).
    if let Some(s) = &session_id
        && !valid_session_id(s)
    {
        return fail("이 세션의 신원을 알 수 없다", 2);
    }
    if needs_identity(args) && session_id.is_none() {
        return fail("이 세션의 신원을 알 수 없다", 2);
    }
    let args = &match read_text_files(args) {
        Ok(a) => a,
        Err(m) => return fail(&m, 2),
    };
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
        tokio::time::timeout(limit, client::call(&paths, &hello, "cli.run", params)).await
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

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 파일로 준 글이 셸에서 인자로 준 것과 달라지거나(앞의 BOM, 따옴표, 줄바꿈), 짝을 함께 줘도 하나를 조용히 버린다.
    // 기존 시험이 못 잡는 이유: 글을 모두 인자로 준다.
    // 기대값 출처: spec/02 4.1절.
    // 경우: BOM이 있는 글, 짝을 함께 줌.
    #[test]
    fn text_from_a_file_is_the_same_as_the_option() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("본문.md");
        let text = "그가 \"안녕\"\n이라고 C:\\";
        std::fs::write(&file, format!("\u{FEFF}{text}")).unwrap();
        let path = file.to_str().unwrap();
        let args = |rest: &[&str]| -> Vec<String> {
            let all = ["memory", "update", "a"].iter().chain(rest);
            all.map(|s| (*s).to_owned()).collect()
        };
        assert_eq!(
            read_text_files(&args(&["--body-file", path])),
            Ok(args(&["--body", text]))
        );
        assert_eq!(
            read_text_files(&args(&["--body", "x", "--body-file", path])),
            Err("--body과 --body-file은 함께 쓸 수 없다".to_owned())
        );
    }
}
