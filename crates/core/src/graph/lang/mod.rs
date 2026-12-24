//! 언어 표와 파일 하나에서 정의·호출·import 뽑기(spec/03 3.11절).
//!
//! 언어 하나는 문법, `queries/*.scm`의 규칙, import를 읽고 파일로 푸는 방식(`Imports`)이다. 규칙의 캡처 이름:
//! - `@def.<종류>`와 `@name`: 정의와 그 이름. `@parent`: 정의를 담은 타입이 구문 밖에 있을 때 그 이름(Go 리시버, C++ `A::f`)
//! - `@scope`와 `@name`: 정의는 아니지만 안의 함수를 담는 곳(Rust `impl`, Swift `extension`). `@space`와 `@name`: 이름공간
//! - `@ext`: 이 정의(타입이면 그 안의 메서드)가 덧붙은 남의 타입(확장 함수). Rust 트레이트는 트레이트 자신이다
//! - `@static`: 타입 자체에 붙은 메서드. `@private`: 이 파일에서만 보이는 정의. `@split`: 여러 곳에 나눠 적는 타입
//! - `@call`과 `@recv`: 부른 이름과 그 앞(`x.f()`의 `x`). `@call.self`는 앞이 자기 자신, `@call.token`은 Rust 매크로 인자 안
//! - `@extends`: 상속·구현한 이름. `@import`, `@package`, `@using`(이름공간을 통째로 연 것), `@lib`·`@lib.type`(Solidity `using … for`)
//! - 값의 흐름: `@var`(선언)·`@assign`(대입)·`@param`·`@field`와 그 `@type`·`@value`, `@returns`(적힌 반환 타입), `@ret`(돌려준 값)
//!   `@value.inner`는 감싼 것을 푼 값(`Some(x)`), `@value.item`은 목록의 원소, `@value.each`는 고리가 하나씩 꺼낸 것이다. 이름 뒤의 `.part`는 튜플에서 꺼낸 것, `@value.case`는 람다처럼 넘긴 `case`가 받은 것이다. `@vars`·`@assigns`와 `@values`는 여럿을 한 번에 적은 것이다
//! - `@export`(기본 내보내기)·`@export.all`(파일이 내놓는 값 하나), `@export.name`과 `@value`

mod flow;
mod imports;
mod macros;
pub mod resolve;
mod shape;

pub(super) use flow::{BLOCK, OUT, TRAILING, split_top, written_arity};

#[cfg(test)]
mod tests;

use std::cell::LazyCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, OnceLock};

use regex::Regex;
use serde::{Deserialize, Serialize};
use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator, Tree};

use shape::{NONE, Shape};

pub(in crate::graph) mod target;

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

/// `Extracted::lang`이 뜻하는 언어. `.h`는 내용을 읽어야 안다.
pub fn lang_named(name: &str) -> Option<&'static Lang> {
    BY_EXT.values().copied().find(|l| l.name == name)
}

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

/// 리터럴의 종류. 오버로드를 가를 때 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Lit {
    Str,
    Num,
    Bool,
    /// 함수(클로저).
    Fn,
    Other,
}

/// 값 하나. 무엇인지 모르면 `Unknown`이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Expr {
    Unknown,
    /// 언어에 원래 있는 타입의 값.
    Lit(Lit),
    /// 타입을 아는 값.
    Type(String),
    /// 이 함수 안에서 선언을 찾지 못한 이름이나 경로(`util`, `a::b`, `self.store`).
    Path(String),
    /// 변수나 매개변수(`Extracted::slots`의 순번)와 그 뒤에 이은 필드(`b.store`의 `store`).
    Slot(usize, String),
    /// 함수 안에 든 정의(`Extracted::defs`의 순번)와 그 뒤에 이은 이름.
    Def(usize, String),
    /// 함수 안에서 들여온 이름(`Extracted::imports`의 순번)과 그 뒤에 이은 이름.
    Import(usize, String),
    /// 호출의 결과(`Extracted::refs`의 순번).
    Call(usize),
    /// 이름으로 부르지 못하는 값의 필드(`make().log`).
    Field(Box<Expr>, String),
    /// 객체 리터럴. 안의 함수를 담은 곳의 이름이다(`Own::Object`).
    Object(String),
    /// 감싼 것을 푼 값(`await x`, `x?`, `Some(x)`를 벗긴 것).
    Inner(Box<Expr>),
    /// 목록의 원소.
    Item(Box<Expr>),
    /// 원소를 적은 목록.
    List(Vec<Expr>),
    /// 값을 적은 사전. 열쇠는 적지 않는다.
    Map(Vec<Expr>),
    /// 이 호출들에 넘긴 람다 안의 `this`. 안쪽 것이 먼저다(Kotlin의 `T.() -> Unit`).
    Receiver(Vec<usize>),
    /// 고리가 목록이나 사전에서 하나씩 꺼낸 것. 사전에서는 언어에 따라 열쇠나 둘을 묶은 것이다.
    Each(Box<Expr>),
    /// 값을 여럿 묶은 것(`return a, b`).
    Tuple(Vec<Expr>),
    /// 넘긴 람다가 받는 값: (`Extracted::refs`의 순번, 몇째 인자로 넘겼는가, 람다의 몇째 매개변수인가).
    Handed(usize, usize, usize),
    /// 갈래에 따라 다른 값(`a ?? b`, `c ? a : b`).
    Either(Vec<Expr>),
    /// 튜플의 몇째 것.
    Part(Box<Expr>, usize),
}

/// 메서드나 필드를 담은 것.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Own {
    /// 이 파일의 타입(`Extracted::defs`의 순번).
    Def(usize),
    /// 이름만 적힌 타입(`impl a::B`, Go의 리시버).
    Name(String),
    /// 타입 선언 없이 함수를 담은 것(객체 리터럴, `app.use = function`).
    Object(String),
}

