use super::*;
use crate::graph::lang::resolve::{is_manifest, lang_of};
use crate::graph::lang::{extract, lang_named};

fn facts_of(path: &str, src: &str) -> FileFacts {
    let facts = extract(lang_of(path).unwrap(), path, src);
    FileFacts {
        path: path.into(),
        lang: lang_named(&facts.lang).unwrap(),
        facts,
    }
}

/// 소스와 꾸러미 설정 파일을 나눠 읽는다.
fn read(sources: &[(&str, &str)]) -> (Vec<FileFacts>, Vec<(String, String)>) {
    let (manifests, code): (Vec<_>, Vec<_>) = sources.iter().partition(|(p, _)| is_manifest(p));
    let own = |(p, s): &(&str, &str)| ((*p).to_owned(), (*s).to_owned());
    (
        code.iter().map(|(p, s)| facts_of(p, s)).collect(),
        manifests.iter().map(own).collect(),
    )
}

/// 색인처럼 큰 스택에서 잇는다. 시험의 기본 스택(2MB)은 서로를 부르는 함수를 끝까지 따라가기에 모자란다.
fn linked(files: &mut [FileFacts], manifests: &[(String, String)]) -> Vec<Edge> {
    std::thread::scope(|s| {
        let t = std::thread::Builder::new().stack_size(64 << 20);
        let t = t.spawn_scoped(s, || link(files, manifests)).unwrap();
        t.join().unwrap()
    })
}

/// 관계를 `파일:이름 -> 파일:이름`으로. 추정이면 `?`를 붙인다. import는 뺀다.
fn edges(sources: &[(&str, &str)]) -> Vec<String> {
    edges_with(sources, false)
}

/// `lines`면 부른 정의의 줄까지 붙인다. 이름이 같은 것이 여럿일 때 쓴다.
fn edges_with(sources: &[(&str, &str)], lines: bool) -> Vec<String> {
    let (mut files, manifests) = read(sources);
    let edges = linked(&mut files, &manifests);
    let name = |(f, d): (usize, Option<usize>)| {
        let def = d.map(|d| &files[f].facts.defs[d]);
        let parent = def
            .and_then(|d| d.parent.as_ref())
            .map(|p| format!("{p}."))
            .unwrap_or_default();
        format!("{}:{parent}{}", files[f].path, def.map_or("", |d| &d.name))
    };
    edges
        .into_iter()
        .filter(|e| e.kind != EdgeKind::Import)
        .map(|e| {
            format!(
                "{} -> {}{}{}",
                name(e.from),
                name(e.to),
                e.to.1.filter(|_| lines).map_or(String::new(), |d| format!(
                    ":{}",
                    files[e.to.0].facts.defs[d].line
                )),
                if e.certain { "" } else { "?" }
            )
        })
        .collect()
}

/// `caller`가 부르는 것만.
#[track_caller]
fn check(sources: &[(&str, &str)], caller: &str, want: &[&str]) {
    same(&edges(sources), caller, want);
}

/// `check`와 같고 부른 정의의 줄까지 본다.
#[track_caller]
fn check_lines(sources: &[(&str, &str)], caller: &str, want: &[&str]) {
    same(&edges_with(sources, true), caller, want);
}

/// 확인된 관계만 본다. 추정은 있어도 된다.
#[track_caller]
fn check_certain(sources: &[(&str, &str)], caller: &str, want: &[&str]) {
    let all: Vec<String> = edges_with(sources, true)
        .into_iter()
        .filter(|e| !e.ends_with('?'))
        .collect();
    same(&all, caller, want);
}

#[track_caller]
fn same(all: &[String], caller: &str, want: &[&str]) {
    let mut got: Vec<&str> = all
        .iter()
        .filter_map(|e| e.strip_prefix(caller)?.strip_prefix(" -> "))
        .collect();
    let mut want = want.to_vec();
    got.sort_unstable();
    want.sort_unstable();
    assert_eq!(got, want, "{caller}\n전체: {all:#?}");
}

