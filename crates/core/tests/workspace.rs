//! 저장소와 신원(작업 2-1) 통합 시험: TS 정답(golden) 대조와 `host.workspaces.set` 등 서버 경로.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{TestCore, kind};
use ergane_core::attachments::sanitize_attachment_name;
use ergane_core::error::ErrorKind;
use ergane_core::git_remote;
use ergane_core::guard_dirs::find_blocked_global_cli_config_dir;
use ergane_core::harness::Harness;
use ergane_core::monitor;
use ergane_core::paths::{HomeEnv, Paths};
use ergane_core::types::{FolderMark, SessionKind};
use ergane_core::workspace_id::{canonical_workspace_path, workspace_id, workspace_path_digest};
use ergane_core::workspace_store::{
    self, SessionInit, SessionPatch, WorkspaceDoc, new_doc, read_workspace, write_workspace,
};
use serde_json::{Value, json};

fn golden(name: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/workspace")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p:?}: {e}")))
        .unwrap()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn paths_in(dir: &Path) -> Paths {
    Paths::new(&HomeEnv::isolated(dir), false)
}

// 잡는 결함: 폴더 이름 정제·UTF-16 자르기·NFC·공백 판정이 TS와 갈려 기존 워크스페이스 기록을 못 찾는다.
#[test]
fn golden_workspace_ids() {
    let cases = golden("ids.json");
    assert!(cases.as_array().unwrap().len() >= 40);
    for c in cases.as_array().unwrap() {
        let p = Path::new(s(&c["path"]));
        assert_eq!(workspace_id(p), s(&c["id"]), "{:?}", c["path"]);
        assert_eq!(workspace_path_digest(p), s(&c["digest"]), "{:?}", c["path"]);
    }
}

// 잡는 결함: 프로젝트 기억 키가 TS와 달라 기존 프로젝트 기억 폴더를 못 찾는다.
#[test]
fn golden_project_keys() {
    let g = golden("remotes.json");
    for c in g["remotes"].as_array().unwrap() {
        let n = git_remote::normalize_remote_url(s(&c["raw"]));
        assert_eq!(n, s(&c["normalized"]), "{:?}", c["raw"]);
        if !n.is_empty() {
            assert_eq!(
                git_remote::profile_id_for_remote(&n),
                s(&c["profileId"]),
                "{:?}",
                c["raw"]
            );
        }
    }
    for c in g["paths"].as_array().unwrap() {
        assert_eq!(
            git_remote::profile_id_for_path(Path::new(s(&c["path"]))),
            s(&c["profileId"]),
            "{:?}",
            c["path"]
        );
    }
}

// 잡는 결함: 막힌 폴더 판정이 TS와 달라 하니스 전역 폴더가 워크스페이스로 잡히거나 정상 폴더가 막힌다.
#[test]
fn golden_blocked_folders() {
    for c in golden("guard.json").as_array().unwrap() {
        let got =
            find_blocked_global_cli_config_dir(Path::new(s(&c["path"])), Path::new(s(&c["home"])));
        assert_eq!(got.as_deref(), c["blocked"].as_str(), "{:?}", c["path"]);
    }
}

// 잡는 결함: 첨부 이름 정제가 TS와 달라 같은 첨부가 다른 이름으로 떨어진다.
#[test]
fn golden_attachments() {
    let g = golden("attachments.json");
    for c in g["names"].as_array().unwrap() {
        assert_eq!(
            sanitize_attachment_name(s(&c["raw"])),
            s(&c["name"]),
            "{:?}",
            c["raw"]
        );
    }
}

fn apply_session_patch(doc: &mut WorkspaceDoc, sid: &str, patch: &Value, now: &str) {
    let mut p = SessionPatch::default();
    for (k, v) in patch.as_object().unwrap() {
        let o = || v.as_str().map(str::to_owned);
        match k.as_str() {
            "modelSessionId" => p.model_session_id = Some(o()),
            "closedAt" => p.closed_at = Some(o()),
            "title" => p.title = Some(o()),
            "pendingHarnessTitle" => p.pending_harness_title = Some(o()),
            "lastChattedAt" => p.last_chatted_at = o(),
            "parentSessionId" => p.parent_session_id = Some(o()),
            "lastOpenedAt" => p.last_opened_at = o(),
            "agentName" => p.agent_name = Some(o()),
            "cleanedAt" => p.cleaned_at = o(),
            "mergedAt" => p.merged_at = o(),
            "roundKeptAt" => p.round_kept_at = o(),
            "boardHiddenAt" => p.board_hidden_at = Some(o()),
            other => panic!("모르는 패치 칸 {other}"),
        }
    }
    doc.update_session(sid, &p, now).unwrap();
}

fn init_from(op: &Value) -> SessionInit {
    let model = Harness::parse(s(&op["model"])).unwrap();
    let kind = if s(&op["kind"]) == "shell" {
        SessionKind::Shell
    } else {
        SessionKind::Cli
    };
    let mut i = SessionInit::new(s(&op["sessionId"]), model, kind);
    let init = &op["init"];
    let g = |k: &str| init.get(k).and_then(Value::as_str).map(str::to_owned);
    i.title = g("title");
    i.parent_session_id = g("parentSessionId");
    i.agent_name = g("agentName");
    i.sub_model = g("subModel");
    i.sub_effort = g("subEffort");
    i
}