/// 코드가 놓인 곳.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place {
    /// 감싼 이름공간과 타입을 `.`으로 이은 것. 파일의 패키지는 뺀다.
    pub ns: String,
    /// 여기서 자기 자신(`self`)이 뜻하는 것.
    pub own: Option<Own>,
    /// 이름 없는 클래스(`new T() { … }`)의 안이면 그것을 적은 곳.
    pub up: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Def {
    pub kind: DefKind,
    pub name: String,
    /// 담은 타입의 이름(메서드) 또는 감싼 함수의 이름. 화면에 보이는 이름이다.
    pub parent: Option<String>,
    /// 1부터.
    pub line: usize,
    pub end_line: usize,
    /// 정의가 놓인 곳(`Extracted::places`의 순번).
    pub place: usize,
    /// 정의 안의 코드가 놓인 곳.
    pub inside: usize,
    /// 함수 안에 들어 있어 밖에서 부를 수 없다.
    pub nested: bool,
    pub private: bool,
    /// 몸통 없이 모양만 적은 것. Ruby의 `module`도 여기 적는다(객체를 만들지 않는다).
    pub bare: bool,
    /// 같은 이름을 여러 곳에 나눠 적는 타입이다.
    pub split: bool,
    /// 타입 자체에 붙은 메서드다.
    pub on_type: bool,
    /// 남의 타입에 덧붙인 것이면 그 타입. Rust 트레이트의 메서드면 빈 글자다.
    pub ext: Option<String>,
    /// 매개변수마다 `Extracted::slots`의 순번. 자기 자신(`self`)은 뺀다.
    pub params: Vec<usize>,
    /// 매개변수를 부를 때 붙이는 이름. 정해지지 않은 언어면 비어 있다.
    pub labels: Vec<String>,
    /// 빼고 부를 수 있는 매개변수의 수.
    pub optional: usize,
    /// 마지막 매개변수가 몇 개든 받는다.
    pub variadic: bool,
    /// 자기 자신을 첫 매개변수로 받는다.
    pub takes_self: bool,
    /// 적힌 반환 타입. 타입 별칭이면 가리키는 타입이다.
    pub returns: Option<String>,
    /// 돌려준 값들.
    pub ret: Vec<Expr>,
    /// 형 매개변수의 수. C#의 오버로드를 가른다.
    pub types: usize,
    /// 매개변수마다 적힌 글자와 형 매개변수의 조건. 타입 이름만 같은 오버로드(`int`와 `int*`)를 한 함수로 보지 않게 한다.
    pub sign: Vec<String>,
    /// 딸린 블록에 넘기는 값들(Ruby의 `yield a, b`).
    pub yields: Vec<Vec<Expr>>,
    /// 형 매개변수 이름.
    pub generics: Vec<String>,
    /// 괄호 없이 필드처럼 읽는 메서드.
    pub getter: bool,
    /// `if`나 `try`의 갈래 안에 적었다. 뒤에 다시 적은 것이 앞의 것을 덮는다고 말할 수 없다.
    pub branch: bool,
    /// 형 매개변수마다 적은 조건(`T: Shape`의 `Shape`). 없으면 빈 글자다.
    pub bounds: Vec<String>,
    /// Swift의 `extension Box where T: Shape`에 적은 조건.
    pub only: String,
    /// 매크로가 넘겨받은 코드를 그대로 쓰는가. 일부만 쓰거나 알 수 없으면 `None`이다.
    pub keeps: Option<bool>,
    /// 이 정의가 있는 조건(`cfg(unix)`).
    pub target: Option<String>,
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
    /// 그 자리에 적은 함수(람다)가 받는 인자의 수.
    pub arity: Option<usize>,
    /// 그 자리에 적은 함수(람다)가 돌려주는 값.
    pub gives: Vec<Expr>,
    /// 주소를 넘겼으면 1, 가리키는 것을 넘겼으면 -1.
    pub points: i8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ref {
    pub kind: RefKind,
    pub name: String,
    /// 이름 앞에 적힌 것(`x.f()`의 `x`). 없으면 `None`. 자기 자신(`self`·`this`)은 언어와 상관없이 `Path("self")`다.
    pub recv: Option<Expr>,
    /// 앞에 아무것도 없는 이름이 이 함수 안의 변수·정의·import면 그것. 상속이면 상속한 이름 없는 클래스다.
    pub local: Option<Expr>,
    /// 적지 않아도 앞에 붙은 것으로 치는 값(Kotlin `with(x) { f() }`의 `x`).
    pub implicit: Option<Expr>,
    pub args: Vec<Arg>,
    /// 자기 자신을 첫 인자로 직접 넘기는 문법으로 불렀다(Lua의 `A.f(self)`).
    pub explicit_self: bool,
    /// 적어 넘긴 형 인자의 수(`f<int>()`).
    pub types: usize,
    /// 매크로로 불렀다(Rust의 `f!()`).
    pub bang: bool,
    /// `new`로 만들었다(Scala는 `new T()`와 `T()`가 다른 것을 부른다).
    pub made: bool,
    /// 매크로에 넘긴 코드 안에 적은 것이면 그 매크로를 부른 것(`Extracted::refs`의 순번).
    pub via: Option<usize>,
    /// 함수나 타입이 아닌 블록 안에서 섞은 것이면(Ruby의 `describe "x" do include M`) 그 블록의 줄들.
    pub block: Option<(usize, usize)>,
    /// 이 이름을 쓴 정의(`Extracted::defs`의 순번). 파일 맨 바깥이면 `None`.
    pub from: Option<usize>,
    pub place: usize,
    pub line: usize,
}

/// 변수나 매개변수 하나. 자리에 따라 살아 있는 값이 다르면 그 자리의 값만 담은 것을 따로 둔다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub name: String,
    pub ty: Option<String>,
    pub values: Vec<Expr>,
    /// 매개변수로 받은 값이 살아 있으면 그 매개변수의 순번.
    pub param: Option<usize>,
    pub place: usize,
    /// 이 변수에 함수를 붙였을 때 그것을 담은 곳의 이름(`Own::Object`). JavaScript와 Lua에만 있다.
    pub key: Option<String>,
    /// C 계열의 포인터.
    pub pointer: bool,
    /// C++에서 `const`를 붙여 선언했다.
    pub fixed: bool,
}

/// 타입의 필드 하나. 파일 맨 바깥의 변수면 `place`에 `own`이 없다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub place: usize,
    pub name: String,
    pub ty: Option<String>,
    pub value: Expr,
}

/// import 하나가 들여온 이름 하나.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    /// 소스에 적힌 경로. 이름까지 경로에 드는 언어(Python·Rust·패키지 언어)는 이름까지 붙인 것이다.
    pub path: String,
    /// 이 파일에서 부르는 이름.
    pub local: Option<String>,
    /// 가져온 쪽에서의 이름. 경로에 이미 들었거나 모듈 전체면 `None`.
    pub item: Option<String>,
    /// 이름을 적지 않고 전부 들여온다(`*`, `#include`).
    pub open: bool,
    /// 이 파일을 들여온 쪽에도 보인다.
    pub public: bool,
    /// 전부 들여올 때 뺀 이름.
    pub hidden: Vec<String>,
    /// 함수 안에 적었다.
    pub nested: bool,
    /// 이름으로 찾지 않고 바로 가리킨 파일(Rust의 `#[path = "x.rs"]`).
    pub file: Option<String>,
    /// 프로젝트의 모든 파일에 적은 것과 같다(C#의 `global using`).
    pub global: bool,
    /// 파일 안에 적은 이름공간(Rust의 `mod tests { … }`) 안이면 그 이름공간. 그 안에서만 보인다.
    pub space: String,
    pub line: usize,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extracted {
    /// 읽은 언어의 이름.
    pub lang: String,
    /// 이 파일을 쓰는 조건.
    pub target: Option<String>,
    /// 이어 적은 Scala의 `package a`, `package b`에서 바깥의 것(`a`).
    pub outer: Vec<String>,
    pub defs: Vec<Def>,
    pub refs: Vec<Ref>,
    pub slots: Vec<Slot>,
    pub fields: Vec<Field>,
    pub imports: Vec<Import>,
    /// 코드가 놓인 곳들. 0은 파일 맨 바깥이다.
    pub places: Vec<Place>,
    /// 이름을 따로 붙여 내보낸 것. 기본 내보내기는 `default`, 파일이 내놓는 값 하나는 `=`다.
    pub exports: Vec<(String, Expr)>,
    /// 통째로 연 이름공간(C++ `using namespace`).
    pub using: Vec<String>,
    /// Solidity의 `using L for T`: (놓인 곳, L, T, 어디서나 보이는가).
    pub libs: Vec<(usize, String, String, bool)>,
    /// 몸통 없이 선언만 한 C 함수. 다른 파일에 그 정의가 있다.
    pub declares: Vec<String>,
    /// 파일 전체의 패키지·이름공간. 구분은 `.`으로 맞춘다.
    pub package: Option<String>,
}

impl Extracted {
    /// 이 파일이 내놓는 이름공간들(패키지까지 붙인 것).
    pub fn spaces(&self) -> Vec<String> {
        let mut all: Vec<String> = self.package.iter().cloned().collect();
        all.extend(
            self.places
                .iter()
                .filter(|p| p.own.is_none() && !p.ns.is_empty())
                .map(|p| self.full(&p.ns)),
        );
        all.sort();
        all.dedup();
        all
    }

    /// 맨 바깥 변수(`fields`의 순번)를 적은 곳.
    pub fn var_place(&self, i: usize) -> usize {
        match &self.fields[i].value {
            Expr::Slot(s, _) => self.slots[*s].place,
            _ => self.fields[i].place,
        }
    }

    /// 파일의 패키지까지 붙인 이름공간.
    pub fn full(&self, ns: &str) -> String {
        match &self.package {
            Some(p) => joined(p, ns),
            None => ns.to_owned(),
        }
    }
}

/// `.`으로 잇는다.
pub fn joined(a: &str, b: &str) -> String {
    match (a, b) {
        ("", x) | (x, "") => x.to_owned(),
        _ => format!("{a}.{b}"),
    }
}

/// 규칙 하나가 맞은 정의나 구역.
struct Found<'t> {
    pattern: usize,
    node: Node<'t>,
    name: Node<'t>,
    kind: What,
    parent: Option<String>,
    ext: Option<Node<'t>>,
    alias: Option<String>,
    flags: Flags,
}

#[derive(Clone, Copy, Default)]
struct Flags {
    on_type: bool,
    private: bool,
    split: bool,
    getter: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum What {
    Def(DefKind),
    Scope,
    Space,
}

struct Region<'t> {
    node: Node<'t>,
    def: Option<usize>,
    /// 안의 함수를 메서드로 담는가.
    holds: bool,
    /// 안의 함수가 덧붙은 남의 타입.
    ext: Option<String>,
    private: bool,
    /// 안의 코드가 놓인 곳.
    inside: usize,
    /// 화면에 보이는 이름.
    label: String,
}

