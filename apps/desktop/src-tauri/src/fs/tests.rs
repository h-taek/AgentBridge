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
    fs.watch_set(fs.generation(), ws.to_str().unwrap(), roots, vec![], None)
        .unwrap();
}

fn fixture(settings: Option<&str>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let ws = join(dir.path(), "ws");
    let out = join(dir.path(), "out");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let fs = Fs::new(settings.map(|name| join(dir.path(), name)));
    reg(&fs, &ws, vec![ws.clone()]);
    Fixture {
        _dir: dir,
        ws,
        out,
        fs,
    }
}

// 잡는 결함: 작업 공간 밖 파일(끌어 놓은 파일)을 편집기 탭으로 열고 고치지 못한다(spec/02 6.3절). 반대로 `..` 마디가 든 경로를
// 받는다.
#[test]
fn files_outside_the_workspace_are_read_and_written_but_dot_dot_is_refused() {
    let f = fixture(None);
    write(&f.out.join("x.txt"), "out");
    let read = f.fs.read(f.out.join("x.txt"), false, None).unwrap();
    assert_eq!(read.content.as_deref(), Some("out"));
    f.fs.write(f.out.join("x.txt"), "y", Some(&read.version))
        .unwrap();
    assert_eq!(std::fs::read_to_string(f.out.join("x.txt")).unwrap(), "y");
    assert_eq!(f.fs.list(f.out.clone()).unwrap().len(), 1);
    let dotdot = PathBuf::from(format!("{}/../out/x.txt", f.ws.display()));
    assert_eq!(kind(f.fs.read(dotdot, false, None)), INVALID);
}

