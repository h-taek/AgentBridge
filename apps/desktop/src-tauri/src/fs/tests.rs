use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::error::{CONFLICT, INVALID, OUTSIDE_ROOT};

fn write(path: &Path, text: &str) {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(path, text).unwrap();
}

fn kind<T: std::fmt::Debug>(r: AppResult<T>) -> String {
    r.unwrap_err().kind
}

/// 워크스페이스 하나(뿌리 `ws`)와 그 밖 폴더(`out`)를 둔 임시 폴더.
struct Fixture {
    _dir: tempfile::TempDir,
    ws: PathBuf,
    out: PathBuf,
    fs: Fs,
}

fn fixture(settings: Option<&str>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    let out = dir.path().join("out");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let fs = Fs::new(settings.map(|name| dir.path().join(name)));
    fs.watch_set(ws.to_str().unwrap(), vec![ws.clone()])
        .unwrap();
    Fixture {
        _dir: dir,
        ws,
        out,
        fs,
    }
}

// 잡는 결함: 화면이 뿌리 밖 경로를 읽거나 목록으로 본다 — 적힌 경로가 밖이거나, `..`로 밖을 가리키거나, 뿌리 안 링크가 밖을 가리킨다.
#[test]
fn paths_outside_the_workspace_roots_are_refused() {
    let f = fixture(None);
    write(&f.ws.join("a.txt"), "in");
    write(&f.out.join("secret.txt"), "out");
    std::os::unix::fs::symlink(f.out.join("secret.txt"), f.ws.join("link.txt")).unwrap();
    std::os::unix::fs::symlink(&f.out, f.ws.join("linkdir")).unwrap();

    assert_eq!(
        f.fs.read(f.ws.join("a.txt")).unwrap().content.as_deref(),
        Some("in")
    );
    assert_eq!(kind(f.fs.read(f.out.join("secret.txt"))), OUTSIDE_ROOT);
    assert_eq!(kind(f.fs.read(f.ws.join("link.txt"))), OUTSIDE_ROOT);
    assert_eq!(kind(f.fs.list(f.ws.join("linkdir"))), OUTSIDE_ROOT);
    assert_eq!(
        kind(f.fs.write(f.ws.join("link.txt"), "x", None)),
        OUTSIDE_ROOT
    );
    let dotdot = PathBuf::from(format!("{}/../out/secret.txt", f.ws.display()));
    assert_eq!(kind(f.fs.read(dotdot)), INVALID);
    assert_eq!(
        std::fs::read_to_string(f.out.join("secret.txt")).unwrap(),
        "out"
    );

    // 워크스페이스를 닫으면(빈 목록) 그 뿌리도 밖이다.
    f.fs.watch_set(f.ws.to_str().unwrap(), vec![]).unwrap();
    assert_eq!(kind(f.fs.read(f.ws.join("a.txt"))), OUTSIDE_ROOT);
}

// 잡는 결함: 새 세션 화면의 미리 보기 폴더(열린 워크스페이스 밖)에 읽기·쓰기·만들기·찾기가 열린다. 설정 파일을 허용하면서 그 옆
// 파일(core 저장 루트의 다른 파일)까지 열린다.
#[test]
fn preview_root_lists_only_and_only_the_settings_file_is_allowed_outside() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    write(&core.join("settings.json"), "{}");
    write(&core.join("state.json"), "{}");
    write(&f.out.join("x.txt"), "x");

    f.fs.preview_root(Some(f.out.clone())).unwrap();
    assert_eq!(f.fs.list(f.out.clone()).unwrap().len(), 1);
    assert_eq!(kind(f.fs.read(f.out.join("x.txt"))), OUTSIDE_ROOT);
    assert_eq!(
        kind(f.fs.write(f.out.join("x.txt"), "y", None)),
        OUTSIDE_ROOT
    );
    assert_eq!(kind(f.fs.create(f.out.join("new"), true)), OUTSIDE_ROOT);
    assert_eq!(kind(f.fs.trash(f.out.join("x.txt"))), OUTSIDE_ROOT);
    assert_eq!(
        kind(f.fs.find(f.out.to_str().unwrap(), "x", 10)),
        OUTSIDE_ROOT
    );
    assert_eq!(std::fs::read_to_string(f.out.join("x.txt")).unwrap(), "x");
    f.fs.preview_root(None).unwrap();
    assert_eq!(kind(f.fs.list(f.out.clone())), OUTSIDE_ROOT);

    let read = f.fs.read(core.join("settings.json")).unwrap();
    f.fs.write(core.join("settings.json"), "{\"a\":1}", Some(&read.version))
        .unwrap();
    assert_eq!(kind(f.fs.read(core.join("state.json"))), OUTSIDE_ROOT);
    assert_eq!(kind(f.fs.list(core.clone())), OUTSIDE_ROOT);
}

// 잡는 결함: 마지막으로 읽은 뒤 바깥에서 바뀐 파일을 저장이 덮어쓴다. 저장이 돌려준 버전이 다시 읽은 버전과 달라 편집기가
// 자기 저장의 감시 메아리를 바깥 변경으로 본다.
#[test]
fn conditional_write_refuses_a_stale_version_without_writing() {
    let f = fixture(None);
    let p = f.ws.join("a.txt");
    write(&p, "one");
    let first = f.fs.read(p.clone()).unwrap().version;

    let saved = f.fs.write(p.clone(), "two", Some(&first)).unwrap();
    assert_eq!(f.fs.read(p.clone()).unwrap().version, saved);

    write(&p, "outside");
    let err = f.fs.write(p.clone(), "mine", Some(&saved)).unwrap_err();
    assert_eq!(err.kind, CONFLICT);
    let disk = f.fs.read(p.clone()).unwrap().version;
    assert_eq!(err.data, Some(json!({ "diskVersion": disk })));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "outside");
}