/// 이름 앞에 적힌 것의 구문. 변수를 푼 뒤에 `Expr`로 바꾼다.
#[derive(Clone, Copy)]
enum Recv<'t> {
    SelfRef,
    Node(Node<'t>),
    Token(Node<'t>),
}

/// 놓인 곳의 순번. 같은 곳은 하나로 모은다.
fn place(out: &mut Extracted, seen: &mut HashMap<Place, usize>, p: Place) -> usize {
    *seen.entry(p.clone()).or_insert_with(|| {
        out.places.push(p);
        out.places.len() - 1
    })
}

/// 파일 하나를 분석한다. 구문이 깨진 곳은 건너뛰고 읽히는 데까지 뽑는다.
pub fn extract(lang: &Lang, path: &str, src: &str) -> Extracted {
    let mut lang = lang;
    let written = src;
    let src = &*if lang.imports == Imports::Include {
        let plain = without_macros(src);
        match without_branches(&plain) {
            Some(s) => s.into(),
            None => plain,
        }
    } else {
        src.into()
    };
    let parse = |lang: &Lang, src: &str| {
        let mut parser = Parser::new();
        parser
            .set_language(&(lang.language)())
            .expect("문법 버전이 맞다");
        parser.parse(src, None)
    };
    let Some(mut tree) = parse(lang, src) else {
        return Extracted::default();
    };
    // `.h`는 C, C++, Objective-C가 함께 쓴다. 낱말로 후보를 고르고 가장 덜 깨지게 읽히는 것으로 정한다.
    if path.ends_with(".h") && lang.name == "c" {
        let has = |code: &str, words: &[&str]| {
            code.lines()
                .any(|l| words.iter().any(|w| l.trim_start().starts_with(w)))
        };
        let cpp = has(
            src,
            &["class ", "namespace ", "template", "public:", "private:"],
        );
        let apple = ["@interface", "@protocol", "@import", "#import"];
        // `#ifdef __OBJC__` 안에만 있으면 C++ 헤더가 Objective-C에서도 쓰이는 것이다.
        let objc = has(written, &apple) && (!cpp || has(&without_objc(written), &apple));
        let cpp = cpp || tree.root_node().has_error();
        let others = [(&OBJC, objc), (&CPP, cpp)].into_iter().filter(|o| o.1);
        let read = others.filter_map(|(l, _)| Some((l, parse(l, src)?)));
        if let Some((l, t)) = read.min_by_key(|(_, t)| errors(t))
            && errors(&t) <= errors(&tree)
        {
            (lang, tree) = (l, t);
        }
    }
    let fixed;
    let mut src = src;
    if lang.name == "kotlin" && tree.root_node().has_error() {
        let ends = with_ends(src);
        if let Some(again) = parse(lang, &ends)
            && errors(&again) < errors(&tree)
        {
            (fixed, tree) = (ends, again);
            src = &fixed;
        }
    }
    let query = lang.query();
    let names = query.capture_names();
    let bytes = src.as_bytes();
    let text = |n: Node| n.utf8_text(bytes).unwrap_or_default();
    let mut shape = Shape::new(tree.root_node(), lang.name == "ruby");

    // 같은 자리에 규칙이 여럿 맞으면 앞에 적은 규칙이 이긴다(정의), 앞이 적힌 쪽이 이긴다(호출).
    let mut regions: BTreeMap<usize, Found> = BTreeMap::new();
    let mut calls: BTreeMap<usize, (Node, Option<Recv>)> = BTreeMap::new();
    let mut extends: BTreeMap<usize, Node> = BTreeMap::new();
    let mut import_nodes: BTreeMap<usize, Node> = BTreeMap::new();
    let mut libs: Vec<(Node, Node)> = Vec::new();
    let mut setters: std::collections::HashSet<usize> = Default::default();
    let mut flags: HashMap<usize, Flags> = HashMap::new();
    let mut flow = flow::Captured::default();
    let mut out = Extracted {
        lang: lang.name.to_owned(),
        target: target::of_file(lang, path, src),
        places: vec![Place::default()],
        ..Extracted::default()
    };

    let mut cursor = QueryCursor::new();
    // 너무 길게 이은 식은 건너뛰고 나머지를 읽는다.
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut from = 0;
    for n in shape.endless() {
        ranges.push(from..n.start_byte());
        from = n.end_byte();
    }
    ranges.push(from..bytes.len().max(from + 1));
    for range in ranges {
        cursor.set_byte_range(range);
        let mut matches = cursor.matches(query, tree.root_node(), bytes);
        while let Some(m) = matches.next() {
            let (mut name, mut region, mut parent, mut recv, mut ext) =
                (None, None, None, None, None);
            let (mut mark, mut lib, mut alias) = (Flags::default(), None, None);
            for c in m.captures() {
                let n = c.node;
                match names[c.index as usize] {
                    "name" => name = Some(n),
                    "parent" if lang.name == "cpp" => {
                        parent = Some(flow::scope_path(&shape, n, bytes))
                    }
                    "parent" => parent = Some(text(n).to_owned()),
                    "recv" => recv = Some(Recv::Node(n)),
                    "scope" => region = Some((n, What::Scope)),
                    "space" => region = Some((n, What::Space)),
                    "ext" => ext = Some(n),
                    "static" => mark.on_type = true,
                    "private" => mark.private = true,
                    "split" => mark.split = true,
                    "getter" => mark.getter = true,
                    "lib" => lib = Some(n),
                    "alias" => {
                        // `typedef struct tag { … } Name;`은 tag의 다른 이름이다.
                        let tag = n
                            .child_by_field_name("name")
                            .filter(|_| n.child_by_field_name("body").is_some());
                        alias = flow::type_name(text(tag.unwrap_or(n))).filter(|t| !t.is_empty());
                    }
                    "lib.type" => libs.extend(lib.map(|l| (l, n))),
                    other => {
                        if let Some(k) = other.strip_prefix("def.").and_then(DefKind::parse) {
                            region = Some((n, What::Def(k)));
                        }
                    }
                }
            }
            // 이름이 없는 구문은 자기 자신이 이름 자리다.
            if let Some((node, kind)) = region {
                let name = name.unwrap_or(node);
                let f = flags.entry(name.start_byte()).or_default();
                f.on_type |= mark.on_type;
                f.private |= mark.private;
                f.split |= mark.split;
                f.getter |= mark.getter;
                let e = Found {
                    pattern: m.pattern_index,
                    node,
                    name,
                    kind,
                    parent,
                    ext,
                    alias,
                    flags: mark,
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
                    cap @ ("call" | "call.self" | "call.token" | "call.set") => {
                        // Ruby의 `x.name = v`는 `name=`을 부른다.
                        if cap == "call.set" {
                            setters.insert(n.start_byte());
                        }
                        let up = shape.parent(n).filter(|_| lang.name == "swift");
                        if up.is_some_and(swift_index) {
                            continue;
                        }
                        // `#[cfg(all(…))]`의 `all`은 부르는 것이 아니다.
                        if cap == "call.token" && in_attribute(&shape, n) {
                            continue;
                        }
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
                    "declares" => out.declares.push(text(n).to_owned()),
                    "extends" => {
                        extends.insert(n.start_byte(), n);
                    }
                    "import" => {
                        import_nodes.insert(n.start_byte(), n);
                    }
                    // `using n::T`는 T만 들여오지만 이 파일에서 쓰는 이름은 그것뿐이다.
                    "using.name" => {
                        let p = text(n).trim_start_matches(':');
                        out.using
                            .extend(p.rsplit_once("::").map(|(q, _)| q.replace("::", ".")));
                    }
                    "using" => out
                        .using
                        .push(text(n).trim_start_matches(':').replace("::", ".")),
                    "package" => {
                        let p = text(n).trim().trim_start_matches("package").trim();
                        let p = p.trim_end_matches(';').replace('\\', ".");
                        // Scala는 `package a`와 `package b`를 이어 적기도 한다.
                        out.package = Some(match out.package.take() {
                            Some(old) if lang.name == "scala" => {
                                let all = joined(&old, &p);
                                out.outer.push(old);
                                all
                            }
                            Some(old) => old,
                            None => p,
                        });
                    }
                    _ => {}
                }
            }
        }
    }
    flow.patterns(lang, &shape, bytes);
    let mut found: Vec<Found> = regions.into_values().collect();
    for f in &mut found {
        f.flags = flags.get(&f.name.start_byte()).copied().unwrap_or_default();
    }
    // 함수 안의 변수에 붙인 것은 그 함수의 것이다.
    if matches!(lang.family, "js" | "lua") {
        let local = flow.locals(&shape, bytes);
        for f in &mut found {
            let Some(p) = f.parent.clone().filter(|p| {
                p.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
            }) else {
                continue;
            };
            let mut func = shape.info(f.node).func;
            while func != NONE {
                if local.contains(&(func, p.clone())) {
                    f.parent = Some(object_key(&shape, func, &p));
                    break;
                }
                func = shape.info(shape.all[func].node).func;
            }
        }
    }
    let (areas, by_name) = place_regions(lang, found, &mut shape, bytes, &mut out);

    for n in import_nodes.into_values() {
        let before = out.imports.len();
        imports::read(lang.imports, n, bytes, &mut out.imports);
        // 받는 이름 없이 바로 쓴 `require("m").f()`는 어디에 적었든 그 자리에서만 쓰는 것이다.
        let direct = matches!(lang.family, "js" | "lua")
            && n.kind() != "import_statement"
            && n.kind() != "export_statement"
            && out.imports[before..].iter().all(|i| i.local.is_none());
        let nested = direct || shape.info(n).func != NONE;
        let (_, at) = inside(&areas, &shape, n);
        let space = out.places[at].ns.clone();
        for i in &mut out.imports[before..] {
            i.nested = nested;
            if !nested && i.local.is_some() {
                i.space.clone_from(&space);
            }
        }
        if nested {
            flow.imported.push((n, before..out.imports.len()));
        }
    }
    for (n, _) in calls.values() {
        let (from, place) = inside(&areas, &shape, *n);
        out.refs.push(Ref {
            kind: RefKind::Call,
            name: match setters.contains(&n.start_byte()) {
                true => format!("{}=", text(*n)),
                false => segment(lang, text(*n)),
            },
            recv: None,
            local: None,
            implicit: None,
            args: Vec::new(),
            explicit_self: false,
            types: shape
                .parent(*n)
                .filter(|p| p.kind() == "generic_name")
                .and_then(|p| p.named_child(1))
                .map_or(0, |l| l.named_child_count()),
            bang: shape
                .parent(*n)
                .is_some_and(|p| p.kind() == "macro_invocation")
                || lang.name == "rust"
                    && (n.next_sibling().is_some_and(|s| s.kind() == "!")
                        || shape
                            .parent(*n)
                            .and_then(|p| shape.parent(p))
                            .is_some_and(|p| {
                                p.kind() == "macro_invocation"
                                    && n.next_sibling().is_none()
                                    && shape
                                        .parent(*n)
                                        .is_some_and(|q| q.kind() == "scoped_identifier")
                            })),
            made: lang.name == "scala" && {
                let up = shape.parent(*n);
                let up = up
                    .filter(|p| p.kind() == "generic_type")
                    .and_then(|p| shape.parent(p))
                    .or(up);
                up.is_some_and(|p| p.kind() == "instance_expression")
            },
            via: None,
            block: None,
            from,
            place,
            line: n.start_position().row + 1,
        });
    }
    if lang.name == "rust" {
        for a in areas.iter().filter(|a| a.node.kind() == "impl_item") {
            let own = match &out.places[a.inside].own {
                Some(Own::Def(d)) => Some(*d),
                Some(Own::Name(n)) => out
                    .defs
                    .iter()
                    .position(|d| d.kind.holds_methods() && d.name == *n),
                _ => None,
            };
            let Some(def) = own.map(|d| &mut out.defs[d]) else {
                continue;
            };
            for (name, b) in bounds(a.node, &text)
                .into_iter()
                .filter(|(_, b)| !b.is_empty())
            {
                if let Some(i) = def.generics.iter().position(|g| *g == name)
                    && let Some(old) = def.bounds.get_mut(i)
                    && !old.split('|').any(|o| o == b)
                {
                    *old = if old.is_empty() {
                        b
                    } else {
                        format!("{old}|{b}")
                    };
                }
            }
        }
    }
    let recvs: Vec<_> = calls.into_values().collect();
    flow.resolve(lang, bytes, &shape, &areas, &by_name, &recvs, &mut out);

    for n in extends.into_values() {
        let (from, place) = inside(&areas, &shape, n);
        // `impl T for S`: 이 파일에 있는 S의 정의에 건다.
        let from = match shape.all[shape.of(n)].region {
            NONE => from,
            r => match &out.places[areas[r].inside].own {
                Some(Own::Def(d)) => Some(*d),
                Some(Own::Name(s)) => {
                    let ns = &out.places[areas[r].inside].ns;
                    out.defs.iter().position(|d| {
                        d.kind.holds_methods() && d.name == *s && out.places[d.place].ns == *ns
                    })
                }
                _ => from,
            },
        };
        // 이름 없는 클래스가 상속한 것이다. 그것을 적은 클래스가 상속한 것이 아니다.
        let body =
            flow::nameless(&shape, n).and_then(|b| areas.iter().find(|a| a.node.id() == b.id()));
        let own = body.and_then(|a| out.places[a.inside].own.clone());
        let from = from.filter(|d| own.is_none() || !out.defs[*d].kind.holds_methods());
        let whole = text(n).trim().trim_start_matches("::");
        out.refs.push(Ref {
            kind: RefKind::Extends,
            name: last_segment(whole),
            // `ext.Base`의 `ext`
            recv: qualifier(whole).map(Expr::Path),
            local: own.and_then(|o| {
                if let Own::Object(k) = o {
                    Some(Expr::Object(k))
                } else {
                    None
                }
            }),
            implicit: None,
            args: Vec::new(),
            explicit_self: false,
            types: shape.parent(n).map_or(0, |p| {
                let generic = if n.kind() == "generic_name" { n } else { p };
                let list = generic
                    .named_child(1)
                    .filter(|_| generic.kind() == "generic_name");
                list.map_or(0, |l| l.named_child_count())
            }),
            bang: false,
            made: false,
            via: None,
            block: mixed_in(lang, &shape, &areas, n),
            from,
            place,
            line: n.start_position().row + 1,
        });
    }
    for (l, t) in libs {
        let (_, place) = inside(&areas, &shape, l);
        let ty = flow::type_name(text(t)).unwrap_or_default();
        let whole = shape
            .parent(t)
            .filter(|p| p.kind() == "using_directive")
            .or(shape.parent(l).and_then(|p| shape.parent(p)));
        let global = whole.is_some_and(|w| {
            text(w)
                .trim_end_matches(';')
                .trim_end()
                .ends_with(" global")
        });
        out.libs.push((place, text(l).to_owned(), ty, global));
    }
    out
}

/// 정의와 구역을 바깥 것부터 세우고, 저마다 어디에 놓였는지 적는다. 둘째 값은 이름 자리 → 정의.
fn place_regions<'t>(
    lang: &Lang,
    mut found: Vec<Found<'t>>,
    shape: &mut Shape<'t>,
    src: &[u8],
    out: &mut Extracted,
) -> (Vec<Region<'t>>, HashMap<usize, usize>) {
    let text = |n: Node| n.utf8_text(src).unwrap_or_default();
    let mut seen: HashMap<Place, usize> = HashMap::from([(Place::default(), 0)]);
    let mut by_name = HashMap::new();
    let mut areas: Vec<Region> = Vec::new();
    // 함수를 담은 객체 리터럴도 구역이다.
    let objects = flow::objects(lang, shape, src);
    found.extend(objects.iter().map(|(n, _)| Found {
        pattern: usize::MAX,
        node: *n,
        name: *n,
        kind: What::Scope,
        parent: None,
        ext: None,
        alias: None,
        flags: Flags::default(),
    }));
    let keys: HashMap<usize, &String> = objects.iter().map(|(n, k)| (n.id(), k)).collect();
    // 바깥 것이 앞에 오게 세운다. 안쪽 정의가 담은 정의를 찾을 때 이미 있어야 한다.
    found.sort_by_key(|f| (f.node.start_byte(), std::cmp::Reverse(f.node.end_byte())));
    let mut stack: Vec<usize> = Vec::new();
    for f in found {
        while stack
            .last()
            .is_some_and(|r| areas[*r].node.end_byte() <= f.node.start_byte())
        {
            stack.pop();
        }
        let outer = stack
            .last()
            .copied()
            .filter(|r| areas[*r].node.end_byte() >= f.node.end_byte());
        // `typedef struct tag { … } Name;`의 tag는 Name 안의 타입이 아니다.
        let outer = if f.node.kind().ends_with("_specifier")
            && outer.is_some_and(|r| areas[r].node.kind() == "type_definition")
        {
            stack
                .iter()
                .rev()
                .copied()
                .find(|r| areas[*r].node.kind() != "type_definition")
        } else {
            outer
        };
        let up = outer.map_or(0, |r| areas[r].inside);
        let up_place = out.places[up].clone();
        let object = keys.get(&f.node.id()).filter(|_| f.node == f.name);
        let whole = text(f.name).trim();
        let name = match f.kind {
            _ if object.is_some() => String::new(),
            _ if f.node == f.name => "default".to_owned(),
            What::Def(k) if k.holds_methods() && whole.contains("::") => last_segment(whole),
            What::Def(_) => segment(lang, whole),
            _ => whole.to_owned(),
        };
        if name.is_empty() && object.is_none() && f.kind != What::Space {
            continue;
        }
        // Dart는 이름이 `_`로 시작하면 그 라이브러리에서만 보인다.
        let private = f.flags.private
            || lang.name == "dart" && name.starts_with('_')
            || outer.is_some_and(|r| areas[r].private);
        let area = match (f.kind, object) {
            (_, Some(key)) => Region {
                node: f.node,
                def: None,
                holds: true,
                ext: None,
                private,
                inside: place(
                    out,
                    &mut seen,
                    Place {
                        ns: up_place.ns,
                        own: Some(Own::Object((*key).clone())),
                        up: (!matches!(lang.family, "js" | "lua")).then_some(up),
                    },
                ),
                label: if key.starts_with('{') {
                    String::new()
                } else {
                    (*key).clone()
                },
            },
            (What::Space, _) => {
                // 이름 없는 이름공간은 이 파일에서만 보인다.
                let anonymous = f.node == f.name;
                let ns = if anonymous {
                    String::new()
                } else {
                    name.replace("::", ".").replace('\\', ".")
                };
                Region {
                    node: f.node,
                    def: None,
                    holds: false,
                    ext: None,
                    private: private || anonymous,
                    inside: place(
                        out,
                        &mut seen,
                        Place {
                            ns: joined(&up_place.ns, &ns),
                            own: None,
                            up: None,
                        },
                    ),
                    label: String::new(),
                }
            }
            (What::Scope, _) => {
                let full = flow::type_name(&name).unwrap_or(name);
                let full = full.split('<').next().unwrap_or("").to_owned();
                let label = last_segment(&full);
                let ext = f.ext.map(|_| full.clone());
                Region {
                    node: f.node,
                    def: None,
                    holds: true,
                    ext,
                    private,
                    inside: place(
                        out,
                        &mut seen,
                        Place {
                            ns: up_place.ns,
                            own: Some(Own::Name(full)),
                            up: None,
                        },
                    ),
                    label,
                }
            }
            (What::Def(mut kind), _) => {
                let nested =
                    shape.info(f.node).func != NONE && !outer.is_some_and(|r| areas[r].holds);
                let nested = nested
                    || outer.is_some_and(|r| areas[r].def.is_some_and(|d| out.defs[d].nested));
                let holder = outer.filter(|r| areas[*r].holds);
                if kind == DefKind::Function && (f.parent.is_some() || holder.is_some()) {
                    kind = DefKind::Method;
                }
                // 타입 이름에 적은 이름공간(`class A::B`).
                let before = match kind.holds_methods() {
                    true => qualifier(whole)
                        .map(|q| q.replace("::", ".").replace('\\', "."))
                        .unwrap_or_default(),
                    false => String::new(),
                };
                let mut at = Place {
                    ns: joined(&up_place.ns, &before),
                    ..up_place.clone()
                };
                if let Some(p) = &f.parent {
                    at.own = Some(owner_named(lang, p));
                } else if lang.name == "cpp" && !before.is_empty() {
                    at.own = Some(Own::Name(before.clone()));
                }
                let d = out.defs.len();
                let mut within = at.clone();
                if kind.holds_methods() {
                    within = Place {
                        ns: joined(&at.ns, &name),
                        own: Some(Own::Def(d)),
                        up: None,
                    };
                } else if let Some(t) = f.ext.filter(|_| lang.name == "kotlin") {
                    // Kotlin의 `fun T.f()` 안에서 `this`는 T다.
                    within.own = flow::type_name(text(t)).map(Own::Name).or(within.own);
                }
                let inherited = holder
                    .and_then(|r| areas[r].ext.clone())
                    .filter(|_| kind == DefKind::Method);
                let ext = f.ext.map(|e| match lang.name {
                    // Rust 트레이트, C#의 `this`, Scala의 `implicit`은 붙는 타입이 다른 데 있다.
                    "rust" => String::new(),
                    "csharp" => shape
                        .parent(e)
                        .and_then(|p| p.child_by_field_name("type"))
                        .and_then(|t| flow::type_name(text(t)))
                        .unwrap_or_default(),
                    "scala" => scala_target(f.node, e, &text),
                    _ => flow::type_name(text(e)).unwrap_or_default(),
                });
                let label = f
                    .parent
                    .as_deref()
                    .map(|p| last_segment(p.split('@').next().unwrap_or(p)))
                    .or_else(|| outer.map(|r| areas[r].label.clone()))
                    .filter(|l| !l.is_empty());
                let (at, inside) = (place(out, &mut seen, at), place(out, &mut seen, within));
                by_name.insert(f.name.id(), d);
                out.defs.push(Def {
                    kind,
                    name: name.clone(),
                    parent: label,
                    line: f.name.start_position().row + 1,
                    end_line: f.node.end_position().row + 1,
                    place: at,
                    inside,
                    nested,
                    private,
                    bare: matches!(
                        f.node.kind(),
                        "method_signature"
                            | "function_signature_item"
                            | "abstract_method_signature"
                            | "field_declaration"
                            | "method_elem"
                            | "protocol_function_declaration"
                            | "module"
                    ) || matches!(lang.name, "java" | "csharp" | "php")
                        && f.node.kind() == "method_declaration"
                        && f.node.child_by_field_name("body").is_none(),
                    split: f.flags.split,
                    on_type: f.flags.on_type,
                    ext: ext.clone().filter(|_| !kind.holds_methods()).or(inherited),
                    params: Vec::new(),
                    labels: Vec::new(),
                    optional: 0,
                    variadic: false,
                    takes_self: false,
                    returns: f.alias,
                    ret: Vec::new(),
                    yields: Vec::new(),
                    types: f
                        .node
                        .child_by_field_name("type_parameters")
                        .map_or(0, |l| l.named_child_count()),
                    generics: generics(f.node, &text),
                    getter: f.flags.getter
                        || lang.name == "scala"
                            && f.node.kind().starts_with("function_")
                            && f.node.child_by_field_name("parameters").is_none()
                        || lang.name == "dart" && {
                            let sign = f.node.child_by_field_name("signature");
                            sign.and_then(|s| s.named_child(0))
                                .is_some_and(|s| s.kind() == "getter_signature")
                        },
                    bounds: bounds(f.node, &text).into_iter().map(|(_, b)| b).collect(),
                    only: only(lang, outer.map(|r| areas[r].node), &text),
                    keeps: (f.node.kind() == "macro_definition")
                        .then(|| macros::keeps(f.node, src))
                        .flatten(),
                    branch: in_branch(shape, f.node),
                    sign: constraints(f.node, &text),
                    target: (lang.name == "rust")
                        .then(|| target::of_item(shape, f.node, src))
                        .flatten(),
                });
                Region {
                    node: f.node,
                    def: Some(d),
                    holds: kind.holds_methods(),
                    ext: ext.filter(|_| kind.holds_methods()),
                    private,
                    inside,
                    label: name,
                }
            }
        };
        stack.push(areas.len());
        areas.push(area);
    }
    shape.place(areas.iter().enumerate().map(|(i, a)| (a.node, i)));
    (areas, by_name)
}

/// Swift의 `xs[0]`인가.
fn swift_index(n: Node) -> bool {
    n.kind() == "call_expression"
        && n.child(1)
            .filter(|s| s.kind() == "call_suffix")
            .and_then(|s| s.child(0))
            .filter(|a| a.kind() == "value_arguments")
            .and_then(|a| a.child(0))
            .is_some_and(|b| b.kind() == "[")
}

/// C++의 `template <typename T>`는 정의를 감싼 바깥 구문에 있다.
fn template<'a>(def: Node, text: &impl Fn(Node) -> &'a str) -> Option<Vec<String>> {
    let up = def
        .parent()
        .filter(|p| p.kind() == "template_declaration")?;
    let list = up.child_by_field_name("parameters")?;
    let mut walk = list.walk();
    let names = list.named_children(&mut walk).map(|p| {
        let typed =
            p.kind().contains("type_parameter") || p.kind().starts_with("template_template");
        let name = text(p).split('=').next().unwrap_or("").trim();
        let name = name
            .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
            .next();
        name.filter(|_| typed).unwrap_or("").to_owned()
    });
    Some(names.collect())
}

