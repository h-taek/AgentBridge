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
        (".hid/c.py", "def f(): pass\n"),
        ("d.sh", "echo\n"),
        ("e.txt", "x\n"),
    ]);
    r.write("min.js", &"function a(){b()};".repeat(400));
    // 깨진 색인은 지우고 새로 만든다.
    std::fs::write(r.0.path().join("i.sqlite"), "깨진 파일".repeat(200)).unwrap();
    r.index("i.sqlite", &[]);
    let c = Connection::open(r.0.path().join("i.sqlite")).unwrap();
    let files: Vec<String> = c
        .prepare("SELECT path || ' ' || state FROM files ORDER BY path")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(files, ["a.py parsed", "d.sh plain", "min.js plain"]);
}
