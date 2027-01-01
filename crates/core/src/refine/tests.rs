use std::sync::Arc;

use crate::contracts::fake::FakeUsageView;
use crate::paths::{HomeEnv, Paths};
use crate::server::conn::ConnShared;

use super::*;

struct FakeRunner<'a>(&'a [(Harness, Result<&'static str, RefineOutcome>)]);

impl Runner for FakeRunner<'_> {
    fn run<'a>(
        &'a self,
        _core: &'a Core,
        harness: Harness,
        _cwd: &'a Path,
        _prompt: &'a str,
        _source: Option<&'a SourceChat>,
    ) -> BoxFuture<'a, Result<String, RefineOutcome>> {
        Box::pin(async move {
            self.0
                .iter()
                .find(|(cli, _)| *cli == harness)
                .expect("unexpected candidate")
                .1
                .map(str::to_owned)
        })
    }
}

fn priority() -> SettingsValues {
    SettingsValues {
        refine_policy: RefinePolicy::Priority,
        ..SettingsValues::default()
    }
}

async fn watch_workspace(core: &Core) -> Arc<ConnShared> {
    let conn = Arc::new(ConnShared::new(1));
    let host = core.attach_host(None, None, conn.clone()).unwrap();
    core.set_host_workspaces(&host, vec!["w".into()]).await;
    conn
}

async fn next_notice(conn: &ConnShared) -> Value {
    let line = tokio::time::timeout(Duration::from_secs(2), conn.outbox.next())
        .await
        .unwrap()
        .unwrap();
    conn.outbox.done_writing(line.len());
    let event: Value = serde_json::from_slice(&line).unwrap();
    assert_eq!(event["method"], "notice");
    event["params"].clone()
}