/// `cases/`의 언어별 사례. `#### 지키는 것`, `== 파일`마다 소스, `== 기대`마다 `파일:함수 …`과 부르는 정의의 `파일:줄`이다.
/// `->`는 전부(추정은 `?`), `=>`는 확실한 것 전부, `+>`는 확실한 것에 들어 있음, `!>`는 확실한 것에 없음.
/// 함수 대신 `파일@줄`이면 그 줄에서 부른 것이다.
#[test]
fn reviewed_cases() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/graph/link/cases");
    let mut wrong = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        let lang = path.file_stem().unwrap().to_string_lossy().into_owned();
        for case in text.split("\n#### ") {
            let title = case.lines().next().unwrap().trim_start_matches("#### ");
            let mut parts: Vec<(&str, &str)> = case
                .split("\n== ")
                .skip(1)
                .map(|p| p.split_once('\n').unwrap())
                .collect();
            let (_, wants) = parts.pop().unwrap();
            let calls = calls_by_line(&parts);
            for want in wants.lines().filter(|l| !l.trim().is_empty()) {
                let words: Vec<&str> = want.split_whitespace().collect();
                let at = words
                    .iter()
                    .position(|w| w.ends_with("->") || w.ends_with('>'))
                    .unwrap();
                let targets: Vec<&str> = words[at + 1..]
                    .iter()
                    .map(|w| w.trim_end_matches(','))
                    .collect();
                for caller in &words[..at] {
                    let got: Vec<&str> = calls
                        .iter()
                        .filter(|(name, line, _)| name == caller || line == caller)
                        .map(|(_, _, to)| to.as_str())
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    let sure: Vec<&str> =
                        got.iter().copied().filter(|t| !t.ends_with('?')).collect();
                    let ok = match words[at] {
                        "->" => got == targets,
                        "=>" => sure == targets,
                        "+>" => targets.iter().all(|t| sure.contains(t)),
                        _ => !targets.iter().any(|t| sure.contains(t)),
                    };
                    if !ok {
                        wrong.push(format!(
                            "{lang}: {title}\n  {caller} {} {targets:?}, 나온 것 {got:?}",
                            words[at]
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 호출마다 (`파일:부르는 함수`, `파일@부르는 줄`, `파일:정의의 줄`). 추정이면 `?`를 붙인다.
fn calls_by_line(sources: &[(&str, &str)]) -> Vec<(String, String, String)> {
    let (mut files, manifests) = read(sources);
    linked(&mut files, &manifests)
        .into_iter()
        .filter(|e| e.kind == EdgeKind::Call)
        .map(|e| {
            let from = &files[e.from.0];
            let caller = e.from.1.map_or("", |d| from.facts.defs[d].name.as_str());
            let to = &files[e.to.0];
            let line = e.to.1.map_or(0, |d| to.facts.defs[d].line);
            (
                format!("{}:{caller}", from.path),
                format!("{}@{}", from.path, e.line),
                format!("{}:{line}{}", to.path, if e.certain { "" } else { "?" }),
            )
        })
        .collect()
}

/// 만드는 곳(main)과 쓰는 곳(clean)과 정의(log)가 서로 다른 파일이다. `append`는 언어의 기본 함수와 이름이 같다.
#[test]
fn python_follows_a_value_through_its_callers() {
    let log = (
        "log.py",
        "class Log:\n    def __init__(self):\n        self.t = []\n    def append(self, x):\n        self.t.append(x)\n",
    );
    let clean = (
        "clean.py",
        "from other import pass_on\ndef tidy(b):\n    b.append('x')\n    pass_on(b)\n",
    );
    let other = ("other.py", "def pass_on(c):\n    c.append('y')\n");
    let main = (
        "main.py",
        "from log import Log\nfrom clean import tidy\ndef run():\n    b = Log()\n    tidy(b)\n",
    );
    let src = [log, clean, other, main];
    check(
        &src,
        "clean.py:tidy",
        &["log.py:Log.append", "other.py:pass_on"],
    );
    check(&src, "other.py:pass_on", &["log.py:Log.append"]);
    check(&src, "main.py:run", &["log.py:Log", "clean.py:tidy"]);
    // 목록의 `append`는 우리 것이 아니다.
    check(&src, "log.py:Log.append", &[]);
    // 아무도 부르지 않으면 `b`를 알 수 없고, `append`는 기본 함수라 잇지 않는다.
    check(&[log, clean, other], "clean.py:tidy", &["other.py:pass_on"]);
}

#[test]
fn follows_returned_values_fields_and_inheritance() {
    let src = [
        (
            "log.py",
            "class Base:\n    def close(self): pass\nclass Log(Base):\n    def append(self, x): pass\n",
        ),
        (
            "make.py",
            "from log import Log\ndef make():\n    x = Log()\n    return x\n",
        ),
        (
            "app.py",
            "from make import make\nclass App:\n    def __init__(self):\n        self.log = make()\n    def go(self):\n        self.log.append(1)\n        self.log.close()\n        make().append(2)\n",
        ),
    ];
    check(
        &src,
        "app.py:App.go",
        &["log.py:Log.append", "log.py:Base.close", "make.py:make"],
    );
}

#[test]
fn several_callers_pass_different_types() {
    let src = [
        ("a.py", "class Log:\n    def save(self): pass\n"),
        ("b.py", "class Conf:\n    def save(self): pass\n"),
        ("c.py", "def store(x):\n    x.save()\n"),
        (
            "main.py",
            "from a import Log\nfrom b import Conf\nfrom c import store\ndef run():\n    store(Log())\n    store(Conf())\n    store([])\n",
        ),
    ];
    check(&src, "c.py:store", &["a.py:Log.save", "b.py:Conf.save"]);
}

#[test]
fn unknown_receivers_are_guessed_by_the_nearest_folder() {
    let def = "class A:\n    def save_log(self): pass\n";
    let call = "def go(x):\n    x.save_log()\n";
    check(
        &[("p/a.py", def), ("q/r/b.py", def), ("p/c.py", call)],
        "p/c.py:go",
        &["p/a.py:A.save_log?"],
    );
    // 거리가 같으면 고르지 않는다.
    check(
        &[("p/a.py", def), ("p/b.py", def), ("p/c.py", call)],
        "p/c.py:go",
        &[],
    );
}

#[test]
fn names_from_outside_the_workspace_are_not_linked() {
    let src = [
        (
            "a.py",
            "def fetch(): pass\nclass Client:\n    def send_it(self): pass\n",
        ),
        (
            "b.py",
            "from requests import fetch, Client\ndef go():\n    fetch()\n    c = Client()\n    c.send_it()\n",
        ),
    ];
    check(&src, "b.py:go", &[]);
}

#[test]
fn javascript_and_typescript() {
    let log = ("log.js", "export class Log { push(x) {} }\n");
    let src = [
        log,
        ("index.js", "export * from './log';\n"),
        (
            "clean.js",
            "export const tidy = (b) => { b.push(1); [].push(2); };\n",
        ),
        (
            "main.js",
            "import { Log as L } from './index';\nimport * as c from './clean';\nfunction run() { const b = new L(); c.tidy(b); }\n",
        ),
    ];
    check(&src, "clean.js:tidy", &["log.js:Log.push"]);
    check(&src, "main.js:run", &["log.js:Log", "clean.js:tidy"]);
    let src = [
        (
            "log.ts",
            "export interface Sink { push(x: number): void }\nexport class Log implements Sink { push(x: number) {} }\n",
        ),
        (
            "app.ts",
            "import type { Sink, Log } from './log';\nclass App {\n  constructor(private log: Log | null) {}\n  go(s: Sink, all: Log[]) { this.log?.push(1); s.push(2); all.push(this.log); }\n}\n",
        ),
    ];
    check(
        &src,
        "app.ts:App.go",
        &["log.ts:Sink.push", "log.ts:Log.push"],
    );
}

#[test]
fn rust() {
    let src = [
        ("Cargo.toml", "[package]\nname = \"app\"\n"),
        ("src/lib.rs", "pub mod log;\npub mod clean;\npub mod run;\n"),
        (
            "src/log.rs",
            "pub struct Log { t: Vec<u8> }\nimpl Log {\n  pub fn new() -> Self { Log { t: vec![] } }\n  pub fn open() -> Result<Log, ()> { Ok(Self::new()) }\n  pub fn push(&mut self, x: u8) { self.t.push(x); }\n}\n",
        ),
        (
            "src/clean.rs",
            "use crate::log::Log;\npub fn tidy(b: &mut Log) { b.push(1); let v = Vec::new(); v.push(2); }\n",
        ),
        (
            "src/run.rs",
            "use std::sync::Arc;\nuse crate::{clean, log};\nstruct App { log: Arc<log::Log> }\nimpl App {\n  fn go(&self) { let mut b = log::Log::open()?; clean::tidy(&mut b); self.log.clone().push(1); }\n}\n",
        ),
    ];
    check(&src, "src/clean.rs:tidy", &["src/log.rs:Log.push"]);
    check(&src, "src/log.rs:Log.push", &[]);
    check(
        &src,
        "src/run.rs:App.go",
        &[
            "src/log.rs:Log.open",
            "src/log.rs:Log.push",
            "src/clean.rs:tidy",
        ],
    );
}

/// 타입을 적는 언어들. `add`·`push`·`append`는 기본 함수와 이름이 같다.
#[test]
fn typed_languages() {
    check(
        &[
            ("go.mod", "module ex.com/m\n"),
            (
                "log/log.go",
                "package log\ntype Log struct{}\nfunc New() *Log { return &Log{} }\nfunc (l *Log) Add(x int) {}\n",
            ),
            (
                "main.go",
                "package main\nimport \"ex.com/m/log\"\ntype App struct { l *log.Log }\nfunc (a *App) run() { b := log.New(); b.Add(1); a.l.Add(2); wg.Add(3) }\n",
            ),
        ],
        "main.go:App.run",
        &["log/log.go:New", "log/log.go:Log.Add"],
    );
    check(
        &[
            (
                "a/Log.java",
                "package a;\npublic class Log { public void add(int x) {} }\n",
            ),
            (
                "b/Run.java",
                "package b;\nimport a.Log;\nimport java.util.List;\nclass Run { private Log log; void go(List<Log> all) { log.add(1); this.log.add(1); all.add(log); help(); } void help() {} }\n",
            ),
        ],
        "b/Run.java:Run.go",
        &["a/Log.java:Log.add", "b/Run.java:Run.help"],
    );
    check(
        &[
            (
                "a/Log.kt",
                "package a\nclass Log {\n  fun add(x: Int) {}\n}\n",
            ),
            (
                "b/Run.kt",
                "package b\nimport a.Log\nclass Run(val log: Log) {\n  fun go(c: MutableList<Log>) {\n    val b = Log()\n    b.add(1)\n    log.add(2)\n    c.add(b)\n  }\n}\n",
            ),
        ],
        "b/Run.kt:Run.go",
        &["a/Log.kt:Log", "a/Log.kt:Log.add"],
    );
    check(
        &[
            (
                "a/Log.scala",
                "package a\nclass Log { def add(x: Int) = {} }\n",
            ),
            (
                "b/Run.scala",
                "package b\nimport a.Log\nclass Run(val log: Log) { def go(c: Set[Log]) = { val b = new Log(); b.add(1); c.add(b) } }\n",
            ),
        ],
        "b/Run.scala:Run.go",
        &["a/Log.scala:Log", "a/Log.scala:Log.add"],
    );
    check(
        &[
            (
                "Sources/App/Log.swift",
                "class Log {\n  func append(_ x: Int) {}\n}\n",
            ),
            (
                "Sources/App/Run.swift",
                "class Run {\n  var log: Log\n  func go(_ c: [Log], b: Log) {\n    let d = Log()\n    d.append(1)\n    b.append(2)\n    log.append(3)\n    c.append(d)\n  }\n}\n",
            ),
        ],
        "Sources/App/Run.swift:Run.go",
        &[
            "Sources/App/Log.swift:Log",
            "Sources/App/Log.swift:Log.append",
        ],
    );
    check(
        &[
            (
                "Log.cs",
                "namespace A;\npublic class Log { public void Add(int x) {} }\n",
            ),
            (
                "Run.cs",
                "using A;\nnamespace B;\nclass Run { private Log log; void Go(List<Log> c, Log d) { var b = new Log(); b.Add(1); log.Add(2); d.Add(3); c.Add(b); } }\n",
            ),
        ],
        "Run.cs:Run.Go",
        &["Log.cs:Log", "Log.cs:Log.Add"],
    );
    check(
        &[
            (
                "log.h",
                "class Log {\npublic:\n  void push_back(int x);\n};\n",
            ),
            (
                "log.cpp",
                "#include \"log.h\"\nvoid Log::push_back(int x) {}\n",
            ),
            (
                "run.cpp",
                "#include \"log.h\"\nvoid go(std::vector<Log>& c, Log* d) { Log b; b.push_back(1); d->push_back(2); c.push_back(b); }\n",
            ),
        ],
        "run.cpp:go",
        &["log.cpp:Log.push_back", "log.h:Log"],
    );
    check(
        &[
            (
                "Log.h",
                "@interface Log : NSObject\n- (void)append:(int)x;\n@end\n",
            ),
            (
                "Log.m",
                "#import \"Log.h\"\n@implementation Log\n- (void)append:(int)x {}\n@end\n",
            ),
            (
                "Run.m",
                "#import \"Log.h\"\nvoid go(NSMutableString *c, Log *d) { Log *b = [[Log alloc] init]; [b append:1]; [d append:2]; [c append:3]; }\n",
            ),
        ],
        "Run.m:go",
        &["Log.m:Log.append"],
    );
    check(
        &[
            ("log.dart", "class Log { void add(int x) {} }\n"),
            (
                "run.dart",
                "import 'log.dart';\nclass Run { final Log log; void go(List<Log> c) { var b = Log(); b.add(1); log.add(2); c.add(b); } }\n",
            ),
        ],
        "run.dart:Run.go",
        &["log.dart:Log", "log.dart:Log.add"],
    );
    check(
        &[
            (
                "Log.sol",
                "contract Log { function push(uint x) public {} }\n",
            ),
            (
                "Run.sol",
                "import \"./Log.sol\";\ncontract Run { Log log; function go(uint[] c, Log d) public { log.push(1); d.push(2); c.push(3); } }\n",
            ),
        ],
        "Run.sol:Run.go",
        &["Log.sol:Log.push"],
    );
}

/// 타입을 적지 않는 언어들. 부르는 쪽에서 넘긴 값을 따라간다.
#[test]
fn untyped_languages() {
    check(
        &[
            (
                "Log.php",
                "<?php\nnamespace A;\nclass Log { function modify($x) {} }\n",
            ),
            (
                "clean.php",
                "<?php\nnamespace A;\nfunction tidy($b) { $b->modify(1); }\n",
            ),
            (
                "main.php",
                "<?php\nuse A\\Log;\nuse function A\\tidy;\nfunction run() { $b = new Log(); tidy($b); }\n",
            ),
        ],
        "clean.php:tidy",
        &["Log.php:Log.modify"],
    );
    check(
        &[
            ("log.rb", "class Log\n  def push(x)\n  end\nend\n"),
            ("clean.rb", "def tidy(b)\n  b.push(1)\n  [].push(2)\nend\n"),
            (
                "main.rb",
                "require_relative 'log'\nrequire_relative 'clean'\ndef run\n  b = Log.new\n  tidy(b)\nend\n",
            ),
        ],
        "clean.rb:tidy",
        &["log.rb:Log.push"],
    );
    check(
        &[
            ("util.lua", "function helper(x) end\n"),
            (
                "main.lua",
                "local u = require('util')\nlocal function go() u.helper(1); string.format('x') end\n",
            ),
        ],
        "main.lua:go",
        &["util.lua:helper"],
    );
    check(
        &[
            ("util.R", "helper <- function(x) x\n"),
            (
                "main.R",
                "source('util.R')\ngo <- function(x) { helper(x); print(x) }\n",
            ),
        ],
        "main.R:go",
        &["util.R:helper"],
    );
}

#[test]
fn guesses_only_what_the_file_could_reach() {
    let src = [
        (
            "a.ts",
            "export function outer() { const inner_fn = () => 1; return { act_now: () => 2 }; }\n",
        ),
        (
            "b.ts",
            "const [sig, setSig] = signal();\nfunction go(x) { inner_fn(); x.inner_fn(); x.act_now(); sig(); }\n",
        ),
        ("c.ts", "export const sig = () => 1;\n"),
    ];
    check(&src, "b.ts:go", &["a.ts:act_now?"]);
    let src = [
        ("src/lib.rs", "mod a;\nmod b;\n"),
        (
            "src/a.rs",
            "pub struct Link(Inner);\npub struct Inner;\nimpl Inner { fn doze(&self) {} }\nimpl Link { fn doze(&self) { self.0.doze(); } }\n",
        ),
        (
            "src/b.rs",
            "fn go() { std::thread::doze(); let t = tempfile::tempdir().unwrap(); t.doze(); }\n",
        ),
    ];
    check(&src, "src/b.rs:go", &[]);
    check(&src, "src/a.rs:Link.doze", &["src/a.rs:Inner.doze"]);
}

#[test]
fn functions_attached_to_objects() {
    let src = [
        (
            "app.js",
            "var app = exports = module.exports = {};\napp.handle_it = function (x) { this.lazy_it(); };\napp.lazy_it = function () {};\nfunction View() {}\nView.prototype.render_it = function () {};\nexports.make_it = () => new View();\n",
        ),
        (
            "run.js",
            "const app = require('./app');\nfunction go() { app.handle_it(1); app.make_it().render_it(); }\n",
        ),
    ];
    check(&src, "app.js:app.handle_it", &["app.js:app.lazy_it"]);
    check(
        &src,
        "run.js:go",
        &[
            "app.js:app.handle_it",
            "app.js:View.render_it",
            "app.js:make_it",
        ],
    );
    let src = [
        (
            "pl/path.lua",
            "local path = {}\nfunction path.norm(p) return path.sep(p) end\nfunction path.sep(p) end\nreturn path\n",
        ),
        (
            "run.lua",
            "local path = require 'pl.path'\nfunction go() path.norm('a') end\n",
        ),
    ];
    check(&src, "pl/path.lua:path.norm", &["pl/path.lua:path.sep"]);
    check(&src, "run.lua:go", &["pl/path.lua:path.norm"]);
}

/// 우리 것이 아닌 타입에 덧붙인 함수.
#[test]
fn extension_functions() {
    check(
        &[
            ("a/Utf8.kt", "package a\nfun String.utf8Size(): Long = 1\n"),
            (
                "b/Run.kt",
                "package b\nimport a.utf8Size\nfun go() {\n  \"\".utf8Size()\n}\n",
            ),
        ],
        "b/Run.kt:go",
        &["a/Utf8.kt:utf8Size"],
    );
    check(
        &[
            (
                "a/Bs.kt",
                "package a\nclass Bs {\n  companion object {\n    fun String.encode_it() {}\n  }\n}\n",
            ),
            (
                "b/Run.kt",
                "package b\nimport a.Bs.Companion.encode_it\nfun go() {\n  \"\".encode_it()\n}\n",
            ),
        ],
        "b/Run.kt:go",
        &["a/Bs.kt:Companion.encode_it"],
    );
    // 확장 함수 안의 `this`는 덧붙인 타입이고, 클래스 안에 적은 확장 함수는 밖에서 보이지 않는다.
    let src = [
        (
            "a/Buf.kt",
            "package a\nclass Buf {\n  fun range_eq() {}\n}\nfun Buf.ends_it() = range_eq()\n",
        ),
        (
            "a/Win.kt",
            "package a\nclass Win {\n  private fun Int.as_long() {}\n}\n",
        ),
        (
            "a/Run.kt",
            "package a\nfun range_eq() {}\nfun go() {\n  1.as_long()\n}\n",
        ),
    ];
    check(&src, "a/Buf.kt:ends_it", &["a/Buf.kt:Buf.range_eq"]);
    check(&src, "a/Run.kt:go", &[]);
    check(
        &[
            (
                "Ext.cs",
                "namespace A;\nstatic class Ext { public static void OpenIt(this IDb cnn, int a) {} }\n",
            ),
            (
                "Run.cs",
                "using A;\nclass Run { void Go(IDb c) { c.OpenIt(1); } }\n",
            ),
        ],
        "Run.cs:Run.Go",
        &["Ext.cs:Ext.OpenIt"],
    );
    check(
        &[
            (
                "App/Ext.swift",
                "extension String {\n  func shorten() {}\n}\n",
            ),
            (
                "App/Run.swift",
                "func go(_ s: String) {\n  s.shorten()\n}\n",
            ),
        ],
        "App/Run.swift:go",
        &["App/Ext.swift:String.shorten"],
    );
    let src = [
        ("src/lib.rs", "mod ext;\nmod run;\nmod other;\n"),
        (
            "src/ext.rs",
            "pub trait Ext { fn shorten(&self); }\nimpl Ext for str { fn shorten(&self) {} }\n",
        ),
        (
            "src/run.rs",
            "use crate::ext::Ext;\nfn go(s: &str) { s.shorten(); }\n",
        ),
        ("src/other.rs", "fn go(s: &str) { s.shorten(); }\n"),
    ];
    // 트레이트의 선언이 아니라 그 타입에 구현하며 적은 것이다.
    check(&src, "src/run.rs:go", &["src/ext.rs:str.shorten"]);
    // 트레이트를 들여오지 않은 파일에서는 부를 수 없다.
    check(&src, "src/other.rs:go", &[]);
    check(
        &[
            (
                "ext.dart",
                "extension Short on String { void shorten() {} }\n",
            ),
            (
                "run.dart",
                "import 'ext.dart';\nvoid go(String s) { s.shorten(); }\n",
            ),
        ],
        "run.dart:go",
        &["ext.dart:Short.shorten"],
    );
}

#[test]
fn macros_do_not_hide_c_classes() {
    let src = [
        (
            "st.h",
            "namespace n {\nclass N_EXPORT Status {\n public:\n  bool fine() const { return true; }\n};\nclass List { class Iter { void next_it() {} }; };\n}\n",
        ),
        (
            "it.h",
            "class N_EXPORT Iter {\n public:\n  void next_it() {}\n};\n",
        ),
        (
            "run.cc",
            "#include \"st.h\"\n#include \"it.h\"\nvoid go() { n::Status s; s.fine(); Iter i; i.next_it(); }\n",
        ),
    ];
    check(
        &src,
        "run.cc:go",
        &[
            "st.h:Status",
            "st.h:Status.fine",
            "it.h:Iter",
            "it.h:Iter.next_it",
        ],
    );
    let src = [
        (
            "P.h",
            "#import <F/F.h>\n\nNS_ASSUME_NONNULL_BEGIN\n\ntypedef NS_ENUM(NSUInteger, Mode) {\n  ModeA,\n};\n\n@interface Policy : NSObject <C>\n@end\n",
        ),
        (
            "P.m",
            "#import \"P.h\"\n@implementation Policy\n+ (instancetype)standard { return nil; }\n@end\n",
        ),
        (
            "Run.m",
            "#import \"P.h\"\nvoid go() { [Policy standard]; }\n",
        ),
    ];
    check(&src, "Run.m:go", &["P.m:Policy.standard"]);
}

/// import 없이 서로 보이는 단위는 언어마다 다르다.
#[test]
fn package_wide_visibility() {
    check(
        &[
            ("DESCRIPTION", "Package: x\n"),
            ("R/util.R", "helper <- function(x) x\n"),
            ("tests/testthat/t.R", "go <- function() helper(1)\n"),
        ],
        "tests/testthat/t.R:go",
        &["R/util.R:helper"],
    );
    check(
        &[
            (
                "Package.swift",
                "let package = Package(name: \"X\", targets: [.target(name: \"Net\", path: \"Source\")])\n",
            ),
            (
                "Source/Core/S.swift",
                "class Session {\n  func begin() {}\n}\n",
            ),
            (
                "Tests/T.swift",
                "@testable import Net\nfunc go(_ s: Session) {\n  s.begin()\n}\n",
            ),
        ],
        "Tests/T.swift:go",
        &["Source/Core/S.swift:Session.begin"],
    );
    check(
        &[
            (
                "src/Ops.scala",
                "package os\nobject exists { def apply(p: Path) = true }\n",
            ),
            (
                "test/T.scala",
                "package test\nobject T { def go() = { os.exists(1) } }\n",
            ),
        ],
        "test/T.scala:T.go",
        &["src/Ops.scala:exists.apply"],
    );
    // 같은 이름공간의 것이 `using`으로 들여온 것보다 앞선다.
    check(
        &[
            ("Near.cs", "namespace A.B;\nclass Post {}\n"),
            ("Far.cs", "namespace C;\nclass Post {}\n"),
            (
                "Run.cs",
                "using C;\nnamespace A.B.D;\nclass Run { void Go() { new Post(); } }\n",
            ),
        ],
        "Run.cs:Run.Go",
        &["Near.cs:Post"],
    );
}

#[test]
fn super_means_the_parent() {
    let src = [
        (
            "a.py",
            "class Base:\n    def begin(self): pass\nclass App(Base):\n    def begin(self):\n        super().begin()\n",
        ),
        (
            "b.py",
            "import ext\nclass Own(ext.Base):\n    def begin(self):\n        super().begin()\n",
        ),
    ];
    check(&src, "a.py:App.begin", &["a.py:Base.begin"]);
    check(&src, "b.py:Own.begin", &[]);
}

/// 이름이 같은 타입이 여럿 있어도 메서드가 섞이지 않는다.
#[test]
fn types_with_the_same_name_stay_apart() {
    let src = [
        (
            "inc/iter.h",
            "class Iter {\n public:\n  virtual void next_it() = 0;\n};\n",
        ),
        (
            "db/skip.h",
            "class Iter {\n public:\n  void next_it() {}\n  void seek_it() {}\n};\n",
        ),
        (
            "db/run.cc",
            "#include \"../inc/iter.h\"\nvoid go(Iter* i) { i->next_it(); }\n",
        ),
    ];
    check(&src, "db/run.cc:go", &["inc/iter.h:Iter.next_it"]);
    let src = [
        (
            "a/base.rb",
            "module A\n  class Base\n    def go\n      warn_it 'x'\n    end\n  end\nend\n",
        ),
        (
            "b/base.rb",
            "module B\n  class Base\n    def warn_it(m)\n    end\n    def run\n      warn_it 'x'\n    end\n  end\nend\n",
        ),
    ];
    check(&src, "b/base.rb:Base.run", &["b/base.rb:Base.warn_it"]);
    check(&src, "a/base.rb:Base.go", &["b/base.rb:Base.warn_it?"]);
}

/// 한 타입을 여러 파일에 나눠 적은 것은 하나로 본다.
#[test]
fn split_types_are_one() {
    let src = [
        (
            "A.cs",
            "namespace N;\npartial class Map { void Help() {} }\n",
        ),
        (
            "B.cs",
            "namespace N;\npartial class Map { void Go() { Help(); } }\n",
        ),
    ];
    check(&src, "B.cs:Map.Go", &["A.cs:Map.Help"]);
}

#[test]
fn methods_without_a_body_are_definitions() {
    let src = [
        ("go.mod", "module ex.com/m\n"),
        ("a/a.go", "package a\ntype Sink interface { Put(x int) }\n"),
        (
            "main.go",
            "package main\nimport \"ex.com/m/a\"\nfunc run(s a.Sink) { s.Put(1) }\n",
        ),
    ];
    check(&src, "main.go:run", &["a/a.go:Sink.Put"]);
    let src = [(
        "a.dart",
        "abstract class Sink { void put(int a); }\nvoid run(Sink s) { s.put(1); }\n",
    )];
    check(&src, "a.dart:run", &["a.dart:Sink.put"]);
}

/// 어디 것인지 적힌 이름은 그곳에서만 찾는다.
#[test]
fn qualified_names_are_looked_up_where_they_say() {
    let src = [
        (
            "st.h",
            "namespace n {\nclass St { public: static void make_it() {} };\nvoid free_it() {}\n}\n",
        ),
        (
            "run.cc",
            "#include \"st.h\"\nvoid go(n::St s) { n::St::make_it(); n::free_it(); std::free_it(); }\n",
        ),
    ];
    check(&src, "run.cc:go", &["st.h:St.make_it", "st.h:free_it"]);
    let src = [
        (
            "a/Outer.java",
            "package a;\npublic class Outer { public static class Inner { public void go_on() {} } }\n",
        ),
        (
            "b/Inner.java",
            "package b;\npublic class Inner { public void go_on() {} }\n",
        ),
        (
            "c/Run.java",
            "package c;\nimport a.Outer;\nclass Run { void go(Outer.Inner x, java.util.Inner y) { x.go_on(); y.go_on(); } }\n",
        ),
    ];
    check(&src, "c/Run.java:Run.go", &["a/Outer.java:Inner.go_on"]);
}

/// 이름이 같은 메서드는 인자의 수와 타입으로 가린다. 가리지 못하면 추정이다.
#[test]
fn overloads_are_told_apart_by_arguments() {
    let src = [(
        "A.java",
        "class A {\n  void put(int a) {}\n  void put(String a) {}\n  void put(Runnable a) {}\n  void put(String a, int b) {}\n  void one() { put(\"x\"); }\n  void two() { put(\"x\", 1); }\n  void three() { put(() -> {}); }\n  void four(Other o) { put(o.make()); }\n}\n",
    )];
    check_lines(&src, "A.java:A.one", &["A.java:A.put:3"]);
    check_lines(&src, "A.java:A.two", &["A.java:A.put:5"]);
    check_lines(&src, "A.java:A.three", &["A.java:A.put:4"]);
    check_lines(&src, "A.java:A.four", &["A.java:A.put:2?"]);
    let src = [(
        "a.kt",
        "class Buf {\n  fun line_it(): Int = 1\n}\nfun Buf.line_it(at: Long): Int = 2\nfun go(b: Buf) { b.line_it(1) }\n",
    )];
    check_lines(&src, "a.kt:go", &["a.kt:line_it:4"]);
    let src = [
        (
            "x/ext.kt",
            "package x\nimport p.*\nfun Buf.read_it(): Int = 1\n",
        ),
        (
            "x/real.kt",
            "package x\nimport p.*\nfun Real.read_it(): Int = 2\n",
        ),
        (
            "p/a.kt",
            "package p\nimport x.read_it\nclass Buf { fun one() = read_it() }\nclass Real { fun two() = read_it() }\nfun Real.three() = read_it()\n",
        ),
    ];
    check(&src, "p/a.kt:Buf.one", &["x/ext.kt:read_it"]);
    check(&src, "p/a.kt:Real.two", &["x/real.kt:read_it"]);
    check(&src, "p/a.kt:three", &["x/real.kt:read_it"]);
}

/// 변수에는 그 자리에서 살아 있는 값만 든다. 다른 갈래의 값은 오지 않고 같은 갈래의 앞 줄은 온다.
#[test]
fn values_follow_the_order_of_assignment() {
    let src = [(
        "a.py",
        "class A:\n    def hit(self): pass\nclass B:\n    def hit(self): pass\ndef one():\n    x = A()\n    x.hit()\n    x = B()\ndef two(c):\n    x = A()\n    if c:\n        x = B()\n    x.hit()\n",
    )];
    check(&src, "a.py:one", &["a.py:A", "a.py:A.hit", "a.py:B"]);
    check(
        &src,
        "a.py:two",
        &["a.py:A", "a.py:A.hit", "a.py:B", "a.py:B.hit"],
    );
    let src = [(
        "a.rb",
        "class A\n  def hit; end\nend\nclass B\n  def hit; end\nend\ndef go(c)\n  if c\n    x = A.new\n  else\n    x = B.new\n    x.hit\n  end\nend\n",
    )];
    check(&src, "a.rb:go", &["a.rb:A", "a.rb:B", "a.rb:B.hit"]);
    let src = [(
        "a.lua",
        "local fill_it\nlocal function go() fill_it() end\nfunction fill_it() end\n",
    )];
    check(&src, "a.lua:go", &["a.lua:fill_it"]);
}

/// 이름 없는 클래스 안에서는 상속한 것, 감싼 클래스의 것 순으로 부른다. 감싼 클래스는 패키지가 아니다.
#[test]
fn a_nameless_class_belongs_to_what_it_extends() {
    let src = [
        (
            "p/Base.java",
            "package p;\npublic class Base { void up_it() {} }\n",
        ),
        (
            "p/Out.java",
            "package p;\npublic class Out {\n  void mine() {}\n  Base make() { return new Base() { void go_on() { up_it(); mine(); } }; }\n  void use_it() {}\n}\n",
        ),
        (
            "q/Run.java",
            "package q;\nimport p.Out;\nclass Run { void go(Out o) { o.use_it(); } }\n",
        ),
    ];
    check(
        &src,
        "p/Out.java:go_on",
        &["p/Base.java:Base.up_it", "p/Out.java:Out.mine"],
    );
    check(&src, "q/Run.java:Run.go", &["p/Out.java:Out.use_it"]);
}

/// 안쪽 이름공간에서 들여온 이름은 밖에 보이지 않고, 타입 안의 것을 통째로 들여와도 없는 이름까지 그 타입이 되지는 않는다.
#[test]
fn names_brought_in_stay_in_their_scope() {
    let src = [
        ("g/Cargo.toml", "[package]\nname = \"g\"\n"),
        (
            "g/src/lib.rs",
            "mod glob;\npub use crate::glob::Glob;\nmod tests { use super::Glob; }\n",
        ),
        (
            "g/src/glob.rs",
            "pub struct Glob;\nimpl Glob { pub fn new_it() -> Glob { Glob } }\n",
        ),
        ("h/Cargo.toml", "[package]\nname = \"h\"\n"),
        (
            "h/src/lib.rs",
            "use g::Glob;\nuse self::Kind::*;\nenum Kind { A, B }\nimpl Kind { fn new_it() {} }\nfn go() { Glob::new_it(); other::Thing::new_it(); }\n",
        ),
    ];
    check(&src, "h/src/lib.rs:go", &["g/src/glob.rs:Glob.new_it"]);
    let src = [
        (
            "m.lua",
            "local M = {}\nlocal function hide_it() end\nfunction M.show_it() end\nM.hide_it = function() end\nreturn M\n",
        ),
        (
            "r.lua",
            "local m = require 'm'\nlocal function go() m.show_it() m.hide_it() end\n",
        ),
    ];
    check(&src, "r.lua:go", &["m.lua:M.hide_it", "m.lua:M.show_it"]);
    let src = [
        (
            "a.js",
            "function run_it() {}\nfunction other() {}\nmodule.exports = { run_it: other };\n",
        ),
        (
            "b.js",
            "const { run_it } = require('./a');\nfunction go() { run_it(); }\n",
        ),
    ];
    check(&src, "b.js:go", &["a.js:other"]);
    let src = [
        ("a.dart", "void one_it() {}\n"),
        ("b.dart", "void two_it() {}\n"),
        (
            "c.dart",
            "import 'a.dart' as p;\nimport 'b.dart' as p;\nvoid go() { p.one_it(); p.two_it(); }\n",
        ),
    ];
    check(&src, "c.dart:go", &["a.dart:one_it", "b.dart:two_it"]);
    let src = [
        ("a.sol", "interface IT { function hit() external; }\n"),
        ("b.sol", "import {IT} from \"./a.sol\";\n"),
        (
            "c.sol",
            "import {IT} from \"./b.sol\";\ncontract C { function go(address x) public { IT(x).hit(); } }\n",
        ),
    ];
    check(&src, "c.sol:C.go", &["a.sol:IT", "a.sol:IT.hit"]);
}

/// 선언만 보이는 타입, 상속한 타입 안의 타입, 문장 중간을 가른 `#if`.
#[test]
fn cpp_types_seen_only_by_name() {
    let src = [
        (
            "env.h",
            "namespace n {\nclass Env { public: void run_it(); };\n}\n",
        ),
        (
            "use.h",
            "namespace n {\nclass Env;\nclass Use { void go(); Env* env_; };\n}\n",
        ),
        (
            "use.cc",
            "#include \"use.h\"\nnamespace n {\nvoid Use::go() { env_->run_it(); }\n}\n",
        ),
        (
            "env.cc",
            "#include \"env.h\"\nnamespace n {\nvoid Env::run_it() {}\n}\n",
        ),
    ];
    check(&src, "use.cc:Use.go", &["env.cc:Env.run_it"]);
    let src = [(
        "a.cc",
        "struct Batch { struct Handler { void put_it() {} }; void each(Handler* h); };\nvoid Batch::each(Handler* h) { h->put_it(); }\nclass Lim {\n  Lim(int n) :\n#if A\n    a_(n),\n#endif\n    b_(n) { }\n};\nvoid after_it() {}\nvoid go() { after_it(); }\n",
    )];
    check(&src, "a.cc:Batch.each", &["a.cc:Handler.put_it"]);
    check(&src, "a.cc:go", &["a.cc:after_it"]);
    let src = [(
        "a.c",
        "/*\n * License (c\n */\n#ifndef W\n#define TWO(x) \\\n  one(x)\nvoid one_it(void) {}\n#else\nvoid two_it(void) { puts(\"{\"); }\n#endif\nvoid go(void) { one_it(); two_it(); }\n",
    )];
    check(&src, "a.c:go", &["a.c:one_it", "a.c:two_it"]);
}

/// 대상마다 나눠 적은 함수는 부른 쪽과 같은 대상의 것이다. 조건에 따라 골라 쓰는 함수는 모두다.
#[test]
fn one_function_written_for_many_targets() {
    let src = [
        (
            "src/commonMain/kotlin/P.kt",
            "package p\nexpect class P { fun hit() }\nfun all(x: P) { x.hit() }\n",
        ),
        (
            "src/jvmMain/kotlin/P.kt",
            "package p\nactual class P { actual fun hit() {} }\nfun mine(x: P) { x.hit() }\n",
        ),
        (
            "src/jsMain/kotlin/P.kt",
            "package p\nactual class P { actual fun hit() {} }\n",
        ),
    ];
    check(
        &src,
        "src/jvmMain/kotlin/P.kt:mine",
        &["src/jvmMain/kotlin/P.kt:P.hit"],
    );
    check(
        &src,
        "src/commonMain/kotlin/P.kt:all",
        &[
            "src/commonMain/kotlin/P.kt:P.hit",
            "src/jsMain/kotlin/P.kt:P.hit",
            "src/jvmMain/kotlin/P.kt:P.hit",
        ],
    );
    let src = [(
        "a.rs",
        "fn go() {\n    #[cfg(unix)]\n    fn imp() {}\n    #[cfg(windows)]\n    fn imp() {}\n    imp()\n}\n",
    )];
    check_lines(&src, "a.rs:go", &["a.rs:go.imp:3", "a.rs:go.imp:5"]);
}

/// 여러 부모가 함께 가진 조상은 그 부모들 뒤에 온다.
#[test]
fn python_looks_up_methods_in_mro_order() {
    let src = [(
        "a.py",
        "class Top:\n    def hit(self): pass\nclass L(Top): pass\nclass R(Top):\n    def hit(self): pass\nclass D(L, R):\n    def go(self): self.hit()\n",
    )];
    check(&src, "a.py:D.go", &["a.py:R.hit"]);
}

/// 여러 함수가 서로를 부른 값을 돌려주면 갈래마다 다시 펼치다 끝나지 않는다. 변수도 같다.
#[test]
fn functions_that_return_each_other_end() {
    let source = |n: usize| {
        let mut s = String::from("function go() {}\n");
        for i in 0..n {
            let (a, b) = (i + 1, i + 2);
            s += &format!("function a{i}(c) {{ if (c) return a{a}(c); return a{b}(c); }}\n");
        }
        s += &format!("function a{n}(c) {{ return go; }}\n");
        s += &format!("function a{}(c) {{ return a0(c); }}\n", n + 1);
        s += "function use(c) { const f = a0(c); f(); }\nfunction pick(c) {\n  const s0 = c ? go : go;\n  const s1 = c ? s0 : go;\n";
        for i in 2..n {
            s += &format!("  const s{i} = c ? s{} : s{};\n", i - 1, i - 2);
        }
        s + &format!("  s{}();\n}}\n", n - 1)
    };
    // 짧으면 끝까지 따라가 찾는다.
    let short = source(4);
    check(&[("a.js", &short)], "a.js:use", &["a.js:a0", "a.js:go"]);
    check(&[("a.js", &short)], "a.js:pick", &["a.js:go"]);
    let long = source(60);
    let all = edges(&[("a.js", &long)]);
    assert!(all.contains(&"a.js:use -> a.js:a0".to_owned()));
}

/// 서로를 가리키는 타입과 값에서도 끝난다.
#[test]
fn code_that_points_at_itself_ends() {
    let src = [
        (
            "a.ts",
            "const config: config.Config = make();\ntype A = B[];\ntype B = A[];\nexport function hit() {}\nexport function go(a: A) { a.x(); config.run(); hit(); }\n",
        ),
        (
            "b.rs",
            "type R<T> = R<T>;\nstruct S(R<S>);\nimpl S { fn go(&self) { self.0.hit(); self.own_it() } fn own_it(&self) {} }\n",
        ),
    ];
    check(&src, "a.ts:go", &["a.ts:hit"]);
    check(&src, "b.rs:S.go", &["b.rs:S.own_it"]);
    // 되풀이마다 형 인자가 두 배로 늘어난다.
    let src = [(
        "c.ts",
        "class P<A, B> { constructor(public a: A, public b: B) {} }\nfunction hit() {}\nfunction grow(x) { hit(); return grow(new P(x, x)); }\ngrow(1);\n",
    )];
    check(&src, "c.ts:grow", &["c.ts:P", "c.ts:grow", "c.ts:hit"]);
    // 갈래마다 앞의 조건이 모두 아니라는 조건이 붙는다.
    let arms: String = (0..45)
        .map(|i| format!("#elseif compiler(>=5.{i})\nlet v = {i}\n"))
        .collect();
    let swift = format!(
        "func hit() {{}}\nfunc go() {{\n#if compiler(>=6.0)\nlet v = 60\n{arms}#endif\nhit()\n}}\n"
    );
    check(&[("d.swift", &swift)], "d.swift:go", &["d.swift:hit"]);
}

/// 갈래마다 다른 값(`a ?? b`, 조건식, `try`)과 갈래마다 다시 정한 함수는 모두 본다. 꼭 거치는 대입은 앞의 값을 덮는다.
#[test]
fn a_value_may_come_from_any_branch() {
    let src = [(
        "a.js",
        "class A {\n ping(){} }\nclass B {\n ping(){} }\nclass C {\n ping(){} }\nfunction run(p) {\n let x = new A()\n if(p) x = new B()\n else x = new C()\n x.ping()\n}\n",
    )];
    check_lines(
        &src,
        "a.js:run",
        &[
            "a.js:A:1",
            "a.js:B:3",
            "a.js:C:5",
            "a.js:B.ping:4",
            "a.js:C.ping:6",
        ],
    );
    let src = [(
        "a.js",
        "class A {\n ping(){} }\nclass B {\n ping(){} }\nfunction run(p) {\n let x = new A()\n if (p) { x = new B(); return }\n x.ping()\n}\n",
    )];
    check_lines(&src, "a.js:run", &["a.js:A:1", "a.js:B:3", "a.js:A.ping:2"]);
    let src = [(
        "a.ts",
        "function real() {}\nfunction run(){\n let f = () => {}\n f = real\n f()\n}\n",
    )];
    check_lines(&src, "a.ts:run", &["a.ts:real:1"]);
    let src = [
        (
            "a.cs",
            "namespace P {\nclass Client {\npublic void Send() {}\n}\nclass U {\n    void F(Client x) {\n        var c = x ?? new Client();\n        c.Send();\n    }\n}\n}\n",
        ),
        (
            "a.dart",
            "class Client {\nvoid send() {}\n}\nvoid f(Client? x) {\n  final c = x ?? Client();\n  c.send();\n}\n",
        ),
        (
            "a.kt",
            "package p\nclass Client {\nfun send() {}\n}\nfun f(x: Client?) {\n    val c = x ?: Client()\n    c.send()\n}\n",
        ),
        (
            "a.php",
            "<?php\nclass Client {\nfunction send() {}\n}\nfunction f($x) {\n    $c = $x ?? new Client();\n    $c->send();\n}\n",
        ),
        (
            "a.py",
            "class Client:\n    def transmit(self):\n        pass\ndef f(x=None):\n    c = x or Client()\n    c.transmit()\n",
        ),
        (
            "a.rb",
            "class Client\n  def transmit; end\nend\ndef f(x)\n  c = x || Client.new\n  c.transmit\nend\ndef g\n  @c ||= Client.new\n  @c.transmit\nend\n",
        ),
        (
            "a.swift",
            "class Client {\nfunc send() {}\n}\nfunc f(x: Client?) {\n    let c = x ?? Client()\n    c.send()\n}\n",
        ),
        (
            "a.ts",
            "export class Client {\nsend(): void {}\n}\nexport function f(opts: { client?: Client }) {\n  const c = opts.client || new Client();\n  c.send();\n}\nexport function g(x: Client | null) {\n  const c = x ?? new Client();\n  c.send();\n}\nexport function h(b: boolean) {\n  const c = b ? new Client() : new Client();\n  c.send();\n}\n",
        ),
    ];
    check_lines(&src, "a.cs:U.F", &["a.cs:Client:2", "a.cs:Client.Send:3"]);
    check_lines(&src, "a.kt:f", &["a.kt:Client:2", "a.kt:Client.send:3"]);
    check_lines(&src, "a.ts:f", &["a.ts:Client:1", "a.ts:Client.send:2"]);
    check_lines(&src, "a.ts:g", &["a.ts:Client:1", "a.ts:Client.send:2"]);
    check_lines(&src, "a.ts:h", &["a.ts:Client:1", "a.ts:Client.send:2"]);
    check_lines(
        &src,
        "a.swift:f",
        &["a.swift:Client:1", "a.swift:Client.send:2"],
    );
    check_lines(
        &src,
        "a.dart:f",
        &["a.dart:Client:1", "a.dart:Client.send:2"],
    );
    let src = [(
        "a.py",
        "import sys\n\nif sys.platform == \"win32\":\n    def opener():\n        return 1\nelse:\n    def opener():\n        return 2\n\ntry:\n    from fast import loads\nexcept ImportError:\n    def loads(s):\n        return s\n\n\ndef use():\n    opener()\n    loads(\"x\")\n\n\nclass C:\n    if sys.version_info >= (3, 12):\n        def m(self):\n            pass\n    else:\n        def m(self):\n            pass\n\n    def go(self):\n        self.m()\n",
    )];
    check_lines(
        &src,
        "a.py:use",
        &["a.py:opener:4", "a.py:opener:7", "a.py:loads:13"],
    );
    check_lines(&src, "a.py:C.go", &["a.py:C.m:24", "a.py:C.m:27"]);
}

/// 구조 분해, 컴프리헨션, 패턴, `rescue => e`로 묶은 이름은 그 함수의 것이다. 바깥에 있는 같은 이름의 함수나 필드로 잇지 않는다.
#[test]
fn names_bound_inside_a_function_hide_outer_ones() {
    let src = [(
        "a.lua",
        "local function f() end\nlocal function run()\n f()\n local function f() end\nend\n",
    )];
    check_lines(&src, "a.lua:run", &["a.lua:f:1"]);
    let src = [(
        "a.rb",
        "class Worker\n  def options; end\n  def callback; end\n  def error; end\n  def key; end\n  def item; end\n  def result; end\n  def process(x); end\n\n  def splat(*options, &callback)\n    process(options)\n    process(callback)\n  end\n\n  def kwsplat(**options)\n    process(options)\n  end\n\n  def rescued\n    process(1)\n  rescue StandardError => error\n    process(error)\n  end\n\n  def destructured(pairs)\n    pairs.each do |(key, item)|\n      process(key)\n      process(item)\n    end\n  end\n\n  def for_loop(xs)\n    for item in xs\n      process(item)\n    end\n  end\n\n  def block_plain(xs)\n    xs.each { |item| process(item) }\n  end\n\n  def opasgn\n    result ||= 1\n    process(result)\n  end\n\n  def multi(pair)\n    key, item = pair\n    process(key)\n  end\n\n  def nested_destructure(h)\n    h.each_with_index do |(key, item), i|\n      process(item)\n    end\n  end\n\n  def lambda_param\n    f = ->(item) { process(item) }\n    g = lambda { |key| process(key) }\n  end\n\n  def kwarg(key:, item: 1)\n    process(key)\n    process(item)\n  end\n\n  def case_in(v)\n    case v\n    in {key:}\n      process(key)\n    end\n  end\nend\n",
    )];
    check_lines(&src, "a.rb:Worker.splat", &["a.rb:Worker.process:8"]);
    check_lines(&src, "a.rb:Worker.kwsplat", &["a.rb:Worker.process:8"]);
    check_lines(&src, "a.rb:Worker.rescued", &["a.rb:Worker.process:8"]);
    check_lines(&src, "a.rb:Worker.destructured", &["a.rb:Worker.process:8"]);
    check_lines(&src, "a.rb:Worker.for_loop", &["a.rb:Worker.process:8"]);
    check_lines(&src, "a.rb:Worker.block_plain", &["a.rb:Worker.process:8"]);
    check_lines(&src, "a.rb:Worker.opasgn", &["a.rb:Worker.process:8"]);
    check_lines(&src, "a.rb:Worker.multi", &["a.rb:Worker.process:8"]);
    check_lines(
        &src,
        "a.rb:Worker.nested_destructure",
        &["a.rb:Worker.process:8"],
    );
    check_lines(&src, "a.rb:Worker.lambda_param", &["a.rb:Worker.process:8"]);
    check_lines(&src, "a.rb:Worker.kwarg", &["a.rb:Worker.process:8"]);
    check_lines(&src, "a.rb:Worker.case_in", &["a.rb:Worker.process:8"]);
    let src = [(
        "a.py",
        "class A:\n    def run(self):\n        pass\n\n\nclass B:\n    def run(self):\n        pass\n\n\ndef handler():\n    pass\n\n\napp = A()\n\n\ndef comp(pairs):\n    return [handler(x) for handler, x in pairs]\n\n\ndef comp2(apps):\n    return [app.run() for name, app in apps.items()]\n\n\ndef paren_for(pairs):\n    for (handler, x) in pairs:\n        handler(x)\n\n\ndef with_tuple(cm):\n    with cm as (handler, app):\n        handler()\n        app.run()\n\n\ndef walrus(get):\n    if (app := get()):\n        app.run()\n\n\ndef match_case(v):\n    match v:\n        case (handler, 1):\n            handler()\n        case app:\n            app.run()\n\n\ndef star(*handler):\n    handler[0]()\n\n\ndef kwonly(*, handler):\n    handler()\n\n\ndef nested_for(rows):\n    for i, (handler, app) in enumerate(rows):\n        handler()\n        app.run()\n\n\ndef lam():\n    return lambda handler, app: (handler(), app.run())\n\n\ndef glob():\n    global app\n    app = B()\n    app.run()\n\n\ndef exc():\n    try:\n        pass\n    except Exception as handler:\n        handler()\n\n\ndef chain_assign(x):\n    handler = app = x\n    handler()\n    app.run()\n\n\ndef del_then(x):\n    import os as handler\n    handler()\n",
    )];
    check_lines(&src, "a.py:comp", &[]);
    check_lines(&src, "a.py:comp2", &[]);
    check_lines(&src, "a.py:paren_for", &[]);
    check_lines(&src, "a.py:with_tuple", &[]);
    check_lines(&src, "a.py:walrus", &[]);
    check_lines(&src, "a.py:match_case", &[]);
    check_lines(&src, "a.py:kwonly", &[]);
    check_lines(&src, "a.py:nested_for", &[]);
    check_lines(&src, "a.py:lam", &[]);
    check_lines(&src, "a.py:exc", &[]);
    check_lines(&src, "a.py:chain_assign", &[]);
    check_lines(&src, "a.py:del_then", &[]);
    check_lines(&src, "a.py:glob", &["a.py:B:6", "a.py:B.run:7"]);
    let src = [
        (
            "p/Types.java",
            "package p;\n\nimport java.util.List;\nimport java.util.Map;\nimport java.util.function.Supplier;\n\ninterface Module { void configure(); }\n\nclass Base implements Module {\n    public void configure() {}\n    void only() {}\n}\n\nclass Other {\n    void configure() {}\n    void only() {}\n}\n\nenum Stage { DEV, PROD }\n\nclass Api {\n    static void create(Module... modules) {}\n    static void create(Iterable<? extends Module> modules) {}\n    static void create(Stage stage, Module... modules) {}\n\n    void take(String s) {}\n    void take(Module m) {}\n    void take(int n) {}\n\n    void obj(Object o) {}\n    void obj(String s) {}\n}\n",
        ),
        (
            "p/Use.java",
            "package p;\n\nimport java.util.ArrayList;\nimport java.util.List;\nimport java.util.Map;\nimport java.util.Optional;\nimport java.util.function.Supplier;\n\nclass Use {\n    Other field = new Other();\n\n    void overloadSub() {\n        Api.create(new Base());\n    }\n\n    void overloadExact(Module m) {\n        Api.create(m);\n    }\n\n    void overloadStage() {\n        Api.create(Stage.DEV, new Base());\n    }\n\n    void takeStr(Api a) {\n        a.take(\"x\");\n    }\n\n    void takeSub(Api a) {\n        a.take(new Base());\n    }\n\n    void takeNull(Api a) {\n        a.take(null);\n    }\n\n    void objStr(Api a) {\n        a.obj(\"s\");\n        a.obj(new Base());\n    }\n\n    void localShadowsField() {\n        Base field = new Base();\n        field.only();\n    }\n\n    void paramShadowsField(Base field) {\n        field.only();\n    }\n\n    void lambdaParam(List<Base> xs) {\n        xs.forEach(field -> field.only());\n    }\n\n    void forVar(List<Base> xs) {\n        for (Base field : xs) {\n            field.only();\n        }\n    }\n\n    void tryVar() {\n        try {\n        } catch (RuntimeException field) {\n            field.only();\n        }\n    }\n\n    void patternVar(Object o) {\n        if (o instanceof Base field) {\n            field.only();\n        }\n    }\n\n    void switchPattern(Object o) {\n        switch (o) {\n            case Base field -> field.only();\n            default -> {}\n        }\n    }\n\n    void varInfer() {\n        var field = new Base();\n        field.only();\n    }\n\n    void ternary(boolean b) {\n        Module m = b ? new Base() : null;\n        m.configure();\n    }\n\n    void generic(Map<String, Base> m, Optional<Base> o, Supplier<Base> s, List<List<Base>> ll) {\n        m.get(\"k\").only();\n        o.get().only();\n        s.get().only();\n        ll.get(0).get(0).only();\n        m.values().iterator().next().only();\n    }\n\n    void stream(List<Base> xs) {\n        xs.stream().filter(x -> true).findFirst().get().only();\n        xs.stream().map(x -> new Other()).findFirst().get().only();\n    }\n\n    void cast(Object o) {\n        ((Base) o).only();\n    }\n\n    void anon() {\n        Module m = new Module() {\n            public void configure() { helper(); }\n            void helper() {}\n        };\n        m.configure();\n    }\n\n    void array(Base[] arr) {\n        arr[0].only();\n    }\n\n    void inner() {\n        class Local { void only() {} }\n        new Local().only();\n    }\n\n    void fieldUse() {\n        field.only();\n        this.field.only();\n    }\n\n    void methodRef(List<Base> xs) {\n        xs.forEach(Base::only);\n    }\n}\n",
        ),
    ];
    check_lines(
        &src,
        "p/Use.java:Use.overloadSub",
        &["p/Types.java:Api.create:22", "p/Types.java:Base:9"],
    );
    check_lines(
        &src,
        "p/Use.java:Use.patternVar",
        &["p/Types.java:Base.only:11"],
    );
    check_lines(
        &src,
        "p/Use.java:Use.switchPattern",
        &["p/Types.java:Base.only:11"],
    );
    let src = [
        (
            "src/main/kotlin/p/Types.kt",
            "package p\n\nclass Engine { fun ignite() {} }\nclass Wheel { fun ignite() {} }\n\nclass Car(val engine: Engine) {\n    val lazyEngine by lazy { Engine() }\n    var spare: Engine? = null\n    fun drive() {}\n    fun self(): Car = this\n    companion object {\n        fun make(): Car = Car(Engine())\n    }\n}\n\nclass Builder {\n    fun scope(name: String, block: Builder.() -> Unit) {}\n    fun single(f: () -> Car) {}\n    fun single(f: (Engine) -> Car) {}\n    fun single(f: (Engine, Engine) -> Car) {}\n    fun year(p: Int = 0) {}\n}\n\nclass Sample { fun year() {} }\n\nfun module(block: Builder.() -> Unit): Builder = Builder().apply(block)\n\nfun build(block: Builder.() -> Unit) {}\n\nclass Box<T>(val value: T) { fun get(): T = value }\n\nsealed class Shape { abstract fun area(): Int }\nclass Sq : Shape() { override fun area() = 1; fun side() {} }\nclass Ci : Shape() { override fun area() = 2; fun radius() {} }\n",
        ),
        (
            "src/main/kotlin/p/Use.kt",
            "package p\n\nval field = Wheel()\n\nfun dslReceiver() {\n    module {\n        scope(\"a\") {\n            year()\n        }\n    }\n}\n\nfun dslArity() {\n    Builder().single { Car(Engine()) }\n    Builder().single { e -> Car(e) }\n    Builder().single { a, b -> Car(a) }\n}\n\nfun letIt(c: Car?) {\n    c?.let { it.drive() }\n    c?.let { x -> x.drive() }\n    c?.engine?.ignite()\n}\n\nfun smartCast(s: Shape) {\n    if (s is Sq) s.side()\n    when (s) {\n        is Ci -> s.radius()\n        else -> {}\n    }\n}\n\nfun whenSubject(o: Any) {\n    when (val field = o) {\n        is Engine -> field.ignite()\n    }\n}\n\nfun destructure(p: Pair<Car, Engine>) {\n    val (field, e) = p\n    field.ignite()\n}\n\nfun forDestructure(m: Map<String, Car>) {\n    for ((field, v) in m) {\n        field.ignite()\n        v.drive()\n    }\n}\n\nfun lambdaDestructure(m: Map<Engine, Car>) {\n    m.forEach { (field, v) -> field.ignite() }\n}\n\nfun elvis(c: Car?) {\n    val x = c ?: Car.make()\n    x.drive()\n}\n\nfun ifExpr(b: Boolean) {\n    val x = if (b) Car.make() else Car(Engine())\n    x.drive()\n}\n\nfun boxed(b: Box<Car>) {\n    b.get().drive()\n    b.value.drive()\n}\n\nfun lazyProp(c: Car) {\n    c.lazyEngine.ignite()\n    c.spare?.ignite()\n    c.spare!!.ignite()\n}\n\nfun listOfCars() {\n    val cars = listOf(Car.make())\n    cars.first().drive()\n    cars.forEach { it.drive() }\n    for (c in cars) c.drive()\n}\n\nfun tryExpr() {\n    val x = try { Car.make() } catch (e: Exception) { null }\n    x?.drive()\n}\n\nfun runBlock(c: Car) {\n    c.run { drive() }\n    with(c) { drive() }\n    c.apply { drive() }.self()\n    c.also { it.drive() }\n}\n\nclass Holder {\n    private val field = Engine()\n    fun shadowLambda(xs: List<Wheel>) {\n        xs.forEach { field -> field.ignite() }\n    }\n    fun useField() { field.ignite() }\n}\n",
        ),
    ];
    check_lines(
        &src,
        "src/main/kotlin/p/Use.kt:smartCast",
        &[
            "src/main/kotlin/p/Types.kt:Sq.side:33",
            "src/main/kotlin/p/Types.kt:Ci.radius:34",
        ],
    );
    check_lines(
        &src,
        "src/main/kotlin/p/Use.kt:whenSubject",
        &["src/main/kotlin/p/Types.kt:Engine.ignite:3"],
    );
    check_lines(&src, "src/main/kotlin/p/Use.kt:destructure", &[]);
    check_lines(
        &src,
        "src/main/kotlin/p/Use.kt:forDestructure",
        &["src/main/kotlin/p/Types.kt:Car.drive:9"],
    );
    check_lines(
        &src,
        "src/main/kotlin/p/Use.kt:lambdaDestructure",
        &["src/main/kotlin/p/Types.kt:Engine.ignite:3"],
    );
    check_lines(
        &src,
        "src/main/kotlin/p/Use.kt:elvis",
        &[
            "src/main/kotlin/p/Types.kt:Companion.make:12",
            "src/main/kotlin/p/Types.kt:Car.drive:9",
        ],
    );
    check_lines(
        &src,
        "src/main/kotlin/p/Use.kt:ifExpr",
        &[
            "src/main/kotlin/p/Types.kt:Companion.make:12",
            "src/main/kotlin/p/Types.kt:Engine:3",
            "src/main/kotlin/p/Types.kt:Car:6",
            "src/main/kotlin/p/Types.kt:Car.drive:9",
        ],
    );
    check_lines(
        &src,
        "src/main/kotlin/p/Use.kt:tryExpr",
        &[
            "src/main/kotlin/p/Types.kt:Companion.make:12",
            "src/main/kotlin/p/Types.kt:Car.drive:9",
        ],
    );
    check_lines(
        &src,
        "src/main/kotlin/p/Use.kt:boxed",
        &[
            "src/main/kotlin/p/Types.kt:Box.get:30",
            "src/main/kotlin/p/Types.kt:Car.drive:9",
        ],
    );
    check_lines(
        &src,
        "src/main/kotlin/p/Use.kt:dslReceiver",
        &[
            "src/main/kotlin/p/Types.kt:module:26",
            "src/main/kotlin/p/Types.kt:Builder.scope:17",
            "src/main/kotlin/p/Types.kt:Builder.year:21",
        ],
    );
}

/// 운영체제나 플랫폼마다 나눠 적은 함수는 부르는 쪽과 같은 대상의 것이다. 공통 코드에서 부르면 모두다.
#[test]
fn a_call_goes_to_the_definition_for_its_own_target() {
    let src = [(
        "lib.rs",
        "#[cfg(unix)] fn go() {}\n#[cfg(windows)] fn go() {}\n#[cfg(windows)] fn caller(){ go(); }\nfn common(){ go(); }\n",
    )];
    check_lines(&src, "lib.rs:caller", &["lib.rs:go:2"]);
    check_lines(&src, "lib.rs:common", &["lib.rs:go:1", "lib.rs:go:2"]);
    let src = [
        ("a_linux.go", "package p\nfunc ping() {}\n"),
        ("a_windows.go", "package p\nfunc ping() {}\n"),
        ("call_linux.go", "package p\nfunc run(){ping()}\n"),
        ("shared.go", "package p\nfunc common(){ping()}\n"),
    ];
    check_lines(&src, "call_linux.go:run", &["a_linux.go:ping:2"]);
    check_lines(
        &src,
        "shared.go:common",
        &["a_linux.go:ping:2", "a_windows.go:ping:2"],
    );
    let src = [
        (
            "main.rs",
            "#[path=\"other.rs\"] mod util;\nfn main(){ util::fire(); }\n",
        ),
        ("other.rs", "pub fn fire() {}\n"),
        ("util.rs", "pub fn fire() {}\n"),
    ];
    check_lines(&src, "main.rs:main", &["other.rs:fire:1"]);
    let src = [
        (
            "core/common/src/Clock.kt",
            "package d\n\npublic expect class Stamp {\n    public companion object {\n        public fun orNull(year: Int, month: Int): Stamp?\n        public fun orNull(year: Int, month: Month): Stamp?\n    }\n    public fun show(): String\n}\n\nenum class Month { JAN }\n\npublic expect fun now(): Stamp\n",
        ),
        (
            "core/common/test/T.kt",
            "package d\n\nfun commonTest() {\n    Stamp.orNull(2020, 1)\n    now().show()\n}\n",
        ),
        (
            "core/jvm/src/Clock.kt",
            "package d\n\npublic actual class Stamp {\n    public actual companion object {\n        public actual fun orNull(year: Int, month: Int): Stamp? = null\n        public actual fun orNull(year: Int, month: Month): Stamp? = null\n    }\n    public actual fun show(): String = \"\"\n}\n\npublic actual fun now(): Stamp = Stamp()\n",
        ),
        (
            "core/jvm/test/T.kt",
            "package d\n\nfun jvmTest() {\n    Stamp.orNull(2020, 1)\n    now().show()\n}\n",
        ),
        (
            "core/native/src/Clock.kt",
            "package d\n\npublic actual class Stamp {\n    public actual companion object {\n        public actual fun orNull(year: Int, month: Int): Stamp? = null\n        public actual fun orNull(year: Int, month: Month): Stamp? = null\n    }\n    public actual fun show(): String = \"\"\n}\n\npublic actual fun now(): Stamp = Stamp()\n",
        ),
    ];
    check_lines(
        &src,
        "core/jvm/test/T.kt:jvmTest",
        &[
            "core/jvm/src/Clock.kt:Companion.orNull:5",
            "core/jvm/src/Clock.kt:Stamp.show:8",
            "core/jvm/src/Clock.kt:now:11",
        ],
    );
    let src = [
        (
            "src/commonMain/kotlin/Def.kt",
            "package p\nexpect fun plat_it()\nfun sameFileCall() { plat_it() }\n",
        ),
        (
            "src/jsMain/kotlin/Def.kt",
            "package p\nactual fun plat_it() {}\n",
        ),
        (
            "src/jvmMain/kotlin/Def.kt",
            "package p\nactual fun plat_it() {}\n",
        ),
    ];
    check_lines(
        &src,
        "src/commonMain/kotlin/Def.kt:sameFileCall",
        &[
            "src/commonMain/kotlin/Def.kt:plat_it:2",
            "src/jsMain/kotlin/Def.kt:plat_it:2",
            "src/jvmMain/kotlin/Def.kt:plat_it:2",
        ],
    );
}

/// 타입에 부른 것과 값에 부른 것은 이름이 같아도 다르다. `super`는 찾는 차례에서 처음 나오는 하나다.
#[test]
fn type_level_and_instance_methods_are_apart() {
    let src = [(
        "x.js",
        "class A {\n static ping() {}\n ping() {}\n}\nA.ping()\n",
    )];
    check_lines(&src, "x.js:", &["x.js:A.ping:2"]);
    let src = [(
        "x.ts",
        "class A {\n static ping() {}\n ping() {}\n}\nA.ping()\n",
    )];
    check_lines(&src, "x.ts:", &["x.ts:A.ping:2"]);
    let src = [(
        "a.m",
        "@interface A : NSObject\n+ (void)ping;\n- (void)ping;\n@end\n@implementation A\n+ (void)ping {}\n- (void)ping {}\n+ (void)test { [A ping]; }\n@end\n",
    )];
    check_lines(&src, "a.m:A.test", &["a.m:A.ping:6"]);
    let src = [(
        "a.sol",
        "contract A { function fire() public virtual {} }\ncontract B is A { function fire() public virtual override {} }\ncontract C is A { function fire() public virtual override {} }\ncontract D is B,C {\n function fire() public override(B,C) { super.fire(); }\n}\n",
    )];
    check_lines(&src, "a.sol:D.fire", &["a.sol:C.fire:3"]);
    let src = [(
        "a.py",
        "class A:\n def ping(self): pass\nclass B:\n def ping(self): pass\nclass C(A,B):\n def call(self): super().ping()\n",
    )];
    check_lines(&src, "a.py:C.call", &["a.py:A.ping:2"]);
    let src = [(
        "A.scala",
        "package p\n\nclass IO {\n  def race(that: IO): IO = this\n  def only(): Unit = {}\n}\n\nobject IO {\n  def race(left: IO, right: IO): IO = left\n  def make(): IO = new IO\n}\n\nobject Use {\n  def onCompanion(a: IO, b: IO): Unit = {\n    IO.race(a, b)\n  }\n  def onInstance(a: IO, b: IO): Unit = {\n    a.race(b)\n  }\n}\n\nclass Suite {\n  def test(name: String)(body: => Unit): Unit = {}\n\n  test(\"one\") {\n    def helper(): Int = 1\n    helper()\n  }\n\n  test(\"two\") {\n    def helper(): Int = 2\n    val x = 0\n  }\n}\n",
    )];
    check_lines(&src, "A.scala:Use.onCompanion", &["A.scala:IO.race:9"]);
    check_lines(&src, "A.scala:Use.onInstance", &["A.scala:IO.race:4"]);
}

/// 람다가 받는 인자 수, 포인터, 형 매개변수의 조건, 숫자 리터럴의 타입으로도 오버로드를 가린다.
#[test]
fn overloads_differ_in_more_than_type_names() {
    let src = [(
        "A.kt",
        "package p\n\nclass Car\nclass Engine\n\nclass Builder {\n    fun single(f: () -> Car) {}\n    fun single(f: (Engine) -> Car) {}\n    fun single(f: (Engine, Engine) -> Car) {}\n}\n\nfun zero(b: Builder) {\n    b.single { Car() }\n}\n\nfun two(b: Builder) {\n    b.single { x, y -> Car() }\n}\n",
    )];
    check_certain(&src, "A.kt:zero", &["A.kt:Car:3", "A.kt:Builder.single:7"]);
    check_lines(&src, "A.kt:two", &["A.kt:Car:3", "A.kt:Builder.single:9"]);
    let src = [(
        "A.scala",
        "package p\n\nclass Car\nclass Engine\n\nclass Builder {\n  def single(f: () => Car): Unit = {}\n  def single(f: Engine => Car): Unit = {}\n  def single(f: (Engine, Engine) => Car): Unit = {}\n}\n\nobject Use {\n  def zero(b: Builder): Unit = {\n    b.single(() => new Car)\n  }\n  def two(b: Builder): Unit = {\n    b.single((x, y) => new Car)\n  }\n}\n",
    )];
    check_lines(
        &src,
        "A.scala:Use.zero",
        &["A.scala:Car:3", "A.scala:Builder.single:7"],
    );
    check_lines(
        &src,
        "A.scala:Use.two",
        &["A.scala:Car:3", "A.scala:Builder.single:9"],
    );
    let src = [(
        "a.swift",
        "class Car {}\nclass Builder {\n    func single(_ f: () -> Car) {}\n    func single(_ f: (String) -> Car) {}\n    func single(_ f: (String, String) -> Car) {}\n}\nfunc zero(b: Builder) {\n    b.single { Car() }\n}\nfunc two(b: Builder) {\n    b.single { x, y in Car() }\n}\n",
    )];
    check_lines(
        &src,
        "a.swift:zero",
        &["a.swift:Car:1", "a.swift:Builder.single:3"],
    );
    check_lines(
        &src,
        "a.swift:two",
        &["a.swift:Car:1", "a.swift:Builder.single:5"],
    );
    let src = [(
        "Ext.cs",
        "namespace App;\npublic interface IBox<T> {}\npublic static class Ext {\n    public static void Check<T>(this IBox<T> b, T x) where T : class {}\n    public static void Check<T>(this IBox<T?> b, T x) where T : struct {}\n}\npublic class Demo {\n    public void Run(IBox<string> box) { box.Check(\"hello\"); }\n    public void Two(IBox<int?> box) { box.Check(1); }\n}\n",
    )];
    check_lines(&src, "Ext.cs:Demo.Run", &["Ext.cs:Ext.Check:4"]);
    check_lines(&src, "Ext.cs:Demo.Two", &["Ext.cs:Ext.Check:5"]);
    let src = [
        (
            "Other/Prop.cs",
            "namespace App.Validators;\npublic interface IPropVal {}\n",
        ),
        (
            "Val.cs",
            "namespace App;\nusing Validators;\npublic interface IVal {}\npublic class MyVal : IVal {}\npublic interface IBuilder {\n    void Set(IPropVal v);\n    void Set(IVal v, params string[] sets);\n}\npublic class Demo {\n    public void Run(IBuilder b, MyVal v) { b.Set(v); }\n}\n",
        ),
    ];
    check_lines(&src, "Val.cs:Demo.Run", &["Val.cs:IBuilder.Set:7"]);
    let src = [(
        "a.cpp",
        "struct A {\n void act(int* i) {}\n void act(int i) {}\n};\nvoid test(A a, int* p) { a.act(p); }\n",
    )];
    check_lines(&src, "a.cpp:test", &["a.cpp:A.act:2"]);
    let src = [(
        "a.cpp",
        "struct A {\n void f(int) {}\n void f(int,int) {}\n void test(){f(1);}\n};\n",
    )];
    check_lines(&src, "a.cpp:A.test", &["a.cpp:A.f:2"]);
    let src = [(
        "A.java",
        "class A {\n void go(int a) {}\n void go(long a) {}\n void test(){ go(1L); }\n}\n",
    )];
    check_lines(&src, "A.java:A.test", &["A.java:A.go:3"]);
    let src = [(
        "A.cs",
        "class A {\n void Go(int a) {}\n void Go(long a) {}\n void Test(){ Go(1L); }\n}\n",
    )];
    check_lines(&src, "A.cs:A.Test", &["A.cs:A.Go:3"]);
    let src = [(
        "A.scala",
        "class A {\n def go(a: Int): Unit = {}\n def go(a: Long): Unit = {}\n def test(): Unit = { go(1L) }\n}\n",
    )];
    check_lines(&src, "A.scala:A.test", &["A.scala:A.go:3"]);
    let src = [(
        "a.sol",
        "contract A {\n function go(uint256 x) internal {}\n function go(int256 x) internal {}\n function test() public { go(uint256(0)); }\n}\n",
    )];
    check_lines(&src, "a.sol:A.test", &["a.sol:A.go:2"]);
}

/// `Box<Car>`의 T, 필드처럼 읽는 메서드, 튜플, `cls()`, 수신자 람다의 타입을 따라간다. 밖의 타입에서 물려받은 메서드가 자기 타입을 돌려준다고 보지 않는다.
#[test]
fn type_arguments_and_accessors_carry_the_type() {
    let src = [(
        "p/G.java",
        "package p;\n\nimport java.util.*;\nimport java.util.function.Supplier;\n\nclass Base { void only() {} Base self() { return this; } }\nclass Other { void only() {} }\nclass Box<T> { T value; T get() { return value; } }\nclass Repo { Base find(String id) { return null; } Optional<Base> maybe() { return null; } List<Base> all() { return null; } }\n\nclass G {\n    void optional(Optional<Base> o) { o.get().only(); }\n    void supplier(Supplier<Base> s) { s.get().only(); }\n    void nested(List<List<Base>> ll) { ll.get(0).get(0).only(); }\n    void iter(Map<String, Base> m) { m.values().iterator().next().only(); }\n    void box(Box<Base> b) { b.get().only(); }\n    void boxField(Box<Base> b) { b.value.only(); }\n    void repoOpt(Repo r) { r.maybe().orElseThrow().only(); }\n    void repoList(Repo r) { for (Base b : r.all()) b.only(); }\n    void repoListVar(Repo r) { for (var b : r.all()) b.only(); }\n    void streamFirst(List<Base> xs) { xs.stream().findFirst().get().only(); }\n    void streamMap(List<Base> xs) { xs.stream().map(x -> new Other()).findFirst().get().only(); }\n    void lambdaForEach(List<Base> xs) { xs.forEach(x -> x.only()); }\n    void entry(Map<String, Base> m) { for (Map.Entry<String, Base> e : m.entrySet()) e.getValue().only(); }\n    void ifElse(boolean c) { Object o; if (c) { o = new Base(); } else { o = new Other(); } }\n    void chain(Base b) { b.self().self().only(); }\n    void instanceofOld(Object o) { if (o instanceof Base) { ((Base) o).only(); } }\n    void patternNoShadow(Object o) { if (o instanceof Base bb) { bb.only(); } }\n}\n",
    )];
    check_lines(
        &src,
        "p/G.java:G.box",
        &["p/G.java:Base.only:6", "p/G.java:Box.get:8"],
    );
    check_lines(&src, "p/G.java:G.boxField", &["p/G.java:Base.only:6"]);
    let src = [(
        "a.py",
        "from dataclasses import dataclass\nfrom typing import Optional\n\n\nclass Engine:\n    def ignite(self):\n        pass\n\n\nclass Car:\n    wheels: \"list[Engine]\"\n\n    def __init__(self, engine: Engine = None):\n        self._engine = Engine()\n        self.spare: Optional[Engine] = None\n\n    @property\n    def engine(self):\n        return self._engine\n\n    @property\n    def typed(self) -> Engine:\n        return self._engine\n\n    @classmethod\n    def make(cls):\n        return cls()\n\n    @classmethod\n    def make2(cls) -> \"Car\":\n        return cls()\n\n    @staticmethod\n    def build():\n        return Car()\n\n    def clone(self):\n        return self\n\n    def drive(self):\n        pass\n\n\ndef t_prop():\n    Car().engine.ignite()\n\n\ndef t_prop_typed():\n    Car().typed.ignite()\n\n\ndef t_cls():\n    Car.make().drive()\n\n\ndef t_cls2():\n    Car.make2().drive()\n\n\ndef t_static():\n    Car.build().drive()\n\n\ndef t_self():\n    Car().clone().drive()\n\n\ndef t_dict():\n    d = {\"a\": Car()}\n    d[\"a\"].drive()\n\n\ndef t_list_loop():\n    cars = [Car(), Car()]\n    for one in cars:\n        one.drive()\n\n\ndef t_list_idx():\n    cars = [Car()]\n    cars[0].drive()\n\n\ndef t_cond():\n    c = Car()\n    e = c if c else None\n    e.drive()\n\n\ndef t_bound():\n    c = Car()\n    m = c.drive\n    m()\n\n\ndef t_or():\n    c = None or Car()\n    c.drive()\n\n\ndef t_field_opt(c: Car):\n    c.spare.ignite()\n\n\ndef t_tuple():\n    a, b = Car(), Engine()\n    a.drive()\n    b.ignite()\n\n\ndef t_isinstance(x):\n    if isinstance(x, Car):\n        x.drive()\n\n\ndef t_typed_list(xs: list[Car]):\n    xs[0].drive()\n    for x in xs:\n        x.drive()\n\n\ndef t_dict_values(m: dict[str, Car]):\n    for v in m.values():\n        v.drive()\n    for k, v2 in m.items():\n        v2.drive()\n\n\n@dataclass\nclass Garage:\n    car: Car\n    cars: list[Car]\n\n    def go(self):\n        self.car.drive()\n        self.cars[0].drive()\n\n\ndef t_dc():\n    g = Garage(Car(), [])\n    g.car.drive()\n\n\ndef t_str_annot(c: \"Car\"):\n    c.drive()\n\n\ndef t_opt(c: Optional[Car]):\n    c.drive()\n\n\ndef t_union(c: \"Car | None\"):\n    c.drive()\n\n\ndef t_new():\n    c = Car.__new__(Car)\n    c.drive()\n\n\ndef t_lambda():\n    f = lambda: Car()\n    f().drive()\n",
    )];
    check_lines(
        &src,
        "a.py:t_prop",
        &["a.py:Engine.ignite:6", "a.py:Car:10"],
    );
    check_lines(
        &src,
        "a.py:t_prop_typed",
        &["a.py:Engine.ignite:6", "a.py:Car:10"],
    );
    check_lines(
        &src,
        "a.py:t_cls",
        &["a.py:Car.make:26", "a.py:Car.drive:40"],
    );
    check_lines(
        &src,
        "a.py:t_list_idx",
        &["a.py:Car:10", "a.py:Car.drive:40"],
    );
    check_lines(&src, "a.py:t_cond", &["a.py:Car:10", "a.py:Car.drive:40"]);
    let src = [(
        "a.py",
        "class Stage:\n    def run(self):\n        pass\n\n\nclass Pipeline(list):\n    def run(self):\n        for i in range(len(self)):\n            self.pop().run()\n\n    def first_stage(self):\n        return self.copy()\n\n\ndef go():\n    p = Pipeline()\n    p.pop().run()\n    p.get(0).run()\n",
    )];
    check_lines(&src, "a.py:go", &["a.py:Pipeline:6"]);
    check_lines(&src, "a.py:Stage.run", &[]);
    let src = [(
        "Pipeline.java",
        "package p;\n\nimport java.util.ArrayList;\n\nclass Stage {\n    void run() {}\n}\n\npublic class Pipeline extends ArrayList<Stage> {\n    void run() {\n        this.get(0).run();\n        get(1).run();\n    }\n\n    static void go(Pipeline p) {\n        p.get(0).run();\n        p.iterator().next().run();\n    }\n}\n",
    )];
    check_lines(
        &src,
        "Pipeline.java:Pipeline.go",
        &["Pipeline.java:Stage.run:6"],
    );
    let src = [(
        "lib.rs",
        "struct A;\nimpl A {fn ping(&self) {}}\nstruct B;\nimpl B {fn ping(&self) {}}\nfn make()->(A,usize){(A,0)}\nfn run(){let (a,n) = make(); a.ping();}\n",
    )];
    check_lines(&src, "lib.rs:run", &["lib.rs:make:5", "lib.rs:A.ping:2"]);
    let src = [(
        "lib.rs",
        "struct A;\nimpl A { fn make()->Self { A } fn check(&self)->bool {true} }\nstruct B;\nimpl B { fn check(&self)->bool {true} }\nfn test(){assert!(A::make().check());}\n",
    )];
    check_lines(
        &src,
        "lib.rs:test",
        &["lib.rs:A.check:2", "lib.rs:A.make:2"],
    );
}

/// 다시 내보낸 이름, 상대 이름공간, `global using`, 비공개 이름처럼 언어마다 다른 찾는 차례를 따른다.
#[test]
fn names_are_found_where_the_language_looks() {
    let src = [
        ("a.js", "function log(){}\nexport {log} from \"./b.js\"\n"),
        ("b.js", "export function log(){}\n"),
        ("main.js", "import {log} from \"./a.js\"\nlog()\n"),
    ];
    check_lines(&src, "main.js:", &["b.js:log:1"]);
    let src = [
        ("pkg/api.js", "export function ping() {}\n"),
        ("pkg/main.js", "import { ping } from 'pkg/api'; ping()\n"),
        (
            "pkg/package.json",
            "{\"name\":\"pkg\",\"type\":\"module\",\"exports\":{\"./*\":\"./*.js\",\"./api\":\"./special.js\"}}\n",
        ),
        ("pkg/special.js", "export function ping() {}\n"),
    ];
    check_lines(&src, "pkg/main.js:", &["pkg/special.js:ping:1"]);
    let src = [
        (
            "lib.js",
            "module.exports = () => 1\nmodule.exports.request = () => 2\n",
        ),
        (
            "main.js",
            "const request = require(\"./lib\").request\nrequest()\n",
        ),
    ];
    check_lines(&src, "main.js:", &["lib.js:request:2"]);
    let src = [(
        "lib.rs",
        "fn pick() {}\nmacro_rules! pick { () => {} }\nfn caller(){ pick!(); }\n",
    )];
    check_lines(&src, "lib.rs:caller", &["lib.rs:pick:2"]);
    let src = [
        (
            "Core/Util.cs",
            "namespace App.Core { public class Helper { public static void Work() {} } }\n",
        ),
        ("GlobalUsings.cs", "global using App.Core;\n"),
        (
            "Internal/Secret.cs",
            "namespace App.Internal;\npublic class Secret { public void Run() {} }\n",
        ),
        (
            "Main.cs",
            "namespace App;\nusing Internal;\npublic class Main {\n  public void Go() { new Secret().Run(); Helper.Work(); }\n}\n",
        ),
        ("x.csproj", "<Project/>\n"),
    ];
    check_lines(
        &src,
        "Main.cs:Main.Go",
        &[
            "Core/Util.cs:Helper.Work:1",
            "Internal/Secret.cs:Secret:2",
            "Internal/Secret.cs:Secret.Run:2",
        ],
    );
    let src = [
        (
            "Core/Util.cs",
            "namespace App.Core { public class Helper {\n public static void Work() {} } }\n",
        ),
        (
            "Main.cs",
            "using H = App.Core.Helper;\nusing static App.Core.Helper;\npublic class Main { public void Go() { H.Work(); }\n public void Go2() { Work(); } }\n",
        ),
    ];
    check_lines(&src, "Main.cs:Main.Go", &["Core/Util.cs:Helper.Work:2"]);
    check_lines(&src, "Main.cs:Main.Go2", &["Core/Util.cs:Helper.Work:2"]);
    let src = [
        (
            "src/GlobalHelper.php",
            "<?php class GlobalHelper {\n public static function ping() {} }\nfunction global_fn() {}\n",
        ),
        (
            "src/Main.php",
            "<?php namespace App;\nfunction run() { $g = new \\GlobalHelper(); \\GlobalHelper::ping(); \\global_fn(); }\n",
        ),
    ];
    check_lines(
        &src,
        "src/Main.php:run",
        &[
            "src/GlobalHelper.php:GlobalHelper:1",
            "src/GlobalHelper.php:GlobalHelper.ping:2",
            "src/GlobalHelper.php:global_fn:3",
        ],
    );
    let src = [
        (
            "src/Braced.php",
            "<?php namespace BracedNs { class Box { public function\n open() {} } }\n",
        ),
        (
            "src/Main.php",
            "<?php namespace App; use BracedNs\\Box; function run() { $b = new Box(); $b->open(); }\n",
        ),
    ];
    check_lines(
        &src,
        "src/Main.php:run",
        &["src/Braced.php:Box:1", "src/Braced.php:Box.open:2"],
    );
    let src = [
        (
            "src/Impl.php",
            "<?php namespace App; class Impl implements MyInterface { use MyTrait; }\n",
        ),
        (
            "src/Main.php",
            "<?php namespace App; function run() { $x = new Impl(); $x->doWork(); }\n",
        ),
        (
            "src/MyInterface.php",
            "<?php namespace App; interface MyInterface { public function doWork(): void; }\n",
        ),
        (
            "src/MyTrait.php",
            "<?php namespace App; trait MyTrait { public function doWork(): void {} }\n",
        ),
    ];
    check_lines(
        &src,
        "src/Main.php:run",
        &["src/Impl.php:Impl:1", "src/MyTrait.php:MyTrait.doWork:1"],
    );
    let src = [
        ("DESCRIPTION", "Package: mypkg\n"),
        (
            "R/a.R",
            "foo.data.frame <- function(x) { 1 }\nbar.character <- function(x) { 2 }\nuse_it <- function(v) {\n  d <- data.frame(a = 1)\n  s <- as.character(v)\n  mypkg::foo.data.frame(d)\n}\nplain_it <- function(v) data.frame(v)\nhid_it <- function(x) mypkg:::bar.character(x)\n",
        ),
    ];
    check_lines(&src, "R/a.R:use_it", &["R/a.R:foo.data.frame:1"]);
    check_lines(&src, "R/a.R:plain_it", &[]);
    check_lines(&src, "R/a.R:hid_it", &["R/a.R:bar.character:2"]);
    let src = [
        ("DESCRIPTION", "Package: mypkg\n"),
        ("R/a.R", "a_it <- function() 1\n"),
        ("tests/testthat/helper-x.R", "help_it <- function() 1\n"),
        (
            "tests/testthat/test-a.R",
            "go_it <- function() { help_it(); a_it() }\n",
        ),
    ];
    check_lines(
        &src,
        "tests/testthat/test-a.R:go_it",
        &["R/a.R:a_it:1", "tests/testthat/helper-x.R:help_it:1"],
    );
    let src = [
        (
            "lib/main.dart",
            "import 'other.dart';\npart 'main_part.dart';\nvoid run() { _helper(); pubFunc(); }\n",
        ),
        (
            "lib/main_part.dart",
            "part of 'main.dart';\nvoid _helper() {}\n",
        ),
        ("lib/other.dart", "void _helper() {}\nvoid pubFunc() {}\n"),
        ("pubspec.yaml", "name: app\n"),
    ];
    check_lines(
        &src,
        "lib/main.dart:run",
        &["lib/main_part.dart:_helper:2", "lib/other.dart:pubFunc:2"],
    );
    let src = [
        (
            "Package.swift",
            "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(\n  name: \"Demo\",\n  targets: [ .target(name: \"Core\", dependencies: []), .target(name: \"App\", dependencies: [\"Core\"]) ],\n  dependencies: [ .package(path: \"Vendor/Other\") ]\n)\n",
        ),
        (
            "Sources/App/App.swift",
            "import Core\nfunc main_it() { coreFn() }\n",
        ),
        ("Sources/Core/Core.swift", "public func coreFn() {}\n"),
        ("Vendor/Other/Other.swift", "public func coreFn() {}\n"),
    ];
    check_lines(
        &src,
        "Sources/App/App.swift:main_it",
        &["Sources/Core/Core.swift:coreFn:1"],
    );
    let src = [
        (
            "Tests/A.swift",
            "struct Helper { func go() {} }\nfunc testA() { Helper().go() }\n",
        ),
        ("Tests/B.swift", "struct Helper { func go() {} }\n"),
        ("Tests/C.swift", "func testC() { Helper().go() }\n"),
    ];
    check_certain(&src, "Tests/C.swift:testC", &[]);
    check_lines(
        &src,
        "Tests/A.swift:testA",
        &["Tests/A.swift:Helper:1", "Tests/A.swift:Helper.go:1"],
    );
    let src = [
        (
            "SDK/Core/Img.h",
            "@interface Img : NSObject\n+ (void)load_it;\n@end\n",
        ),
        (
            "SDK/Core/Img.m",
            "#import \"Img.h\"\n@implementation Img\n+ (void)load_it {}\n@end\n",
        ),
        (
            "Tests/t.m",
            "#import <SDK/SDK.h>\nvoid test(void) { [Img load_it]; }\n",
        ),
        ("WebImage/SDK.h", "#import <SDK/Img.h>\n"),
    ];
    check_lines(&src, "Tests/t.m:test", &["SDK/Core/Img.m:Img.load_it:3"]);
    let src = [(
        "a.rb",
        "class Resp\n  def etag\n    @etag\n  end\n\n  def etag=(value)\n    @etag = value\n  end\nend\n\ndef only_set\n  r = Resp.new\n  r.etag = \"x\"\nend\n",
    )];
    check_lines(&src, "a.rb:only_set", &["a.rb:Resp:1", "a.rb:Resp.etag=:6"]);
    let src = [
        (
            "lib/m.rb",
            "module M\n  module Utils\n    extend self\n    def titleize(s); s; end\n  end\n\n  class Filter\n    def smartify(s); s; end\n  end\nend\n",
        ),
        (
            "test/helper.rb",
            "require_relative \"../lib/m\"\ninclude M\n\nmodule Helpers\n  def make_app; M::Filter.new; end\nend\n",
        ),
        (
            "test/t.rb",
            "require_relative \"helper\"\n\nclass T\n  def make\n    M::Filter.new.tap { |f| f }\n  end\n\n  def a\n    Utils.titleize(\"x\")\n  end\n\n  def b\n    make.smartify(\"y\")\n  end\n\n  def c\n    f = M::Filter.new\n    f.freeze.smartify(\"z\")\n  end\nend\n\ndescribe \"x\" do\n  include Helpers\n  it \"y\" do\n    make_app.smartify(\"q\")\n  end\nend\n",
        ),
    ];
    check_lines(&src, "test/t.rb:T.a", &["lib/m.rb:Utils.titleize:4"]);
    let src = [
        (
            "a/b/Base.scala",
            "package a.b\n\ntrait Base {\n  def helper(): Unit = {}\n}\n\nobject Outcome {\n  final case class Errored(e: String)\n  def build(): Unit = {}\n}\n\ntrait Low {\n  import Outcome.{Errored}\n  import Outcome._\n  def raise(): Unit = {\n    Errored(\"x\")\n    build()\n  }\n}\n",
        ),
        (
            "a/b/c/Suite.scala",
            "package a\npackage b\npackage c\n\nclass Suite extends Base {\n  def run(): Unit = {\n    helper()\n  }\n}\n",
        ),
    ];
    check_lines(
        &src,
        "a/b/c/Suite.scala:Suite.run",
        &["a/b/Base.scala:Base.helper:4"],
    );
    check_lines(
        &src,
        "a/b/Base.scala:Low.raise",
        &[
            "a/b/Base.scala:Outcome.Errored:8",
            "a/b/Base.scala:Outcome.build:9",
        ],
    );
}

/// 매개변수로 넘기거나 다른 이름에 옮겨 담은 함수, 함수처럼 부르는 객체를 부르면 그 함수다.
#[test]
fn functions_travel_as_values() {
    let src = [(
        "a.c",
        "void work(void) {}\nvoid run(void (*work)(void)) { work(); }\nvoid real(void) {}\nint main(void) { run(real); }\n",
    )];
    check_lines(&src, "a.c:run", &["a.c:real:3"]);
    // 이름만 적어 넘긴 것도 람다로 감싸 넘긴 것과 같이 넘긴 쪽에서도 잇는다.
    check_lines(&src, "a.c:main", &["a.c:real:3", "a.c:run:2"]);
    let src = [
        ("a.lua", "local M = {}\nfunction M.go() end\nreturn M\n"),
        (
            "b.lua",
            "local A = require(\"a\")\nlocal B = {}\nB.fire = A.go\nreturn B\n",
        ),
        ("main.lua", "local B = require(\"b\")\nB.fire()\n"),
    ];
    check_lines(&src, "main.lua:", &["a.lua:M.go:2"]);
    let src = [(
        "a.lua",
        "local M = {}\nfunction M.go() end\nlocal fn = M.go\nfn()\n",
    )];
    check_lines(&src, "a.lua:", &["a.lua:M.go:2"]);
    let src = [(
        "a.swift",
        "struct S {\n func callAsFunction() {} }\nfunc run(s: S) { s() }\n",
    )];
    check_lines(&src, "a.swift:run", &["a.swift:S.callAsFunction:2"]);
    let src = [
        (
            "a.sol",
            "type T is uint256;\nusing L for T global;\nlibrary L { function fire(T x) internal pure {} }\n",
        ),
        (
            "b.sol",
            "import {T} from \"./a.sol\";\ncontract A { function test(T x) external pure { x.fire(); } }\n",
        ),
    ];
    check_lines(&src, "b.sol:A.test", &["a.sol:L.fire:3"]);
}

/// 앞에 붙은 것을 모르면 무엇에나 맞는 확장 함수도 확인된 관계가 아니다.
#[test]
fn an_unknown_receiver_is_never_certain() {
    let src = [(
        "Ext.cs",
        "namespace App;\npublic interface ISpecial {}\npublic static class Ext {\n    public static void DoWork<T>(this T x) where T : ISpecial {}\n}\npublic class Other { public void DoWork() {} }\npublic class Demo {\n    public void Run(dynamic x) { x.DoWork(); }\n}\n",
    )];
    check_certain(&src, "Ext.cs:Demo.Run", &[]);
    let src = [
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        (
            "src/lib.rs",
            "pub trait MyTrait { fn do_it(&self) {} }\nimpl<T: Clone> MyTrait for T {}\npub struct Plain;\nimpl Plain { pub fn do_it(&self) {} }\npub fn run<U>(x: U) { x.do_it(); }\n",
        ),
    ];
    check_certain(&src, "src/lib.rs:run", &[]);
    let src = [(
        "A.sol",
        "library Math { function plus_it(uint256 a, uint256 b) internal pure returns (uint256) { return a + b; } }\ncontract C {\n  using Math for uint256;\n  function run() public { unknownVar.plus_it(1); }\n}\n",
    )];
    check_certain(&src, "A.sol:C.run", &[]);
}
