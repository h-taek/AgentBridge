//! 세션 수명·실행 인자·훅 처리·프롬프트·복구(spec/03 7.1·7.2·7.4·10.3·2.3절).

mod common;
mod fake_harness;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ergane_core::contracts::{NewSession, PtyHandle, Reopened, TurnEvents, TurnSignal, TurnTarget};
use ergane_core::registry::BoxFuture;
use ergane_core::types::SessionKind;
use ergane_core::workspace_store::{self, SessionPatch};
use ergane_core::{Core, CoreError};
use fake_harness::{Rig, RigOptions, after, run_script, until};
use serde_json::{Value, json};

fn lines(p: &std::path::Path) -> usize {
    std::fs::read_to_string(p).map_or(0, |t| t.lines().count())
}

// 잡는 결함: 하니스별 새 세션·이어 열기 인자가 spec/03 7.2절 표와 어긋난다(이어 열기에 첫 프롬프트·이름을 다시 넣거나,
// 기록이 있는데 새 세션으로 띄움). 그리고 가짜 하니스가 부른 훅으로 codex·agy 세션 id가 확정되지 않거나, 종료 훅 뒤 턴이
// 기록되지 않는다(실행 계획 → 훅 → 턴 기록 배선).
#[tokio::test(flavor = "multi_thread")]
async fn new_and_resumed_args_follow_harness_table() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let ws_dir = rig.core.paths().workspace_dir(&ws);
    let proj = rig.workspace_json(&ws)["workspacePath"]
        .as_str()
        .unwrap()
        .to_owned();
    let root = rig.core.paths().root().to_string_lossy().into_owned();
    let extra = json!({ "title": "이름", "prompt": "첫 말", "model": "m1", "effort": "high" });
    let turns = rig.core.paths().turns_jsonl(&ws);

    for (i, harness) in ["claude", "codex", "agy"].into_iter().enumerate() {
        let (sid, _) = rig.create(&mut a, harness, extra.clone()).await;
        let plan = rig.pty.last_plan();
        let sdir = rig.core.paths().session_dir(&ws, &sid);
        let s = |x: &str| x.to_owned();
        assert_eq!(plan.env["ERGANE_WS_SESSION"], sid);
        assert_eq!(plan.env["ERGANE_WS_DIR"], ws_dir.to_string_lossy());
        assert!(plan.env.contains_key("ERGANE_CLI"));
        assert_eq!((plan.cols, plan.rows), (100, 30));
        let args = plan.args.clone();
        match harness {
            "claude" => {
                let file = sdir.join("ergane-instructions.md");
                assert_eq!(
                    args,
                    [
                        s("--session-id"),
                        sid.clone(),
                        s("--add-dir"),
                        ws_dir.to_string_lossy().into_owned(),
                        s("--append-system-prompt-file"),
                        file.to_string_lossy().into_owned(),
                        s("--model"),
                        s("m1"),
                        s("--effort"),
                        s("high"),
                        s("--name"),
                        s("이름"),
                        s("--"),
                        s("첫 말"),
                    ]
                );
                assert!(std::fs::read_to_string(file).unwrap().contains("# Ergane"));
                assert_eq!(
                    rig.session_json(&ws, &sid)["modelSessionId"],
                    sid,
                    "claude는 미리 발급한 id"
                );
            }
            "codex" => {
                assert_eq!(
                    args[0..3],
                    [
                        s("--no-daemon"),
                        s("-c"),
                        format!("sandbox_workspace_write.writable_roots=[\"{root}\"]")
                    ]
                );
                assert_eq!(args[3], "-c");
                assert!(args[4].starts_with("developer_instructions=\"# Ergane"));
                assert_eq!(
                    args[5..],
                    [
                        s("-c"),
                        s("model=\"m1\""),
                        s("-c"),
                        s("model_reasoning_effort=\"high\""),
                        s("--"),
                        s("첫 말")
                    ]
                );
                assert_eq!(
                    rig.session_json(&ws, &sid)["pendingHarnessTitle"],
                    "이름",
                    "codex 이름은 세션이 생긴 뒤 넣는다"
                );
            }
            _ => {
                let agy_dir = sdir.join("agy");
                assert_eq!(
                    args,
                    [
                        s("--add-dir"),
                        proj.clone(),
                        s("--add-dir"),
                        agy_dir.to_string_lossy().into_owned(),
                        s("--model"),
                        s("m1-high"),
                        s("--dangerously-skip-permissions"),
                        s("-i"),
                        s("첫 말"),
                    ]
                );
                assert!(agy_dir.join("GEMINI.md").is_file());
                assert!(plan.env.contains_key("ANTIGRAVITY_SERVER_CSRF_TOKEN"));
            }
        }

        // 가짜 하니스가 한 턴(시작 훅 → transcript → 종료 훅)을 한다.
        run_script(&plan, &rig.home.path().join(format!("{harness}.args"))).await;
        until("턴 기록", || lines(&turns) == i + 1).await;
        let msid = rig.session_json(&ws, &sid)["modelSessionId"]
            .as_str()
            .unwrap()
            .to_owned();
        match harness {
            "codex" => assert!(msid.starts_with("fake-codex-"), "codex id 확정: {msid}"),
            "agy" => assert!(msid.starts_with("fake-agy-"), "agy id 확정: {msid}"),
            _ => assert_eq!(msid, sid),
        }

        // 끝내고 이어 연다: 이어 열기 인자, 첫 프롬프트·이름 없음.
        let r = a
            .request("session.detach", json!({ "sessionId": sid }))
            .await
            .unwrap();
        assert_eq!(r["ended"], true);
        assert!(rig.session_json(&ws, &sid)["closedAt"].is_string());
        let r = a
            .request(
                "session.open",
                json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
            )
            .await
            .unwrap();
        assert_eq!(
            (r["running"].clone(), r["cols"].clone()),
            (json!(true), json!(80))
        );
        assert!(rig.session_json(&ws, &sid)["closedAt"].is_null());
        let args = rig.pty.last_plan().args;
        assert!(
            !args.iter().any(|x| x == "첫 말" || x == "--name"),
            "{harness} 이어 열기에 첫 프롬프트·이름: {args:?}"
        );
        match harness {
            "claude" => assert_eq!(after(&args, "--resume"), Some(sid.as_str())),
            "codex" => {
                assert_eq!(args[0], "--no-daemon");
                let tail = ["-c", "tui.resume_cwd=\"current\"", "resume", &msid];
                assert!(args.ends_with(&tail.map(String::from)), "{args:?}");
            }
            _ => assert_eq!(after(&args, "--conversation"), Some(msid.as_str())),
        }
        a.request("session.detach", json!({ "sessionId": sid }))
            .await
            .unwrap();

        // 지시와 함께 이어 열면(`agent send`) 첫 프롬프트와 같은 자리에 들어간다.
        let opened = rig
            .core
            .session_lifecycle()
            .reopen(rig.core.clone(), sid.clone(), "더".into(), vec![])
            .await
            .unwrap();
        assert_eq!(opened, Reopened::Continued, "{harness}");
        let args = rig.pty.last_plan().args;
        let tail: &[&str] = match harness {
            "claude" => &["--", "더"],
            "codex" => &[
                "-c",
                "tui.resume_cwd=\"current\"",
                "resume",
                &msid,
                "--",
                "더",
            ],
            _ => &["-i", "더"],
        };
        assert!(
            args.ends_with(&tail.iter().map(|x| x.to_string()).collect::<Vec<_>>()),
            "{args:?}"
        );
        rig.core
            .session_lifecycle()
            .close(rig.core.clone(), sid)
            .await
            .unwrap();
    }
}

// 잡는 결함: 메인 세션의 지시문이 코디네이터 설정을 따르지 않아, 없는 스킬을 가리키거나 켜도 에이전트가 스킬을 모른다.
#[tokio::test(flavor = "multi_thread")]
async fn main_instructions_follow_the_coordinator_setting() {
    let rig = Rig::start().await;
    let (mut host, ws) = rig.host(true).await;
    for on in [false, true] {
        host.request(
            "settings.set",
            json!({ "patch": { "experimental.coordinator": on } }),
        )
        .await
        .unwrap();
        let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
        let file = rig
            .core
            .paths()
            .session_dir(&ws, &sid)
            .join("ergane-instructions.md");
        let text = std::fs::read_to_string(file).unwrap();
        assert_eq!(text.contains("`ergane-coordinator`"), on);
    }
}

