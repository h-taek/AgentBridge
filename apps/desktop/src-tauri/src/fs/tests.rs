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

/// 지금 세대로 워크스페이스 뿌리를 알린다.
fn reg(fs: &Fs, ws: &Path, roots: Vec<PathBuf>) {
    fs.watch_set(fs.generation(), ws.to_str().unwrap(), roots)
        .unwrap();
}

fn fixture(settings: Option<&str>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    let out = dir.path().join("out");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let fs = Fs::new(settings.map(|name| dir.path().join(name)));
    reg(&fs, &ws, vec![ws.clone()]);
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
    reg(&f.fs, &f.ws, vec![]);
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

    f.fs.preview_root(f.fs.generation(), Some(f.out.clone()))
        .unwrap();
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
    f.fs.preview_root(f.fs.generation(), None).unwrap();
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
    reg(&f.fs, &f.ws, vec![f.ws.clone(), extra.clone()]);

    let found = f.fs.find(ws, "MAIN", 10).unwrap();
    let rel: Vec<&str> = found.iter().map(|x| x.relative.as_str()).collect();
    assert_eq!(rel, ["ws/src/main.rs", "out/lib/main.rs"]);
    assert_eq!(found[1].path, extra.join("lib/main.rs"));
    let best = f.fs.find(ws, "main", 1).unwrap();
    assert_eq!(best[0].relative, "ws/src/main.rs");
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
    reg(&f.fs, &f.ws, vec![f.ws.clone()]);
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
        mine.contains(&json!({ "path": f.ws.join("new.txt"), "kind": "create", "isDir": false })),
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

use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

use crate::error::UNAVAILABLE;

// 잡는 결함: 뿌리 안의 끊어진 링크에 저장하면 링크를 따라 뿌리 밖에 파일이 생긴다. 대상이 뿌리 안이면 그 대상을 만든다.
#[test]
fn a_dangling_link_is_written_only_when_its_target_is_inside() {
    let f = fixture(None);
    symlink(f.out.join("made.txt"), f.ws.join("out-link.txt")).unwrap();
    symlink(f.ws.join("made.txt"), f.ws.join("in-link.txt")).unwrap();

    assert_eq!(
        kind(f.fs.write(f.ws.join("out-link.txt"), "x", None)),
        OUTSIDE_ROOT
    );
    assert!(!f.out.join("made.txt").exists());
    f.fs.write(f.ws.join("in-link.txt"), "y", None).unwrap();
    assert_eq!(std::fs::read_to_string(f.ws.join("made.txt")).unwrap(), "y");
    assert!(
        std::fs::symlink_metadata(f.ws.join("in-link.txt"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

// 잡는 결함: 설정 파일 자리에 놓인 링크를 따라가 허용 범위 밖 파일을 읽고 쓴다.
#[test]
fn a_settings_file_that_is_a_link_is_refused() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    std::fs::create_dir_all(&core).unwrap();
    write(&f.out.join("secret.txt"), "out");
    symlink(f.out.join("secret.txt"), core.join("settings.json")).unwrap();

    assert_eq!(kind(f.fs.read(core.join("settings.json"))), OUTSIDE_ROOT);
    assert_eq!(
        kind(f.fs.write(core.join("settings.json"), "x", None)),
        OUTSIDE_ROOT
    );
    assert_eq!(
        std::fs::read_to_string(f.out.join("secret.txt")).unwrap(),
        "out"
    );
}

// 잡는 결함: 파일 찾기가 등록한 뒤 바뀐 뿌리 링크를 따라가 다른 폴더(뿌리 밖)를 걷는다.
#[test]
fn find_walks_the_root_resolved_at_registration() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("a/one.rs"), "");
    write(&dir.path().join("b/two.rs"), "");
    let link = dir.path().join("link");
    symlink(dir.path().join("a"), &link).unwrap();
    let fs = Fs::new(None);
    reg(&fs, &link, vec![link.clone()]);
    std::fs::remove_file(&link).unwrap();
    symlink(dir.path().join("b"), &link).unwrap();

    let found = fs.find(link.to_str().unwrap(), ".rs", 10).unwrap();
    let rel: Vec<&str> = found.iter().map(|x| x.relative.as_str()).collect();
    assert_eq!(rel, ["link/one.rs"]);
    assert_eq!(found[0].path, link.join("one.rs"));
}

// 잡는 결함: 다른 뿌리를 품은 폴더를 옮기거나 휴지통에 넣어 등록한 뿌리가 사라진다.
#[test]
fn a_folder_holding_a_registered_root_is_not_moved() {
    let f = fixture(None);
    write(&f.ws.join("a/b/x.txt"), "x");
    reg(&f.fs, Path::new("/other"), vec![f.ws.join("a/b")]);

    let err = f.fs.rename(f.ws.join("a"), f.ws.join("c")).unwrap_err();
    assert_eq!(err.kind, INVALID);
    assert_eq!(err.data, Some(json!({ "reason": "root" })));
    assert!(f.ws.join("a/b/x.txt").exists());
}

// 잡는 결함: 저장(임시 파일에 쓰고 바꿔 넣기)이 링크를 일반 파일로 바꾸거나, 파일 권한을 잃거나, 임시 파일을 남긴다.
#[test]
fn saving_through_a_link_keeps_the_link_and_the_file_mode() {
    let f = fixture(None);
    let real = f.ws.join("real.txt");
    write(&real, "one");
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
    symlink(&real, f.ws.join("link.txt")).unwrap();

    let v = f.fs.read(f.ws.join("link.txt")).unwrap().version;
    f.fs.write(f.ws.join("link.txt"), "two", Some(&v)).unwrap();

    assert!(
        std::fs::symlink_metadata(f.ws.join("link.txt"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "two");
    let mode = std::fs::metadata(&real).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
    let mut names: Vec<String> = std::fs::read_dir(&f.ws)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["link.txt", "real.txt"]);
}

// 잡는 결함: 확인하지 않는 저장(`expectedVersion` null)이 그 사이 생긴 파일을 덮어쓴다. 없는 파일은 만든다.
#[test]
fn a_write_without_a_version_only_creates() {
    let f = fixture(None);
    let p = f.ws.join("a.txt");
    f.fs.write(p.clone(), "new", None).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "new");

    write(&p, "outside");
    let err = f.fs.write(p.clone(), "mine", None).unwrap_err();
    assert_eq!(err.kind, CONFLICT);
    let disk = f.fs.read(p.clone()).unwrap().version;
    assert_eq!(err.data, Some(json!({ "diskVersion": disk })));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "outside");
}

// 잡는 결함: 같은 파일을 가리키는 다른 이름(하드 링크)으로 바꾸기를 성공으로 알리지만 아무 일도 하지 않는다. 대소문자만 바꾸는
// 이름 바꾸기를 '이미 있다'로 막는다.
#[test]
fn rename_onto_a_hard_link_is_refused_but_a_case_change_works() {
    let f = fixture(None);
    write(&f.ws.join("a.txt"), "a");
    std::fs::hard_link(f.ws.join("a.txt"), f.ws.join("b.txt")).unwrap();
    let err =
        f.fs.rename(f.ws.join("a.txt"), f.ws.join("b.txt"))
            .unwrap_err();
    assert_eq!(err.data, Some(json!({ "reason": "exists" })));

    f.fs.rename(f.ws.join("a.txt"), f.ws.join("A.txt")).unwrap();
    let names: Vec<String> =
        f.fs.list(f.ws.clone())
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
    assert!(names.contains(&"A.txt".to_string()), "{names:?}");
}

// 잡는 결함: 다시 불러온 문서 앞의 문서가 늦게 보낸 뿌리 알리기가 새 문서의 허용 경로를 되살린다.
#[test]
fn registrations_from_an_earlier_document_are_dropped() {
    let f = fixture(None);
    write(&f.ws.join("a.txt"), "a");
    let old = f.fs.generation();
    f.fs.page_loaded();

    let err =
        f.fs.watch_set(old, f.ws.to_str().unwrap(), vec![f.ws.clone()])
            .unwrap_err();
    assert_eq!(err.kind, UNAVAILABLE);
    assert_eq!(kind(f.fs.read(f.ws.join("a.txt"))), OUTSIDE_ROOT);
    assert_eq!(
        kind(f.fs.preview_root(old, Some(f.out.clone()))),
        UNAVAILABLE
    );
    assert_eq!(kind(f.fs.list(f.out.clone())), OUTSIDE_ROOT);
}

// 잡는 결함: Git 밖 폴더의 찾기가 그 위 폴더의 `.gitignore`로 파일을 뺀다. Git 저장소 안 하위 폴더 뿌리가 저장소의
// `.gitignore`를 따르지 않거나 저장소 위의 `.gitignore`까지 따른다.
#[test]
fn ignore_files_above_the_root_count_only_inside_its_git_repository() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join(".gitignore"), "*.log\n");
    write(&dir.path().join("plain/a.log"), "");
    write(&dir.path().join("plain/.gitignore"), "*.bak\n");
    write(&dir.path().join("plain/a.bak"), "");
    std::fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
    write(&dir.path().join("repo/.gitignore"), "*.tmp\n");
    write(&dir.path().join("repo/sub/b.tmp"), "");
    write(&dir.path().join("repo/sub/b.log"), "");
    let fs = Fs::new(None);
    let plain = dir.path().join("plain");
    let sub = dir.path().join("repo/sub");
    reg(&fs, &plain, vec![plain.clone()]);
    reg(&fs, &sub, vec![sub.clone()]);

    let rel = |ws: &Path, q: &str| -> Vec<String> {
        fs.find(ws.to_str().unwrap(), q, 10)
            .unwrap()
            .into_iter()
            .map(|x| x.relative)
            .collect()
    };
    assert_eq!(rel(&plain, "a."), ["plain/a.log"]);
    assert_eq!(rel(&sub, "b."), ["sub/b.log"]);
}

