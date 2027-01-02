//! 서브 명령(`agent …`·`session new`)과 git worktree·정리·고아 청소(spec/02 2.4·4.7~4.13절).
//!
//! PTY는 가짜(`fake_harness::Rig`)이고 git은 임시 저장소에서 실제로 돈다.

mod common;
mod fake_harness;

use std::path::Path;
use std::time::Duration;

use common::Client;
use ergane_platform::testing::{allow, deny_read, deny_write};
use fake_harness::{Rig, RigOptions, until};
use serde_json::{Value, json};

/// CLI 연결로 명령 하나. `(stdout, stderr, 종료 코드)`.
async fn cli(rig: &Rig, ws: &str, sid: &str, argv: &[&str]) -> (String, String, i64) {
    let mut c = Client::connect(&rig.sock()).await;
    c.hello_cli(&rig.core.paths().workspace_dir(ws), sid)
        .await
        .unwrap();
    let r = c.request("cli.run", json!({ "argv": argv })).await.unwrap();
    (
        r["stdout"].as_str().unwrap().to_owned(),
        r["stderr"].as_str().unwrap().to_owned(),
        r["exitCode"].as_i64().unwrap(),
    )
}

/// 성공한 명령의 표준 출력.
async fn ok(rig: &Rig, ws: &str, sid: &str, argv: &[&str]) -> String {
    let (out, err, code) = cli(rig, ws, sid, argv).await;
    assert_eq!(code, 0, "{argv:?} 실패: {err}");
    out
}

/// 거절된 명령의 표준 오류.
async fn refused(rig: &Rig, ws: &str, sid: &str, argv: &[&str]) -> String {
    let (out, err, code) = cli(rig, ws, sid, argv).await;
    assert_eq!(code, 2, "{argv:?}가 거절되지 않았다: {out}");
    err
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// 커밋 하나가 있는 저장소. 무시 대상 `ignored/`가 있다.
fn init_repo(dir: &Path) {
    git(dir, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "t"),
        ("user.email", "t@t"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(dir, &["config", k, v]);
    }
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    std::fs::write(dir.join(".gitignore"), "ignored/\n").unwrap();
    std::fs::create_dir_all(dir.join("ignored")).unwrap();
    std::fs::write(dir.join("ignored/x"), "x").unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "init"]);
}

