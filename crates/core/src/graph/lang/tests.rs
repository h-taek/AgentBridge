use super::resolve::{Layout, lang_of};
use super::*;

/// 정의는 `종류 담은것.이름`, 쓴 이름은 `쓴정의 -> 앞|이름`(상속은 `=>`), import는 `경로 > 부르는이름 > 가져온이름`.
fn show(path: &str, src: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let x = extract(lang_of(path).unwrap(), path, src);
    let opt = |o: &Option<String>| o.clone().unwrap_or("-".into());
    let defs = x.defs.iter().map(|d| {
        let p = d
            .parent
            .as_ref()
            .map(|p| format!("{p}."))
            .unwrap_or_default();
        format!("{} {p}{}", d.kind.as_str(), d.name)
    });
    let refs = x.refs.iter().map(|r| {
        let from = r.from.map_or("-", |i| x.defs[i].name.as_str());
        let arrow = if r.kind == RefKind::Extends {
            "=>"
        } else {
            "->"
        };
        let recv = match &r.recv {
            None => String::new(),
            Some(_) if r.kind == RefKind::Extends => String::new(),
            Some(e) => format!("{}|", show_expr(&x, e)),
        };
        format!("{from} {arrow} {recv}{}", r.name)
    });
    let imports = x
        .imports
        .iter()
        .map(|i| format!("{} > {} > {}", i.path, opt(&i.local), opt(&i.item)));
    (defs.collect(), refs.collect(), imports.collect())
}

/// 변수는 이름으로, 호출의 결과는 `()`를 붙여, 이름이 아닌 식은 빈 글자로.
fn show_expr(x: &Extracted, e: &Expr) -> String {
    match e {
        Expr::Unknown => String::new(),
        Expr::Lit(_) => "(기본)".into(),
        Expr::Type(t) => format!("{t}{{}}"),
        Expr::Path(p) => p.trim_end_matches(':').to_owned(),
        Expr::Slot(i, rest) if rest.is_empty() => x.slots[*i].name.clone(),
        Expr::Slot(i, rest) => format!("{}.{rest}", x.slots[*i].name),
        Expr::Def(i, _) => x.defs[*i].name.clone(),
        Expr::Import(i, _) => x.imports[*i].path.clone(),
        Expr::Object(k) => k.clone(),
        Expr::Field(e, n) => format!("{}.{n}", show_expr(x, e)),
        Expr::Inner(e) | Expr::Failed(e) | Expr::Item(e) | Expr::Each(e) | Expr::Part(e, _) => {
            show_expr(x, e)
        }
        Expr::Either(all) | Expr::List(all) | Expr::Map(all) | Expr::Tuple(all) => all
            .iter()
            .map(|e| show_expr(x, e))
            .collect::<Vec<_>>()
            .join("|"),
        Expr::Receiver(all) => all
            .iter()
            .map(|i| format!("{}{{}}", x.refs[*i].name))
            .collect(),
        Expr::Handed(c, ..) | Expr::Wanted(c, _) => format!("{}{{}}", x.refs[*c].name),
        Expr::TypeOf(e) => show_expr(x, e),
        Expr::Taken(t, _) => format!("{t}{{}}"),
        Expr::Call(i) => format!("{}()", x.refs[*i].name),
    }
}

#[track_caller]
fn check(path: &str, src: &str, defs: &[&str], refs: &[&str], imports: &[&str]) {
    let (d, r, i) = show(path, src);
    assert_eq!(d, defs, "{path} 정의");
    assert_eq!(r, refs, "{path} 호출");
    assert_eq!(i, imports, "{path} import");
}

#[test]
fn typescript() {
    check(
        "a.tsx",
        r#"
import Def, { helper as h } from './util';
import * as ns from "./ns";
export { z as y } from "./zed";
export * from './all';
const lazy = import('./lazy');
interface Shape { area(): number }
class Box extends Base implements Shape { area() { return h(1) + this.size() + a.b.c(); } }
const run = () => new Box();
function view() { return <Panel><div/></Panel>; }
"#,
        &[
            "interface Shape",
            "method Shape.area",
            "class Box",
            "method Box.area",
            "function run",
            "function view",
        ],
        &[
            "area -> h",
            "area -> self|size",
            "area -> a.b|c",
            "run -> Box",
            "view -> Panel",
            "Box => Base",
            "Box => Shape",
        ],
        &[
            "./util > Def > default",
            "./util > h > helper",
            "./ns > ns > -",
            "./zed > y > z",
            "./all > - > -",
            "./lazy > lazy > -",
        ],
    );
}

