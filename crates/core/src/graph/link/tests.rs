use super::*;
use crate::graph::lang::extract;
use crate::graph::lang::resolve::{is_manifest, lang_of};

/// 관계를 `파일:이름 -> 파일:이름`으로. 추정이면 `?`를 붙인다. import는 뺀다.
fn edges(sources: &[(&str, &str)]) -> Vec<String> {
    let (manifests, code): (Vec<_>, Vec<_>) = sources.iter().partition(|(p, _)| is_manifest(p));
    let files: Vec<FileFacts> = code
        .iter()
        .map(|(p, s)| {
            let lang = lang_of(p).unwrap();
            FileFacts {
                path: (*p).into(),
                lang,
                facts: extract(lang, p, s),
            }
        })
        .collect();
    let manifests: Vec<_> = manifests
        .iter()
        .map(|(p, s)| ((*p).to_owned(), (*s).to_owned()))
        .collect();
    let name = |(f, d): (usize, Option<usize>)| {
        let def = d.map(|d| &files[f].facts.defs[d]);
        let parent = def
            .and_then(|d| d.parent.as_ref())
            .map(|p| format!("{p}."))
            .unwrap_or_default();
        format!("{}:{parent}{}", files[f].path, def.map_or("", |d| &d.name))
    };
    link(&files, &manifests)
        .into_iter()
        .filter(|e| e.kind != EdgeKind::Import)
        .map(|e| {
            format!(
                "{} -> {}{}",
                name(e.from),
                name(e.to),
                if e.certain { "" } else { "?" }
            )
        })
        .collect()
}

/// `caller`가 부르는 것만.
#[track_caller]
fn check(sources: &[(&str, &str)], caller: &str, want: &[&str]) {
    let all = edges(sources);
    let got: Vec<&str> = all
        .iter()
        .filter_map(|e| e.strip_prefix(caller)?.strip_prefix(" -> "))
        .collect();
    assert_eq!(got, want, "{caller}\n전체: {all:#?}");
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
        &["log.cpp:Log.push_back"],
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
    check(&src, "b.ts:go", &["a.ts:outer.act_now?"]);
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
        &["a/Bs.kt:Bs.encode_it"],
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
    check(&src, "src/run.rs:go", &["src/ext.rs:Ext.shorten"]);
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
        &["st.h:Status.fine", "it.h:Iter.next_it"],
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
        &["src/Ops.scala:exists"],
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
