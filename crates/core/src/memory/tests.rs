//! core를 거치는 기억 동작: 쓰기 거절, 워크스페이스 첫 등록, 목차 다시 쓰기, 읽기 기록.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde_json::json;

use super::store::{self, Side};
use super::write::{self, WriteCaller, WriteFields, WriteRequest};
use crate::core::Core;
use crate::error::ErrorKind;
use crate::paths::{HomeEnv, Paths};
use crate::registry::{Registry, WorkspaceRegistered};
use crate::types::MemoryScope;

fn core_in(home: &Path) -> Core {
    let env = HomeEnv::isolated(home);
    let paths = Paths::new(&env, false);
    Core::new(
        env,
        paths,
        "0.0.0-test".into(),
        BTreeMap::new(),
        Duration::from_secs(5),
        Registry::new(),
    )
}

/// 기억 폴더 아래 파일 전부(경로 → 내용).
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(d: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            if e.file_type().unwrap().is_dir() {
                out.insert(format!("{}/", e.path().display()), vec![]);
                walk(&e.path(), out);
            } else {
                out.insert(
                    e.path().display().to_string(),
                    std::fs::read(e.path()).unwrap(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, &mut out);
    out
}

fn add(scope: Option<&str>, name: &str) -> WriteRequest {
    WriteRequest::Add {
        scope: scope.map(str::to_owned),
        fields: WriteFields {
            name: Some(name.into()),
            description: Some("설명".into()),
            memory_type: Some("feedback".into()),
            body: Some("본문".into()),
        },
    }
}

// 잡는 결함: 서브 세션·세션 자리를 모르는 호출·잘못된 인자의 쓰기가 기억 파일이나 프로필 골격을 남긴다. 거절 종류가 섞여
// CLI가 종료 코드를 잘못 고른다.
#[tokio::test]
async fn refused_writes_change_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path());
    let ws = core.paths().workspace_dir("p-1234");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        ws.join("workspace.json"),
        json!({
            "workspacePath": tmp.path().join("no-such-repo"),
            "sessions": [
                { "sessionId": "main" },
                { "sessionId": "sub", "parentSessionId": "main" },
            ],
        })
        .to_string(),
    )
    .unwrap();
    let caller = |sid: Option<&str>| WriteCaller {
        workspace_dir: ws.clone(),
        session_id: sid.map(str::to_owned),
    };
    let global = core.paths().global_dir();
    let before = snapshot(&global);

    let cases = [
        (
            caller(Some("sub")),
            add(Some("project"), "a"),
            ErrorKind::NotAllowed,
            write::SUB_REFUSAL,
        ),
        (
            caller(None),
            add(Some("global"), "a"),
            ErrorKind::NotAllowed,
            write::NO_SESSION_REFUSAL,
        ),
        (
            caller(Some("main")),
            add(None, "a"),
            ErrorKind::Invalid,
            write::SCOPE_MISSING,
        ),
        (
            caller(Some("main")),
            add(Some("global"), "Bad"),
            ErrorKind::Invalid,
            "--name은 소문자·한글·숫자를 하이픈으로 이은 것이다 (예: release-flow)",
        ),
        (
            caller(Some("main")),
            WriteRequest::Delete {
                target: Some("nope".into()),
            },
            ErrorKind::NotFound,
            "\"nope\"에 해당하는 기억이 없다",
        ),
    ];
    for (c, req, kind, msg) in cases {
        let e = write::write(&core, &c, req).await.unwrap_err();
        assert_eq!((e.kind, e.message.as_str()), (kind, msg));
        assert_eq!(snapshot(&global), before, "{msg}");
    }

    // 메인 세션은 쓴다. 다른 자리에 같은 이름이 있으면 거절하고 프로젝트 골격도 만들지 않는다.
    let out = write::write(&core, &caller(Some("main")), add(Some("global"), "a"))
        .await
        .unwrap();
    assert_eq!(out, "기억을 썼다 (a, 전역).");
    let before = snapshot(&global);
    let e = write::write(&core, &caller(Some("main")), add(Some("project"), "a"))
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Invalid);
    assert_eq!(snapshot(&global), before);
}

