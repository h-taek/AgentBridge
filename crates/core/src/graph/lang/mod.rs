//! 언어 표와 파일 하나에서 정의·호출·import 뽑기(spec/03 3.11절).
//!
//! 언어 하나는 문법, `queries/*.scm`의 규칙, import를 읽고 파일로 푸는 방식(`Imports`)이다. 규칙의 캡처 이름:
//! - `@def.<종류>`와 `@name`: 정의와 그 이름. `@parent`: 정의를 담은 타입이 구문 밖에 있을 때 그 이름(Go 리시버, C++ `A::f`)
//! - `@scope`와 `@name`: 정의는 아니지만 안의 함수를 담는 곳(Rust `impl`, Swift `extension`)
//! - `@ext`: 이 정의(타입이면 그 안의 메서드)는 남의 타입에 덧붙인 것이다(확장 함수, Rust 트레이트)
//! - `@call`과 `@recv`: 부른 이름과 그 앞(`x.f()`의 `x`). `@call.self`는 앞이 자기 자신, `@call.token`은 Rust 매크로 인자 안
//! - `@extends`: 상속·구현한 이름. `@import`, `@package`
//! - 값의 흐름: `@var`(선언)·`@assign`(대입)·`@param`·`@field`와 그 `@type`·`@value`, `@returns`(적힌 반환 타입), `@ret`(돌려준 값)

mod flow;
mod imports;
pub mod resolve;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, OnceLock};

use regex::Regex;
use serde::{Deserialize, Serialize};
use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator};

/// import를 읽고 파일로 푸는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Imports {
    Js,
    Python,
    Rust,
    Go,
    /// Java·Kotlin·Scala·C#·PHP: 패키지(이름공간) 이름으로 찾는다.
    Package,
    Swift,
    /// C·C++·Objective-C.
    Include,
    Ruby,
    Lua,
    Dart,
    /// R·Solidity: 파일 경로.
    Path,
}

pub struct Lang {
    /// 색인에 적는 이름. 이름이 같으면 서로 부를 수 있는 언어로 본다(`family`).
    pub name: &'static str,
    /// 이름만으로 이을 때 같은 언어로 치는 묶음.
    pub family: &'static str,
    pub imports: Imports,
    language: fn() -> Language,
    queries: &'static [&'static str],
    query: OnceLock<Query>,
}

impl Lang {
    fn query(&self) -> &Query {
        self.query.get_or_init(|| {
            Query::new(&(self.language)(), &self.queries.concat())
                .unwrap_or_else(|e| panic!("{} 규칙: {e}", self.name))
        })
    }
}

macro_rules! q {
    ($($f:literal),+) => { &[$(include_str!(concat!("queries/", $f, ".scm"))),+] };
}

macro_rules! langs {
    ($($id:ident: $name:literal, $family:literal, $imports:ident, $language:expr, [$($f:literal),+];)+) => {
        $(static $id: Lang = Lang {
            name: $name,
            family: $family,
            imports: Imports::$imports,
            language: || $language.into(),
            queries: q!($($f),+),
            query: OnceLock::new(),
        };)+
    };
}

