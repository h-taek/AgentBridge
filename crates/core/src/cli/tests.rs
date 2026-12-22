//! core를 거치는 명령 동작: 분배, 기억 쓰기 거절, 읽기 전용 core, `status`.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde_json::json;

use crate::core::Core;
use crate::paths::{HomeEnv, Paths};
use crate::protocol::{CliRunResult, ClientKind};
use crate::registry::{ConnInfo, Ctx, Registry, SessionIdentity};

pub(crate) fn core_in(home: &Path) -> Core {
    core_with_viewers(home).0
}

/// `core_in`과 같고, 세션에 붙은 화면(`ViewerLookup`)을 시험이 정할 수 있다.
pub(crate) fn core_with_viewers(
    home: &Path,
) -> (
    Core,
    std::sync::Arc<crate::contracts::fake::FakeViewerLookup>,
) {
    let env = HomeEnv::isolated(home);
    let paths = Paths::new(&env, false);
    let viewers = std::sync::Arc::new(crate::contracts::fake::FakeViewerLookup::default());
    let mut r = Registry::new();
    r.provide_viewer_lookup(viewers.clone());
    crate::cli::register(&mut r);
    crate::monitor::register(&mut r);
    crate::search::register(&mut r);
    let core = Core::new(
        env,
        paths,
        "0.0.0-test".into(),
        BTreeMap::new(),
        Duration::from_secs(5),
        r,
    );
    (core, viewers)
}

/// 그 종류의 화면을 붙이고 `session`을 보고 있게 한다.
pub(crate) fn attach_screen(
    core: &Core,
    viewers: &crate::contracts::fake::FakeViewerLookup,
    app: Option<crate::protocol::App>,
    session: &str,
) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(9000);
    let conn = std::sync::Arc::new(crate::server::conn::ConnShared::new(
        NEXT.fetch_add(1, Ordering::Relaxed),
    ));
    let host = core.attach_host(app, None, conn).unwrap();
    viewers
        .viewers
        .lock()
        .unwrap()
        .entry(session.to_owned())
        .or_default()
        .push(host.clone());
    host
}

/// 서버가 하는 것처럼 명령을 찾아 분배기로 돌린다.
pub(crate) async fn run(
    core: &Core,
    ws_dir: &Path,
    ws_id: &str,
    session: Option<&str>,
    argv: &[&str],
) -> CliRunResult {
    let argv: Vec<String> = argv.iter().map(|s| (*s).to_owned()).collect();
    let found = crate::cli_dispatch::find(core, &argv);
    let ctx = Ctx::new(
        core.clone(),
        ConnInfo {
            conn_id: 1,
            kind: ClientKind::Cli,
            host_id: None,
            app: None,
            app_version: None,
            session: Some(SessionIdentity {
                workspace_dir: ws_dir.to_path_buf(),
                workspace_id: ws_id.to_owned(),
                session_id: session.map(str::to_owned),
            }),
        },
        None,
    );
    crate::cli_dispatch::run(ctx, argv, found).await.unwrap()
}

struct Fx {
    _tmp: tempfile::TempDir,
    core: Core,
    ws_dir: std::path::PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path());
        let ws_dir = core.paths().workspace_dir("w1");
        std::fs::create_dir_all(&ws_dir).unwrap();
        std::fs::write(
            ws_dir.join("workspace.json"),
            json!({
                "workspaceId": "w1",
                "title": "t",
                "workspacePath": tmp.path().join("no-such-repo"),
                "sessions": [
                    { "sessionId": "main" },
                    { "sessionId": "sub", "parentSessionId": "main" },
                ],
            })
            .to_string(),
        )
        .unwrap();
        Fx {
            _tmp: tmp,
            core,
            ws_dir,
        }
    }

    async fn run(&self, session: Option<&str>, argv: &[&str]) -> CliRunResult {
        run(&self.core, &self.ws_dir, "w1", session, argv).await
    }

    fn global_docs(&self) -> Vec<String> {
        let d = self.core.paths().profile_docs_dir();
        let mut v: Vec<String> = std::fs::read_dir(d)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
}

const ADD: &[&str] = &[
    "memory",
    "add",
    "--scope",
    "global",
    "--name",
    "my-rule",
    "--description",
    "한 줄 설명",
    "--type",
    "feedback",
    "--body",
    "본문이다",
];