// 잡는 결함: 새 찾기가 와도 앞 찾기가 끝까지 걸어 작업 스레드를 붙잡는다.
#[test]
fn a_superseded_find_stops() {
    let f = fixture(None);
    write(&f.ws.join("a.rs"), "");
    let roots = vec![access::Root::new(f.ws.clone()).unwrap()];
    let err = find::find(&roots, "a", 10, &|| true).unwrap_err();
    assert_eq!(err.kind, UNAVAILABLE);
    assert_eq!(err.data, Some(json!({ "reason": "superseded" })));
}

fn subscribe_all(fs: &Fs) -> Arc<Mutex<Vec<Value>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    fs.subscribe(move |m| {
        sink.lock().unwrap().push(m.clone());
        true
    });
    seen
}

// 잡는 결함: core 설정 폴더가 앱보다 늦게 생기면 설정 파일 감시를 끝내 걸지 않는다.
#[test]
fn the_settings_file_is_watched_once_its_folder_appears() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    let seen = subscribe_all(&f.fs);
    std::thread::sleep(Duration::from_millis(300));

    write(&core.join("settings.json"), "{}");
    std::thread::sleep(Duration::from_millis(3000));
    write(&core.join("settings.json"), "{\"a\":1}");
    let msgs = wait_for(&seen, |m| !changes_of(m, Value::Null).is_empty());
    assert_eq!(
        changes_of(&msgs, Value::Null)[0]["path"],
        json!(core.join("settings.json")),
        "{msgs:?}"
    );
}