// 잡는 결함: claude를 `--add-dir <워크스페이스 데이터 폴더>`로 띄우면서 그 폴더를 `~/.claude.json`에 신뢰로 미리 기록하지
// 않아 새 세션마다 "새 폴더를 추가한다" 질문이 뜬다. 반대로 사용자 프로젝트 폴더(cwd)까지 신뢰로 기록한다.
// 기대값 출처: spec/03 7.2절(늘 붙는 인자 아래 문단). 기록 규칙 자체(기존 키 보존, 이미 true면 안 씀)는 trust 단위 시험이 본다.
#[tokio::test(flavor = "multi_thread")]
async fn claude_launch_trusts_workspace_data_folder_only() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let ws_dir = rig.core.paths().workspace_dir(&ws);
    let config = rig.home.path().join(".claude.json");
    assert!(!config.exists(), "시작 전에는 신뢰 기록이 없다");

    rig.create(&mut a, "claude", json!({})).await;
    let plan = rig.pty.last_plan();
    assert_eq!(after(&plan.args, "--add-dir"), ws_dir.to_str());

    let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    let projects = parsed["projects"].as_object().unwrap();
    assert_eq!(
        projects[ws_dir.to_str().unwrap()]["hasTrustDialogAccepted"],
        json!(true)
    );
    assert!(
        !projects.contains_key(plan.cwd.to_str().unwrap()),
        "사용자 프로젝트 폴더는 기록하지 않는다: {projects:?}"
    );
}

// 잡는 결함: 사용자 실행 인자가 우리 인자 뒤에 붙거나 금지 인자가 빠지지 않거나 뺀 것을 알리지 않는다. agy를 첫 프롬프트와
// 함께 띄울 때 `--remote-control`을 기동 인자에 남기거나 첫 턴 시작 뒤 넣지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn user_launch_args_prefix_drop_and_late_remote_control() {
    let rig = Rig::start_with(RigOptions {
        settings: Some(json!({
            "launchArgs.claude": ["--verbose", "--model", "x"],
            "launchArgs.agy": ["--remote-control"],
        })),
        ..Default::default()
    })
    .await;
    let (mut a, ws) = rig.host(true).await;
    rig.create(&mut a, "claude", json!({})).await;
    let args = rig.pty.last_plan().args;
    assert_eq!(args[0], "--verbose");
    assert!(!args.iter().any(|x| x == "x"), "금지 인자 값: {args:?}");
    let n = a
        .next_event_named("notice", Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(n["params"]["kind"], "launch-args-dropped");

    let (sid, _) = rig.create(&mut a, "agy", json!({ "prompt": "go" })).await;
    let args = rig.pty.last_plan().args;
    assert!(!args.iter().any(|x| x == "--remote-control"), "{args:?}");
    let h = rig.pty.last();
    rig.hook(
        &ws,
        &sid,
        "agy",
        "PreInvocation",
        json!({ "conversationId": "g1" }),
    )
    .await;
    until("첫 턴 뒤 /remote-control", || {
        let w: Vec<Vec<u8>> = h
            .writes
            .lock()
            .unwrap()
            .iter()
            .map(|(_, b)| b.clone())
            .collect();
        w == [b"/remote-control".to_vec(), b"\r".to_vec()]
    })
    .await;
}

// 잡는 결함: 서브 세션이 메인 지시문을 받거나 부모·이름 없이 등록된다. 셸 세션이 하니스 어댑터를 거치거나 하니스 이름으로
// 저장된다(model은 null이어야 한다).
#[tokio::test(flavor = "multi_thread")]
async fn sub_and_shell_sessions() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (parent, _) = rig.create(&mut a, "claude", json!({})).await;
    let proj = std::path::PathBuf::from(rig.workspace_json(&ws)["workspacePath"].as_str().unwrap());
    let (desktop, _) = rig.host_app("desktop", false).await;
    let c = rig
        .core
        .session_lifecycle()
        .create(
            rig.core.clone(),
            NewSession {
                workspace_id: ws.clone(),
                kind: SessionKind::Cli,
                harness: Some(ergane_core::harness::Harness::Claude),
                model: Some("opus".into()),
                effort: None,
                title: Some("일꾼".into()),
                prompt: Some("일".into()),
                shell: None,
                cwd: proj.clone(),
                isolated: false,
                parent_session_id: Some(parent.clone()),
                agent_name: Some("bridge".into()),
                agent_role: None,
                launch_args: vec![],
                size: None,
                open_tab_hosts: vec![desktop.host_id.clone().unwrap()],
            },
        )
        .await
        .unwrap();
    let file = rig.core.paths().claude_instructions_md(&ws, &c.session_id);
    let text = std::fs::read_to_string(file).unwrap();
    assert!(text.contains("This session is a subagent"), "서브 지시문");
    assert!(text.contains("## Browser"), "탭이 데스크톱에 열리는 서브");
    let m = rig.session_json(&ws, &c.session_id);
    assert_eq!(
        (
            m["parentSessionId"].clone(),
            m["agentName"].clone(),
            m["subModel"].clone()
        ),
        (json!(parent), json!("bridge"), json!("opus"))
    );
    assert_eq!(
        (rig.pty.last_plan().cols, rig.pty.last_plan().rows),
        (100, 30),
        "부른 세션의 크기"
    );

    let r = a
        .request("session.create", json!({ "workspacePath": rig.proj_str(), "kind": "shell", "shell": "/bin/sh", "cols": 80, "rows": 24 }))
        .await
        .unwrap();
    let plan = rig.pty.last_plan();
    assert_eq!(
        (
            plan.program.to_string_lossy().into_owned(),
            plan.args.len(),
            plan.kind
        ),
        ("/bin/sh".into(), 0, SessionKind::Shell)
    );
    assert!(!plan.env.contains_key("ERGANE_WS_SESSION"));
    let m = rig.session_json(&ws, r["sessionId"].as_str().unwrap());
    assert_eq!(
        (m["model"].clone(), m["kind"].clone(), m["shell"].clone()),
        (Value::Null, json!("shell"), json!("/bin/sh"))
    );
}

/// 턴 시작마다 세대를 올리고(세대의 원본), 종료 신호에 실려 온 세대를 적고, 문이 닫혀 있으면 `turn_ended`를 열릴 때까지
/// 붙잡는 턴 기록.
#[derive(Default)]
struct GateTurns {
    generation: std::sync::atomic::AtomicU64,
    gens: Mutex<Vec<Option<u64>>>,
    hold: Mutex<Option<Arc<tokio::sync::Notify>>>,
}

impl TurnEvents for GateTurns {
    fn turn_started(&self, _c: Core, _t: TurnTarget) -> BoxFuture<'static, Result<(), CoreError>> {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
    fn current_generation(&self, _session_id: &str) -> Option<u64> {
        Some(self.generation.load(std::sync::atomic::Ordering::SeqCst))
    }
    fn turn_ended(
        &self,
        _c: Core,
        _t: TurnTarget,
        s: TurnSignal,
    ) -> BoxFuture<'static, Result<(), CoreError>> {
        self.gens.lock().unwrap().push(s.start_generation);
        let hold = self.hold.lock().unwrap().clone();
        Box::pin(async move {
            if let Some(n) = hold {
                n.notified().await;
            }
            match s.transcript_path {
                None => Err(CoreError::invalid("Stop 신호에 transcript 경로가 없다")),
                Some(_) => Ok(()),
            }
        })
    }
    fn session_ended(&self, _c: Core, _t: TurnTarget) -> BoxFuture<'static, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }
}

// 잡는 결함: 오류로 끝난 codex 턴(Stop 훅이 오지 않음)을 rollout 감시가 잡지 못한다 — 턴 시작 훅이 적은 감시 재료(턴 id·
//   rollout 경로·그때 크기)와 감시가 읽는 칸이 어긋나거나, 감시가 활동 판정 주기에 붙지 않거나, 실패 신호에 오류를 고쳐 싣는다.
// 기존 시험이 못 잡는 이유: capture 단위 시험은 rollout 읽기 함수만 본다. 시작 훅 → 주기 감시 → 종료 신호 쓰기의 이음은 여기서만 본다.
// 기대값 출처: spec/03 10.3절 '실패 종료'의 codex, research/02(2026-12-20 rollout의 `task_complete` 모양).
// 경우: 시작 훅 뒤 그 턴의 오류 `task_complete` 한 줄.
#[tokio::test(flavor = "multi_thread")]
async fn codex_failed_turn_is_caught_from_rollout() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "codex", json!({})).await;
    let d = tempfile::tempdir().unwrap();
    let rollout = d.path().join("rollout.jsonl");
    std::fs::write(&rollout, "{\"type\":\"session_meta\"}\n").unwrap();
    rig.hook(
        &ws,
        &sid,
        "codex",
        "UserPromptSubmit",
        json!({ "session_id": "01a292e9-35c0-7f83-9958-c95ae9276492", "turn_id": "t1",
                "transcript_path": rollout }),
    )
    .await;
    let error = json!({ "message": "You've hit your usage limit.", "codex_error_info": "usage_limit_exceeded" });
    let line = json!({ "type": "event_msg",
                       "payload": { "type": "task_complete", "turn_id": "t1", "last_agent_message": null, "error": error } });
    let mut body = std::fs::read_to_string(&rollout).unwrap();
    body.push_str(&format!("{line}\n"));
    std::fs::write(&rollout, body).unwrap();

    let signal_path = rig.core.paths().turn_signal_json(&ws, &sid);
    let read =
        || -> Option<Value> { serde_json::from_slice(&std::fs::read(&signal_path).ok()?).ok() };
    let mut signal = None;
    for _ in 0..150 {
        signal = read().filter(|s| s["failed"] == true);
        if signal.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let signal = signal.expect("15초 안에 실패 종료 신호가 오지 않았다");
    assert_eq!(
        (
            signal["event"].clone(),
            signal["complete"].clone(),
            signal["failure"].clone()
        ),
        (json!("task_complete"), json!(false), error)
    );
}