#[tokio::test]
async fn falls_back_after_quota_and_invalid_ir() {
    let dir = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(dir.path());
    let core = Core::new(
        home.clone(),
        Paths::new(&home, false),
        "test".into(),
        Default::default(),
        Duration::from_secs(5),
        Registry::new(),
    );
    let conn = watch_workspace(&core).await;
    let runner = FakeRunner(&[
        (Harness::Agy, Err(RefineOutcome::Quota)),
        (Harness::Codex, Ok("not JSON")),
        (Harness::Claude, Ok(r#"{"intent":{"goal":"recovered"}} "#)),
    ]);
    let (result, body) = dispatch(
        &runner,
        Dispatch {
            core: &core,
            workspace: "w",
            cwd: dir.path(),
            prompt: "summarize",
            settings: &priority(),
            trigger: Harness::Codex,
            source: None,
        },
    )
    .await;
    assert_eq!(result.outcome, RefineOutcome::Success);
    assert_eq!(result.harness, Some(Harness::Claude));
    let quota = next_notice(&conn).await;
    assert_eq!(quota["kind"], "refine-fallback");
    assert_eq!(quota["harness"], "codex");
    assert!(quota["message"].as_str().unwrap().contains("사용량 한도"));
    let invalid_ir = next_notice(&conn).await;
    assert_eq!(invalid_ir["kind"], "refine-fallback");
    assert_eq!(invalid_ir["harness"], "claude");
    assert!(
        invalid_ir["message"]
            .as_str()
            .unwrap()
            .contains("사용자 토큰")
    );
    assert_eq!(
        body.unwrap()
            .assemble("w", "/project", Harness::Claude, None, "now")
            .intent
            .goal,
        "recovered"
    );
}

#[tokio::test]
async fn exhausted_candidates_never_execute() {
    let dir = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(dir.path());
    let mut registry = Registry::new();
    let usage = Arc::new(FakeUsageView::default());
    usage.exhausted.lock().unwrap().extend(Harness::ALL);
    registry.provide_usage_view(usage);
    let core = Core::new(
        home.clone(),
        Paths::new(&home, false),
        "test".into(),
        Default::default(),
        Duration::from_secs(5),
        registry,
    );
    let conn = watch_workspace(&core).await;
    let (result, body) = dispatch(
        &FakeRunner(&[]),
        Dispatch {
            core: &core,
            workspace: "w",
            cwd: dir.path(),
            prompt: "summarize",
            settings: &priority(),
            trigger: Harness::Codex,
            source: None,
        },
    )
    .await;
    assert_eq!(result.outcome, RefineOutcome::NoCandidate);
    assert_eq!(result.harness, None);
    assert!(body.is_none());
    assert_eq!(next_notice(&conn).await["kind"], "refine-no-candidate");
}

#[test]
fn version_change_rebuilds_readonly_box_without_touching_symlink_target() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let home_env = HomeEnv::isolated(dir.path());
    let paths = Paths::new(&home_env, true);
    let executable = dir.path().join("bin");
    fs::write(&executable, b"first").unwrap();
    let codex = home_env.codex_dir();
    fs::create_dir_all(&codex).unwrap();
    let auth = codex.join("auth.json");
    fs::write(&auth, b"dummy").unwrap();
    fs::set_permissions(&auth, fs::Permissions::from_mode(0o400)).unwrap();

    let (key, box_dir) = home::prepare(&home_env, &paths, Harness::Codex, &executable)
        .unwrap()
        .unwrap();
    assert_eq!(key, "CODEX_HOME");
    assert!(fs::symlink_metadata(box_dir.join("auth.json")).is_err());
    assert!(
        fs::read_to_string(box_dir.join("config.toml"))
            .unwrap()
            .contains("model_instructions_file = \"instructions.md\"\n")
    );
    assert!(box_dir.join("instructions.md").is_file());
    assert!(!box_dir.join(".tmp/plugins").exists());

    let readonly = box_dir.join("readonly");
    fs::create_dir(&readonly).unwrap();
    fs::write(readonly.join("old"), b"old").unwrap();
    fs::set_permissions(&readonly, fs::Permissions::from_mode(0o500)).unwrap();
    fs::write(box_dir.join("config.toml"), "stale = true").unwrap();
    home::prepare(&home_env, &paths, Harness::Codex, &executable).unwrap();
    assert!(readonly.join("old").is_file());
    assert!(
        !fs::read_to_string(box_dir.join("config.toml"))
            .unwrap()
            .contains("stale"),
        "같은 버전의 박스에도 지금 설정이 들어간다"
    );

    fs::write(&executable, b"second").unwrap();
    home::prepare(&home_env, &paths, Harness::Codex, &executable).unwrap();
    assert!(!readonly.exists());

    // 옛 판이 남긴 링크가 있으면 같은 버전이어도 다시 만든다.
    std::os::unix::fs::symlink(&auth, box_dir.join("auth.json")).unwrap();
    fs::write(box_dir.join("marker"), b"old box").unwrap();
    home::prepare(&home_env, &paths, Harness::Codex, &executable).unwrap();
    assert!(!box_dir.join("marker").exists());
    assert!(fs::symlink_metadata(box_dir.join("auth.json")).is_err());
    assert_eq!(fs::read(&auth).unwrap(), b"dummy");
    assert_eq!(
        fs::metadata(auth).unwrap().permissions().mode() & 0o777,
        0o400
    );

    // `CODEX_HOME`이 박스 자리면 사용자의 폴더다. 지우지도 설정을 덮어쓰지도 않는다.
    let shared = HomeEnv {
        codex_home: Some(box_dir.clone()),
        ..home_env.clone()
    };
    fs::write(box_dir.join("auth.json"), "user login").unwrap();
    fs::write(box_dir.join("config.toml"), "user = true").unwrap();
    fs::write(&executable, b"third").unwrap();
    assert!(home::prepare(&shared, &paths, Harness::Codex, &executable).is_err());
    for (file, text) in [("auth.json", "user login"), ("config.toml", "user = true")] {
        assert_eq!(fs::read_to_string(box_dir.join(file)).unwrap(), text);
    }
}

#[test]
fn agy_box_holds_only_the_onboarding_marker_and_the_keychain_link() {
    use std::fs;
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let home_env = HomeEnv::isolated(dir.path());
    let paths = Paths::new(&home_env, false);
    let executable = dir.path().join("bin");
    fs::write(&executable, b"fake").unwrap();
    let prepare = || {
        home::prepare(&home_env, &paths, Harness::Agy, &executable)
            .unwrap()
            .unwrap()
    };
    let (key, box_dir) = prepare();
    assert_eq!(key, "HOME");
    let keychains = box_dir.join("Library/Keychains");
    assert_eq!(
        fs::read_link(&keychains).unwrap(),
        dir.path().join("Library/Keychains")
    );
    let old = ["Library/Caches", ".gemini/antigravity-cli/bin"];
    for rel in old {
        assert!(fs::symlink_metadata(box_dir.join(rel)).is_err(), "{rel}");
    }
    let marker: Value = serde_json::from_slice(
        &fs::read(box_dir.join(".gemini/antigravity-cli/cache/onboarding.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(marker["onboardingComplete"], true);

    // agy가 스스로 만든 폴더는 두고, 옛 판이 남긴 링크는 하나만 있어도 박스를 다시 만든다.
    fs::create_dir_all(box_dir.join(old[0])).unwrap();
    prepare();
    assert!(box_dir.join(old[0]).is_dir());
    for rel in old {
        let target = dir.path().join(rel);
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("kept"), b"user").unwrap();
        let link = box_dir.join(rel);
        let _ = fs::remove_dir(&link);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&target, &link).unwrap();
        prepare();
        assert!(fs::symlink_metadata(&link).is_err(), "{rel}");
        assert!(target.join("kept").is_file(), "{rel}");
    }
}

#[tokio::test]
async fn stop_escalates_to_sigkill_when_sigterm_is_ignored() {
    use std::os::unix::process::ExitStatusExt;
    use tokio::io::AsyncBufReadExt;

    let mut child = tokio::process::Command::new("/bin/sh")
        .args(["-c", "trap '' TERM; echo ready; exec sleep 30"])
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut ready = String::new();
    tokio::io::BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .await
        .unwrap();

    let began = std::time::Instant::now();
    ergane_platform::process::stop(&mut child, STOP_GRACE).await;
    let took = began.elapsed();
    assert!(
        took >= Duration::from_millis(900),
        "SIGTERM 뒤 1초를 기다린다: {took:?}"
    );
    assert!(took < Duration::from_secs(5), "{took:?}");
    let status = child.try_wait().unwrap().expect("거둬졌다");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}

#[test]
fn quota_patterns_follow_typescript_strong_patterns() {
    for text in [
        "Quota exceeded for model",
        "You exceeded your quota",
        "out of quota",
        "Rate limit reached",
        "RESOURCE_EXHAUSTED",
        "HTTP status: 429",
        "429 Too Many Requests",
        "too many requests",
    ] {
        assert!(quota_error(text), "{text}");
    }
    for text in [
        "see line 429 of main.rs",
        "quota is 80% used",
        "limit the rate",
    ] {
        assert!(!quota_error(text), "{text}");
    }
}

#[tokio::test]
async fn assistant_text_follows_each_harness_stream() {
    let claude = format!(
        "{}\n{}\n{}\n",
        serde_json::json!({"type":"system","subtype":"init","tools":"x".repeat(2 * MAX_TEXT)}),
        serde_json::json!({"type":"assistant","message":{"content":[
            {"type":"text","text":"{\"intent\":"},
            {"type":"tool_use","name":"Read"},
            {"type":"text","text":"{}}"}
        ]}}),
        serde_json::json!({"type":"result","is_error":false,"result":"done"}),
    );
    let codex = [
        r#"{"type":"thread.started","thread_id":"t"}"#,
        r#"{"type":"item.completed","item":{"type":"reasoning","text":"a"}}"#,
        r#"{"type":"item.started","item":{"type":"agent_message","text":"ignored"}}"#,
        r#"{"type":"item.completed","item":{"type":"agent_message","text":"b"}}"#,
    ]
    .join("\n");
    let agy = [
        r#"{"event":"init","conversation_id":"c","init":{"cwd":"/tmp","tools":[]}}"#,
        r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"{\"intent\""}}"#,
        r#"{"event":"result","result":{"status":"SUCCESS","response":"{\"intent\":{}}"}}"#,
    ]
    .join("\n");
    for (harness, stdout, text) in [
        (Harness::Claude, claude.as_str(), r#"{"intent":{}}"#),
        (Harness::Codex, codex.as_str(), "ab"),
        (Harness::Agy, agy.as_str(), r#"{"intent":{}}"#),
    ] {
        let collected = collect(harness, stdout.as_bytes()).await.unwrap();
        assert_eq!(collected.text, text, "{harness}");
        assert_eq!(collected.error, "", "{harness}");
    }
}

#[tokio::test]
async fn collected_text_has_its_own_cap() {
    let line =
        serde_json::json!({"type":"item.completed","item":{"text":"x".repeat(1024)}}).to_string();
    let stdout = vec![line.as_str(); MAX_TEXT / 1024 + 1].join("\n");
    assert_eq!(
        collect(Harness::Codex, stdout.as_bytes()).await,
        Err(Failure::OutputLimit)
    );
}

fn finished(code: i32, collected: Collected, stderr: &str) -> Result<Captured, Failure> {
    use std::os::unix::process::ExitStatusExt;
    Ok(Captured {
        status: std::process::ExitStatus::from_raw(code << 8),
        collected,
        stderr: stderr.into(),
    })
}

#[tokio::test]
async fn claude_error_result_counts_as_quota() {
    let stdout = r#"{"type":"result","is_error":true,"result":"API Error: Rate limit reached"}"#;
    let collected = collect(Harness::Claude, stdout.as_bytes()).await.unwrap();
    assert_eq!(
        classify(Harness::Claude, finished(1, collected, "")),
        Err(RefineOutcome::Quota)
    );
    // agy의 `error`는 글이 아니어도 한도를 알아본다.
    for error in [
        r#""RESOURCE_EXHAUSTED (code 429)""#,
        r#"{"code":429,"status":"RESOURCE_EXHAUSTED"}"#,
    ] {
        let stdout = format!(
            r#"{{"event":"result","result":{{"status":"ERROR","response":"","error":{error}}}}}"#
        );
        let collected = collect(Harness::Agy, stdout.as_bytes()).await.unwrap();
        assert_eq!(
            classify(Harness::Agy, finished(1, collected, "")),
            Err(RefineOutcome::Quota),
            "{error}"
        );
    }
}

#[derive(Clone, Default)]
struct Log(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn subscriber(&self) -> impl tracing::Subscriber + Send + Sync {
        let writer = self.clone();
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish()
    }

    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

#[test]
fn failed_run_logs_harness_reason_and_stderr_tail() {
    let log = Log::default();
    let stderr = format!(
        "{}\nerror: model is not supported when using Codex with a ChatGPT account",
        "noise ".repeat(1000)
    );
    let outcome = tracing::subscriber::with_default(log.subscriber(), || {
        classify(Harness::Codex, finished(1, Collected::default(), &stderr))
    });
    assert_eq!(outcome, Err(RefineOutcome::SpawnError));
    let log = log.text();
    assert!(log.contains("codex"), "{log}");
    assert!(log.contains("exit status: 1"), "{log}");
    assert!(log.contains("not supported when using Codex"), "{log}");
    assert!(log.len() < 2000, "stderr는 끝 일부만 남긴다: {}", log.len());
}

// 잡는 결함(spec/02 1.x·8.3절): 시한 60초를 넘겨도 정제 자식이 계속 돌아 요약이 끝나지 않고 자식이 남는다. 넘기면 실패로 치고
// 자식을 거둬야 한다.
#[tokio::test]
async fn run_over_the_time_limit_fails_and_the_child_is_reaped() {
    assert_eq!(LIMIT, Duration::from_secs(60), "spec/03 8.3절의 시한");
    let mut child = tokio::process::Command::new("/bin/sh")
        .args(["-c", "exec sleep 30"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let began = std::time::Instant::now();
    let captured = capture(
        &mut child,
        Harness::Claude,
        None,
        Duration::from_millis(200),
        &|| false,
    )
    .await;
    assert!(matches!(captured, Err(Failure::Timeout)));
    assert!(began.elapsed() < Duration::from_secs(5));
    assert!(child.try_wait().unwrap().is_some(), "자식은 멈춰 거둬졌다");
    assert_eq!(
        classify(Harness::Claude, captured).unwrap_err(),
        RefineOutcome::SpawnError,
        "시한 초과는 실패로 친다(다음 후보로 넘어간다)"
    );
}

// 잡는 결함(spec/03 5.5절): 모든 후보가 실패했는데 `refine-failed` 알림이 가지 않아 요약이 조용히 멈춘다.
#[tokio::test]
async fn failure_of_the_only_candidate_raises_refine_failed() {
    let dir = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(dir.path());
    let core = Core::new(
        home.clone(),
        Paths::new(&home, false),
        "test".into(),
        Default::default(),
        Duration::from_secs(5),
        Registry::new(),
    );
    let conn = watch_workspace(&core).await;
    let runner = FakeRunner(&[(Harness::Claude, Err(RefineOutcome::SpawnError))]);
    let settings = SettingsValues {
        refine_policy: RefinePolicy::Fixed,
        refine_fixed_cli: Harness::Claude,
        ..SettingsValues::default()
    };
    let (result, body) = dispatch(
        &runner,
        Dispatch {
            core: &core,
            workspace: "w",
            cwd: dir.path(),
            prompt: "summarize",
            settings: &settings,
            trigger: Harness::Claude,
            source: None,
        },
    )
    .await;
    assert_eq!(result.outcome, RefineOutcome::SpawnError);
    assert!(body.is_none());
    let notice = next_notice(&conn).await;
    assert_eq!(notice["kind"], "refine-failed");
    assert_eq!(notice["harness"], "claude");
}

#[tokio::test]
async fn closing_core_stops_the_refine_child() {
    let mut child = tokio::process::Command::new("/bin/sh")
        .args(["-c", "exec sleep 30"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let began = std::time::Instant::now();
    let captured = capture(&mut child, Harness::Agy, None, LIMIT, &|| true).await;
    assert!(matches!(captured, Err(Failure::Closing)));
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "{:?}",
        began.elapsed()
    );
    assert!(child.try_wait().unwrap().is_some(), "자식은 멈춰 거둬졌다");
}

// 잡는 결함: 지원이 끝나 하니스 목록에서 빠진 모델이나 다른 하니스에 준 등급의 모델로 요약해 매번 실패한다.
// 기대값 출처: spec/02 3.2절 `refine.model`.
#[tokio::test]
async fn refine_model_is_a_listed_model_of_that_harness_and_tier() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("model-scores.json");
    let table = serde_json::json!({ "models": {}, "tiers": {
        "claude": { "retired": "light", "mid": "standard", "small one": "light" },
        "codex": { "mid": "light" },
    }});
    std::fs::write(&file, table.to_string()).unwrap();
    let scores = models::read_scores(&file).await.unwrap();
    let pick = |tier| {
        let row = |id: &str| ListedModel {
            id: id.into(),
            efforts: vec![],
            aliases: vec![],
        };
        super::pick(
            vec![row("mid"), row("small one")],
            &scores,
            Harness::Claude,
            tier,
        )
    };
    assert_eq!(pick(ModelTier::Light).as_deref(), Some("small one"));
    assert_eq!(pick(ModelTier::Smart), None);
}

#[test]
fn arguments_follow_the_spec_per_harness() {
    assert_eq!(
        args(Harness::Claude, Some("claude-x")),
        [
            "--model",
            "claude-x",
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--safe-mode",
            "--system-prompt",
            "You compress coding agent conversation logs. Follow the instructions in the message and output only what it asks for.",
            "--tools",
            "",
            "--settings",
            r#"{"alwaysThinkingEnabled":false}"#
        ]
    );
    assert_eq!(
        args(Harness::Codex, Some("gpt-x")),
        [
            "-c",
            r#"model="gpt-x""#,
            "exec",
            "--json",
            "--ephemeral",
            "--skip-git-repo-check",
            "-s",
            "read-only",
            "-"
        ]
    );
    assert_eq!(
        args(Harness::Agy, None),
        [
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--dangerously-skip-permissions"
        ]
    );
}

#[tokio::test(flavor = "current_thread")]
async fn unusable_responses_are_logged_per_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(dir.path());
    let core = Core::new(
        home.clone(),
        Paths::new(&home, false),
        "test".into(),
        Default::default(),
        Duration::from_secs(5),
        Registry::new(),
    );
    let log = Log::default();
    let _guard = tracing::subscriber::set_default(log.subscriber());
    let runner = FakeRunner(&[
        (Harness::Agy, Ok("  ")),
        (Harness::Codex, Ok("not JSON")),
        (Harness::Claude, Ok(r#"{"intent":{"goal":"ok"}}"#)),
    ]);
    let (result, _) = dispatch(
        &runner,
        Dispatch {
            core: &core,
            workspace: "w",
            cwd: dir.path(),
            prompt: "summarize",
            settings: &priority(),
            trigger: Harness::Codex,
            source: None,
        },
    )
    .await;
    assert_eq!(result.outcome, RefineOutcome::Success);
    let lines = log.text();
    assert!(
        lines
            .lines()
            .any(|l| l.contains("agy") && l.contains("응답 없음")),
        "{lines}"
    );
    assert!(
        lines
            .lines()
            .any(|l| l.contains("codex") && l.contains("응답 형식 오류")),
        "{lines}"
    );
}

#[tokio::test]
async fn claude_error_result_fails_even_with_exit_code_zero() {
    let stdout = [
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"{\"intent\":{\"goal\":\"partial\"}}"}]}}"#,
        r#"{"type":"result","is_error":true,"result":"Internal error"}"#,
    ]
    .join("\n");
    let collected = collect(Harness::Claude, stdout.as_bytes()).await.unwrap();
    let log = Log::default();
    let outcome = tracing::subscriber::with_default(log.subscriber(), || {
        classify(Harness::Claude, finished(0, collected, ""))
    });
    assert_eq!(outcome, Err(RefineOutcome::SpawnError));
    let log = log.text();
    assert!(
        log.lines()
            .any(|l| l.contains("claude") && l.contains("Internal error")),
        "{log}"
    );
    // agy도 실패 결과에 실린 글은 요약이 아니다.
    let stdout = r#"{"event":"result","result":{"status":"ERROR","response":"{\"intent\":{\"goal\":\"partial\"}}","error":"Internal error"}}"#;
    let collected = collect(Harness::Agy, stdout.as_bytes()).await.unwrap();
    assert_eq!(
        classify(Harness::Agy, finished(0, collected, "")),
        Err(RefineOutcome::SpawnError)
    );
}

/// 가짜 하니스 실행 파일. 받은 표준 입력을 옆의 `stdin`에, 인자를 `argv`에 남기고 `body`를 돈다.
/// 실행 파일은 한 번만 쓴다(바뀌면 박스를 다시 만든다).
fn fake_harness(dir: &Path, body: &str) -> Command {
    use std::os::unix::fs::PermissionsExt;
    let exe = dir.join("harness");
    std::fs::write(dir.join("body"), body).unwrap();
    if !exe.exists() {
        let script = "#!/bin/sh\nout=$(dirname \"$0\")\nprintf '%s\\n' \"$@\" > \"$out/argv\"\ncat > \"$out/stdin\"\n. \"$out/body\"\n";
        std::fs::write(&exe, script).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    Command::new(exe)
}

fn core_in(dir: &Path) -> Core {
    let home = HomeEnv::isolated(dir);
    Core::new(
        home.clone(),
        Paths::new(&home, false),
        "test".into(),
        Default::default(),
        Duration::from_secs(5),
        Registry::new(),
    )
}

// 잡는 결함: 요약 지시를 명령줄에 실어 긴 묶음이 인자 한도에 걸린다. agy에 주는 표준 입력의 모양이 틀려 요약이 실패한다.
// 기대값 출처: spec/03 7.2·8.4절.
#[tokio::test]
async fn prompt_goes_to_stdin_not_the_command_line() {
    let prompt = "첫 줄\n\"둘째\" 줄";
    for (harness, stdout) in [
        (
            Harness::Claude,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"ok"}]}}"#,
        ),
        (
            Harness::Agy,
            r#"{"event":"result","result":{"status":"SUCCESS","response":"ok"}}"#,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let command = fake_harness(dir.path(), &format!("printf '%s\\n' '{stdout}'"));
        let core = core_in(dir.path());
        let out = run_headless(
            &core,
            harness,
            command,
            no_renew(),
            dir.path(),
            prompt,
            None,
        )
        .await;
        assert_eq!(out.as_deref(), Ok("ok"), "{harness}");
        let argv = std::fs::read_to_string(dir.path().join("argv")).unwrap();
        assert!(!argv.contains("둘째"), "{harness}: {argv}");
        let stdin = std::fs::read_to_string(dir.path().join("stdin")).unwrap();
        if harness == Harness::Agy {
            assert_eq!(stdin.find('\n'), Some(stdin.len() - 1), "한 줄: {stdin}");
            let sent: Value = serde_json::from_str(&stdin).unwrap();
            let content = serde_json::json!([{"type":"text","text":prompt}]);
            let want =
                serde_json::json!({"event":"user","message":{"role":"user","content":content}});
            assert_eq!(sent, want);
        } else {
            assert_eq!(stdin, prompt, "{harness}");
        }
    }
}