// 잡는 결함: 설정 폴더를 뿌리로 걸었다 빼면 같은 폴더의 설정 파일 감시까지 풀린다.
#[test]
fn removing_a_root_over_the_settings_folder_keeps_the_settings_watch() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    write(&core.join("settings.json"), "{}");
    reg(&f.fs, &f.ws, vec![f.ws.clone(), core.clone()]);
    reg(&f.fs, &f.ws, vec![f.ws.clone()]);
    let seen = subscribe_all(&f.fs);
    std::thread::sleep(Duration::from_millis(300));

    write(&core.join("settings.json"), "{\"a\":1}");
    let msgs = wait_for(&seen, |m| !changes_of(m, Value::Null).is_empty());
    assert!(!changes_of(&msgs, Value::Null).is_empty(), "{msgs:?}");
}

// 잡는 결함: 변경이 한꺼번에 몰리면 경로마다 디스크를 보며 쌓아 두다 밀린다 — 넘치면 그 뿌리를 다시 읽으라고 알려야 한다.
// `.git` 안 변경이 한도를 채워 다시 읽기를 부른다.
#[test]
fn a_flood_asks_to_rescan_the_root_and_excluded_changes_do_not_count() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(ws.join(".git")).unwrap();
    let fs = Fs::with_batch_limit(None, 8);
    reg(&fs, &ws, vec![ws.clone()]);
    let seen = subscribe_all(&fs);
    std::thread::sleep(Duration::from_millis(300));
    let wsv = json!(ws);
    let rescan = json!({ "path": ws, "kind": "rescan" });

    for i in 0..50 {
        write(&ws.join(format!(".git/f{i}")), "x");
    }
    write(&ws.join("marker.txt"), "x");
    let msgs = wait_for(&seen, |m| {
        changes_of(m, wsv.clone())
            .iter()
            .any(|c| c["path"] == json!(ws.join("marker.txt")))
    });
    assert!(
        !changes_of(&msgs, wsv.clone()).contains(&rescan),
        "{msgs:?}"
    );

    for i in 0..50 {
        write(&ws.join(format!("f{i}.txt")), "x");
    }
    let msgs = wait_for(&seen, |m| changes_of(m, wsv.clone()).contains(&rescan));
    assert!(changes_of(&msgs, wsv).contains(&rescan), "{msgs:?}");
}