// 잡는 결함: 세션 등록·고치기·지우기·메타 고치기가 쓴 workspace.json 바이트가 TS와 다르다(칸 순서·들여쓰기·끝 개행·null/삭제).
#[test]
fn golden_store_scene_bytes() {
    let home = tempfile::tempdir().unwrap();
    let paths = paths_in(home.path());
    let mut id = String::new();
    let mut doc: Option<WorkspaceDoc> = None;
    for step in golden("store-scene.json").as_array().unwrap() {
        let now = s(&step["at"]);
        match s(&step["op"]) {
            "create" => {
                let canon = canonical_workspace_path(Path::new(s(&step["folder"])));
                id = workspace_id(Path::new(&canon));
                doc = Some(new_doc(&id, &canon, now));
            }
            "addSession" => {
                doc.as_mut()
                    .unwrap()
                    .add_session(&init_from(step), now)
                    .unwrap();
            }
            "updateSession" => apply_session_patch(
                doc.as_mut().unwrap(),
                s(&step["sessionId"]),
                &step["patch"],
                now,
            ),
            "updateMeta" => {
                let d = doc.as_mut().unwrap();
                for (k, v) in step["patch"].as_object().unwrap() {
                    match k.as_str() {
                        "title" => d.set_title(s(v), now),
                        "folderMark" => d.set_folder_mark(
                            &serde_json::from_value::<FolderMark>(v.clone()).unwrap(),
                            now,
                        ),
                        other => panic!("{other}"),
                    }
                }
            }
            "deleteSession" => {
                doc.as_mut()
                    .unwrap()
                    .delete_session_tree(s(&step["sessionId"]), now);
            }
            other => panic!("{other}"),
        }
        assert_eq!(s(&step["workspaceId"]), id);
        // 디스크를 거친 뒤 다시 읽어 써도 같아야 한다(매 단계가 읽고-고치고-쓰기다).
        write_workspace(&paths, &id, doc.as_ref().unwrap()).unwrap();
        let on_disk = std::fs::read_to_string(paths.workspace_json(&id)).unwrap();
        assert_eq!(
            on_disk,
            s(&step["json"]),
            "단계 {} {}",
            step["at"],
            step["op"]
        );
        doc = Some(read_workspace(&paths, &id, now).unwrap());
    }
}

// 잡는 결함: 읽고 다시 쓸 때 모르는 칸이 사라지거나 순서가 바뀌고, 옛 형식 흡수 결과가 TS와 다르다.
#[test]
fn golden_read_modify_write_bytes() {
    let cases = golden("rw-cases.json");
    assert!(cases.as_array().unwrap().len() >= 12);
    for c in cases.as_array().unwrap() {
        let home = tempfile::tempdir().unwrap();
        let paths = paths_in(home.path());
        let id = s(&c["workspaceId"]);
        std::fs::create_dir_all(paths.workspace_dir(id)).unwrap();
        std::fs::write(paths.workspace_json(id), s(&c["input"])).unwrap();
        if let Some(l) = c["legacySessions"].as_str() {
            std::fs::write(paths.workspace_dir(id).join("sessions.json"), l).unwrap();
        }
        let now = "2026-01-06T00:00:00.000Z";
        let name = s(&c["name"]);
        let result: Result<(), String> = (|| {
            let mut doc = read_workspace(&paths, id, now).map_err(|e| e.message)?;
            match s(&c["op"]) {
                "load" => {} // 옛 형식이면 읽을 때 디스크도 고친다(TS의 loadWorkspace).
                "updateMeta-title" => doc.set_title("바뀐 제목", now),
                "updateMeta-folderMark" => {
                    let m = FolderMark {
                        dev: "1".into(),
                        ino: "2".into(),
                        birthtime_ns: "3".into(),
                    };
                    doc.set_folder_mark(&m, now);
                }
                "updateSession" => {
                    let sid = "11111111-1111-4111-8111-111111111111";
                    let p = SessionPatch {
                        last_chatted_at: Some("2026-01-05T00:00:00.000Z".into()),
                        title: Some(None),
                        ..Default::default()
                    };
                    doc.update_session(sid, &p, now).map_err(|e| e.message)?;
                }
                other => panic!("{other}"),
            }
            if s(&c["op"]) != "load" || doc.repaired {
                write_workspace(&paths, id, &doc).map_err(|e| e.message)?;
            }
            Ok(())
        })();
        assert_eq!(result.is_err(), !c["error"].is_null(), "{name}: {result:?}");
        assert_eq!(
            std::fs::read_to_string(paths.workspace_json(id)).unwrap(),
            s(&c["output"]),
            "{name}"
        );
    }
}

// ─── 서버 경로 ───

async fn set(c: &mut common::Client, folders: &[&str]) -> Result<Value, Value> {
    c.request("host.workspaces.set", json!({ "workspaces": folders }))
        .await
}

/// 답을 기다리지 않고 요청을 보낸다. 답은 `wait_reply(id)`로 받는다.
async fn send(c: &mut common::Client, id: u64, method: &str, params: Value) {
    let line = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    c.send_raw(format!("{line}\n").as_bytes()).await.unwrap();
}

/// 다음 `workspace.release`의 요청 id. 단계가 `phase`여야 한다.
async fn release_asked(c: &mut common::Client, phase: &str) -> String {
    let v = c
        .next_event_named("workspace.release", Duration::from_secs(10))
        .await
        .expect("workspace.release");
    assert_eq!(v["params"]["phase"], phase);
    s(&v["params"]["requestId"]).to_owned()
}

async fn released(c: &mut common::Client, request_id: &str, unsaved: &[&str]) {
    let params = json!({ "requestId": request_id, "unsaved": unsaved });
    c.request("workspace.released", params).await.unwrap();
}

fn tree(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let top = rel.split('/').next().unwrap_or("");
            if matches!(top, "core.sock" | "core.lock" | "core.json" | "logs") {
                continue;
            }
            if p.is_dir() {
                out.push(format!("{rel}/"));
                walk(&p, root, out);
            } else {
                out.push(format!(
                    "{rel}:{}",
                    std::fs::read(&p).map(|b| b.len()).unwrap_or(0)
                ));
            }
        }
    }
    let mut out = vec![];
    walk(root, root, &mut out);
    out.sort();
    out
}

fn mkfolder(name: &str) -> PathBuf {
    let base = Path::new("/tmp").join(format!("ab-ws-folders-{}", std::process::id()));
    let p = base.join(name);
    std::fs::create_dir_all(&p).unwrap();
    std::fs::canonicalize(&p).unwrap()
}