langs! {
    TYPESCRIPT: "typescript", "js", Js, tree_sitter_typescript::LANGUAGE_TYPESCRIPT, ["javascript", "typescript"];
    TSX: "tsx", "js", Js, tree_sitter_typescript::LANGUAGE_TSX, ["javascript", "typescript", "jsx"];
    JAVASCRIPT: "javascript", "js", Js, tree_sitter_javascript::LANGUAGE, ["javascript", "js_only", "jsx"];
    PYTHON: "python", "python", Python, tree_sitter_python::LANGUAGE, ["python"];
    RUST: "rust", "rust", Rust, tree_sitter_rust::LANGUAGE, ["rust"];
    GO: "go", "go", Go, tree_sitter_go::LANGUAGE, ["go"];
    JAVA: "java", "jvm", Package, tree_sitter_java::LANGUAGE, ["java"];
    KOTLIN: "kotlin", "jvm", Package, tree_sitter_kotlin_ng::LANGUAGE, ["kotlin"];
    SCALA: "scala", "jvm", Package, tree_sitter_scala::LANGUAGE, ["scala"];
    SWIFT: "swift", "apple", Swift, tree_sitter_swift::LANGUAGE, ["swift"];
    C: "c", "c", Include, tree_sitter_c::LANGUAGE, ["c"];
    CPP: "cpp", "c", Include, tree_sitter_cpp::LANGUAGE, ["c", "cpp"];
    OBJC: "objc", "c", Include, tree_sitter_objc::LANGUAGE, ["c", "objc"];
    CSHARP: "csharp", "csharp", Package, tree_sitter_c_sharp::LANGUAGE, ["csharp"];
    PHP: "php", "php", Package, tree_sitter_php::LANGUAGE_PHP, ["php"];
    RUBY: "ruby", "ruby", Ruby, tree_sitter_ruby::LANGUAGE, ["ruby"];
    DART: "dart", "dart", Dart, tree_sitter_dart::LANGUAGE, ["dart"];
    LUA: "lua", "lua", Lua, tree_sitter_lua::LANGUAGE, ["lua"];
    R: "r", "r", Path, tree_sitter_r::LANGUAGE, ["r"];
    SOLIDITY: "solidity", "solidity", Path, tree_sitter_solidity::LANGUAGE, ["solidity"];
}

static BY_EXT: LazyLock<HashMap<&'static str, &'static Lang>> = LazyLock::new(|| {
    let table: &[(&'static Lang, &[&'static str])] = &[
        (&TYPESCRIPT, &["ts", "mts", "cts"]),
        (&TSX, &["tsx"]),
        (&JAVASCRIPT, &["js", "jsx", "mjs", "cjs"]),
        (&PYTHON, &["py", "pyi"]),
        (&RUST, &["rs"]),
        (&GO, &["go"]),
        (&JAVA, &["java"]),
        (&KOTLIN, &["kt", "kts"]),
        (&SCALA, &["scala", "sc"]),
        (&SWIFT, &["swift"]),
        (&C, &["c", "h"]),
        (&CPP, &["cpp", "cc", "cxx", "hpp", "hh", "hxx"]),
        (&OBJC, &["m", "mm"]),
        (&CSHARP, &["cs"]),
        (&PHP, &["php"]),
        (&RUBY, &["rb", "rake"]),
        (&DART, &["dart"]),
        (&LUA, &["lua"]),
        (&R, &["r", "R"]),
        (&SOLIDITY, &["sol"]),
    ];
    table
        .iter()
        .flat_map(|(l, exts)| exts.iter().map(move |e| (*e, *l)))
        .collect()
});

/// 구문은 읽지 않고 점으로만 넣는 언어의 확장자(spec/02 4.16절).
const PLAIN_EXTS: &[(&str, &str)] = &[
    ("vue", "vue"),
    ("svelte", "svelte"),
    ("astro", "astro"),
    ("sh", "shell"),
    ("bash", "shell"),
    ("zsh", "shell"),
    ("tf", "terraform"),
    ("nix", "nix"),
    ("erl", "erlang"),
    ("hrl", "erlang"),
    ("cob", "cobol"),
    ("cbl", "cobol"),
    ("pas", "pascal"),
    ("vb", "vbnet"),
];