// 잡는 결함: transcript 경로 없는 종료 신호를 조용히 버려 훅 상태·`hook-error.json`에 사유가 남지 않는다. 종료 신호에 받은
// 순간의 턴 세대를 싣지 않아 늦게 처리된 앞 턴 신호가 다음 턴을 닫는다. 훅 처리가 세션 줄을 잡아 같은 세션의 `detach`가
// 턴 기록이 끝날 때까지 막힌다.
#[tokio::test(flavor = "multi_thread")]
async fn hook_errors_generations_and_detach_not_blocked() {
    let turns = Arc::new(GateTurns::default());
    let t2 = turns.clone();
    let rig = Rig::start_with(RigOptions {
        configure: Box::new(move |r| r.provide_turn_events(t2)),
        ..Default::default()
    })
    .await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "agy", json!({})).await;

    let start = json!({ "conversationId": "g1" });
    let stop = json!({ "conversationId": "g1", "transcriptPath": "/t.jsonl", "fullyIdle": true });
    rig.hook(&ws, &sid, "agy", "PreInvocation", start.clone())
        .await;
    rig.hook(&ws, &sid, "agy", "Stop", stop.clone()).await;
    rig.hook(&ws, &sid, "agy", "PreInvocation", start.clone())
        .await;
    let out = rig
        .hook(
            &ws,
            &sid,
            "agy",
            "Stop",
            json!({ "conversationId": "g1", "fullyIdle": true }),
        )
        .await;
    assert_eq!(out, json!({ "decision": "stop" }));
    assert_eq!(*turns.gens.lock().unwrap(), [Some(1), Some(2)]);
    assert_eq!(rig.session_json(&ws, &sid)["modelSessionId"], "g1");
    let err: Value = serde_json::from_slice(
        &std::fs::read(rig.core.paths().hook_error_json(&ws, &sid)).unwrap(),
    )
    .unwrap();
    assert_eq!(
        (err["agent"].clone(), err["event"].clone()),
        (json!("agy"), json!("Stop"))
    );
    assert!(err["message"].as_str().unwrap().contains("transcript"));
    let st = a.request("install.status", json!({})).await.unwrap();
    assert!(
        st["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["harness"] == "agy" && i["kind"] == "runtime"),
        "훅 상태: {st}"
    );

    // 턴 기록이 붙잡힌 동안 같은 세션의 detach.
    let gate = Arc::new(tokio::sync::Notify::new());
    *turns.hold.lock().unwrap() = Some(gate.clone());
    let core_sock = rig.sock();
    let ws_dir = rig.core.paths().workspace_dir(&ws);
    let sid2 = sid.clone();
    let pending = tokio::spawn(async move {
        let mut c = common::Client::connect(&core_sock).await;
        c.hello_hook(&ws_dir, &sid2).await.unwrap();
        c.request(
            "hook.event",
            json!({ "agent": "agy", "event": "Stop", "stdin": stop.to_string(), "env": {} }),
        )
        .await
    });
    until("훅이 턴 기록에 들어감", || {
        turns.gens.lock().unwrap().len() == 3
    })
    .await;
    let r = tokio::time::timeout(
        Duration::from_secs(5),
        a.request("session.detach", json!({ "sessionId": sid })),
    )
    .await
    .expect("훅 처리 중 detach가 막혔다")
    .unwrap();
    assert_eq!(r["ended"], true);
    gate.notify_waiters();
    pending.await.unwrap().unwrap();
}

// 잡는 결함: 띄우기에 실패한 새 세션의 기록이 남아 목록에 유령 세션이 생긴다. 반대로 이어 열기에 실패하면 기존 세션 기록이
// 지워진다.
#[tokio::test(flavor = "multi_thread")]
async fn spawn_failure_rolls_back_create_but_keeps_open() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "codex", json!({})).await;
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    rig.pty.fail(true);
    let e = a
        .request("session.create", json!({ "workspacePath": rig.proj_str(), "kind": "cli", "harness": "claude", "cols": 80, "rows": 24 }))
        .await
        .unwrap_err();
    assert_eq!(common::kind(&e), "failed");
    assert_eq!(
        rig.workspace_json(&ws)["sessions"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "만든 기록을 되돌린다"
    );
    let dirs: Vec<_> = std::fs::read_dir(rig.core.paths().workspace_dir(&ws).join("sessions"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(dirs, std::slice::from_ref(&sid), "만든 세션 폴더도 지운다");
    let e = a
        .request(
            "session.open",
            json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
        )
        .await
        .unwrap_err();
    assert_eq!(common::kind(&e), "failed");
    assert!(
        rig.session_json(&ws, &sid)["closedAt"].is_string(),
        "이어 열기 실패는 기록을 그대로 둔다"
    );
}

// 잡는 결함: 세션 폴더를 만들지 못했을 때 `workspace.json`에 세션 등록만 남아 목록에 띄워지지 않은 유령 세션이 생긴다
// (spec/03 7.1절: 띄우기 실패 시 `create`는 등록을 되돌린다). 위 시험은 PTY 띄우기 실패만 만든다.
// 경우: 세션 폴더가 들어갈 `sessions`가 폴더가 아닌 파일이다.
#[tokio::test(flavor = "multi_thread")]
async fn session_dir_failure_rolls_back_registration() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let sessions = rig.core.paths().workspace_dir(&ws).join("sessions");
    let _ = std::fs::remove_dir_all(&sessions);
    std::fs::write(&sessions, b"x").unwrap();
    let e = a
        .request("session.create", json!({ "workspacePath": rig.proj_str(), "kind": "cli", "harness": "claude", "cols": 80, "rows": 24 }))
        .await
        .unwrap_err();
    assert_eq!(common::kind(&e), "failed");
    assert_eq!(
        rig.workspace_json(&ws)["sessions"]
            .as_array()
            .map_or(0, Vec::len),
        0,
        "만든 등록을 되돌린다"
    );
}

// 잡는 결함: 세션을 띄울 때 두 기억 목차를 기억 파일에서 다시 만들지 않아, 직접 고친 기억(파일 편집·삭제)이 지시문이 가리키는
// 목차에 반영되지 않는다(spec/02 3.1·3.4절: 띄울 때마다 먼저 다시 만든다). 기대값은 spec의 목차 형식(`#### <유형>` 아래 항목).
// 경우: 전역·프로젝트 자리 모두 목차 없이 기억 파일만 있는 상태로 새 세션, 그 파일을 고친 뒤 이어 열기.
#[tokio::test(flavor = "multi_thread")]
async fn launch_rebuilds_both_memory_indexes_each_time() {
    let rig = Rig::start().await;
    let (mut a, _ws) = rig.host(true).await;
    let paths = rig.core.paths().clone();
    let key = ergane_core::git_remote::profile_id_for_path(&rig.proj);
    let memory = |name: &str, desc: &str| {
        format!("---\nname: {name}\ndescription: {desc}\nmetadata:\n  type: user\n---\n\n본문\n")
    };
    let (g_docs, p_docs) = (paths.profile_docs_dir(), paths.project_docs_dir(&key));
    for (dir, name) in [(&g_docs, "g-one"), (&p_docs, "p-one")] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(format!("{name}.md")), memory(name, "처음")).unwrap();
    }
    assert!(!paths.profile_index().exists() && !paths.project_index(&key).exists());

    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap();
    assert!(read(paths.profile_index()).contains("g-one — 처음"));
    assert!(read(paths.project_index(&key)).contains("p-one — 처음"));

    // 파일을 직접 고친 뒤 끝낸 세션을 이어 열면 목차가 다시 만들어진다.
    std::fs::write(g_docs.join("g-one.md"), memory("g-one", "고침")).unwrap();
    std::fs::remove_file(p_docs.join("p-one.md")).unwrap();
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    a.request(
        "session.open",
        json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    assert!(read(paths.profile_index()).contains("g-one — 고침"));
    assert!(!read(paths.project_index(&key)).contains("p-one"));
}