// 잡는 결함: 두 화면이 같은 폴더를 동시에 알려도 워크스페이스·최초 초기화가 둘로 갈린다.
#[tokio::test]
async fn two_hosts_same_folder_get_one_id_and_one_init() {
    let inits = Arc::new(AtomicUsize::new(0));
    let i2 = inits.clone();
    let t = TestCore::start_with(move |r| {
        r.on_workspace_registered(move |_c, _w| {
            let i = i2.clone();
            async move {
                i.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                Ok(())
            }
        });
    })
    .await;
    let folder = mkfolder("동시 폴더");
    let f = folder.to_string_lossy().into_owned();
    let mut a = t.host().await;
    let mut b = t.host().await;
    let twice = [f.as_str(), f.as_str()];
    let once = [f.as_str()];
    let (ra, rb) = tokio::join!(set(&mut a, &once), set(&mut b, &twice));
    let (ra, rb) = (ra.unwrap(), rb.unwrap());
    let id = s(&ra["workspaces"][0]["workspaceId"]).to_owned();
    assert_eq!(id, workspace_id(&folder));
    assert_eq!(rb["workspaces"][0]["workspaceId"], id.as_str());
    assert_eq!(rb["workspaces"][1]["workspaceId"], id.as_str());
    assert_eq!(inits.load(Ordering::SeqCst), 1, "최초 초기화는 한 번");
    let ws_dirs: Vec<_> = std::fs::read_dir(t.core.paths().workspaces_dir())
        .unwrap()
        .collect();
    assert_eq!(ws_dirs.len(), 1);
    let doc = read_workspace(t.core.paths(), &id, "x").unwrap();
    assert_eq!(
        doc.workspace_path(),
        Some(folder.to_string_lossy().as_ref())
    );
    assert!(doc.folder_mark().is_some(), "폴더 표지가 채워진다");
    let hosts = t.core.workspace_hosts(&id);
    assert_eq!(
        hosts.len(),
        2,
        "두 화면 모두 이 워크스페이스를 연 화면으로 잡힌다"
    );
}

// 잡는 결함: 막힌 폴더·상대 경로가 id를 받거나, 한 항목의 실패가 나머지 항목을 막는다.
#[tokio::test]
async fn blocked_and_invalid_paths_report_per_entry() {
    let t = TestCore::start().await;
    let home = t.home.path().to_string_lossy().into_owned();
    let ok = mkfolder("ok");
    let ok = ok.to_string_lossy().into_owned();
    let claude = format!("{home}/.claude/projects/x");
    let mut c = t.host().await;
    let r = set(&mut c, &[&home, &claude, "relative/dir", &ok])
        .await
        .unwrap();
    let w = &r["workspaces"];
    for i in 0..3 {
        assert_eq!(w[i]["workspaceId"], Value::Null, "{i}");
    }
    assert_eq!(w[0]["error"]["kind"], "not-allowed");
    assert_eq!(w[1]["error"]["kind"], "not-allowed");
    assert_eq!(w[2]["error"]["kind"], "invalid");
    assert!(w[3]["workspaceId"].is_string());
    assert!(!t.core.paths().workspaces_dir().join(".claude").exists());
    assert_eq!(
        std::fs::read_dir(t.core.paths().workspaces_dir())
            .unwrap()
            .count(),
        1
    );
}

// 잡는 결함: 다이제스트가 같은 다른 폴더가 기존 워크스페이스를 같이 쓴다(데이터 혼입).
#[tokio::test]
async fn digest_collision_is_refused_per_entry() {
    let t = TestCore::start().await;
    let folder = mkfolder("clash");
    let id = workspace_id(&folder);
    let dir = t.core.paths().workspace_dir(&id);
    std::fs::create_dir_all(&dir).unwrap();
    let g = golden("collision.json");
    assert_eq!(g["refused"], true);
    std::fs::write(
        dir.join("workspace.json"),
        json!({"workspaceId": id, "workspacePath": g["recordedPath"]}).to_string(),
    )
    .unwrap();
    let mut c = t.host().await;
    let r = set(&mut c, &[&folder.to_string_lossy()]).await.unwrap();
    assert_eq!(r["workspaces"][0]["workspaceId"], Value::Null);
    assert_eq!(r["workspaces"][0]["error"]["kind"], "failed");
}

// 잡는 결함: 읽기 전용 core가 이어받기·workspace.json·폴더 표지를 써서 복구 중인 저장소를 건드린다.
#[tokio::test]
async fn readonly_core_returns_ids_but_leaves_disk_unchanged() {
    let t = TestCore::start_with(|r| {
        r.on_startup(|_c| async { Err(ergane_core::CoreError::failed("복구 실패")) });
    })
    .await;
    assert!(t.core.readonly_reason().is_some());
    let folder = mkfolder("ro");
    std::fs::create_dir_all(folder.join(".agentbridge/attachments")).unwrap();
    let before = tree(t.home.path());
    let mut c = t.host().await;
    let r = set(&mut c, &[&folder.to_string_lossy()]).await.unwrap();
    assert_eq!(
        r["workspaces"][0]["workspaceId"],
        workspace_id(&folder).as_str()
    );
    assert_eq!(tree(t.home.path()), before, "저장소가 그대로");
    assert!(
        folder.join(".agentbridge/attachments").exists(),
        "구버전 흔적 정리도 하지 않는다"
    );
    // 바꾸는 요청은 거절된다.
    let e = c
        .request(
            "workspace.rename",
            json!({"workspaceId": "x-1", "title": "t"}),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "failed");
    let e = c
        .request(
            "attachment.save",
            json!({"workspaceId": "x-1", "sessionId": U1, "name": "a", "dataBase64": ""}),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "failed");
}

