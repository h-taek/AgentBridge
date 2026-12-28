//! 세션 삭제와 하니스 쪽 대화 데이터 삭제, 뜰 때 복구(spec/03 7.6절, spec/02 2.1절).
//!
//! 하니스 쪽 명령(codex `delete --force <id>`, agy `conversations clean -y <id>`)은 이 파일이 임시 HOME에 쓰는 가짜 스크립트다.
//! 스크립트는 `$HOME/fake-delete`의 줄(`sleep=<초>`, `fail=1`, `noise=1`)을 읽는다. core가 죽은 것은 시험 전용 멈춤 지점
//! (`harness_delete::set_crash_point`)에서 삭제가 손을 놓은 뒤 core를 내리고 같은 HOME으로 다시 띄워 흉내 낸다.

mod common;
mod fake_harness;

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Client, kind};
use ergane_core::adapter::HarnessLocator;
use ergane_core::capture;
use ergane_core::contracts::fake::FakePtyHost;
use ergane_core::contracts::{
    ExitInfo, OutputSubscription, PtyHandle, PtyHost, PtySnapshot, SpawnPlan,
};
use ergane_core::error::CoreError;
use ergane_core::harness::Harness;
use ergane_core::harness_delete::{self, CrashPoint};
use ergane_core::protocol::CloseReason;
use ergane_core::registry::BoxFuture;
use ergane_core::workspace_store::{self, SessionPatch};
use fake_harness::{Rig, RigOptions, until};
use serde_json::{Value, json};

const CODEX: &str = r#"#!/bin/sh
# 가짜 codex: delete --force <id>
[ "$1" = delete ] || exit 64
mode="$(cat "$HOME/fake-delete" 2>/dev/null)"
s="$(printf '%s\n' "$mode" | sed -n 's/^sleep=//p')"
[ -n "$s" ] && sleep "$s"
if printf '%s\n' "$mode" | grep -q '^noise=1'; then head -c 300000 /dev/zero | tr '\000' x >&2; fi
if printf '%s\n' "$mode" | grep -q '^fail=1'; then echo "codex: 지우지 못했다" >&2; exit 1; fi
find "$HOME/.codex/sessions" -name "rollout-*-$3.jsonl" -exec rm -f {} +
echo "Deleted session $3."
"#;

const AGY: &str = r#"#!/bin/sh
# 가짜 agy: conversations clean -y <id>. 실제 agy 1.5.31처럼 대화 파일(.db·옛 형식 .pb)이 없으면 not found로 실패하고,
# 있으면 둘 다와 presence를 지운다(research/01 '하니스 삭제 명령 실측').
[ "$1 $2" = "conversations clean" ] || exit 64
mode="$(cat "$HOME/fake-delete" 2>/dev/null)"
if printf '%s\n' "$mode" | grep -q '^fail=1'; then echo "agy: 지우지 못했다" >&2; exit 1; fi
d="$HOME/.gemini/antigravity-cli"
if [ ! -e "$d/conversations/$4.db" ] && [ ! -e "$d/conversations/$4.pb" ]; then
  echo "Error: conversation \"$4\" not found" >&2; exit 1
fi
rm -f "$d/conversations/$4.db" "$d/conversations/$4.pb" "$d/presence/$4.lock"
echo "Deleted 1 conversation(s)"
"#;

struct DeleteLocator {
    bin: PathBuf,
    home: PathBuf,
}

impl HarnessLocator for DeleteLocator {
    fn resolve(&self, harness: Harness) -> BoxFuture<'static, Option<PathBuf>> {
        let p = self.bin.join(harness.as_str());
        Box::pin(async move { Some(p) })
    }
    fn env(&self) -> BoxFuture<'static, BTreeMap<String, String>> {
        let env = BTreeMap::from([
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
            ("HOME".to_owned(), self.home.to_string_lossy().into_owned()),
        ]);
        Box::pin(async move { env })
    }
}

/// 가짜 하니스 명령을 가리키는 core.
async fn rig_in(home: Option<tempfile::TempDir>) -> Rig {
    rig_with(home, Default::default()).await
}