// 잡는 결함: FSEvents가 '놓쳤으니 다시 훑어라'를 보내도 화면이 그 폴더를 다시 읽지 않는다.
#[test]
fn a_rescan_notice_maps_to_the_given_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = access::Root::new(dir.path().to_path_buf()).unwrap();
    let targets = vec![watch::Target {
        workspace: Some("w".into()),
        root: root.clone(),
    }];
    let msgs = watch::group(
        &targets,
        vec![
            watch::Raw::rescan(Some(root.real.join("sub"))),
            watch::Raw::rescan(None),
        ],
    );
    assert_eq!(
        msgs,
        [json!({ "workspacePath": "w", "changes": [
            { "path": root.given, "kind": "rescan" },
            { "path": root.given.join("sub"), "kind": "rescan" },
        ] })]
    );
}

// ─── 라운드 2 ───

fn set_xattr(path: &Path, name: &str, value: &[u8]) {
    let p = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let n = std::ffi::CString::new(name).unwrap();
    // SAFETY: 모두 호출 동안 살아 있는 C 문자열·바이트다.
    let rc = unsafe {
        libc::setxattr(
            p.as_ptr(),
            n.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    assert_eq!(rc, 0, "{}", std::io::Error::last_os_error());
}

fn get_xattr(path: &Path, name: &str) -> Option<Vec<u8>> {
    let p = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let n = std::ffi::CString::new(name).unwrap();
    let mut buf = vec![0u8; 256];
    // SAFETY: 위와 같고, buf는 길이만큼 쓸 수 있다.
    let len = unsafe {
        libc::getxattr(
            p.as_ptr(),
            n.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            0,
            0,
        )
    };
    (len >= 0).then(|| buf[..len as usize].to_vec())
}

// 잡는 결함: 임시 파일 이름에 원본 이름을 붙여 긴 이름(255바이트 한도 근처)의 파일은 저장이 실패한다. 임시 파일처럼 생긴
// 사용자 파일(오래된 `.abtmp-<16진수>`)을 저장이 지운다 — 그 파일 자신을 저장할 때도 원본을 먼저 지운다.
#[test]
fn saving_works_for_long_names_and_leaves_lookalike_files_alone() {
    let f = fixture(None);
    let long = f.ws.join(format!("{}.txt", "a".repeat(240)));
    f.fs.write(long.clone(), "x", None).unwrap();
    assert_eq!(std::fs::read_to_string(&long).unwrap(), "x");

    let mine = f.ws.join(".abtmp-0123456789abcdef");
    write(&mine, "user data");
    std::fs::File::options()
        .write(true)
        .open(&mine)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    f.fs.write(f.ws.join("b.txt"), "y", None).unwrap();
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), "user data");
    let v = f.fs.read(mine.clone()).unwrap().version;
    f.fs.write(mine.clone(), "edited", Some(&v)).unwrap();
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), "edited");
}