/// `<T, U : V>`, `[A any]`의 이름들.
fn generics<'a>(def: Node, text: &impl Fn(Node) -> &'a str) -> Vec<String> {
    if let Some(all) = template(def, text) {
        return all;
    }
    let mut walk = def.walk();
    let Some(list) = def
        .named_children(&mut walk)
        .find(|c| c.kind().starts_with("type_parameter") && !c.kind().contains("constraint"))
    else {
        return Vec::new();
    };
    let inside = text(list).trim().trim_matches(['<', '>', '[', ']']);
    flow::split_top(inside, ',')
        .iter()
        .map(|one| {
            let mut one = one.trim();
            for w in ["in ", "out ", "const ", "reified ", "+", "-"] {
                one = one.strip_prefix(w).unwrap_or(one).trim_start();
            }
            one.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .next()
                .unwrap_or("")
                .to_owned()
        })
        .collect()
}

/// 같은 함수나 타입 안에서 갈래에 들었는가.
fn in_branch(shape: &Shape, n: Node) -> bool {
    let mut at = shape.of(n);
    let func = shape.all[at].func;
    while at != NONE && at != func && shape.all[at].func == func {
        if at != shape.of(n) && shape.all[at].node.kind().contains("class") {
            return false;
        }
        if shape.is_arm(at) {
            return true;
        }
        at = shape.all[at].parent;
    }
    false
}