async fn rig_with(home: Option<tempfile::TempDir>, o: RigOptions) -> Rig {
    let rig = match home {
        Some(h) => Rig::start_in(h, o).await,
        None => Rig::start_with(o).await,
    };
    let bin = rig.home.path().join("fake-bin");
    std::fs::create_dir_all(&bin).unwrap();
    for (name, body) in [("codex", CODEX), ("agy", AGY)] {
        let f = bin.join(name);
        std::fs::write(&f, body).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    harness_delete::set_locator(
        &rig.core,
        Arc::new(DeleteLocator {
            bin,
            home: rig.home.path().to_path_buf(),
        }),
    );
    rig
}

/// core를 내리고 같은 HOME으로 다시 띄운다(뜰 때 `harness_delete::recover`가 돈다).
async fn restart(rig: Rig) -> Rig {
    rig.core.shutdown(CloseReason::Idle).await;
    let Rig { home, .. } = rig;
    rig_in(Some(home)).await
}

fn mode(rig: &Rig, m: &str) {
    std::fs::write(rig.home.path().join("fake-delete"), m).unwrap();
}

async fn set_msid(rig: &Rig, ws: &str, sid: &str, msid: Option<&str>) {
    let patch = SessionPatch {
        model_session_id: Some(msid.map(str::to_owned)),
        ..Default::default()
    };
    workspace_store::update_session(&rig.core, ws, sid, patch)
        .await
        .unwrap();
}

fn put(path: &Path, body: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    path.to_path_buf()
}

/// 하니스 쪽 파일들. 지운 뒤에는 없고, 되돌린 뒤에는 그대로다.
struct Harn {
    files: Vec<PathBuf>,
}

impl Harn {
    fn claude(home: &Path, id: &str) -> Harn {
        let c = home.join(".claude");
        Harn {
            files: vec![
                put(&c.join(format!("projects/-a/{id}.jsonl")), "a"),
                put(&c.join(format!("projects/-a/{id}/sub.jsonl")), "s"),
                put(&c.join(format!("projects/-b/{id}.jsonl")), "b"),
                put(&c.join(format!("session-env/{id}/env")), "e"),
            ],
        }
    }
    fn codex(home: &Path, id: &str) -> Harn {
        Harn {
            files: vec![put(
                &home.join(format!(
                    ".codex/sessions/2026/12/16/rollout-2026-12-16T00-00-00-{id}.jsonl"
                )),
                "r",
            )],
        }
    }
    fn agy(home: &Path, id: &str) -> Harn {
        let d = home.join(".gemini/antigravity-cli");
        Harn {
            files: vec![
                put(&d.join(format!("conversations/{id}.db")), "db"),
                put(
                    &d.join(format!(
                        "brain/{id}/.system_generated/logs/transcript_full.jsonl"
                    )),
                    "t",
                ),
                put(&d.join(format!("annotations/{id}.pbtxt")), "title"),
                put(&d.join(format!("implicit/{id}.pb")), "i"),
            ],
        }
    }
    fn all_present(&self) -> bool {
        self.files.iter().all(|f| f.is_file())
    }
    fn all_gone(&self) -> bool {
        self.files.iter().all(|f| !f.exists())
    }
}

async fn delete(c: &mut Client, sid: &str) -> Result<Value, Value> {
    c.request("session.delete", json!({ "sessionId": sid }))
        .await
}

fn has_session(rig: &Rig, ws: &str, sid: &str) -> bool {
    !rig.session_json(ws, sid).is_null()
}

fn trash(rig: &Rig, sid: &str) -> PathBuf {
    rig.core.paths().trash_session_dir(sid)
}

/// 삭제가 다 된 상태: 하니스 파일·기록·세션 폴더·trash가 없다.
fn assert_deleted(rig: &Rig, ws: &str, sid: &str, h: &Harn) {
    assert!(h.all_gone(), "하니스 쪽 파일이 남았다");
    assert!(!has_session(rig, ws, sid), "세션 기록이 남았다");
    assert!(!rig.core.paths().session_dir(ws, sid).exists());
    assert!(!trash(rig, sid).exists());
}

/// 아무것도 안 지운 상태: 하니스 파일과 기록이 그대로이고 trash가 없다.
fn assert_kept(rig: &Rig, ws: &str, sid: &str, h: &Harn) {
    assert!(h.all_present(), "하니스 쪽 파일이 제자리에 없다");
    assert!(has_session(rig, ws, sid), "세션 기록이 사라졌다");
    assert!(!trash(rig, sid).exists());
}

/// 같은 복구를 한 번 더 돌려도 결과가 같다.
async fn recover_again(rig: &Rig) {
    harness_delete::recover(&rig.core).await.unwrap();
}

// 잡는 결함: 삭제가 claude 기록 일부(다른 프로젝트 폴더의 사본, `<id>/`, `session-env/<id>/`)를 남기거나, 세션 기록·폴더를
// 남기거나, 도는 세션을 끝내지 않거나, 끝내기 전에 `session.closeTab`을 보내지 않거나(탭에 끝난 PTY 화면이 남는다), 화면에
// `session.removed`를 보내지 않는다. 워크스페이스 공용 기록(turns·ir·archive)의
// 그 세션 턴까지 지운다. `modelSessionId`가 null인 옛 claude 기록이면 하니스 파일을 남긴다.
// 그 세션의 첨부 폴더도 지운다.
// 기대값 출처: spec/03 7.6절 표·2·3·7단계·끝 문단, spec/02 2.1절.
#[tokio::test(flavor = "multi_thread")]
async fn claude_delete_removes_all_copies() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
    let h = Harn::claude(rig.home.path(), &sid);
    // 워크스페이스 공용 기록에 들어간 이 세션의 턴과 요약.
    let p = rig.core.paths();
    let turn = format!("{{\"id\":\"claude:1\",\"sessionId\":\"{sid}\"}}\n");
    let shared = [
        put(&p.turns_jsonl(&ws), &turn),
        put(
            &p.ir_json(&ws),
            &format!("{{\"turnIds\":[\"claude:1\"],\"s\":\"{sid}\"}}"),
        ),
        put(&p.archive_dir(&ws).join("snap.json"), &turn),
    ];
    let before: Vec<String> = shared
        .iter()
        .map(|f| std::fs::read_to_string(f).unwrap())
        .collect();
    let attachment = put(&p.attachments_dir().join(&sid).join("a.png"), "x");
    let reply = delete(&mut host, &sid).await.unwrap();
    assert_eq!(reply, json!({ "receipts": [] }), "서브가 없으면 빈 목록");
    assert_deleted(&rig, &ws, &sid, &h);
    let after: Vec<String> = shared
        .iter()
        .map(|f| std::fs::read_to_string(f).unwrap())
        .collect();
    assert_eq!(
        before, after,
        "워크스페이스 대화 기록·요약의 그 세션 턴은 남는다"
    );
    assert!(rig.pty.last().fake().was_terminated(), "도는 세션을 끝낸다");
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
    let ev = host
        .next_event_named("session.removed", Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(ev["params"]["sessionId"], sid.as_str());
    assert!(
        !attachment.parent().unwrap().exists(),
        "그 세션의 첨부 폴더를 지운다"
    );
    assert!(
        host.next_event_named("attachments.changed", Duration::from_secs(5))
            .await
            .is_some(),
        "열린 첨부 화면이 지운 첨부를 빼게 알린다"
    );
    assert_eq!(
        kind(&delete(&mut host, &sid).await.unwrap_err()),
        "not-found"
    );

    // 옛 TS 기록: claude 세션의 `modelSessionId`가 null이면 `sessionId`가 하니스 세션 id다(spec/03 7.6절 2단계).
    let (old, _) = rig.create(&mut host, "claude", json!({})).await;
    set_msid(&rig, &ws, &old, None).await;
    let h = Harn::claude(rig.home.path(), &old);
    delete(&mut host, &old).await.unwrap();
    assert_deleted(&rig, &ws, &old, &h);
}

// 잡는 결함: 지울 파일 중 하나가 심링크(하니스 폴더 밖을 가리킴)인데 그대로 옮기거나 일부를 옮긴 채 끝난다. 옮기다 실패하면
// 앞서 옮긴 것을 되돌리지 않는다. 명령이 실패하면(대화가 남음) 옮긴 agy 파일을 되돌리지 않거나 세션 기록을 지운다.
// `modelSessionId`가 없는 세션(캡처 전)은 하니스 쪽 없이 지워져야 한다.
// 기대값 출처: spec/03 7.6절 2·4·5단계와 '`failed`로 끝난 경우'.
#[tokio::test(flavor = "multi_thread")]
async fn failures_change_nothing() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;

    // 경로 검사 실패: 심링크.
    let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
    let h = Harn::claude(rig.home.path(), &sid);
    let outside = put(&rig.home.path().join("outside.jsonl"), "o");
    let link = rig
        .home
        .path()
        .join(format!(".claude/projects/-c/{sid}.jsonl"));
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let e = delete(&mut host, &sid).await.unwrap_err();
    assert_eq!(kind(&e), "failed");
    assert_kept(&rig, &ws, &sid, &h);
    assert!(link.is_symlink() && outside.is_file());
    std::fs::remove_file(&link).unwrap();

    // 이동 실패: 둘째 폴더를 읽기 전용으로. 첫 폴더에서 옮긴 것이 되돌아온다.
    let ro = rig.home.path().join(".claude/projects/-b");
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
    let e = delete(&mut host, &sid).await.unwrap_err();
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(kind(&e), "failed");
    assert_kept(&rig, &ws, &sid, &h);

    // 명령 실패: agy 파일을 옮긴 뒤 명령이 대화를 못 지웠다.
    let (asid, _) = rig.create(&mut host, "agy", json!({})).await;
    let id = "agy-conv-1";
    set_msid(&rig, &ws, &asid, Some(id)).await;
    let a = Harn::agy(rig.home.path(), id);
    mode(&rig, "fail=1");
    let e = delete(&mut host, &asid).await.unwrap_err();
    assert_eq!(
        (kind(&e), e["message"].as_str().unwrap()),
        ("failed", "agy: 지우지 못했다")
    );
    assert_kept(&rig, &ws, &asid, &a);
    assert!(
        rig.session_json(&ws, &asid)["closedAt"].is_string(),
        "3단계에서 끝낸 세션은 닫힌 채 남는다"
    );

    // `modelSessionId`가 없는 codex 세션: 명령 없이 지운다.
    mode(&rig, "fail=1");
    let (csid, _) = rig.create(&mut host, "codex", json!({})).await;
    assert!(rig.session_json(&ws, &csid)["modelSessionId"].is_null());
    delete(&mut host, &csid).await.unwrap();
    assert!(!has_session(&rig, &ws, &csid) && !trash(&rig, &csid).exists());
}

// 잡는 결함: agy 대화를 다른 프로세스가 쓰는데 지우거나, 이 core가 돌리는 agy 세션을 '다른 곳에서 쓰는 중'으로 오인해
// 거절하거나(1단계 검사는 그 세션을 끝낸 뒤로 미룬다), 거절 뒤 무언가 바뀐다.
// 기대값 출처: spec/03 7.6절 1단계(메인 결정, 2026-12-16).
#[tokio::test(flavor = "multi_thread")]
async fn agy_presence_lock_is_busy() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "agy", json!({})).await;
    let id = "agy-conv-2";
    set_msid(&rig, &ws, &sid, Some(id)).await;
    let a = Harn::agy(rig.home.path(), id);
    let lock = put(
        &rig.home
            .path()
            .join(format!(".gemini/antigravity-cli/presence/{id}.lock")),
        "",
    );

    // 이 core가 돌리는 세션인데 다른 프로세스가 잠금을 쥐었다: 세션을 끝낸 뒤 busy.
    let holder = std::fs::File::open(&lock).unwrap();
    rustix::fs::flock(&holder, rustix::fs::FlockOperation::LockExclusive).unwrap();
    let e = delete(&mut host, &sid).await.unwrap_err();
    assert_eq!(
        (kind(&e), e["message"].as_str().unwrap()),
        ("busy", "이 대화를 agy가 다른 곳에서 쓰고 있다")
    );
    assert_kept(&rig, &ws, &sid, &a);
    assert!(rig.session_json(&ws, &sid)["closedAt"].is_string());
    // 끝난 세션: 1단계에서 바로 busy.
    let e = delete(&mut host, &sid).await.unwrap_err();
    assert_eq!(kind(&e), "busy");
    drop(holder);
    delete(&mut host, &sid).await.unwrap();
    assert_deleted(&rig, &ws, &sid, &a);

    // 잠금 파일이 있어도 아무도 쥐지 않았으면 도는 세션을 지운다.
    let (sid2, _) = rig.create(&mut host, "agy", json!({})).await;
    let id2 = "agy-conv-3";
    set_msid(&rig, &ws, &sid2, Some(id2)).await;
    let a2 = Harn::agy(rig.home.path(), id2);
    put(
        &rig.home
            .path()
            .join(format!(".gemini/antigravity-cli/presence/{id2}.lock")),
        "",
    );
    delete(&mut host, &sid2).await.unwrap();
    assert_deleted(&rig, &ws, &sid2, &a2);
}

fn git(dir: &Path, args: &[&str]) {
    let s = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(s.status.success(), "{}", String::from_utf8_lossy(&s.stderr));
}

