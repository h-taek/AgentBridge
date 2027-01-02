//! 하니스가 훅을 부르는 셸과 에이전트의 셸에서 우리 실행 파일이 도는지(spec/03 15.5절의 표). 하니스 없이 셸만 쓴다.

mod common;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ergane_core::contracts::fake::FakeSessionDirectory;
use ergane_core::harness::Harness;
use ergane_core::install::hook_entry;
use ergane_core::paths::HomeEnv;
use ergane_core::protocol::{HookOutput, methods};
use ergane_core::templates::render_run_command;
use ergane_core::{StartOptions, start_with};
use serde_json::Value;

/// 공백과 한글이 든 임시 홈.
fn spaced_home() -> tempfile::TempDir {
    let mut builder = tempfile::Builder::new();
    builder.prefix("한글 홈 ");
    // macOS의 임시 폴더는 소켓 경로 한도를 넘는다.
    #[cfg(unix)]
    return builder
        .tempdir_in(ergane_platform::testing::short_tmp())
        .unwrap();
    #[cfg(windows)]
    return builder.tempdir().unwrap();
}

/// 설정에 적힌 훅을 하니스가 부르는 방식으로.
#[cfg(unix)]
fn as_called(home: &Path, _harness: Harness, entry: &Value) -> Command {
    let mut command = common::command_at(Path::new("/bin/sh"), home);
    command.args(["-c", entry["command"].as_str().unwrap()]);
    command
}

#[cfg(windows)]
fn as_called(home: &Path, harness: Harness, entry: &Value) -> Command {
    use std::os::windows::process::CommandExt;
    let line = entry["command"].as_str().unwrap();
    match harness {
        Harness::Codex => {
            let mut command = common::command_at(Path::new("powershell.exe"), home);
            command.args(["-NoProfile", "-Command", line]);
            command
        }
        Harness::Agy => {
            let mut command = common::command_at(Path::new("cmd.exe"), home);
            command.raw_arg(format!("/d /s /c \"{line}\""));
            command
        }
        _ => {
            let mut command = common::command_at(Path::new(line), home);
            let args = entry["args"].as_array().unwrap();
            command.args(args.iter().map(|a| a.as_str().unwrap()));
            command
        }
    }
}

fn run(mut command: Command, home: &Path, input: &str) -> (Option<i32>, String) {
    let mut child = command
        .env("ERGANE_WS_DIR", home.join("ergane/workspaces/app-1a2b"))
        .env("ERGANE_WS_SESSION", "s1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    // 실행 파일이 없으면 셸이 읽지 않고 끝난다.
    let _ = stdin.write_all(input.as_bytes());
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.code(), text)
}

// 잡는 결함: 훅이 그 하니스의 셸에서 불리지 않거나 글자가 깨져 턴이 기록되지 않는다. 실행 파일이 지워진 뒤 훅이 오류를 내 하니스가
//   턴을 실패로 본다.
// 기존 시험이 못 잡는 이유: 다른 훅 시험은 실행 파일을 바로 부른다.
// 기대값 출처: spec/03 15.5절의 표.
// 경우: 셸마다 하나(claude · codex · agy). 공백과 한글이 든 경로, 한글 JSON.
#[tokio::test(flavor = "multi_thread")]
async fn hooks_reach_core_through_each_harness_shell() {
    const INPUT: &str = r#"{"prompt":"한글 \"따옴표\" & 기호"}"#;
    const HARNESSES: [Harness; 3] = [Harness::Claude, Harness::Codex, Harness::Agy];
    let tmp = spaced_home();
    let home = HomeEnv::isolated(tmp.path());
    let exe = common::install_into(tmp.path());
    let seen: Arc<Mutex<Vec<(Harness, String, String)>>> = Arc::default();
    let record = seen.clone();
    let mut options = StartOptions::with_env(
        home.clone(),
        false,
        BTreeMap::from([("ERGANE_USAGE_LOOKUP".to_owned(), "off".to_owned())]),
    );
    // 화면이 붙지 않은 core는 5초 뒤 내려가는데, Windows PowerShell은 뜨는 데만 그만큼 걸리기도 한다.
    options.idle_grace = Duration::from_secs(120);
    let core = start_with(options, move |r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
        r.handle::<methods::HookEvent, _, _>(move |_ctx, p| {
            record.lock().unwrap().push((p.agent, p.event, p.stdin));
            async { Ok(HookOutput::default()) }
        });
    })
    .await
    .unwrap();

    for harness in HARNESSES {
        let command = as_called(tmp.path(), harness, &hook_entry(&home, harness, "Stop"));
        let (code, _) = run(command, tmp.path(), INPUT);
        assert_eq!(code, Some(0), "{harness}");
    }
    let want = HARNESSES.map(|h| (h, "Stop".to_owned(), INPUT.to_owned()));
    assert_eq!(*seen.lock().unwrap(), want);
    drop(core);

    std::fs::remove_file(exe).unwrap();
    for harness in HARNESSES {
        let entry = hook_entry(&home, harness, "Stop");
        // 셸 없이 부르는 하니스는 스스로 처리한다.
        if entry.get("args").is_none() {
            let got = run(as_called(tmp.path(), harness, &entry), tmp.path(), INPUT);
            assert_eq!(got, (Some(0), String::new()), "{harness}");
        }
    }
}

/// 에이전트가 명령을 돌리는 셸.
#[cfg(unix)]
fn agent_shells() -> Vec<(std::path::PathBuf, &'static [&'static str])> {
    vec![("/bin/sh".into(), &["-c"])]
}

#[cfg(windows)]
fn agent_shells() -> Vec<(std::path::PathBuf, &'static [&'static str])> {
    let env = std::env::vars().map(|(k, v)| (k.to_uppercase(), v));
    let shells = ergane_platform::shell::shells(&env.collect());
    let path = |name| shells.iter().find(|s| s.name == name).unwrap().path.clone();
    vec![
        (path("Windows PowerShell"), &["-NoProfile", "-Command"]),
        (path("Git Bash"), &["-c"]),
    ]
}

// 잡는 결함: 에이전트가 지시문의 실행 줄을 그대로 쳐도 그 셸에서 돌지 않는다.
// 기존 시험이 못 잡는 이유: 실행 줄의 글자만 본다.
// 기대값 출처: spec/03 15.5절.
// 경우: 에이전트의 셸마다 하나.
#[test]
fn the_run_line_works_in_each_agent_shell() {
    let tmp = spaced_home();
    let exe = common::install_into(tmp.path());
    for (shell, args) in agent_shells() {
        let mut command = common::command_at(&shell, tmp.path());
        command.args(args);
        command.arg(format!("{} --version", render_run_command(&exe)));
        let (_, text) = run(command, tmp.path(), "");
        assert_eq!(text, ergane_core::VERSION, "{}", shell.display());
    }
}