/// 변수에 붙인 함수를 담은 곳의 이름. 함수 안의 변수면 그 함수의 줄을 붙인다(`x.run = …`의 x는 함수마다 다르다).
fn object_key(shape: &Shape, func: usize, name: &str) -> String {
    match shape.all.get(func) {
        Some(f) => format!("{name}@{}", f.node.start_position().row + 1),
        None => name.to_owned(),
    }
}

/// 형 매개변수와 그 조건(`T: Shape`, `T extends Shape`, `where T: Shape`). 여럿이면 `|`로 잇는다.
fn bounds<'a>(def: Node, text: &impl Fn(Node) -> &'a str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(all) = template(def, text) {
        return all.into_iter().map(|n| (n, String::new())).collect();
    }
    let mut walk = def.walk();
    // Dart는 서명이 함수 구문 안에 따로 있다.
    let sign = def.child_by_field_name("signature");
    if let Some(s) = sign.filter(|s| s.kind().ends_with("_signature")) {
        return bounds(s, text);
    }
    for c in def.named_children(&mut walk) {
        let kind = c.kind();
        let list = kind.starts_with("type_parameter") && !kind.contains("constraint");
        if !list
            && !matches!(
                kind,
                "where_clause" | "type_constraints" | "type_parameter_constraints_clause"
            )
        {
            continue;
        }
        let whole = text(c).trim();
        let inside = if list {
            whole
                .trim_start_matches(['<', '['])
                .strip_suffix(['>', ']'])
                .unwrap_or(whole)
        } else {
            whole.trim_start_matches("where").trim()
        };
        for one in flow::split_top(inside, ',') {
            let one = one.trim();
            let mut one = one;
            for w in ["in ", "out ", "const ", "reified ", "+", "-", "@"] {
                one = one.strip_prefix(w).unwrap_or(one).trim_start();
            }
            let end = one
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(one.len());
            let (name, rest) = one.split_at(end);
            let mut rest = rest.trim();
            for w in ["extends ", "super ", "<:", ":", "implements "] {
                rest = rest.strip_prefix(w).unwrap_or(rest).trim_start();
            }
            // `= Default`는 조건이 아니다.
            let rest = rest.split(" = ").next().unwrap_or("").trim();
            let rest = if rest.starts_with(['=', '?', '\'', '>']) {
                ""
            } else {
                rest
            };
            let each: Vec<String> = flow::split_top(rest, '+')
                .into_iter()
                .flat_map(|p| flow::split_top(p, '&'))
                .filter(|p| {
                    !p.trim().starts_with(['\'', '?'])
                        && !matches!(
                            p.trim(),
                            "any"
                                | "comparable"
                                | "class"
                                | "struct"
                                | "new()"
                                | "Sized"
                                | "Send"
                                | "Sync"
                        )
                })
                .filter_map(flow::type_name)
                .filter(|t| !t.is_empty() && !t.starts_with("#f"))
                .collect();
            let of = each.join("|");
            match out.iter_mut().find(|(n, _)| n == name) {
                Some((_, b)) if b.is_empty() => *b = of,
                Some(_) => {}
                None if !name.is_empty() => out.push((name.to_owned(), of)),
                None => {}
            }
        }
    }
    out
}