// 잡는 결함: 메인을 지울 때 그 서브를 정리하지 않아 서브 PTY·worktree·브랜치가 남거나, 서브 기록만 남거나,
// 지운 격리 서브의 영수증을 답에 싣지 않아 화면이 무엇이 사라졌는지 알리지 못한다.
// 기대값 출처: spec/03 7.6절 7단계, spec/02 4.13절 '정리 시점'.
#[tokio::test(flavor = "multi_thread")]
async fn main_delete_cleans_subs() {
    let rig = rig_in(None).await;
    for a in [
        vec!["init", "-q", "-b", "main"],
        vec!["config", "user.email", "t@t"],
        vec!["config", "user.name", "t"],
        vec!["config", "commit.gpgsign", "false"],
        vec!["commit", "-q", "--allow-empty", "-m", "init"],
    ] {
        git(&rig.proj, &a);
    }
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    let mut c = Client::connect(&rig.sock()).await;
    c.hello_cli(&rig.core.paths().workspace_dir(&ws), &main)
        .await
        .unwrap();
    let r = c
        .request(
            "cli.run",
            json!({ "argv": ["agent", "start", "--title", "t", "--prompt", "p", "--isolate"] }),
        )
        .await
        .unwrap();
    assert_eq!(r["exitCode"], 0, "{r}");
    let sub_pty = rig.pty.last();
    let tree = rig.core.paths().tree_dir(&ws, "golden-gate");
    assert!(tree.is_dir());
    let sub = rig.workspace_json(&ws)["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["agentName"] == "golden-gate")
        .unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();

    let reply = delete(&mut host, &main).await.unwrap();
    let receipts = reply["receipts"].as_array().expect("receipts 배열");
    assert_eq!(receipts.len(), 1, "{reply}");
    assert_eq!(receipts[0]["name"], "golden-gate");
    assert_eq!(receipts[0]["isolated"], true);
    assert_eq!(receipts[0]["ok"], true);
    let text = receipts[0]["text"].as_str().unwrap();
    assert!(
        text.contains("golden-gate을 정리했다") && text.contains("ergane/golden-gate"),
        "{text}"
    );
    assert!(sub_pty.fake().was_terminated(), "서브 PTY를 끝낸다");
    assert!(!tree.exists(), "서브 worktree를 지운다");
    let out = std::process::Command::new("git")
        .args(["branch", "--list", "ergane/*"])
        .current_dir(&rig.proj)
        .output()
        .unwrap();
    assert!(out.stdout.is_empty(), "서브 브랜치를 지운다");
    assert!(!has_session(&rig, &ws, &main) && !has_session(&rig, &ws, &sub));
    assert!(!rig.core.paths().session_dir(&ws, &sub).exists());
}

// 잡는 결함: 메인을 지울 때 오케스트레이터만 정리하고 그 아래 서브의 프로세스와 기록을 남긴다(`agent close`와 다른 길이다).
// 기대값 출처: spec/02 2.1·4.13절.
#[tokio::test(flavor = "multi_thread")]
async fn deleting_main_cleans_two_levels() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    let mut parent = main.clone();
    for extra in [&["--orchestrator"][..], &[]] {
        let mut c = Client::connect(&rig.sock()).await;
        c.hello_cli(&rig.core.paths().workspace_dir(&ws), &parent)
            .await
            .unwrap();
        let argv = [&["agent", "start", "--title", "t", "--prompt", "p"], extra].concat();
        let r = c.request("cli.run", json!({ "argv": argv })).await.unwrap();
        assert_eq!(r["exitCode"], 0, "{r}");
        parent = rig.workspace_json(&ws)["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["parentSessionId"] == parent.as_str())
            .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_owned();
    }
    let worker = rig.pty.last();
    let reply = delete(&mut host, &main).await.unwrap();
    assert_eq!(reply["receipts"].as_array().unwrap().len(), 2, "{reply}");
    assert!(worker.fake().was_terminated());
    assert_eq!(rig.workspace_json(&ws)["sessions"], json!([]));
}

async fn coordinator(host: &mut Client, on: bool) {
    host.request(
        "settings.set",
        json!({ "patch": { "experimental.coordinator": on } }),
    )
    .await
    .unwrap();
}

// 잡는 결함: 고정된 세션이 삭제되거나, 고정 때문에 프로젝트를 지울 수 없다. 서브가 자기를 고정한다. 다시 고정하면 시각이 바뀌어
// 목록의 자리가 옮겨진다. 실험 기능을 껐는데 고정이 되거나 남고, 화면이 그것을 모른다.
// 기대값 출처: spec/02 2.2절.
#[tokio::test(flavor = "multi_thread")]
async fn pinned_session_is_kept_until_unpinned() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;
    let (first, _) = rig
        .create(&mut host, "claude", json!({ "title": "코디" }))
        .await;
    let (second, _) = rig.create(&mut host, "codex", json!({})).await;
    let run = async |sid: &str, argv: &[&str]| {
        let mut c = Client::connect(&rig.sock()).await;
        c.hello_cli(&rig.core.paths().workspace_dir(&ws), sid)
            .await
            .unwrap();
        let r = c.request("cli.run", json!({ "argv": argv })).await.unwrap();
        format!(
            "{}{}",
            r["stdout"].as_str().unwrap(),
            r["stderr"].as_str().unwrap()
        )
    };
    let pin = ["session", "pin"];
    assert_eq!(
        run(&first, &pin).await,
        "ergane: 실험 기능 '코디네이터'가 꺼져 있어 고정할 수 없다. 사용자가 설정에서 켠다.\n"
    );
    assert!(rig.session_json(&ws, &first)["pinnedAt"].is_null());
    coordinator(&mut host, true).await;
    assert_eq!(run(&first, &pin).await, "이 세션을 고정했다.\n");
    let at = rig.session_json(&ws, &first)["pinnedAt"].clone();
    assert!(at.is_string());
    assert_eq!(run(&first, &pin).await, "이 세션은 이미 고정돼 있다.\n");
    assert_eq!(rig.session_json(&ws, &first)["pinnedAt"], at);
    assert_eq!(
        run(&second, &pin).await,
        "이 세션을 고정했다.\n고정된 다른 세션: 코디\n"
    );
    run(&first, &["agent", "start", "--title", "t", "--prompt", "p"]).await;
    let sub = rig.workspace_json(&ws)["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["parentSessionId"] == first.as_str())
        .unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        run(&sub, &pin).await,
        "ergane: 서브 세션은 고정할 수 없다.\n"
    );

    let e = delete(&mut host, &first).await.unwrap_err();
    assert_eq!(
        e["message"],
        "고정된 세션은 지울 수 없다. 고정을 먼저 푼다."
    );
    assert!(has_session(&rig, &ws, &first) && has_session(&rig, &ws, &sub));
    host.request(
        "session.setPinned",
        json!({ "sessionId": first, "pinned": false }),
    )
    .await
    .unwrap();
    delete(&mut host, &first).await.unwrap();
    assert!(!has_session(&rig, &ws, &first));

    // 끄면 고정하지 않은 것과 같고, 고정한 기록은 남는다.
    let listed = async |host: &mut Client| {
        let r = host
            .request("session.list", json!({ "workspaceId": ws }))
            .await
            .unwrap();
        let mine = r
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["sessionId"] == second.as_str());
        mine.unwrap()["pinnedAt"].clone()
    };
    let at = listed(&mut host).await;
    assert!(at.is_string());
    let (mut screen, _) = rig.host(true).await;
    coordinator(&mut host, false).await;
    screen
        .next_event_named("sessions.changed", Duration::from_secs(2))
        .await
        .expect("화면이 목록을 다시 받아야 한다");
    drop(screen);
    assert!(listed(&mut host).await.is_null());
    coordinator(&mut host, true).await;
    assert_eq!(listed(&mut host).await, at);
    coordinator(&mut host, false).await;
    delete(&mut host, &second).await.unwrap();
    coordinator(&mut host, true).await;

    let (third, _) = rig.create(&mut host, "codex", json!({})).await;
    run(&third, &pin).await;
    host.request("workspace.delete", json!({ "workspaceId": ws }))
        .await
        .unwrap();
    assert!(!rig.core.paths().workspace_dir(&ws).exists());
}

/// 삭제를 `at`에서 멈추게 하고 core를 다시 띄운다.
async fn crash_then_restart(rig: Rig, host: &mut Client, sid: &str, at: CrashPoint) -> Rig {
    harness_delete::set_crash_point(&rig.core, Some(at));
    let e = delete(host, sid).await.unwrap_err();
    assert!(e["message"].as_str().unwrap().contains("시험 멈춤"), "{e}");
    restart(rig).await
}