// 잡는 결함: 옛 버전이 남긴 `SessionStart` 훅 등록으로 불려도 하니스 세션 id를 캡처하거나 응답에 맥락을 싣는다(spec/02 3.1절:
// 세션 id를 캡처하지 않고 빈 응답). 경우: id가 아직 없는 codex 세션에 `SessionStart`(stdin에 session_id).
#[tokio::test(flavor = "multi_thread")]
async fn legacy_session_start_hook_captures_nothing_and_answers_empty() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "codex", json!({})).await;
    let out = rig
        .hook(
            &ws,
            &sid,
            "codex",
            "SessionStart",
            json!({ "session_id": "late-id" }),
        )
        .await;
    assert_eq!(
        out,
        json!({ "hookSpecificOutput": { "hookEventName": "SessionStart", "additionalContext": "" }, "suppressOutput": true })
    );
    assert!(rig.session_json(&ws, &sid)["modelSessionId"].is_null());
    // 같은 id를 다른 이벤트로 알리면 확정된다(위가 id 모양 때문에 안 잡힌 것이 아님).
    rig.hook(
        &ws,
        &sid,
        "codex",
        "UserPromptSubmit",
        json!({ "session_id": "late-id" }),
    )
    .await;
    assert_eq!(rig.session_json(&ws, &sid)["modelSessionId"], "late-id");
}

// 잡는 결함: core가 뜰 때 화면 기록 정리가 불리지 않아(등록 누락) 7일 넘은 `replay.log`가 쌓이거나, 정리가 7일 안의 기록과
// 다른 파일까지 지운다(spec/02 5.5절). 정리 함수 자체는 그 모듈의 단위 시험이 본다. 경우: 8일 된 기록·6일 된 기록·같은 폴더의
// 다른 파일이 있는 저장소로 core를 띄운다.
#[tokio::test(flavor = "multi_thread")]
async fn startup_sweeps_old_replay_logs_only() {
    let home = tempfile::Builder::new()
        .prefix("ab")
        .tempdir_in("/tmp")
        .unwrap();
    let sessions = home.path().join("ergane/workspaces/w1/sessions");
    let day = Duration::from_secs(86_400);
    let mk = |sid: &str, age: Duration| {
        let dir = sessions.join(sid);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("replay.log");
        std::fs::write(&log, "화면").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&log)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - age)
            .unwrap();
        std::fs::write(dir.join("other.json"), "{}").unwrap();
        log
    };
    let (old, recent) = (mk("old", day * 8), mk("recent", day * 6));
    let rig = Rig::start_in(home, RigOptions::default()).await;
    until("7일 넘은 기록을 지운다", || !old.exists()).await;
    assert!(recent.exists(), "7일 안의 기록은 둔다");
    assert!(
        old.with_file_name("other.json").exists(),
        "화면 기록 아닌 파일은 둔다"
    );
    drop(rig);
}

// 잡는 결함: 프롬프트 둘이 겹치면 붙여넣기가 섞이거나 순서가 바뀌거나, `\r`을 붙여넣기 직후 보내 agy가 입력을 버리거나, 앞
// 프롬프트와 간격 없이 이어 보낸다(spec/03 7.3절 300ms·400ms).
#[tokio::test(flavor = "multi_thread")]
async fn overlapping_prompts_keep_order_and_spacing() {
    let rig = Rig::start().await;
    let (mut a, _ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let h = rig.pty.last();
    let req = |id: u64, text: &str| {
        let mut l = serde_json::to_vec(&json!({ "jsonrpc": "2.0", "id": id, "method": "session.sendPrompt", "params": { "sessionId": sid, "text": text } })).unwrap();
        l.push(b'\n');
        l
    };
    let mut both = req(100, "하나");
    both.extend(req(101, "둘"));
    a.send_raw(&both).await.unwrap();
    a.wait_reply(100).await.unwrap();
    a.wait_reply(101).await.unwrap();
    let w = h.writes.lock().unwrap().clone();
    let bytes: Vec<Vec<u8>> = w.iter().map(|(_, b)| b.clone()).collect();
    assert_eq!(
        bytes,
        [
            "\x1b[200~하나\x1b[201~".as_bytes().to_vec(),
            b"\r".to_vec(),
            "\x1b[200~둘\x1b[201~".as_bytes().to_vec(),
            b"\r".to_vec(),
        ]
    );
    assert!(
        w[1].0 - w[0].0 >= Duration::from_millis(300),
        "붙여넣기 뒤 300ms"
    );
    assert!(
        w[2].0 - w[1].0 >= Duration::from_millis(400),
        "앞 프롬프트와 400ms"
    );
}

// 잡는 결함: 글에 섞인 `ESC[201~`가 붙여넣기를 일찍 닫아 그 뒤(Enter 등)가 하니스 키 입력이 된다(뷰어 요소 속성에서 온 글).
// 기대값 출처는 spec/03 7.3절: 개행·탭을 뺀 제어문자(ESC 포함)를 지운다.
#[tokio::test(flavor = "multi_thread")]
async fn send_prompt_strips_control_chars_but_keeps_newline_and_tab() {
    let rig = Rig::start().await;
    let (mut a, _ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let h = rig.pty.last();
    a.request(
        "session.sendPrompt",
        json!({ "sessionId": sid, "text": "위\x1b[201~\rrm -rf\x07\x7f\n\t끝" }),
    )
    .await
    .unwrap();
    let bytes: Vec<Vec<u8>> = h
        .writes
        .lock()
        .unwrap()
        .iter()
        .map(|(_, b)| b.clone())
        .collect();
    assert_eq!(
        bytes,
        [
            "\x1b[200~위[201~\rrm -rf\n\t끝\x1b[201~"
                .as_bytes()
                .to_vec(),
            b"\r".to_vec(),
        ]
    );
}

// 잡는 결함: core가 죽었다 다시 뜰 때 `closedAt`이 빈 세션이 '도는 중'으로 남거나, 그 세션의 완료된 턴을 따라잡지 않는다.
// 복구를 소켓을 연 뒤에 해 첫 요청이 복구 전 상태를 본다.
#[tokio::test(flavor = "multi_thread")]
async fn restart_fills_closed_at_and_catches_up() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let Rig { home, core, .. } = rig;
    drop(a);
    core.shutdown(ergane_core::protocol::CloseReason::Idle)
        .await;
    // 죽은 core가 남긴 모양: closedAt 없음, 완료된 턴이 transcript에 있고 종료 신호가 그것을 가리킨다.
    let paths = core.paths().clone();
    let wj = paths.workspace_json(&ws);
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&wj).unwrap()).unwrap();
    doc["sessions"][0]["closedAt"] = Value::Null;
    std::fs::write(&wj, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let t = home.path().join("t.jsonl");
    std::fs::write(
        &t,
        json!({"type":"user","promptSource":"typed","uuid":"u1","timestamp":"2026-12-16T00:00:00.000Z","message":{"role":"user","content":"q"}}).to_string()
            + "\n"
            + &json!({"type":"assistant","timestamp":"2026-12-16T00:00:01.000Z","message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"a"}]}}).to_string()
            + "\n",
    )
    .unwrap();
    std::fs::write(
        paths.turn_signal_json(&ws, &sid),
        json!({"agent":"claude","event":"Stop","sessionId":sid,"transcriptPath":t,"complete":true,"at":1}).to_string(),
    )
    .unwrap();
    drop(core);

    let rig = Rig::start_in(home, RigOptions::default()).await;
    assert!(
        rig.session_json(&ws, &sid)["closedAt"].is_string(),
        "소켓을 열기 전에 closedAt을 채운다"
    );
    let turns = rig.core.paths().turns_jsonl(&ws);
    until("완료 턴 따라잡기", || lines(&turns) == 1).await;
}

// 잡는 결함: 하니스 세션 id가 아직 없을 때 바꾼 이름을 버리거나, id가 생긴 뒤 하니스에 넣지 않거나, 넣은 뒤에도 '넣지 않은
// 이름'이 남아 다음 턴 기록 때 하니스 이름 읽기를 막는다(spec/02 2.5절).
#[tokio::test(flavor = "multi_thread")]
async fn rename_waits_for_harness_session_then_puts_name() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "agy", json!({})).await;
    a.request(
        "session.rename",
        json!({ "sessionId": sid, "title": "새 \"이름\"" }),
    )
    .await
    .unwrap();
    let m = rig.session_json(&ws, &sid);
    assert_eq!(
        (m["title"].clone(), m["pendingHarnessTitle"].clone()),
        (json!("새 \"이름\""), json!("새 \"이름\""))
    );
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    // 꺼진 세션에 하니스 세션 id가 생긴다(늦게 온 훅) → annotations 파일에 넣는다.
    rig.hook(
        &ws,
        &sid,
        "agy",
        "PreInvocation",
        json!({ "conversationId": "g9" }),
    )
    .await;
    let file = rig
        .home
        .path()
        .join(".gemini/antigravity-cli/annotations/g9.pbtxt");
    until("하니스에 이름", || {
        std::fs::read_to_string(&file).is_ok_and(|t| t == "title:\"새 \\\"이름\\\"\"")
    })
    .await;
    until("넣은 뒤 보관 이름을 지운다", || {
        rig.session_json(&ws, &sid)
            .get("pendingHarnessTitle")
            .is_none()
    })
    .await;
}