/// C#의 `where T : struct`.
fn constraints<'a>(def: Node, text: &impl Fn(Node) -> &'a str) -> Vec<String> {
    let mut walk = def.walk();
    def.named_children(&mut walk)
        .filter(|c| c.kind() == "type_parameter_constraints_clause")
        .map(|c| text(c).split_whitespace().collect())
        .collect()
}

fn only<'a>(lang: &Lang, outer: Option<Node>, text: &impl Fn(Node) -> &'a str) -> String {
    let Some(n) = outer.filter(|_| lang.name == "swift") else {
        return String::new();
    };
    let mut walk = n.walk();
    let rule = n
        .named_children(&mut walk)
        .find(|c| c.kind() == "type_constraints");
    rule.map_or(String::new(), |c| text(c).split_whitespace().collect())
}

/// 구문 밖에 적힌 담은 것의 이름. JavaScript와 Lua는 타입이 아니라 객체다.
fn owner_named(lang: &Lang, p: &str) -> Own {
    let p = p.trim();
    if lang.name == "cpp" {
        // `List<K, V>::Iterator`의 형 인자는 이름이 아니다.
        let mut depth = 0;
        let plain: String = p
            .chars()
            .filter(|c| {
                depth += i32::from(*c == '<');
                let keep = depth == 0;
                depth -= i32::from(*c == '>');
                keep
            })
            .collect();
        return Own::Name(
            plain
                .trim_start_matches(':')
                .replace(char::is_whitespace, ""),
        );
    }
    if matches!(lang.family, "js" | "lua") {
        Own::Object(p.to_owned())
    } else {
        Own::Name(flow::type_name(p).unwrap_or_else(|| p.to_owned()))
    }
}

/// Scala의 `implicit class O(s: T)`와 `extension (s: T)`에서 T.
fn scala_target<'a>(def: Node, ext: Node, text: &impl Fn(Node) -> &'a str) -> String {
    let params = def.child_by_field_name("class_parameters").unwrap_or(ext);
    let ty = params
        .named_child(0)
        .and_then(|p| p.child_by_field_name("type"));
    ty.and_then(|t| flow::type_name(text(t)))
        .unwrap_or_default()
}

fn in_attribute(shape: &Shape, n: Node) -> bool {
    let mut at = shape.of(n);
    while at != NONE {
        match shape.all[at].node.kind() {
            "attribute_item" | "inner_attribute_item" => return true,
            "token_tree" | "identifier" | "attribute" => at = shape.all[at].parent,
            _ => return false,
        }
    }
    false
}