#[test]
fn javascript() {
    check(
        "a.js",
        "const u = require('./util');\nclass A extends B { go() { u.work(); } }\nmodule.exports.f = function () { go(); };\n",
        &["class A", "method A.go", "function f"],
        &["- -> require", "go -> u|work", "f -> go", "A => B"],
        &["./util > u > -"],
    );
}

#[test]
fn python() {
    check(
        "a.py",
        "import os.path as p, pkg.mod\nfrom . import sib\nfrom .util import helper as h, other\nfrom ..up import *\nclass A(Base, m.Mix):\n    def go(self):\n        def inner(): pass\n        return h(self.x(), m.f())\n",
        &["class A", "method A.go", "function go.inner"],
        &[
            "go -> h",
            "go -> self|x",
            "go -> m|f",
            "A => Base",
            "A => Mix",
        ],
        &[
            "os.path > p > -",
            "pkg.mod > pkg.mod > -",
            ".sib > sib > -",
            ".util.helper > h > -",
            ".util.other > other > -",
            "..up > - > -",
        ],
    );
}

#[test]
fn rust() {
    check(
        "a.rs",
        r#"
use crate::util::{self, helper, deep::Other as O};
mod child;
trait T { fn sig(&self); }
struct S<X>(X);
impl<X> T for S<X> { fn sig(&self) { util::work(); self.go(); make::<u8>(); x.y().z(); assert!(a::b::check(1), "{}", k.get()); } }
mod tests { use super::*; }
"#,
        &["interface T", "method T.sig", "struct S", "method S.sig"],
        &[
            "sig -> util|work",
            "sig -> self|go",
            "sig -> make",
            "sig -> x|y",
            "sig -> y()|z",
            "sig -> a::b|check",
            "sig -> k|get",
            "sig -> assert",
            "S => T",
        ],
        &[
            "crate::util > util > -",
            "crate::util::helper > helper > -",
            "crate::util::deep::Other > O > -",
            "self::child > child > -",
            "self > - > -",
        ],
    );
}

#[test]
fn go() {
    check(
        "a.go",
        "package main\nimport (\n\t\"fmt\"\n\tu \"example.com/m/util\"\n)\ntype S struct{ Base }\ntype I interface{}\nfunc (s *S) Go() { u.Work(); helper() }\nfunc top() {}\n",
        &["struct S", "interface I", "method S.Go", "function top"],
        &["Go -> u|Work", "Go -> helper", "S => Base"],
        &["fmt > fmt > -", "example.com/m/util > u > -"],
    );
}

#[test]
fn java() {
    check(
        "a.java",
        "package a.b;\nimport a.c.Util;\nimport static a.c.Tool.run;\nimport a.d.*;\nclass A extends B<X> implements C { A() { } void go() { Util.work(); run(); new B<X>(); } }\nenum E { X }\ninterface I extends C {}\n",
        &[
            "class A",
            "method A.A",
            "method A.go",
            "enum E",
            "interface I",
        ],
        &[
            "go -> Util|work",
            "go -> run",
            "go -> B",
            "A => B",
            "A => C",
            "I => C",
        ],
        &[
            "a.c.Util > Util > -",
            "a.c.Tool.run > run > -",
            "a.d > - > -",
        ],
    );
    let x = extract(lang_of("a.java").unwrap(), "a.java", "package a.b;\n");
    assert_eq!(x.package.as_deref(), Some("a.b"));
}

#[test]
fn kotlin() {
    check(
        "a.kt",
        "package a.b\nimport a.c.helper as h\nimport a.d.*\nclass A(val x: Int) : B(), C {\n  fun go() {\n    h(1)\n    x.work()\n  }\n}\nobject O {\n}\nfun top() = A(1)\n",
        &["class A", "method A.go", "class O", "function top"],
        &["go -> h", "go -> x|work", "top -> A", "A => B", "A => C"],
        &["a.c.helper > h > -", "a.d > - > -"],
    );
}