fn git(dir: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

// 잡는 결함: 원격이 생긴 저장소의 경로 키 기억이 새 키 자리로 옮겨지지 않거나 `workspaces.json`이 옮기기 전 자리에 남는다.
// 실패를 성공으로 돌려 다음 등록 때 다시 해 보지 않는다.
#[tokio::test]
async fn registration_adopts_path_keyed_project_then_records_path() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(&tmp.path().join("home"));
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(
        &repo,
        &["remote", "add", "origin", "git@github.com:acme/Repo.git"],
    );
    let path_key = crate::git_remote::profile_id_for_path(&repo);
    let old_docs = core.paths().project_docs_dir(&path_key);
    std::fs::create_dir_all(&old_docs).unwrap();
    std::fs::write(old_docs.join("keep.md"), "memo\n").unwrap();

    let w = WorkspaceRegistered {
        workspace_id: "repo-1234".into(),
        workspace_path: repo.clone(),
    };
    super::on_workspace_registered(core.clone(), w.clone())
        .await
        .unwrap();
    let key = crate::git_remote::resolve_project_profile_id(&repo).await;
    assert_ne!(key, path_key);
    assert!(!core.paths().project_dir(&path_key).exists());
    assert_eq!(
        std::fs::read_to_string(core.paths().project_docs_dir(&key).join("keep.md")).unwrap(),
        "memo\n"
    );
    let want = format!(
        "{}\n",
        serde_json::to_string_pretty(&json!({ "workspaces": [repo.to_string_lossy()] })).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(core.paths().project_workspaces_json(&key)).unwrap(),
        want
    );

    // 프로젝트 폴더 자리를 쓸 수 없으면 Err(다음 등록 때 다시 불린다).
    let other = tempfile::tempdir().unwrap();
    let core = core_in(other.path());
    std::fs::create_dir_all(core.paths().global_dir()).unwrap();
    std::fs::write(core.paths().projects_dir(), "not a folder").unwrap();
    assert!(super::on_workspace_registered(core, w).await.is_err());
}

// 잡는 결함: 내용이 같은데 목차를 다시 써서 감시기가 쓸데없이 깨거나, 프로젝트 기억 폴더가 없는데 목차와 폴더를 만든다.
#[test]
fn index_is_not_rewritten_when_same_and_not_created_without_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::new(&HomeEnv::isolated(tmp.path()), false);
    let g = Side::global();
    std::fs::create_dir_all(g.docs_dir(&paths)).unwrap();
    let index = store::sync_index(&paths, &g).unwrap().unwrap();
    assert_eq!(
        std::fs::read_to_string(&index).unwrap(),
        "(no entries yet)\n"
    );
    let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    std::fs::File::options()
        .write(true)
        .open(&index)
        .unwrap()
        .set_modified(old)
        .unwrap();
    store::sync_index(&paths, &g).unwrap();
    assert_eq!(std::fs::metadata(&index).unwrap().modified().unwrap(), old);

    let p = Side::project("absent-1234");
    assert_eq!(store::sync_index(&paths, &p).unwrap(), None);
    assert!(!p.dir(&paths).exists());
}

// 잡는 결함: 읽기 기록 줄의 칸 이름·순서·자리 표기가 바뀌어 기록을 읽는 쪽이 깨진다.
#[test]
fn read_log_line_shape() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::new(&HomeEnv::isolated(tmp.path()), false);
    store::append_read_log(
        &paths,
        "a-b",
        MemoryScope::Project,
        "2026-01-02T03:04:05.000Z",
    );
    store::append_read_log(&paths, "c", MemoryScope::Global, "2026-01-02T03:04:06.000Z");
    assert_eq!(
        std::fs::read_to_string(paths.memory_reads_jsonl()).unwrap(),
        "{\"id\":\"a-b\",\"scope\":\"project\",\"at\":\"2026-01-02T03:04:05.000Z\"}\n\
         {\"id\":\"c\",\"scope\":\"global\",\"at\":\"2026-01-02T03:04:06.000Z\"}\n"
    );
}