// 잡는 결함: 마지막으로 읽은 뒤 바깥에서 바뀐 파일을 저장이 덮어쓴다. 저장이 돌려준 버전이 다시 읽은 버전과 달라 편집기가
// 자기 저장의 감시 메아리를 바깥 변경으로 본다.
#[test]
fn conditional_write_refuses_a_stale_version_without_writing() {
    let f = fixture(None);
    let p = f.ws.join("a.txt");
    write(&p, "one");
    let first = f.fs.read(p.clone(), false, None).unwrap().version;

    let saved = f.fs.write(p.clone(), "two", Some(&first)).unwrap();
    assert_eq!(f.fs.read(p.clone(), false, None).unwrap().version, saved);

    write(&p, "outside");
    let err = f.fs.write(p.clone(), "mine", Some(&saved)).unwrap_err();
    assert_eq!(err.kind, CONFLICT);
    let disk = f.fs.read(p.clone(), false, None).unwrap().version;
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

// 잡는 결함: 파일 트리에 놓은 항목이 같은 이름의 파일을 묻지 않고 덮어 그 내용을 잃거나, 거절하면서 일부는 이미 복사해 둔다.
// 폴더를 안 내용 없이 복사하거나, 폴더를 자기 안으로 복사해 끝없이 내려간다. 원래 폴더에 다시 놓은 파일을 같은 이름으로 보고
// 거절한다(바꾸기를 고르면 원본을 휴지통에 넣게 된다). 기대값 출처: spec/02 6.3절 '파일 끌어 놓기'.
#[test]
fn copying_into_a_folder_asks_before_replacing_and_copies_folders_whole() {
    let f = fixture(None);
    write(&f.out.join("a.txt"), "new");
    write(&f.out.join("pics/deep/p.txt"), "p");
    write(&f.ws.join("a.txt"), "old");

    let err =
        f.fs.copy_into(
            vec![f.out.join("pics"), f.out.join("a.txt")],
            f.ws.clone(),
            false,
        )
        .unwrap_err();
    assert_eq!(err.kind, INVALID);
    assert_eq!(
        err.data,
        Some(json!({ "reason": "exists", "names": ["a.txt"] }))
    );
    assert_eq!(std::fs::read_to_string(f.ws.join("a.txt")).unwrap(), "old");
    assert!(!f.ws.join("pics").exists());

    let done =
        f.fs.copy_into(vec![f.out.join("pics")], f.ws.clone(), false)
            .unwrap();
    assert_eq!(done, vec![f.ws.join("pics")]);
    assert_eq!(
        std::fs::read_to_string(f.ws.join("pics/deep/p.txt")).unwrap(),
        "p"
    );

    assert_eq!(
        f.fs.copy_into(vec![f.ws.join("a.txt")], f.ws.clone(), false)
            .unwrap(),
        Vec::<PathBuf>::new()
    );
    let inside =
        f.fs.copy_into(vec![f.ws.join("pics")], f.ws.join("pics/deep"), false)
            .unwrap_err();
    assert_eq!(inside.data, Some(json!({ "reason": "inside" })));
}

// 잡는 결함: 트리에서 옮긴 항목이 같은 이름의 파일을 말없이 덮거나, 폴더가 자기 안으로 들어가 사라지거나, 바꾸면서 놓을 것까지
// 치운다. 이름이 같은 두 파일을 함께 옮겨 하나를 잃는다. 뿌리 폴더를 옮긴다. 기대값 출처: spec/02 6.3절 '파일 끌어 놓기'.
#[test]
fn moving_into_a_folder_never_loses_a_file() {
    let f = fixture(None);
    write(&f.ws.join("a.txt"), "new");
    write(&f.ws.join("d/a.txt"), "old");
    write(&f.ws.join("d/d/deep.txt"), "deep");
    write(&f.ws.join("b/c.txt"), "c");
    let go = |from: &[&str], to: &str, replace| {
        let from = from.iter().map(|p| f.ws.join(p)).collect();
        f.fs.move_into(from, f.ws.join(to), replace)
    };
    let text = |p: &str| std::fs::read_to_string(f.ws.join(p)).unwrap();

    // 하나라도 거절되면 아무것도 옮기지 않는다.
    let err = go(&["b/c.txt", "a.txt"], "d", false).unwrap_err();
    assert_eq!(
        err.data,
        Some(json!({ "reason": "exists", "names": ["a.txt"] }))
    );
    assert_eq!((text("a.txt"), text("b/c.txt")), ("new".into(), "c".into()));
    assert_eq!(kind(go(&["d"], "d/d", true)), INVALID);
    assert_eq!(kind(go(&["d/d"], "", true)), INVALID);
    assert_eq!(text("d/d/deep.txt"), "deep");
    assert_eq!(kind(go(&["a.txt", "d/a.txt"], "b", true)), INVALID);
    assert_eq!(
        kind(f.fs.move_into(vec![f.ws.clone()], f.out.clone(), true)),
        INVALID
    );

    let done = go(&["a.txt", "b"], "d", true).unwrap();
    assert_eq!(done.failed, None);
    let to: Vec<_> = done.moved.iter().map(|m| m.to.clone()).collect();
    assert_eq!(to, [f.ws.join("d/a.txt"), f.ws.join("d/b")]);
    assert_eq!(
        (text("d/a.txt"), text("d/b/c.txt")),
        ("new".into(), "c".into())
    );
    assert!(!f.ws.join("a.txt").exists() && !f.ws.join("b").exists());
}

// 잡는 결함: 섹션에 넣은 뿌리 밖 파일이 이름으로 찾아지지 않거나, 옆의 넣지 않은 파일까지 나온다. 구성 파일이 아직 없을 때
// 걸면 나중에 만들어도 알리지 않아 화면이 그대로다. 기대값 출처: spec/02 6.1절 · 6.4절.
#[test]
fn section_items_outside_the_roots_are_found_and_a_late_layout_file_is_announced() {
    let f = fixture(None);
    write(&f.out.join("note.md"), "");
    write(&f.out.join("note-other.md"), "");
    let layout = f.out.join("state/layout.json");
    let ws = f.ws.to_str().unwrap();
    f.fs.watch_set(
        f.fs.generation(),
        ws,
        vec![f.ws.clone()],
        vec![f.out.join("note.md")],
        Some(layout.clone()),
    )
    .unwrap();
    let found = f.fs.find(ws, "note", 10).unwrap();
    let names: Vec<_> = found.iter().map(|x| x.relative.as_str()).collect();
    assert_eq!(names, ["out/note.md"]);

    let seen = subscribe_all(&f.fs);
    write(&layout, "{}");
    wait_for(&seen, |msgs| {
        changes_of(msgs, json!(ws))
            .iter()
            .any(|c| c["path"] == json!(layout))
    });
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
        c.iter().any(|x| x["path"] == json!(join(&f.ws, "new.txt")))
            && c.iter().any(|x| x["path"] == json!(join(&f.ws, "old.txt")))
            && !changes_of(m, Value::Null).is_empty()
    });
    let mine = changes_of(&msgs, ws);
    assert!(
        mine.contains(&json!({ "path": join(&f.ws, "new.txt"), "kind": "create", "isDir": false })),
        "{msgs:?}"
    );
    assert!(
        mine.contains(&json!({ "path": join(&f.ws, "old.txt"), "kind": "remove" })),
        "{msgs:?}"
    );
    assert!(
        mine.iter()
            .all(|c| !c["path"].as_str().unwrap().contains("/.git")),
        "{msgs:?}"
    );
    assert_eq!(
        changes_of(&msgs, Value::Null)[0]["path"],
        json!(join(&core, "settings.json"))
    );
}