// 잡는 결함: 읽기 전용 파일을 저장이 새 파일로 바꿔 넣어 덮어쓴다. 바꿔 넣은 파일이 원본의 확장 속성(Finder 태그 등)을 잃는다.
#[test]
fn saving_refuses_a_read_only_file_and_keeps_extended_attributes() {
    let f = fixture(None);
    let ro = f.ws.join("ro.txt");
    write(&ro, "keep");
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o444)).unwrap();
    let v = f.fs.read(ro.clone()).unwrap().version;
    assert!(f.fs.write(ro.clone(), "mine", Some(&v)).is_err());
    assert_eq!(std::fs::read_to_string(&ro).unwrap(), "keep");

    let tagged = f.ws.join("tagged.txt");
    write(&tagged, "one");
    set_xattr(&tagged, "com.agentbridge.test", b"tag");
    let v = f.fs.read(tagged.clone()).unwrap().version;
    let ino = std::fs::metadata(&tagged).unwrap().ino();
    f.fs.write(tagged.clone(), "two", Some(&v)).unwrap();
    assert_eq!(
        get_xattr(&tagged, "com.agentbridge.test").as_deref(),
        Some(&b"tag"[..])
    );
    // 내 파일이고 옮기기가 되면 바꿔 넣는다(새 inode).
    assert_ne!(std::fs::metadata(&tagged).unwrap().ino(), ino);
}

// 잡는 결함: 원본의 ACL·확장 속성을 옮기지 못해도(확장 속성 읽기를 막는 ACL) 새 파일로 바꿔 넣어 그것들을 잃는다 — 옮기지
// 못하면 원래 파일에 제자리로 써서 메타데이터를 그대로 둬야 한다.
#[test]
fn saving_writes_in_place_when_the_metadata_cannot_be_copied() {
    let f = fixture(None);
    let p = f.ws.join("guarded.txt");
    write(&p, "one");
    set_xattr(&p, "com.agentbridge.test", b"tag");
    let ok = std::process::Command::new("/bin/chmod")
        .args(["+a", "everyone deny readextattr"])
        .arg(&p)
        .status()
        .unwrap();
    assert!(ok.success());
    let ino = std::fs::metadata(&p).unwrap().ino();
    let v = f.fs.read(p.clone()).unwrap().version;
    f.fs.write(p.clone(), "two", Some(&v)).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "two");
    assert_eq!(std::fs::metadata(&p).unwrap().ino(), ino);
    let acl = std::process::Command::new("/bin/ls")
        .arg("-le")
        .arg(&p)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&acl.stdout).contains("deny readextattr"));
}

// 잡는 결함: 생성 전용 저장이 그 자리의 폴더를 '내용을 못 읽음'으로 보고 conflict가 아닌 오류를 내거나, diskVersion을 null로
// 줘서 편집기가 '지워졌다'로 보고 다시 만들기를 되풀이한다.
#[test]
fn a_create_only_write_onto_a_folder_is_a_conflict_with_a_version() {
    let f = fixture(None);
    std::fs::create_dir_all(f.ws.join("d")).unwrap();
    let err = f.fs.write(f.ws.join("d"), "x", None).unwrap_err();
    assert_eq!(err.kind, CONFLICT);
    assert!(err.data.unwrap()["diskVersion"].is_string());
}

// 잡는 결함: 등록 때 없던 뿌리 경로를 적힌 그대로 찾기 뿌리로 써서, 그 뒤 그 자리에 생긴 링크를 따라 뿌리 밖을 걷는다.
#[test]
fn a_root_unresolved_at_registration_is_not_searched() {
    let f = fixture(None);
    write(&f.out.join("secret.rs"), "");
    let later = f.ws.parent().unwrap().join("later");
    reg(&f.fs, &later, vec![later.clone()]);
    symlink(&f.out, &later).unwrap();
    assert!(
        f.fs.find(later.to_str().unwrap(), "secret", 10)
            .unwrap()
            .is_empty()
    );
}