// 잡는 결함: 쓰기 명령이 읽기 명령으로 등록돼 읽기 전용 core(복구 실패)가 기억 파일을 쓰게 한다. 또는 반대로 읽기 명령이
// 바꾸는 명령으로 등록돼 복구 실패 중 `context`가 막힌다.
#[tokio::test]
async fn commands_are_registered_with_the_right_read_write_flag() {
    let fx = Fx::new();
    let flag = |a: &[&str]| {
        let argv: Vec<String> = a.iter().map(|s| (*s).to_owned()).collect();
        crate::cli_dispatch::find(&fx.core, &argv).map(|m| m.mutating)
    };
    for read in [
        &["context"][..],
        &["turns"],
        &["memory", "global"],
        &["memory", "project", "--full"],
        &["memory", "read", "x"],
        &["status"],
    ] {
        assert_eq!(flag(read), Some(false), "{read:?}");
    }
    for write in [
        &["memory", "add"][..],
        &["memory", "update", "x"],
        &["memory", "delete", "x"],
    ] {
        assert_eq!(flag(write), Some(true), "{write:?}");
    }
    // 모르는 하위 명령은 등록된 이름과 맞지 않는다(사용법·종료 코드 2).
    assert!(flag(&["memory", "foo"]).is_none());
    assert!(flag(&["memory"]).is_none());
}

// 잡는 결함: 모르는 하위 명령이 조용히 성공하거나 종료 코드가 2가 아니다.
#[tokio::test]
async fn unknown_subcommand_prints_usage_with_exit_2() {
    let fx = Fx::new();
    for argv in [&["memory", "foo"][..], &["memory"], &["nope"]] {
        let r = fx.run(Some("main"), argv).await;
        assert_eq!(r.exit_code, 2, "{argv:?}");
        assert!(r.stderr.starts_with("agentbridge — AgentBridge 맥락 읽기"));
        assert!(r.stdout.is_empty());
    }
}

// 잡는 결함: 쓰기 성공 문구·파일·`memory.changed`가 어긋나거나, 고침·삭제의 대상 이름이 첫 인자로 닿지 않는다.
#[tokio::test]
async fn memory_write_commands_round_trip() {
    let fx = Fx::new();
    let r = fx.run(Some("main"), ADD).await;
    assert_eq!(
        (r.exit_code, r.stdout.as_str()),
        (0, "기억을 썼다 (my-rule, 전역).\n")
    );
    assert_eq!(fx.global_docs(), vec!["my-rule.md".to_owned()]);

    let r = fx
        .run(
            Some("main"),
            &[
                "memory",
                "update",
                "my-rule",
                "--name",
                "renamed",
                "--body",
                "새 본문",
            ],
        )
        .await;
    assert_eq!(
        (r.exit_code, r.stdout.as_str()),
        (0, "기억을 고쳤다 (my-rule → renamed, 전역).\n")
    );

    let r = fx.run(Some("main"), &["memory", "read", "renamed"]).await;
    assert!(
        r.stdout
            .starts_with("## renamed (global · feedback)\n한 줄 설명\n\n새 본문")
    );

    let r = fx.run(Some("main"), &["memory", "delete", "renamed"]).await;
    assert_eq!(
        (r.exit_code, r.stdout.as_str()),
        (0, "기억을 지웠다 (renamed, 전역).\n")
    );
    assert!(fx.global_docs().is_empty());
}

// 잡는 결함: 거절된 쓰기가 파일을 남기거나, 거절이 종료 코드 2·`agentbridge: ` 머리와 다르게 나간다.
#[tokio::test]
async fn refused_memory_writes_exit_2_and_write_nothing() {
    let fx = Fx::new();
    let mut with_value_missing: Vec<&str> = ADD.to_vec();
    with_value_missing.truncate(ADD.len() - 1); // --body 값 없음
    let cases: Vec<(Option<&str>, Vec<&str>, &str)> = vec![
        (
            Some("sub"),
            ADD.to_vec(),
            "agentbridge: 서브 세션은 기억을 쓰지 않는다. 보고 끝 'To remember'에 적는다\n",
        ),
        (
            None,
            ADD.to_vec(),
            "agentbridge: 이 세션의 자리를 알 수 없어 쓰기를 넘기지 못했다. 앱 안에서 부른다.\n",
        ),
        (
            Some("main"),
            vec![
                "memory",
                "add",
                "--name",
                "a",
                "--description",
                "d",
                "--type",
                "user",
                "--body",
                "b",
            ],
            "agentbridge: --scope가 없다. global(모든 프로젝트) 또는 project(이 저장소)다\n",
        ),
        (
            Some("main"),
            with_value_missing,
            "agentbridge: --body에 값이 없다\n",
        ),
        (
            Some("main"),
            vec!["memory", "update"],
            "agentbridge: memory update에는 기억 이름이 온다\n",
        ),
        (
            Some("main"),
            vec!["memory", "delete", "--name", "x"],
            "agentbridge: memory delete에는 기억 이름이 온다\n",
        ),
        (
            Some("main"),
            vec!["memory", "update", "ghost"],
            "agentbridge: memory update에 바꿀 칸이 없다 (--name, --description, --type, --body)\n",
        ),
        (
            Some("main"),
            vec!["memory", "delete", "ghost"],
            "agentbridge: \"ghost\"에 해당하는 기억이 없다\n",
        ),
    ];
    for (session, argv, want) in cases {
        let r = fx.run(session, &argv).await;
        assert_eq!((r.exit_code, r.stderr.as_str()), (2, want), "{argv:?}");
        assert!(r.stdout.is_empty(), "{argv:?}");
    }
    assert!(fx.global_docs().is_empty());
    let r = fx
        .run(
            Some("main"),
            &[
                "memory",
                "add",
                "--scope",
                "project",
                "--name",
                "Bad",
                "--description",
                "d",
                "--type",
                "user",
                "--body",
                "b",
            ],
        )
        .await;
    assert_eq!(r.exit_code, 2);
}

