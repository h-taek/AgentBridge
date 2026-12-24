//! 언어 표와 파일 하나에서 정의·호출·import 뽑기(spec/03 3.11절).
//!
//! 언어 하나는 문법, `queries/*.scm`의 규칙, import를 읽고 파일로 푸는 방식(`Imports`)이다. 규칙의 캡처 이름:
//! - `@def.<종류>`와 `@name`: 정의와 그 이름. `@parent`: 정의를 담은 타입이 구문 밖에 있을 때 그 이름(Go 리시버, C++ `A::f`)
//! - `@scope`와 `@name`: 정의는 아니지만 안의 함수를 담는 곳(Rust `impl`, Swift `extension`)
//! - `@call`과 `@recv`: 부른 이름과 그 앞(`x.f()`의 `x`). `@call.self`는 앞이 자기 자신, `@call.token`은 Rust 매크로 인자 안
//! - `@extends`: 상속·구현한 이름. `@import`, `@package`

mod imports;
pub mod resolve;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, OnceLock};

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
    JAVASCRIPT: "javascript", "js", Js, tree_sitter_javascript::LANGUAGE, ["javascript", "js_heritage", "jsx"];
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
            "class" => DefKind::Class,
            "struct" => DefKind::Struct,
            "enum" => DefKind::Enum,
            "interface" => DefKind::Interface,
            "type" => DefKind::Type,
            "macro" => DefKind::Macro,
            _ => return None,
        })
    }

    fn holds_methods(self) -> bool {
        !matches!(self, DefKind::Function | DefKind::Method | DefKind::Macro)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Def {
    pub kind: DefKind,
    pub name: String,
    /// 담은 타입의 이름(메서드) 또는 감싼 함수의 이름.
    pub parent: Option<String>,
    /// 1부터.
    pub line: usize,
    pub end_line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Call,
    Extends,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    pub kind: RefKind,
    pub name: String,
    /// 이름 앞에 적힌 것(`x.f()`의 `x`, `a::b::f()`의 `a::b`). 없으면 `None`, 이름만으로 된 것이 아니면 빈 글자.
    /// 자기 자신(`self`·`this`)은 언어와 상관없이 `self`다.
    pub recv: Option<String>,
    /// 이 이름을 쓴 정의(`Extracted::defs`의 순번). 파일 맨 바깥이면 `None`.
    pub from: Option<usize>,
    pub line: usize,
}

/// import 하나가 들여온 이름 하나. 전부 들여오면(`*`, `#include`) `local`이 없다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    /// 소스에 적힌 경로. 이름까지 경로에 드는 언어(Python·Rust·패키지 언어)는 이름까지 붙인 것이다.
    pub path: String,
    /// 이 파일에서 부르는 이름.
    pub local: Option<String>,
    /// 가져온 쪽에서의 이름. 경로에 이미 들었거나 모듈 전체면 `None`.
    pub item: Option<String>,
    pub line: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Extracted {
    pub defs: Vec<Def>,
    pub refs: Vec<Ref>,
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
}

struct Region<'t> {
    node: Node<'t>,
    name: String,
    /// 정의면 `defs`의 순번, `@scope`면 `None`.
    def: Option<usize>,
    holds_methods: bool,
}