#[cfg(unix)]
use std::os::unix::fs::symlink;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
/// Windows는 파일 링크와 폴더 링크가 따로다.
#[cfg(windows)]
fn symlink(to: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    let (to, link) = (to.as_ref(), link.as_ref());
    if link.parent().unwrap().join(to).is_dir() {
        std::os::windows::fs::symlink_dir(to, link)
    } else {
        std::os::windows::fs::symlink_file(to, link)
    }
}

use crate::error::UNAVAILABLE;

// 잡는 결함: 끊어진 링크에 저장하면 링크를 파일로 덮어써 링크가 사라진다. 대상을 만들어야 한다.
#[test]
fn writing_through_a_dangling_link_creates_its_target() {
    let f = fixture(None);
    symlink(f.ws.join("made.txt"), f.ws.join("in-link.txt")).unwrap();
    f.fs.write(f.ws.join("in-link.txt"), "y", None).unwrap();
    assert_eq!(std::fs::read_to_string(f.ws.join("made.txt")).unwrap(), "y");
    assert!(
        std::fs::symlink_metadata(f.ws.join("in-link.txt"))
            .unwrap()
            .file_type()
            .is_symlink()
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
    // 폴더 링크를 지우는 함수가 운영체제마다 다르다.
    std::fs::remove_file(&link)
        .or_else(|_| std::fs::remove_dir(&link))
        .unwrap();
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
    #[cfg(unix)]
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
    symlink(&real, f.ws.join("link.txt")).unwrap();

    let v =
        f.fs.read(f.ws.join("link.txt"), false, None)
            .unwrap()
            .version;
    f.fs.write(f.ws.join("link.txt"), "two", Some(&v)).unwrap();

    assert!(
        std::fs::symlink_metadata(f.ws.join("link.txt"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "two");
    #[cfg(unix)]
    assert_eq!(
        std::fs::metadata(&real).unwrap().permissions().mode() & 0o777,
        0o640
    );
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
    let disk = f.fs.read(p.clone(), false, None).unwrap().version;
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

// 잡는 결함: 다시 불러온 문서 앞의 문서가 늦게 보낸 뿌리 알리기가 새 문서의 워크스페이스(감시 · 찾기)를 되살린다.
#[test]
fn registrations_from_an_earlier_document_are_dropped() {
    let f = fixture(None);
    write(&f.ws.join("a.txt"), "a");
    let old = f.fs.generation();
    f.fs.page_loaded();

    let err =
        f.fs.watch_set(
            old,
            f.ws.to_str().unwrap(),
            vec![f.ws.clone()],
            vec![],
            None,
        )
        .unwrap_err();
    assert_eq!(err.kind, UNAVAILABLE);
    assert_eq!(
        kind(f.fs.find(f.ws.to_str().unwrap(), "a", 10)),
        OUTSIDE_ROOT
    );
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
    let err = find::find(&roots, &[], "a", 10, &|| true).unwrap_err();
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
        json!(join(&core, "settings.json")),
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
            .any(|c| c["path"] == json!(join(&ws, "marker.txt")))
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
    let root = access::Root::new(join(dir.path(), "")).unwrap();
    let targets = vec![watch::Target {
        workspace: Some("w".into()),
        root: root.clone(),
        single: false,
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
            { "path": join(&root.given, "sub"), "kind": "rescan" },
        ] })]
    );
}

// ─── 라운드 2 ───

#[cfg(unix)]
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

#[cfg(unix)]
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
    let v = f.fs.read(mine.clone(), false, None).unwrap().version;
    f.fs.write(mine.clone(), "edited", Some(&v)).unwrap();
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), "edited");
}