// 잡는 결함: 이름 바꾸기·첨부 저장이 잘못된 입력(빈 이름·없는 워크스페이스·경로 탈출)을 받거나 결과가 어긋난다.
#[tokio::test]
async fn rename_and_attachment_save() {
    let t = TestCore::start().await;
    let folder = mkfolder("att");
    let mut c = t.host().await;
    let r = set(&mut c, &[&folder.to_string_lossy()]).await.unwrap();
    let id = s(&r["workspaces"][0]["workspaceId"]).to_owned();

    c.request(
        "workspace.rename",
        json!({"workspaceId": id, "title": "새 제목 😀"}),
    )
    .await
    .unwrap();
    assert_eq!(
        read_workspace(t.core.paths(), &id, "x").unwrap().title(),
        Some("새 제목 😀")
    );
    let e = c
        .request(
            "workspace.rename",
            json!({"workspaceId": id, "title": "  "}),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "invalid");
    let e = c
        .request(
            "workspace.rename",
            json!({"workspaceId": "none-0000", "title": "x"}),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "not-found");
    let e = c
        .request(
            "workspace.rename",
            json!({"workspaceId": "../x", "title": "x"}),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "invalid");

    // "hello" = aGVsbG8=
    add_sess(&t, &id, U1).await;
    let dir = t.core.paths().attachments_dir().join(U1);
    let save = |name: &str, data: &str| json!({"workspaceId": id, "sessionId": U1, "name": name, "dataBase64": data});
    let r = c
        .request("attachment.save", save("../../a b.png", "aGVsbG8="))
        .await
        .unwrap();
    let p = PathBuf::from(s(&r["path"]));
    assert_eq!(p, dir.join("a b.png"));
    assert_eq!(std::fs::read(&p).unwrap(), b"hello");
    // 같은 이름은 덮어쓰지 않고 확장자 앞에 수를 붙인다(spec/03 `attachments`).
    let r2 = c
        .request("attachment.save", save("a b.png", "eA=="))
        .await
        .unwrap();
    assert_eq!(PathBuf::from(s(&r2["path"])), dir.join("a b-1.png"));
    assert_eq!(std::fs::read(&p).unwrap(), b"hello");
    c.request("attachment.save", save("noext", ""))
        .await
        .unwrap();
    let r3 = c
        .request("attachment.save", save("noext", ""))
        .await
        .unwrap();
    assert_eq!(PathBuf::from(s(&r3["path"])), dir.join("noext-1"));
    let e = c
        .request(
            "attachment.save",
            json!({"workspaceId": "none-0000", "sessionId": U1, "name": "a", "dataBase64": ""}),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "not-found");
    // 그 워크스페이스의 세션이 아니면 거절한다: 다른 워크스페이스의 세션, 없는 세션.
    let other = mkfolder("att-other");
    let r = set(
        &mut c,
        &[&folder.to_string_lossy(), &other.to_string_lossy()],
    )
    .await
    .unwrap();
    let id2 = s(&r["workspaces"][1]["workspaceId"]).to_owned();
    add_sess(&t, &id2, U2).await;
    for sid in [U2, "33333333-3333-4333-8333-333333333333"] {
        let e = c
            .request(
                "attachment.save",
                json!({"workspaceId": id, "sessionId": sid, "name": "a", "dataBase64": ""}),
            )
            .await
            .unwrap_err();
        assert_eq!(kind(&e), "invalid", "{sid}");
    }
}

const U1: &str = "11111111-1111-4111-8111-111111111111";
const U2: &str = "22222222-2222-4222-8222-222222222222";

async fn add_sess(t: &TestCore, ws: &str, sid: &str) {
    workspace_store::add_session(
        &t.core,
        ws,
        SessionInit::new(sid, Harness::Claude, SessionKind::Cli),
    )
    .await
    .unwrap();
}

// 잡는 결함: Finder에서 끌어 놓은 파일을 첨부로 복사할 때 내용이 어긋나거나 그 세션의 첨부 폴더에 두지 않거나,
// 폴더 · 상대 경로를 받거나, 복사하던 임시 파일을 남긴다. 기대값 출처: spec/03 5.3절 첨부(attachment.import).
#[tokio::test]
async fn attachment_import_copies_a_file() {
    let t = TestCore::start().await;
    let folder = mkfolder("att-import");
    let mut c = t.host().await;
    let r = set(&mut c, &[&folder.to_string_lossy()]).await.unwrap();
    let id = s(&r["workspaces"][0]["workspaceId"]).to_owned();
    add_sess(&t, &id, U1).await;
    let outside = mkfolder("att-import-src");
    let src = outside.join("화면 캡처.png");
    std::fs::write(&src, b"\x89PNG data").unwrap();
    let r = c
        .request(
            "attachment.import",
            json!({"workspaceId": id, "sessionId": U1, "path": src.to_string_lossy()}),
        )
        .await
        .unwrap();
    let p = PathBuf::from(s(&r["path"]));
    let dir = t.core.paths().attachments_dir().join(U1);
    assert_eq!(p, dir.join("화면 캡처.png"));
    assert_eq!(std::fs::read(&p).unwrap(), b"\x89PNG data");
    assert!(
        std::fs::read_dir(&dir).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".import-")),
        "임시 파일을 남기지 않는다"
    );
    for bad in [
        outside.to_string_lossy().into_owned(),
        "rel/a.png".to_owned(),
    ] {
        let e = c
            .request(
                "attachment.import",
                json!({"workspaceId": id, "sessionId": U1, "path": bad}),
            )
            .await
            .unwrap_err();
        assert_eq!(kind(&e), "invalid", "{bad}");
    }
}

// 잡는 결함: 한 줄 상한을 넘는 파일을 조각으로 보낼 때 조각을 이어 붙이지 않거나(마지막 조각만 남음), 마지막 조각 전에
// 제자리에 반쪽 파일을 두거나, 끝난 뒤 이어 붙이던 임시 파일을 남기거나, 폴더를 벗어나는 조각 id를 받는다.
// 기대값 출처: spec/03 5.4절 첨부(조각 전송), 바이트는 손으로 쓴 base64.
#[tokio::test]
async fn attachment_upload_in_parts() {
    let t = TestCore::start().await;
    let folder = mkfolder("att-parts");
    let mut c = t.host().await;
    let r = set(&mut c, &[&folder.to_string_lossy()]).await.unwrap();
    let id = s(&r["workspaces"][0]["workspaceId"]).to_owned();
    add_sess(&t, &id, U1).await;
    let dir = t.core.paths().attachments_dir();
    let target = dir.join(U1).join("big.bin");
    let mut last_path = String::new();
    for (data, last) in [("aGVs", false), ("bG8g", false), ("d29ybGQ=", true)] {
        assert!(!target.exists(), "마지막 조각 전에는 제자리에 없다");
        let r = c
            .request(
                "attachment.save",
                json!({"workspaceId": id, "sessionId": U1, "name": "big.bin", "dataBase64": data,
                       "upload": {"id": "u1", "last": last}}),
            )
            .await
            .unwrap();
        last_path = s(&r["path"]).to_owned();
    }
    assert_eq!(PathBuf::from(last_path), target);
    assert_eq!(std::fs::read(&target).unwrap(), b"hello world");
    assert!(
        !dir.join(".upload-u1").exists(),
        "임시 파일을 남기지 않는다"
    );
    let e = c
        .request(
            "attachment.save",
            json!({"workspaceId": id, "sessionId": U1, "name": "x", "dataBase64": "",
                   "upload": {"id": "../u", "last": true}}),
        )
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "invalid");
}

