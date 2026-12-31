use super::*;

struct Repo(tempfile::TempDir);

impl Repo {
    fn new(files: &[(&str, &str)]) -> Repo {
        let r = Repo(tempfile::tempdir().unwrap());
        files.iter().for_each(|(p, s)| r.write(p, s));
        r
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.0.path().join("src").join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn remove(&self, path: &str) {
        std::fs::remove_file(self.0.path().join("src").join(path)).unwrap();
    }

    /// 색인하고 관계를 글로 낸다.
    fn index(&self, db: &str, skip: &[&str]) -> Vec<String> {
        let db = self.0.path().join(db);
        let skip = skip.iter().map(|s| (*s).to_owned()).collect();
        run(&self.0.path().join("src"), &db, &skip, 2, &|_| {}).unwrap();
        let c = Connection::open(&db).unwrap();
        let sql = "SELECT e.kind || ' ' || a.path || ':' || coalesce(s.name, '') || ' -> ' || b.path || ':' || coalesce(t.name, '') || ':' || coalesce(t.line, 0) || ' ' || e.certain
             FROM edges e JOIN files a ON a.id = e.from_file JOIN files b ON b.id = e.to_file
             LEFT JOIN symbols s ON s.id = e.from_symbol LEFT JOIN symbols t ON t.id = e.to_symbol ORDER BY 1";
        c.prepare(sql)
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// 이어서 고친 색인이 처음부터 만든 색인과 같아야 한다.
    #[track_caller]
    fn same_as_fresh(&self, n: usize) -> Vec<String> {
        let kept = self.index("kept.sqlite", &[]);
        assert_eq!(kept, self.index(&format!("fresh{n}.sqlite"), &[]));
        kept
    }
}

#[test]
fn updating_matches_indexing_from_scratch() {
    let r = Repo::new(&[
        ("a.py", "def help_me():\n    pass\n"),
        (
            "b.py",
            "from a import help_me\ndef go():\n    help_me()\n    other_fn()\n",
        ),
    ]);
    assert_eq!(
        r.same_as_fresh(0),
        [
            "call b.py:go -> a.py:help_me:1 1",
            "import b.py: -> a.py::0 1"
        ]
    );
    // 정의가 아래로 밀렸다. 부르는 파일은 그대로다.
    r.write("a.py", "import os\n\ndef help_me():\n    pass\n");
    assert!(
        r.same_as_fresh(1)
            .contains(&"call b.py:go -> a.py:help_me:3 1".to_owned())
    );
    // 부르던 이름의 정의가 새 파일에 생겼다.
    r.write("c.py", "def other_fn():\n    pass\n");
    assert!(
        r.same_as_fresh(2)
            .contains(&"call b.py:go -> c.py:other_fn:1 0".to_owned())
    );
    r.remove("a.py");
    assert_eq!(r.same_as_fresh(3), ["call b.py:go -> c.py:other_fn:1 0"]);
}

#[test]
fn skipped_files_stay_out_until_their_content_changes() {
    let call = "call b.py:go -> a.py:help_me:1 1".to_owned();
    let r = Repo::new(&[
        ("a.py", "def help_me():\n    pass\n"),
        ("b.py", "from a import help_me\ndef go():\n    help_me()\n"),
    ]);
    assert!(!r.index("i.sqlite", &["b.py"]).contains(&call));
    assert!(!r.index("i.sqlite", &[]).contains(&call));
    r.write(
        "b.py",
        "from a import help_me\ndef go():\n    help_me()\n\n",
    );
    assert!(r.index("i.sqlite", &[]).contains(&call));
}

#[test]
fn ignored_hidden_and_damaged() {
    let r = Repo::new(&[
        (".gitignore", "out/\n"),
        ("a.py", "def f(): pass\n"),
        ("out/b.py", "def f(): pass\n"),
        ("out/kept.py", "def f(): pass\n"),
        (".hid/c.py", "def f(): pass\n"),
        ("d.sh", "echo\n"),
        ("e.txt", "x\n"),
    ]);
    // 이미 올린 파일은 `.gitignore`에 걸려도 저장소의 코드다.
    for args in [
        &["init", "-q"][..],
        &["add", "-f", "out/kept.py", ".hid/c.py"],
    ] {
        let git = std::process::Command::new("git")
            .args(args)
            .current_dir(r.0.path().join("src"))
            .status();
        assert!(git.unwrap().success());
    }
    let min = "if(a){b(c);d=e(f)}";
    r.write("min.js", &min.repeat(400));
    // 줄을 나눠 적었어도 줄인 것이다.
    r.write("wrapped.js", &format!("{}\n", min.repeat(6)).repeat(80));
    // 긴 데이터 한 줄이 있어도 사람이 쓴 코드다.
    r.write(
        "table.py",
        &format!("T = [{}]\ndef f(): pass\n", "123, ".repeat(500)),
    );
    r.write("box.h", "class Box { int f(); };\n");
    // 깨진 색인은 지우고 새로 만든다.
    std::fs::write(r.0.path().join("i.sqlite"), "깨진 파일".repeat(200)).unwrap();
    r.index("i.sqlite", &[]);
    let c = Connection::open(r.0.path().join("i.sqlite")).unwrap();
    let files: Vec<String> = c
        .prepare("SELECT path || ' ' || lang || ' ' || state FROM files ORDER BY path")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        files,
        [
            "a.py python parsed",
            "box.h cpp parsed",
            "d.sh shell plain",
            "min.js javascript plain",
            "out/kept.py python parsed",
            "table.py python parsed",
            "wrapped.js javascript plain"
        ]
    );
}

/// 저장된 것이 깨졌으면 어디가 깨졌든 지우고 새로 만든다.
#[test]
fn a_damaged_index_is_built_again() {
    let r = Repo::new(&[("a.py", "def one_it():\n    pass\none_it()\n")]);
    let want = r.index("fresh.sqlite", &[]);
    assert_eq!(want.len(), 1);
    let db = r.0.path().join("i.sqlite");
    let sql = |text: &str| {
        r.index("i.sqlite", &[]);
        Connection::open(&db).unwrap().execute_batch(text).unwrap();
    };
    sql("DROP TABLE edges;");
    assert_eq!(r.index("i.sqlite", &[]), want);
    // 다시 이을 때에야 읽는 값이다.
    sql("UPDATE files SET facts = '{깨짐'; UPDATE meta SET value = '0' WHERE key = 'linked';");
    assert_eq!(r.index("i.sqlite", &[]), want);
    // 머리는 멀쩡하고 안쪽 쪽이 깨졌다.
    sql("PRAGMA wal_checkpoint(TRUNCATE);");
    let mut bytes = std::fs::read(&db).unwrap();
    bytes[4096..].iter_mut().for_each(|b| *b = 0xff);
    std::fs::write(&db, bytes).unwrap();
    assert_eq!(r.index("i.sqlite", &[]), want);
}

#[test]
fn a_file_that_could_not_be_read_is_read_next_time() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new(&[("a.py", "def one_it():\n    pass\none_it()\n")]);
    let allow = |mode| {
        let p = r.0.path().join("src/a.py");
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o000);
    assert!(r.index("i.sqlite", &[]).is_empty());
    allow(0o600);
    assert_eq!(r.index("i.sqlite", &[]).len(), 1);
    // 바뀐 뒤 읽을 수 없게 되면 옛 관계도 남지 않는다.
    r.write("a.py", "def two():\n    pass\ntwo()\n# 바뀜\n");
    allow(0o000);
    assert!(r.index("i.sqlite", &[]).is_empty());
}