// 잡는 결함: core가 삭제 4~7단계 사이에서 죽은 뒤 다시 뜰 때, 하니스 쪽과 Ergane 쪽 중 한쪽만 지워진 상태로 남거나
// (옮긴 파일을 되돌리지 않음, committed인데 기록을 안 지움, 기록을 쓰다 죽은 빈 trash를 남김), 같은 복구를 다시 돌리면
// 결과가 달라진다. `modelSessionId`가 null인 옛 claude 기록이면 하니스 파일을 남긴다.
// 기대값 출처: spec/03 7.6절 2단계·'뜰 때' 규칙.
#[tokio::test(flavor = "multi_thread")]
async fn crash_between_steps_recovers_claude() {
    let cases = [
        (CrashPoint::BeforeRecord, false),
        (CrashPoint::AfterRecord, false),
        (CrashPoint::AfterFirstMove, false),
        (CrashPoint::AfterMoves, false),
        (CrashPoint::AfterCommit, true),
        (CrashPoint::AfterSubCleanup, true),
        (CrashPoint::AfterMetaDelete, true),
    ];
    for (at, deleted) in cases {
        let rig = rig_in(None).await;
        let (mut host, ws) = rig.host(true).await;
        let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
        // 옛 기록(null)으로: 복구도 `sessionId`를 하니스 세션 id로 적은 delete.json을 따라야 한다.
        set_msid(&rig, &ws, &sid, None).await;
        let h = Harn::claude(rig.home.path(), &sid);
        let rig = crash_then_restart(rig, &mut host, &sid, at).await;
        for _ in 0..2 {
            if deleted {
                assert_deleted(&rig, &ws, &sid, &h);
            } else {
                assert_kept(&rig, &ws, &sid, &h);
            }
            recover_again(&rig).await;
        }
        assert!(rig.core.readonly_reason().is_none(), "{at:?}");
    }
}

// 잡는 결함: 하니스 명령(되돌릴 수 없는 단계) 앞뒤에서 죽은 뒤의 판정이 틀린다 — 명령이 아직 도는데 기다리지 않고 판정해
// 대화가 지워졌는데 기록을 되살리거나, 명령이 실패해 대화가 남았는데 기록을 지우거나, 명령이 대화를 지운 뒤(committed 전)
// 죽었는데 마저 하지 않는다.
// 기대값 출처: spec/03 7.6절 5단계와 '뜰 때' 규칙.
#[tokio::test(flavor = "multi_thread")]
async fn crash_around_command_recovers() {
    // codex: 명령이 도는 중에 죽음 → 다시 뜬 core가 끝나기를 기다린 뒤 대화가 없어졌으니 마저 지운다.
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "codex", json!({})).await;
    let id = "019b0000-0000-7000-8000-000000000001";
    set_msid(&rig, &ws, &sid, Some(id)).await;
    let h = Harn::codex(rig.home.path(), id);
    mode(&rig, "sleep=1");
    let rig = crash_then_restart(rig, &mut host, &sid, CrashPoint::CommandRunning).await;
    assert_deleted(&rig, &ws, &sid, &h);
    recover_again(&rig).await;
    assert_deleted(&rig, &ws, &sid, &h);

    // codex: 도는 명령이 결국 실패 → 대화가 남았으니 세션을 그대로 둔다.
    let (mut host, _) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "codex", json!({})).await;
    let id = "019b0000-0000-7000-8000-000000000002";
    set_msid(&rig, &ws, &sid, Some(id)).await;
    let h = Harn::codex(rig.home.path(), id);
    mode(&rig, "sleep=1\nfail=1");
    let rig = crash_then_restart(rig, &mut host, &sid, CrashPoint::CommandRunning).await;
    assert_kept(&rig, &ws, &sid, &h);
    recover_again(&rig).await;
    assert_kept(&rig, &ws, &sid, &h);

    // agy: 옮긴 뒤 명령 전에 죽음 → 옮긴 것을 되돌린다.
    mode(&rig, "");
    let (mut host, _) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "agy", json!({})).await;
    let id = "agy-conv-4";
    set_msid(&rig, &ws, &sid, Some(id)).await;
    let a = Harn::agy(rig.home.path(), id);
    let rig = crash_then_restart(rig, &mut host, &sid, CrashPoint::AfterMoves).await;
    assert_kept(&rig, &ws, &sid, &a);

    // agy: 명령이 대화를 지운 뒤 committed 전에 죽음 → 마저 지운다.
    let (mut host, _) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "agy", json!({})).await;
    let id = "agy-conv-5";
    set_msid(&rig, &ws, &sid, Some(id)).await;
    let a = Harn::agy(rig.home.path(), id);
    let rig = crash_then_restart(rig, &mut host, &sid, CrashPoint::AfterCommand).await;
    assert_deleted(&rig, &ws, &sid, &a);
    recover_again(&rig).await;
    assert_deleted(&rig, &ws, &sid, &a);
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn chmod(p: &Path, mode: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn read_record(rig: &Rig, sid: &str) -> Value {
    serde_json::from_slice(&std::fs::read(rig.core.paths().trash_delete_json(sid)).unwrap())
        .unwrap()
}

fn write_record(rig: &Rig, sid: &str, v: &Value) {
    std::fs::write(rig.core.paths().trash_delete_json(sid), v.to_string()).unwrap();
}

// 잡는 결함: 명령을 띄운 뒤 pid를 적기 전에 core가 죽으면, 다시 뜬 core가 기다리지 않고 '대화가 남았다'로 판정해 되돌리고,
// 그 뒤 명령이 대화를 지워 하니스 쪽만 지워진다.
// 기대값 출처: 배치 4 검토 C1 판정 — pid 없이 시작함이면 시작 시각부터 명령 시한(60초)이 지날 때까지 기다린 뒤 판정한다.
#[tokio::test(flavor = "multi_thread")]
async fn crash_before_pid_waits_for_command() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "codex", json!({})).await;
    let id = "019b0000-0000-7000-8000-000000000003";
    set_msid(&rig, &ws, &sid, Some(id)).await;
    let h = Harn::codex(rig.home.path(), id);
    mode(&rig, "sleep=1");
    harness_delete::set_crash_point(&rig.core, Some(CrashPoint::CommandSpawned));
    delete(&mut host, &sid).await.unwrap_err();
    let mut rec = read_record(&rig, &sid);
    assert!(rec["command"]["pid"].is_null(), "{rec}");
    // 시작한 지 58초가 지난 것으로 적어 복구가 2초 남짓만 기다리게 한다(명령은 1초 뒤 대화를 지운다).
    rec["command"]["startedAt"] = json!(now_ms() - 58_000);
    write_record(&rig, &sid, &rec);
    let rig = restart(rig).await;
    assert_deleted(&rig, &ws, &sid, &h);
}