// 잡는 결함: 화면 목록이 목차와 다른 순서(고정 먼저·유형 순·이름 순)로 오거나, 고정 토글이 파일·목록에 반영되지 않거나,
// 프로젝트 기억을 워크스페이스 없이 읽으려 할 때 엉뚱한 자리를 본다.
#[tokio::test]
async fn panel_requests_list_pin_and_read() {
    use crate::protocol::ClientKind;
    use crate::registry::{ConnInfo, Ctx};

    let tmp = tempfile::tempdir().unwrap();
    let mut r = Registry::new();
    super::register(&mut r);
    let call = |name: &str| r.requests.get(name).unwrap().f.clone();
    let (list, pin, read) = (
        call("memory.list"),
        call("memory.setPinned"),
        call("memory.read"),
    );
    let env = HomeEnv::isolated(tmp.path());
    let paths = Paths::new(&env, false);
    let core = Core::new(
        env,
        paths.clone(),
        "0".into(),
        BTreeMap::new(),
        Duration::from_secs(5),
        r,
    );
    let ws = paths.workspace_dir("w-1");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        ws.join("workspace.json"),
        json!({ "workspacePath": tmp.path().join("no-repo") }).to_string(),
    )
    .unwrap();
    let g = Side::global();
    for (name, ty) in [("b", "user"), ("a", "reference"), ("c", "user")] {
        let input = store::AddInput {
            name: name.into(),
            description: "d".into(),
            memory_type: super::format::parse_type(ty).unwrap(),
            body: "x".into(),
        };
        store::add(
            &paths,
            &g,
            std::slice::from_ref(&g),
            &input,
            "2026-01-01T00:00:00.000Z",
        )
        .unwrap();
    }
    let ctx = || {
        Ctx::new(
            core.clone(),
            ConnInfo {
                conn_id: 1,
                kind: ClientKind::Host,
                host_id: None,
                app: None,
                app_version: None,
                session: None,
            },
            None,
        )
    };
    pin(
        ctx(),
        json!({ "scope": "global", "name": "a", "pinned": true }),
    )
    .await
    .unwrap();
    let out = list(ctx(), json!({ "workspaceId": "w-1" })).await.unwrap();
    let names: Vec<(&str, bool)> = out["global"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["name"].as_str().unwrap(), e["pinned"].as_bool().unwrap()))
        .collect();
    assert_eq!(names, [("a", true), ("b", false), ("c", false)]);
    assert_eq!(out["project"], json!([]));
    assert!(store::sync_index(&paths, &g).unwrap().is_some());
    assert!(
        std::fs::read_to_string(g.index_path(&paths))
            .unwrap()
            .starts_with("#### Pinned\n\n- a — d\n")
    );

    let doc = read(ctx(), json!({ "scope": "global", "name": "b" }))
        .await
        .unwrap();
    assert_eq!(
        (doc["body"].as_str(), doc["scope"].as_str()),
        (Some("x"), Some("global"))
    );
    let e = read(ctx(), json!({ "scope": "project", "name": "b" }))
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Invalid);
}

fn global_paths(home: &Path) -> (Paths, Side) {
    let paths = Paths::new(&HomeEnv::isolated(home), false);
    let g = Side::global();
    std::fs::create_dir_all(g.docs_dir(&paths)).unwrap();
    (paths, g)
}

fn input(name: &str) -> store::AddInput {
    store::AddInput {
        name: name.into(),
        description: "설명".into(),
        memory_type: crate::types::MemoryType::Feedback,
        body: "본문".into(),
    }
}

const T: &str = "2026-01-02T03:04:05.000Z";

// 잡는 결함(검토 2-3 둘째): 머리말 없는 사용자 파일 `docs/notes.md`가 있는데 `notes`를 추가하면 그 파일을 덮는다.
#[test]
fn add_refuses_existing_file_without_header() {
    let tmp = tempfile::tempdir().unwrap();
    let (paths, g) = global_paths(tmp.path());
    let file = g.docs_dir(&paths).join("notes.md");
    std::fs::write(&file, "# 사용자 메모\n").unwrap();
    let e = store::add(&paths, &g, std::slice::from_ref(&g), &input("notes"), T).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Invalid);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "# 사용자 메모\n");
}