fn subs(rig: &Rig, ws: &str) -> Vec<Value> {
    rig.workspace_json(ws)["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s.get("agentName").is_some())
        .cloned()
        .collect()
}

fn sub_id(rig: &Rig, ws: &str, name: &str) -> String {
    subs(rig, ws)
        .into_iter()
        .find(|s| s["agentName"] == name)
        .unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// 화면이 그 서브 탭을 연다(붙은 화면에만 `session.exit`이 간다).
async fn open(host: &mut Client, sid: &str) {
    host.request(
        "session.open",
        json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
}

/// 서브를 끝낼 때 탭을 닫으라는 알림이 PTY가 끝났다는 알림보다 먼저 온다(spec/03 7.4절).
async fn assert_tab_closed_first(host: &mut Client) {
    assert_eq!(
        host.first_of(
            &["session.closeTab", "session.exit"],
            Duration::from_secs(5)
        )
        .await
        .as_deref(),
        Some("session.closeTab"),
        "끝내기 전에 탭부터 닫게 한다"
    );
}

fn branches(repo: &Path) -> String {
    git(repo, &["branch", "--list", "ergane/*"])
}

// 잡는 결함: 격리 서브의 시작 → 변경 → diff → merge(깨끗함·충돌) → close → 라운드 정리 흐름에서 worktree·브랜치·기록·
// 출력이 spec과 어긋난다. 예: 서브 cwd가 worktree가 아님, 안내문이 빠짐, 충돌인데 원본을 반쯤 고침, 머지 표시를 안 남겨
// 라운드가 엉뚱한 것을 남김, 정리 뒤 폴더나 브랜치 한쪽만 남음, 마감 커밋 없이 지워 작업물을 잃음, 직전 라운드에서 남긴
// 서브를 또 남김. 정리가 PTY를 끝낸 뒤에야 탭을 닫게 해 정리하는 동안 끝난 화면이 남음.
// 기대값 출처: spec/02 4.9·4.12·4.13절 문구, spec/05 4절, spec/03 7.4절.
#[tokio::test(flavor = "multi_thread")]
async fn isolated_start_diff_merge_close_round() {
    let rig = Rig::start().await;
    init_repo(&rig.proj);
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    let p = rig.core.paths().clone();

    let out = ok(
        &rig,
        &ws,
        &main,
        &[
            "agent",
            "start",
            "--title",
            "일",
            "--prompt",
            "해라",
            "--isolate",
            "--harness",
            "claude,codex",
        ],
    )
    .await;
    assert_eq!(
        out,
        "서브 2개를 띄웠다 (각자 새 worktree에서 돈다).\n\n  golden-gate  (claude)\n  london-bridge  (codex)\n\n보고는 `agent check`로 확인하고 `agent read <이름>`으로 읽는다.\n끝나면 `agent close <이름>`으로 정리한다 — 폴더와 브랜치가 함께 사라진다.\n"
    );
    let gg = p.tree_dir(&ws, "golden-gate");
    let lb = p.tree_dir(&ws, "london-bridge");
    assert!(gg.join("a.txt").is_file() && lb.join("a.txt").is_file());
    assert!(branches(&rig.proj).contains("ergane/golden-gate"));
    let rec = subs(&rig, &ws);
    assert_eq!(rec.len(), 2);
    assert!(
        rec.iter()
            .all(|s| s["parentSessionId"] == main.as_str() && s["title"] == "일")
    );
    // 서브는 worktree에서 돌고, 첫 프롬프트는 안내문 + 빈 줄 + 메인의 프롬프트다(누락 경로 ignored/).
    let plan = rig.pty.plans().into_iter().find(|pl| pl.cwd == gg).unwrap();
    let prompt = plan.args.last().unwrap();
    assert!(prompt.starts_with(&format!(
        "This directory ({}) is a git worktree",
        ergane_platform::path::stored(&gg)
    )));
    assert!(prompt.contains("Also missing here (gitignored in the original repo): ignored/."));
    assert!(prompt.ends_with("leave it ready to run from this directory.\n\n해라"));
    // 부른 세션을 보던 화면에 서브 탭이 열린다.
    let tab = host
        .next_event_named("session.openTab", Duration::from_secs(5))
        .await
        .expect("session.openTab");
    assert!(
        rec.iter()
            .any(|s| s["sessionId"] == tab["params"]["sessionId"])
    );

    // golden-gate: 커밋 하나 + 커밋 안 한 새 파일. london-bridge: 같은 줄을 다르게(커밋 안 함).
    std::fs::write(gg.join("a.txt"), "two\n").unwrap();
    git(&gg, &["commit", "-qam", "sub"]);
    std::fs::write(gg.join("b.txt"), "new\n").unwrap();
    std::fs::write(lb.join("a.txt"), "three\n").unwrap();

    let diff = ok(
        &rig,
        &ws,
        &main,
        &["agent", "diff", "golden-gate", "--stat"],
    )
    .await;
    let base = git(&rig.proj, &["rev-parse", "HEAD"]);
    assert!(diff.starts_with(&format!(
        "## golden-gate (claude) 의 변경 — 격리 worktree, 분기점 {} 이후 전체\n\n",
        &base[..8]
    )));
    assert!(diff.contains("a.txt") && diff.contains("b.txt") && !diff.contains("+two"));
    let full = ok(&rig, &ws, &main, &["agent", "diff", "golden-gate"]).await;
    assert!(full.contains("+two") && full.contains("+new"));
    assert_eq!(
        git(&gg, &["status", "--porcelain"]),
        "?? b.txt\n",
        "diff는 서브의 인덱스를 건드리지 않는다"
    );

    let merged = ok(&rig, &ws, &main, &["agent", "merge", "golden-gate"]).await;
    assert_eq!(
        merged,
        "golden-gate의 변경 2개 파일을 원본에 얹었다.\n\n  a.txt\n  b.txt\n\n커밋하지 않았고 이력도 옮기지 않았다. 서브는 그대로 살아 있다 — 정리는 close가 한다.\n"
    );
    assert_eq!(
        std::fs::read_to_string(rig.proj.join("a.txt")).unwrap(),
        "two\n"
    );
    assert_eq!(
        git(&rig.proj, &["rev-parse", "HEAD"]),
        base,
        "커밋하지 않는다"
    );
    assert!(rig.session_json(&ws, &sub_id(&rig, &ws, "golden-gate"))["mergedAt"].is_string());

    let conflict = ok(&rig, &ws, &main, &["agent", "merge", "london-bridge"]).await;
    assert!(conflict.starts_with(
        "london-bridge의 변경을 얹지 못했다. 원본은 전혀 건드리지 않았다.\n\n걸린 파일:\n  a.txt\n"
    ));
    assert_eq!(
        std::fs::read_to_string(rig.proj.join("a.txt")).unwrap(),
        "two\n"
    );

    // close: 마감 커밋 → 폴더 → 브랜치 → 기록.
    let lb_sid = sub_id(&rig, &ws, "london-bridge");
    open(&mut host, &lb_sid).await;
    let receipt = ok(&rig, &ws, &main, &["agent", "close", "london-bridge"]).await;
    let lines: Vec<&str> = receipt.lines().collect();
    assert_eq!(lines[0], "london-bridge을 정리했다 — 파일 1개 변경(+1/-1).");
    assert_eq!(
        lines[1],
        "  폴더 trees/london-bridge와 브랜치 ergane/london-bridge를 지웠다."
    );
    let sha = lines[2]
        .strip_prefix("  되살리려면: git checkout -b london-bridge-복구 ")
        .and_then(|s| s.strip_suffix("  (마감 커밋을 만들어 두었다)"))
        .expect(lines[2]);
    assert_eq!(
        git(&rig.proj, &["show", &format!("{sha}:a.txt")]),
        "three\n"
    );
    assert!(!lb.exists() && !branches(&rig.proj).contains("london-bridge"));
    let rec = rig.session_json(&ws, &lb_sid);
    assert!(rec["cleanedAt"].is_string() && rec["closedAt"].is_string());
    assert!(!p.session_dir(&ws, &lb_sid).exists());
    let list = ok(&rig, &ws, &main, &["agent", "list"]).await;
    assert!(list.starts_with("## 서브 1개\n\n  golden-gate  (claude, "));
    assert_tab_closed_first(&mut host).await;
    host.next_event_named("session.removed", Duration::from_secs(5))
        .await
        .expect("session.removed");

    // 라운드: 머지한 golden-gate는 남고, 새 tower-bridge는 지워진다. 다음 라운드에는 남긴 것도 지운다.
    ok(
        &rig,
        &ws,
        &main,
        &[
            "agent",
            "start",
            "--title",
            "둘",
            "--prompt",
            "p",
            "--isolate",
        ],
    )
    .await;
    assert!(
        p.tree_dir(&ws, "tower-bridge").is_dir(),
        "정리된 이름 대신 안 쓴 이름"
    );
    let round = ok(&rig, &ws, &main, &["agent", "close", "--round"]).await;
    assert!(round.starts_with("tower-bridge을 정리했다 — "), "{round}");
    assert!(round.ends_with(
        "\n\ngolden-gate은 남겼다 — 원본에 얹은 줄기라 이어서 시킬 수 있다. 다음 라운드를 정리할 때 함께 지워진다.\n"
    ));
    assert!(gg.is_dir());
    let again = ok(&rig, &ws, &main, &["agent", "close", "--round"]).await;
    assert!(again.starts_with("golden-gate을 정리했다 — "), "{again}");
    assert!(!gg.exists() && !branches(&rig.proj).contains("golden-gate"));
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "close", "--round"]).await,
        "지울 서브가 없다.\n"
    );
}

/// `agent start` 하나로 격리 서브 하나를 띄우고 그 이름을 낸다.
async fn start_isolated(rig: &Rig, ws: &str, sid: &str, extra: &[&str]) -> String {
    let mut argv = vec![
        "agent",
        "start",
        "--title",
        "t",
        "--prompt",
        "p",
        "--isolate",
    ];
    argv.extend(extra);
    let out = ok(rig, ws, sid, &argv).await;
    out.lines()
        .find_map(|l| l.strip_prefix("  ")?.split("  ").next())
        .unwrap()
        .to_owned()
}