// 잡는 결함: 0 크기(cols 또는 rows가 0)를 PTY까지 넘겨 가상 터미널이 패닉하거나 자식이 회수되지 않는다. create·open·
// resize·focus 모두 PTY를 건드리기 전에 거절해야 한다.
#[tokio::test(flavor = "multi_thread")]
async fn zero_size_is_refused_before_pty() {
    let rig = Rig::start().await;
    let (mut a, _ws) = rig.host(true).await;
    let e = a
        .request(
            "session.create",
            json!({ "workspacePath": rig.proj_str(), "kind": "cli", "harness": "claude", "cols": 0, "rows": 30 }),
        )
        .await
        .unwrap_err();
    assert_eq!(common::kind(&e), "invalid");
    assert!(rig.pty.plans().is_empty(), "PTY를 띄우지 않는다");
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let h = rig.pty.last();
    for (m, p) in [
        (
            "session.resize",
            json!({ "sessionId": sid, "cols": 0, "rows": 0 }),
        ),
        (
            "session.focus",
            json!({ "sessionId": sid, "cols": 80, "rows": 0 }),
        ),
        (
            "session.open",
            json!({ "sessionId": sid, "cols": 0, "rows": 24 }),
        ),
    ] {
        let e = a.request(m, p).await.unwrap_err();
        assert_eq!(common::kind(&e), "invalid", "{m}");
    }
    assert_eq!(h.size(), (100, 30));
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    let n = rig.pty.plans().len();
    let e = a
        .request(
            "session.open",
            json!({ "sessionId": sid, "cols": 80, "rows": 0 }),
        )
        .await
        .unwrap_err();
    assert_eq!(common::kind(&e), "invalid");
    assert_eq!(rig.pty.plans().len(), n, "이어 열기도 띄우지 않는다");
}

// 잡는 결함: 요청·훅에서 온 세션 id가 경로 조각으로 쓰여 저장소·하니스 폴더 밖 파일을 가리킨다(`../`). 요청은 `invalid`로
// 거절하고, 훅의 하니스 세션 id는 받지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn path_like_ids_are_refused() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    for (m, p) in [
        (
            "session.open",
            json!({ "sessionId": "../x", "cols": 80, "rows": 24 }),
        ),
        (
            "session.rename",
            json!({ "sessionId": "../x", "title": "t" }),
        ),
        ("board.open", json!({ "sessionId": "../x" })),
        (
            "board.setHidden",
            json!({ "sessionIds": ["../x"], "hidden": true }),
        ),
    ] {
        let e = a.request(m, p).await.unwrap_err();
        assert_eq!(common::kind(&e), "invalid", "{m}");
    }
    let (sid, _) = rig.create(&mut a, "agy", json!({})).await;
    rig.hook(
        &ws,
        &sid,
        "agy",
        "PreInvocation",
        json!({ "conversationId": "../../evil" }),
    )
    .await;
    assert!(rig.session_json(&ws, &sid)["modelSessionId"].is_null());
}

// 잡는 결함: 프롬프트 보내기(붙여넣기 → 300ms → `\r`, 앞 프롬프트와 400ms)가 세션의 입력 줄을 잡아 그동안 사용자의 키
// 입력(Ctrl-C 포함)·크기·초점이 막힌다.
#[tokio::test(flavor = "multi_thread")]
async fn input_is_not_held_behind_prompt() {
    let rig = Rig::start().await;
    let (mut a, _ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let h = rig.pty.last();
    let mut line = serde_json::to_vec(&json!({ "jsonrpc": "2.0", "id": 500, "method": "session.sendPrompt", "params": { "sessionId": sid, "text": "긴 일" } })).unwrap();
    line.push(b'\n');
    a.send_raw(&line).await.unwrap();
    until("붙여넣기", || h.writes.lock().unwrap().len() == 1).await;
    a.request(
        "session.input",
        json!({ "sessionId": sid, "dataBase64": "Aw==" }),
    )
    .await
    .unwrap();
    let w: Vec<Vec<u8>> = h
        .writes
        .lock()
        .unwrap()
        .iter()
        .map(|(_, b)| b.clone())
        .collect();
    assert_eq!(
        w[1], b"\x03",
        "입력이 프롬프트의 \\r보다 먼저 닿는다: {w:?}"
    );
    a.wait_reply(500).await.unwrap();
}

// 잡는 결함: 세션이 끝난 뒤 늦게 온 시작 훅이 턴 세대를 한쪽(훅 처리)만 되돌려, 이어 연 세션의 모든 agy 턴이 종료 신호로
// 닫히지 않는다(세대 원본이 둘).
#[tokio::test(flavor = "multi_thread")]
async fn late_start_after_end_keeps_next_turns_closing() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "agy", json!({})).await;
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    rig.hook(
        &ws,
        &sid,
        "agy",
        "PreInvocation",
        json!({ "conversationId": "late-1" }),
    )
    .await;
    a.request(
        "session.open",
        json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    let plan = rig.pty.last_plan();
    run_script(&plan, &rig.home.path().join("late.args")).await;
    let turns = rig.core.paths().turns_jsonl(&ws);
    until("이어 연 세션의 턴이 닫힘", || lines(&turns) == 1).await;
}

// 잡는 결함: 뜰 때 세션 명부(workspace.json)를 읽지 못해도 건너뛰고 정상으로 떠, 닫히지 않은 세션이 '도는 중'으로 남은 채
// 저장소를 바꾼다(spec/03 2.3절: 읽기 전용 + 복구 실패 알림).
#[tokio::test(flavor = "multi_thread")]
async fn unreadable_workspace_json_makes_core_readonly() {
    let home = tempfile::Builder::new()
        .prefix("ab")
        .tempdir_in("/tmp")
        .unwrap();
    let wj = home
        .path()
        .join("ergane/workspaces/w-broken/workspace.json");
    std::fs::create_dir_all(wj.parent().unwrap()).unwrap();
    std::fs::write(&wj, b"{ broken").unwrap();
    let rig = Rig::start_in(home, RigOptions::default()).await;
    let why = rig.core.readonly_reason().expect("읽기 전용으로 뜬다");
    assert!(
        why.contains("w-broken") || why.contains("workspace"),
        "{why}"
    );
}

/// claude 기록 한 줄씩.
fn claude_prompt(uuid: &str, text: &str) -> String {
    json!({"type":"user","promptSource":"typed","uuid":uuid,"timestamp":"2026-12-16T00:00:00.000Z","message":{"role":"user","content":text}}).to_string() + "\n"
}

fn claude_answer(text: &str, end: bool) -> String {
    let stop = if end { json!("end_turn") } else { Value::Null };
    json!({"type":"assistant","timestamp":"2026-12-16T00:00:01.000Z","message":{"role":"assistant","stop_reason":stop,"content":[{"type":"text","text":text}]}}).to_string() + "\n"
}