// 잡는 결함: 읽기 전용 파일을 저장이 새 파일로 바꿔 넣어 덮어쓴다.
#[test]
fn saving_refuses_a_read_only_file() {
    let f = fixture(None);
    let ro = f.ws.join("ro.txt");
    write(&ro, "keep");
    let mut locked = std::fs::metadata(&ro).unwrap().permissions();
    locked.set_readonly(true);
    std::fs::set_permissions(&ro, locked).unwrap();
    let v = f.fs.read(ro.clone(), false, None).unwrap().version;
    assert!(f.fs.write(ro.clone(), "mine", Some(&v)).is_err());
    assert_eq!(std::fs::read_to_string(&ro).unwrap(), "keep");
}

// 잡는 결함: 바꿔 넣은 파일이 원본의 확장 속성(Finder 태그 등)을 잃는다.
#[cfg(unix)]
#[test]
fn saving_keeps_extended_attributes() {
    let f = fixture(None);
    let tagged = f.ws.join("tagged.txt");
    write(&tagged, "one");
    set_xattr(&tagged, "com.ergane.test", b"tag");
    let v = f.fs.read(tagged.clone(), false, None).unwrap().version;
    let ino = std::fs::metadata(&tagged).unwrap().ino();
    f.fs.write(tagged.clone(), "two", Some(&v)).unwrap();
    assert_eq!(
        get_xattr(&tagged, "com.ergane.test").as_deref(),
        Some(&b"tag"[..])
    );
    // 내 파일이고 옮기기가 되면 바꿔 넣는다(새 inode).
    assert_ne!(std::fs::metadata(&tagged).unwrap().ino(), ino);
}

// 잡는 결함: 원본의 ACL·확장 속성을 옮기지 못해도(확장 속성 읽기를 막는 ACL) 새 파일로 바꿔 넣어 그것들을 잃는다 — 옮기지
// 못하면 원래 파일에 제자리로 써서 메타데이터를 그대로 둬야 한다.
#[cfg(unix)]
#[test]
fn saving_writes_in_place_when_the_metadata_cannot_be_copied() {
    let f = fixture(None);
    let p = f.ws.join("guarded.txt");
    write(&p, "one");
    set_xattr(&p, "com.ergane.test", b"tag");
    let ok = std::process::Command::new("/bin/chmod")
        .args(["+a", "everyone deny readextattr"])
        .arg(&p)
        .status()
        .unwrap();
    assert!(ok.success());
    let ino = std::fs::metadata(&p).unwrap().ino();
    let v = f.fs.read(p.clone(), false, None).unwrap().version;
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
    let base = ergane_platform::path::real(dir.path()).unwrap();
    std::fs::create_dir_all(base.join("a/ws")).unwrap();
    let ws = access::Root::new(base.join("a/ws")).unwrap();
    let settings = base.join("a/core/settings.json");
    let targets = vec![
        watch::Target {
            workspace: Some("w".into()),
            root: ws.clone(),
            single: false,
        },
        watch::Target {
            workspace: None,
            root: access::Root {
                given: settings.clone(),
                real: settings.clone(),
            },
            single: true,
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
            single: false,
        },
        watch::Target {
            workspace: Some("b".into()),
            root: inner.clone(),
            single: false,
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
        single: false,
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
    let found =
        f.fs.find(f.ws.to_str().unwrap(), "ws/sub/only", 10)
            .unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].path, f.ws.join("sub/only.rs"));
    // 안쪽 뿌리 기준 경로로도 여전히 찾고, 같은 파일이 두 번 나오지 않는다.
    let inner = f.fs.find(f.ws.to_str().unwrap(), "sub/only", 10).unwrap();
    assert_eq!(inner.len(), 1, "{inner:?}");
}