// 잡는 결함: 작업 서브가 오케스트레이터의 커밋이 아니라 원본에서 갈라지거나, 그 변경이 사용자가 확인하기 전의 원본 폴더에
// 얹힌다. 작업 서브가 서브를 더 띄우거나 오케스트레이터가 오케스트레이터·메인 세션을 연다. 오케스트레이터를 멈추거나 정리한 뒤
// 아래 서브의 프로세스·worktree가 남는다. 오케스트레이터가 서브를 띄우지 말라는 지시문을 받는다.
// 기대값 출처: spec/02 4.7·4.9·4.10·4.12·4.13절, spec/05 1.5절.
#[tokio::test(flavor = "multi_thread")]
async fn orchestrator_owns_its_subs() {
    let rig = Rig::start().await;
    init_repo(&rig.proj);
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    let p = rig.core.paths().clone();

    let orch = start_isolated(&rig, &ws, &main, &["--orchestrator"]).await;
    let orch_sid = sub_id(&rig, &ws, &orch);
    let told_orchestrator = || {
        std::fs::read_to_string(p.claude_instructions_md(&ws, &orch_sid))
            .unwrap()
            .contains("This session is an orchestrator")
    };
    assert!(told_orchestrator());
    let orch_tree = p.tree_dir(&ws, &orch);
    std::fs::write(orch_tree.join("plan.txt"), "plan\n").unwrap();
    git(&orch_tree, &["add", "-A"]);
    git(&orch_tree, &["commit", "-qm", "plan"]);

    let worker = start_isolated(&rig, &ws, &orch_sid, &[]).await;
    let worker_sid = sub_id(&rig, &ws, &worker);
    let worker_tree = p.tree_dir(&ws, &worker);
    assert!(
        worker_tree.join("plan.txt").is_file(),
        "오케스트레이터의 커밋에서 갈라진다"
    );
    // 지침 파일과 무시된 파일은 원본에만 있어 안내문은 원본을 가리킨다.
    let plan = rig
        .pty
        .plans()
        .into_iter()
        .find(|pl| pl.cwd == worker_tree)
        .unwrap();
    let prompt = plan.args.last().unwrap();
    let proj = ergane_platform::path::real(&rig.proj).unwrap();
    assert!(
        prompt.contains(&format!(
            "The parent repository is at: {}\n",
            proj.display()
        )) && prompt.contains("in the original repo): ignored/."),
        "{prompt}"
    );

    // 격리하지 않은 작업 서브는 오케스트레이터의 폴더에서 돌고, 다시 열어도 그렇다.
    ok(
        &rig,
        &ws,
        &orch_sid,
        &["agent", "start", "--title", "조사", "--prompt", "p"],
    )
    .await;
    assert_eq!(rig.pty.last_plan().cwd, orch_tree);
    let reader = subs(&rig, &ws)
        .iter()
        .find(|s| s["title"] == "조사")
        .unwrap()["agentName"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(&rig, &ws, &orch_sid, &["agent", "stop", &reader]).await;
    std::fs::remove_dir_all(&orch_tree).unwrap();
    open(&mut host, &sub_id(&rig, &ws, &reader)).await;
    assert_eq!(rig.pty.last_plan().cwd, orch_tree);
    assert!(orch_tree.join("plan.txt").is_file());

    let start = ["agent", "start", "--title", "t", "--prompt", "p"];
    let nested = refused(&rig, &ws, &worker_sid, &start).await;
    assert!(
        nested.starts_with("ergane: 서브 세션에서는 새 세션을 띄우지 않는다."),
        "{nested}"
    );
    assert_eq!(
        refused(&rig, &ws, &orch_sid, &["session", "new"]).await,
        nested
    );
    let second = [&start[..], &["--orchestrator"]].concat();
    assert_eq!(
        refused(&rig, &ws, &orch_sid, &second).await,
        "ergane: 오케스트레이터는 메인 세션만 띄운다.\n"
    );

    std::fs::write(worker_tree.join("a.txt"), "worker\n").unwrap();
    ok(&rig, &ws, &orch_sid, &["agent", "merge", &worker]).await;
    let read = |d: &Path| std::fs::read_to_string(d.join("a.txt")).unwrap();
    assert_eq!(read(&orch_tree), "worker\n");
    assert_eq!(read(&rig.proj), "one\n", "원본은 그대로다");
    assert_eq!(git(&rig.proj, &["status", "--porcelain"]), "");

    ok(&rig, &ws, &main, &["agent", "stop", &orch]).await;
    for sid in [&orch_sid, &worker_sid] {
        assert!(rig.session_json(&ws, sid)["closedAt"].is_string());
    }

    // 멈춘 오케스트레이터에 지침을 보내면 제 폴더에서 다시 열리고 여전히 서브를 다룬다.
    let send = |name: &str| ["agent", "send", name, "--prompt", "더"].map(str::to_owned);
    let to_orch = send(&orch);
    let to_worker = send(&worker);
    let to_orch: Vec<&str> = to_orch.iter().map(String::as_str).collect();
    let to_worker: Vec<&str> = to_worker.iter().map(String::as_str).collect();
    let sent = ok(&rig, &ws, &main, &to_orch).await;
    assert_eq!(
        sent,
        format!("{orch}을 다시 열고 지침을 보냈다. 하니스에 앞 대화가 없어 새 대화로 열었다.\n")
    );
    let plan = rig.pty.last_plan();
    assert_eq!(plan.cwd, orch_tree);
    assert_eq!(plan.args.last().unwrap(), "더");
    assert!(told_orchestrator(), "다시 열어도 같은 지시문이다");
    assert!(plan.args.join(" ").contains("--effort high"), "{plan:?}");
    // 폴더만 사라진 서브는 남은 브랜치로 폴더를 다시 만들고, 그 사실을 지침 앞에 알린다.
    git(&worker_tree, &["commit", "-qam", "worker"]);
    std::fs::remove_dir_all(&worker_tree).unwrap();
    ok(&rig, &ws, &orch_sid, &to_worker).await;
    let plan = rig.pty.last_plan();
    assert_eq!(plan.cwd, worker_tree);
    assert_eq!(read(&worker_tree), "worker\n");
    let prompt = plan.args.last().unwrap();
    assert!(
        prompt.contains("it was created again") && prompt.ends_with("\n\n더"),
        "{prompt}"
    );

    let receipt = ok(&rig, &ws, &main, &["agent", "close", &orch]).await;
    let at = |name: &str| receipt.find(&format!("{name}을 정리했다")).unwrap();
    assert!(at(&worker) < at(&orch), "{receipt}");
    assert!(!orch_tree.exists() && !worker_tree.exists());
    assert_eq!(branches(&rig.proj), "");
}

// 잡는 결함: 자기 서브를 기다리려고 턴을 끝낸 오케스트레이터가 끝난 것으로 보고된다(서브가 도는 동안, 그리고 끝난 서브의 보고가
// 오케스트레이터에 닿기 전). 반대로 실패로 끝났거나 서브의 보고를 받고 답한 오케스트레이터가 보고되지 않는다.
// 기대값 출처: spec/02 4.10절.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_orchestrator_is_not_done() {
    let rig = Rig::start().await;
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    let p = rig.core.paths().clone();
    let start = ["agent", "start", "--title", "t", "--prompt", "p"];
    ok(
        &rig,
        &ws,
        &main,
        &[&start[..], &["--orchestrator"]].concat(),
    )
    .await;
    let orch = sub_id(&rig, &ws, "golden-gate");
    ok(&rig, &ws, &orch, &start).await;
    let worker = subs(&rig, &ws)
        .iter()
        .find(|s| s["parentSessionId"] == orch.as_str())
        .unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let t = now_ms() - 20_000;
    let begin = |sid: &str, at: u64| write_at(&p.turn_start_json(&ws, sid), json!({ "at": at }));
    let end = |sid: &str, at: u64, failed: bool| {
        write_at(
            &p.turn_signal_json(&ws, sid),
            json!({ "complete": !failed, "failed": failed, "at": at }),
        );
    };
    let check = async || cli(&rig, &ws, &main, &["agent", "check"]).await;

    begin(&orch, t);
    end(&orch, t + 1_000, false);
    let (out, _, _) = check().await;
    assert!(
        out.contains("서브를 기다리는 중"),
        "막 띄운 서브의 첫 턴이 아직 시작되지 않았다: {out}"
    );
    begin(&worker, t + 500);
    let (out, _, _) = check().await;
    assert!(
        out.contains("golden-gate  (claude, 서브를 기다리는 중)"),
        "{out}"
    );
    end(&orch, t + 1_000, true);
    let (out, _, code) = check().await;
    assert_eq!(code, 3, "실패는 늘 알린다: {out}");

    end(&orch, t + 1_000, false);
    end(&worker, t + 2_000, false);
    let (out, _, _) = check().await;
    assert!(
        out.contains("서브를 기다리는 중"),
        "끝난 서브의 보고를 아직 못 받았다: {out}"
    );
    begin(&orch, t + 3_000);
    let (out, _, _) = check().await;
    assert!(!out.starts_with("## 끝난"), "보고를 받아 다시 돈다: {out}");
    end(&orch, t + 4_000, false);
    let (out, _, _) = check().await;
    assert!(
        out.starts_with("## 끝난 서브 1개\n\n  golden-gate"),
        "{out}"
    );
}