// 잡는 결함(검토 2-3 둘째): 파일 이름과 머리말 이름이 다른 기억을 이름 변경 없이 고치면 머리말 이름의 파일을 새로 쓰거나
// 그 자리의 다른 파일을 덮는다.
#[test]
fn update_without_rename_rewrites_the_read_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (paths, g) = global_paths(tmp.path());
    let docs = g.docs_dir(&paths);
    std::fs::write(
        docs.join("other-file.md"),
        "---\nname: x\ndescription: d\nmetadata:\n  type: user\n---\n\nold\n",
    )
    .unwrap();
    std::fs::write(docs.join("x.md"), "keep\n").unwrap();
    let patch = store::Patch {
        body: Some("new".into()),
        ..Default::default()
    };
    store::update(&paths, std::slice::from_ref(&g), "x", &patch).unwrap();
    assert_eq!(
        std::fs::read_to_string(docs.join("x.md")).unwrap(),
        "keep\n"
    );
    assert!(
        std::fs::read_to_string(docs.join("other-file.md"))
            .unwrap()
            .ends_with("\n\nnew\n")
    );
}

// 잡는 결함(검토 2-3 둘째): 이름을 바꿀 때 새 이름 자리에 머리말 없는 파일이 있으면 덮고 옛 파일도 지운다.
#[test]
fn rename_refuses_occupied_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let (paths, g) = global_paths(tmp.path());
    let docs = g.docs_dir(&paths);
    store::add(&paths, &g, std::slice::from_ref(&g), &input("x"), T).unwrap();
    std::fs::write(docs.join("y.md"), "keep\n").unwrap();
    let before = snapshot(&docs);
    let patch = store::Patch {
        name: Some("y".into()),
        ..Default::default()
    };
    let e = store::update(&paths, std::slice::from_ref(&g), "x", &patch).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Invalid);
    assert_eq!(snapshot(&docs), before);
}

// 잡는 결함(검토 2-3 셋째): core가 떠 있는 동안 로컬 저장소에 origin이 생기면 읽기가 새 origin 키 자리를 보고, 경로 키
// 자리의 기존 기억이 목록에서 사라진다.
#[tokio::test]
async fn origin_added_while_running_is_adopted_on_read() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(&tmp.path().join("home"));
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    let ws = core.paths().workspace_dir("repo-1234");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        ws.join("workspace.json"),
        json!({ "workspacePath": repo }).to_string(),
    )
    .unwrap();
    let path_side = Side::project(crate::git_remote::profile_id_for_path(&repo));
    let paths = core.paths().clone();
    store::add(
        &paths,
        &path_side,
        std::slice::from_ref(&path_side),
        &input("kept"),
        T,
    )
    .unwrap();
    let names = |v: Option<Vec<super::MemoryRecord>>| -> Vec<String> {
        v.unwrap().iter().map(|r| r.name().to_owned()).collect()
    };
    let read = || super::list_for_cli(&core, &ws, MemoryScope::Project);
    assert_eq!(names(read().await), ["kept"]);

    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/repo.git",
        ],
    );
    assert_eq!(names(read().await), ["kept"]);
    assert!(!path_side.dir(&paths).exists());
}

/// 로컬 저장소(origin 없음)와 그 워크스페이스 기록, 경로 키 프로젝트 기억 하나.
fn local_repo(core: &Core, root: &Path) -> (std::path::PathBuf, std::path::PathBuf, Side) {
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    let ws = core.paths().workspace_dir("repo-1234");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        ws.join("workspace.json"),
        json!({ "workspacePath": repo, "sessions": [{ "sessionId": "main" }] }).to_string(),
    )
    .unwrap();
    let path_side = Side::project(crate::git_remote::profile_id_for_path(&repo));
    store::add(
        core.paths(),
        &path_side,
        std::slice::from_ref(&path_side),
        &input("kept"),
        T,
    )
    .unwrap();
    (repo, ws, path_side)
}