/// 색인에 넣을 파일의 종류.
pub enum Source {
    Parsed(&'static Lang),
    Plain(&'static str),
}

/// 확장자로 언어를 고른다. 소스 파일이 아니면 `None`.
pub fn source_of(path: &str) -> Option<Source> {
    let ext = path.rsplit('/').next()?.rsplit_once('.')?.1;
    if let Some(l) = BY_EXT.get(ext) {
        return Some(Source::Parsed(l));
    }
    PLAIN_EXTS
        .iter()
        .find(|(e, _)| *e == ext)
        .map(|(_, n)| Source::Plain(n))
}

/// `.h`는 세 언어가 함께 쓴다. 내용으로 가른다.
fn refine<'a>(lang: &'a Lang, path: &str, src: &str) -> &'a Lang {
    if !path.ends_with(".h") {
        return lang;
    }
    let starts = |words: &[&str]| {
        src.lines()
            .any(|l| words.iter().any(|w| l.trim_start().starts_with(w)))
    };
    if starts(&["@interface", "@protocol", "@import"]) {
        &OBJC
    } else if starts(&["class ", "namespace ", "template", "public:", "private:"]) {
        &CPP
    } else {
        lang
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DefKind {
    Function,
    Method,
    Class,
    Struct,
    Enum,
    Interface,
    Type,
    Macro,
}

impl DefKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DefKind::Function => "function",
            DefKind::Method => "method",
            DefKind::Class => "class",
            DefKind::Struct => "struct",
            DefKind::Enum => "enum",
            DefKind::Interface => "interface",
            DefKind::Type => "type",
            DefKind::Macro => "macro",
        }
    }

    fn parse(s: &str) -> Option<DefKind> {
        Some(match s {
            "function" => DefKind::Function,
            "method" => DefKind::Method,
            "class" => DefKind::Class,
            "struct" => DefKind::Struct,
            "enum" => DefKind::Enum,
            "interface" => DefKind::Interface,
            "type" => DefKind::Type,
            "macro" => DefKind::Macro,
            _ => return None,
        })
    }

    /// 타입인가(메서드를 담는가).
    pub fn holds_methods(self) -> bool {
        !matches!(self, DefKind::Function | DefKind::Method | DefKind::Macro)
    }
}

/// 값 하나. 무엇인지 모르면 `Unknown`이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Expr {
    Unknown,
    /// 언어에 원래 있는 타입의 값(글자·수·목록 리터럴 등).
    Builtin,
    /// 타입 이름을 아는 값.
    Type(String),
    /// 이 파일 안에서 선언을 찾지 못한 이름이나 경로(`util`, `a::b`, `self.store`).
    Path(String),
    /// 지역 변수나 매개변수(`Extracted::slots`의 순번)와 그 뒤에 이은 필드(`b.store`의 `store`).
    Slot(usize, String),
    /// 호출의 결과(`Extracted::refs`의 순번).
    Call(usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Def {
    pub kind: DefKind,
    pub name: String,
    /// 담은 타입의 이름(메서드) 또는 감싼 함수의 이름.
    pub parent: Option<String>,
    /// 1부터.
    pub line: usize,
    pub end_line: usize,
    /// 남의 타입에 덧붙인 것이라, 앞에 붙은 것이 우리 타입이 아니어도 부를 수 있다.
    pub ext: bool,
    /// 매개변수마다 `Extracted::slots`의 순번. 자기 자신(`self`)은 뺀다.
    pub params: Vec<usize>,
    /// 적힌 반환 타입.
    pub returns: Option<String>,
    /// 돌려준 값들.
    pub ret: Vec<Expr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefKind {
    Call,
    Extends,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Arg {
    /// 이름을 붙여 넘긴 인자의 이름.
    pub name: Option<String>,
    pub value: Expr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ref {
    pub kind: RefKind,
    pub name: String,
    /// 이름 앞에 적힌 것(`x.f()`의 `x`). 없으면 `None`. 자기 자신(`self`·`this`)은 언어와 상관없이 `Path("self")`다.
    pub recv: Option<Expr>,
    pub args: Vec<Arg>,
    /// 지역 변수에 든 함수를 부른 것인가.
    pub local: bool,
    /// 이 이름을 쓴 정의(`Extracted::defs`의 순번). 파일 맨 바깥이면 `None`.
    pub from: Option<usize>,
    /// 이 이름을 쓴 곳을 담은 타입의 이름.
    pub within: Option<String>,
    pub line: usize,
}

/// 지역 변수나 매개변수 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub name: String,
    pub ty: Option<String>,
    pub values: Vec<Expr>,
    /// 이 변수를 담은 타입의 이름. 값 안의 `self`를 풀 때 쓴다.
    pub within: Option<String>,
}

/// 타입의 필드 하나. 파일 맨 바깥의 변수면 `container`가 비어 있다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub container: String,
    pub name: String,
    pub ty: Option<String>,
    pub value: Expr,
}

/// import 하나가 들여온 이름 하나. 전부 들여오면(`*`, `#include`) `local`이 없다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    /// 소스에 적힌 경로. 이름까지 경로에 드는 언어(Python·Rust·패키지 언어)는 이름까지 붙인 것이다.
    pub path: String,
    /// 이 파일에서 부르는 이름.
    pub local: Option<String>,
    /// 가져온 쪽에서의 이름. 경로에 이미 들었거나 모듈 전체면 `None`.
    pub item: Option<String>,
    pub line: usize,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extracted {
    pub defs: Vec<Def>,
    pub refs: Vec<Ref>,
    pub slots: Vec<Slot>,
    pub fields: Vec<Field>,
    pub imports: Vec<Import>,
    /// 패키지·이름공간. 구분은 `.`으로 맞춘다.
    pub package: Option<String>,
}

/// 규칙 하나가 맞은 정의나 `@scope`.
struct Found<'t> {
    pattern: usize,
    node: Node<'t>,
    name: Node<'t>,
    kind: Option<DefKind>,
    parent: Option<String>,
    ext: Option<Node<'t>>,
}

struct Region<'t> {
    node: Node<'t>,
    name: String,
    /// 정의면 `defs`의 순번, `@scope`면 `None`.
    def: Option<usize>,
    holds_methods: bool,
    parent: Option<String>,
    ext: bool,
}

