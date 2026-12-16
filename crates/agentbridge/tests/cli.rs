//! 에이전트용 CLI의 신원 확인과 core 연결(spec/02 4.1절).

mod common;

use std::sync::Arc;

use agentbridge_core::Core;
use agentbridge_core::contracts::fake::FakeSessionDirectory;
use agentbridge_core::protocol::CliRunResult;

// 잡는 결함: 우리 앱 밖 세션·루트 밖 신원·core 없음에서 문구나 종료 코드가 spec과 달라 에이전트가 잘못 판단한다.
#[test]
fn identity_and_connection_failures() {
    let home = common::temp_home();
    let h = home.path();

    let out = common::command(h).arg("context").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "AgentBridge: 이 세션은 AgentBridge 밖에서 열렸다. 낼 맥락이 없다."
    );

    let out = common::command(h)
        .arg("context")
        .env("AGENTBRIDGE_WS_DIR", "/elsewhere/workspaces/x")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("AGENTBRIDGE_WS_DIR가 저장소 루트 밖을 가리킨다")
    );

    let ws = h.join("agentbridge/workspaces/app-1a2b");
    let out = common::command(h)
        .args(["agent", "list"])
        .env("AGENTBRIDGE_WS_DIR", &ws)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("이 세션의 신원을 알 수 없다"));

    // 경로 구분자를 품은 세션 id도 같은 문구로 거절한다.
    let out = common::command(h)
        .args(["agent", "list"])
        .env("AGENTBRIDGE_WS_DIR", &ws)
        .env("AGENTBRIDGE_WS_SESSION", "a/b")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "agentbridge: 이 세션의 신원을 알 수 없다\n"
    );

    let out = common::command(h)
        .args(["agent", "check", "--wait", "--for", "0"])
        .env("AGENTBRIDGE_WS_DIR", &ws)
        .env("AGENTBRIDGE_WS_SESSION", "s1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "agentbridge: --for에는 1 이상의 정수가 온다\n"
    );
    // 값이 없거나 다음이 `--`로 시작하면 값 없음 문구다(spec/02 4.1절).
    for argv in [
        ["agent", "check", "--wait", "--for"].as_slice(),
        ["agent", "check", "--for", "--wait"].as_slice(),
    ] {
        let out = common::command(h)
            .args(argv)
            .env("AGENTBRIDGE_WS_DIR", &ws)
            .env("AGENTBRIDGE_WS_SESSION", "s1")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{argv:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "agentbridge: --for에 값이 없다\n",
            "{argv:?}"
        );
    }

    let out = common::command(h)
        .arg("context")
        .env("AGENTBRIDGE_WS_DIR", &ws)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("AgentBridge core가 떠 있지 않다."));
}

// 잡는 결함: core가 준 stdout·stderr·종료 코드가 실행 파일에서 바뀌거나 사라진다.
#[tokio::test(flavor = "multi_thread")]
async fn passes_core_result_through() {
    let home = common::temp_home();
    let _core = Core::start_in_process_with(home.path(), false, |r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
        r.cli("context", |_ctx, _args| async {
            CliRunResult {
                stdout: "맥락\n".into(),
                stderr: "경고\n".into(),
                exit_code: 3,
            }
        });
    })
    .await
    .unwrap();
    let mut cmd = common::command(home.path());
    cmd.arg("context")
        .env(
            "AGENTBRIDGE_WS_DIR",
            home.path().join("agentbridge/workspaces/app-1a2b"),
        )
        .env("AGENTBRIDGE_WS_SESSION", "s1");
    let out = tokio::task::spawn_blocking(move || cmd.output().unwrap())
        .await
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "맥락\n");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "경고\n");
}

// 잡는 결함(검토 14): 표현할 수 없는 `--for` 값에서 시한 계산이 넘쳐 패닉하거나 엉뚱한 시한을 쓴다.
#[test]
fn unrepresentable_for_is_argument_error() {
    let home = common::temp_home();
    let ws = home.path().join("agentbridge/workspaces/app-1a2b");
    let out = common::command(home.path())
        .args(["agent", "check", "--wait", "--for", "18446744073709551615"])
        .env("AGENTBRIDGE_WS_DIR", &ws)
        .env("AGENTBRIDGE_WS_SESSION", "s1")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `hello`에 오류로 답하는 가짜 core. 받은 첫 줄을 읽고 `kind`·`message`로 답한 뒤 닫는다.
fn fake_core_rejecting_hello(
    sock: &std::path::Path,
    kind: &'static str,
) -> std::thread::JoinHandle<()> {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::os::unix::net::UnixListener::bind(sock).unwrap();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let reply = serde_json::json!({
            "jsonrpc": "2.0", "id": 1,
            "error": { "code": -32000, "message": format!("거절 {kind}"), "data": { "kind": kind } }
        });
        let mut w = &stream;
        writeln!(w, "{reply}").unwrap();
    })
}

// 잡는 결함: core가 `hello`·요청 단계에서 오류로 답할 때 CLI 종료 코드가 spec과 다르다. 신원·인자 거절(`invalid`)은 2,
// 버전 불일치·못 찾음·내려가는 중 같은 나머지는 1이어야 에이전트가 '다시 시도할 일'과 '고칠 일'을 가른다.
#[test]
fn core_errors_before_the_handler_map_to_exit_codes() {
    let home = common::temp_home();
    let ws = home.path().join("agentbridge/workspaces/app-1a2b");
    std::fs::create_dir_all(home.path().join("agentbridge")).unwrap();
    let sock = home.path().join("agentbridge/core.sock");
    for (kind, want_code, want_err) in [
        ("invalid", 2, "agentbridge: 거절 invalid\n"),
        ("not-found", 1, "agentbridge: 거절 not-found\n"),
        ("closing", 1, "agentbridge: 거절 closing\n"),
        (
            "protocol-mismatch",
            1,
            "CLI와 core의 버전이 맞지 않는다. AgentBridge 화면을 다시 연다.\n",
        ),
    ] {
        let _ = std::fs::remove_file(&sock);
        let server = fake_core_rejecting_hello(&sock, kind);
        let out = common::command(home.path())
            .arg("context")
            .env("AGENTBRIDGE_WS_DIR", &ws)
            .env("AGENTBRIDGE_WS_SESSION", "s1")
            .output()
            .unwrap();
        server.join().unwrap();
        assert_eq!(out.status.code(), Some(want_code), "{kind}");
        assert_eq!(String::from_utf8_lossy(&out.stderr), want_err, "{kind}");
    }
}