// 잡는 결함(재검토 2-3 셋째): 쓰기 A가 경로 키를 정한 뒤, 다른 조회 B가 origin을 보고 폴더를 새 키로 옮기면, A가 옛 키 자리에
// 프로필을 다시 만들고 성공해 새 기억이 패널에서 숨는다. A가 키를 정한 자리에서 멈추게 하는 장벽으로 순서를 고정한다.
#[tokio::test]
async fn key_switch_cannot_slip_between_key_and_write() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(&tmp.path().join("home"));
    let (repo, ws, path_side) = local_repo(&core, tmp.path());
    let caller = WriteCaller {
        workspace_dir: ws.clone(),
        session_id: Some("main".into()),
    };
    let (keyed_tx, keyed_rx) = tokio::sync::oneshot::channel::<()>();
    let (go_tx, go_rx) = tokio::sync::oneshot::channel::<()>();
    let a = {
        let core = core.clone();
        tokio::spawn(async move {
            write::write_with_hook(&core, &caller, add(Some("project"), "fresh"), async move {
                keyed_tx.send(()).unwrap();
                go_rx.await.unwrap();
            })
            .await
        })
    };
    keyed_rx.await.unwrap();
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/repo.git",
        ],
    );
    let mut b = {
        let core = core.clone();
        let ws = ws.clone();
        tokio::spawn(async move { super::list_for_cli(&core, &ws, MemoryScope::Project).await })
    };
    // B는 A가 키를 정하고 쓰기를 마칠 때까지 기억 줄에 들어오지 못해야 한다(옛 구현은 여기서 B가 먼저 끝난다).
    let early = tokio::time::timeout(Duration::from_millis(500), &mut b).await;
    go_tx.send(()).unwrap();
    a.await.unwrap().unwrap();
    if early.is_err() {
        b.await.unwrap();
    }

    let names: Vec<String> = super::list_for_cli(&core, &ws, MemoryScope::Project)
        .await
        .unwrap()
        .iter()
        .map(|r| r.name().to_owned())
        .collect();
    assert_eq!(names, ["fresh", "kept"]);
    assert!(
        !path_side.dir(core.paths()).exists(),
        "옛 키 자리가 다시 생겼다"
    );
}

// 잡는 결함(재검토 2-3 셋째): 경로 키 폴더를 새 키로 옮기지 못했는데 새 키로 진행해, 기존 기억이 안 보이고 새 키 자리가 생겨
// 다음 이전도 막힌다. 옮기지 못하면 옛 키를 쓴다.
#[tokio::test]
async fn failed_adoption_keeps_using_path_key() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(&tmp.path().join("home"));
    let (repo, ws, path_side) = local_repo(&core, tmp.path());
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/repo.git",
        ],
    );
    let projects = core.paths().projects_dir();
    std::fs::set_permissions(&projects, std::fs::Permissions::from_mode(0o555)).unwrap();
    let caller = WriteCaller {
        workspace_dir: ws.clone(),
        session_id: Some("main".into()),
    };
    let r = write::write(&core, &caller, add(Some("project"), "fresh")).await;
    let listed = super::list_for_cli(&core, &ws, MemoryScope::Project).await;
    std::fs::set_permissions(&projects, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(r.unwrap(), "기억을 썼다 (fresh, 프로젝트).");
    let names: Vec<String> = listed
        .unwrap()
        .iter()
        .map(|r| r.name().to_owned())
        .collect();
    assert_eq!(names, ["fresh", "kept"]);
    assert!(path_side.docs_dir(core.paths()).join("fresh.md").exists());
    assert_eq!(
        std::fs::read_dir(&projects).unwrap().count(),
        1,
        "새 키 자리를 만들지 않는다"
    );
}

// 잡는 결함(재검토 2-3 둘째): 옛 형식 이전이 끊긴 채 프로젝트 기억이 origin 키로 옮겨지면, 다음 재개가 옛 경로를 건너뛰고
// 남은 원본을 새 이전으로 다시 배정해 같은 기억이 둘이 된다.
#[tokio::test]
async fn pending_journal_follows_adopted_project() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(&tmp.path().join("home"));
    let (repo, ws, path_side) = local_repo(&core, tmp.path());
    let docs = path_side.docs_dir(core.paths());
    std::fs::create_dir_all(docs.join("workflows")).unwrap();
    for n in ["a-0aaaaaa", "b-0bbbbbb"] {
        std::fs::write(
            docs.join(format!("workflows/{n}.md")),
            format!("# t\n\n## Summary\n\n{n}\n\n## Details\n\n본문\n"),
        )
        .unwrap();
    }
    let stop = |s: super::migrate::Stop| s == super::migrate::Stop::AfterWrite(0);
    assert!(super::migrate::migrate_with(core.paths(), "20260102-030405", &stop).is_err());
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/repo.git",
        ],
    );
    super::list_for_cli(&core, &ws, MemoryScope::Project)
        .await
        .unwrap();
    super::migrate::migrate_legacy(core.paths(), "20990101-000000").unwrap();

    let names: Vec<String> = super::list_for_cli(&core, &ws, MemoryScope::Project)
        .await
        .unwrap()
        .iter()
        .map(|r| r.name().to_owned())
        .collect();
    assert_eq!(names, ["a", "b", "kept"]);
    assert!(!core.paths().migrate_backup_dir("20990101-000000").exists());
}