/// 이름 앞에 적힌 것의 구문. 변수를 푼 뒤에 `Expr`로 바꾼다.
#[derive(Clone, Copy)]
enum Recv<'t> {
    SelfRef,
    Node(Node<'t>),
    Token(Node<'t>),
}

/// 파일 하나를 분석한다. 구문이 깨진 곳은 건너뛰고 읽히는 데까지 뽑는다.
pub fn extract(lang: &Lang, path: &str, src: &str) -> Extracted {
    let lang = refine(lang, path, src);
    let src = &*if lang.imports == Imports::Include {
        without_macros(src)
    } else {
        src.into()
    };
    let mut parser = Parser::new();
    parser
        .set_language(&(lang.language)())
        .expect("문법 버전이 맞다");
    let Some(tree) = parser.parse(src, None) else {
        return Extracted::default();
    };
    let query = lang.query();
    let names = query.capture_names();
    let bytes = src.as_bytes();
    let text = |n: Node| n.utf8_text(bytes).unwrap_or_default();

    // 같은 자리에 규칙이 여럿 맞으면 앞에 적은 규칙이 이긴다(정의), 앞이 적힌 쪽이 이긴다(호출).
    let mut regions: BTreeMap<usize, Found> = BTreeMap::new();
    let mut calls: BTreeMap<usize, (Node, Option<Recv>)> = BTreeMap::new();
    let mut extends: BTreeMap<usize, Node> = BTreeMap::new();
    let mut import_nodes: BTreeMap<usize, Node> = BTreeMap::new();
    let mut flow = flow::Captured::default();
    let mut out = Extracted::default();

    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), bytes);
    while let Some(m) = matches.next() {
        let (mut name, mut region, mut parent, mut recv) = (None, None, None, None);
        let mut ext = None;
        for c in m.captures() {
            let n = c.node;
            match names[c.index as usize] {
                "name" => name = Some(n),
                "parent" => parent = Some(last_segment(text(n))),
                "recv" => recv = Some(Recv::Node(n)),
                "scope" => region = Some((n, None)),
                "ext" => ext = Some(n),
                other => {
                    if let Some(k) = other.strip_prefix("def.").and_then(DefKind::parse) {
                        region = Some((n, Some(k)));
                    }
                }
            }
        }
        if let (Some(name), Some((node, kind))) = (name, region) {
            let e = Found {
                pattern: m.pattern_index,
                node,
                name,
                kind,
                parent,
                ext,
            };
            match regions.get(&name.start_byte()) {
                Some(old) if old.pattern <= e.pattern => {}
                _ => {
                    regions.insert(name.start_byte(), e);
                }
            }
        }
        flow.take(
            m.captures()
                .iter()
                .map(|c| (names[c.index as usize], c.node)),
        );
        for c in m.captures() {
            let n = c.node;
            match names[c.index as usize] {
                cap @ ("call" | "call.self" | "call.token") => {
                    let recv = match cap {
                        "call.self" => Some(Recv::SelfRef),
                        "call.token" => n
                            .prev_sibling()
                            .filter(|s| matches!(s.kind(), "." | "::"))
                            .map(Recv::Token),
                        _ => recv,
                    };
                    let e = calls.entry(n.start_byte()).or_insert((n, None));
                    if e.1.is_none() || cap == "call" && recv.is_some() {
                        e.1 = recv;
                    }
                }
                "extends" => {
                    extends.insert(n.start_byte(), n);
                }
                "import" => {
                    import_nodes.insert(n.start_byte(), n);
                }
                "package" => {
                    let p = text(n).trim().trim_start_matches("package").trim();
                    out.package
                        .get_or_insert(p.trim_end_matches(';').replace('\\', "."));
                }
                _ => {}
            }
        }
    }

    // 바깥 것이 앞에 오게 세운다. 안쪽 정의가 담은 정의를 찾을 때 이미 있어야 한다.
    let mut found: Vec<_> = regions.into_values().collect();
    found.sort_by_key(|f| (f.node.start_byte(), std::cmp::Reverse(f.node.end_byte())));
    let mut areas: Vec<Region> = Vec::new();
    for Found {
        node,
        name: name_node,
        kind,
        parent,
        ext,
        ..
    } in found
    {
        let name = last_segment(text(name_node));
        if name.is_empty() {
            continue;
        }
        let Some(mut kind) = kind else {
            areas.push(Region {
                node,
                name,
                def: None,
                holds_methods: true,
                parent: None,
                ext: ext.is_some(),
            });
            continue;
        };
        let outer = enclosing(&areas, node, |_| true);
        if kind == DefKind::Function && (parent.is_some() || outer.is_some_and(|r| r.holds_methods))
        {
            kind = DefKind::Method;
        }
        let inherited = kind == DefKind::Method && outer.is_some_and(|r| r.ext);
        let parent = parent.or_else(|| outer.map(|r| r.name.clone()));
        areas.push(Region {
            node,
            name: name.clone(),
            def: Some(out.defs.len()),
            holds_methods: kind.holds_methods(),
            // Kotlin의 `fun T.f()` 안에서 `this`는 T다.
            parent: match ext.filter(|_| lang.name == "kotlin") {
                Some(t) => Some(last_segment(text(t))),
                None => parent.clone().filter(|_| kind == DefKind::Method),
            },
            ext: ext.is_some() && kind.holds_methods(),
        });
        out.defs.push(Def {
            kind,
            name,
            parent,
            line: name_node.start_position().row + 1,
            end_line: node.end_position().row + 1,
            ext: inherited || ext.is_some() && !kind.holds_methods(),
            params: Vec::new(),
            returns: None,
            ret: Vec::new(),
        });
    }

    for (n, _) in calls.values() {
        out.refs.push(Ref {
            kind: RefKind::Call,
            name: text(*n).to_owned(),
            recv: None,
            args: Vec::new(),
            local: false,
            from: enclosing(&areas, *n, |r| r.def.is_some()).and_then(|r| r.def),
            within: container(&areas, *n),
            line: n.start_position().row + 1,
        });
    }
    let recvs: Vec<_> = calls.into_values().collect();
    flow.resolve(bytes, &areas, &recvs, &mut out);

    for n in extends.into_values() {
        let from = enclosing(&areas, n, |_| true).and_then(|r| {
            // `impl T for S`: 이 파일에 있는 S의 정의에 건다.
            r.def.or_else(|| {
                out.defs
                    .iter()
                    .position(|d| d.name == r.name && d.kind.holds_methods())
            })
        });
        out.refs.push(Ref {
            kind: RefKind::Extends,
            name: last_segment(text(n)),
            // `ext.Base`의 `ext`
            recv: qualifier(text(n)).map(Expr::Path),
            args: Vec::new(),
            local: false,
            from,
            within: None,
            line: n.start_position().row + 1,
        });
    }
    for n in import_nodes.into_values() {
        imports::read(lang.imports, n, bytes, &mut out.imports);
    }
    out
}