/// 파일 하나를 분석한다. 구문이 깨진 곳은 건너뛰고 읽히는 데까지 뽑는다.
pub fn extract(lang: &Lang, path: &str, src: &str) -> Extracted {
    let lang = refine(lang, path, src);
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
    let mut calls: BTreeMap<usize, (Node, Option<String>)> = BTreeMap::new();
    let mut extends: BTreeMap<usize, Node> = BTreeMap::new();
    let mut import_nodes: BTreeMap<usize, Node> = BTreeMap::new();
    let mut out = Extracted::default();

    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), bytes);
    while let Some(m) = matches.next() {
        let (mut name, mut region, mut parent, mut recv) = (None, None, None, None);
        for c in m.captures() {
            let n = c.node;
            match names[c.index as usize] {
                "name" => name = Some(n),
                "parent" => parent = Some(last_segment(text(n))),
                "recv" => recv = Some(receiver(text(n))),
                "scope" => region = Some((n, None)),
                "call" | "call.self" | "call.token" | "extends" | "import" | "package" => {}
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
            };
            match regions.get(&name.start_byte()) {
                Some(old) if old.pattern <= e.pattern => {}
                _ => {
                    regions.insert(name.start_byte(), e);
                }
            }
        }
        for c in m.captures() {
            let n = c.node;
            match names[c.index as usize] {
                cap @ ("call" | "call.self" | "call.token") => {
                    let recv = match cap {
                        "call.self" => Some("self".to_owned()),
                        "call.token" => token_receiver(n, &text),
                        _ => recv.clone(),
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
            });
            continue;
        };
        let outer = enclosing(&areas, node, false);
        if kind == DefKind::Function && (parent.is_some() || outer.is_some_and(|r| r.holds_methods))
        {
            kind = DefKind::Method;
        }
        let parent = parent.or_else(|| outer.map(|r| r.name.clone()));
        areas.push(Region {
            node,
            name: name.clone(),
            def: Some(out.defs.len()),
            holds_methods: kind.holds_methods(),
        });
        out.defs.push(Def {
            kind,
            name,
            parent,
            line: name_node.start_position().row + 1,
            end_line: node.end_position().row + 1,
        });
    }

    for (n, recv) in calls.into_values() {
        out.refs.push(Ref {
            kind: RefKind::Call,
            name: text(n).to_owned(),
            recv,
            from: enclosing(&areas, n, true).and_then(|r| r.def),
            line: n.start_position().row + 1,
        });
    }
    for n in extends.into_values() {
        let raw = text(n);
        let from = enclosing(&areas, n, false).and_then(|r| {
            // `impl T for S`: 이 파일에 있는 S의 정의에 건다.
            r.def.or_else(|| {
                out.defs
                    .iter()
                    .position(|d| d.name == r.name && d.kind.holds_methods())
            })
        });
        out.refs.push(Ref {
            kind: RefKind::Extends,
            name: last_segment(raw),
            recv: None,
            from,
            line: n.start_position().row + 1,
        });
    }
    for n in import_nodes.into_values() {
        imports::read(lang.imports, n, bytes, &mut out.imports);
    }
    out
}

/// 자리를 감싼 가장 안쪽 구역. `defs_only`면 정의만 본다. 자기 자신은 빼고 찾는다.
fn enclosing<'a, 't>(areas: &'a [Region<'t>], n: Node, defs_only: bool) -> Option<&'a Region<'t>> {
    areas
        .iter()
        .filter(|r| !defs_only || r.def.is_some())
        .filter(|r| {
            r.node.start_byte() <= n.start_byte()
                && n.end_byte() <= r.node.end_byte()
                && r.node.id() != n.id()
        })
        .min_by_key(|r| r.node.end_byte() - r.node.start_byte())
}

/// 이름만 남긴다: 형 인자를 떼고 마지막 마디를 고른다(`a::B<T>` → `B`).
fn last_segment(s: &str) -> String {
    let s = s.trim().trim_start_matches(['*', '&']);
    let s = s.split(['<', '(', '[', ' ', '\n']).next().unwrap_or("");
    s.rsplit(['.', ':', '\\']).next().unwrap_or("").to_owned()
}

fn receiver(s: &str) -> String {
    let s = s.trim();
    match s {
        "self" | "this" | "Self" | "cls" | "$this" | "super" | "static" | "super()" => {
            "self".into()
        }
        _ if s.len() <= 120
            && s.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ':' | '\\')) =>
        {
            s.to_owned()
        }
        _ => String::new(),
    }
}

/// 매크로 인자 안의 이름 앞에 `.`이나 `::`가 있으면 그 앞을 읽는다.
fn token_receiver<'a>(n: Node, text: &impl Fn(Node) -> &'a str) -> Option<String> {
    let sep = n.prev_sibling()?;
    match sep.kind() {
        "." => match sep.prev_sibling() {
            Some(p) if p.kind() == "self" => Some("self".into()),
            _ => Some(String::new()),
        },
        "::" => {
            let mut parts = Vec::new();
            let mut at = Some(sep);
            while let Some(s) = at.filter(|s| s.kind() == "::") {
                let Some(p) = s.prev_sibling() else { break };
                parts.push(text(p));
                at = p.prev_sibling();
            }
            parts.reverse();
            Some(receiver(&parts.join("::")))
        }
        _ => None,
    }
}