// 잡는 결함: 트리의 이름 바꾸기가 이미 있는 파일을 덮어 그 내용을 잃는다. 뿌리 폴더 자체를 휴지통에 넣거나 이름을 바꾼다.
#[test]
fn rename_does_not_overwrite_and_roots_are_not_moved() {
    let f = fixture(None);
    write(&f.ws.join("a.txt"), "a");
    write(&f.ws.join("b.txt"), "b");

    let err =
        f.fs.rename(f.ws.join("a.txt"), f.ws.join("b.txt"))
            .unwrap_err();
    assert_eq!(err.kind, INVALID);
    assert_eq!(err.data, Some(json!({ "reason": "exists" })));
    assert_eq!(std::fs::read_to_string(f.ws.join("b.txt")).unwrap(), "b");
    assert_eq!(kind(f.fs.trash(f.ws.clone())), INVALID);
    assert_eq!(
        kind(f.fs.rename(f.ws.clone(), f.ws.with_file_name("moved"))),
        INVALID
    );
    assert!(f.ws.join("a.txt").exists());
}

// 잡는 결함: 파일 찾기가 `.gitignore`로 뺀 파일이나 `.git` 안 파일을 내놓거나, 더한 뿌리를 찾지 않거나, 경로를 뿌리 폴더
// 이름부터 적지 않는다(spec/02 6.4절 •2.3).
#[test]
fn find_searches_every_root_and_skips_ignored_files() {
    let f = fixture(None);
    let extra = f.out.clone();
    write(&f.ws.join(".gitignore"), "build/\n");
    write(&f.ws.join("build/main.rs"), "");
    write(&f.ws.join(".git/main.rs"), "");
    write(&f.ws.join("src/main.rs"), "");
    write(&extra.join("lib/main.rs"), "");
    let ws = f.ws.to_str().unwrap();
    f.fs.watch_set(ws, vec![f.ws.clone(), extra.clone()])
        .unwrap();

    let found = f.fs.find(ws, "MAIN", 10).unwrap();
    let rel: Vec<&str> = found.iter().map(|x| x.relative.as_str()).collect();
    assert_eq!(rel, ["ws/src/main.rs", "out/lib/main.rs"]);
    assert_eq!(found[1].path, extra.join("lib/main.rs"));
}

fn wait_for(seen: &Arc<Mutex<Vec<Value>>>, ok: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let now = seen.lock().unwrap().clone();
        if ok(&now) || Instant::now() > until {
            return now;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn changes_of(msgs: &[Value], ws: Value) -> Vec<Value> {
    msgs.iter()
        .filter(|m| m["workspacePath"] == ws)
        .flat_map(|m| m["changes"].as_array().unwrap().clone())
        .collect()
}

// 잡는 결함: 감시 알림이 링크를 푼 실제 경로(`/private/var/...`)로 가서 화면의 트리·편집기 탭과 맞지 않는다. `.git` 안의 변경을
// 보낸다. 설정 파일의 변경을 놓친다. 지운 파일을 `remove`로 알리지 않는다.
#[test]
fn watch_reports_changes_under_the_given_root_path() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    write(&core.join("settings.json"), "{}");
    write(&f.ws.join("old.txt"), "x");
    std::fs::create_dir_all(f.ws.join(".git")).unwrap();
    // 설정 파일의 폴더가 생긴 뒤 감시를 다시 건다(앱에서는 core가 먼저 뜬다).
    f.fs.watch_set(f.ws.to_str().unwrap(), vec![f.ws.clone()])
        .unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    f.fs.subscribe(move |m| {
        sink.lock().unwrap().push(m.clone());
        true
    });
    std::thread::sleep(Duration::from_millis(300));

    write(&f.ws.join(".git/index"), "x");
    write(&f.ws.join("new.txt"), "x");
    std::fs::remove_file(f.ws.join("old.txt")).unwrap();
    write(&core.join("settings.json"), "{\"a\":1}");

    let ws = json!(f.ws);
    let msgs = wait_for(&seen, |m| {
        let c = changes_of(m, ws.clone());
        c.iter().any(|x| x["path"] == json!(f.ws.join("new.txt")))
            && c.iter().any(|x| x["path"] == json!(f.ws.join("old.txt")))
            && !changes_of(m, Value::Null).is_empty()
    });
    let mine = changes_of(&msgs, ws);
    assert!(
        mine.contains(&json!({ "path": f.ws.join("new.txt"), "kind": "create" })),
        "{msgs:?}"
    );
    assert!(
        mine.contains(&json!({ "path": f.ws.join("old.txt"), "kind": "remove" })),
        "{msgs:?}"
    );
    assert!(
        mine.iter()
            .all(|c| !c["path"].as_str().unwrap().contains("/.git")),
        "{msgs:?}"
    );
    assert_eq!(
        changes_of(&msgs, Value::Null)[0]["path"],
        json!(core.join("settings.json"))
    );
}