// 잡는 결함: 첨부 목록이 한 워크스페이스의 첨부만 내거나, 워크스페이스를 섞어 최근 순으로 놓지 않거나, 파일의 워크스페이스를
// 틀리게 적거나(세션 입력에 넣기가 그 워크스페이스를 열지 못한다), 쓰는 중인 조각 · 임시 파일을 내보낸다. 복사 뒤
// `attachments.changed`가 나가지 않아 열린 라이브러리 화면이 그대로다. 기대값 출처: spec/03 5.3 · 5.5절.
#[tokio::test]
async fn attachment_list_is_all_workspaces_newest_first() {
    let t = TestCore::start().await;
    let (a, b) = (mkfolder("att-list-a"), mkfolder("att-list-b"));
    let mut c = t.host().await;
    let r = set(&mut c, &[&a.to_string_lossy(), &b.to_string_lossy()])
        .await
        .unwrap();
    let (wa, wb) = (
        s(&r["workspaces"][0]["workspaceId"]).to_owned(),
        s(&r["workspaces"][1]["workspaceId"]).to_owned(),
    );
    add_sess(&t, &wa, U1).await;
    add_sess(&t, &wb, U2).await;
    let root = t.core.paths().attachments_dir();
    let put = |sid: &str, name: &str, age_s: u64| {
        let p = root.join(sid).join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"x").unwrap();
        let at = std::time::SystemTime::now() - std::time::Duration::from_secs(age_s);
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(at)
            .unwrap();
        p
    };
    let old = put(U1, "old.png", 300);
    let new = put(U1, "new.png", 10);
    let other = put(U2, "other.png", 5);
    put(U1, ".import-abc", 1);
    std::fs::write(root.join(".upload-u9"), b"x").unwrap();
    // 원본의 수정 시각이 옛것이어도 복사한 첨부의 시각은 붙인 시각이다(spec/03 5.3절).
    let src = a.join("src.txt");
    std::fs::write(&src, b"y").unwrap();
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&src)
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    c.request(
        "attachment.import",
        json!({"workspaceId": wa, "sessionId": U1, "path": src.to_string_lossy()}),
    )
    .await
    .unwrap();
    c.next_event_named("attachments.changed", std::time::Duration::from_secs(2))
        .await
        .expect("복사 뒤 알림");
    let r = c.request("attachment.list", json!({})).await.unwrap();
    let got: Vec<(&str, &str, &str)> = r["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (s(&f["path"]), s(&f["sessionId"]), s(&f["workspaceId"])))
        .collect();
    let copied = root.join(U1).join("src.txt");
    let want = [
        (&copied, U1, &wa),
        (&other, U2, &wb),
        (&new, U1, &wa),
        (&old, U1, &wa),
    ]
    .map(|(p, sid, ws)| (p.to_str().unwrap(), sid, ws.as_str()));
    assert_eq!(got, want);
}

// 잡는 결함: 첨부 삭제가 첨부 폴더 밖 파일을 휴지통으로 보낸다. 기대값 출처: spec/03 5.3절 첨부(`attachment.delete`).
// 성공 경우는 실제 휴지통을 쓰게 되므로 개발 앱에서 본다.
#[tokio::test]
async fn attachment_delete_refuses_outside_files() {
    let t = TestCore::start().await;
    let mut c = t.host().await;
    let root = t.core.paths().attachments_dir();
    let outside = mkfolder("att-del-outside");
    let keep = outside.join("keep.txt");
    std::fs::write(&keep, b"k").unwrap();
    std::fs::create_dir_all(root.join(U1)).unwrap();
    std::os::unix::fs::symlink(&keep, root.join(U1).join("link.txt")).unwrap();
    for bad in [
        root.join(U1)
            .join("../../")
            .join(keep.strip_prefix("/").unwrap()),
        root.join(U1).join("link.txt"),
    ] {
        let e = c
            .request("attachment.delete", json!({"path": bad.to_string_lossy()}))
            .await
            .unwrap_err();
        assert_eq!(kind(&e), "invalid", "{bad:?}");
    }
    assert!(keep.exists() && root.join(U1).join("link.txt").is_symlink());
}