#[test]
fn swift() {
    check(
        "a.swift",
        "import Core\nclass A: B, C {\n  init() {}\n  func go() {\n    helper(1)\n    self.work()\n  }\n}\nstruct S {}\nprotocol P {\n  func q()\n}\nextension A {\n  func ext() {}\n}\nfunc top() { A() }\n",
        &[
            "class A",
            "method A.init",
            "method A.go",
            "struct S",
            "interface P",
            "method P.q",
            "method A.ext",
            "function top",
        ],
        &[
            "go -> helper",
            "go -> self|work",
            "top -> A",
            "A => B",
            "A => C",
        ],
        &["Core > - > -"],
    );
}

#[test]
fn c_counts_only_definitions_with_a_body() {
    check(
        "a.c",
        "#include \"util.h\"\n#include <stdio.h>\nint proto(int a);\nstruct S { int a; };\ntypedef struct { int b; } T;\nstatic int *go(int a) { helper(a); s->work(); return 0; }\n#define M(x) x\n",
        &["struct S", "type T", "function go", "macro M"],
        &["go -> helper", "go -> s|work"],
        &["util.h > - > -", "stdio.h > - > -"],
    );
}

#[test]
fn cpp() {
    let src = "#include \"util.h\"\nnamespace n {\nclass A : public B {\npublic:\n  void in() { helper(); }\n  int decl();\n};\nint A::decl() { x.work(); n::free(); p->q<int>(); return 0; }\nint& ref() { return *new int; }\n}\n";
    let defs = ["class A", "method A.in", "method A.decl", "function ref"];
    let refs = [
        "in -> helper",
        "decl -> x|work",
        "decl -> n|free",
        "decl -> p|q",
        "A => B",
    ];
    check("a.cpp", src, &defs, &refs, &["util.h > - > -"]);
    // `.h`도 내용이 C++이면 C++로 읽는다.
    check("a.h", src, &defs, &refs, &["util.h > - > -"]);
}

#[test]
fn objc() {
    check(
        "a.m",
        "#import \"Util.h\"\n@interface A : B <P>\n- (void)decl;\n@end\n@implementation A\n- (void)go:(int)a with:(int)b { [self work:1 other:2]; [Util run]; helper(); }\n@end\n@interface A (Extra)\n@end\nvoid top(void) { }\n",
        &["class A", "method A.go", "function top"],
        &[
            "go -> self|work",
            "go -> Util|run",
            "go -> helper",
            "A => B",
            "A => P",
        ],
        &["Util.h > - > -"],
    );
}

#[test]
fn csharp() {
    check(
        "a.cs",
        "using A.B;\nusing X = A.C;\nnamespace N.M;\nclass A : B, I { A() {} void Go() { Helper(); x.Work(); new B(); y?.Q(); Gen<int>(); } }\ninterface I {}\nstruct S {}\n",
        &[
            "class A",
            "method A.A",
            "method A.Go",
            "interface I",
            "struct S",
        ],
        &[
            "Go -> Helper",
            "Go -> x|Work",
            "Go -> B",
            "Go -> y|Q",
            "Go -> Gen",
            "A => B",
            "A => I",
        ],
        &["A.B > - > -", "A.C > X > -"],
    );
}

#[test]
fn php() {
    check(
        "a.php",
        "<?php\nnamespace A\\B;\nuse A\\C\\Util;\nuse A\\D\\{E, F as G};\nuse function A\\f;\nrequire_once 'inc/x.php';\ninclude __DIR__ . '/y.php';\nclass A extends B implements I { function go() { helper(); $this->work(); Util::st(); new Util(); } }\nfunction top() {}\n",
        &["class A", "method A.go", "function top"],
        &[
            "go -> helper",
            "go -> self|work",
            "go -> Util|st",
            "go -> Util",
            "A => B",
            "A => I",
        ],
        &[
            "A.C.Util > Util > -",
            "A.D.E > E > -",
            "A.D.F > G > -",
            "A.f > f > -",
            "./inc/x.php > - > -",
            "./y.php > - > -",
        ],
    );
}