// 잡는 결함: 기록 없이 `trees/`에 남은 폴더(비정상 종료의 흔적)를 화면이 워크스페이스를 열 때 치우지 않거나, 기록이 있는
// (닫힘 표시만 있는) 서브의 폴더까지 지우거나, 폴더만 지우고 브랜치를 남기거나, 알리지 않는다.
// 기대값 출처: spec/02 4.13절 '정리 시점', spec/03 5.5절 `orphan-trees-cleaned`.
#[tokio::test(flavor = "multi_thread")]
async fn orphan_trees_are_swept_on_open() {
    let rig = Rig::start().await;
    init_repo(&rig.proj);
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    ok(
        &rig,
        &ws,
        &main,
        &[
            "agent",
            "start",
            "--title",
            "t",
            "--prompt",
            "p",
            "--isolate",
        ],
    )
    .await;
    let kept = rig.core.paths().tree_dir(&ws, "golden-gate");
    let orphan = rig.core.paths().tree_dir(&ws, "pont-royal");
    drop(host);
    rig.core
        .shutdown(ergane_core::protocol::CloseReason::Idle)
        .await;
    let Rig { home, .. } = rig;

    // core가 꺼진 사이 기록 없는 worktree가 생겼다(기록을 쓰기 전에 죽은 것).
    let proj = home.path().join("proj");
    git(
        &proj,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "ergane/pont-royal",
            orphan.to_str().unwrap(),
        ],
    );
    let rig = Rig::start_in(home, Default::default()).await;
    let (mut host, _) = rig.host(true).await;
    let n = host
        .next_event_named("notice", Duration::from_secs(10))
        .await
        .expect("orphan-trees-cleaned 알림");
    assert_eq!(n["params"]["kind"], "orphan-trees-cleaned");
    assert!(
        n["params"]["message"]
            .as_str()
            .unwrap()
            .contains("pont-royal")
    );
    assert!(!orphan.exists());
    let b = branches(&proj);
    assert!(
        !b.contains("pont-royal") && b.contains("golden-gate"),
        "{b}"
    );
    assert!(kept.is_dir(), "기록이 있는 서브의 폴더는 남는다");
}

fn write_turn(rig: &Rig, ws: &str, sid: &str, assistant: &str) {
    let t = json!({
        "id": "claude:1", "workspaceId": ws, "sessionId": sid, "model": "claude",
        "startedAt": "2026-12-16T00:00:00.000Z", "completedAt": "2026-12-16T00:00:05.000Z",
        "user": "질문", "userBytes": 6, "assistantBody": assistant, "assistantBodyBytes": 3, "toolCalls": [],
    });
    std::fs::write(
        rig.core.paths().session_turns_jsonl(ws, sid),
        format!("{t}\n"),
    )
    .unwrap();
}