// 잡는 결함: FSEvents의 '다시 훑어라'가 뿌리보다 위 폴더로 오면 그 아래 뿌리와 설정 파일을 다시 읽지 않는다.
#[test]
fn a_rescan_above_the_roots_reaches_every_root_below_and_the_settings_file() {
    let dir = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(base.join("a/ws")).unwrap();
    let ws = access::Root::new(base.join("a/ws")).unwrap();
    let settings = base.join("a/core/settings.json");
    let targets = vec![
        watch::Target {
            workspace: Some("w".into()),
            root: ws.clone(),
        },
        watch::Target {
            workspace: None,
            root: access::Root {
                given: settings.clone(),
                real: settings.clone(),
            },
        },
    ];
    let msgs = watch::group(&targets, vec![watch::Raw::rescan(Some(base.join("a")))]);
    assert!(
        msgs.contains(
            &json!({ "workspacePath": "w", "changes": [{ "path": ws.given, "kind": "rescan" }] })
        ),
        "{msgs:?}"
    );
    assert!(
        msgs.iter().any(|m| m["workspacePath"].is_null()),
        "{msgs:?}"
    );
}

// 잡는 결함: 늦게 생긴 core 폴더의 감시를 다시 걸어도, 그 사이 생기거나 바뀐 설정 파일을 알리지 않아 화면이 옛 내용을 쥔다.
#[test]
fn a_recovered_watch_announces_its_target() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    let seen = subscribe_all(&f.fs);
    std::thread::sleep(Duration::from_millis(300));
    write(&core.join("settings.json"), "{}");
    let msgs = wait_for(&seen, |m| !changes_of(m, Value::Null).is_empty());
    assert!(!changes_of(&msgs, Value::Null).is_empty(), "{msgs:?}");
}

fn create_event(path: PathBuf) -> notify::Event {
    notify::Event::new(notify::EventKind::Create(notify::event::CreateKind::File)).add_path(path)
}

// 잡는 결함: 변경이 몰리면 감시 콜백이 큐에 끝없이 쌓는다 — 경로 변경뿐 아니라 '다시 훑어라'와 뿌리 밖 경로(설정 파일 폴더
// 등)도 상한에 넣어야 하고, 넘치면 고정 대상(뿌리·설정 파일)마다 다시 읽기 하나만 넣는다.
#[test]
fn the_watch_queue_stops_at_its_limit_with_one_rescan_per_fixed_target() {
    let (tx, rx) = std::sync::mpsc::channel();
    let root = PathBuf::from("/r");
    let settings = PathBuf::from("/core/settings.json");
    let intake = watch::Intake::new(tx, vec![root.clone()], Some(settings.clone()), 3);
    for i in 0..50 {
        let notice = notify::Event::new(notify::EventKind::Other)
            .set_flag(notify::event::Flag::Rescan)
            .add_path(root.join(format!("d{i}")));
        intake.send(notice);
        intake.send(create_event(PathBuf::from(format!("/elsewhere/f{i}"))));
        intake.send(create_event(root.join(format!("f{i}"))));
        intake.send(create_event(settings.clone()));
    }
    let queued: Vec<watch::Raw> = rx.try_iter().collect();
    assert_eq!(queued.len(), 5, "{queued:?}");
    assert!(queued.contains(&watch::Raw::rescan(Some(root))));
    assert!(queued.contains(&watch::Raw::rescan(Some(settings))));
}

// 잡는 결함: 묶음이 상한을 넘은 뒤에도 변경마다 쌓아 두고, 넘친 변경을 품은 뿌리 중 첫 뿌리만 다시 읽게 해 겹친(안쪽) 뿌리의
// 트리가 디스크와 어긋난다.
#[test]
fn an_overflowing_batch_rescans_every_root_holding_the_changes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("x/sub")).unwrap();
    let outer = access::Root::new(dir.path().join("x")).unwrap();
    let inner = access::Root::new(dir.path().join("x/sub")).unwrap();
    let targets = vec![
        watch::Target {
            workspace: Some("a".into()),
            root: outer.clone(),
        },
        watch::Target {
            workspace: Some("b".into()),
            root: inner.clone(),
        },
    ];
    let mut batch = watch::Batch::new(&targets, 2);
    for i in 0..100 {
        batch.push(watch::Raw {
            path: Some(inner.real.join(format!("f{i}"))),
            created: true,
            rescan: false,
        });
    }
    assert!(batch.len() <= 2, "{}", batch.len());
    let msgs = watch::group(&targets, batch.into_raws());
    for (ws, root) in [("a", &outer), ("b", &inner)] {
        assert!(
            changes_of(&msgs, json!(ws)).contains(&json!({ "path": root.given, "kind": "rescan" })),
            "{msgs:?}"
        );
    }
}