// 잡는 결함: 기억 폴더(`~/ergane/global/...`)를 Finder로 열 때 워크스페이스 밖이라 `outside-root`로 거절된다.
#[test]
fn reveal_opens_a_folder_under_the_core_home() {
    let f = fixture(Some("core/settings.json"));
    let core = f.ws.parent().unwrap().join("core");
    write(&core.join("settings.json"), "{}");
    let docs = core.join("global/profiles/default/docs");
    std::fs::create_dir_all(&docs).unwrap();

    assert_eq!(
        f.fs.check(&docs, Op::Reveal).unwrap(),
        ergane_platform::path::real(&docs).unwrap()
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

// 잡는 결함: 큰 파일 확인 기준이 500MB가 아니어서(예전 10MB) 보통 크기의 큰 글 파일이 편집기에 안 열리거나, 기준을 넘는 파일을
// 확인 없이 메모리에 다 올린다. 확인한 파일을 크기 때문에 거절한다(spec/02 6.3절). 열어도 볼 수 없는 이진 파일(나눈 압축 파일 등)을
// 열겠냐고 묻는다.
#[test]
fn text_beyond_500mb_waits_for_confirmation_and_then_opens_whatever_its_size() {
    let f = fixture(None);
    // 뒤가 빈(디스크를 쓰지 않는) 파일이다.
    let sized = |name: &str, head: &[u8], len: u64| {
        std::fs::write(f.ws.join(name), head).unwrap();
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(f.ws.join(name))
            .unwrap();
        file.set_len(len).unwrap();
        f.ws.join(name)
    };
    let text = vec![b'a'; pieces::PIECE];
    let mid = sized("mid.txt", &text, ops::MAX_READ_BYTES);
    let r = f.fs.read(mid, false, None).unwrap();
    assert!(!r.too_large && r.content.is_some());
    let huge = sized("huge.txt", &text, 5_000_000_000);
    let r = f.fs.read(huge.clone(), false, None).unwrap();
    assert!(r.too_large && r.content.is_none());
    let r = f.fs.read(huge, true, None).unwrap();
    assert!(!r.too_large && r.content.is_some() && r.reading.is_some());
    let binary = sized("split.z01", b"PK\x07\x08\0", ops::MAX_READ_BYTES + 1);
    let r = f.fs.read(binary, false, None).unwrap();
    assert!(r.binary && !r.too_large);
}

// 잡는 결함: 조각 경계에 걸린 한글이 깨져 큰 파일이 이진 파일로 보이거나 다른 글이 저장된다. 조각으로 읽은 버전이 디스크와 어긋나 큰
// 파일은 저장할 때마다 충돌로 멈춘다. 도중에 그만둔 저장이나 충돌한 저장이 원래 파일을 건드리거나, 저장이 파일 권한을 바꾼다.
#[test]
fn a_file_read_and_saved_in_pieces_stays_whole() {
    let f = fixture(None);
    let p = f.ws.join("big.txt");
    // 세 바이트 글자라 8MiB 경계가 글자 가운데에 걸린다.
    let old = "가".repeat(pieces::PIECE / 3 + 1000);
    write(&p, &old);
    #[cfg(unix)]
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o640)).unwrap();

    let first = f.fs.read_start(p.clone(), false, None).unwrap();
    let last = f.fs.read_more(first["more"].as_u64().unwrap()).unwrap();
    let text = |v: &Value| v["content"].as_str().unwrap().to_owned();
    assert!(text(&first) + &text(&last) == old);
    let version = last["version"].as_str().unwrap();
    let again = f.fs.read_start(p.clone(), false, Some(version)).unwrap();
    assert_eq!(
        (&again["unchanged"], &again["content"]),
        (&json!(true), &Value::Null)
    );

    let send = |parts: &[&str]| {
        let id = f.fs.write_start().unwrap();
        for part in parts {
            f.fs.write_more(id, part).unwrap();
        }
        id
    };
    f.fs.drop_pieces(send(&["half"]));
    assert!(std::fs::read_to_string(&p).unwrap() == old);

    let id = send(&[&old, "끝"]);
    let saved = f.fs.write_end(id, p.clone(), Some(version)).unwrap();
    assert!(std::fs::read_to_string(&p).unwrap() == format!("{old}끝"));
    #[cfg(unix)]
    assert_eq!(
        std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o640
    );

    let e = f.fs.write_end(send(&["mine"]), p.clone(), Some(version));
    assert_eq!(e.unwrap_err().kind, CONFLICT);
    f.fs.write_end(send(&["next"]), p.clone(), Some(&saved))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "next");
    assert_eq!(std::fs::read_dir(&f.ws).unwrap().count(), 1);
}