// 잡는 결함: 세션 명부 구현이 없는 세션도 있다고 하거나, 다른 줄 안에서 부른 쓰기가 줄 순서 위반으로 막힌다.
#[tokio::test]
async fn session_directory_and_store_functions() {
    let t = TestCore::start().await;
    let folder = mkfolder("sess");
    let mut c = t.host().await;
    let r = set(&mut c, &[&folder.to_string_lossy()]).await.unwrap();
    let id = s(&r["workspaces"][0]["workspaceId"]).to_owned();
    let u = "11111111-1111-4111-8111-111111111111";
    let u2 = "22222222-2222-4222-8222-222222222222";
    let dir = t.core.session_directory();
    assert!(!dir.exists(t.core.clone(), id.clone(), u.into()).await);
    // 세션 줄을 쥔 채 워크스페이스 줄 쓰기(허용된 순서).
    let core = t.core.clone();
    let id2 = id.clone();
    t.core
        .queues()
        .session(u)
        .run(|| async move {
            workspace_store::add_session(
                &core,
                &id2,
                SessionInit::new(u, Harness::Claude, SessionKind::Cli),
            )
            .await
        })
        .await
        .unwrap()
        .unwrap();
    assert!(dir.exists(t.core.clone(), id.clone(), u.into()).await);
    assert!(t.core.paths().session_dir(&id, u).is_dir());
    assert!(!dir.exists(t.core.clone(), "../x".into(), u.into()).await);
    let mut child = SessionInit::new(u2, Harness::Codex, SessionKind::Cli);
    child.parent_session_id = Some(u.into());
    workspace_store::add_session(&t.core, &id, child)
        .await
        .unwrap();
    workspace_store::update_session(
        &t.core,
        &id,
        u,
        SessionPatch {
            model_session_id: Some(Some("m-1".into())),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        workspace_store::get_session(t.core.paths(), &id, u)
            .unwrap()
            .model_session_id
            .as_deref(),
        Some("m-1")
    );
    let gone = workspace_store::delete_session(&t.core, &id, u)
        .await
        .unwrap();
    assert_eq!(gone.len(), 2);
    assert!(!t.core.paths().session_dir(&id, u2).exists());
    assert!(!dir.exists(t.core.clone(), id.clone(), u2.into()).await);
    let e = workspace_store::update_session(&t.core, &id, u, SessionPatch::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::NotFound);
}

// 잡는 결함: core를 다시 띄워도 옛 루트의 장기 기억이 새 루트로 오지 않거나, 있는 기억을 덮어쓴다.
#[tokio::test]
async fn startup_copies_legacy_global_once() {
    let home = tempfile::Builder::new()
        .prefix("ab")
        .tempdir_in("/tmp")
        .unwrap();
    let legacy = HomeEnv::isolated(home.path())
        .legacy_root()
        .join("global/profiles/default");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("index.md"), "옛").unwrap();
    let core = ergane_core::Core::start_in_process(home.path(), false)
        .await
        .unwrap();
    let target = core.paths().profile_index();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "옛");
    core.shutdown(ergane_core::protocol::CloseReason::Idle)
        .await;
    core.wait_stopped().await;
    std::fs::write(&target, "새").unwrap();
    let core = ergane_core::Core::start_in_process(home.path(), false)
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "새");
    core.shutdown(ergane_core::protocol::CloseReason::Idle)
        .await;
    core.wait_stopped().await;
}

// 잡는 결함: 시작할 때 표지가 비어 있는 기존 워크스페이스에 표지가 채워지지 않거나, 이미 있는 표지를 덮어쓴다.
#[tokio::test]
async fn startup_backfills_missing_folder_marks_only() {
    let home = tempfile::Builder::new()
        .prefix("ab")
        .tempdir_in("/tmp")
        .unwrap();
    let paths = paths_in(home.path());
    let folder = mkfolder("backfill");
    let canon = canonical_workspace_path(&folder);
    let id = workspace_id(Path::new(&canon));
    let now = "2026-01-01T00:00:00.000Z";
    std::fs::create_dir_all(paths.workspace_dir(&id)).unwrap();
    write_workspace(&paths, &id, &new_doc(&id, &canon, now)).unwrap();
    // 이미 표지가 있는 것(경로가 살아 있어도 덮지 않는다)과 경로가 없는 것.
    let kept = "kept-0001";
    let mut d = new_doc(kept, &canon, now);
    let mark = FolderMark {
        dev: "9".into(),
        ino: "9".into(),
        birthtime_ns: "9".into(),
    };
    d.set_folder_mark(&mark, now);
    std::fs::create_dir_all(paths.workspace_dir(kept)).unwrap();
    write_workspace(&paths, kept, &d).unwrap();
    let gone = "gone-0001";
    std::fs::create_dir_all(paths.workspace_dir(gone)).unwrap();
    write_workspace(&paths, gone, &new_doc(gone, "/nonexistent-zz/gone", now)).unwrap();

    let core = ergane_core::Core::start_in_process(home.path(), false)
        .await
        .unwrap();
    let filled = read_workspace(core.paths(), &id, "x").unwrap();
    assert_eq!(
        filled.folder_mark(),
        workspace_store::read_folder_mark(&folder)
    );
    assert!(filled.folder_mark().is_some());
    assert_eq!(
        read_workspace(core.paths(), kept, "x")
            .unwrap()
            .folder_mark(),
        Some(mark)
    );
    assert!(
        read_workspace(core.paths(), gone, "x")
            .unwrap()
            .folder_mark()
            .is_none()
    );
    core.shutdown(ergane_core::protocol::CloseReason::Idle)
        .await;
    core.wait_stopped().await;
}

// 잡는 결함: 폴더 표지가 같은 폴더에서 다시 읽으면 달라지거나 폴더가 아닌 것에 표지가 생긴다.
#[test]
fn folder_mark_is_stable_decimal() {
    let d = tempfile::tempdir().unwrap();
    let a = workspace_store::read_folder_mark(d.path()).unwrap();
    assert_eq!(a, workspace_store::read_folder_mark(d.path()).unwrap());
    for v in [&a.dev, &a.ino, &a.birthtime_ns] {
        assert!(
            !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()),
            "{v}"
        );
    }
    let moved = d.path().with_file_name(format!(
        "{}-moved",
        d.path().file_name().unwrap().to_string_lossy()
    ));
    std::fs::rename(d.path(), &moved).unwrap();
    assert_eq!(
        a,
        workspace_store::read_folder_mark(&moved).unwrap(),
        "이름을 바꿔도 표지는 같다"
    );
    std::fs::write(moved.join("f"), "x").unwrap();
    assert!(workspace_store::read_folder_mark(&moved.join("f")).is_none());
    assert!(workspace_store::read_folder_mark(&moved.join("none")).is_none());
    std::fs::remove_dir_all(&moved).unwrap();
}