/// C 계열에서 선언을 꾸미기만 하는 매크로를 같은 길이의 빈칸으로 지운다. 전처리를 하지 않으므로 남겨 두면
/// `class FOO_EXPORT Bar { … }`가 클래스로 읽히지 않는다. 매크로 이름은 대문자로만 쓰는 관례를 따른다.
fn without_macros(src: &str) -> std::borrow::Cow<'_, str> {
    static MACROS: LazyLock<[Regex; 4]> = LazyLock::new(|| {
        [
            // `class FOO_EXPORT Bar`
            r"\b(?:class|struct|union|enum)\s+([A-Z][A-Z0-9_]*_[A-Z0-9_]*(?:\([^()\n]*\))?)\s+[A-Za-z_]\w*\s*(?:final\s*)?[:{]",
            // 한 줄을 혼자 차지한 매크로
            r"(?m)^[ \t]*([A-Z][A-Z0-9_]{3,})[ \t]*$",
            // `FOO_API int f()`
            r"(?m)^[ \t]*((?:[A-Z][A-Z0-9]*_)*(?:EXPORTS?|API|EXTERN|PUBLIC|INLINE|DEPRECATED))[ \t]+[A-Za-z_]",
            // `typedef NS_ENUM(NSInteger, Kind) {` → `enum Kind {`
            r"(typedef\s+NS_(?:CLOSED_)?(?:ENUM|OPTIONS)\(\s*\w+\s*,)\s*\w+\s*(\))\s*\{",
        ]
        .map(|r| Regex::new(r).expect("정규식이 맞다"))
    });
    let mut out: Option<Vec<u8>> = None;
    for (i, re) in MACROS.iter().enumerate() {
        for c in re.captures_iter(src) {
            for m in c.iter().skip(1).flatten() {
                let buf = out.get_or_insert_with(|| src.as_bytes().to_vec());
                buf[m.range()]
                    .iter_mut()
                    .filter(|b| **b != b'\n')
                    .for_each(|b| *b = b' ');
                if i == 3 && m.len() > 4 {
                    buf[m.end() - 4..m.end()].copy_from_slice(b"enum");
                }
            }
        }
    }
    out.map_or(src.into(), |b| {
        String::from_utf8(b).map_or(src.into(), Into::into)
    })
}