fn write_at(path: &Path, v: Value) {
    std::fs::write(path, v.to_string()).unwrap();
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

// 잡는 결함: 완료 신호가 와도 `agent check`가 깨우지 않거나, `agent read`가 읽음 표시를 안 꺼 같은 보고로 계속 깨우거나,
// 읽다 실패했는데 읽음 표시를 써 보고를 놓치거나, `check`가 읽음을 끄거나, 출력이 멈춘 서브를 '모름'으로 깨우지 않는다.
// `agent read`가 지금 화면을 붙이는 조건(마지막 턴 답이 비었거나 도는 중·모름)이 틀린다. 그리고 stop·send의 끝난 서브
// 문구, 서브 세션의 `agent start`·`session new` 거절, 모르는 이름 거절, 저장소가 아닌 곳의 격리 거절이 spec과 다르다.
// 실패로 끝난 서브(실패 종료 신호)를 깨우지 않거나, 종료 코드 3을 내지 않거나, 하니스가 준 오류를 고쳐 싣거나, 목록에 `턴 실패`로
// 보이지 않는다. // 저장소 폴더가 사라진 곳의 비격리 서브 정리가 git 조회 실패로 멈춘다. stop이 서브 탭을 닫게 하지 않거나 PTY를 끝낸 뒤에야
// 닫게 해 끝난 화면이 남는다.
// 기대값 출처: spec/02 4.7·4.9·4.10·4.11·4.13절 문구, spec/03 7.4절.
#[tokio::test(flavor = "multi_thread")]
async fn report_check_read_stop_send() {
    let rig = Rig::start().await;
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    let p = rig.core.paths().clone();

    let not_git = refused(
        &rig,
        &ws,
        &main,
        &[
            "agent",
            "start",
            "--title",
            "t",
            "--prompt",
            "p",
            "--isolate",
        ],
    )
    .await;
    let proj = ergane_platform::path::real(&rig.proj).unwrap();
    assert_eq!(
        not_git,
        format!(
            "ergane: 이 프로젝트는 git 저장소가 아니라 격리할 수 없다 ({}). --isolate 없이 띄우거나 먼저 git init 한다.\n",
            proj.display()
        )
    );
    assert!(
        subs(&rig, &ws).is_empty(),
        "거절하면 아무것도 남기지 않는다"
    );

    ok(
        &rig,
        &ws,
        &main,
        &["agent", "start", "--title", "일", "--prompt", "p"],
    )
    .await;
    let sid = sub_id(&rig, &ws, "golden-gate");
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "list"]).await,
        "## 서브 1개\n\n  golden-gate  (claude, 노는 중)  일\n"
    );
    assert_eq!(
        refused(&rig, &ws, &main, &["agent", "read", "nope"]).await,
        "ergane: 그런 서브가 없다: nope. 지금 있는 것: golden-gate\n"
    );
    let nested = "ergane: 서브 세션에서는 새 세션을 띄우지 않는다. 다른 에이전트가 필요한 일은 보고에 적어 메인에게 넘긴다.\n";
    assert_eq!(
        refused(
            &rig,
            &ws,
            &sid,
            &["agent", "start", "--title", "t", "--prompt", "p"]
        )
        .await,
        nested
    );
    assert_eq!(refused(&rig, &ws, &sid, &["session", "new"]).await, nested);
    assert_eq!(
        ok(&rig, &ws, &sid, &["agent", "list"]).await,
        "띄운 서브가 없다.\n",
        "서브에게는 자식이 없다"
    );
    assert_eq!(subs(&rig, &ws).len(), 1);

    // 인자는 부작용 전에 전부 본다: 빈 값, 모르는 옵션, 같은 옵션 두 번, 함께 못 쓰는 것.
    for (argv, msg) in [
        (
            vec!["agent", "start", "--title", " ", "--prompt", "p"],
            "이름이 비어 있다. agent start에는 --title이 온다",
        ),
        (
            vec!["agent", "start", "--title", "t", "--prompt", ""],
            "프롬프트가 비어 있다",
        ),
        (
            vec!["session", "new", "--bogus"],
            "알 수 없는 옵션: --bogus",
        ),
        (
            vec![
                "agent",
                "send",
                "golden-gate",
                "--prompt",
                "a",
                "--prompt",
                "b",
            ],
            "--prompt은 두 번 적지 않는다",
        ),
        (
            vec!["agent", "close", "golden-gate", "--round"],
            "agent close에는 서브 이름과 --round 중 하나만 온다",
        ),
    ] {
        assert_eq!(
            refused(&rig, &ws, &main, &argv).await,
            format!("ergane: {msg}\n"),
            "{argv:?}"
        );
    }
    let rec = subs(&rig, &ws);
    assert!(
        rec.len() == 1 && rec[0]["cleanedAt"].is_null(),
        "거절된 명령은 아무것도 바꾸지 않는다"
    );

    // 지침 보내기: 붙여넣기로 넣고 Enter.
    assert_eq!(
        ok(
            &rig,
            &ws,
            &main,
            &["agent", "send", "golden-gate", "--prompt", "더 해라"]
        )
        .await,
        "golden-gate에 지침을 보냈다.\n"
    );
    let pty = rig
        .pty
        .handles
        .lock()
        .unwrap()
        .iter()
        .find(|h| {
            h.writes
                .lock()
                .unwrap()
                .iter()
                .any(|(_, w)| w == "\x1b[200~더 해라\x1b[201~".as_bytes())
        })
        .cloned();
    assert!(pty.is_some(), "서브 PTY에 프롬프트가 들어갔다");

    // 완료 신호 → check가 깨운다 → read가 읽음 표시 → check는 빈손.
    write_turn(&rig, &ws, &sid, "답");
    write_at(
        &p.turn_start_json(&ws, &sid),
        json!({ "at": now_ms() - 10 }),
    );
    write_at(
        &p.turn_signal_json(&ws, &sid),
        json!({ "complete": true, "at": now_ms() }),
    );
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "check"]).await,
        "## 끝난 서브 1개\n\n  golden-gate  (claude)  일\n\n`agent read <이름>`으로 보고를 읽는다.\n"
    );
    assert!(
        ok(&rig, &ws, &main, &["agent", "list"])
            .await
            .ends_with("일  · 안 읽은 보고 있음\n")
    );
    assert!(
        ok(&rig, &ws, &main, &["agent", "check"])
            .await
            .starts_with("## 끝난 서브"),
        "check는 읽음을 끄지 않는다"
    );
    // 읽다 실패하면 읽음 표시를 쓰지 않는다(안 읽음으로 남는다).
    let turns_file = p.session_turns_jsonl(&ws, &sid);
    deny_read(&turns_file);
    let (_, _, code) = cli(&rig, &ws, &main, &["agent", "read", "golden-gate"]).await;
    allow(&turns_file);
    assert_eq!(code, 2);
    assert!(
        ok(&rig, &ws, &main, &["agent", "check"])
            .await
            .starts_with("## 끝난 서브"),
        "읽기에 실패한 보고는 안 읽은 채로 남는다"
    );
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "read", "golden-gate"]).await,
        "## golden-gate (claude) 의 기록 — 1턴, 오래된 것부터\n\n[2026-12-16T00:00:05.000Z]\nuser: 질문\nassistant: 답\n\n"
    );
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "check"]).await,
        "끝났는데 안 읽은 서브가 없다.\n\n  golden-gate  (claude, 턴 끝남)\n"
    );
    // `--last N`은 뒤에서 N턴만.
    let turns = rig.core.paths().session_turns_jsonl(&ws, &sid);
    let first = std::fs::read_to_string(&turns).unwrap();
    std::fs::write(&turns, format!("{first}{}", first.replace("질문", "둘째"))).unwrap();
    let last = ok(
        &rig,
        &ws,
        &main,
        &["agent", "read", "golden-gate", "--last", "1"],
    )
    .await;
    assert!(
        last.starts_with("## golden-gate (claude) 의 기록 — 1턴, 오래된 것부터\n")
            && last.contains("user: 둘째")
            && !last.contains("user: 질문"),
        "{last}"
    );
    assert_eq!(
        refused(
            &rig,
            &ws,
            &main,
            &["agent", "read", "golden-gate", "--screen", "--last", "1"]
        )
        .await,
        "ergane: --screen은 --last와 함께 쓰지 않는다\n"
    );

    // 지금 화면은 턴 기록 뒤에 붙는다: 도는 중.
    let dir = p.session_dir(&ws, &sid);
    std::fs::write(dir.join("replay.log"), "hello").unwrap();
    write_at(&p.turn_start_json(&ws, &sid), json!({ "at": now_ms() }));
    write_at(
        &p.turn_signal_json(&ws, &sid),
        json!({ "complete": true, "at": now_ms() - 1_000 }),
    );
    let running = ok(&rig, &ws, &main, &["agent", "read", "golden-gate"]).await;
    assert!(
        running.contains("assistant: 답\n\n### 지금 화면 (") && running.ends_with("\n\nhello\n"),
        "{running}"
    );

    // 출력 없이 오래 도는 서브는 '모름'으로 깨운다.
    write_at(
        &p.turn_start_json(&ws, &sid),
        json!({ "at": now_ms() - 120_000 }),
    );
    write_at(
        &p.turn_signal_json(&ws, &sid),
        json!({ "complete": true, "at": now_ms() - 200_000 }),
    );
    let stuck = ok(
        &rig,
        &ws,
        &main,
        &["agent", "check", "--wait", "--for", "5"],
    )
    .await;
    assert!(
        stuck.starts_with("## 상태를 알 수 없는 서브 1개\n\n  golden-gate  (claude)  일\n"),
        "{stuck}"
    );
    let unknown = ok(&rig, &ws, &main, &["agent", "read", "golden-gate"]).await;
    assert!(
        unknown.ends_with("\n\nhello\n"),
        "모름이면 지금 화면을 붙인다: {unknown}"
    );

    // 실패로 끝난 서브는 하니스가 준 오류를 그대로 실어 깨우고 종료 코드 3으로 끝난다(spec/02 4.10절).
    tokio::time::sleep(Duration::from_millis(5)).await;
    write_at(
        &p.turn_start_json(&ws, &sid),
        json!({ "at": now_ms() - 2_000 }),
    );
    write_at(
        &p.turn_signal_json(&ws, &sid),
        json!({ "complete": false, "failed": true, "at": now_ms(),
                "failure": { "error": "rate_limit", "last_assistant_message": "API Error: Rate limit reached" } }),
    );
    let (failed, _, code) = cli(
        &rig,
        &ws,
        &main,
        &["agent", "check", "--wait", "--for", "5"],
    )
    .await;
    assert_eq!(code, 3, "{failed}");
    assert!(
        failed.starts_with(
            "## 실패로 끝난 서브 1개\n\n  golden-gate  (claude)  일\n    오류: {\"error\":\"rate_limit\",\"last_assistant_message\":\"API Error: Rate limit reached\"}\n"
        ),
        "{failed}"
    );
    assert!(
        ok(&rig, &ws, &main, &["agent", "list"])
            .await
            .contains("  golden-gate  (claude, 턴 실패)  일"),
    );
    ok(&rig, &ws, &main, &["agent", "read", "golden-gate"]).await;

    // 끝내기. 끝난 서브의 마지막 턴에 완료 신호가 없으면 지금 화면을 붙인다. 보던 탭은 끝내기 전에 닫힌다.
    open(&mut host, &sub_id(&rig, &ws, "golden-gate")).await;
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "stop", "golden-gate"]).await,
        "golden-gate을 끝냈다.\n"
    );
    assert_tab_closed_first(&mut host).await;
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "stop", "golden-gate"]).await,
        "golden-gate은 이미 끝나 있다.\n"
    );
    std::fs::write(dir.join("replay-size.json"), r#"{"cols":20,"rows":5}"#).unwrap();
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "check"]).await,
        "끝났는데 안 읽은 서브가 없다.\n\n  golden-gate  (claude, 끝남)\n    — 완료 신호 없이 끝났다.\n\n### 지금 화면 (20×5)\n\nhello\n"
    );
    assert_eq!(
        ok(
            &rig,
            &ws,
            &main,
            &["agent", "read", "golden-gate", "--screen"]
        )
        .await,
        "### 지금 화면 (20×5)\n\nhello\n"
    );
    // 끝난 서브라도 마지막 턴의 답이 비었으면 지금 화면을 붙인다.
    write_turn(&rig, &ws, &sid, "  ");
    assert!(
        ok(&rig, &ws, &main, &["agent", "read", "golden-gate"])
            .await
            .ends_with("assistant:   \n\n### 지금 화면 (20×5)\n\nhello\n")
    );

    // 저장소 폴더가 사라져도(git 저장소도 아니었다) 비격리 서브는 정리된다.
    std::fs::remove_dir_all(&rig.proj).unwrap();
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "close", "golden-gate"]).await,
        "golden-gate을 정리했다. 격리를 안 쓴 서브라 지운 폴더와 브랜치가 없다.\n"
    );
}

