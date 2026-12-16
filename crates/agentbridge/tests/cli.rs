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
