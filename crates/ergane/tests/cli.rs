//! 에이전트용 CLI의 신원 확인과 core 연결(spec/02 4.1절).

mod common;

use std::sync::Arc;

use ergane_core::Core;
use ergane_core::contracts::fake::FakeSessionDirectory;
use ergane_core::protocol::CliRunResult;
use ergane_platform::ipc::Listener;

// 잡는 결함: 우리 앱 밖 세션·루트 밖 신원·core 없음에서 문구나 종료 코드가 spec과 달라 에이전트가 잘못 판단한다.
#[test]
fn identity_and_connection_failures() {
    let home = common::temp_home();
    let h = home.path();

    let out = common::command(h).arg("context").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "Ergane: 이 세션은 Ergane 밖에서 열렸다. 낼 맥락이 없다."
    );

    let out = common::command(h)
        .arg("context")
        .env("ERGANE_WS_DIR", "/elsewhere/workspaces/x")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("ERGANE_WS_DIR가 저장소 루트 밖을 가리킨다")
    );

    let ws = h.join("ergane/workspaces/app-1a2b");
    let out = common::command(h)
        .args(["agent", "list"])
        .env("ERGANE_WS_DIR", &ws)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("이 세션의 신원을 알 수 없다"));

    // 경로 구분자를 품은 세션 id도 같은 문구로 거절한다.
    let out = common::command(h)
        .args(["agent", "list"])
        .env("ERGANE_WS_DIR", &ws)
        .env("ERGANE_WS_SESSION", "a/b")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "ergane: 이 세션의 신원을 알 수 없다\n"
    );

    let out = common::command(h)
        .args(["agent", "check", "--wait", "--for", "0"])
        .env("ERGANE_WS_DIR", &ws)
        .env("ERGANE_WS_SESSION", "s1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "ergane: --for에는 1 이상의 정수가 온다\n"
    );
    // 값이 없거나 다음이 `--`로 시작하면 값 없음 문구다(spec/02 4.1절).
    for argv in [
        ["agent", "check", "--wait", "--for"].as_slice(),
        ["agent", "check", "--for", "--wait"].as_slice(),
    ] {
        let out = common::command(h)
            .args(argv)
            .env("ERGANE_WS_DIR", &ws)
            .env("ERGANE_WS_SESSION", "s1")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{argv:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "ergane: --for에 값이 없다\n",
            "{argv:?}"
        );
    }

    let out = common::command(h)
        .arg("context")
        .env("ERGANE_WS_DIR", &ws)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Ergane core가 떠 있지 않다."));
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
            "ERGANE_WS_DIR",
            home.path().join("ergane/workspaces/app-1a2b"),
        )
        .env("ERGANE_WS_SESSION", "s1");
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
    let ws = home.path().join("ergane/workspaces/app-1a2b");
    let out = common::command(home.path())
        .args(["agent", "check", "--wait", "--for", "18446744073709551615"])
        .env("ERGANE_WS_DIR", &ws)
        .env("ERGANE_WS_SESSION", "s1")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `hello`에 오류로 답하는 가짜 core를 홈에 둔다. 받은 첫 줄을 읽고 `kind`·`message`로 답한 뒤 닫는다.
fn fake_core_rejecting_hello(
    root: &std::path::Path,
    kind: &'static str,
) -> tokio::task::JoinHandle<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut listener = Listener::bind(&root.join("core.sock")).unwrap();
    let info = serde_json::json!({ "endpoint": listener.endpoint().published() });
    std::fs::write(root.join("core.json"), info.to_string()).unwrap();
    tokio::spawn(async move {
        let mut stream = BufReader::new(listener.accept().await.unwrap());
        stream.read_line(&mut String::new()).await.unwrap();
        let reply = serde_json::json!({
            "jsonrpc": "2.0", "id": 1,
            "error": { "code": -32000, "message": format!("거절 {kind}"), "data": { "kind": kind } }
        });
        let reply = format!("{reply}\n");
        stream.write_all(reply.as_bytes()).await.unwrap();
        // 상대가 답을 읽고 끊을 때까지 둔다. Windows pipe는 먼저 닫으면 읽지 않은 답이 사라진다.
        let _ = stream.read_line(&mut String::new()).await;
    })
}