// 잡는 결함: `session new`가 부모를 붙여 서브로 만들거나, 부른 세션을 보던 화면에 탭을 열지 않거나, 하니스 여럿을 받는다.
// 기대값 출처: spec/02 2.4절.
#[tokio::test(flavor = "multi_thread")]
async fn session_new_opens_main_tab() {
    let rig = Rig::start().await;
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "codex", json!({})).await;
    assert_eq!(
        refused(
            &rig,
            &ws,
            &main,
            &["session", "new", "--harness", "claude,codex"]
        )
        .await,
        "ergane: session new는 하니스를 하나만 받는다\n"
    );
    assert_eq!(
        ok(&rig, &ws, &main, &["session", "new", "--args", "--search"]).await,
        "새 메인 세션을 열었다 (codex).\n"
    );
    let sessions = rig.workspace_json(&ws)["sessions"]
        .as_array()
        .unwrap()
        .clone();
    let new = sessions
        .iter()
        .find(|s| s["sessionId"] != main.as_str())
        .unwrap();
    assert_eq!(new["model"], "codex");
    assert_eq!(new["launchArgs"], json!(["--search"]));
    assert!(new.get("parentSessionId").is_none() && new.get("agentName").is_none());
    let tab = host
        .next_event_named("session.openTab", Duration::from_secs(5))
        .await
        .expect("session.openTab");
    assert_eq!(tab["params"]["sessionId"], new["sessionId"]);
    until("새 세션이 돈다", || {
        rig.core
            .running_sessions()
            .list()
            .iter()
            .any(|r| r.session_id == new["sessionId"].as_str().unwrap())
    })
    .await;
}

// 잡는 결함: 고아 청소가 `trees/` 아래 기록 없는 이름이면 소유를 확인하지 않고 강제로 정리해, 그 자리에 놓인 사용자
// worktree(다른 브랜치)를 지우거나 심링크를 따라가 다른 저장소에 마감 커밋을 만든다.
// 기대값 출처: 배치 4 검토 C3 판정 — 심링크 아닌 실제 폴더 + 그 저장소 worktree 목록에 그 절대 경로로 등록 + 브랜치가
// `ergane/<이름>`일 때만 지운다.
#[tokio::test(flavor = "multi_thread")]
async fn orphan_sweep_leaves_foreign_trees() {
    let rig = Rig::start().await;
    init_repo(&rig.proj);
    let (_host, ws) = rig.host(true).await;
    let trees = rig.core.paths().trees_dir(&ws);
    std::fs::create_dir_all(&trees).unwrap();
    // 같은 저장소의 사용자 worktree. 브랜치가 ergane/<이름>이 아니다.
    let user_tree = trees.join("tower-bridge");
    git(
        &rig.proj,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            user_tree.to_str().unwrap(),
        ],
    );
    std::fs::write(user_tree.join("wip.txt"), "작업 중").unwrap();
    // 다른 저장소를 가리키는 심링크.
    let other = rig.home.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    init_repo(&other);
    std::fs::write(other.join("dirty.txt"), "x").unwrap();
    let other_head = git(&other, &["rev-parse", "HEAD"]);
    ergane_platform::testing::symlink(&other, trees.join("pont-royal")).unwrap();

    let swept = ergane_core::subagents::sweep_orphans(&rig.core, &ws, &rig.proj).await;
    assert!(swept.is_empty(), "{swept:?}");
    assert!(user_tree.join("wip.txt").is_file());
    assert!(git(&rig.proj, &["branch", "--list", "feature"]).contains("feature"));
    assert_eq!(git(&other, &["rev-parse", "HEAD"]), other_head);
    assert!(other.join("dirty.txt").is_file());
}