#[test]
fn ruby() {
    check(
        "a.rb",
        "require_relative 'util'\nrequire 'lib/x'\nmodule M\n  class A < B\n    include C\n    def go\n      helper\n      x.run\n      Util.new\n    end\n    def self.cls; end\n  end\nend\n",
        &["class M", "class M.A", "method A.go", "method A.cls"],
        &[
            "- -> require_relative",
            "- -> require",
            "A -> include",
            "go -> helper",
            "go -> x",
            "go -> x()|run",
            "go -> Util",
            "go -> Util|new",
            "A => B",
            "A => C",
        ],
        &["./util > - > -", "lib/x > - > -"],
    );
}

#[test]
fn scala() {
    check(
        "a.scala",
        "package a.b\nimport a.c.{Util, X => Y}\nimport a.d._\nclass A(x: Int) extends B with C { def go() = { helper(1); x.work(); new B() } }\nobject O\ntrait T\n",
        &["class A", "method A.go", "class O", "interface T"],
        &[
            "go -> helper",
            "go -> x|work",
            "go -> B",
            "A => B",
            "A => C",
        ],
        &["a.c.Util > Util > -", "a.c.X > Y > -", "a.d > - > -"],
    );
}

#[test]
fn dart() {
    check(
        "a.dart",
        "import 'package:app/util.dart' as u;\nexport 'y.dart';\npart 'z.dart';\nclass A extends B with M implements I { A(); void go() { helper(1); this.work(); u.top(); } }\nvoid top() { A(); }\n",
        &["class A", "method A.go", "function top"],
        &[
            "go -> helper",
            "go -> self|work",
            "go -> u|top",
            "top -> A",
            "A => B",
            "A => M",
            "A => I",
        ],
        &[
            "package:app/util.dart > u > -",
            "y.dart > - > -",
            "z.dart > - > -",
        ],
    );
}

#[test]
fn lua() {
    check(
        "a.lua",
        "local u = require(\"pkg.util\")\nlocal function go() u.work(); helper() end\nfunction M.f() end\nfunction M:m() self:go() end\n",
        &["function go", "method M.f", "method M.m"],
        &[
            "- -> require",
            "go -> u|work",
            "go -> helper",
            "m -> self|go",
        ],
        &["pkg.util > u > -"],
    );
}

#[test]
fn r() {
    check(
        "a.R",
        "source(\"util.R\")\ngo <- function(x) { helper(x); pkg::work(x); a$run() }\ntop = function() 1\n",
        &["function go", "function top"],
        &[
            "- -> source",
            "go -> helper",
            "go -> pkg|work",
            "go -> a|run",
        ],
        &["util.R > - > -"],
    );
}

#[test]
fn solidity() {
    check(
        "a.sol",
        "import \"./Util.sol\";\nimport {A as Q} from \"../a.sol\";\nimport * as z from \"./z.sol\";\ncontract C is B { function go() public { helper(); u.work(); emit Ev(1); new X(); } event Ev(uint a); }\nlibrary L {}\n",
        &["class C", "method C.go", "type C.Ev", "class L"],
        &[
            "go -> helper",
            "go -> u|work",
            "go -> Ev",
            "go -> X",
            "C => B",
        ],
        &["./Util.sol > - > -", "../a.sol > Q > A", "./z.sol > z > -"],
    );
}

/// `import`를 푼 결과를 `파일,파일 :: 남은이름`으로. 못 풀면 `-`.
fn resolve(l: &Layout, from: &str, path: &str) -> String {
    let import = Import {
        path: path.into(),
        ..Import::default()
    };
    match l.resolve(lang_of(from).unwrap(), from, &import) {
        None => "-".into(),
        Some(t) if t.rest.is_empty() => t.files.join(","),
        Some(t) => format!("{} :: {}", t.files.join(","), t.rest.join(".")),
    }
}

fn layout(files: &[&str], manifests: &[(&str, &str)]) -> Layout {
    let own = |s: &&str| (*s).to_owned();
    let m: Vec<_> = manifests.iter().map(|(p, t)| (own(p), own(t))).collect();
    Layout::new(files.iter().map(own), &m, [])
}