// 잡는 결함: core가 `hello`·요청 단계에서 오류로 답할 때 CLI 종료 코드가 spec과 다르다. 신원·인자 거절(`invalid`)은 2,
// 버전 불일치·못 찾음·내려가는 중 같은 나머지는 1이어야 에이전트가 '다시 시도할 일'과 '고칠 일'을 가른다.
#[tokio::test(flavor = "multi_thread")]
async fn core_errors_before_the_handler_map_to_exit_codes() {
    let home = common::temp_home();
    let ws = home.path().join("ergane/workspaces/app-1a2b");
    let root = home.path().join("ergane");
    std::fs::create_dir_all(&root).unwrap();
    for (kind, want_code, want_err) in [
        ("invalid", 2, "ergane: 거절 invalid\n"),
        ("not-found", 1, "ergane: 거절 not-found\n"),
        ("closing", 1, "ergane: 거절 closing\n"),
        (
            "protocol-mismatch",
            1,
            "CLI와 core의 버전이 맞지 않는다. Ergane 화면을 다시 연다.\n",
        ),
    ] {
        let _ = std::fs::remove_file(root.join("core.sock"));
        let server = fake_core_rejecting_hello(&root, kind);
        let out = common::command(home.path())
            .arg("context")
            .env("ERGANE_WS_DIR", &ws)
            .env("ERGANE_WS_SESSION", "s1")
            .output()
            .unwrap();
        server.await.unwrap();
        assert_eq!(out.status.code(), Some(want_code), "{kind}");
        assert_eq!(String::from_utf8_lossy(&out.stderr), want_err, "{kind}");
    }
}

// 잡는 결함: 파일로 준 글이 인자로 준 것과 달라진다(앞의 BOM, 따옴표, 줄바꿈). `--`로 시작하는 글이 옵션으로 읽혀 거절된다. 짝을 함께
//   줘도 하나를 조용히 버린다.
// 기존 시험이 못 잡는 이유: 글을 모두 인자로 준다.
// 기대값 출처: spec/02 4.1절.
// 경우: BOM이 있고 `---`로 시작하는 글, 짝을 함께 줌, 인자로 준 `--`는 지금처럼 거절.
#[tokio::test(flavor = "multi_thread")]
async fn text_from_a_file_reaches_core_unchanged() {
    let home = common::temp_home();
    let h = home.path().to_owned();
    let _core = Core::start_in_process_with(&h, false, |r| {
        r.provide_session_directory(Arc::new(FakeSessionDirectory::all_exist()));
    })
    .await
    .unwrap();
    let file = h.join("본문.md");
    let text = "---\n그가 \"안녕\"이라고 C:\\\n--scope";
    std::fs::write(&file, format!("\u{FEFF}{text}")).unwrap();
    let run = move |args: &[&str]| {
        let out = common::command(&h)
            .args(args)
            .env("ERGANE_WS_DIR", h.join("ergane/workspaces/app-1a2b"))
            .env("ERGANE_WS_SESSION", "s1")
            .output()
            .unwrap();
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
        (out.status.code(), text(out.stdout), text(out.stderr))
    };
    let add = "memory add --scope global --name a --description d --type user";
    let add: Vec<&str> = add.split(' ').collect();
    let path = file.to_str().unwrap();

    let (code, _, err) = run(&[&add, ["--body-file", path].as_slice()].concat());
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let (_, out, _) = run(&["memory", "read", "a"]);
    assert!(out.contains(text), "{out}");

    for (body, want) in [
        (
            ["--body", "x", "--body-file", path].as_slice(),
            "--body과 --body-file은 함께 쓸 수 없다",
        ),
        (&["--body", "--x"], "--body에 값이 없다"),
    ] {
        let (code, _, err) = run(&[&add, body].concat());
        assert_eq!((code, err), (Some(2), format!("ergane: {want}\n")));
    }
}
