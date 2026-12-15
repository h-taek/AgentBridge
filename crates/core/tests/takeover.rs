//! 이어받기(작업 2-1) 통합 시험: 이름 바꿈·이동·후보 둘·표지 못 읽음·끊긴 이어받기를 TS 정답(golden)과 대조하고,
//! 실제 git worktree 연결 복구를 확인한다.
//!
//! 장면은 실행마다 새 임시 폴더에서 돈다. id·프로젝트 기억 키는 경로로 정해지므로 정답과 같은 자리표시(`<id:이름>`·`<key:이름>`·`<base>`)로
//! 바꿔 비교한다.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use agentbridge_core::git_remote::{self, ProjectProfileKey};
use agentbridge_core::harness::Harness;
use agentbridge_core::paths::{HomeEnv, Paths};
use agentbridge_core::registry::BoxFuture;
use agentbridge_core::takeover::{
    SystemDeps, TakeoverDeps, TakeoverResult, take_over_renamed_workspace,
};
use agentbridge_core::types::{FolderMark, SessionKind};
use agentbridge_core::workspace_id::{canonical_workspace_path, workspace_id};
use agentbridge_core::workspace_store::{
    SessionInit, new_doc, read_folder_mark, read_raw, write_raw, write_workspace,
};
use serde_json::{Value, json};

const U1: &str = "11111111-1111-4111-8111-111111111111";
const T1: &str = "2026-02-01T00:00:00.000Z";

struct Recording {
    calls: Mutex<Vec<(PathBuf, Vec<PathBuf>)>>,
}

impl TakeoverDeps for Recording {
    fn now(&self) -> String {
        "2026-02-02T00:00:00.000Z".into()
    }
    fn read_folder_mark(&self, f: &Path) -> Option<FolderMark> {
        read_folder_mark(f)
    }
    fn repair_worktrees(
        &self,
        repo: &Path,
        trees: Vec<PathBuf>,
    ) -> BoxFuture<'_, Result<(), String>> {
        self.calls.lock().unwrap().push((repo.to_path_buf(), trees));
        Box::pin(async { Ok(()) })
    }
    fn resolve_project_profile(&self, cwd: &Path) -> BoxFuture<'_, ProjectProfileKey> {
        let k = git_remote::key_from_origin(cwd, None);
        Box::pin(async move { k })
    }
}

struct Scene {
    base: PathBuf,
    store: PathBuf,
    paths: Paths,
}

fn new_scene(root: &Path, name: &str) -> Scene {
    let base = root.join(name);
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("projects")).unwrap();
    // 저장 루트는 `<HOME>/agentbridge`다. 정답의 `store`에 해당한다.
    let paths = Paths::new(&HomeEnv::isolated(&base.join("h")), false);
    std::fs::create_dir_all(paths.workspaces_dir()).unwrap();
    Scene {
        base,
        store: paths.root().to_path_buf(),
        paths,
    }
}

fn seed(sc: &Scene, old_dir: &Path) -> String {
    std::fs::create_dir_all(old_dir).unwrap();
    let canon = canonical_workspace_path(old_dir);
    let id = workspace_id(Path::new(&canon));
    std::fs::create_dir_all(sc.paths.sessions_dir(&id)).unwrap();
    let mut d = new_doc(&id, &canon, T1);
    d.set_folder_mark(&read_folder_mark(Path::new(&canon)).unwrap(), T1);
    d.add_session(&SessionInit::new(U1, Harness::Claude, SessionKind::Cli), T1)
        .unwrap();
    std::fs::create_dir_all(sc.paths.session_dir(&id, U1)).unwrap();
    write_workspace(&sc.paths, &id, &d).unwrap();
    std::fs::write(
        sc.paths.workspace_dir(&id).join("turns.jsonl"),
        "{\"id\":\"t1\"}\n{\"id\":\"한글\"}\n",
    )
    .unwrap();
    std::fs::write(sc.paths.replay_log(&id, U1), "abc").unwrap();
    let key = git_remote::profile_id_for_path(Path::new(&canon));
    std::fs::create_dir_all(sc.paths.project_dir(&key)).unwrap();
    std::fs::write(sc.paths.project_index(&key), "# 기억\n").unwrap();
    id
}