// 잡는 결함: 묶음이 경로 변경만 상한에 넣고 '다시 읽기'는 경로마다 끝없이 쌓아, 폴더마다 다시 읽으라는 알림이 쏟아지는 때
// (넘침 복구 중 등) 묶음이 상한 없이 커진다. 다시 읽기도 상한을 넘으면 그 뿌리의 다시 읽기 하나로 합쳐야 하고, '전부 다시 읽기'는 남아야 한다.
#[test]
fn an_overflowing_batch_collapses_per_folder_rescans_into_the_root_and_keeps_rescan_all() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("x")).unwrap();
    let root = access::Root::new(dir.path().join("x")).unwrap();
    let targets = vec![watch::Target {
        workspace: Some("a".into()),
        root: root.clone(),
    }];
    let mut batch = watch::Batch::new(&targets, 2);
    for i in 0..100 {
        batch.push(watch::Raw::rescan(Some(root.real.join(format!("d{i}")))));
    }
    batch.push(watch::Raw::rescan(None));
    assert!(batch.len() <= 3, "{}", batch.len());
    let msgs = watch::group(&targets, batch.into_raws());
    assert_eq!(
        changes_of(&msgs, json!("a")),
        vec![json!({ "path": root.given, "kind": "rescan" })],
        "{msgs:?}"
    );
}

// 잡는 결함: 대소문자를 가리는 볼륨에서 a와 A가 같은 파일의 하드 링크일 때 a→A를 '대소문자만 바꾸기'로 보아 아무 일도 하지
// 않고 성공으로 알린다. 대소문자를 가리지 않는 볼륨의 진짜 대소문자 바꾸기는 된다.
#[test]
fn a_case_change_needs_the_target_name_not_listed_separately() {
    use std::ffi::OsStr;
    let (a, b) = (OsStr::new("a.txt"), OsStr::new("A.txt"));
    assert!(ops::is_case_change(a, b, true, false));
    assert!(!ops::is_case_change(a, b, true, true));
}

// 잡는 결함: 겹친 뿌리(레포 안 폴더를 뿌리로 더함)에서 같은 파일이 두 번 나와 찾기 결과 자리를 차지한다.
#[test]
fn find_lists_a_file_under_nested_roots_once() {
    let f = fixture(None);
    write(&f.ws.join("sub/only.rs"), "");
    reg(&f.fs, &f.ws, vec![f.ws.clone(), f.ws.join("sub")]);
    let found = f.fs.find(f.ws.to_str().unwrap(), "only", 10).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
}

// 잡는 결함: 레포 안 폴더를 뿌리로 더한 워크스페이스에서 위 뿌리 기준 경로(`ws/sub/only.rs`)로 찾으면, 위 뿌리는 그 폴더를 건너뛰고
// 안쪽 뿌리는 제 기준 경로(`sub/only.rs`)로만 맞춰 아무것도 못 찾는다.
#[test]
fn find_matches_a_nested_root_file_by_the_outer_roots_path_too() {
    let f = fixture(None);
    write(&f.ws.join("sub/only.rs"), "");
    reg(&f.fs, &f.ws, vec![f.ws.clone(), f.ws.join("sub")]);
    let found = f.fs.find(f.ws.to_str().unwrap(), "ws/sub/only", 10).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].path, f.ws.join("sub/only.rs"));
    // 안쪽 뿌리 기준 경로로도 여전히 찾고, 같은 파일이 두 번 나오지 않는다.
    let inner = f.fs.find(f.ws.to_str().unwrap(), "sub/only", 10).unwrap();
    assert_eq!(inner.len(), 1, "{inner:?}");
}

