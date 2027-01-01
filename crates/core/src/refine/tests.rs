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
    assert_eq!(fs::read_link(box_dir.join("auth.json")).unwrap(), auth);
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
    assert_eq!(fs::read_link(box_dir.join("auth.json")).unwrap(), auth);
    assert_eq!(fs::read(&auth).unwrap(), b"dummy");
    assert_eq!(
        fs::metadata(auth).unwrap().permissions().mode() & 0o777,
        0o400
    );
}

#[test]
fn agy_seeds_onboarding_in_the_box_with_shared_macos_services() {
    let dir = tempfile::tempdir().unwrap();
    let home_env = HomeEnv::isolated(dir.path());
    let paths = Paths::new(&home_env, false);
    let executable = dir.path().join("bin");
    std::fs::write(&executable, b"fake").unwrap();
    let (key, box_dir) = home::prepare(&home_env, &paths, Harness::Agy, &executable)
        .unwrap()
        .unwrap();
    assert_eq!(key, "HOME");
    for rel in [
        "Library/Keychains",
        "Library/Caches",
        ".gemini/antigravity-cli/bin",
    ] {
        assert_eq!(
            std::fs::read_link(box_dir.join(rel)).unwrap(),
            dir.path().join(rel)
        );
    }
    let marker: Value = serde_json::from_slice(
        &std::fs::read(box_dir.join(".gemini/antigravity-cli/cache/onboarding.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(marker["onboardingComplete"], true);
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
    stop(&mut child).await;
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
fn fake_harness(dir: &Path, body: &str) -> Command {
    use std::os::unix::fs::PermissionsExt;
    let exe = dir.join("harness");
    let script = format!(
        "#!/bin/sh\nout=$(dirname \"$0\")\nprintf '%s\\n' \"$@\" > \"$out/argv\"\ncat > \"$out/stdin\"\n{body}\n"
    );
    std::fs::write(&exe, script).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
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
        let out = run_headless(&core, harness, command, dir.path(), prompt, None).await;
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