#[test]
fn resolves_js_paths_aliases_and_local_packages() {
    let l = layout(
        &[
            "app/src/a.ts",
            "app/src/util.tsx",
            "app/src/dir/index.ts",
            "lib/ui/src/index.ts",
            "lib/ui/src/board.ts",
        ],
        &[
            (
                "app/tsconfig.json",
                "{ // 주석\n \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"], } } }",
            ),
            (
                "lib/ui/package.json",
                r#"{"name":"@x/ui","exports":{".":"./src/index.ts","./b":{"import":"./src/board.ts"}}}"#,
            ),
        ],
    );
    let r = |p| resolve(&l, "app/src/a.ts", p);
    assert_eq!(r("./util"), "app/src/util.tsx");
    assert_eq!(r("./util.js"), "app/src/util.tsx");
    assert_eq!(r("./dir"), "app/src/dir/index.ts");
    assert_eq!(r("@/util"), "app/src/util.tsx");
    assert_eq!(r("@x/ui"), "lib/ui/src/index.ts");
    assert_eq!(r("@x/ui/b"), "lib/ui/src/board.ts");
    assert_eq!(r("react"), "-");
}

#[test]
fn resolves_python_modules() {
    let l = layout(
        &[
            "src/pkg/__init__.py",
            "src/pkg/a.py",
            "src/pkg/sub/b.py",
            "tests/t.py",
        ],
        &[],
    );
    assert_eq!(
        resolve(&l, "src/pkg/sub/b.py", "..a.run"),
        "src/pkg/a.py :: run"
    );
    assert_eq!(
        resolve(&l, "src/pkg/a.py", ".name"),
        "src/pkg/__init__.py :: name"
    );
    assert_eq!(
        resolve(&l, "tests/t.py", "pkg.a.run"),
        "src/pkg/a.py :: run"
    );
    assert_eq!(resolve(&l, "tests/t.py", "os.path"), "-");
}

#[test]
fn resolves_rust_modules_and_workspace_crates() {
    let l = layout(
        &[
            "core/src/lib.rs",
            "core/src/util.rs",
            "core/src/m/mod.rs",
            "core/src/m/tests.rs",
            "core/tests/it.rs",
            "bin/src/main.rs",
        ],
        &[(
            "core/Cargo.toml",
            "[package]\nname = \"my-core\"\n[[bin]]\nname = \"other\"\n",
        )],
    );
    assert_eq!(
        resolve(&l, "core/src/m/mod.rs", "crate::util::Paths::new"),
        "core/src/util.rs :: Paths.new"
    );
    assert_eq!(
        resolve(&l, "core/src/m/tests.rs", "super"),
        "core/src/m/mod.rs"
    );
    assert_eq!(
        resolve(&l, "core/src/m/tests.rs", "super::super::util"),
        "core/src/util.rs"
    );
    assert_eq!(
        resolve(&l, "core/src/m/mod.rs", "self::tests"),
        "core/src/m/tests.rs"
    );
    assert_eq!(
        resolve(&l, "core/src/m/mod.rs", "tests::x"),
        "core/src/m/tests.rs :: x"
    );
    assert_eq!(resolve(&l, "core/tests/it.rs", "self"), "core/tests/it.rs");
    assert_eq!(
        resolve(&l, "bin/src/main.rs", "my_core::m::go"),
        "core/src/m/mod.rs :: go"
    );
    assert_eq!(resolve(&l, "bin/src/main.rs", "std::fs"), "-");
}