// 잡는 결함: 폴더를 다시 잡을 때 워크스페이스의 표지가 지금 폴더 값으로 갱신되지 않거나(폴더를 지우고 같은 경로로 다시 만든
// 경우), 값이 같은데도 `workspace.json`을 다시 쓴다(spec/02 2.6절). 시작 때 채우는 시험은 표지가 있는 것을 건드리지 않는
// 쪽만 본다. 경우: 저장된 표지가 지금 폴더와 다름 → 갱신, 같음 → 파일 그대로.
#[tokio::test]
async fn setting_a_folder_refreshes_a_stale_mark_and_skips_a_same_mark() {
    let t = TestCore::start().await;
    let folder = mkfolder("mark-refresh");
    let f = folder.to_string_lossy().into_owned();
    let mut a = t.host().await;
    let id =
        s(&set(&mut a, &[f.as_str()]).await.unwrap()["workspaces"][0]["workspaceId"]).to_owned();
    let json_path = t.core.paths().workspace_json(&id);

    let mut doc = read_workspace(t.core.paths(), &id, "x").unwrap();
    doc.set_folder_mark(
        &FolderMark {
            dev: "9".into(),
            ino: "9".into(),
            birthtime_ns: "9".into(),
        },
        "2026-01-01T00:00:00.000Z",
    );
    write_workspace(t.core.paths(), &id, &doc).unwrap();
    set(&mut a, &[f.as_str()]).await.unwrap();
    assert_eq!(
        read_workspace(t.core.paths(), &id, "x")
            .unwrap()
            .folder_mark(),
        workspace_store::read_folder_mark(&folder),
        "다른 표지는 지금 폴더 값으로 바뀐다"
    );

    // 원자 쓰기는 새 파일로 바꿔 넣으므로, 같은 내용을 다시 써도 inode가 달라진다. 내용 비교로는 그 재쓰기를 못 잡는다.
    use std::os::unix::fs::MetadataExt as _;
    let stamp = |p: &std::path::Path| {
        let m = std::fs::metadata(p).unwrap();
        (m.ino(), m.mtime(), m.mtime_nsec())
    };
    let before = (std::fs::read(&json_path).unwrap(), stamp(&json_path));
    set(&mut a, &[f.as_str()]).await.unwrap();
    assert_eq!(
        (std::fs::read(&json_path).unwrap(), stamp(&json_path)),
        before,
        "같은 표지면 쓰지 않는다(파일이 그대로: 내용·inode·수정 시각)"
    );
}

// 잡는 결함: 이어받기가 옮기기 전 단계에서 실패하면 폴더를 열지 못하거나 옛 기록을 건드린다. 기대 동작은 새 워크스페이스를
// 만들고 옛 기록은 그대로 두는 것이다(spec/02 2.6절). 옮기기(rename)만 실패시키려고 옛 워크스페이스 폴더에 변경 불가 표시를
// 건다(macOS). 경우: 표지가 같고 저장된 경로가 다른 후보 하나가 있는데 폴더 이름 바꾸기가 거절된다.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn takeover_failure_before_the_move_creates_a_new_workspace() {
    let t = TestCore::start().await;
    let folder = mkfolder("takeover-fails");
    let f = folder.to_string_lossy().into_owned();
    let old_id = "old-takeover-0001";
    let now = "2026-01-01T00:00:00.000Z";
    let mut old = new_doc(old_id, "/nonexistent-zz/old-place", now);
    old.set_folder_mark(&workspace_store::read_folder_mark(&folder).unwrap(), now);
    std::fs::create_dir_all(t.core.paths().workspace_dir(old_id)).unwrap();
    write_workspace(t.core.paths(), old_id, &old).unwrap();
    let old_dir = t.core.paths().workspace_dir(old_id);
    let chflags = |flag: &str| {
        assert!(
            std::process::Command::new("/usr/bin/chflags")
                .args([flag, old_dir.to_str().unwrap()])
                .status()
                .unwrap()
                .success()
        );
    };
    chflags("uchg");

    let mut a = t.host().await;
    let r = set(&mut a, &[f.as_str()]).await;
    chflags("nouchg");
    let new_id = workspace_id(&folder);
    assert_eq!(s(&r.unwrap()["workspaces"][0]["workspaceId"]), new_id);
    assert_eq!(
        read_workspace(t.core.paths(), &new_id, "x")
            .unwrap()
            .workspace_path(),
        Some(folder.to_string_lossy().as_ref()),
        "새 워크스페이스가 만들어졌다"
    );
    assert_eq!(
        read_workspace(t.core.paths(), old_id, "x")
            .unwrap()
            .workspace_path(),
        Some("/nonexistent-zz/old-place"),
        "옛 기록은 그대로다"
    );
}