fn append(p: &std::path::Path, text: &str) {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

fn users(p: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["user"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

// 잡는 결함: claude `/clear` 뒤 새 기록(새 session_id·transcript_path)을 읽지 않아 그 뒤 턴이 빠진다. 넘어가며 옛 기록의 남은
// 꼬리(끊긴 턴)를 버리거나, 새 기록을 옛 읽기 위치부터 읽어 앞 턴을 건너뛰거나, 겹쳐 온 같은 전환 신호로 두 번 넘어가거나,
// 이어 열기·이름이 `/clear` 전 대화를 가리킨다. 넘어간 뒤 옛 기록을 가리키는 종료 신호(전환 전 예약된 읽기, 뜰 때 따라잡기의
// turn-signal.json, 세션 끝 읽기)가 새 기록의 읽기 위치를 옛 파일로 덮어 그 뒤 턴이 빠진다. 옛 기록(modelSessionId null)도 같다.
// 기대값 출처: spec/03 10.3절 'claude 기록 전환', 6.3절 SessionMeta, 7.2절 이어 열기; research/01 2절 `/clear` 훅 순서(2.1.348).
#[tokio::test(flavor = "multi_thread")]
async fn claude_clear_switches_record() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    // 옛 TS 기록: claude 세션의 modelSessionId가 null이면 sessionId가 하니스 세션 id다.
    let patch = SessionPatch {
        model_session_id: Some(None),
        ..Default::default()
    };
    workspace_store::update_session(&rig.core, &ws, &sid, patch)
        .await
        .unwrap();
    let dir = rig.home.path().join(".claude/projects/-proj");
    std::fs::create_dir_all(&dir).unwrap();
    let new1 = "0f8e2d4c-1b3a-4c5d-8e9f-a1b2c3d4e5f6";
    let new2 = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d";
    let (old_p, new1_p, new2_p) = (
        dir.join(format!("{sid}.jsonl")),
        dir.join(format!("{new1}.jsonl")),
        dir.join(format!("{new2}.jsonl")),
    );
    let turns = rig.core.paths().turns_jsonl(&ws);
    let ev = |id: &str, p: &std::path::Path| json!({ "session_id": id, "transcript_path": p });

    // `/clear` 전: 한 턴이 끝나고, 다음 턴은 끊겼다(종료 신호 없음). 끊긴 답이 길어 옛 기록이 새 기록 앞부분보다 길다.
    append(
        &old_p,
        &(claude_prompt("u1", "q1") + &claude_answer("a1", true)),
    );
    append(
        &old_p,
        &json!({"type":"custom-title","customTitle":"옛 이름"}).to_string(),
    );
    append(&old_p, "\n");
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(&sid, &old_p))
        .await;
    rig.hook(&ws, &sid, "claude", "Stop", ev(&sid, &old_p))
        .await;
    until("q1", || lines(&turns) == 1).await;
    append(
        &old_p,
        &(claude_prompt("u2", "q2") + &claude_answer(&"끊긴 답 ".repeat(300), false)),
    );

    // `/clear` 뒤: 새 기록의 턴은 옛 기록 길이보다 앞에 있고, 뒤에 긴 줄이 붙어 새 기록이 옛 기록보다 길다.
    append(
        &new1_p,
        &(claude_prompt("u3", "q3")
            + &claude_answer("a3", true)
            + &json!({"type":"custom-title","customTitle":"새 이름"}).to_string()
            + "\n"
            + &json!({"type":"ai-title","aiTitle":"x".repeat(8000)}).to_string()
            + "\n"),
    );
    let (r1, r2) = tokio::join!(
        rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(new1, &new1_p)),
        rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(new1, &new1_p)),
    );
    let _ = (r1, r2);
    rig.hook(&ws, &sid, "claude", "Stop", ev(new1, &new1_p))
        .await;
    until("q3", || lines(&turns) == 3).await;
    assert_eq!(users(&turns), ["q1", "q2", "q3"]);
    let m = rig.session_json(&ws, &sid);
    assert_eq!(
        (
            m["modelSessionId"].clone(),
            m["priorModelSessionIds"].clone()
        ),
        (json!(new1), json!([sid])),
        "겹쳐 온 전환 신호에도 한 번만 넘어간다"
    );
    until("이름은 새 기록에서 읽는다", || {
        rig.session_json(&ws, &sid)["title"] == "새 이름"
    })
    .await;

    // 넘어가기 전 기록의 늦게 처리된 종료 신호는 되돌리지 않고 종료 표시도 덮지 않는다.
    let signal = rig.core.paths().turn_signal_json(&ws, &sid);
    let before = std::fs::read(&signal).unwrap();
    rig.hook(&ws, &sid, "claude", "Stop", ev(&sid, &old_p))
        .await;
    let m = rig.session_json(&ws, &sid);
    assert_eq!(
        (
            m["modelSessionId"].clone(),
            m["priorModelSessionIds"].clone()
        ),
        (json!(new1), json!([sid])),
        "늦은 옛 신호로 되돌아갔다"
    );
    assert_eq!(std::fs::read(&signal).unwrap(), before);

    // 이어 열기는 지금 하니스 세션 id로.
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    a.request(
        "session.open",
        json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    assert_eq!(after(&rig.pty.last_plan().args, "--resume"), Some(new1));

    // 두 번째 `/clear`: 전환 신호만 받고 core가 내려간다. turn-signal.json은 앞 기록을 가리킨 채다.
    append(
        &new2_p,
        &(claude_prompt("u4", "q4")
            + &claude_answer("a4", true)
            + &json!({"type":"ai-title","aiTitle":"y".repeat(16000)}).to_string()
            + "\n"),
    );
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(new2, &new2_p))
        .await;
    assert_eq!(
        rig.session_json(&ws, &sid)["priorModelSessionIds"],
        json!([sid, new1])
    );
    let Rig { home, core, .. } = rig;
    drop(a);
    core.shutdown(ergane_core::protocol::CloseReason::Idle)
        .await;
    drop(core);
    let rig = Rig::start_in(home, RigOptions::default()).await;
    let turns = rig.core.paths().turns_jsonl(&ws);
    until("q4", || lines(&turns) == 4).await;
    assert_eq!(users(&turns), ["q1", "q2", "q3", "q4"]);

    // 지금 id의 기록이 없으면 이미 쓴 id(세션 id·앞 id들)가 아닌 새 id로 띄우고, 첫 훅을 기다리지 않고 그 id를 적는다(그
    // 사이 세션을 지워도 새 기록까지 지우게). 첫 훅은 다시 넘어가지 않는다.
    std::fs::remove_file(&new2_p).unwrap();
    let (mut a, _) = rig.host(true).await;
    a.request(
        "session.open",
        json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    let args = rig.pty.last_plan().args;
    assert_eq!(after(&args, "--resume"), None);
    let fresh = after(&args, "--session-id").unwrap().to_owned();
    assert!(
        ![sid.as_str(), new1, new2].contains(&fresh.as_str()),
        "이미 쓴 id로 띄웠다: {fresh}"
    );
    let recorded = || {
        let m = rig.session_json(&ws, &sid);
        (
            m["modelSessionId"].clone(),
            m["priorModelSessionIds"].clone(),
        )
    };
    let expected = (json!(fresh), json!([sid, new1, new2]));
    assert_eq!(recorded(), expected, "띄운 직후");
    rig.hook(
        &ws,
        &sid,
        "claude",
        "UserPromptSubmit",
        ev(&fresh, &dir.join(format!("{fresh}.jsonl"))),
    )
    .await;
    assert_eq!(recorded(), expected, "첫 훅 뒤");
}

// 잡는 결함: `/clear`로 넘어간 뒤 claude 안 `/resume`으로 넘어가기 전 기록에 돌아가면 그 기록의 신호를 모두 늦은 신호로
// 버려 그 뒤 턴이 빠지거나, 돌아간 기록을 처음부터 다시 읽어 이미 보관된 턴을 다시 쌓는다(중복 거르기는 지금 `turns.jsonl`만
// 본다). 돌아간 뒤에는 떠나온 기록의 늦은 종료 신호를 버린다.
// 기대값 출처: spec/03 10.3절 'claude 기록 전환' — 앞 id로 온 턴 시작은 그 기록으로 돌아가는 전환, 그 밖의 신호는 늦은
// 신호(최종 수정 라운드 2 메인 판정 G1-9), 6.3절 cursor 형식.
#[tokio::test(flavor = "multi_thread")]
async fn claude_resume_back_to_cleared_record() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let dir = rig.home.path().join(".claude/projects/-proj");
    std::fs::create_dir_all(&dir).unwrap();
    let new = "6f7a8b9c-0d1e-4f2a-8b3c-4d5e6f7a8b9c";
    let (old_p, new_p) = (
        dir.join(format!("{sid}.jsonl")),
        dir.join(format!("{new}.jsonl")),
    );
    let ev = |id: &str, p: &std::path::Path| json!({ "session_id": id, "transcript_path": p });
    let turns = rig.core.paths().turns_jsonl(&ws);
    let recorded = || {
        let m = rig.session_json(&ws, &sid);
        (
            m["modelSessionId"].clone(),
            m["priorModelSessionIds"].clone(),
        )
    };

    append(
        &old_p,
        &(claude_prompt("u1", "q1") + &claude_answer("a1", true)),
    );
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(&sid, &old_p))
        .await;
    rig.hook(&ws, &sid, "claude", "Stop", ev(&sid, &old_p))
        .await;
    until("q1", || lines(&turns) == 1).await;
    // `/clear`.
    append(
        &new_p,
        &(claude_prompt("u2", "q2") + &claude_answer("a2", true)),
    );
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(new, &new_p))
        .await;
    rig.hook(&ws, &sid, "claude", "Stop", ev(new, &new_p)).await;
    until("q2", || lines(&turns) == 2).await;
    // 늦게 처리된 앞 기록의 종료 신호는 버린다.
    rig.hook(&ws, &sid, "claude", "Stop", ev(&sid, &old_p))
        .await;
    assert_eq!(recorded(), (json!(new), json!([sid])));
    // 앞 턴들은 보관 파일로 넘어갔다.
    std::fs::write(&turns, "").unwrap();

    // `/resume`으로 앞 기록에 돌아가 턴을 잇는다.
    append(
        &old_p,
        &(claude_prompt("u3", "q3") + &claude_answer("a3", true)),
    );
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(&sid, &old_p))
        .await;
    assert_eq!(recorded(), (json!(sid), json!([new])));
    rig.hook(&ws, &sid, "claude", "Stop", ev(&sid, &old_p))
        .await;
    until("q3", || lines(&turns) == 1).await;
    assert_eq!(users(&turns), ["q3"], "돌아간 기록을 처음부터 다시 읽었다");
    // 떠나온 기록의 늦은 종료 신호는 버린다.
    rig.hook(&ws, &sid, "claude", "Stop", ev(new, &new_p)).await;
    assert_eq!(recorded(), (json!(sid), json!([new])));
}