// 잡는 결함: 옮기던 중 죽은 뒤 원래 자리에 같은 이름이 새로 생기면, 복구가 되돌리기를 건너뛰고 trash를 지워 옮겨 둔 원본을
// 잃는다.
// 기대값 출처: 배치 4 검토 C2 판정 — 복원할 자리에 무언가 있으면 휴지통과 기록을 남기고 복구 실패(읽기 전용).
#[tokio::test(flavor = "multi_thread")]
async fn restore_conflict_keeps_trash() {
    let rig = rig_in(None).await;
    let (mut host, _ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
    let h = Harn::claude(rig.home.path(), &sid);
    let rig = crash_then_restart_with(rig, &mut host, &sid, CrashPoint::AfterFirstMove, |_| {
        std::fs::write(&h.files[0], "새 내용").unwrap();
    })
    .await;
    assert!(rig.core.readonly_reason().is_some(), "복구 실패로 뜬다");
    let parked = trash(&rig, &sid).join(format!("files/0-{sid}.jsonl"));
    assert_eq!(std::fs::read_to_string(parked).unwrap(), "a");
    assert_eq!(std::fs::read_to_string(&h.files[0]).unwrap(), "새 내용");
}

// 잡는 결함: 복구가 `delete.json`의 moves를 검사 없이 옮겨, 기록이 틀리거나 망가지면 하니스 폴더 밖 사용자 파일을 옮긴다
// (`to`가 그 세션의 trash 밖, `from`이 하니스 폴더 밖, `from`이 하니스 폴더 안이지만 4단계가 옮기는 자리가 아님).
// 기대값 출처: 배치 4 검토 C2 판정, spec/03 7.6절 4단계 목록.
#[tokio::test(flavor = "multi_thread")]
async fn recovery_refuses_moves_outside() {
    let mut rig = rig_in(None).await;
    for bad in ["to", "from", "place"] {
        let (mut host, ws) = rig.host(true).await;
        let harness = if bad == "place" { "agy" } else { "claude" };
        let (sid, _) = rig.create(&mut host, harness, json!({})).await;
        let id = format!("agy-{sid}");
        if bad == "place" {
            set_msid(&rig, &ws, &sid, Some(&id)).await;
        }
        let home = rig.home.path().to_path_buf();
        let precious = put(&home.join(format!("precious-{bad}.txt")), "내 파일");
        let parked = trash(&rig, &sid).join("files/0-x");
        let inside = home.join(format!(".claude/projects/-z/{sid}.jsonl"));
        let outside = home.join(format!("outside/{sid}.jsonl"));
        // 하니스 폴더 안이고 이름도 그 대화지만 우리가 옮기는 자리가 아니다(대화 파일은 clean이 지운다).
        let not_ours = home.join(format!(".gemini/antigravity-cli/conversations/{id}.pb"));
        rig = crash_then_restart_with(rig, &mut host, &sid, CrashPoint::AfterRecord, |rig| {
            let mut rec = read_record(rig, &sid);
            rec["moves"] = match bad {
                "to" => json!([{ "from": inside, "to": precious }]),
                "from" => {
                    put(&parked, "옮겨 둔 것");
                    json!([{ "from": outside, "to": parked }])
                }
                _ => {
                    put(&parked, "옮겨 둔 것");
                    json!([{ "from": not_ours, "to": parked }])
                }
            };
            write_record(rig, &sid, &rec);
        })
        .await;
        assert!(rig.core.readonly_reason().is_some(), "{bad}");
        assert!(
            precious.is_file() && !inside.exists() && !outside.exists() && !not_ours.exists(),
            "{bad}"
        );
        std::fs::remove_dir_all(trash(&rig, &sid)).unwrap();
        rig = restart(rig).await;
    }
}

// 잡는 결함: 하니스 쪽 폴더를 읽지 못한 것(권한·입출력 오류)을 '없음'으로 여겨, claude 기록을 못 찾은 채 Ergane 쪽만
// 지우거나, codex rollout이 남았는데 지워졌다고 판정하거나, `trash/`를 못 읽었는데 복구를 성공으로 끝낸다.
// 기대값 출처: 배치 4 검토 I1 판정 — NotFound만 없음, 나머지 오류는 삭제 실패(아무것도 안 바뀜)·복구 실패.
#[tokio::test(flavor = "multi_thread")]
async fn unreadable_harness_dirs_are_errors() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;

    // claude: 프로젝트 폴더 목록을 못 읽는다.
    let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
    let h = Harn::claude(rig.home.path(), &sid);
    let projects = rig.home.path().join(".claude/projects");
    chmod(&projects, 0o000);
    let e = delete(&mut host, &sid).await;
    chmod(&projects, 0o755);
    assert_eq!(kind(&e.unwrap_err()), "failed");
    assert_kept(&rig, &ws, &sid, &h);

    // codex: 명령 뒤 rollout 폴더를 못 읽는다 → 판정하지 않고 다음에 뜰 때 다시 본다.
    let (csid, _) = rig.create(&mut host, "codex", json!({})).await;
    let id = "019b0000-0000-7000-8000-000000000004";
    set_msid(&rig, &ws, &csid, Some(id)).await;
    let c = Harn::codex(rig.home.path(), id);
    let month = rig.home.path().join(".codex/sessions/2026/12");
    chmod(&month, 0o000);
    let e = delete(&mut host, &csid).await;
    chmod(&month, 0o755);
    assert!(e.is_err(), "rollout을 못 읽었는데 지웠다고 본다");
    assert!(has_session(&rig, &ws, &csid) && c.all_present());
    let rig = restart(rig).await;
    assert_kept(&rig, &ws, &csid, &c);
    assert!(rig.core.readonly_reason().is_none());

    // trash/를 못 읽으면 복구 실패.
    let (mut host, _) = rig.host(true).await;
    let (tsid, _) = rig.create(&mut host, "claude", json!({})).await;
    Harn::claude(rig.home.path(), &tsid);
    let trash_dir = rig.core.paths().trash_dir();
    let rig = crash_then_restart_with(rig, &mut host, &tsid, CrashPoint::AfterMoves, |_| {
        chmod(&trash_dir, 0o000);
    })
    .await;
    chmod(&trash_dir, 0o755);
    assert!(rig.core.readonly_reason().is_some());
}

// 잡는 결함: 하이픈으로 시작하는 하니스 id(`-rf` 따위)를 하니스 명령에 그대로 넘겨 옵션으로 읽히게 한다.
// 기대값 출처: 배치 4 검토 minor 판정.
#[tokio::test(flavor = "multi_thread")]
async fn hyphen_led_harness_id_is_refused() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "codex", json!({})).await;
    set_msid(&rig, &ws, &sid, Some("-rf")).await;
    let c = Harn::codex(rig.home.path(), "-rf");
    assert_eq!(kind(&delete(&mut host, &sid).await.unwrap_err()), "failed");
    assert_kept(&rig, &ws, &sid, &c);
}

// 잡는 결함: 하니스 명령의 표준 오류를 64KiB까지만 읽고 멈춰, 말이 많은 명령이 파이프에 막혀 시한에 걸리고 삭제가 실패한다.
// 기대값 출처: 배치 4 검토 minor 판정.
#[tokio::test(flavor = "multi_thread")]
async fn verbose_command_still_finishes() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "codex", json!({})).await;
    let id = "019b0000-0000-7000-8000-000000000005";
    set_msid(&rig, &ws, &sid, Some(id)).await;
    let c = Harn::codex(rig.home.path(), id);
    mode(&rig, "noise=1");
    tokio::time::timeout(Duration::from_secs(20), delete(&mut host, &sid))
        .await
        .expect("명령이 시한 전에 끝난다")
        .unwrap();
    assert_deleted(&rig, &ws, &sid, &c);
}

fn init_git(dir: &Path) {
    for a in [
        vec!["init", "-q", "-b", "main"],
        vec!["config", "user.email", "t@t"],
        vec!["config", "user.name", "t"],
        vec!["config", "commit.gpgsign", "false"],
        vec!["commit", "-q", "--allow-empty", "-m", "init"],
    ] {
        git(dir, &a);
    }
}

async fn start_isolated_sub(rig: &Rig, ws: &str, main: &str) -> String {
    let mut c = Client::connect(&rig.sock()).await;
    c.hello_cli(&rig.core.paths().workspace_dir(ws), main)
        .await
        .unwrap();
    let r = c
        .request(
            "cli.run",
            json!({ "argv": ["agent", "start", "--title", "t", "--prompt", "p", "--isolate"] }),
        )
        .await
        .unwrap();
    assert_eq!(r["exitCode"], 0, "{r}");
    rig.workspace_json(ws)["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["agentName"] == "golden-gate")
        .unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_owned()
}

// 잡는 결함: 메인을 지울 때 서브 정리가 실패해도 계속 가서 메인·서브 기록을 지워, 브랜치가 기록 없이 남고 다시 정리할 길이
// 없어진다.
// 기대값 출처: 배치 4 검토 I5 판정 — 서브 정리가 실패하면 거기서 멈추고 기록·trash를 남겨 다음 복구가 잇는다.
#[tokio::test(flavor = "multi_thread")]
async fn sub_cleanup_failure_stops_delete() {
    let rig = rig_in(None).await;
    init_git(&rig.proj);
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    let sub = start_isolated_sub(&rig, &ws, &main).await;
    // 브랜치 ref를 잠가 브랜치 삭제 단계가 실패하게 한다.
    let lock = put(
        &rig.proj.join(".git/refs/heads/ergane/golden-gate.lock"),
        "",
    );
    assert!(delete(&mut host, &main).await.is_err());
    assert!(has_session(&rig, &ws, &main) && trash(&rig, &main).exists());
    assert!(rig.session_json(&ws, &sub)["cleanedAt"].is_null());
    std::fs::remove_file(lock).unwrap();
    let rig = restart(rig).await;
    assert!(!has_session(&rig, &ws, &main) && !has_session(&rig, &ws, &sub));
    assert!(!trash(&rig, &main).exists());
    let out = std::process::Command::new("git")
        .args(["branch", "--list", "ergane/*"])
        .current_dir(&rig.proj)
        .output()
        .unwrap();
    assert!(out.stdout.is_empty());
}

// 잡는 결함: 7단계가 세션 기록을 먼저 지우고 세션 폴더 삭제 오류를 버려, 기록 없는 세션 폴더가 남은 채 삭제가 성공한다.
// 뜰 때 committed 기록의 7단계가 실패하면 core를 읽기 전용으로 띄우거나 trash를 지워 다시 할 길을 잃는다.
// 기대값 출처: 배치 4 검토 I5 판정 — 세션 폴더를 먼저 지우고 기록은 그 뒤, 폴더 삭제 오류는 실패. spec/03 2.3절 첫 줄,
// 7.6절 '뜰 때' 첫 항목.
#[tokio::test(flavor = "multi_thread")]
async fn session_dir_failure_keeps_record() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
    // 끝난 세션이라 3단계(세션 끝내기)가 이 폴더에 쓰지 않는다.
    rig.core
        .session_lifecycle()
        .close(rig.core.clone(), sid.clone())
        .await
        .unwrap();
    let dir = rig.core.paths().session_dir(&ws, &sid);
    put(&dir.join("keep"), "x");
    chmod(&dir, 0o555);
    let e = delete(&mut host, &sid).await;
    assert!(e.is_err());
    assert!(has_session(&rig, &ws, &sid) && trash(&rig, &sid).exists());
    // 뜰 때 committed 기록의 7단계가 또 실패해도 읽기 전용이 아니다. trash를 남겨 다음에 뜰 때 다시 한다(spec/03 2.3·7.6절).
    let rig = restart(rig).await;
    assert!(
        rig.core.readonly_reason().is_none(),
        "{:?}",
        rig.core.readonly_reason()
    );
    assert!(has_session(&rig, &ws, &sid) && trash(&rig, &sid).exists());
    chmod(&dir, 0o755);
    let rig = restart(rig).await;
    assert!(!has_session(&rig, &ws, &sid) && !dir.exists() && !trash(&rig, &sid).exists());
}

