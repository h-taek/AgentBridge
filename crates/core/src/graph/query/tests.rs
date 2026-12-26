use super::*;

struct Repo(tempfile::TempDir);

impl Repo {
    fn new(files: &[(&str, &str)]) -> Repo {
        let r = Repo(tempfile::tempdir().unwrap());
        for (path, text) in files {
            let p = r.0.path().join("src").join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let (src, db) = (r.0.path().join("src"), r.0.path().join("x.sqlite"));
        super::super::index::run(&src, &db, &HashSet::new(), 1, &|_| {}).unwrap();
        r
    }

    fn db(&self) -> Connection {
        open(&self.0.path().join("x.sqlite")).unwrap()
    }
}

fn refused(a: Answer) -> String {
    match a {
        Err(Refusal::Reject(why)) => why,
        other => panic!("거절해야 한다: {other:?}"),
    }
}

// 잡는 결함: 이름이 같은 정의가 여럿인데 아무거나 골라 답한다. 알려 준 후보를 그대로 적어도 고르지 못한다.
#[test]
fn a_name_with_several_definitions_must_be_chosen() {
    let r = Repo::new(&[
        ("a.py", "def run():\n    pass\n\ndef one():\n    run()\n"),
        ("b.py", "def run():\n    pass\n\ndef two():\n    run()\n"),
    ]);
    let c = r.db();
    let why = refused(calls(&c, "run", true));
    assert!(why.ends_with("\n  a.py:run\n  b.py:run"), "{why}");
    let two = calls(&c, "b.py:run", true).unwrap();
    assert_eq!(two, ["b.py:5  function two"]);
    let why = refused(node(&c, "nope"));
    assert_eq!(why, "\"nope\"을 색인에서 찾지 못했다.");
}

// 잡는 결함: 서로 부르는 함수에서 끝나지 않거나, 이미 낸 곳을 다음 단계에 다시 낸다. 단계가 깊이에서 멈추지 않는다.
#[test]
fn impact_ends_on_functions_that_call_each_other() {
    let r = Repo::new(&[(
        "a.py",
        "def a():\n    b()\n\ndef b():\n    a()\n\ndef c():\n    b()\n\ndef d():\n    c()\n",
    )]);
    let steps = |depth| impact(&r.db(), "a", depth).unwrap();
    let two = [
        "1단계:",
        "  a.py:4  function b",
        "2단계:",
        "  a.py:7  function c",
    ];
    assert_eq!(steps(2), two);
    assert_eq!(steps(9)[4..], ["3단계:", "  a.py:10  function d"]);
}

// 잡는 결함: 시험이 고친 파일을 직접 부르지 않고 다른 파일을 거쳐 부르면 빠진다. 시험이 아닌 파일이 섞인다.
#[test]
fn affected_follows_callers_to_the_tests() {
    let r = Repo::new(&[
        ("low.py", "def low():\n    pass\n"),
        ("mid.py", "from low import low\n\ndef mid():\n    low()\n"),
        (
            "tests/check.py",
            "from mid import mid\n\ndef check():\n    mid()\n",
        ),
        ("test_other.py", "def other():\n    pass\n"),
    ]);
    let hit = affected(&r.db(), &["low.py".to_owned()]).unwrap();
    assert_eq!(hit, ["tests/check.py"]);
}

// 잡는 결함: 폴더의 파일을 한꺼번에 불러오는 등록부에서 추적이 끊겨 그 뒤의 시험이 빠진다. 무늬에 맞는 파일이 여럿일 때만 끊긴다.
// 뺀 파일까지 잇는다.
#[test]
fn affected_goes_through_import_meta_glob() {
    let r = Repo::new(&[
        ("tabs/a/api.ts", "export const a = 1;\n"),
        (
            "tabs/a/index.ts",
            "import { a } from './api';\nexport default a;\n",
        ),
        ("tabs/b/index.ts", "export default 2;\n"),
        ("tabs/old/index.ts", "export default 3;\n"),
        (
            "tabs/registry.ts",
            "export const all = import.meta.glob<{ default: number }>(['./*/index.ts', '!./old/*'], { eager: true });\n",
        ),
        (
            "app.test.ts",
            "import { all } from './tabs/registry';\nall;\n",
        ),
    ]);
    let hit = |f: &str| affected(&r.db(), &[f.to_owned()]).unwrap();
    assert_eq!(hit("tabs/a/api.ts"), ["app.test.ts"]);
    assert_ne!(hit("tabs/old/index.ts"), ["app.test.ts"]);
}

// 잡는 결함: 경로를 거꾸로 적으면 잇는 호출이 없다고 하거나, 가장 짧은 길이 아닌 것을 낸다.
#[test]
fn explore_shows_the_shortest_way_between() {
    let r = Repo::new(&[(
        "a.py",
        "def a():\n    b()\n    c()\n\ndef b():\n    c()\n\ndef c():\n    d()\n\ndef d():\n    pass\n",
    )]);
    let got = explore(&r.db(), &["d".to_owned(), "a".to_owned()]).unwrap();
    let want = [
        "a.py:11  function d",
        "a.py:1  function a",
        "a → d:",
        "  a.py:1  function a",
        "  a.py:8  function c",
        "  a.py:11  function d",
    ];
    assert_eq!(got, want);
}

// 잡는 결함: 화면의 파일 그래프에서 나가는 선과 들어오는 선이 뒤바뀌거나, 선이 엉뚱한 함수에 붙는다.
#[test]
fn local_graph_ties_each_function_to_the_other_files() {
    let r = Repo::new(&[
        ("low.py", "def low():\n    pass\n"),
        (
            "mid.py",
            "from low import low\n\ndef pre():\n    pass\n\ndef mid():\n    pre()\n    low()\n",
        ),
        ("top.py", "from mid import mid\n\ndef top():\n    mid()\n"),
    ]);
    let got = local(&r.db(), "mid.py").unwrap().unwrap();
    assert_eq!(
        got.functions,
        [("pre".to_owned(), 3), ("mid".to_owned(), 6)]
    );
    assert_eq!(got.calls, [(1, 0, true)]);
    let named: Vec<_> = (got.links.iter())
        .filter_map(|l| Some((l.path.as_str(), l.function?, l.name.as_deref()?, l.incoming)))
        .collect();
    assert_eq!(
        named,
        [("low.py", 1, "low", false), ("top.py", 1, "top", true)]
    );
}
