//! 서브 명령(`agent …`·`session new`)과 git worktree·정리·고아 청소(spec/02 2.4·4.7~4.13절).
//!
//! PTY는 가짜(`fake_harness::Rig`)이고 git은 임시 저장소에서 실제로 돈다.

mod common;
mod fake_harness;

use std::path::Path;
use std::time::Duration;

use common::Client;
use fake_harness::{Rig, until};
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

fn branches(repo: &Path) -> String {
    git(repo, &["branch", "--list", "agentbridge/*"])
}

// 잡는 결함: 격리 서브의 시작 → 변경 → diff → merge(깨끗함·충돌) → close → 라운드 정리 흐름에서 worktree·브랜치·기록·
// 출력이 spec과 어긋난다. 예: 서브 cwd가 worktree가 아님, 안내문이 빠짐, 충돌인데 원본을 반쯤 고침, 머지 표시를 안 남겨
// 라운드가 엉뚱한 것을 남김, 정리 뒤 폴더나 브랜치 한쪽만 남음, 마감 커밋 없이 지워 작업물을 잃음, 직전 라운드에서 남긴
// 서브를 또 남김.
// 기대값 출처: spec/02 4.9·4.12·4.13절 문구, spec/05 4절.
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
    assert!(branches(&rig.proj).contains("agentbridge/golden-gate"));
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
        gg.display()
    )));
    assert!(prompt.contains("Also missing here (gitignored in the original repo): ignored/."));
    assert!(prompt.ends_with("handle it yourself as needed.\n\n해라"));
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
    let receipt = ok(&rig, &ws, &main, &["agent", "close", "london-bridge"]).await;
    let lines: Vec<&str> = receipt.lines().collect();
    assert_eq!(lines[0], "london-bridge을 정리했다 — 파일 1개 변경(+1/-1).");
    assert_eq!(
        lines[1],
        "  폴더 trees/london-bridge와 브랜치 agentbridge/london-bridge를 지웠다."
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
        .shutdown(agentbridge_core::protocol::CloseReason::Idle)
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
            "agentbridge/pont-royal",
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
// `check`가 읽음을 끄거나, 출력이 멈춘 서브를 '모름'으로 깨우지 않는다. 그리고 stop·send의 끝난 서브 문구, 서브 세션의
// `agent start`·`session new` 거절, 모르는 이름 거절, 저장소가 아닌 곳의 격리 거절이 spec과 다르다.
// 기대값 출처: spec/02 4.7·4.9·4.10·4.11절 문구.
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
    let proj = std::fs::canonicalize(&rig.proj).unwrap();
    assert_eq!(
        not_git,
        format!(
            "agentbridge: 이 프로젝트는 git 저장소가 아니라 격리할 수 없다 ({}). --isolate 없이 띄우거나 먼저 git init 한다.\n",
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
        "agentbridge: 그런 서브가 없다: nope. 지금 있는 것: golden-gate\n"
    );
    let nested = "agentbridge: 서브 세션에서는 새 세션을 띄우지 않는다. 다른 에이전트가 필요한 일은 보고에 적어 메인에게 넘긴다.\n";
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
            format!("agentbridge: {msg}\n"),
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
        "agentbridge: --screen은 --last와 함께 쓰지 않는다\n"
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

    // 끝내기. 끝난 서브의 마지막 턴에 완료 신호가 없으면 지금 화면을 붙인다.
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "stop", "golden-gate"]).await,
        "golden-gate을 끝냈다.\n"
    );
    assert_eq!(
        ok(&rig, &ws, &main, &["agent", "stop", "golden-gate"]).await,
        "golden-gate은 이미 끝나 있다.\n"
    );
    assert_eq!(
        refused(
            &rig,
            &ws,
            &main,
            &["agent", "send", "golden-gate", "--prompt", "x"]
        )
        .await,
        "agentbridge: golden-gate은 지금 도는 세션이 아니다. 탭이 닫혔으면 끝난 것이다.\n"
    );
    let dir = p.session_dir(&ws, &sid);
    std::fs::write(dir.join("replay.log"), "hello").unwrap();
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
        "agentbridge: session new는 하니스를 하나만 받는다\n"
    );
    assert_eq!(
        ok(&rig, &ws, &main, &["session", "new"]).await,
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
// `agentbridge/<이름>`일 때만 지운다.
#[tokio::test(flavor = "multi_thread")]
async fn orphan_sweep_leaves_foreign_trees() {
    let rig = Rig::start().await;
    init_repo(&rig.proj);
    let (_host, ws) = rig.host(true).await;
    let trees = rig.core.paths().trees_dir(&ws);
    std::fs::create_dir_all(&trees).unwrap();
    // 같은 저장소의 사용자 worktree. 브랜치가 agentbridge/<이름>이 아니다.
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
    std::os::unix::fs::symlink(&other, trees.join("pont-royal")).unwrap();

    let swept = agentbridge_core::subagents::sweep_orphans(&rig.core, &ws, &rig.proj).await;
    assert!(swept.is_empty(), "{swept:?}");
    assert!(user_tree.join("wip.txt").is_file());
    assert!(git(&rig.proj, &["branch", "--list", "feature"]).contains("feature"));
    assert_eq!(git(&other, &["rev-parse", "HEAD"]), other_head);
    assert!(other.join("dirty.txt").is_file());
}