/// `repo`의 git 설정이 FIFO를 include하게 한다. 이 FIFO를 쓰기로 연 쪽이 닫기 전까지 그 저장소의 `git config` 조회는 멈춘다.
fn block_git_config(repo: &Path) -> std::path::PathBuf {
    let fifo = repo.join(".git/block.fifo");
    let ok = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success();
    assert!(ok, "mkfifo");
    let config = repo.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(&format!("[include]\n\tpath = {}\n", fifo.display()));
    std::fs::write(&config, text).unwrap();
    fifo
}

/// git이 FIFO를 읽기로 열 때까지(= 조회가 그 자리에서 멈출 때까지) 기다리고, 쓰기 끝을 준다. 떨어뜨리면 git이 이어 간다.
async fn git_stuck_on(fifo: std::path::PathBuf) -> std::fs::File {
    let open = tokio::task::spawn_blocking(move || {
        std::fs::OpenOptions::new().write(true).open(fifo).unwrap()
    });
    tokio::time::timeout(Duration::from_secs(10), open)
        .await
        .expect("git 조회가 시작되지 않았다")
        .unwrap()
}

/// 조회가 이미 읽은 설정은 그대로 두고, 다음 조회부터 FIFO 없이 origin이 보이게 설정 파일을 바꿔 끼운다.
fn swap_in_origin(repo: &Path) {
    let config = repo.join(".git/config");
    let text = std::fs::read_to_string(&config).unwrap();
    let kept = text.split("[include]").next().unwrap().to_owned();
    let tmp = repo.join(".git/config.swap");
    std::fs::write(
        &tmp,
        kept + "[remote \"origin\"]\n\turl = https://github.com/acme/repo.git\n",
    )
    .unwrap();
    std::fs::rename(tmp, config).unwrap();
}

fn names_of(v: Option<Vec<super::MemoryRecord>>) -> Vec<String> {
    v.unwrap().iter().map(|r| r.name().to_owned()).collect()
}

// 잡는 결함(묶음 A 6): 기억 조회가 기억 줄을 쥔 채 git config(최대 3초)를 불러 그동안 다른 기억 작업이 모두 선다. 그리고
// 조회를 줄 밖으로 뺀 뒤 줄 안에서 키 상태를 다시 보지 않으면, 조회와 줄 사이에 다른 작업이 경로 키 폴더를 origin 키로
// 옮겼을 때 낡은 경로 키로 읽어 기존 기억이 사라져 보인다.
#[tokio::test(flavor = "multi_thread")]
async fn key_lookup_runs_outside_the_lane_and_is_rechecked() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(&tmp.path().join("home"));
    let (repo, ws, path_side) = local_repo(&core, tmp.path());
    let fifo = block_git_config(&repo);
    let mut reader = {
        let (core, ws) = (core.clone(), ws.clone());
        tokio::spawn(async move { super::list_for_cli(&core, &ws, MemoryScope::Project).await })
    };
    let writer = git_stuck_on(fifo).await;
    // 읽기의 조회가 멈춘 동안 origin이 생기고, 첫 등록이 경로 키 폴더를 origin 키로 옮긴다(기억 줄이 비어 있어야 끝난다).
    swap_in_origin(&repo);
    let register = super::on_workspace_registered(
        core.clone(),
        WorkspaceRegistered {
            workspace_id: "repo-1234".into(),
            workspace_path: repo.clone(),
        },
    );
    tokio::select! {
        r = register => r.unwrap(),
        _ = &mut reader => panic!("조회가 멈춘 동안 기억 줄이 잡혀 있었다"),
    }
    assert!(!path_side.dir(core.paths()).exists());
    drop(writer);
    assert_eq!(names_of(reader.await.unwrap()), ["kept"]);
}