type Renew = BoxFuture<'static, Result<Command, CoreError>>;

fn no_renew() -> Renew {
    Box::pin(async { Err(CoreError::failed("갱신하지 않는 시험이다")) })
}

/// `exp`만 든 가짜 JWT.
fn fake_jwt(expires_in: u64) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let now = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = serde_json::json!({ "exp": now + expires_in }).to_string();
    format!("e30.{}.sig", URL_SAFE_NO_PAD.encode(claims))
}

fn login(access: &str) -> Value {
    serde_json::json!({
        "auth_mode": "chatgpt",
        "tokens": {
            "id_token": "fake-id",
            "access_token": access,
            "refresh_token": "fake-refresh",
            "account_id": "fake-account",
        },
        "last_refresh": "2026-12-31T00:00:00Z",
    })
}

/// 사용자의 `~/.codex/auth.json`을 둔다.
fn write_login(home: &Path, text: &str) -> PathBuf {
    let path = home.join(".codex/auth.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

/// 박스의 로그인 파일을 옆의 `seen`에 권한째 남기는 가짜 codex. 그 뒤에 `body`를 돈다.
fn fake_codex(dir: &Path, body: &str) -> Command {
    fake_harness(
        dir,
        &format!(
            "rm -f \"$out/seen\" \"$out/link\"\n[ -L \"$CODEX_HOME/auth.json\" ] && touch \"$out/link\"\n[ -f \"$CODEX_HOME/auth.json\" ] && cp -p \"$CODEX_HOME/auth.json\" \"$out/seen\"\n{body}"
        ),
    )
}

const CODEX_OK: &str = r#"printf '%s\n' '{"type":"item.completed","item":{"text":"ok"}}'"#;

async fn run_codex(
    core: &Core,
    dir: &Path,
    body: &str,
    renew: Renew,
) -> Result<String, RefineOutcome> {
    let command = fake_codex(dir, body);
    run_headless(core, Harness::Codex, command, renew, dir, "요약해", None).await
}

fn box_login(core: &Core) -> PathBuf {
    core.paths().cli_home(Harness::Codex).join("auth.json")
}

fn gone(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err()
}

async fn until_exists(path: PathBuf) {
    let wait = async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(10), wait).await;
    assert!(waited.is_ok(), "생기지 않았다: {}", path.display());
}

// 잡는 결함: 사본에 리프레시 토큰이 남거나 다른 사용자가 읽는다. 호출이 성공 · 실패하거나 도중에 버려진 뒤 사본이 남는다.
// 옛 심링크를 따라가 사용자의 auth.json을 바꾸거나 지운다. 기대값 출처: spec/03 8.5절.
#[tokio::test]
async fn codex_gets_a_login_copy_that_never_outlives_the_call() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let access = fake_jwt(86400);
    let original = login(&access).to_string();
    let user = write_login(dir.path(), &original);
    let core = core_in(dir.path());
    let mut copied = login(&access);
    copied["tokens"]["refresh_token"] = "".into();

    for (body, want) in [
        (CODEX_OK, Ok("ok".to_owned())),
        ("exit 1", Err(RefineOutcome::SpawnError)),
    ] {
        assert_eq!(run_codex(&core, dir.path(), body, no_renew()).await, want);
        let seen = dir.path().join("seen");
        let sent: Value = serde_json::from_slice(&std::fs::read(&seen).unwrap()).unwrap();
        assert_eq!(sent, copied, "{body}");
        let mode = std::fs::metadata(&seen).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{body}");
        assert!(gone(&dir.path().join("link")), "{body}");
        assert!(gone(&box_login(&core)), "{body}");
        assert_eq!(std::fs::read_to_string(&user).unwrap(), original, "{body}");

        // 다음 경우는 옛 판이 남긴 심링크에서 시작한다.
        std::os::unix::fs::symlink(&user, box_login(&core)).unwrap();
    }

    std::fs::remove_file(box_login(&core)).unwrap();
    std::fs::remove_file(dir.path().join("seen")).unwrap();
    let run = run_codex(&core, dir.path(), "exec sleep 30", no_renew());
    tokio::select! {
        out = run => panic!("끝나면 안 된다: {out:?}"),
        () = until_exists(dir.path().join("seen")) => {}
    }
    assert!(gone(&box_login(&core)));
    assert_eq!(std::fs::read_to_string(&user).unwrap(), original);
}