fn list_tree(dir: &Path) -> Vec<String> {
    fn walk(d: &Path, root: &Path, out: &mut Vec<String>) {
        let mut es: Vec<_> = std::fs::read_dir(d).unwrap().flatten().collect();
        es.sort_by_key(|e| e.file_name());
        for e in es {
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            if p.is_dir() && !p.is_symlink() {
                out.push(format!("{rel}/"));
                walk(&p, root, out);
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = vec![];
    walk(dir, dir, &mut out);
    out
}

fn mask_marks(s: &str) -> String {
    regex::Regex::new(r#""(dev|ino|birthtimeNs)": "\d+""#)
        .unwrap()
        .replace_all(s, r#""$1": "<$1>""#)
        .into_owned()
}

fn result_json(r: &TakeoverResult, base: &Path) -> Value {
    let rel = |s: &str| s.replace(&base.to_string_lossy().into_owned(), "<base>");
    match r {
        TakeoverResult::None => json!({"kind": "none"}),
        TakeoverResult::TookOver { from_id, to_id } => {
            json!({"kind": "took-over", "fromId": from_id, "toId": to_id})
        }
        TakeoverResult::Resumed { to_id } => json!({"kind": "resumed", "toId": to_id}),
        TakeoverResult::Ambiguous { candidates } => {
            let mut c = candidates.clone();
            c.sort();
            json!({"kind": "ambiguous", "candidates": c})
        }
        TakeoverResult::Failed { step, error } => {
            json!({"kind": "failed", "step": step, "error": rel(error)})
        }
    }
}

/// 장면을 차려 `(열 폴더, 자리표시 이름 → 폴더)`를 돌려준다. 자리표시(`<id:이름>`·`<key:이름>`)는 정답 파일과 같은 규칙이다.
fn run_setup(sc: &Scene, name: &str) -> (PathBuf, Vec<(&'static str, PathBuf)>) {
    let p = |rel: &str| sc.base.join("projects").join(rel);
    match name {
        "rename" => {
            let old = p("old name");
            let id = seed(sc, &old);
            let new = p("새 이름");
            std::fs::rename(&old, &new).unwrap();
            std::fs::create_dir_all(sc.paths.tree_dir(&id, "sub-1")).unwrap();
            std::fs::create_dir_all(sc.paths.tree_dir(&id, ".hidden")).unwrap();
            (new.clone(), vec![("old", p("old name")), ("new", new)])
        }
        "move" => {
            let old = p("proj");
            seed(sc, &old);
            std::fs::create_dir_all(p("deeper")).unwrap();
            let new = p("deeper/proj");
            std::fs::rename(&old, &new).unwrap();
            (new.clone(), vec![("old", old), ("new", new)])
        }
        "unreadable-mark" => {
            seed(sc, &p("proj"));
            (p("does-not-exist"), vec![("old", p("proj"))])
        }
        "same-path" => {
            let old = p("proj");
            seed(sc, &old);
            (old.clone(), vec![("old", old)])
        }
        "two-candidates" => {
            let old = p("proj");
            let id = seed(sc, &old);
            let copy = sc.paths.workspace_dir("copy-0000");
            copy_dir(&sc.paths.workspace_dir(&id), &copy);
            let mut m = read_raw(&copy.join("workspace.json")).unwrap();
            m.insert("workspaceId".into(), json!("copy-0000"));
            m.insert(
                "workspacePath".into(),
                json!(p("proj-copy").to_string_lossy()),
            );
            write_raw(&copy.join("workspace.json"), &m).unwrap();
            let new = p("renamed");
            std::fs::rename(&old, &new).unwrap();
            (new.clone(), vec![("old", old), ("new", new)])
        }
        "resume-interrupted" => {
            let old = p("proj");
            let id = seed(sc, &old);
            let new = p("renamed");
            std::fs::rename(&old, &new).unwrap();
            let new_id = workspace_id(Path::new(&canonical_workspace_path(&new)));
            std::fs::rename(sc.paths.workspace_dir(&id), sc.paths.workspace_dir(&new_id)).unwrap();
            (new.clone(), vec![("old", old), ("new", new)])
        }
        "other-project-same-name" => {
            let old = p("proj");
            let id = seed(sc, &old);
            let other = sc.base.join("other/proj");
            std::fs::create_dir_all(&other).unwrap();
            let mut m = read_raw(&sc.paths.workspace_json(&id)).unwrap();
            let other_id = workspace_id(Path::new(&canonical_workspace_path(&other)));
            std::fs::rename(
                sc.paths.workspace_dir(&id),
                sc.paths.workspace_dir(&other_id),
            )
            .unwrap();
            m.insert("workspaceId".into(), json!(other_id));
            write_raw(&sc.paths.workspace_json(&other_id), &m).unwrap();
            (other.clone(), vec![("old", old), ("other", other)])
        }
        "new-project-key-exists" => {
            let old = p("proj");
            seed(sc, &old);
            let new = p("renamed");
            std::fs::rename(&old, &new).unwrap();
            let key = git_remote::profile_id_for_path(&new);
            std::fs::create_dir_all(sc.paths.project_dir(&key)).unwrap();
            std::fs::write(sc.paths.project_index(&key), "새 것").unwrap();
            (new.clone(), vec![("old", old), ("new", new)])
        }
        other => panic!("{other}"),
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (s, d) = (e.path(), to.join(e.file_name()));
        if s.is_dir() {
            copy_dir(&s, &d);
        } else {
            std::fs::copy(&s, &d).unwrap();
        }
    }
}

// 잡는 결함: 이어받기 결과(종류·옮겨진 파일·바뀐 workspace.json 바이트·프로젝트 기억 이전)가 TS와 다르다.
#[tokio::test]
async fn golden_takeover_scenes() {
    let g: Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/workspace/takeover.json"),
        )
        .unwrap(),
    )
    .unwrap();
    // 실행마다 새 임시 폴더. id·기억 키는 경로로 정해지므로 정답과 같은 자리표시로 바꿔 비교한다.
    let root = tempfile::Builder::new()
        .prefix("ab-golden-takeover-")
        .tempdir_in("/tmp")
        .unwrap();
    let root_path = std::fs::canonicalize(root.path()).unwrap();
    for want in g["scenes"].as_array().unwrap() {
        let name = want["name"].as_str().unwrap();
        let sc = new_scene(&root_path, name);
        let (target, labels) = run_setup(&sc, name);
        let target = canonical_workspace_path(&target);
        let deps = Recording {
            calls: Mutex::new(vec![]),
        };
        let r = take_over_renamed_workspace(&sc.paths, Path::new(&target), &deps).await;

        let calls: Vec<Value> = deps
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|(repo, trees)| {
                let rel = |p: &Path| {
                    p.strip_prefix(&sc.base)
                        .unwrap()
                        .to_string_lossy()
                        .replacen("h/agentbridge/", "store/", 1)
                };
                json!({"repo": rel(repo), "trees": trees.iter().map(|t| rel(t)).collect::<Vec<_>>()})
            })
            .collect();
        let mut jsons = serde_json::Map::new();
        for e in std::fs::read_dir(sc.paths.workspaces_dir())
            .unwrap()
            .flatten()
        {
            let f = e.path().join("workspace.json");
            if f.exists() {
                jsons.insert(
                    e.file_name().to_string_lossy().into_owned(),
                    json!(mask_marks(&std::fs::read_to_string(&f).unwrap())),
                );
            }
        }
        let got = json!({
            "result": result_json(&r, &sc.base),
            "calls": calls,
            "workspaceJsons": jsons,
            "tree": list_tree(&sc.store),
            "projects": list_tree(&sc.base.join("projects")),
        });
        let mut text = serde_json::to_string(&got).unwrap();
        text = text.replace(&sc.base.to_string_lossy().into_owned(), "<base>");
        // 기억 키(`<이름>-<8자>`)가 id(`<이름>-<4자>`)를 앞에 품으므로 키를 먼저 바꾼다.
        for (label, dir) in &labels {
            text = text.replace(
                &git_remote::profile_id_for_path(dir),
                &format!("<key:{label}>"),
            );
        }
        for (label, dir) in &labels {
            text = text.replace(&workspace_id(dir), &format!("<id:{label}>"));
        }
        let mut got: Value = serde_json::from_str(&text).unwrap();
        for k in ["tree", "projects"] {
            got[k]
                .as_array_mut()
                .unwrap()
                .sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        }
        if let Some(c) = got["result"]
            .get_mut("candidates")
            .and_then(Value::as_array_mut)
        {
            c.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        }
        let mut want_v = want.clone();
        want_v.as_object_mut().unwrap().remove("name");
        for k in ["tree", "projects"] {
            let a = want_v[k].as_array_mut().unwrap();
            a.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        }
        for k in ["result", "calls", "workspaceJsons", "tree", "projects"] {
            assert_eq!(got[k], want_v[k], "{name}: {k}");
        }

        // 대화 기록 바이트는 그대로.
        if matches!(name, "rename" | "move") {
            let id = workspace_id(Path::new(&target));
            assert_eq!(
                std::fs::read_to_string(sc.paths.workspace_dir(&id).join("turns.jsonl")).unwrap(),
                "{\"id\":\"t1\"}\n{\"id\":\"한글\"}\n"
            );
            assert_eq!(
                std::fs::read_to_string(sc.paths.replay_log(&id, U1)).unwrap(),
                "abc"
            );
        }
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

// 잡는 결함: 폴더를 옮긴 뒤 격리 서브 worktree의 양쪽 연결이 새 경로로 이어지지 않아 `git`이 worktree를 못 찾는다.
#[tokio::test]
async fn takeover_repairs_real_git_worktree() {
    let root = tempfile::Builder::new()
        .prefix("abg")
        .tempdir_in("/tmp")
        .unwrap();
    let home = root.path().join("h");
    std::fs::create_dir_all(&home).unwrap();
    let paths = Paths::new(&HomeEnv::isolated(&home), false);
    let repo = root.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("f"), "1").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);

    let canon = canonical_workspace_path(&repo);
    let id = workspace_id(Path::new(&canon));
    std::fs::create_dir_all(paths.sessions_dir(&id)).unwrap();
    let mut d = new_doc(&id, &canon, T1);
    d.set_folder_mark(&read_folder_mark(Path::new(&canon)).unwrap(), T1);
    write_workspace(&paths, &id, &d).unwrap();
    let tree = paths.tree_dir(&id, "sub-1");
    std::fs::create_dir_all(paths.trees_dir(&id)).unwrap();
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "agentbridge/sub-1",
            tree.to_str().unwrap(),
        ],
    );

    let moved = root.path().join("moved-repo");
    std::fs::rename(&repo, &moved).unwrap();
    let new = canonical_workspace_path(&moved);
    let r =
        take_over_renamed_workspace(&paths, Path::new(&new), &SystemDeps::without_lanes()).await;
    let new_id = workspace_id(Path::new(&new));
    assert_eq!(
        r,
        TakeoverResult::TookOver {
            from_id: id,
            to_id: new_id.clone()
        }
    );
    // worktree 폴더는 새 id 아래로 옮겨졌고, 저장소가 그 새 경로를 가리킨다.
    let new_tree = paths.tree_dir(&new_id, "sub-1");
    let listing = Command::new("git")
        .args(["worktree", "list", "--porcelain"])
        .current_dir(&moved)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let new_tree_real = canonical_workspace_path(&new_tree);
    assert!(text.contains(&new_tree_real), "{text}");
    let status = Command::new("git")
        .args(["status", "--short"])
        .current_dir(&new_tree)
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

/// 폴더를 열어 등록하고 세션 하나를 더한 뒤 폴더를 옮긴다. `(옛 id, 옛 경로, 새 경로, 임시 폴더)` — 임시 폴더는 시험이 쥐고 있다가 끝나면 지운다.
async fn registered_then_moved(
    t: &common::TestCore,
    c: &mut common::Client,
    name: &str,
) -> (String, PathBuf, PathBuf, tempfile::TempDir) {
    let tmp = tempfile::Builder::new()
        .prefix("abt")
        .tempdir_in("/tmp")
        .unwrap();
    let base = tmp.path().to_path_buf();
    let old = base.join(name);
    std::fs::create_dir_all(&old).unwrap();
    let old = std::fs::canonicalize(&old).unwrap();
    let r = c
        .request(
            "host.workspaces.set",
            json!({"workspaces": [old.to_string_lossy()]}),
        )
        .await
        .unwrap();
    let id = s(&r["workspaces"][0]["workspaceId"]).to_owned();
    agentbridge_core::workspace_store::add_session(
        &t.core,
        &id,
        SessionInit::new(U1, Harness::Claude, SessionKind::Cli),
    )
    .await
    .unwrap();
    let new = base.join(format!("{name}-renamed"));
    std::fs::rename(&old, &new).unwrap();
    (id, old, std::fs::canonicalize(&new).unwrap(), tmp)
}

// 잡는 결함(검토 2-1): 이어받기가 옛 id의 쓰기 줄을 잡지 않아, 옛 id에 쓰던 작업이 끝나기 전에 폴더가 옮겨지고
// 그 작업이 옛 자리에 파일을 다시 만들어 새 워크스페이스에는 그 쓰기가 빠진다.
#[tokio::test]
async fn takeover_waits_for_old_id_writer_and_carries_its_write() {
    let t = common::TestCore::start().await;
    let mut c = t.host().await;
    let (old_id, _old, new, _tmp) = registered_then_moved(&t, &mut c, "proj").await;
    let (held_tx, held_rx) = tokio::sync::oneshot::channel::<()>();
    let core = t.core.clone();
    let oid = old_id.clone();
    let u2 = "22222222-2222-4222-8222-222222222222";
    let writer = tokio::spawn(async move {
        let paths = core.paths().clone();
        core.queues()
            .workspace(&oid)
            .run(move || async move {
                held_tx.send(()).unwrap();
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                let now = "2026-03-03T00:00:00.000Z";
                let mut d =
                    agentbridge_core::workspace_store::read_workspace(&paths, &oid, now).unwrap();
                d.add_session(&SessionInit::new(u2, Harness::Codex, SessionKind::Cli), now)
                    .unwrap();
                agentbridge_core::workspace_store::write_workspace(&paths, &oid, &d).unwrap();
            })
            .await
            .unwrap();
    });
    held_rx.await.unwrap();
    let r = c
        .request(
            "host.workspaces.set",
            json!({"workspaces": [new.to_string_lossy()]}),
        )
        .await
        .unwrap();
    writer.await.unwrap();
    let new_id = s(&r["workspaces"][0]["workspaceId"]).to_owned();
    assert!(
        !t.core.paths().workspace_dir(&old_id).exists(),
        "옛 자리에 다시 만들어지지 않는다"
    );
    let ids: Vec<String> =
        agentbridge_core::workspace_store::list_sessions(t.core.paths(), &new_id)
            .unwrap()
            .into_iter()
            .map(|m| m.session_id)
            .collect();
    assert_eq!(
        ids,
        vec![U1.to_owned(), u2.to_owned()],
        "기다린 쓰기가 새 워크스페이스로 옮겨진다"
    );
}

// 잡는 결함(검토 2-1): 프로젝트 기억 폴더를 기억 줄 없이 옮겨, 기억을 쓰는 중인 작업과 겹친다.
#[tokio::test]
async fn takeover_moves_project_memory_inside_the_memory_lane() {
    let t = common::TestCore::start().await;
    let mut c = t.host().await;
    let (_old_id, old, new, _tmp) = registered_then_moved(&t, &mut c, "proj").await;
    let old_key = git_remote::profile_id_for_path(&old);
    let new_key = git_remote::profile_id_for_path(&new);
    std::fs::create_dir_all(t.core.paths().project_dir(&old_key)).unwrap();
    std::fs::write(t.core.paths().project_index(&old_key), "기억").unwrap();
    let (held_tx, held_rx) = tokio::sync::oneshot::channel::<()>();
    let core = t.core.clone();
    let writer = tokio::spawn(async move {
        core.queues()
            .memory()
            .run(move || async move {
                held_tx.send(()).unwrap();
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            })
            .await
            .unwrap();
    });
    held_rx.await.unwrap();
    let new2 = new.clone();
    let req = tokio::spawn(async move {
        c.request(
            "host.workspaces.set",
            json!({"workspaces": [new2.to_string_lossy()]}),
        )
        .await
        .unwrap()
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(
        t.core.paths().project_dir(&old_key).exists(),
        "기억 줄을 쥔 동안에는 프로젝트 기억 폴더를 옮기지 않는다"
    );
    assert!(!t.core.paths().project_dir(&new_key).exists());
    writer.await.unwrap();
    req.await.unwrap();
    assert!(t.core.paths().project_index(&new_key).exists());
    assert!(!t.core.paths().project_dir(&old_key).exists());
}

// 잡는 결함(재검토 2-1): 같은 새 폴더를 두 화면이 동시에 열 때 둘째가 진행 중인 이어받기를 경로 충돌로 돌려받거나 기록이 갈라진다.
#[tokio::test]
async fn two_hosts_open_the_moved_folder_at_once() {
    let t = common::TestCore::start().await;
    let mut a = t.host().await;
    let mut b = t.host().await;
    let (old_id, _old, new, _tmp) = registered_then_moved(&t, &mut a, "proj").await;
    let p = new.to_string_lossy().into_owned();
    let (ra, rb) = tokio::join!(
        a.request("host.workspaces.set", json!({"workspaces": [&p]})),
        b.request("host.workspaces.set", json!({"workspaces": [&p]})),
    );
    let new_id = workspace_id(&new);
    for r in [ra.unwrap(), rb.unwrap()] {
        assert_eq!(r["workspaces"][0]["workspaceId"], new_id.as_str(), "{r}");
        assert!(r["workspaces"][0]["error"].is_null(), "{r}");
    }
    let dirs: Vec<_> = std::fs::read_dir(t.core.paths().workspaces_dir())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        dirs,
        vec![new_id.clone()],
        "워크스페이스는 하나(옛 {old_id}는 없다)"
    );
    let ids: Vec<String> =
        agentbridge_core::workspace_store::list_sessions(t.core.paths(), &new_id)
            .unwrap()
            .into_iter()
            .map(|m| m.session_id)
            .collect();
    assert_eq!(ids, vec![U1.to_owned()]);
}

// 잡는 결함(재검토 2-1): A→B→C로 연달아 옮기면 기록이 갈라지거나 중간 폴더의 기록을 못 이어받는다.
#[tokio::test]
async fn chained_moves_keep_one_record() {
    let t = common::TestCore::start().await;
    let mut c = t.host().await;
    let (_id, _a, b, tmp) = registered_then_moved(&t, &mut c, "proj").await;
    c.request(
        "host.workspaces.set",
        json!({"workspaces": [b.to_string_lossy()]}),
    )
    .await
    .unwrap();
    let cdir = tmp.path().join("proj-c");
    std::fs::rename(&b, &cdir).unwrap();
    let cdir = std::fs::canonicalize(&cdir).unwrap();
    let r = c
        .request(
            "host.workspaces.set",
            json!({"workspaces": [cdir.to_string_lossy()]}),
        )
        .await
        .unwrap();
    let id_c = workspace_id(&cdir);
    assert_eq!(r["workspaces"][0]["workspaceId"], id_c.as_str());
    let dirs: Vec<_> = std::fs::read_dir(t.core.paths().workspaces_dir())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(dirs, vec![id_c.clone()]);
    let doc =
        agentbridge_core::workspace_store::read_workspace(t.core.paths(), &id_c, "x").unwrap();
    assert_eq!(doc.workspace_path(), Some(cdir.to_string_lossy().as_ref()));
    assert_eq!(doc.sessions().len(), 1);
}