// 잡는 결함(묶음 A 6): 워크스페이스 첫 등록이 기억 줄을 쥔 채 git config를 불러 그동안 다른 기억 작업이 선다.
// 다른 기억 작업은 다른 저장소의 기억 읽기다(그도 조회를 한 번 하므로, 줄이 막혀 있었다면 등록보다 늦게 끝난다).
#[tokio::test(flavor = "multi_thread")]
async fn registration_key_lookup_runs_outside_the_lane() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(&tmp.path().join("home"));
    let (repo, _ws, _side) = local_repo(&core, tmp.path());
    let other = tmp.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    git(&other, &["init", "-q"]);
    let other_ws = core.paths().workspace_dir("other-5678");
    std::fs::create_dir_all(&other_ws).unwrap();
    std::fs::write(
        other_ws.join("workspace.json"),
        json!({ "workspacePath": other }).to_string(),
    )
    .unwrap();
    let fifo = block_git_config(&repo);
    let mut register = tokio::spawn(super::on_workspace_registered(
        core.clone(),
        WorkspaceRegistered {
            workspace_id: "repo-1234".into(),
            workspace_path: repo.clone(),
        },
    ));
    let writer = git_stuck_on(fifo).await;
    tokio::select! {
        sides = super::sides_for_workspace_dir(&core, &other_ws) => assert_eq!(sides.len(), 2),
        _ = &mut register => panic!("조회가 멈춘 동안 기억 줄이 잡혀 있었다"),
    }
    drop(writer);
    register.await.unwrap().unwrap();
}

// 잡는 결함(묶음 A 6): 조회를 줄 밖으로 뺀 뒤 줄 안에서 워크스페이스 위치를 다시 보지 않아, 조회 중 이어받기가 기록 경로를
// 바꾸면 옛 저장소의 키로 읽고 쓴다.
#[tokio::test(flavor = "multi_thread")]
async fn moved_workspace_path_is_rechecked_in_the_lane() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(&tmp.path().join("home"));
    let (repo, ws, _side) = local_repo(&core, tmp.path());
    let other = tmp.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    git(&other, &["init", "-q"]);
    let other_side = Side::project(crate::git_remote::profile_id_for_path(&other));
    store::add(
        core.paths(),
        &other_side,
        std::slice::from_ref(&other_side),
        &input("moved"),
        T,
    )
    .unwrap();
    let fifo = block_git_config(&repo);
    let reader = {
        let (core, ws) = (core.clone(), ws.clone());
        tokio::spawn(async move { super::list_for_cli(&core, &ws, MemoryScope::Project).await })
    };
    let writer = git_stuck_on(fifo).await;
    std::fs::write(
        ws.join("workspace.json"),
        json!({ "workspacePath": other, "sessions": [{ "sessionId": "main" }] }).to_string(),
    )
    .unwrap();
    drop(writer);
    assert_eq!(names_of(reader.await.unwrap()), ["moved"]);
}

// 잡는 결함(묶음 A 수정 3): 빈 프로젝트에서 첫 쓰기 A가 origin 없음(경로 키)으로 조회한 직후, origin이 생기고 둘째 쓰기 B가
// origin 키 폴더를 처음 만든다. 줄 안 재확인이 키 폴더의 최초 생성을 보지 못하면 A가 옛 경로 키 자리에 써서 두 자리로
// 갈리고, 이후 자동 이전도 되지 않는다(origin 키 자리가 이미 있다).
#[tokio::test(flavor = "multi_thread")]
async fn first_origin_key_folder_is_seen_by_the_recheck() {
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
    let path_side = Side::project(crate::git_remote::profile_id_for_path(&repo));
    let caller = WriteCaller {
        workspace_dir: ws.clone(),
        session_id: Some("main".into()),
    };
    let fifo = block_git_config(&repo);
    let first = {
        let (core, caller) = (core.clone(), caller.clone());
        tokio::spawn(
            async move { write::write(&core, &caller, add(Some("project"), "first")).await },
        )
    };
    let writer = git_stuck_on(fifo).await;
    swap_in_origin(&repo);
    write::write(&core, &caller, add(Some("project"), "second"))
        .await
        .unwrap();
    drop(writer);
    first.await.unwrap().unwrap();
    assert_eq!(
        names_of(super::list_for_cli(&core, &ws, MemoryScope::Project).await),
        ["first", "second"]
    );
    assert!(
        !path_side.dir(core.paths()).exists(),
        "옛 경로 키 자리에 썼다"
    );
}