// 잡는 결함: core가 내려가면서 도는 codex 요약을 기다리지 않고 끝나 로그인 사본이 남는다. 기대값 출처: spec/03 8.5절.
#[tokio::test]
async fn closing_core_waits_until_the_login_copy_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    write_login(dir.path(), &login(&fake_jwt(86400)).to_string());
    let core = core_in(dir.path());
    let (running, at) = (core.clone(), dir.path().to_owned());
    // SIGTERM을 무시해 사본이 1초 넘게 남는다(같이 도는 시험이 대기를 잠깐 늘려도 결함이 드러난다).
    let body = "trap '' TERM; exec sleep 30";
    let run = tokio::spawn(async move { run_codex(&running, &at, body, no_renew()).await });
    until_exists(dir.path().join("seen")).await;
    core.shutdown(crate::protocol::CloseReason::Idle).await;
    wait_closed().await;
    assert!(gone(&box_login(&core)));
    assert_eq!(run.await.unwrap(), Err(RefineOutcome::SpawnError));

    // 모델 조회나 토큰 갱신 사이에 내려가기가 시작됐으면 사본을 만들지 않는다(대기가 이미 지나갔을 수 있다).
    std::fs::remove_file(dir.path().join("seen")).unwrap();
    let out = run_codex(&core, dir.path(), CODEX_OK, no_renew()).await;
    assert_eq!(out, Err(RefineOutcome::SpawnError));
    assert!(gone(&dir.path().join("seen")));
}