// 잡는 결함: 기억 폴더(`~/agentbridge/global/...`)를 Finder로 열 때 워크스페이스 밖이라 `outside-root`로 거절된다.
#[test]
fn reveal_opens_a_folder_under_the_core_home() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    write(&core.join("settings.json"), "{}");
    let docs = core.join("global/profiles/default/docs");
    std::fs::create_dir_all(&docs).unwrap();

    assert_eq!(
        f.fs.check(&docs, Op::Reveal).unwrap(),
        std::fs::canonicalize(&docs).unwrap()
    );
}

// 잡는 결함: 프로젝트 기억 폴더가 아직 없으면 '폴더 열기'가 io 오류로 끝난다. 없으면 있는 가장 가까운 위 폴더(core 홈 안)를 연다.
// 홈 밖이거나 이미 있는 경로는 그대로 둔다.
#[test]
fn a_missing_memory_folder_reveals_the_nearest_existing_parent_inside_the_core_home() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    write(&core.join("settings.json"), "{}");
    let projects = core.join("global/projects");
    std::fs::create_dir_all(&projects).unwrap();

    let access = f.fs.access();
    let missing = projects.join("h-taek-new/docs");
    assert_eq!(
        access.nearest_existing_in_core_home(&missing),
        Some(projects.clone())
    );
    // 이미 있으면 바꾸지 않고, 홈 밖은 건드리지 않는다.
    assert_eq!(access.nearest_existing_in_core_home(&projects), None);
    assert_eq!(
        access.nearest_existing_in_core_home(&f.out.join("nope/x")),
        None
    );
}

// 잡는 결함: 홈 허용이 Reveal을 넘어 읽기·목록·만들기까지 열린다.
#[test]
fn only_reveal_is_allowed_under_the_core_home() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    write(&core.join("settings.json"), "{}");
    let docs = core.join("global/profiles/default/docs");
    write(&docs.join("x.md"), "x");

    assert_eq!(kind(f.fs.check(&docs.join("x.md"), Op::File)), OUTSIDE_ROOT);
    assert_eq!(kind(f.fs.check(&docs, Op::List)), OUTSIDE_ROOT);
    assert_eq!(kind(f.fs.check(&docs.join("new"), Op::Entry)), OUTSIDE_ROOT);
}

// 잡는 결함: 홈 허용이 홈 밖 폴더 열기까지 넓어진다.
#[test]
fn reveal_outside_the_core_home_and_workspace_is_refused() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    write(&core.join("settings.json"), "{}");

    assert_eq!(kind(f.fs.check(&f.out, Op::Reveal)), OUTSIDE_ROOT);
}

// 잡는 결함: 홈 안의 폴더 링크가 밖을 가리키는데 홈 안 경로로 보여 밖이 열린다.
#[test]
fn a_link_in_the_core_home_to_outside_is_not_revealed() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    write(&core.join("settings.json"), "{}");
    write(&f.out.join("x.md"), "x");
    std::os::unix::fs::symlink(&f.out, core.join("escape")).unwrap();

    assert_eq!(
        kind(f.fs.check(&core.join("escape/x.md"), Op::Reveal)),
        OUTSIDE_ROOT
    );
}

// 잡는 결함: md 미리보기의 그림 읽기가 뿌리 밖 파일이나 그림이 아닌 파일(비밀 글)을 내준다, 또는 그림을 data 주소로 못 만든다.
#[test]
fn images_are_read_as_data_urls_only_inside_the_roots_and_only_by_image_extension() {
    let f = fixture(None);
    std::fs::write(f.ws.join("a.png"), [0x89, b'P', b'N', b'G']).unwrap();
    write(&f.ws.join("notes.txt"), "secret");
    std::fs::write(f.out.join("b.png"), [1, 2, 3]).unwrap();

    assert_eq!(
        f.fs.read_image(f.ws.join("a.png")).unwrap(),
        "data:image/png;base64,iVBORw=="
    );
    assert_eq!(kind(f.fs.read_image(f.ws.join("notes.txt"))), INVALID);
    assert_eq!(kind(f.fs.read_image(f.out.join("b.png"))), OUTSIDE_ROOT);
}