/// 삭제를 `at`에서 멈추게 하고, core가 꺼진 사이의 일(`between`)을 한 뒤 다시 띄운다.
async fn crash_then_restart_with(
    rig: Rig,
    host: &mut Client,
    sid: &str,
    at: CrashPoint,
    between: impl FnOnce(&Rig),
) -> Rig {
    harness_delete::set_crash_point(&rig.core, Some(at));
    let e = delete(host, sid).await.unwrap_err();
    assert!(e["message"].as_str().unwrap().contains("시험 멈춤"), "{e}");
    rig.core.shutdown(CloseReason::Idle).await;
    between(&rig);
    let Rig { home, .. } = rig;
    rig_in(Some(home)).await
}

// 잡는 결함: 옛 형식 agy 대화(`conversations/<id>.pb`)를 우리가 먼저 옮겨, agy `clean`이 대화를 못 찾아 실패하고 요약 행·
// 색인·presence가 남는데 잔존 확인은 성공으로 본다. `clean`이 실패해 `.pb`가 남았는데 성공으로 본다.
// 기대값 출처: spec/03 7.6절 agy 행(대화 파일은 옮기지 않고 clean이 지운다)·5단계 잔존 확인, research/01 '하니스 삭제 명령
// 실측'(agy 1.5.31).
#[tokio::test(flavor = "multi_thread")]
async fn agy_legacy_pb_conversation() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;
    let d = rig.home.path().join(".gemini/antigravity-cli");
    let pb_only = |id: &str| {
        let mut a = Harn::agy(rig.home.path(), id);
        std::fs::remove_file(d.join(format!("conversations/{id}.db"))).unwrap();
        a.files.retain(|f| f.extension().is_none_or(|e| e != "db"));
        let pb = put(&d.join(format!("conversations/{id}.pb")), "pb");
        (a, pb)
    };

    // `.pb`만 있는 세션: clean이 `.pb`와 presence를 지우고 성공한다.
    let (sid, _) = rig.create(&mut host, "agy", json!({})).await;
    let id = "agy-legacy-1";
    set_msid(&rig, &ws, &sid, Some(id)).await;
    let (mut a, pb) = pb_only(id);
    a.files.push(pb);
    let presence = put(&d.join(format!("presence/{id}.lock")), "");
    delete(&mut host, &sid).await.unwrap();
    assert_deleted(&rig, &ws, &sid, &a);
    assert!(!presence.exists(), "clean이 돌았다(presence까지 지웠다)");

    // clean이 실패해 `.pb`가 남는다: 되돌리고 failed.
    let (sid, _) = rig.create(&mut host, "agy", json!({})).await;
    let id = "agy-legacy-2";
    set_msid(&rig, &ws, &sid, Some(id)).await;
    let (a, pb) = pb_only(id);
    mode(&rig, "fail=1");
    let e = delete(&mut host, &sid).await.unwrap_err();
    assert_eq!(kind(&e), "failed", "{e}");
    assert!(pb.is_file(), ".pb가 남았다");
    assert_kept(&rig, &ws, &sid, &a);
}

/// 끝낼 때 하니스가 파일을 새로 쓰는 PTY(claude가 끝나며 `<id>/` 아래를 쓰는 것을 흉내 낸다).
#[derive(Default)]
struct WritesOnExit {
    inner: FakePtyHost,
    files: Arc<Mutex<Vec<PathBuf>>>,
}

struct ExitHandle {
    inner: Arc<dyn PtyHandle>,
    files: Arc<Mutex<Vec<PathBuf>>>,
}

impl PtyHost for WritesOnExit {
    fn spawn(&self, plan: SpawnPlan) -> Result<Arc<dyn PtyHandle>, CoreError> {
        Ok(Arc::new(ExitHandle {
            inner: self.inner.spawn(plan)?,
            files: self.files.clone(),
        }))
    }
    fn screen_text_from_replay(&self, dir: &Path) -> Result<String, CoreError> {
        self.inner.screen_text_from_replay(dir)
    }
}

impl PtyHandle for ExitHandle {
    fn pid(&self) -> u32 {
        self.inner.pid()
    }
    fn write(&self, data: &[u8]) -> Result<(), CoreError> {
        self.inner.write(data)
    }
    fn resize(&self, cols: u16, rows: u16) -> Result<(), CoreError> {
        self.inner.resize(cols, rows)
    }
    fn size(&self) -> (u16, u16) {
        self.inner.size()
    }
    fn snapshot(&self) -> PtySnapshot {
        self.inner.snapshot()
    }
    fn subscribe(&self, from_seq: u64) -> Result<OutputSubscription, CoreError> {
        self.inner.subscribe(from_seq)
    }
    fn close_replay(&self) -> BoxFuture<'static, Result<(), CoreError>> {
        self.inner.close_replay()
    }
    fn terminate(&self) -> BoxFuture<'static, ExitInfo> {
        for f in self.files.lock().unwrap().drain(..) {
            put(&f, "끝나며 쓴 것");
        }
        self.inner.terminate()
    }
    fn wait(&self) -> BoxFuture<'static, ExitInfo> {
        self.inner.wait()
    }
    fn screen_text(&self) -> String {
        self.inner.screen_text()
    }
    fn last_output_at(&self) -> Option<std::time::SystemTime> {
        self.inner.last_output_at()
    }
}