/// Ruby에서 앞에 아무것도 없이 블록 안에 적은 `include M`이면 그 블록의 줄들.
fn mixed_in(lang: &Lang, shape: &Shape, areas: &[Region], n: Node) -> Option<(usize, usize)> {
    if lang.name != "ruby" || shape.info(n).func == NONE {
        return None;
    }
    let call = shape.parent(n).and_then(|p| shape.parent(p))?;
    if call.child_by_field_name("method").is_none()
        || call.child_by_field_name("receiver").is_some()
    {
        return None;
    }
    let f = shape.all[shape.info(n).func].node;
    // 함수 안이면 그 함수가 하는 일이다.
    let own = areas
        .get(shape.info(n).region)
        .is_some_and(|a| shape.of(a.node) >= shape.of(f));
    (matches!(f.kind(), "do_block" | "block") && !own)
        .then(|| (f.start_position().row + 1, f.end_position().row + 1))
}

/// 이 자리를 품은 정의와 놓인 곳.
fn inside(areas: &[Region], shape: &Shape, n: Node) -> (Option<usize>, usize) {
    let first = shape.info(n).region;
    let place = areas.get(first).map_or(0, |a| a.inside);
    let mut at = first;
    while let Some(a) = areas.get(at) {
        if a.def.is_some() {
            return (a.def, place);
        }
        at = shape.info(a.node).region;
    }
    (None, place)
}

/// C 계열에서 선언을 꾸미기만 하는 매크로를 같은 길이의 빈칸으로 지운다. 전처리를 하지 않으므로 남겨 두면
/// `class FOO_EXPORT Bar { … }`가 클래스로 읽히지 않는다. 매크로 이름은 대문자로만 쓰는 관례를 따른다.
fn without_macros(src: &str) -> std::borrow::Cow<'_, str> {
    static MACROS: LazyLock<[Regex; 6]> = LazyLock::new(|| {
        [
            // `class FOO_EXPORT Bar`
            r"\b(?:class|struct|union|enum)\s+([A-Z][A-Z0-9_]*_[A-Z0-9_]*(?:\([^()\n]*\))?)\s+[A-Za-z_]\w*\s*(?:final\s*)?[:{]",
            // 한 줄을 혼자 차지한 매크로
            r"(?m)^[ \t]*([A-Z][A-Z0-9_]{3,})[ \t]*$",
            // `FOO_API int f()`
            r"(?m)^[ \t]*((?:[A-Z][A-Z0-9]*_)*(?:EXPORTS?|API|EXTERN|PUBLIC|INLINE|DEPRECATED))[ \t]+[A-Za-z_]",
            // `typedef NS_ENUM(NSInteger, Kind) {` → `enum Kind {`
            r"(typedef\s+NS_(?:CLOSED_)?(?:ENUM|OPTIONS)\(\s*\w+\s*,)\s*\w+\s*(\))\s*\{",
            // `void f() const LOCKS_EXCLUDED(mu) {`
            r"\)\s*(?:const\s*)?(?:override\s*)?([A-Z][A-Z0-9]*_[A-Z0-9_]+(?:\([^()\n]*\))?)\s*(?:override\s*)?[{;]",
            // `int x GUARDED_BY(mu);`
            r"\w[ \t]+([A-Z][A-Z0-9]*_[A-Z0-9_]+\([^()\n]*\))\s*(?:=[^=\n]*)?;",
        ]
        .map(|r| Regex::new(r).expect("정규식이 맞다"))
    });
    let mut out: Option<Vec<u8>> = None;
    let code = LazyCell::new(|| without_directives(&bare_code(src)));
    for (i, re) in MACROS.iter().enumerate() {
        for c in re.captures_iter(src) {
            // 여러 줄에 나눠 적은 인자(`f(\n  MAX_SIZE\n)`)는 매크로 선언이 아니다.
            let whole = c.get_match();
            // 주석과 지시문은 코드가 아니다.
            let before = (i == 1)
                .then(|| code[..whole.start()].trim_end().chars().last())
                .flatten();
            let after = src[whole.end()..].trim_start().chars().next();
            if i == 1
                && (before.is_some_and(|c| !matches!(c, ';' | '{' | '}' | ':' | '/' | '>' | '"'))
                    || after.is_some_and(|c| matches!(c, ')' | ',')))
            {
                continue;
            }
            // `return FOO_BAR(x);`는 부르는 것이다.
            let word = src[..c.get(1).map_or(0, |m| m.start())]
                .trim_end()
                .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            // `if (x) LOG_ERROR(y);`도 부르는 것이다.
            if i == 4 && after_condition(&src[..=whole.start()]) {
                continue;
            }
            // `Foo MY_OBJ(1);`은 변수 선언이다. `int x GUARDED_BY(mu);`는 앞에 타입과 이름이 있다.
            if i == 5 {
                let start = c.get(1).map_or(0, |m| m.start());
                let head = src[..start]
                    .rsplit([';', '{', '}', '\n'])
                    .next()
                    .unwrap_or("");
                let words = head
                    .split(|c: char| c.is_whitespace() || matches!(c, '*' | '&'))
                    .filter(|w| {
                        !w.is_empty()
                            && !matches!(
                                *w,
                                "const"
                                    | "static"
                                    | "extern"
                                    | "constexpr"
                                    | "inline"
                                    | "mutable"
                                    | "volatile"
                            )
                    });
                if words.count() < 2 {
                    continue;
                }
            }
            if i == 5
                && matches!(
                    word,
                    "return"
                        | "else"
                        | "do"
                        | "case"
                        | "goto"
                        | "throw"
                        | "co_return"
                        | "co_await"
                        | "new"
                        | "delete"
                        | "typedef"
                        | ""
                )
            {
                continue;
            }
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

/// 지시문(`#…`, `\`로 이은 다음 줄까지)을 빈칸으로 바꾼 코드.
fn without_directives(bare: &str) -> String {
    let mut out = String::with_capacity(bare.len());
    let mut inside = false;
    for line in bare.split_inclusive('\n') {
        inside |= line.trim_start().starts_with('#');
        if inside {
            out.extend(line.bytes().map(|b| if b == b'\n' { '\n' } else { ' ' }));
        } else {
            out.push_str(line);
        }
        inside &= line.trim_end().ends_with('\\');
    }
    out
}

/// `)`로 끝난 앞부분이 `if (…)` 같은 조건인가.
fn after_condition(before: &str) -> bool {
    let mut depth = 0;
    let open = before.char_indices().rev().find(|(_, c)| {
        depth += i32::from(*c == ')') - i32::from(*c == '(');
        depth == 0
    });
    let head = open.map_or("", |(i, _)| before[..i].trim_end());
    let word = head.rsplit(|c: char| !c.is_alphanumeric()).next();
    matches!(word, Some("if" | "while" | "for" | "switch" | "constexpr"))
}

/// Kotlin 문법은 `class A { fun f() = 1 }`처럼 줄을 바꾸지 않고 닫은 클래스를 읽지 못한다. `}` 앞의 빈칸을 `;`로 바꾼다.
fn with_ends(src: &str) -> String {
    // 생성자를 다음 줄에 적은 안쪽 클래스를 문법이 읽지 못한다. 줄 수가 그대로이게 줄바꿈을 주석으로 감싼다.
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(class \w+(?:<[^\n{}]*>)?)\n(\s*(?:@\w+\s+)*(?:(?:private|internal|protected|public)\s+)?constructor\b)").unwrap()
    });
    let src = &*SPLIT.replace_all(src, "$1/*\n*/$2");
    let mut out = src.as_bytes().to_vec();
    let mut at = 0;
    for line in bare_code(src).split_inclusive('\n') {
        let b = line.as_bytes();
        for i in 1..b.len() {
            let before = line.get(..i).and_then(|l| l.trim().chars().last());
            if b[i] == b'}'
                && b[i - 1] == b' '
                && before.is_some_and(|c| !matches!(c, '{' | ';' | ',' | '>'))
            {
                out[at + i - 1] = b';';
            }
        }
        at += line.len();
    }
    String::from_utf8(out).unwrap_or_else(|_| src.to_owned())
}