// 잡는 결함: 목록이 화면이 연 워크스페이스만 주거나 지운 것을 남긴다. 프로젝트 삭제가 세션(서브 포함)이나 워크스페이스 폴더를
// 남기거나 사용자 폴더를 건드린다. 다른 화면이 연 워크스페이스를 그 화면이 저장하고 닫기 전에 지우거나, 저장하지 못했다는데
// 지운다. 지우는 사이의 새 세션이나 지우기 전 목록을 다시 보낸 화면이 워크스페이스를 되살린다. 지운 뒤 같은 폴더를 다시 열 때
// 최초 초기화가 돌지 않는다.
#[tokio::test]
async fn workspace_list_and_delete_cover_every_stored_workspace() {
    let inits = Arc::new(AtomicUsize::new(0));
    let i2 = inits.clone();
    let t = TestCore::start_with(move |r| {
        r.on_workspace_registered(move |_c, _w| {
            let i = i2.clone();
            async move {
                i.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        });
    })
    .await;
    let folder = mkfolder("지울 폴더");
    let f = folder.to_string_lossy().into_owned();
    let mut a = t.host().await;
    let mut b = t.host().await;
    let id = s(&set(&mut a, &[&f]).await.unwrap()["workspaces"][0]["workspaceId"]).to_owned();
    set(&mut b, &[&f]).await.unwrap();
    let (u1, u2, u3) = (
        "11111111-1111-4111-8111-111111111111",
        "22222222-2222-4222-8222-222222222222",
        "33333333-3333-4333-8333-333333333333",
    );
    let mut child = SessionInit::new(u2, Harness::Claude, SessionKind::Shell);
    child.parent_session_id = Some(u1.into());
    for init in [
        SessionInit::new(u1, Harness::Claude, SessionKind::Shell),
        child,
        SessionInit::new(u3, Harness::Codex, SessionKind::Shell),
    ] {
        workspace_store::add_session(&t.core, &id, init)
            .await
            .unwrap();
    }
    let req = json!({ "workspaceId": id });
    let listed = |r: Value| {
        r["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| s(&w["workspaceId"]).to_owned())
            .collect::<Vec<_>>()
    };
    // 목록(workspace.list)은 화면이 열었든 안 열었든 저장소의 워크스페이스를 모두 준다.
    set(&mut a, &[]).await.unwrap();
    assert_eq!(
        listed(a.request("workspace.list", json!({})).await.unwrap()),
        std::slice::from_ref(&id)
    );
    set(&mut a, &[&f]).await.unwrap();

    // 다른 화면이 열고 있으면 먼저 저장을 시킨다. 저장하지 못했다고 하면 아무것도 지우지 않는다.
    send(&mut a, 900, "workspace.delete", req.clone()).await;
    let ask = release_asked(&mut b, "save").await;
    released(&mut b, &ask, &["a.ts"]).await;
    let e = a.wait_reply(900).await.unwrap_err();
    assert_eq!(kind(&e), "busy");
    assert!(e.to_string().contains("a.ts"), "{e}");
    assert_eq!(
        workspace_store::list_sessions(t.core.paths(), &id)
            .unwrap()
            .len(),
        3
    );

    let item = r#"{"kind":"text","title":"t","text":"x"}"#;
    let item = monitor::parse_item("k", item, "2026-01-02T03:04:05.000Z").unwrap();
    monitor::set_item(&t.core, &id, item).await.unwrap();
    // 저장을 마친 뒤에야 닫게 하고, 닫았다는 답 뒤에야 지운다. 그동안에는 새 세션을 받지 않는다.
    send(&mut a, 901, "workspace.delete", req.clone()).await;
    let ask = release_asked(&mut b, "save").await;
    released(&mut b, &ask, &[]).await;
    let ask = release_asked(&mut b, "close").await;
    let create = json!({ "workspacePath": f, "kind": "shell", "cols": 80, "rows": 24 });
    let e = b.request("session.create", create).await.unwrap_err();
    assert_eq!(kind(&e), "busy");
    assert!(t.core.paths().workspace_dir(&id).is_dir());
    released(&mut b, &ask, &[]).await;
    a.wait_reply(901).await.unwrap();
    assert!(
        !t.core.paths().workspace_dir(&id).exists(),
        "워크스페이스 폴더가 지워진다"
    );
    assert!(folder.is_dir(), "사용자 폴더는 그대로");
    let e = a.request("workspace.delete", req).await.unwrap_err();
    assert_eq!(kind(&e), "not-found");
    assert!(listed(a.request("workspace.list", json!({})).await.unwrap()).is_empty());

    // 지우기 전 목록을 다시 보내는 화면(끊겼다 다시 붙은 원격 화면 등)은 지운 것을 되살리지 않는다.
    let stale = json!({ "workspaces": [f], "known": [id] });
    let stale = b.request("host.workspaces.set", stale).await.unwrap();
    assert_eq!(stale["workspaces"][0]["deleted"], true);
    assert!(!t.core.paths().workspace_dir(&id).exists());

    assert_eq!(inits.load(Ordering::SeqCst), 1);
    let again = set(&mut a, &[&f]).await.unwrap();
    assert_eq!(again["workspaces"][0]["workspaceId"], id.as_str());
    assert!(
        monitor::list_items(&t.core, &id).await.unwrap().is_empty(),
        "지운 프로젝트의 모니터 항목이 되살아나지 않는다"
    );
    assert!(
        workspace_store::list_sessions(t.core.paths(), &id)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        inits.load(Ordering::SeqCst),
        2,
        "다시 열면 최초 초기화가 다시 돈다"
    );
}

// 잡는 결함: 답하지 않는 화면 때문에 삭제가 끝나지 않는다. 이 기기의 화면이 답하지 않았는데 지운다. 답하지 않는 원격 화면이나
// 끊긴 화면이 삭제를 막는다.
#[tokio::test]
async fn delete_does_not_wait_forever_for_other_screens() {
    let t = TestCore::start().await;
    let folder = mkfolder("답 없는 화면");
    let f = folder.to_string_lossy().into_owned();
    let mut a = t.host().await;
    let id = s(&set(&mut a, &[&f]).await.unwrap()["workspaces"][0]["workspaceId"]).to_owned();
    let req = json!({ "workspaceId": id });

    t.core.set_release_limit(Duration::from_millis(200));
    let mut local = t.host().await;
    set(&mut local, &[&f]).await.unwrap();
    let e = a
        .request("workspace.delete", req.clone())
        .await
        .unwrap_err();
    assert_eq!(kind(&e), "busy");
    assert!(t.core.paths().workspace_dir(&id).is_dir());
    set(&mut local, &[]).await.unwrap();

    let mut remote = common::Client::connect(&t.sock()).await;
    remote
        .hello(json!({
            "client": "host", "app": "desktop", "remote": true, "clientId": "other-machine",
            "version": ergane_core::VERSION, "protocol": ergane_core::protocol::PROTOCOL,
        }))
        .await
        .unwrap();
    set(&mut remote, &[&f]).await.unwrap();
    a.request("workspace.delete", req.clone()).await.unwrap();
    assert!(!t.core.paths().workspace_dir(&id).exists());

    // 끊긴 화면은 시한을 다 기다리지 않는다(답을 받는 시한 10초보다 긴 시한을 둔다).
    t.core.set_release_limit(Duration::from_secs(60));
    set(&mut remote, &[]).await.unwrap();
    set(&mut a, &[&f]).await.unwrap();
    let mut gone = t.host().await;
    set(&mut gone, &[&f]).await.unwrap();
    send(&mut a, 900, "workspace.delete", req).await;
    release_asked(&mut gone, "save").await;
    drop(gone);
    a.wait_reply(900).await.unwrap();
}