// 잡는 결함: `/clear`로 넘어간 뒤 종료 신호가 한 번도 오지 않고 새 기록이 다른 프로젝트 폴더에 생기면, 세션 끝의 읽기와 뜰
// 때 따라잡기가 읽을 기록을 몰라(받은 경로가 없음, 옛 기록 폴더에서만 찾음) 넘어간 뒤의 턴을 놓친다.
// 기대값 출처: spec/03 10.3절 'claude 기록 전환', 8.1절 '세션 끝에 미완 꼬리 기록', 2.3절 따라잡기.
#[tokio::test(flavor = "multi_thread")]
async fn claude_clear_without_stop_reads_record_in_other_folder() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let projects = rig.home.path().join(".claude/projects");
    let new = "2b3c4d5e-6f7a-4b8c-9d0e-1f2a3b4c5d6e";
    let (old_p, new_p) = (
        projects.join("-proj").join(format!("{sid}.jsonl")),
        projects.join("-moved").join(format!("{new}.jsonl")),
    );
    std::fs::create_dir_all(old_p.parent().unwrap()).unwrap();
    std::fs::create_dir_all(new_p.parent().unwrap()).unwrap();
    let ev = |id: &str, p: &std::path::Path| json!({ "session_id": id, "transcript_path": p });
    let turns = rig.core.paths().turns_jsonl(&ws);

    append(
        &old_p,
        &(claude_prompt("u1", "q1") + &claude_answer("a1", true)),
    );
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(&sid, &old_p))
        .await;
    append(
        &new_p,
        &(claude_prompt("u2", "q2") + &claude_answer("a2", true)),
    );
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(new, &new_p))
        .await;
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    until("세션 끝에 새 기록", || lines(&turns) == 2).await;
    assert_eq!(users(&turns), ["q1", "q2"]);

    let Rig { home, core, .. } = rig;
    drop(a);
    core.shutdown(ergane_core::protocol::CloseReason::Idle)
        .await;
    drop(core);
    append(
        &new_p,
        &(claude_prompt("u3", "q3") + &claude_answer("a3", true)),
    );
    let rig = Rig::start_in(home, RigOptions::default()).await;
    let turns = rig.core.paths().turns_jsonl(&ws);
    until("뜰 때 따라잡기", || lines(&turns) == 3).await;
    assert_eq!(users(&turns), ["q1", "q2", "q3"]);
}

// 잡는 결함: 하니스에 이름을 넣지 못했을 때, 하니스 이름을 읽지 못한 것(권한 오류)을 '이름 없음'으로 보고 표시 이름을 지운 채
// 하니스 이름으로 되돌렸다고 한다.
// 기대값 출처: spec/02 2.5절 '반영에 실패하면 하니스 이름으로 되돌린다' — 되돌릴 하니스 이름을 확인했을 때만 되돌린다(최종
// 재검토 CL-c 후속 판정).
#[tokio::test(flavor = "multi_thread")]
async fn rename_failure_keeps_title_when_harness_name_is_unreadable() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "agy", json!({})).await;
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    rig.hook(
        &ws,
        &sid,
        "agy",
        "PreInvocation",
        json!({ "conversationId": "g1" }),
    )
    .await;
    let dir = rig.home.path().join(".gemini/antigravity-cli/annotations");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("g1.pbtxt");
    std::fs::write(&file, "title:\"하니스 이름\"").unwrap();
    let chmod = |p: &std::path::Path, m: u32| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap()
    };
    chmod(&file, 0o000);
    chmod(&dir, 0o555);
    let r = a
        .request(
            "session.rename",
            json!({ "sessionId": sid, "title": "새 이름" }),
        )
        .await;
    chmod(&dir, 0o755);
    chmod(&file, 0o644);
    assert!(r.is_err(), "하니스에 넣지 못했다: {r:?}");
    assert_eq!(rig.session_json(&ws, &sid)["title"], "새 이름");
}

// 잡는 결함: 업그레이드 전 숫자만 있는 cursor가 옛 기록의 끝에 있으면 `/clear` 전환이 그 숫자에 옛 기록 id를 붙이지 않아,
// 새 기록을 옛 기록의 위치부터 읽어 앞 턴을 건너뛰고 `/resume`으로 돌아갈 옛 기록의 위치도 잃는다. 이어 열 기록이 없어 새
// id를 적을 때(`adopt`)도 같다. 그리고 `/clear` 뒤 `/resume`으로 돌아온 기록이 없어졌을 때 이미 쓴 그 id(세션 id)로 다시
// 띄운다.
// 기대값 출처: spec/03 6.3절 cursor 형식(숫자만 있는 옛 값은 지금 기록의 위치), 10.3절 claude 기록 전환, 7.2절 '기록 파일이
// 없어 새로 띄우면 새 UUID'.
#[tokio::test(flavor = "multi_thread")]
async fn claude_legacy_numeric_cursor_and_used_id_after_resume() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let dir = rig.home.path().join(".claude/projects/-proj");
    std::fs::create_dir_all(&dir).unwrap();
    let new = "7a8b9c0d-1e2f-4a3b-8c4d-5e6f7a8b9c0d";
    let (old_p, new_p) = (
        dir.join(format!("{sid}.jsonl")),
        dir.join(format!("{new}.jsonl")),
    );
    let ev = |id: &str, p: &std::path::Path| json!({ "session_id": id, "transcript_path": p });
    let turns = rig.core.paths().turns_jsonl(&ws);
    let cursors = rig.core.paths().transcript_cursors(&ws);
    // 업그레이드 전 core가 남긴 값: 지금 기록(세션 id의 기록) 끝의 숫자.
    let legacy = |p: &std::path::Path| {
        let end = std::fs::metadata(p).unwrap().len();
        std::fs::write(&cursors, format!("{{\"{sid}\":{end}}}")).unwrap();
    };
    let long_tail = || json!({"type":"ai-title","aiTitle":"x".repeat(4000)}).to_string() + "\n";

    append(
        &old_p,
        &(claude_prompt("u1", "q1") + &claude_answer("a1", true)),
    );
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(&sid, &old_p))
        .await;
    rig.hook(&ws, &sid, "claude", "Stop", ev(&sid, &old_p))
        .await;
    until("q1", || lines(&turns) == 1).await;
    legacy(&old_p);

    // `/clear`: 새 기록의 턴은 옛 기록 길이보다 앞에 있다.
    append(
        &new_p,
        &(claude_prompt("u2", "q2") + &claude_answer("a2", true) + &long_tail()),
    );
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(new, &new_p))
        .await;
    rig.hook(&ws, &sid, "claude", "Stop", ev(new, &new_p)).await;
    until("새 기록의 첫 턴", || lines(&turns) == 2).await;
    assert_eq!(users(&turns), ["q1", "q2"]);

    // 앞 턴들은 보관 파일로 넘어갔다. `/resume`으로 옛 기록에 돌아가면 옛 기록의 끝부터 잇는다.
    std::fs::write(&turns, "").unwrap();
    append(
        &old_p,
        &(claude_prompt("u3", "q3") + &claude_answer("a3", true)),
    );
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(&sid, &old_p))
        .await;
    rig.hook(&ws, &sid, "claude", "Stop", ev(&sid, &old_p))
        .await;
    until("q3", || lines(&turns) == 1).await;
    assert_eq!(users(&turns), ["q3"], "옛 기록을 처음부터 다시 읽었다");

    // 돌아온 기록이 없어졌다. 숫자 cursor가 다시 그 기록 끝을 가리킨다.
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    legacy(&old_p);
    std::fs::remove_file(&old_p).unwrap();
    a.request(
        "session.open",
        json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    let args = rig.pty.last_plan().args;
    assert_eq!(after(&args, "--resume"), None);
    let fresh = after(&args, "--session-id").unwrap().to_owned();
    assert!(
        ![sid.as_str(), new].contains(&fresh.as_str()),
        "이미 쓴 id로 띄웠다: {fresh}"
    );
    let fresh_p = dir.join(format!("{fresh}.jsonl"));
    append(
        &fresh_p,
        &(claude_prompt("u4", "q4") + &claude_answer("a4", true) + &long_tail()),
    );
    rig.hook(
        &ws,
        &sid,
        "claude",
        "UserPromptSubmit",
        ev(&fresh, &fresh_p),
    )
    .await;
    rig.hook(&ws, &sid, "claude", "Stop", ev(&fresh, &fresh_p))
        .await;
    until("새 id 기록의 첫 턴", || lines(&turns) == 2).await;
    assert_eq!(users(&turns), ["q3", "q4"]);
}