/// `CODEX_HOME`이 `~/.codex`일 때 그 `auth.json`을 `renewed` 토큰으로 바꾸는 가짜 갱신. 돌 때마다 `renewals`에 한 줄을 남긴다.
fn fake_renewal(dir: &Path, succeeds: bool) -> Renew {
    std::fs::write(dir.join("renewed.json"), login("renewed").to_string()).unwrap();
    let write = if succeeds {
        "[ \"$CODEX_HOME\" = \"$0/.codex\" ] && cp \"$0/renewed.json\" \"$0/.codex/auth.json\""
    } else {
        "exit 1"
    };
    let script = format!("cat >/dev/null; echo run >> \"$0/renewals\"; sleep 0.3; {write}");
    let mut command = Command::new("/bin/sh");
    command.args(["-c", &script]).arg(dir);
    Box::pin(async move { Ok(command) })
}

// 잡는 결함: 곧 만료될 토큰을 갱신하지 않고 사본을 만들어 요약이 로그인 오류로 끝난다. 갱신에 실패하면 요약을 버린다.
// 사용량 쪽 갱신이 도는 동안 갱신을 하나 더 띄워 이미 쓴 리프레시 토큰을 보내거나, 바뀌는 중인 파일로 사본을 만든다.
// 갱신 줄을 기다리는 사이 core가 내려가기 시작했는데 갱신을 새로 띄운다. 범위를 넘는 `exp`에 패닉한다.
// 만료를 본 홈이 아닌 곳의 로그인을 갱신한다.
// 기대값 출처: spec/03 8.5절(5분), spec/02 5절.
#[tokio::test]
async fn expiring_token_is_renewed_before_the_copy() {
    // 만료까지, 요약의 갱신 성공, 도는 사용량 갱신의 성공, 그 사이 core 종료, 갱신 횟수, 사본이 새 토큰인가(None은 사본 없음)
    for (expires_in, succeeds, usage_renewal, closing, renewals, copied) in [
        (240, true, None, false, 1, Some(true)),
        (600, true, None, false, 0, Some(false)),
        (240, false, None, false, 1, Some(false)),
        (u64::MAX / 2, true, None, false, 0, Some(false)),
        (240, true, Some(true), false, 1, Some(true)),
        (600, true, Some(true), false, 1, Some(true)),
        (240, true, Some(false), true, 1, None),
    ] {
        let case = format!("{expires_in} {succeeds} {usage_renewal:?} {closing}");
        let dir = tempfile::tempdir().unwrap();
        let old = fake_jwt(expires_in);
        write_login(dir.path(), &login(&old).to_string());
        let mut registry = Registry::new();
        crate::usage::register(&mut registry);
        let home = HomeEnv::isolated(dir.path());
        let core = Core::new(
            home.clone(),
            Paths::new(&home, false),
            "test".into(),
            Default::default(),
            Duration::from_secs(5),
            registry,
        );
        let usage = core.usage_view();
        let codex = home.codex_dir();
        let renew = fake_renewal(dir.path(), succeeds);
        let summary = run_codex(&core, dir.path(), CODEX_OK, renew);
        let out = if let Some(succeeds) = usage_renewal {
            let renew = fake_renewal(dir.path(), succeeds);
            let first = async { drop(usage.codex_login("test", &codex, &|| true, renew).await) };
            let close = async {
                if closing {
                    core.shutdown(crate::protocol::CloseReason::Idle).await;
                }
            };
            tokio::join!(biased; first, summary, close).1
        } else {
            summary.await
        };
        let want = copied.map(|_| "ok".to_owned());
        assert_eq!(out, want.ok_or(RefineOutcome::SpawnError), "{case}");
        let ran = std::fs::read_to_string(dir.path().join("renewals")).unwrap_or_default();
        assert_eq!(ran.lines().count(), renewals, "{case}");
        let seen = std::fs::read(dir.path().join("seen")).ok();
        let seen = seen.map(|raw| serde_json::from_slice::<Value>(&raw).unwrap());
        let seen = seen.as_ref().map(|v| &v["tokens"]["access_token"]);
        let want = copied.map(|new| Value::from(if new { "renewed" } else { &old }));
        assert_eq!(seen, want.as_ref(), "{case}");
    }
}