/// 크기와 수정 시각이 그대로여도 바뀐 내용을 읽는다.
#[test]
fn a_change_that_keeps_size_and_time_is_seen() {
    let r = Repo::new(&[("a.py", "def one_it():\n    pass\none_it()\n")]);
    r.index("i.sqlite", &[]);
    let p = r.0.path().join("src/a.py");
    let time = std::fs::metadata(&p).unwrap().modified().unwrap();
    r.write("a.py", "def two_it():\n    pass\ntwo_it()\n");
    std::fs::File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(time)
        .unwrap();
    assert_eq!(r.index("i.sqlite", &[]), ["call a.py: -> a.py:two_it:1 1"]);
}

/// 넘긴 파일을 또 넘기라고 해도 달라진 것이 없으면 다시 잇지 않는다.
#[test]
fn skipping_again_changes_nothing() {
    let r = Repo::new(&[("a.py", "x = 1\n"), ("b.py", "y = 1\n")]);
    let (root, db) = (r.0.path().join("src"), r.0.path().join("i.sqlite"));
    let skip = HashSet::from(["a.py".to_owned()]);
    let go = || run(&root, &db, &skip, 2, &|_| {}).unwrap();
    assert!(go());
    assert!(!go());
}

/// `.h`가 C++인지는 내용을 읽어야 안다. 다시 이을 때도 뽑을 때 정한 언어로 본다.
#[test]
fn a_header_keeps_the_language_it_was_read_as() {
    let r = Repo::new(&[(
        "a.h",
        "struct A {\n  void act(int a) {}\n  void act(int a, int b) {}\n};\ninline void go(A a) { a.act(1, 2); }\n",
    )]);
    assert_eq!(r.index("a.sqlite", &[]), ["call a.h:go -> a.h:act:3 1"]);
}

/// 갈래가 수백 번 이어지는 함수에서도 저장할 것이 곱으로 커지지 않는다.
#[test]
fn long_branchy_functions_stay_small() {
    let steps = "    if x:\n        x = x.m()\n".repeat(500);
    let r = Repo::new(&[(
        "a.py",
        &format!(
            "class A:\n    def m(self):\n        return self\n\ndef go():\n    x = A()\n{steps}    x.m()\n"
        ),
    )]);
    r.index("a.sqlite", &[]);
    let size = std::fs::metadata(r.0.path().join("a.sqlite"))
        .unwrap()
        .len();
    assert!(size < 1 << 20, "{size}");
}