// 잡는 결함: 읽기 전용 core(복구 실패)에서 `memory read`가 읽기 기록 파일을 쓴다.
#[tokio::test]
async fn memory_read_leaves_no_log_when_core_is_readonly() {
    let fx = Fx::new();
    fx.run(Some("main"), ADD).await;
    fx.core.set_readonly("복구 실패".into());
    let r = fx.run(Some("main"), &["memory", "read", "my-rule"]).await;
    assert_eq!(r.exit_code, 0);
    assert!(r.stdout.starts_with("## my-rule (global · feedback)"));
    assert!(!fx.core.paths().memory_reads_jsonl().exists());
}

// 잡는 결함: 워크스페이스가 없는데 `context`가 성공처럼 빈 문구를 내거나 종료 코드가 0이다.
#[tokio::test]
async fn context_for_unregistered_workspace_is_refused() {
    let fx = Fx::new();
    let other = fx.core.paths().workspace_dir("nope");
    let r = run(&fx.core, &other, "nope", Some("main"), &["context"]).await;
    assert_eq!(
        (r.exit_code, r.stderr.as_str()),
        (2, "agentbridge: 워크스페이스를 찾을 수 없다\n")
    );
}

// 잡는 결함: `status`가 절·경로·깔림 여부를 빠뜨리거나 core 줄(버전·pid·화면 수)이 없다.
#[tokio::test]
async fn status_lists_every_section_for_all_three_harnesses() {
    let fx = Fx::new();
    let r = fx.run(Some("main"), &["status"]).await;
    assert_eq!(r.exit_code, 0);
    let out = r.stdout;
    assert!(
        out.starts_with("## AgentBridge 배선\n\n워크스페이스  "),
        "{out}"
    );
    assert!(out.contains(&format!(
        "CLI           {}  없음",
        fx.core.home().installed_exe().display()
    )));
    assert!(out.contains(&format!(
        "core          0.0.0-test  pid {}  붙은 화면 0개",
        std::process::id()
    )));
    for head in ["### 훅", "### 스킬", "### 허용 규칙"] {
        assert!(out.contains(head), "{head}");
    }
    // 훅 3 + 스킬 3 + 허용 규칙 2(claude, codex)가 모두 '안 깔림'이다.
    assert_eq!(out.matches("안 깔림").count(), 8, "{out}");
    for h in ["claude", "codex", "agy"] {
        assert!(out.contains(&format!("- {h:<7}")), "{h}");
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

// 잡는 결함: 모르는 옵션·남는 인자·겹친 옵션을 버리고 쓰기가 실행돼, 오타 난 `memory delete <이름> --bogus`가 기억을 지운다.
#[tokio::test]
async fn memory_writes_with_unknown_arguments_are_refused_and_change_nothing() {
    let fx = Fx::new();
    fx.run(Some("main"), ADD).await;
    let before = fx.global_docs();
    let mut add_bogus = ADD.to_vec();
    add_bogus.extend(["--bogus", "x"]);
    let mut add_dup = ADD.to_vec();
    add_dup.extend(["--name", "other"]);
    let cases: Vec<(Vec<&str>, &str)> = vec![
        (
            vec!["memory", "delete", "my-rule", "--bogus"],
            "agentbridge: 알 수 없는 옵션이다: --bogus\n",
        ),
        (
            vec!["memory", "delete", "my-rule", "--name", "x"],
            "agentbridge: 알 수 없는 옵션이다: --name\n",
        ),
        (
            vec!["memory", "delete", "my-rule", "extra"],
            "agentbridge: 알 수 없는 인자다: extra\n",
        ),
        (
            vec!["memory", "update", "my-rule", "--bogus", "v"],
            "agentbridge: 알 수 없는 옵션이다: --bogus\n",
        ),
        (
            vec![
                "memory", "update", "my-rule", "--body", "새", "--scope", "global",
            ],
            "agentbridge: 알 수 없는 옵션이다: --scope\n",
        ),
        (add_bogus, "agentbridge: 알 수 없는 옵션이다: --bogus\n"),
        (add_dup, "agentbridge: --name이 두 번 왔다\n"),
        (
            vec!["memory", "add", "stray", "--scope", "global"],
            "agentbridge: 알 수 없는 인자다: stray\n",
        ),
    ];
    for (argv, want) in cases {
        let r = fx.run(Some("main"), &argv).await;
        assert_eq!((r.exit_code, r.stderr.as_str()), (2, want), "{argv:?}");
        assert!(r.stdout.is_empty(), "{argv:?}");
    }
    assert_eq!(fx.global_docs(), before);
    let r = fx.run(Some("main"), &["memory", "read", "my-rule"]).await;
    assert!(r.stdout.contains("본문이다"), "{}", r.stdout);
}

// 잡는 결함: 이미 경로 키로 쓰던 프로젝트에 origin이 생긴 뒤 잘못된 쓰기를 부르면, 거절(종료 코드 2)하기 전에 프로젝트 기억 폴더를
// origin 키로 옮겨 놓는다. 거절은 디스크를 건드리지 않아야 한다. 올바른 쓰기는 그대로 옮긴다.
#[tokio::test]
async fn rejected_memory_write_does_not_adopt_project_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(&tmp.path().join("home"));
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    let ws = core.paths().workspace_dir("repo-1234");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        ws.join("workspace.json"),
        json!({ "workspacePath": repo, "sessions": [{ "sessionId": "main" }] }).to_string(),
    )
    .unwrap();
    let path_dir = core
        .paths()
        .project_dir(&crate::git_remote::profile_id_for_path(&repo));
    std::fs::create_dir_all(path_dir.join("docs")).unwrap();
    std::fs::write(
        path_dir.join("docs/kept.md"),
        "---\nname: kept\ndescription: d\nmetadata:\n  type: user\n---\n\nb\n",
    )
    .unwrap();
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/repo.git",
        ],
    );

    let run_ws = |session: Option<&'static str>, argv: Vec<&'static str>| {
        let (core, ws) = (core.clone(), ws.clone());
        async move { run(&core, &ws, "repo-1234", session, &argv).await }
    };
    let bad: Vec<(Option<&str>, Vec<&str>)> = vec![
        (
            Some("main"),
            vec![
                "memory",
                "add",
                "--scope",
                "global",
                "--name",
                "Bad",
                "--description",
                "d",
                "--type",
                "user",
                "--body",
                "b",
            ],
        ),
        (Some("main"), vec!["memory", "delete", "kept", "--bogus"]),
        (Some("main"), vec!["memory", "update", "kept"]),
        (
            None,
            vec![
                "memory",
                "add",
                "--scope",
                "global",
                "--name",
                "ok",
                "--description",
                "d",
                "--type",
                "user",
                "--body",
                "b",
            ],
        ),
    ];
    for (session, argv) in bad {
        let r = run_ws(session, argv.clone()).await;
        assert_eq!(r.exit_code, 2, "{argv:?}: {}", r.stderr);
        assert!(
            path_dir.join("docs/kept.md").exists(),
            "{argv:?}: 경로 키 폴더가 옮겨졌다"
        );
    }
    let r = run_ws(
        Some("main"),
        vec![
            "memory",
            "add",
            "--scope",
            "global",
            "--name",
            "ok",
            "--description",
            "d",
            "--type",
            "user",
            "--body",
            "b",
        ],
    )
    .await;
    assert_eq!(r.exit_code, 0, "{}", r.stderr);
    assert!(!path_dir.exists(), "올바른 쓰기는 옛 방식대로 옮긴다");
}

// 잡는 결함: `turns --last`에 값이 없거나 다음이 옵션인데 정수 오류 문구가 나간다(spec/02 4.1절은 '값이 없다').
#[tokio::test]
async fn turns_last_without_value_says_value_missing() {
    let fx = Fx::new();
    for argv in [&["turns", "--last"][..], &["turns", "--last", "--full"]] {
        let r = fx.run(Some("main"), argv).await;
        assert_eq!(
            (r.exit_code, r.stderr.as_str()),
            (2, "agentbridge: --last에 값이 없다\n"),
            "{argv:?}"
        );
    }
    let r = fx.run(Some("main"), &["turns", "--last", "0"]).await;
    assert_eq!(r.stderr, "agentbridge: --last에는 1 이상의 정수가 온다\n");
}