// 잡는 결함: 격리 서브 하나의 worktree를 만들지 못하면 나머지까지 띄우지 않거나, 하나도 못 띄웠는데 성공으로 답하거나,
// 띄우지 못한 서브의 worktree·브랜치·기록을 남긴다. 변경을 원본에 얹은 뒤 머지 표시를 못 남기면 얹은 사실 없이 오류만 낸다.
// 기대값 출처: spec/02 4.9절 '격리 서브 하나를 만들다 실패하면 그 서브만 없던 것으로 하고 나머지는 계속 띄운다. 하나도 못
// 띄우면 서브를 하나도 띄우지 못했다로 거절한다'. 머지 표시 실패 문구는 R1-6 판정(메인 승인).
#[tokio::test(flavor = "multi_thread")]
async fn isolated_start_skips_failed_sub() {
    let rig = Rig::start().await;
    init_repo(&rig.proj);
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    // 둘째로 발급되는 이름의 브랜치 ref를 잠가 그 worktree만 만들지 못하게 한다.
    let lock = rig.proj.join(".git/refs/heads/ergane/london-bridge.lock");
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, "").unwrap();
    let start = [
        "agent",
        "start",
        "--title",
        "t",
        "--prompt",
        "p",
        "--isolate",
        "--harness",
        "claude,codex",
    ];
    assert_eq!(
        ok(&rig, &ws, &main, &start).await,
        "서브 1개를 띄웠다 (각자 새 worktree에서 돈다).\n\n  golden-gate  (claude)\n\n보고는 `agent check`로 확인하고 `agent read <이름>`으로 읽는다.\n끝나면 `agent close <이름>`으로 정리한다 — 폴더와 브랜치가 함께 사라진다.\n"
    );
    std::fs::remove_file(&lock).unwrap();
    let p = rig.core.paths().clone();
    assert!(!p.tree_dir(&ws, "london-bridge").exists());
    assert_eq!(subs(&rig, &ws).len(), 1);

    // 하나도 못 띄운다(하니스 기동 실패): 거절하고 만든 worktree·브랜치·기록을 걷는다.
    rig.pty.fail(true);
    assert_eq!(
        refused(&rig, &ws, &main, &start).await,
        "ergane: 서브를 하나도 띄우지 못했다\n"
    );
    assert_eq!(subs(&rig, &ws).len(), 1);
    let b = branches(&rig.proj);
    assert!(b.contains("golden-gate") && b.lines().count() == 1, "{b}");
    let trees: Vec<_> = std::fs::read_dir(p.trees_dir(&ws))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(trees.len(), 1);

    // 얹은 뒤 머지 표시를 못 남김: 얹은 사실과 표시 실패를 함께 알리고 실패로 끝낸다.
    std::fs::write(p.tree_dir(&ws, "golden-gate").join("a.txt"), "two\n").unwrap();
    let ws_dir = p.workspace_json(&ws).parent().unwrap().to_path_buf();
    deny_write(&ws_dir);
    let (_, err, code) = cli(&rig, &ws, &main, &["agent", "merge", "golden-gate"]).await;
    allow(&ws_dir);
    assert_eq!(code, 2);
    assert!(
        err.starts_with("ergane: golden-gate의 변경 1개 파일을 원본에 얹었다.\n")
            && err.contains("\n\n머지 표시를 남기지 못했다 — "),
        "{err}"
    );
    assert_eq!(
        std::fs::read_to_string(rig.proj.join("a.txt")).unwrap(),
        "two\n"
    );
}