// 잡는 결함: API 키로 로그인한 사용자의 codex 요약에 로그인이 실리지 않는다. 사용자의 auth.json이 없거나 깨졌을 때 하니스를
// 돌리지 않는다. 기대값 출처: spec/03 8.5절.
#[tokio::test]
async fn login_without_tokens_is_copied_and_unreadable_login_is_left_out() {
    let api_key = r#"{"OPENAI_API_KEY":"sk-fake","auth_mode":"apikey"}"#;
    for (user, copied) in [
        (Some(api_key), Some(api_key)),
        (Some("not json"), None),
        (None, None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        if let Some(text) = user {
            write_login(dir.path(), text);
        }
        let core = core_in(dir.path());
        let out = run_codex(&core, dir.path(), CODEX_OK, no_renew()).await;
        assert_eq!(out.as_deref(), Ok("ok"), "{user:?}");
        let seen = std::fs::read(dir.path().join("seen")).ok();
        let seen = seen.map(|raw| serde_json::from_slice::<Value>(&raw).unwrap());
        let want = copied.map(|text| serde_json::from_str::<Value>(text).unwrap());
        assert_eq!(seen, want, "{user:?}");
    }
}

// 잡는 결함: 요약 도중 꺼진 core의 로그인 사본이 다음 요약 때까지 남는다. 박스가 링크이거나 사용자의 codex 홈이면 기동
// 정리가 사용자의 auth.json을 지운다. 리프레시 토큰이 남은, 우리 사본이 아닌 파일을 지운다.
// 기대값 출처: spec/03 8.5절(사본은 리프레시 토큰을 빈 글자로 바꾼 것).
#[tokio::test]
async fn core_start_removes_only_a_login_copy_left_behind() {
    use std::os::unix::fs::symlink;

    let copy = r#"{"tokens":{"refresh_token":""}}"#;
    let cut = r#"{"tokens":{"refr"#;
    let api_key = r#"{"OPENAI_API_KEY":"sk-fake"}"#;
    let foreign = r#"{"tokens":{"refresh_token":"fake-refresh"}}"#;
    for (links, left, removed) in [
        (None, copy, true),
        (None, cut, true),
        (None, api_key, true),
        (None, foreign, false),
        (Some("box to codex home"), copy, false),
        (Some("codex home to box"), copy, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(dir.path());
        let boxed = Paths::new(&home, false).cli_home(Harness::Codex);
        let codex = home.codex_dir();
        std::fs::create_dir_all(boxed.parent().unwrap()).unwrap();
        match links {
            Some("box to codex home") => {
                std::fs::create_dir(&codex).unwrap();
                symlink(&codex, &boxed).unwrap();
            }
            Some(_) => {
                std::fs::create_dir(&boxed).unwrap();
                symlink(&boxed, &codex).unwrap();
            }
            None => std::fs::create_dir(&boxed).unwrap(),
        }
        std::fs::write(boxed.join("auth.json"), left).unwrap();
        let core = Core::start_in_process(dir.path(), false).await.unwrap();
        assert_eq!(gone(&boxed.join("auth.json")), removed, "{links:?} {left}");
        core.shutdown(crate::protocol::CloseReason::Idle).await;
    }
}