// 잡는 결함: 도는 세션을 지울 때 지울 파일 목록을 세션을 끝내기 전에만 모아, 하니스가 끝나며 새로 쓴 파일(claude `<id>/`)이
// 하니스 쪽에 남는다.
// 기대값 출처: spec/03 7.6절 3단계 '끝낸 뒤 2를 다시 한다'.
#[tokio::test(flavor = "multi_thread")]
async fn files_written_while_ending_are_deleted() {
    let host_pty = Arc::new(WritesOnExit::default());
    let files = host_pty.files.clone();
    let rig = rig_with(
        None,
        RigOptions {
            settings: None,
            configure: Box::new(move |r| r.provide_pty_host(host_pty)),
        },
    )
    .await;
    let (mut host, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
    let mut h = Harn::claude(rig.home.path(), &sid);
    let late = rig
        .home
        .path()
        .join(format!(".claude/projects/-c/{sid}/subagents/agent-1.jsonl"));
    files.lock().unwrap().push(late.clone());
    h.files.push(late);
    delete(&mut host, &sid).await.unwrap();
    assert_deleted(&rig, &ws, &sid, &h);
}

/// claude 세션이 `/clear`로 `new`로 넘어간 상태(`priorModelSessionIds`에 세션 id).
async fn set_cleared(rig: &Rig, ws: &str, sid: &str, new: &str) {
    let patch = SessionPatch {
        model_session_id: Some(Some(new.to_owned())),
        prior_model_session_ids: Some(vec![sid.to_owned()]),
        ..Default::default()
    };
    workspace_store::update_session(&rig.core, ws, sid, patch)
        .await
        .unwrap();
}

// 잡는 결함: `/clear`로 넘어간 claude 세션을 지울 때 넘어가기 전 기록(`priorModelSessionIds`의 id 파일)을 남기거나, 삭제
// 도중 죽은 뒤 복구가 그 파일의 옮김을 '허용된 자리 밖'으로 거절해 core가 읽기 전용으로 뜨고 옮긴 파일을 되돌리지 못한다.
// 기대값 출처: spec/03 7.6절 2단계(priorModelSessionIds의 id마다 파일도 모은다)·4단계 delete.json·'뜰 때' 규칙.
#[tokio::test(flavor = "multi_thread")]
async fn claude_prior_records_deleted_and_recovered() {
    let mut rig = rig_in(None).await;
    let cases = [
        None,
        Some((CrashPoint::AfterFirstMove, false)),
        Some((CrashPoint::AfterCommit, true)),
    ];
    for (i, case) in cases.into_iter().enumerate() {
        let (mut host, ws) = rig.host(true).await;
        let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
        let new = format!("00000000-0000-4000-8000-00000000000{i}");
        set_cleared(&rig, &ws, &sid, &new).await;
        let mut h = Harn::claude(rig.home.path(), &sid);
        h.files.extend(Harn::claude(rig.home.path(), &new).files);
        match case {
            None => {
                delete(&mut host, &sid).await.unwrap();
                assert_deleted(&rig, &ws, &sid, &h);
            }
            Some((at, deleted)) => {
                rig = crash_then_restart(rig, &mut host, &sid, at).await;
                assert!(rig.core.readonly_reason().is_none(), "{at:?}");
                if deleted {
                    assert_deleted(&rig, &ws, &sid, &h);
                } else {
                    assert_kept(&rig, &ws, &sid, &h);
                }
            }
        }
    }
}

// 잡는 결함: claude 하니스 세션 id를 UUID로 거르지 않아 일반 이름(`notes`)이면 모든 프로젝트 폴더의 같은 이름 항목을 지우고,
// 모은 항목의 유형을 보지 않아 `<id>.jsonl` 자리의 폴더(세션을 끝내며 생긴 것 포함)를 통째로 지운다.
// 기대값 출처: 최종 재검토 CL-a 판정 — claude id는 UUID만, 파일 자리는 일반 파일·폴더 자리는 폴더, 어긋나면 failed이고
// 아무것도 바꾸지 않는다(spec/03 7.6절 2단계 '검사').
#[tokio::test(flavor = "multi_thread")]
async fn claude_unexpected_entries_are_refused() {
    let host_pty = Arc::new(WritesOnExit::default());
    let files = host_pty.files.clone();
    let rig = rig_with(
        None,
        RigOptions {
            settings: None,
            configure: Box::new(move |r| r.provide_pty_host(host_pty)),
        },
    )
    .await;
    let (mut host, ws) = rig.host(true).await;

    // UUID가 아닌 하니스 세션 id.
    let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
    set_msid(&rig, &ws, &sid, Some("notes")).await;
    let notes = put(
        &rig.home.path().join(".claude/projects/-a/notes.jsonl"),
        "내 메모",
    );
    let e = delete(&mut host, &sid).await.unwrap_err();
    assert_eq!(kind(&e), "failed", "{e}");
    assert!(notes.is_file() && has_session(&rig, &ws, &sid));

    // 세션을 끝내며 `<id>.jsonl` 자리에 폴더가 생긴다.
    let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
    let h = Harn::claude(rig.home.path(), &sid);
    let inside = rig
        .home
        .path()
        .join(format!(".claude/projects/-c/{sid}.jsonl/keep"));
    files.lock().unwrap().push(inside.clone());
    let e = delete(&mut host, &sid).await.unwrap_err();
    assert_eq!(kind(&e), "failed", "{e}");
    assert!(inside.is_file());
    assert_kept(&rig, &ws, &sid, &h);
}

// 잡는 결함: committed 삭제의 마지막 정리가 `trash/<id>/`를 지우다 멈출 때 delete.json을 먼저 지워, 다음에 뜰 때 '기록을
// 쓰다 죽음'으로 읽고 같은 오류로 복구가 실패해 core가 읽기 전용으로 뜬다. 부모 `trash/`에서 폴더를 지울 권한만 없으면 안쪽과
// delete.json은 지워지고 마지막 폴더 삭제만 실패하는데, 다음에 뜰 때 기록 없는 그 폴더를 지우지 못한 것을 복구 실패로 친다.
// 기대값 출처: spec/03 2.3절, 7.6절 '뜰 때' 첫 항목(committed의 7단계 실패는 읽기 전용 사유가 아니고 다음에 뜰 때 다시 한다),
// 기록 없는 trash 폴더 정리 실패도 읽기 전용 사유가 아니다(최종 수정 라운드 2 판정).
#[tokio::test(flavor = "multi_thread")]
async fn trash_cleanup_failure_keeps_record() {
    for parent in [false, true] {
        let rig = rig_in(None).await;
        let (mut host, ws) = rig.host(true).await;
        let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
        let h = Harn::claude(rig.home.path(), &sid);
        let locked = std::cell::RefCell::new(None);
        let mut rig =
            crash_then_restart_with(rig, &mut host, &sid, CrashPoint::AfterMetaDelete, |rig| {
                let target = if parent {
                    // 부모 `trash/`: `trash/<id>/` 안은 지워지고 그 폴더만 못 지운다.
                    rig.core.paths().trash_dir()
                } else {
                    // 옮겨 둔 `<id>/` 폴더를 지울 수 없게 한다.
                    std::fs::read_dir(trash(rig, &sid).join("files"))
                        .unwrap()
                        .map(|e| e.unwrap().path())
                        .find(|p| p.join("sub.jsonl").is_file())
                        .unwrap()
                };
                chmod(&target, 0o555);
                *locked.borrow_mut() = Some(target);
            })
            .await;
        for _ in 0..2 {
            assert!(
                rig.core.readonly_reason().is_none(),
                "parent={parent} {:?}",
                rig.core.readonly_reason()
            );
            assert!(trash(&rig, &sid).exists());
            rig = restart(rig).await;
        }
        chmod(locked.borrow().as_ref().unwrap(), 0o755);
        let rig = restart(rig).await;
        assert_deleted(&rig, &ws, &sid, &h);
    }
}

// 잡는 결함: 삭제가 세션을 끝낸 뒤 지울 목록을 확정할 때 이미 받은 훅(claude `/clear`의 새 id)의 처리를 기다리지 않아, 그 훅이
// 목록 확정 뒤에 새 id를 기록하면 delete.json에는 넘어가기 전 id만 들고 새 기록 파일이 하니스 쪽에 남는다.
// 기대값 출처: spec/03 7.6절 3단계(끝낸 뒤 그 사이 확정된 하니스 세션 id까지 모은다)·전부 되거나 전부 안 됨, 10.3절.
#[tokio::test(flavor = "multi_thread")]
async fn delete_waits_for_accepted_clear_hook() {
    let rig = Arc::new(rig_in(None).await);
    let (mut host, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
    let new = "3c4d5e6f-7a8b-4c9d-8e0f-1a2b3c4d5e6f";
    let mut h = Harn::claude(rig.home.path(), &sid);
    h.files.extend(Harn::claude(rig.home.path(), new).files);
    let new_p = rig
        .home
        .path()
        .join(format!(".claude/projects/-a/{new}.jsonl"));
    let pause = Arc::new(capture::HookPause::default());
    capture::set_pause(&rig.core, Some(pause.clone()));

    // 훅은 받아들여진 뒤 기록 전환 앞에서 멈춰 있다.
    let (r2, ws2, sid2) = (rig.clone(), ws.clone(), sid.clone());
    let hook = tokio::spawn(async move {
        r2.hook(
            &ws2,
            &sid2,
            "claude",
            "UserPromptSubmit",
            json!({ "session_id": new, "transcript_path": new_p }),
        )
        .await
    });
    pause.reached.notified().await;
    let sid3 = sid.clone();
    let mut del = tokio::spawn(async move {
        let r = delete(&mut host, &sid3).await;
        (host, r)
    });
    // 삭제가 끝나거나 훅을 기다리기 시작하면 훅을 놓는다.
    let mut done = None;
    tokio::select! {
        r = &mut del => done = Some(r.unwrap()),
        _ = until("삭제가 받은 훅을 기다린다", || capture::delete_holding(&rig.core, &sid)) => {}
    }
    pause.release.notify_one();
    hook.await.unwrap();
    let (_host, r) = match done {
        Some(d) => d,
        None => del.await.unwrap(),
    };
    r.unwrap();
    assert_deleted(&rig, &ws, &sid, &h);
}

// 잡는 결함: 서브 정리가 정리 표시를 남긴 뒤 영수증을 로그에 남기기 전에 멈춰 진행 기록(`sessions/<서브>.cleanup.json`)이
// 남았는데, 메인 삭제의 7단계가 그 기록을 처리하지 않고 세션 기록을 지운다. 워크스페이스 등록 때 복구는 기록에 남은 서브만
// 훑으므로 되살리기 SHA를 다시 얻을 길이 끊긴다.
// 기대값 출처: spec/02 4.13절 정리 영수증(되살리기 식별자), 최종 수정 라운드 3 메인 판정 H1-4.
#[tokio::test(flavor = "multi_thread")]
async fn delete_settles_leftover_sub_cleanup_progress() {
    let rig = rig_in(None).await;
    init_git(&rig.proj);
    let (mut host, ws) = rig.host(true).await;
    let (main, _) = rig.create(&mut host, "claude", json!({})).await;
    let sub = start_isolated_sub(&rig, &ws, &main).await;
    let mut c = Client::connect(&rig.sock()).await;
    c.hello_cli(&rig.core.paths().workspace_dir(&ws), &main)
        .await
        .unwrap();
    let r = c
        .request(
            "cli.run",
            json!({ "argv": ["agent", "close", "golden-gate"] }),
        )
        .await
        .unwrap();
    assert_eq!(r["exitCode"], 0, "{r}");
    assert!(!rig.session_json(&ws, &sub)["cleanedAt"].is_null());
    // 정리 표시 뒤 영수증을 남기기 전에 멈춘 정리가 남긴 진행 기록.
    let progress = rig
        .core
        .paths()
        .sessions_dir(&ws)
        .join(format!("{sub}.cleanup.json"));
    put(
        &progress,
        &json!({"changedFiles": 1, "insertions": 2, "deletions": 0, "untracked": 0,
                "recoverySha": "0123456789abcdef0123456789abcdef01234567", "sealed": true})
        .to_string(),
    );

    delete(&mut host, &main).await.unwrap();
    assert!(!has_session(&rig, &ws, &main) && !has_session(&rig, &ws, &sub));
    assert!(
        !progress.exists(),
        "기록을 지우며 남은 정리 진행 기록을 처리하지 않았다"
    );
}

// 잡는 결함: 삭제가 처리 중인 훅을 기다리다 취소되면 새 훅 차단을 풀지 않아 그 세션의 훅을 계속 버리고, 훅이 끝나지 않으면
// 삭제가 끝없이 기다린다.
// 기대값 출처: spec/03 7.6절 '`failed`로 끝난 경우 세션 기록과 하니스 대화는 그대로다', 최종 수정 라운드 3 메인 판정 H1-5
// (기다림 시한 10초).
#[tokio::test(flavor = "multi_thread")]
async fn hook_wait_is_released_on_cancel_and_timeout() {
    let rig = Arc::new(rig_in(None).await);
    let (mut host, ws) = rig.host(true).await;
    let (sid, _) = rig.create(&mut host, "claude", json!({})).await;
    let pause = Arc::new(capture::HookPause::default());
    capture::set_pause(&rig.core, Some(pause.clone()));
    let (r2, ws2, sid2) = (rig.clone(), ws.clone(), sid.clone());
    let hook = tokio::spawn(async move {
        r2.hook(&ws2, &sid2, "claude", "Stop", json!({ "session_id": sid2 }))
            .await
    });
    pause.reached.notified().await;

    let (core, sid3) = (rig.core.clone(), sid.clone());
    let del = tokio::spawn(async move { harness_delete::delete_session(&core, &sid3).await });
    until("삭제가 받은 훅을 기다린다", || {
        capture::delete_holding(&rig.core, &sid)
    })
    .await;
    del.abort();
    assert!(del.await.unwrap_err().is_cancelled());
    assert!(
        !capture::delete_holding(&rig.core, &sid),
        "취소된 삭제가 훅 차단을 남겼다"
    );

    let r = tokio::time::timeout(
        capture::DELETE_HOOK_WAIT + Duration::from_secs(5),
        harness_delete::delete_session(&rig.core, &sid),
    )
    .await
    .expect("끝나지 않는 훅을 끝없이 기다렸다");
    assert!(r.is_err(), "{r:?}");
    assert!(!capture::delete_holding(&rig.core, &sid));
    assert!(has_session(&rig, &ws, &sid) && !trash(&rig, &sid).exists());
    // 멈춘 훅의 시험 연결은 자기 응답 시한(10초)을 이미 넘겼다.
    pause.release.notify_one();
    hook.abort();
}

// ─── opencode ───

const OC_MAIN: &str = "ses_main";
const OC_PRIOR: &str = "ses_prior";
const OC_SHARED: &str = "ses_shared";

/// 대화 id만 아는 가짜 opencode 서버. 등록 파일의 자리와 대화 목록을 돌려준다.
async fn opencode_server(home: &Path) -> (PathBuf, String, Arc<Mutex<Vec<String>>>) {
    use axum::extract::{Path as UrlPath, State};
    use axum::http::StatusCode;
    use axum::{Json, Router, routing::get};
    type Ids = Arc<Mutex<Vec<String>>>;

    let ids: Ids = Arc::new(Mutex::new(
        [OC_MAIN, OC_PRIOR, OC_SHARED].map(str::to_owned).to_vec(),
    ));
    let app = Router::new()
        .route(
            "/api/session",
            get(|| async { Json(json!({ "data": [], "cursor": {} })) }),
        )
        .route(
            "/api/session/{id}",
            get(
                |State(ids): State<Ids>, UrlPath(id): UrlPath<String>| async move {
                    if ids.lock().unwrap().contains(&id) {
                        (StatusCode::OK, Json(json!({ "data": { "id": id } })))
                    } else {
                        (
                            StatusCode::NOT_FOUND,
                            Json(json!({ "message": "not found" })),
                        )
                    }
                },
            )
            .delete(
                |State(ids): State<Ids>, UrlPath(id): UrlPath<String>| async move {
                    ids.lock().unwrap().retain(|x| *x != id);
                    StatusCode::NO_CONTENT
                },
            ),
        )
        .with_state(ids.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let file = home.join(".local/state/opencode/service.json");
    let text = json!({ "url": url, "password": "p", "version": "2.5.1" }).to_string();
    put(&file, &text);
    (file, text, ids)
}

/// 닫힌 opencode 세션을 기록에 더한다.
async fn opencode_session(rig: &Rig, ws: &str, msid: &str, prior: &[&str]) -> String {
    use ergane_core::types::SessionKind;
    use ergane_core::workspace_store::SessionInit;

    let sid = uuid::Uuid::new_v4().to_string();
    let init = SessionInit::new(&sid, Harness::Opencode, SessionKind::Cli);
    let patch = SessionPatch {
        model_session_id: Some(Some(msid.to_owned())),
        prior_model_session_ids: Some(prior.iter().map(|p| (*p).to_owned()).collect()),
        ..Default::default()
    };
    let id = sid.clone();
    workspace_store::mutate(&rig.core, ws, move |doc, now| {
        doc.add_session(&init, now)?;
        doc.update_session(&id, &patch, now)
    })
    .await
    .unwrap();
    sid
}

// 잡는 결함: 대화를 지운 직후 core가 죽으면 지워진 대화의 세션이 되살아나거나, 서버에 묻지 못했는데 지워졌다고(또는 남았다고)
// 판정한다. 넘어가기 전 대화가 남거나, 다른 세션이 쓰는 대화까지 지운다.
// 기대값 출처: spec/03 7.6절 5단계 opencode·'뜰 때' 규칙.
#[tokio::test(flavor = "multi_thread")]
async fn opencode_delete_is_judged_by_the_server_after_a_crash() {
    let rig = rig_in(None).await;
    let (mut host, ws) = rig.host(true).await;
    let (file, text, ids) = opencode_server(rig.home.path()).await;
    let other = opencode_session(&rig, &ws, OC_SHARED, &[]).await;
    let sid = opencode_session(&rig, &ws, OC_MAIN, &[OC_PRIOR, OC_SHARED]).await;
    let listed = |rig: &Rig, sid: &str| {
        workspace_store::list_sessions(rig.core.paths(), &ws)
            .unwrap()
            .iter()
            .any(|m| m.session_id == sid)
    };

    // 지우기 전에 죽었다: 대화가 남아 있으니 세션도 그대로다.
    let rig = crash_then_restart(rig, &mut host, &sid, CrashPoint::CommandSpawned).await;
    assert!(listed(&rig, &sid));
    assert!(!rig.core.paths().trash_session_dir(&sid).exists());
    assert_eq!(ids.lock().unwrap().len(), 3);

    // 지운 뒤에 죽었고 다시 뜰 때 서버가 꺼져 있다: 판정을 미룬다.
    let (mut host, _) = rig.host(true).await;
    let at = CrashPoint::AfterCommand;
    let rig = crash_then_restart_with(rig, &mut host, &sid, at, |_| {
        std::fs::remove_file(&file).unwrap();
    })
    .await;
    assert!(rig.core.readonly_reason().is_none());
    assert!(listed(&rig, &sid));
    assert!(rig.core.paths().trash_session_dir(&sid).exists());

    // 서버가 있을 때 다시 뜨면 마저 지운다.
    std::fs::write(&file, &text).unwrap();
    let rig = restart(rig).await;
    assert!(!listed(&rig, &sid));
    assert!(!rig.core.paths().trash_session_dir(&sid).exists());
    assert!(listed(&rig, &other));
    assert_eq!(*ids.lock().unwrap(), [OC_SHARED]);
}