/// 자리를 감싼 가장 안쪽 구역. 자기 자신은 빼고 찾는다.
fn enclosing<'a, 't>(
    areas: &'a [Region<'t>],
    n: Node,
    keep: impl Fn(&Region) -> bool,
) -> Option<&'a Region<'t>> {
    areas
        .iter()
        .filter(|r| {
            r.node.start_byte() <= n.start_byte()
                && n.end_byte() <= r.node.end_byte()
                && r.node.id() != n.id()
                && keep(r)
        })
        .min_by_key(|r| r.node.end_byte() - r.node.start_byte())
}

/// 자리를 담은 타입의 이름. 타입 밖에 적은 메서드(Go, C++ `A::f`)는 그 타입이다.
fn container(areas: &[Region], n: Node) -> Option<String> {
    let r = enclosing(areas, n, |r| r.holds_methods || r.parent.is_some())?;
    if r.holds_methods {
        Some(r.name.clone())
    } else {
        r.parent.clone()
    }
}

/// 이름 앞에 적힌 것(`a::b::C<T>` → `a::b`).
fn qualifier(s: &str) -> Option<String> {
    let s = s
        .trim()
        .trim_start_matches(['&', '*', '\\'])
        .split(['<', '(', '[', ' ', '\n'])
        .next()?;
    let end = s.len() - last_segment(s).len();
    let q = s[..end].trim_end_matches(['.', ':', '\\']);
    (!q.is_empty()).then(|| q.to_owned())
}

/// 이름만 남긴다: 형 인자를 떼고 마지막 마디를 고른다(`a::B<T>` → `B`).
fn last_segment(s: &str) -> String {
    let s = s.trim().trim_start_matches(['*', '&', '@']);
    let s = s.split(['<', '(', '[', ' ', '\n']).next().unwrap_or("");
    s.rsplit(['.', ':', '\\']).next().unwrap_or("").to_owned()
}
