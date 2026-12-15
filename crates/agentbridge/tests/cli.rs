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
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "AgentBridge: 이 세션은 AgentBridge 밖에서 열렸다. 낼 맥락이 없다.");

    let out = common::command(h).arg("context").env("AGENTBRIDGE_WS_DIR", "/elsewhere/workspaces/x").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("AGENTBRIDGE_WS_DIR가 저장소 루트 밖을 가리킨다"));

    let ws = h.join("agentbridge/workspaces/app-1a2b");
    let out = common::command(h).args(["agent", "list"]).env("AGENTBRIDGE_WS_DIR", &ws).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("이 세션의 신원을 알 수 없다"));

    let out = common::command(h).arg("context").env("AGENTBRIDGE_WS_DIR", &ws).output().unwrap();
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
            CliRunResult { stdout: "맥락\n".into(), stderr: "경고\n".into(), exit_code: 3 }
        });
    })
    .await
    .unwrap();
    let mut cmd = common::command(home.path());
    cmd.arg("context")
        .env("AGENTBRIDGE_WS_DIR", home.path().join("agentbridge/workspaces/app-1a2b"))
        .env("AGENTBRIDGE_WS_SESSION", "s1");
    let out = tokio::task::spawn_blocking(move || cmd.output().unwrap()).await.unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "맥락\n");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "경고\n");
}