// 잡는 결함: 두 `agent start`가 동시에 들어오면 같은 이름이 두 번 나가, 두 서브가 같은 식별 이름(폴더·브랜치)을 가리킨다.
// 기대값 출처: spec/02 4.8절 '발급은 core의 agent start 처리 한 곳에서만 일어나 한 번에 여럿을 띄워도 같은 이름이 두 번
// 나가지 않는다'.
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_starts_issue_distinct_names() {
    let rig = Rig::start().await;
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    let start = ["agent", "start", "--title", "t", "--prompt", "p"];
    tokio::join!(ok(&rig, &ws, &main, &start), ok(&rig, &ws, &main, &start));
    let mut names: Vec<String> = subs(&rig, &ws)
        .iter()
        .map(|s| s["agentName"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 2, "{names:?}");
}

// 잡는 결함: `--effort` 없이 띄운 서브에 기본 effort(high)를 남기지 않거나, 끝난 서브 탭을 다시 열 때 남은 모델·effort를(모델
// 없이 기본 effort만 남은 경우도) 다시 넘기지 않거나, 부모 id를 빠뜨려 메인처럼 열거나(지시문이 메인 것), worktree가 남았는데
// 원본 폴더에서 연다. 서브 행의 괄호에 모델·effort가 빠진다.
// 잡는 결함: `--args`가 서브에 붙지 않거나 다시 열면 사라진다. 금지 인자나 여러 하니스인데도 서브가 뜬다.
// 기대값 출처: spec/02 2.3·4.9절.
#[tokio::test(flavor = "multi_thread")]
async fn session_args_reach_the_sub_and_survive_reopen() {
    let rig = Rig::start_with(RigOptions {
        settings: Some(json!({
            "launchArgs.claude": ["--permission-mode", "plan", "--verbose"],
        })),
        ..Default::default()
    })
    .await;
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    let start = ["agent", "start", "--title", "t", "--prompt", "p", "--args"];
    let with = |rest: &[&'static str]| [&start[..], rest].concat();
    assert_eq!(
        refused(&rig, &ws, &main, &with(&["--model x"])).await,
        "ergane: claude의 --args에 넣을 수 없는 인자다: --model x. Ergane가 정하는 값이라 받지 않는다. \
         모델과 effort는 agent start의 --model · --effort로 정한다.\n"
    );
    assert_eq!(
        refused(
            &rig,
            &ws,
            &main,
            &with(&["--verbose", "--harness", "claude,codex"])
        )
        .await,
        "ergane: --args는 하니스를 하나만 받는다. 하니스마다 따로 부른다\n"
    );
    assert!(subs(&rig, &ws).is_empty());

    ok(
        &rig,
        &ws,
        &main,
        &with(&["--permission-mode auto --add-dir '/a b'"]),
    )
    .await;
    let added = [
        "--verbose",
        "--permission-mode",
        "auto",
        "--add-dir",
        "/a b",
    ];
    let args = rig.pty.last_plan().args;
    assert_eq!(args[..5], added, "{args:?}");
    let sid = sub_id(&rig, &ws, "golden-gate");
    ok(&rig, &ws, &main, &["agent", "stop", "golden-gate"]).await;
    host.request(
        "session.open",
        json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    let args = rig.pty.last_plan().args;
    assert_eq!(args[..5], added, "{args:?}");
}

// 기대값 출처: spec/02 4.9절 '모델과 effort'(subEffort, 다시 열 때, 서브 행 괄호), 4.10절 worktree 다시 만들기,
// spec/03 7.2절 인자 표.
#[tokio::test(flavor = "multi_thread")]
async fn reopened_sub_keeps_model_parent_and_tree() {
    let rig = Rig::start().await;
    init_repo(&rig.proj);
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    ok(
        &rig,
        &ws,
        &main,
        &[
            "agent",
            "start",
            "--title",
            "t",
            "--prompt",
            "p",
            "--isolate",
        ],
    )
    .await;
    let sid = sub_id(&rig, &ws, "golden-gate");
    let rec = rig.session_json(&ws, &sid);
    assert_eq!(rec["subEffort"], "high", "{rec}");
    assert!(rec.get("subModel").is_none_or(Value::is_null), "{rec}");
    ok(&rig, &ws, &main, &["agent", "stop", "golden-gate"]).await;

    // 기본값으로 띄운 서브(모델 없음, effort high)를 다시 열면 effort만 그대로 넘긴다.
    host.request(
        "session.open",
        json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    let args = rig.pty.last_plan().args.join(" ");
    assert!(
        args.contains("--effort high") && !args.contains("--model"),
        "{args}"
    );
    ok(&rig, &ws, &main, &["agent", "stop", "golden-gate"]).await;

    // `--model`으로 띄운 서브의 기록(모델 목록 조회는 실제 하니스를 불러 시험에서 거치지 않는다).
    let p = rig.core.paths().clone();
    let mut doc = rig.workspace_json(&ws);
    for s in doc["sessions"].as_array_mut().unwrap() {
        if s["sessionId"] == sid.as_str() {
            s["subModel"] = json!("claude-opus-5-5");
            s["subEffort"] = json!("max");
        }
    }
    std::fs::write(p.workspace_json(&ws), doc.to_string()).unwrap();
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "list"]).await,
        "## 서브 1개\n\n  golden-gate  (claude, claude-opus-5-5, max, 끝남)  t\n"
    );

    host.request(
        "session.open",
        json!({ "sessionId": sid, "cols": 80, "rows": 24 }),
    )
    .await
    .unwrap();
    let plan = rig.pty.last_plan();
    assert_eq!(plan.cwd, p.tree_dir(&ws, "golden-gate"));
    let args = plan.args.join(" ");
    assert!(
        args.contains("--model claude-opus-5-5 --effort max"),
        "{args}"
    );
    let instructions = std::fs::read_to_string(p.claude_instructions_md(&ws, &sid)).unwrap();
    assert!(
        instructions.contains("This session is a subagent"),
        "다시 연 서브도 서브 지시문을 받는다"
    );

    // 합친 뒤 worktree와 브랜치를 지운 서브는 원본의 지금 커밋에서 같은 자리에 다시 만들어 연다.
    ok(&rig, &ws, &main, &["agent", "stop", "golden-gate"]).await;
    let tree = p.tree_dir(&ws, "golden-gate");
    let drop_tree = || {
        let at = tree.to_str().unwrap();
        git(&rig.proj, &["worktree", "remove", "--force", at]);
        git(&rig.proj, &["branch", "-D", "ergane/golden-gate"]);
    };
    drop_tree();
    std::fs::write(rig.proj.join("later.txt"), "later\n").unwrap();
    git(&rig.proj, &["add", "later.txt"]);
    git(&rig.proj, &["commit", "-qm", "later"]);
    open(&mut host, &sid).await;
    assert_eq!(rig.pty.last_plan().cwd, tree);
    assert!(tree.join("later.txt").is_file());

    // 만들지 못하면 원본 폴더에서 열지 않는다.
    ok(&rig, &ws, &main, &["agent", "stop", "golden-gate"]).await;
    drop_tree();
    std::fs::write(&tree, "").unwrap();
    let opened = rig.pty.plans().len();
    let send = ["agent", "send", "golden-gate", "--prompt", "더"];
    let why = refused(&rig, &ws, &main, &send).await;
    assert!(
        why.starts_with(
            "ergane: golden-gate을 다시 열지 못했다 — golden-gate의 작업 폴더를 다시 만들지 못했다"
        ),
        "{why}"
    );
    assert_eq!(rig.pty.plans().len(), opened);
}

// 잡는 결함: (1) 정리가 끝난 서브의 진행 기록이 남는다(영수증을 로그에 남긴 뒤 지우지 않는다). (2) 정리 표시를 남긴 뒤 죽어
// 남은 진행 기록(되살리기 SHA의 마지막 흔적)을 다음에 워크스페이스를 열 때 처리하지 않거나, 정리가 멈춘 서브(정리 표시 없음)의
// 진행 기록까지 지워 이어갈 재료를 잃는다.
// 기대값 출처: G2-2 지시, spec/02 4.13절 '같은 정리를 다시 부르면 남은 단계부터 이어간다'.
#[tokio::test(flavor = "multi_thread")]
async fn leftover_cleanup_progress_is_recovered_only_for_cleaned_subs() {
    let rig = Rig::start().await;
    init_repo(&rig.proj);
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    for title in ["a", "b"] {
        ok(
            &rig,
            &ws,
            &main,
            &[
                "agent",
                "start",
                "--title",
                title,
                "--prompt",
                "p",
                "--isolate",
            ],
        )
        .await;
    }
    let names: Vec<String> = subs(&rig, &ws)
        .iter()
        .map(|s| s["agentName"].as_str().unwrap().to_owned())
        .collect();
    let (cleaned, live) = (names[0].clone(), names[1].clone());
    let progress = |name: &str| {
        rig.core
            .paths()
            .sessions_dir(&ws)
            .join(format!("{}.cleanup.json", sub_id(&rig, &ws, name)))
    };
    let (cleaned_file, live_file) = (progress(&cleaned), progress(&live));

    ok(&rig, &ws, &main, &["agent", "close", &cleaned]).await;
    assert!(
        !cleaned_file.exists(),
        "끝난 정리는 진행 기록을 남기지 않는다"
    );

    let leftover = r#"{"changedFiles":1,"insertions":2,"deletions":0,"untracked":0,"recoverySha":"abc123","sealed":true}"#;
    std::fs::write(&cleaned_file, "{broken").unwrap();
    std::fs::write(&live_file, leftover).unwrap();
    ergane_core::subagents::recover_cleanup_progress(&rig.core, &ws).await;
    assert!(cleaned_file.exists(), "읽지 못한 기록은 남긴다");
    assert!(
        live_file.exists(),
        "정리 표시가 없는 서브의 기록은 이어갈 재료다"
    );

    std::fs::write(&cleaned_file, leftover).unwrap();
    drop(host);
    rig.core
        .shutdown(ergane_core::protocol::CloseReason::Idle)
        .await;
    let Rig { home, .. } = rig;
    let rig = Rig::start_in(home, Default::default()).await;
    let (_host, _) = rig.host(true).await;
    until(
        "워크스페이스를 열 때 남은 진행 기록 처리",
        || !cleaned_file.exists(),
    )
    .await;
    assert!(live_file.exists());
}