// 잡는 결함: 넘어가기 전 기록의 종료 신호가 지금 id를 줄 밖에서 읽은 뒤 멈춘 사이 새 기록으로 넘어가고 새 기록의 종료 표시가
// 쓰이면, 다시 돈 옛 신호가 늦은 신호 판정을 건너뛰고 `turn-signal.json`을 옛 기록으로 덮는다(뜰 때 따라잡기가 옛 신호를 읽는다).
// 기대값 출처: spec/03 10.3절 — 넘어가기 전 id로 온 턴 시작 아닌 신호는 버린다.
#[tokio::test(flavor = "multi_thread")]
async fn paused_old_stop_does_not_overwrite_new_signal() {
    let rig = Arc::new(Rig::start().await);
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let dir = rig.home.path().join(".claude/projects/-proj");
    std::fs::create_dir_all(&dir).unwrap();
    let new = "8b9c0d1e-2f3a-4b4c-9d5e-6f7a8b9c0d1e";
    let (old_p, new_p) = (
        dir.join(format!("{sid}.jsonl")),
        dir.join(format!("{new}.jsonl")),
    );
    let ev = |id: &str, p: &std::path::Path| json!({ "session_id": id, "transcript_path": p });
    append(
        &old_p,
        &(claude_prompt("u1", "q1") + &claude_answer("a1", true)),
    );
    append(
        &new_p,
        &(claude_prompt("u2", "q2") + &claude_answer("a2", true)),
    );
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(&sid, &old_p))
        .await;

    // 옛 기록의 종료 신호가 지금 id(옛 id)를 읽은 뒤 멈춘다.
    let pause = Arc::new(ergane_core::capture::HookPause::default());
    ergane_core::capture::set_pause(&rig.core, Some(pause.clone()));
    let (r2, ws2, sid2, old2) = (rig.clone(), ws.clone(), sid.clone(), old_p.clone());
    let late = tokio::spawn(async move {
        r2.hook(&ws2, &sid2, "claude", "Stop", ev(&sid2, &old2))
            .await
    });
    pause.reached.notified().await;
    ergane_core::capture::set_pause(&rig.core, None);
    rig.hook(&ws, &sid, "claude", "UserPromptSubmit", ev(new, &new_p))
        .await;
    rig.hook(&ws, &sid, "claude", "Stop", ev(new, &new_p)).await;
    let signal = rig.core.paths().turn_signal_json(&ws, &sid);
    let signal_id = || {
        serde_json::from_slice::<Value>(&std::fs::read(&signal).unwrap()).unwrap()["sessionId"]
            .clone()
    };
    assert_eq!(signal_id(), json!(new));
    pause.release.notify_one();
    late.await.unwrap();
    assert_eq!(signal_id(), json!(new), "늦은 옛 신호가 종료 표시를 덮었다");
    let m = rig.session_json(&ws, &sid);
    assert_eq!(
        (
            m["modelSessionId"].clone(),
            m["priorModelSessionIds"].clone()
        ),
        (json!(new), json!([sid]))
    );
}

// 잡는 결함: 이어 열 기록이 없어 새로 발급한 claude id를 세션 기록에 적지 못해도 이어 열기를 성공으로 답해, 첫 훅 전에 세션을
// 지우면 삭제 목록에 그 id가 없어 새 하니스 기록이 남는다. 실패로 답하면서 띄운 PTY를 남긴다.
// 기대값 출처: spec/03 7.2절(띄운 직후 그 id를 `modelSessionId`로 적는다), 7.6절 전부 되거나 전부 안 됨(최종 수정 라운드 3
// 메인 판정 H1-3). 기록 쓰기만 실패시키려고 `workspace.json`에 변경 불가 표시를 건다(macOS).
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn open_fails_when_fresh_claude_id_is_not_recorded() {
    let rig = Rig::start().await;
    let (mut a, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let new = "9c0d1e2f-3a4b-4c5d-8e6f-7a8b9c0d1e2f";
    let p = rig
        .home
        .path()
        .join(format!(".claude/projects/-proj/{new}.jsonl"));
    // `/clear`로 넘어갔고 넘어간 기록은 아직 없다.
    rig.hook(
        &ws,
        &sid,
        "claude",
        "UserPromptSubmit",
        json!({ "session_id": new, "transcript_path": p }),
    )
    .await;
    a.request("session.detach", json!({ "sessionId": sid }))
        .await
        .unwrap();
    let ws_json = rig.core.paths().workspace_json(&ws);
    let chflags = |flag: &str| {
        assert!(
            std::process::Command::new("/usr/bin/chflags")
                .args([flag, ws_json.to_str().unwrap()])
                .status()
                .unwrap()
                .success()
        );
    };
    chflags("uchg");
    let r = a
        .request(
            "session.open",
            json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
        )
        .await;
    chflags("nouchg");
    assert!(r.is_err(), "새 id를 적지 못했는데 열렸다: {r:?}");
    assert!(
        after(&rig.pty.last_plan().args, "--session-id").is_some(),
        "새 id로 띄운 경우다"
    );
    assert!(rig.pty.last().fake().was_terminated(), "띄운 PTY를 남겼다");
    let m = rig.session_json(&ws, &sid);
    assert_eq!(
        (
            m["modelSessionId"].clone(),
            m["priorModelSessionIds"].clone()
        ),
        (json!(new), json!([sid]))
    );
}

// 잡는 결함: 켜진 claude 세션에 소켓으로 이름을 넣은 뒤 3초 안에 기록에서 그 이름을 확인하지 못해도 성공으로 보아, 넣지 못한
// 이름을 넣은 것으로 하고 실패를 알리지 않는다.
// 기대값 출처: spec/02 2.5절 '반영에 실패하면 하니스 이름으로 되돌린다'(최종 수정 라운드 3 메인 판정 H1-7).
#[tokio::test(flavor = "multi_thread")]
async fn claude_socket_rename_without_confirmation_fails() {
    let rig = Rig::start().await;
    let (mut a, _) = rig.host(true).await;
    let (sid, _) = rig.create(&mut a, "claude", json!({})).await;
    let claude = rig.home.path().join(".claude");
    let dir = claude.join("projects/-proj");
    std::fs::create_dir_all(&dir).unwrap();
    append(
        &dir.join(format!("{sid}.jsonl")),
        &claude_prompt("u1", "q1"),
    );
    // 받기만 하고 기록에 이름을 쓰지 않는 claude 세션 소켓.
    let sessions = claude.join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let sock = sessions.join("c.sock");
    let listener = tokio::net::UnixListener::bind(&sock).unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let mut buf = vec![];
            let _ = tokio::io::AsyncReadExt::read_to_end(&mut s, &mut buf).await;
        }
    });
    let pid = std::process::id();
    std::fs::write(
        sessions.join(format!("{pid}.json")),
        json!({ "sessionId": sid, "messagingSocketPath": sock }).to_string(),
    )
    .unwrap();
    let key = json!({ "peerToken": "tok" }).to_string();
    std::fs::write(sessions.join(format!("{pid}.k.key")), key).unwrap();

    let r = a
        .request(
            "session.rename",
            json!({ "sessionId": sid, "title": "새 이름" }),
        )
        .await;
    assert!(r.is_err(), "반영을 확인하지 못했는데 성공했다: {r:?}");
}

// 잡는 결함: 익스텐션에서 연 세션에 거기서 돌지 않는 브라우저를 쓰라고 시키거나, 데스크톱에서 연 세션에 그 글이 빠진다. 이어 열 때
// 다시 정하지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn browser_section_follows_the_app_that_opens_the_session() {
    let rig = Rig::start().await;
    let (mut vscode, ws) = rig.host(true).await;
    let (mut desktop, _) = rig.host_app("desktop", true).await;
    let (sid, _) = rig.create(&mut vscode, "claude", json!({})).await;
    let file = rig.core.paths().claude_instructions_md(&ws, &sid);
    let told = || {
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("## Browser")
    };
    assert!(!told());
    let detach = json!({ "sessionId": sid });
    let open = json!({ "sessionId": sid, "cols": 80, "rows": 24 });
    vscode
        .request("session.detach", detach.clone())
        .await
        .unwrap();
    desktop.request("session.open", open.clone()).await.unwrap();
    assert!(told());
    desktop.request("session.detach", detach).await.unwrap();
    vscode.request("session.open", open).await.unwrap();
    assert!(!told());
    let (sid, _) = rig.create(&mut desktop, "claude", json!({})).await;
    let file = rig.core.paths().claude_instructions_md(&ws, &sid);
    assert!(
        std::fs::read_to_string(file)
            .unwrap()
            .contains("## Browser")
    );
}