#[test]
fn resolves_by_folder_package_or_module() {
    let l = Layout::new(
        [
            "m/util/a.go",
            "m/util/a_test.go",
            "x/Util.java",
            "x/Main.java",
            "Sources/Core/c.swift",
            "Sources/App/a.swift",
        ]
        .map(str::to_owned),
        &[("m/go.mod".into(), "module example.com/m\n".into())],
        [
            ("x/Util.java".into(), "jvm", "a.c".into()),
            ("x/Main.java".into(), "jvm", "a.c".into()),
        ],
    );
    assert_eq!(
        resolve(&l, "m/main.go", "example.com/m/util"),
        "m/util/a.go"
    );
    assert_eq!(
        resolve(&l, "x/B.kt", "a.c.Util.run"),
        "x/Main.java,x/Util.java :: Util.run"
    );
    assert_eq!(resolve(&l, "x/B.kt", "java.util.List"), "-");
    assert_eq!(
        resolve(&l, "Sources/App/a.swift", "Core"),
        "Sources/Core/c.swift"
    );
    // import가 없어도 같은 패키지·모듈은 보인다.
    let implicit = |f: &str, p| l.implicit(lang_of(f).unwrap(), f, p);
    // Go의 시험 파일은 시험에서만 보인다.
    assert_eq!(implicit("m/util/a.go", None), ["m/util/a.go"]);
    assert_eq!(
        implicit("m/util/a_test.go", None),
        ["m/util/a.go", "m/util/a_test.go"]
    );
    assert_eq!(
        implicit("x/Main.java", Some("a.c")),
        ["x/Main.java", "x/Util.java"]
    );
    assert_eq!(
        implicit("Sources/App/a.swift", None),
        ["Sources/App/a.swift"]
    );
}

#[test]
fn resolves_file_paths() {
    let mut l = layout(
        &[
            "inc/util.h",
            "src/util.c",
            "src/main.c",
            "a/x.h",
            "b/x.h",
            "lib/foo/bar.rb",
            "lua/pkg/init.lua",
            "app/lib/u.dart",
            "s/a.sol",
        ],
        &[("app/pubspec.yaml", "name: app\n")],
    );
    // 헤더를 넣으면 그 헤더의 구현 파일도 함께 본다.
    l.headers
        .insert("src/util.c".into(), ["util.h".to_owned()].into());
    assert_eq!(resolve(&l, "src/main.c", "util.h"), "inc/util.h,src/util.c");
    assert_eq!(resolve(&l, "src/main.c", "x.h"), "-");
    assert_eq!(resolve(&l, "main.rb", "foo/bar"), "lib/foo/bar.rb");
    assert_eq!(resolve(&l, "lib/foo/z.rb", "./bar"), "lib/foo/bar.rb");
    assert_eq!(resolve(&l, "main.lua", "pkg"), "lua/pkg/init.lua");
    assert_eq!(
        resolve(&l, "app/lib/m.dart", "package:app/u.dart"),
        "app/lib/u.dart"
    );
    assert_eq!(resolve(&l, "s/t/b.sol", "../a.sol"), "s/a.sol");
    assert_eq!(resolve(&l, "s/b.sol", "../../a.sol"), "-");
}

/// 끝없이 이은 식 하나 때문에 파일 전체의 뽑기가 길이의 제곱으로 느려진다. 그 식만 건너뛴다.
#[test]
fn an_endless_expression_is_skipped() {
    let src = format!(
        "function f() {{ return a(){}; }}\nfunction g() {{ b(); }}\n",
        "\n    .c()".repeat(4000)
    );
    let x = extract(lang_of("a.js").unwrap(), "a.js", &src);
    let calls: Vec<&str> = x.refs.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(calls, ["b"]);
    assert_eq!(x.defs.len(), 2);
}

/// C++ 헤더에 `#ifdef __OBJC__`로 Objective-C를 조금 적었다고 Objective-C로 읽으면 메서드 정의가 호출이 된다.
#[test]
fn a_header_is_read_as_the_language_that_fits() {
    let lang = |src: &str| extract(lang_of("a.h").unwrap(), "a.h", src).lang;
    let cpp = "#ifdef __OBJC__\n#import <objc/runtime.h>\n@protocol Fixture\n@end\n#endif\n\
               namespace n {\nclass A {\npublic:\n  template <typename T> A& set(T v) { return *this; }\n};\n}\n";
    assert_eq!(lang(cpp), "cpp");
    assert_eq!(lang("#import \"b.h\"\nvoid f(void);\n"), "objc");
    let c = "#ifdef __cplusplus\nextern \"C\" {\n#endif\nint f(int class);\n#ifdef __cplusplus\n}\n#endif\n";
    assert_eq!(lang(c), "c");
}
