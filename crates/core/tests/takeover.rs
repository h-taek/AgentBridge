//! 이어받기(작업 2-1) 통합 시험: 이름 바꿈·이동·후보 둘·표지 못 읽음·끊긴 이어받기를 TS 정답(golden)과 대조하고,
//! 실제 git worktree 연결 복구를 확인한다.
//!
//! 정답의 id는 폴더 경로로 정해지므로 `/tmp` 아래 고정 폴더(`agentbridge-golden-takeover`)에서 돈다. 이 시험만 그 폴더를 쓴다.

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

fn run_setup(sc: &Scene, name: &str) -> PathBuf {
    let p = |rel: &str| sc.base.join("projects").join(rel);
    match name {
        "rename" => {
            let old = p("old name");
            let id = seed(sc, &old);
            let new = p("새 이름");
            std::fs::rename(&old, &new).unwrap();
            std::fs::create_dir_all(sc.paths.tree_dir(&id, "sub-1")).unwrap();
            std::fs::create_dir_all(sc.paths.tree_dir(&id, ".hidden")).unwrap();
            new
        }
        "move" => {
            let old = p("proj");
            seed(sc, &old);
            std::fs::create_dir_all(p("deeper")).unwrap();
            let new = p("deeper/proj");
            std::fs::rename(&old, &new).unwrap();
            new
        }
        "unreadable-mark" => {
            seed(sc, &p("proj"));
            p("does-not-exist")
        }
        "same-path" => {
            let old = p("proj");
            seed(sc, &old);
            old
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
            new
        }
        "resume-interrupted" => {
            let old = p("proj");
            let id = seed(sc, &old);
            let new = p("renamed");
            std::fs::rename(&old, &new).unwrap();
            let new_id = workspace_id(Path::new(&canonical_workspace_path(&new)));
            std::fs::rename(sc.paths.workspace_dir(&id), sc.paths.workspace_dir(&new_id)).unwrap();
            new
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
            other
        }
        "new-project-key-exists" => {
            let old = p("proj");
            seed(sc, &old);
            let new = p("renamed");
            std::fs::rename(&old, &new).unwrap();
            let key = git_remote::profile_id_for_path(&new);
            std::fs::create_dir_all(sc.paths.project_dir(&key)).unwrap();
            std::fs::write(sc.paths.project_index(&key), "새 것").unwrap();
            new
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
    let root = std::fs::canonicalize("/tmp")
        .unwrap()
        .join("agentbridge-golden-takeover");
    assert_eq!(g["baseDir"].as_str().unwrap(), root.to_string_lossy());
    let _ = std::fs::remove_dir_all(&root);
    for want in g["scenes"].as_array().unwrap() {
        let name = want["name"].as_str().unwrap();
        let sc = new_scene(&root, name);
        let target = run_setup(&sc, name);
        let target = canonical_workspace_path(&target);
        let deps = Recording {
            calls: Mutex::new(vec![]),
        };
        let r = take_over_renamed_workspace(&sc.paths, Path::new(&target), &deps).await;
        // 후보 나열 순서는 로그용이라 정렬해서 비교한다.
        let mut want_result = want["result"].clone();
        if let Some(c) = want_result
            .get_mut("candidates")
            .and_then(Value::as_array_mut)
        {
            c.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        }
        assert_eq!(result_json(&r, &sc.base), want_result, "{name}: 결과");

        let calls: Vec<Value> = deps
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|(repo, trees)| {
                let rel = |p: &Path| p.strip_prefix(&sc.base).unwrap().to_string_lossy().replacen("h/agentbridge/", "store/", 1);
                json!({"repo": rel(repo), "trees": trees.iter().map(|t| rel(t)).collect::<Vec<_>>()})
            })
            .collect();
        assert_eq!(
            Value::Array(calls),
            want["calls"],
            "{name}: worktree 복구 호출"
        );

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
        let want_jsons: Value = want["workspaceJsons"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    json!(
                        v.as_str()
                            .unwrap()
                            .replace("<base>", &sc.base.to_string_lossy())
                    ),
                )
            })
            .collect::<serde_json::Map<_, _>>()
            .into();
        let got_jsons: Value = jsons
            .into_iter()
            .map(|(k, v)| (k, json!(v.as_str().unwrap().to_owned())))
            .collect::<serde_json::Map<_, _>>()
            .into();
        // 정답의 `<base>`는 가린 글자가 아니라 정답 파일이 쓴 실제 경로다(`baseDir`/<이름>). 같은 이름의 폴더에서 돌므로 그대로 비교한다.
        assert_eq!(got_jsons, want_jsons, "{name}: workspace.json");

        assert_eq!(
            list_tree(&sc.store),
            want["tree"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect::<Vec<_>>(),
            "{name}: 저장소 트리"
        );
        assert_eq!(
            list_tree(&sc.base.join("projects")),
            want["projects"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect::<Vec<_>>(),
            "{name}: 프로젝트 폴더"
        );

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
    let _ = std::fs::remove_dir_all(&root);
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
    let r = take_over_renamed_workspace(&paths, Path::new(&new), &SystemDeps).await;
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