/// `#ifdef __OBJC__`부터 그 짝(`#else`, `#endif`)까지를 뺀 줄들.
fn without_objc(src: &str) -> String {
    let mut out = String::new();
    // 빼는 중이면 그 안에서 열린 `#if`의 수.
    let mut inside: Option<usize> = None;
    for line in src.lines() {
        let word = line.trim_start().strip_prefix('#').map(str::trim_start);
        let word = word.unwrap_or("");
        match &mut inside {
            None if word.starts_with("if")
                && !word.contains('!')
                && !word.starts_with("ifndef")
                && word.contains("__OBJC__") =>
            {
                inside = Some(0)
            }
            None => {
                out.push_str(line);
                out.push('\n');
            }
            Some(n) if word.starts_with("if") => *n += 1,
            Some(0) if word.starts_with("el") || word.starts_with("endif") => inside = None,
            Some(n) if word.starts_with("endif") => *n -= 1,
            Some(_) => {}
        }
    }
    out
}

fn errors(t: &Tree) -> usize {
    fn count(n: Node) -> usize {
        if !n.has_error() {
            return 0;
        }
        let mut c = n.walk();
        usize::from(n.is_error() || n.is_missing()) + n.children(&mut c).map(count).sum::<usize>()
    }
    count(t.root_node())
}

/// 주석과 문자열 속을 빈칸으로 바꾼 코드. 길이와 줄은 그대로다.
fn bare_code(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = b.to_vec();
    let find = |from: usize, end: &str| {
        let from = from.min(b.len());
        let at = b[from..]
            .windows(end.len())
            .position(|w| w == end.as_bytes());
        at.map_or(b.len(), |k| from + k)
    };
    let mut i = 0;
    while i < b.len() {
        // 지울 곳(시작, 끝)과 이어서 볼 자리.
        let (from, to, next) = match b[i] {
            b'/' if b[i..].starts_with(b"//") => {
                let e = find(i, "\n");
                (i, e, e)
            }
            b'/' if b[i..].starts_with(b"/*") => {
                let e = (find(i + 2, "*/") + 2).min(b.len());
                (i, e, e)
            }
            b'"' if b[i..].starts_with(b"\"\"\"") => {
                let e = find(i + 3, "\"\"\"");
                (i + 3, e, e + 3)
            }
            // C++의 `R"x(…)x"`
            b'"' if i > 0 && b[i - 1] == b'R' && src[i..].contains('(') => {
                let open = find(i, "(");
                let e = find(open, &format!("){}\"", &src[i + 1..open]));
                (i + 1, e, find(e, "\"") + 1)
            }
            // 숫자 사이의 `'`는 자릿수를 나눈 것이다.
            q @ (b'"' | b'\'') if q == b'"' || i == 0 || !b[i - 1].is_ascii_alphanumeric() => {
                let plain = i > 0 && b[i - 1] == b'@';
                let mut e = i + 1;
                while e < b.len() && b[e] != q && b[e] != b'\n' {
                    e += if b[e] == b'\\' && !plain { 2 } else { 1 };
                }
                let e = e.min(b.len());
                (i + 1, e, e + 1)
            }
            _ => {
                i += 1;
                continue;
            }
        };
        out[from.min(to)..to]
            .iter_mut()
            .filter(|c| **c != b'\n')
            .for_each(|c| *c = b' ');
        i = next;
    }
    String::from_utf8(out).unwrap_or_else(|_| src.to_owned())
}

/// 식이나 선언의 중간을 가르는 `#if`를 첫 갈래만 남기고 지운다. 남겨 두면 그 뒤의 파일 전체가 잘못 읽힌다.
/// 갈래마다 온전한 문장이 든 것은 양쪽 정의가 다 필요하므로 그대로 둔다. 자리는 바뀌지 않는다.
fn without_branches(src: &str) -> Option<String> {
    struct Branch {
        /// 지시문 줄들과 그 사이의 갈래(시작, 끝).
        lines: Vec<(usize, usize)>,
        before: Option<char>,
    }
    let bare = bare_code(src);
    // 지시문을 뺀 코드의 마지막 글자.
    let code_end = |s: &str| {
        let mut directive = false;
        let mut last = None;
        for line in s.lines() {
            let code = line.trim();
            if !directive && !code.starts_with('#') {
                last = code.chars().last().or(last);
                continue;
            }
            directive = code.ends_with('\\');
        }
        last
    };
    let mut open: Vec<Branch> = Vec::new();
    let mut cut: Vec<(usize, usize)> = Vec::new();
    let mut alone: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    let mut last_code: Option<char> = None;
    let mut lines = bare.split_inclusive('\n');
    while let Some(line) = lines.next() {
        let (start, mut end) = (at, at + line.len());
        at = end;
        let Some(word) = line.trim_start().strip_prefix('#').map(str::trim_start) else {
            last_code = line.trim().chars().last().or(last_code);
            continue;
        };
        // `\`로 끝난 지시문은 다음 줄까지다.
        while bare[start..end].trim_end().ends_with('\\')
            && let Some(more) = lines.next()
        {
            end += more.len();
            at = end;
        }
        if word.starts_with("if") {
            open.push(Branch {
                lines: vec![(start, end)],
                before: last_code,
            });
        } else if word.starts_with("el") {
            if let Some(b) = open.last_mut() {
                b.lines.push((start, end));
            }
        } else if word.starts_with("endif")
            && let Some(mut b) = open.pop()
        {
            b.lines.push((start, end));
            let parts: Vec<(usize, usize)> = b.lines.windows(2).map(|w| (w[0].1, w[1].0)).collect();
            let whole =
                |c: Option<char>| c.is_none_or(|c| matches!(c, ';' | '}' | '{' | ':' | '>' | '"'));
            let balanced = |s: &str| {
                s.matches('{').count() == s.matches('}').count()
                    && s.matches('(').count() == s.matches(')').count()
            };
            // `:` 뒤는 생성자의 초기화 목록이거나 `public:`이다. 갈래가 `,`로 끝나면 앞의 것이다.
            // 줄 하나를 혼자 차지한 매크로는 문장이 아니다.
            let small = |s: usize, e: usize| bare[s..e].lines().count() < 30;
            for (s, e) in parts.iter().filter(|(s, e)| small(*s, *e)) {
                let mut from = *s;
                for line in bare[*s..*e].split_inclusive('\n') {
                    let t = line.trim();
                    let name = t.split('(').next().unwrap_or("");
                    let goes_on = bare[..from].trim_end_matches(['\n', '\r']).ends_with('\\');
                    let opens = bare[from + line.len()..].trim_start().starts_with('{');
                    if !goes_on
                        && !opens
                        && t.ends_with(')')
                        && t.contains('(')
                        && name.len() > 3
                        && name
                            .chars()
                            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                    {
                        alone.push((from, from + line.len()));
                    }
                    from += line.len();
                }
            }
            let single = |s: usize, e: usize| alone.iter().any(|(a, b)| *a >= s && *b == e);
            let broken = !whole(b.before)
                || parts.iter().any(|(s, e)| {
                    !whole(code_end(&bare[*s..*e])) && !single(*s, *e) || !balanced(&bare[*s..*e])
                });
            if broken {
                cut.extend(&b.lines);
                // `#if 0`의 첫 갈래는 쓰지 않는 코드다.
                let dead = bare[b.lines[0].0..b.lines[0].1]
                    .trim()
                    .trim_start_matches('#')
                    .trim()
                    == "if 0";
                let keep = usize::from(dead && parts.len() > 1);
                cut.extend(
                    parts
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != keep || dead && parts.len() == 1)
                        .map(|(_, p)| *p),
                );
            }
        }
    }
    cut.extend(alone);
    if cut.is_empty() {
        return None;
    }
    let mut buf = src.as_bytes().to_vec();
    for (s, e) in cut {
        buf[s..e]
            .iter_mut()
            .filter(|b| **b != b'\n')
            .for_each(|b| *b = b' ');
    }
    String::from_utf8(buf).ok()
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

/// 정의나 호출의 이름. R은 이름에 점을 쓴다.
fn segment(lang: &Lang, s: &str) -> String {
    if lang.name == "r" {
        s.trim().trim_matches('`').to_owned()
    } else {
        last_segment(s)
    }
}

/// 이름만 남긴다: 형 인자를 떼고 마지막 마디를 고른다(`a::B<T>` → `B`).
fn last_segment(s: &str) -> String {
    let s = s.trim().trim_start_matches(['*', '&', '@']);
    let s = s.split(['<', '(', '[', ' ', '\n']).next().unwrap_or("");
    s.rsplit(['.', ':', '\\']).next().unwrap_or("").to_owned()
}
