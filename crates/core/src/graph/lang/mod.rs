//! 언어 표와 파일 하나에서 정의·호출·import 뽑기(spec/03 3.11절).
//!
//! 언어 하나는 문법, `queries/*.scm`의 규칙, import를 읽고 파일로 푸는 방식(`Imports`)이다. 규칙의 캡처 이름:
//! - `@def.<종류>`와 `@name`: 정의와 그 이름. `@parent`: 정의를 담은 타입이 구문 밖에 있을 때 그 이름(Go 리시버, C++ `A::f`)
//! - `@scope`와 `@name`: 정의는 아니지만 안의 함수를 담는 곳(Rust `impl`, Swift `extension`). `@space`와 `@name`: 이름공간
//! - `@ext`: 이 정의(타입이면 그 안의 메서드)가 덧붙은 남의 타입(확장 함수). Rust 트레이트는 트레이트 자신이다
//! - `@static`: 타입 자체에 붙은 메서드. `@private`: 이 파일에서만 보이는 정의. `@split`: 여러 곳에 나눠 적는 타입
//! - `@call`과 `@recv`: 부른 이름과 그 앞(`x.f()`의 `x`). `@call.self`는 앞이 자기 자신, `@call.token`은 Rust 매크로 인자 안, `@call.result`는 돌려받은 함수를 부른 것(`f()()`의 뒤 인자들)
//! - `@extends`: 상속·구현한 이름. `@import`, `@package`, `@using`(이름공간을 통째로 연 것), `@lib`·`@lib.type`(Solidity `using … for`)
//! - 값의 흐름: `@var`(선언)·`@assign`(대입)·`@param`·`@field`와 그 `@type`·`@value`, `@returns`(적힌 반환 타입), `@ret`(돌려준 값)
//!   `@value.inner`는 감싼 것을 푼 값(`Some(x)`), `@value.item`은 목록의 원소, `@value.each`는 고리가 하나씩 꺼낸 것이다. 이름 뒤의 `.part`는 튜플에서 꺼낸 것, `@value.case`는 람다처럼 넘긴 `case`가 받은 것이다. `@vars`·`@assigns`와 `@values`는 여럿을 한 번에 적은 것이다
//! - `@export`(기본 내보내기)·`@export.all`(파일이 내놓는 값 하나), `@export.name`과 `@value`

mod cpp;
mod flow;
mod imports;
mod macros;
pub mod resolve;
mod shape;

pub(super) use flow::{BLOCK, OUT, TRAILING, split_top, type_name, written_arity};
pub(super) use imports::PART_OF;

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
        (
            &CPP,
            &[
                "cpp", "cc", "cxx", "hpp", "hh", "hxx", "inl", "ipp", "tpp", "tcc", "txx", "inc",
            ],
        ),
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
    let Some((_, ext)) = path.rsplit('/').next()?.rsplit_once('.') else {
        // `Eigen/Core`처럼 확장자가 없는 C++의 헤더. 색인할 때 내용을 보고 고른다.
        return Some(Source::Parsed(&CPP));
    };
    if let Some(l) = BY_EXT.get(ext) {
        return Some(Source::Parsed(l));
    }
    PLAIN_EXTS
        .iter()
        .find(|(e, _)| *e == ext)
        .map(|(_, n)| Source::Plain(n))
}

/// 경로만으로는 C 계열인지 모르는 것(`.inc`, 확장자가 없는 것)이면 그 내용을 봐야 한다.
pub fn needs_look(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.ends_with(".inc") || !name.contains('.')
}

/// 그런 파일의 내용이 C 계열인가. 주석이나 지시문으로 시작하는 것만 본다.
/// PHP는 `<?php`로, Makefile은 `# …`로 시작하고, 어셈블리는 `.text` 같은 지시문을 쓴다. 확장자가 없는 헤더는 다른 헤더를 넣는다.
pub fn is_fragment(path: &str, text: &str) -> bool {
    let first = text.trim_start();
    let words = [
        "//", "/*", "#if", "#include", "#define", "#pragma", "#undef",
    ];
    let asm = [".macro", ".text", ".global", ".globl", ".section", ".align"];
    let has =
        |all: &[&str]| (text.lines()).any(|l| all.iter().any(|w| l.trim_start().starts_with(w)));
    words.iter().any(|w| first.starts_with(w))
        && !has(&asm)
        && (path.ends_with(".inc") || has(&["#include"]))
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
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Expr {
    #[default]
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
    /// 실패했을 때의 값(Rust의 `Err(e)`에서 e).
    Failed(Box<Expr>),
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
    /// 이 값의 타입 자체. 앞을 생략한 `.make()`, `new()`의 앞에 온다.
    TypeOf(Box<Expr>),
    /// 이 호출(`Extracted::refs`의 순번)의 몇째 인자 자리에 와야 하는 값.
    Wanted(usize, usize),
    /// 이 함수 타입의 값이 몇째로 받는 것(`Consumer<A> c = a -> …`의 a).
    Taken(String, usize),
}

/// 타입에 이어 붙인 것이 이름을 찾는 차례에서 어디에 오는가.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum How {
    /// 상속하거나 구현했다.
    #[default]
    Parent,
    /// 섞었다. 자기 것 다음, 부모 것 앞이다(PHP의 `use T;`, Dart의 `with M`, Ruby의 `include M`).
    Mixed,
    /// 자기 것보다 앞이다(Ruby의 `prepend M`).
    Before,
    /// 타입 자체에 붙는다(Ruby의 `extend M`).
    OnType,
    /// 이 타입에만 섞을 수 있다고 적은 것이다. 상속한 것은 아니지만 그 이름을 쓴다(Dart의 `mixin M on A`, Scala의 `self: A =>`).
    Needs,
    /// 모양만 맞추겠다고 적었다(Dart 클래스의 `implements I`). I에 적은 몸통은 물려받지 않는다.
    Faced,
    /// 이 모듈을 섞은 타입 자체에 붙는다(Ruby의 `included`).
    Hook,
    /// 매크로가 구현해 준다(Rust의 `#[derive(T)]`). 우리 것이 아니면 구현한 것이 아니라 매크로의 이름일 뿐이다.
    Derived,
}

/// 기호로 부른 것. 우리가 정한 연산자일 때만 호출이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Op {
    /// 적은 정의.
    pub from: Option<usize>,
    pub place: usize,
    pub line: usize,
    /// 부를 수 있는 이름들. 앞의 것이 먼저다(`+=`는 `plusAssign`, 없으면 `plus`).
    pub names: Vec<String>,
    /// 연산자를 가진 쪽.
    pub on: Expr,
    pub with: Vec<Arg>,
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
    /// Swift의 `extension Box where T: Shape` 안이면 그 조건. Rust에서 튜플에 구현한 것이면 형 매개변수의 조건, `&A`에 구현한 것이면 `&`.
    pub only: String,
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
    /// C++에서 받을 수 있는 인자의 가장 큰 수. 끝이 없거나 모르면 `None`이다.
    pub most: Option<usize>,
    /// 첫 목록 뒤에 이어 적은 목록(Scala의 `(implicit s: S)`)에 든 매개변수의 수.
    pub later: usize,
    /// Scala의 `case class`. 적지 않아도 `apply`가 있다.
    pub cased: bool,
    /// 마지막 매개변수가 몇 개든 받는다.
    pub variadic: bool,
    /// 자기 자신을 첫 매개변수로 받는다.
    pub takes_self: bool,
    /// Swift의 `async`를 적었다.
    pub waits: bool,
    /// 적힌 반환 타입. 타입 별칭이면 가리키는 타입이다.
    pub returns: Option<String>,
    /// C++에서 돌려준다고 적은 그대로의 타입(`const A*`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub written: String,
    /// C++의 템플릿에 매크로로 적은 조건(`template <class T, MY_ENABLE_IF(…)>`). 빈칸은 뺀다.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub wants: String,
    /// C 계열의 매크로가 받은 것을 그대로 내놓으면(`#define T(x) L ## x`) 몇째 것인지와 거치는 매크로.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same: Option<(usize, String)>,
    /// C++의 매크로가 만드는 함수가 받는 것: 매크로의 몇째 인자가 그 이름인지와 타입.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heads: Vec<(usize, String)>,
    /// 돌려준 값들.
    pub ret: Vec<Expr>,
    /// 형 매개변수의 수. C#의 오버로드를 가른다.
    pub types: usize,
    /// 매개변수마다 적힌 글자와 형 매개변수의 조건. 타입 이름만 같은 오버로드(`int`와 `int*`)를 한 함수로 보지 않게 한다.
    pub sign: Vec<String>,
    /// 딸린 블록에 넘기는 값들(Ruby의 `yield a, b`).
    pub yields: Vec<Vec<Expr>>,
    /// C의 `#if` 안에서만 정한 매크로다. 조건이 맞지 않으면 이름이 같은 함수를 부른다.
    #[serde(default)]
    pub guarded: bool,
    /// 어느 파일에서나 이름만으로 보인다(TypeScript의 `declare global { … }`).
    #[serde(default)]
    pub wide: bool,
    /// 형 매개변수 이름.
    pub generics: Vec<String>,
    /// Rust의 형 매개변수마다 적은 기본값(`E = Error`의 `Error`). 없으면 빈 글자다.
    #[serde(default)]
    pub defaults: Vec<String>,
    /// 괄호 없이 필드처럼 읽는 메서드.
    pub getter: bool,
    /// `if`나 `try`의 갈래 안에 적었다. 뒤에 다시 적은 것이 앞의 것을 덮는다고 말할 수 없다.
    pub branch: bool,
    /// 형 매개변수마다 적은 조건(`T: Shape`의 `Shape`). 없으면 빈 글자다.
    pub bounds: Vec<String>,
    /// Swift의 `extension Box where T: Shape`에 적은 조건. Rust의 `impl T for A`에 적은 트레이트.
    pub only: String,
    /// Rust에서 담은 `impl`이 시작하는 자리.
    #[serde(default)]
    pub block: Option<usize>,
    /// 매크로가 넘겨받은 코드를 그대로 쓰는가. 일부만 쓰거나 알 수 없으면 `None`이다.
    pub keeps: Option<bool>,
    /// 매크로가 받는 인자의 수와, 인자마다 그 코드를 쓰는가.
    pub arms: Vec<(usize, Vec<Option<bool>>)>,
    /// C 계열 구조체의 필드 이름과 Scala 클래스의 머리에 적은 매개변수를 적은 차례대로. 이름이 없는 것은 빈 글자다.
    pub members: Vec<String>,
    /// 이 정의가 있는 조건(`cfg(unix)`).
    pub target: Option<String>,
}

impl Def {
    /// 매크로가 이 자리에 넘긴 코드를 쓰는가. 알 수 없으면 `None`이다.
    pub fn takes_code(&self, at: Option<(usize, usize)>) -> Option<bool> {
        let Some((i, n)) = at else { return self.keeps };
        let mut each = self.arms.iter().filter(|(m, _)| *m == n).map(|(_, a)| a[i]);
        match each.next() {
            Some(first) => first.filter(|_| each.all(|k| k == first)),
            None => self.keeps,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefKind {
    #[default]
    Call,
    Extends,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Arg {
    /// 이름을 붙여 넘긴 인자의 이름.
    pub name: Option<String>,
    pub value: Expr,
    /// 그 자리에 적은 함수(람다)가 받는 인자의 수.
    pub arity: Option<usize>,
    /// 그 자리에 적은 함수(람다)가 돌려주는 값.
    pub gives: Vec<Expr>,
    /// 주소를 넘겼으면 1, 가리키는 것을 넘겼으면 -1. C#에서는 `ref`나 `out`을 붙였으면 1.
    pub points: i8,
    /// 목록을 풀어 넘겼다(`f(...xs)`). 뒤의 인자가 몇째인지 알 수 없다.
    pub spread: bool,
    /// 이름을 적은 것이 그 이름의 함수를 뜻할 수 있다. Java에서는 `this::run`만 그렇다.
    pub refers: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    /// 괄호 뒤에 붙인 블록이 돌려주는 값(Ruby).
    pub gives: Vec<Expr>,
    /// 람다나 블록 안에 적었다.
    pub boxed: bool,
    /// 자기 자신을 첫 인자로 직접 넘기는 문법으로 불렀다(Lua의 `A.f(self)`).
    pub explicit_self: bool,
    /// Swift의 `await` 안에서 불렀다.
    pub waits: bool,
    /// 적어 넘긴 형 인자의 수(`f<int>()`). C#에서만 센다.
    pub types: usize,
    /// 적어 넘긴 형 인자(`make_unique<A>()`의 A).
    pub given: Vec<String>,
    /// 매크로로 불렀다(Rust의 `f!()`).
    pub bang: bool,
    /// `new`로 만들었다. 이 언어들에서 `new T()`와 `T()`는 다른 것을 부른다.
    pub made: bool,
    /// C#의 `[Key("a")]`다. `KeyAttribute`를 줄여 적을 수 있다.
    #[serde(default)]
    pub mark: bool,
    /// `new` 없이 타입의 값을 만든 것(`T { … }`, C++의 `T x(…)`).
    pub lit: bool,
    /// Objective-C의 `<P>`에 적은 규약이다. 이름이 같은 클래스가 아니다.
    pub protocol: bool,
    /// 매크로에 넘긴 코드 안에 적은 것이면 그 매크로를 부른 것(`Extracted::refs`의 순번).
    pub via: Option<usize>,
    /// 그 매크로의 몇째 인자 안이고, 매크로가 받은 인자가 몇인가.
    pub via_arg: Option<(usize, usize)>,
    /// Rust의 `<A as T>::f()`에 적은 트레이트.
    pub by: Option<String>,
    /// 함수나 타입이 아닌 블록 안에서 섞은 것이면(Ruby의 `describe "x" do include M`) 그 블록의 처음과 끝.
    pub block: Option<(usize, usize)>,
    /// 상속이면 어떻게 이어 붙였는가.
    pub how: How,
    /// 가리키는 것에 불렀다(C++의 `p->f()`).
    pub arrow: bool,
    /// 파일에서 몇째 글자인가.
    pub at: usize,
    /// 이 이름을 쓴 정의(`Extracted::defs`의 순번). 파일 맨 바깥이면 `None`.
    pub from: Option<usize>,
    pub place: usize,
    pub line: usize,
}

/// 변수나 매개변수 하나. 자리에 따라 살아 있는 값이 다르면 그 자리의 값만 담은 것을 따로 둔다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub name: String,
    pub ty: Option<String>,
    pub values: Vec<Expr>,
    /// 담은 것이 모두 람다면 그것들이 돌려주는 값.
    #[serde(default)]
    pub gives: Vec<Expr>,
    /// 매개변수로 받은 값이 살아 있으면 그 매개변수의 순번.
    pub param: Option<usize>,
    pub place: usize,
    /// 이 변수에 함수를 붙였을 때 그것을 담은 곳의 이름(`Own::Object`). JavaScript와 Lua에만 있다.
    pub key: Option<String>,
    /// C 계열의 포인터.
    pub pointer: bool,
    /// C++에서 `const`를 붙여 선언했다.
    pub fixed: bool,
    /// C 계열에서 원소가 포인터인 것(`A* xs[3]`, `A** xs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub each: bool,
    /// 남은 인자를 모두 받는다. `ty`는 하나하나의 타입이고 변수에 든 것은 그 목록이다.
    pub rest: bool,
    /// Ruby의 `&block`.
    pub block: bool,
    /// 함수 안에서 `this.x`에 넣은 것. Dart에서 `this.x`로 적은 매개변수도 그렇다.
    pub field: bool,
    /// 무엇이든 담는 타입(`object`)이라고 적었다. 오버로드를 고를 때는 담은 것이 아니라 이 타입이다.
    pub any: bool,
}

/// 타입의 필드 하나. 파일 맨 바깥의 변수면 `place`에 `own`이 없다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub place: usize,
    pub name: String,
    pub ty: Option<String>,
    pub value: Expr,
    /// C++에서 적은 그대로의 타입(`const A*`). 열거형의 값이면 `enum`이다.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub written: String,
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
    /// 앞이름을 붙여 들여올 때 이것들만 보인다(Dart의 `as p show f`).
    pub only: Vec<String>,
    /// 함수 안에 적었다.
    pub nested: bool,
    /// 이름으로 찾지 않고 바로 가리킨 파일과 그 조건(Rust의 `#[path = "x.rs"]`, `#[cfg_attr(unix, path = "u.rs")]`).
    pub file: Vec<(String, Option<String>)>,
    /// 다른 파일을 이 파일의 안으로 넣은 것이다(Rust의 `mod m;`).
    pub module: bool,
    /// 이 조건에서만 넣는다(`#[cfg(unix)] mod m;`).
    pub cond: Option<String>,
    /// 갈래 안에 적었다(`if … : from a import f`).
    pub branch: bool,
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
    /// `import.meta.glob`의 무늬들과 적은 줄. `!`로 시작하는 것은 뺄 것이다.
    pub globs: Vec<(Vec<String>, usize)>,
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
    /// C++에서 이름공간을 뜻하는 매크로와 그 이름공간(`#define NS_BEGIN namespace a {`의 `a`). 다른 파일에서 쓴다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opens: Vec<(String, String)>,
    /// C++에서 몸통 없이 선언만 한 함수: (클래스, 이름, 받는 타입의 글자, 기본값의 수). 몸통에는 기본값을 다시 적지 않는다.
    /// 클래스 안의 것은 기본값이 있는 것만 적는다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defaults: Vec<(Option<String>, String, Vec<String>, usize)>,
    /// 파일 전체의 패키지·이름공간. 구분은 `.`으로 맞춘다.
    pub package: Option<String>,
    /// 내보낸 것만 밖에서 보이는 파일(JavaScript의 모듈).
    pub module: bool,
    /// 호출의 인자가 아닌 자리에서 값으로 넘긴 함수(`onClick={go}`, C#의 `x.Click += Go`): (적은 정의, 놓인 곳, 값, 줄).
    pub hands: Vec<(Option<usize>, usize, Expr, usize)>,
    /// 기호로 부른 것(`a + b`, `a[1]`).
    pub ops: Vec<Op>,
    /// 필드에 넣은 함수(`ops.read = go`): (놓인 곳, 담은 것, 필드, 넣은 것).
    pub stores: Vec<(usize, Expr, String, Expr)>,
    /// PHP의 `B::f insteadof A`, `A::f as g`: (놓인 곳, 고른 트레이트, 그 메서드, 이 이름으로).
    pub adapts: Vec<(usize, Option<String>, String, String)>,
    /// C++의 클래스 안에 적은 `using Base::f;`: (놓인 곳, `Base`, `f`).
    pub joins: Vec<(usize, String, String)>,
    /// C++의 `using ns::f;`: (`ns`, `f`).
    pub picks: Vec<(String, String)>,
    /// C++의 `namespace a = b::c;`: (`a`, `b.c`).
    pub nicks: Vec<(String, String)>,
    /// C++에서 함수 밖에 적어 이 파일을 넣은 곳에서도 보이는 것. `namespace n { using namespace a; }`의 (`n`, `a`)와
    /// `namespace n { namespace a = b; }`의 (`n.a`, `b`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_using: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_nicks: Vec<(String, String)>,
    /// Python의 `__all__`. 셈해서 만든 것이면 무엇이 들었는지 몰라 `*`를 담는다.
    pub all: Option<Vec<String>>,
    /// 이름만 바꾼 메서드(Ruby의 `alias new old`): (놓인 곳, 새 이름, 원래 이름, 줄).
    pub renames: Vec<(usize, String, String, usize)>,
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
    /// JavaScript의 객체면 그 바깥. 객체에 바로 적은 식의 `this`는 바깥의 것이다.
    outside: Option<usize>,
    /// 화면에 보이는 이름.
    label: String,
}

/// 이름 앞에 적힌 것의 구문. 변수를 푼 뒤에 `Expr`로 바꾼다.
#[derive(Clone, Copy)]
enum Recv<'t> {
    SelfRef,
    Super,
    /// C++의 `::f()`.
    Global,
    /// 앞을 생략했다(Swift의 `.make()`, C#의 `new()`). 그 자리에 와야 하는 타입에 부른 것이다.
    Shorthand(Node<'t>),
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
    let mut blanked = Vec::new();
    let spaced = (lang.imports == Imports::Include)
        .then(|| with_spaces(src, !path.ends_with(".c") && lang.name != "objc"))
        .flatten();
    let opens = match lang.imports {
        Imports::Include => space_macros(src),
        _ => Vec::new(),
    };
    let src = spaced.as_deref().unwrap_or(src);
    // 뒤에서 지우는 것은 길이가 그대로라 자리로 원래 글자를 찾을 수 있다.
    let original = src;
    let src = &*if lang.imports == Imports::Include {
        let plain = without_macros(src);
        let plain = match before_spaces(&plain) {
            Some((s, names)) => {
                blanked = names;
                s.into()
            }
            None => plain,
        };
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
    // `cfg_os! { mod sys; … }`처럼 항목을 감싼 매크로는 안을 그대로 읽는다.
    let opened;
    let mut wrappers = Vec::new();
    let mut src = src;
    if lang.name == "rust" {
        // 펼친 안에 또 매크로가 있을 수 있다.
        let mut plain: Option<String> = None;
        for _ in 0..8 {
            let code = plain.as_deref().unwrap_or(src);
            let Some((next, names)) = macros::open(tree.root_node(), code, &|s| parse(lang, s))
            else {
                break;
            };
            let Some(again) = parse(lang, &next) else {
                break;
            };
            tree = again;
            wrappers.extend(names);
            plain = Some(next);
        }
        if let Some(p) = plain {
            opened = p;
            src = &opened;
        }
    }
    wrappers.sort_by_key(|w: &macros::Opened| w.inside.len());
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
            && (errors(&t) <= errors(&tree) || only_cpp(src))
        {
            (lang, tree) = (l, t);
        }
    }
    let readable;
    let wrong = |t: &Tree| errors(t) + misread(t.root_node());
    let assigns = lang.name == "cpp" && cpp::assigns(src);
    if lang.name == "cpp"
        && (assigns || wrong(&tree) > 0)
        && let Some((s, names)) = cpp::readable(src)
        && let Some(t) = parse(lang, &s)
        && wrong(&t) < wrong(&tree) + usize::from(assigns)
        && broken(t.root_node()) <= broken(tree.root_node())
    {
        (readable, tree) = (s, t);
        src = &readable;
        blanked.extend(names);
    }
    let alone;
    if lang.imports == Imports::Include
        && tree.root_node().has_error()
        && let Some((s, names)) = without_lone_macros(src)
        && let Some(t) = parse(lang, &s)
        && errors(&t) < errors(&tree)
    {
        (alone, tree) = (s, t);
        src = &alone;
        blanked.extend(names);
    }
    let braced;
    if lang.name == "cpp"
        && let Some(s) = with_braces(tree.root_node(), src)
        && let Some(t) = parse(lang, &s)
    {
        tree = t;
        braced = s;
        src = &braced;
    }
    let fixed;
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
    // R의 `local({ … })`은 안에서 정한 이름이 밖에서 보이지 않는다.
    let local = |n: Node| {
        lang.name == "r"
            && n.kind() == "braced_expression"
            && n.parent()
                .and_then(|a| a.parent())
                .and_then(|l| l.parent())
                .and_then(|c| c.child_by_field_name("function"))
                .is_some_and(|f| text(f) == "local")
    };
    let mut shape = Shape::new(tree.root_node(), lang.name == "ruby", local);

    // 같은 자리에 규칙이 여럿 맞으면 앞에 적은 규칙이 이긴다(정의), 앞이 적힌 쪽이 이긴다(호출).
    let mut regions: BTreeMap<usize, Found> = BTreeMap::new();
    let mut calls: BTreeMap<usize, (Node, Option<Recv>)> = BTreeMap::new();
    let mut extends: BTreeMap<usize, Node> = BTreeMap::new();
    let mut import_nodes: BTreeMap<usize, Node> = BTreeMap::new();
    let mut libs: Vec<(Node, Node)> = Vec::new();
    let mut setters: std::collections::HashSet<usize> = Default::default();
    // 이름 없이 부른 것(`f()()`).
    let mut nameless: std::collections::HashSet<usize> = Default::default();
    let mut flags: HashMap<usize, Flags> = HashMap::new();
    let mut renames: Vec<(Node, Node)> = Vec::new();
    let mut flow = flow::Captured::default();
    let mut out = Extracted {
        opens,
        lang: lang.name.to_owned(),
        module: lang.family == "js" && is_module(tree.root_node(), &text),
        target: target::of_file(lang, path, src),
        places: vec![Place::default()],
        all: (lang.name == "python")
            .then(|| public_names(tree.root_node(), &text))
            .flatten(),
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
                    "name.path" => {
                        let (scope, last) = innermost(n);
                        parent = scope.map(|s| flow::scope_path(&shape, s, bytes));
                        name = Some(last);
                    }
                    "call.path" => recv = innermost(n).0.map(Recv::Node),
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
                        // `typedef struct tag { … } Name;`, `using Name = struct tag { … };`은 tag의 다른 이름이다.
                        let of = n.child_by_field_name("type").unwrap_or(n);
                        let tag = of
                            .child_by_field_name("name")
                            .filter(|_| of.child_by_field_name("body").is_some());
                        alias = flow::type_name(text(tag.unwrap_or(n))).filter(|t| !t.is_empty());
                        // `typedef unsigned int Name;`
                        if let Some(n) = [n, of]
                            .iter()
                            .find(|n| lang.family == "c" && n.kind() == "sized_type_specifier")
                        {
                            alias = Some(flow::sized(text(*n)));
                        }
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
            let mut renamed: (Option<Node>,) = (None,);
            flow.take(
                m.captures()
                    .iter()
                    .map(|c| (names[c.index as usize], c.node)),
            );
            for c in m.captures() {
                let (mut cap, mut n) = (names[c.index as usize], c.node);
                if cap == "call.path" {
                    n = innermost(n).1;
                    // `typename T::template f<A>()`처럼 이름이 아닌 것은 뺀다.
                    if !n.kind().ends_with("identifier") {
                        continue;
                    }
                    cap = if recv.is_some() {
                        "call"
                    } else {
                        "call.global"
                    };
                }
                match cap {
                    cap @ ("call" | "call.self" | "call.token" | "call.set" | "call.super"
                    | "call.global" | "call.short" | "call.result") => {
                        if cap == "call.result" {
                            nameless.insert(n.start_byte());
                        }
                        // Ruby의 `x.name = v`는 `name=`을 부른다.
                        if cap == "call.set" {
                            setters.insert(n.start_byte());
                        }
                        let up = shape.parent(n).filter(|_| lang.name == "swift");
                        let index = cap == "call.result" && text(n).starts_with('[');
                        if up.is_some_and(swift_index) || index {
                            continue;
                        }
                        // `__attribute__((format(printf, 1, 2)))`는 부르는 것이 아니다.
                        if lang.family == "c" {
                            let mut up = shape.parent(n);
                            while up.is_some_and(|p| {
                                matches!(p.kind(), "call_expression" | "argument_list")
                            }) {
                                up = up.and_then(|p| shape.parent(p));
                            }
                            if up.is_some_and(|p| p.kind().starts_with("attribute")) {
                                continue;
                            }
                        }
                        // `Args::default()`의 `default`는 매크로 안에서 이름이 아니라 예약어로 읽힌다.
                        let n = if cap == "call.token"
                            && let Some(k) = n.next_sibling().and_then(|s| s.next_sibling())
                            && k.kind() == "default"
                            && k.next_sibling().is_some_and(|a| a.kind() == "token_tree")
                        {
                            k
                        } else {
                            n
                        };
                        // `parse::<i32>()`의 형 인자 뒤에 괄호가 있는가.
                        let typed = n.next_sibling().is_some_and(|s| s.kind() == "::");
                        if cap == "call.token" && typed && token_args(n).is_none() {
                            continue;
                        }
                        // `#[cfg(all(…))]`의 `all`은 부르는 것이 아니다.
                        // 매크로에 넘기는 표시(`@arg (x)`)는 부르는 것이 아니다.
                        if cap == "call.token" && n.prev_sibling().is_some_and(|p| p.kind() == "@")
                        {
                            continue;
                        }
                        if cap == "call.token" && in_attribute(&shape, n) {
                            continue;
                        }
                        let recv = match cap {
                            "call.self" => Some(Recv::SelfRef),
                            "call.super" => Some(Recv::Super),
                            "call.global" => Some(Recv::Global),
                            "call.short" => Some(Recv::Shorthand(n)),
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
                    "declares" => {
                        // `static` 선언은 이 파일의 것이다.
                        let far = std::iter::successors(n.parent(), Node::parent)
                            .find(|p| p.kind() == "declaration")
                            .is_none_or(|p| {
                                let mut walk = p.walk();
                                !p.children(&mut walk).any(|c| {
                                    c.kind() == "storage_class_specifier" && text(c) == "static"
                                })
                            });
                        if far {
                            out.declares.push(text(n).to_owned());
                        }
                    }
                    "extends" => {
                        extends.insert(n.start_byte(), n);
                    }
                    "glob" => {
                        let globs = imports::globs(n, bytes);
                        out.globs.push((globs, n.start_position().row + 1));
                    }
                    "import" => {
                        import_nodes.insert(n.start_byte(), n);
                    }
                    "using.name" => {
                        if let Some((q, f)) = text(n).rsplit_once("::") {
                            let all = opened_from(n, q, &text).into_iter();
                            out.picks.extend(all.map(|q| (q, f.to_owned())));
                        }
                    }
                    "using" => {
                        let all = opened_from(n, text(n), &text);
                        if let Some(ns) = n.parent().and_then(|p| enclosing(p, &text)) {
                            let all = all.iter().map(|a| (ns.clone(), a.clone()));
                            out.shared_using.extend(all);
                        }
                        out.using.extend(all);
                    }
                    "alias.new" => renamed.0 = Some(n),
                    "alias.old" => {
                        if let Some(new) = renamed.0.take() {
                            renames.push((new, n));
                        }
                    }
                    "package" => {
                        let p = text(n).trim().trim_start_matches("package").trim();
                        let p = p.trim_end_matches(';').replace('\\', ".");
                        // Scala는 `package a`와 `package b`를 이어 적기도 한다.
                        out.package = Some(match out.package.take() {
                            Some(old) if lang.name == "scala" => {
                                // `package object p`와 `package p { … }`를 한 파일에 나란히 적기도 한다.
                                if last_segment(&old) == p && !out.outer.is_empty() {
                                    old
                                } else {
                                    let all = joined(&old, &p);
                                    out.outer.push(old);
                                    all
                                }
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
    // Ruby에서 변수가 아닌 이름은 어디에 적었든 부르는 것이다.
    if lang.name == "ruby" {
        let local = flow.locals(lang, &shape, bytes);
        for i in shape.all.iter().filter(|i| i.node.kind() == "identifier") {
            let n = i.node;
            if calls.contains_key(&n.start_byte()) || !ruby_value(&shape, n) {
                continue;
            }
            let mut func = i.func;
            let known = loop {
                if local.contains(&(func, text(n).to_owned())) {
                    break true;
                }
                match shape.all.get(func) {
                    // `def` 안에서는 바깥의 변수가 보이지 않는다.
                    Some(f) if !f.node.kind().ends_with("method") => func = f.func,
                    _ => break false,
                }
            };
            if !known {
                calls.insert(n.start_byte(), (n, None));
            }
        }
    }
    let mut found: Vec<Found> = regions.into_values().collect();
    // `companion object`는 이름을 적기도 하고 빼기도 한다. 적었으면 그것이다.
    let named: std::collections::HashSet<usize> = found
        .iter()
        .filter(|f| f.node.kind() == "companion_object" && f.node != f.name)
        .map(|f| f.node.id())
        .collect();
    found.retain(|f| f.node != f.name || !named.contains(&f.node.id()));
    for f in &mut found {
        f.flags = flags.get(&f.name.start_byte()).copied().unwrap_or_default();
    }
    // 함수 안의 변수에 붙인 것은 그 함수의 것이다.
    if matches!(lang.family, "js" | "lua") {
        let local = flow.locals(lang, &shape, bytes);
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
    let (areas, by_name) = place_regions(lang, found, &mut shape, bytes, original, &mut out);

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
            i.branch = lang.name == "python" && in_branch(&shape, n);
            if !nested && i.local.is_some() {
                i.space.clone_from(&space);
            }
        }
        if nested {
            flow.imported.push((n, before..out.imports.len()));
        } else if matches!(lang.family, "js" | "lua") && out.imports.len() == before + 1 {
            flow.brought.push((n, before));
        }
    }
    // PHP의 `f(...)`는 부른 것이 아니다.
    calls.retain(|_, (n, _)| !(lang.name == "php" && shape.parent(*n).is_some_and(first_class)));
    for (n, _) in calls.values() {
        let (from, place) = inside(&areas, &shape, *n);
        out.refs.push(Ref {
            protocol: false,
            kind: RefKind::Call,
            name: match setters.contains(&n.start_byte()) {
                true => format!("{}=", text(*n)),
                false if nameless.contains(&n.start_byte()) => String::new(),
                // Ruby의 `f.(x)`
                false if n.kind() == "argument_list" => "call".to_owned(),
                false => segment(lang, text(*n)),
            },
            recv: None,
            local: None,
            implicit: None,
            args: Vec::new(),
            boxed: shape.info(*n).func != NONE
                && !shape.all[shape.info(*n).func]
                    .node
                    .kind()
                    .ends_with("method"),
            gives: Vec::new(),
            explicit_self: false,
            waits: waits(lang, *n),
            given: Vec::new(),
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
            lit: flow::maker(&shape, *n).is_some(),
            mark: lang.name == "csharp" && is_mark(&shape, *n),
            made: flow::maker(&shape, *n).is_some()
                || lang.name == "csharp" && is_mark(&shape, *n)
                || matches!(lang.name, "scala" | "java" | "csharp" | "php" | "cpp") && {
                    let up = shape.parent(*n);
                    let up = up
                        .filter(|p| {
                            matches!(
                                p.kind(),
                                "generic_type"
                                    | "generic_name"
                                    | "qualified_name"
                                    | "qualified_identifier"
                                    | "template_type"
                            )
                        })
                        .and_then(|p| shape.parent(p))
                        .or(up);
                    // C++의 `new a::b::T<int>()`
                    let up = std::iter::successors(up, |p| shape.parent(*p))
                        .find(|p| !matches!(p.kind(), "qualified_identifier" | "template_type"));
                    up.is_some_and(|p| {
                        matches!(
                            p.kind(),
                            "instance_expression" | "object_creation_expression" | "new_expression"
                        )
                    })
                },
            via: None,
            via_arg: None,
            by: None,
            block: None,
            how: How::Parent,
            arrow: shape
                .parent(*n)
                .and_then(|p| p.child_by_field_name("operator"))
                .is_some_and(|o| o.kind() == "->"),
            at: n.start_byte(),
            from,
            place,
            line: n.start_position().row + 1,
        });
    }
    for (at, name) in blanked {
        out.refs.push(Ref {
            name,
            at,
            line: src[..at].matches('\n').count() + 1,
            ..Ref::default()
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
    // 구현 파일에 적은 매크로는 그 파일에서만 보인다.
    let source = |p: &str| {
        let end = p.rsplit('.').next().unwrap_or("");
        matches!(end, "c" | "cc" | "cpp" | "cxx" | "m" | "mm")
    };
    if lang.family == "c" && source(path) {
        let macros = out.defs.iter_mut().filter(|d| d.kind == DefKind::Macro);
        macros.for_each(|d| d.private = true);
    }
    let recvs: Vec<_> = calls.into_values().collect();
    flow.resolve(lang, bytes, &shape, &areas, &by_name, &recvs, &mut out);
    let called = recvs.len();
    let first = out.refs.len();

    // 안을 펼쳐 읽은 매크로도 부른 것이다. 좁은 것부터 보아 가장 가까운 매크로에 건다.
    for w in wrappers {
        let i = out.refs.len();
        let list = (tree.root_node())
            .descendant_for_byte_range(w.inside.start.saturating_sub(1), w.inside.end + 1);
        let list = list.filter(|l| l.kind().ends_with("_expression"));
        let n = list.map_or(0, |l| l.named_child_count());
        for (k, r) in out.refs.iter_mut().enumerate() {
            let named = k < called || k >= first;
            if named && r.via.is_none() && w.inside.contains(&r.at) {
                r.via = Some(i);
                r.via_arg = list.and_then(|l| {
                    let at = |k: &usize| {
                        let c = l.named_child(*k as u32);
                        c.is_some_and(|c| c.byte_range().contains(&r.at))
                    };
                    (0..n).find(at).map(|k| (k, n))
                });
            }
        }
        let at = w.inside.start.saturating_sub(1);
        let (from, place) = list.map_or((None, 0), |l| inside(&areas, &shape, l));
        // 함수 안에서 정한 매크로는 그 함수 안에서만 보인다.
        let holder = |d: &Def| {
            from.is_some_and(|x| (out.defs[x].line..=out.defs[x].end_line).contains(&d.line))
        };
        let local = (out.defs.iter())
            .rposition(|d| d.kind == DefKind::Macro && d.nested && d.name == w.name && holder(d));
        let (path, name) = match w.name.rsplit_once("::") {
            Some((p, n)) => (Some(p.to_owned()), n.to_owned()),
            None => (None, w.name),
        };
        out.refs.push(Ref {
            name,
            recv: path.map(Expr::Path),
            local: local.map(|d| Expr::Def(d, String::new())),
            line: w.line,
            bang: true,
            at,
            from,
            place,
            ..Ref::default()
        });
    }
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
        // `#[derive(T)]`는 바로 뒤에 적은 타입에 건다.
        let mut item = shape
            .all
            .get(shape.of(n))
            .and_then(|_| {
                std::iter::successors(Some(n), |x| x.parent())
                    .take(4)
                    .last()
            })
            .filter(|a| a.kind() == "attribute_item");
        let derived = item.is_some();
        while let Some(i) =
            item.filter(|i| i.kind().ends_with("comment") || i.kind() == "attribute_item")
        {
            item = i.next_named_sibling();
        }
        let from = match item.and_then(|i| i.child_by_field_name("name")) {
            Some(name) => by_name.get(&name.id()).copied(),
            None if derived => continue,
            None => from,
        };
        let whole = text(n).trim().trim_start_matches("::");
        out.refs.push(Ref {
            protocol: lang.name == "objc"
                && shape.parent(n).is_none_or(|p| {
                    p.child_by_field_name("superclass")
                        .is_none_or(|x| x.id() != n.id())
                }),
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
            boxed: false,
            gives: Vec::new(),
            explicit_self: false,
            waits: false,
            given: filled_with(n, src),
            types: shape.parent(n).map_or(0, |p| {
                let generic = if n.kind() == "generic_name" { n } else { p };
                let list = generic
                    .named_child(1)
                    .filter(|_| generic.kind() == "generic_name");
                list.map_or(0, |l| l.named_child_count())
            }),
            bang: false,
            made: false,
            mark: false,
            lit: false,
            via: None,
            via_arg: None,
            by: None,
            block: mixed_in(lang, &shape, &areas, n),
            how: joined_how(&shape, n, &text),
            arrow: false,
            at: n.start_byte(),
            from,
            place,
            line: n.start_position().row + 1,
        });
    }
    for (new, old) in renames {
        let (_, place) = inside(&areas, &shape, new);
        let plain = |n: Node| text(n).trim_start_matches(':').to_owned();
        let line = new.start_position().row + 1;
        out.renames.push((place, plain(new), plain(old), line));
    }
    for n in shape
        .all
        .iter()
        .map(|i| i.node)
        .filter(|_| lang.name == "cpp")
    {
        if n.kind() == "namespace_alias_definition"
            && let Some((a, of)) = text(n).trim_start_matches("namespace").split_once('=')
        {
            let of = of.trim_matches([';', ':', ' ']).replace("::", ".");
            let a = a.trim().to_owned();
            if let Some(ns) = enclosing(n, &text) {
                out.shared_nicks.push((joined(&ns, &a), of.clone()));
            }
            out.nicks.push((a, of));
        }
        if n.kind() == "using_declaration"
            && n.parent()
                .is_some_and(|p| p.kind() == "field_declaration_list")
            && let Some((base, name)) = text(n)
                .trim_start_matches("using")
                .trim_end_matches(';')
                .trim()
                .rsplit_once("::")
        {
            let (_, place) = inside(&areas, &shape, n);
            out.joins.push((place, base.to_owned(), name.to_owned()));
        }
    }
    for n in shape.all.iter().map(|i| i.node) {
        if lang.name != "php" || !matches!(n.kind(), "use_instead_of_clause" | "use_as_clause") {
            continue;
        }
        let Some(of) = n.named_child(0) else { continue };
        let (from, method) = match text(of).rsplit_once("::") {
            Some((t, f)) => (Some(t.trim().to_owned()), f.trim().to_owned()),
            None => (None, text(of).to_owned()),
        };
        let mut walk = n.walk();
        let new = n
            .named_children(&mut walk)
            .skip(1)
            .filter(|c| c.kind() == "name")
            .last();
        let new = match (n.kind(), new) {
            ("use_as_clause", Some(new)) => text(new).to_owned(),
            ("use_instead_of_clause", _) => method.clone(),
            // `A::f as protected;`는 보이는 범위만 바꾼다.
            _ => continue,
        };
        let (_, place) = inside(&areas, &shape, n);
        out.adapts.push((place, from, method, new));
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
        out.libs
            .push((place, text(l).replace(char::is_whitespace, ""), ty, global));
    }
    if lang.name == "rust" {
        with_own_types(&mut out);
        // 매크로가 남기는 값.
        let calls: HashMap<usize, usize> = (out.refs.iter().enumerate())
            .filter(|(_, r)| r.kind == RefKind::Call)
            .map(|(i, r)| (r.at, i))
            .collect();
        for node in macros::definitions(tree.root_node()) {
            let name = node.child_by_field_name("name");
            let line = name.map_or(0, |n| n.start_position().row + 1);
            let mut own = out.defs.iter_mut();
            let Some(d) = own.find(|d| d.kind == DefKind::Macro && d.line == line) else {
                continue;
            };
            let all = macros::results(node, src);
            let values = all.into_iter().filter_map(|x| match x {
                macros::Made::Call(at) => calls.get(&at).map(|i| Expr::Call(*i)),
                macros::Made::Type(t) => Some(Expr::Type(t)),
            });
            d.ret = values.collect();
        }
    }
    // C++의 매크로는 이름공간에 들지 않는다.
    let end = out.places.len();
    if lang.name == "cpp" && out.defs.iter().any(|d| d.kind == DefKind::Macro) {
        out.places.push(Place::default());
        for d in out.defs.iter_mut().filter(|d| d.kind == DefKind::Macro) {
            (d.place, d.inside) = (end, end);
        }
    }
    // 깨진 구문이 많으면 문법은 파일을 감싼 이름공간을 통째로 놓친다.
    if lang.name == "cpp"
        && let Some(ns) = spaced.as_deref().and_then(|s| lost_space(written, s))
        && !(out.places.iter()).any(|p| p.ns == ns || p.ns.starts_with(&format!("{ns}.")))
    {
        for p in out.places[..end]
            .iter_mut()
            .filter(|p| p.ns.split('.').next() != Some("std"))
        {
            p.ns = joined(&ns, &p.ns);
        }
    }
    out
}

/// Ruby의 이름이 값을 적는 자리에 있는가. 이름을 정하는 자리와 메서드 이름은 아니다.
fn ruby_value(shape: &Shape, n: Node) -> bool {
    let Some(p) = shape.parent(n) else {
        return false;
    };
    let is = |f: &str| p.child_by_field_name(f).is_some_and(|c| c.id() == n.id());
    match p.kind() {
        "call" => is("receiver"),
        "assignment" | "operator_assignment" => is("right"),
        "optional_parameter" | "keyword_parameter" | "pair" => is("value"),
        "for" => !is("pattern"),
        "method" | "singleton_method" => is("body"),
        k => {
            !k.contains("parameter")
                && !k.contains("pattern")
                && !matches!(
                    k,
                    "left_assignment_list"
                        | "rest_assignment"
                        | "destructured_left_assignment"
                        | "alias"
                        | "undef"
                        | "exception_variable"
                        | "setter"
                )
        }
    }
}

/// C++ 함수가 받을 수 있는 인자의 가장 큰 수.
fn most<'a>(def: Node, text: &impl Fn(Node) -> &'a str) -> Option<usize> {
    let mut at = def.child_by_field_name("declarator")?;
    while at.kind() != "function_declarator" {
        let inner = at.child_by_field_name("declarator");
        at = inner.or_else(|| at.named_child(at.named_child_count().checked_sub(1)? as u32))?;
    }
    let list = at.child_by_field_name("parameters")?;
    let mut walk = list.walk();
    let all: Vec<Node> = list.children(&mut walk).collect();
    let endless = |c: &Node| c.kind() == "..." || c.kind().starts_with("variadic");
    if list.has_error() || all.iter().any(endless) {
        return None;
    }
    let all = all
        .iter()
        .filter(|c| c.kind().ends_with("parameter_declaration"));
    Some(all.filter(|c| text(**c) != "void").count())
}

/// Swift의 `await`가 이 호출을 감싸는가.
fn waits(lang: &Lang, call: Node) -> bool {
    let inside = |n: &Node| {
        !matches!(
            n.kind(),
            "statements" | "function_body" | "lambda_literal" | "class_body"
        )
    };
    lang.name == "swift"
        && std::iter::successors(call.parent(), Node::parent)
            .take_while(inside)
            .any(|n| n.kind() == "await_expression")
}

/// TypeScript의 `function f(a: string): void;` 뒤에 같은 이름의 몸통이 오는가.
fn has_body<'a>(n: Node, name: &str, text: &impl Fn(Node) -> &'a str) -> bool {
    let mut at = n
        .parent()
        .filter(|p| p.kind() == "export_statement")
        .unwrap_or(n);
    while let Some(next) = at.next_named_sibling() {
        at = next;
        let def = match at.kind() {
            "export_statement" => at.child_by_field_name("declaration"),
            "comment" => continue,
            _ => Some(at),
        };
        let Some(def) = def else { return false };
        if def.child_by_field_name("name").map(text) != Some(name) {
            return false;
        }
        if def.kind() != "function_signature" {
            return def.kind().ends_with("function_declaration");
        }
    }
    false
}

/// Rust 매크로 인자 안의 이름 뒤에 온 괄호. 사이의 형 인자(`::<T>`)는 건너뛴다.
fn token_args(name: Node) -> Option<Node> {
    let list = |n: Node| {
        let first = n.child(0).filter(|_| n.kind() == "token_tree");
        first.is_some_and(|c| c.kind() == "(")
    };
    let mut at = name.next_sibling()?;
    if at.kind() != "::" {
        return list(at).then_some(at);
    }
    let mut depth = 0usize;
    loop {
        at = at.next_sibling()?;
        match at.kind() {
            "<" => depth += 1,
            "<<" => depth += 2,
            ">" => depth = depth.checked_sub(1)?,
            ">>" => depth = depth.checked_sub(2)?,
            ";" | "=>" => return None,
            _ => {}
        }
        if depth == 0 {
            return at.next_sibling().filter(|n| list(*n));
        }
    }
}

/// PHP의 `f(...)`, `$x->f(...)`.
fn first_class(call: Node) -> bool {
    call.child_by_field_name("arguments")
        .and_then(|a| a.named_child(0))
        .is_some_and(|a| a.kind() == "variadic_placeholder")
}

/// Python 파일의 `__all__`에 적은 이름들.
fn public_names<'a>(root: Node, text: &impl Fn(Node) -> &'a str) -> Option<Vec<String>> {
    let mut out: Option<Vec<String>> = None;
    let mut walk = root.walk();
    for s in root.named_children(&mut walk) {
        let t = text(s).trim_start();
        let Some(rest) = t.strip_prefix("__all__") else {
            // 갈래 안에서 보탠 것은 따라가지 않는다.
            if s.kind().ends_with("_statement")
                && s.kind() != "expression_statement"
                && t.contains("__all__")
            {
                out = Some(vec!["*".into()]);
            }
            continue;
        };
        let mut lists = vec![s];
        let mut names = Vec::new();
        let mut sure = true;
        while let Some(n) = lists.pop() {
            let mut walk = n.walk();
            for c in n.named_children(&mut walk) {
                match c.kind() {
                    "expression_statement"
                    | "assignment"
                    | "augmented_assignment"
                    | "list"
                    | "tuple"
                    | "call"
                    | "argument_list"
                    | "binary_operator"
                    | "parenthesized_expression" => lists.push(c),
                    "string" => names.push(text(c).trim_matches(['"', '\'']).to_owned()),
                    "comment" | "type" => {}
                    "identifier" if text(c) == "__all__" => {}
                    "attribute" if text(c).starts_with("__all__.") => {}
                    _ => sure = false,
                }
            }
        }
        if !sure {
            names.push("*".into());
        }
        // `=`는 새로 적은 것이고 `+=`와 `.extend(…)`는 보탠 것이다.
        let fresh = rest.trim_start().starts_with(['=', ':']);
        let all = out.get_or_insert_default();
        if fresh {
            all.clear();
        }
        all.append(&mut names);
    }
    out
}

/// 내보내거나 들여오는 문장이 있는 JavaScript 파일인가. 그런 파일의 이름은 내보내지 않으면 밖에서 보이지 않는다.
fn is_module<'a>(root: Node, text: &impl Fn(Node) -> &'a str) -> bool {
    let mut walk = root.walk();
    root.named_children(&mut walk).any(|c| {
        matches!(c.kind(), "import_statement" | "export_statement")
            || matches!(
                c.kind(),
                "expression_statement" | "lexical_declaration" | "variable_declaration"
            ) && {
                let t = text(c);
                t.starts_with("module.exports")
                    || t.starts_with("exports.")
                    || t.contains("= require(")
                    || t.contains("= module.exports")
            }
    })
}

/// 정의와 구역을 바깥 것부터 세우고, 저마다 어디에 놓였는지 적는다. 둘째 값은 이름 자리 → 정의.
fn place_regions<'t>(
    lang: &Lang,
    mut found: Vec<Found<'t>>,
    shape: &mut Shape<'t>,
    src: &[u8],
    original: &str,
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
    let chosen = if lang.name == "swift" {
        target::swift_areas(shape, src)
    } else {
        Vec::new()
    };
    // 바깥 것이 앞에 오게 세운다. 안쪽 정의가 담은 정의를 찾을 때 이미 있어야 한다.
    found.sort_by_key(|f| (f.node.start_byte(), std::cmp::Reverse(f.node.end_byte())));
    let mut stack: Vec<usize> = Vec::new();
    // Rust의 함수 안에 적은 타입: (그 함수, 이름, 정의).
    let mut local: Vec<(usize, String, usize)> = Vec::new();
    for f in found {
        // 몸통이 뒤따르는 오버로드 선언은 그 함수의 것이다.
        if f.node.kind() == "function_signature" && has_body(f.node, text(f.name), &text) {
            continue;
        }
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
        // `typedef struct tag { … } Name;`, `using Name = struct tag { … };`의 tag는 Name 안의 타입이 아니다.
        let named = |r: usize| {
            matches!(
                areas[r].node.kind(),
                "type_definition" | "alias_declaration"
            )
        };
        let outer = if f.node.kind().ends_with("_specifier") && outer.is_some_and(named) {
            stack.iter().rev().copied().find(|r| !named(*r))
        } else {
            outer
        };
        let up = outer.map_or(0, |r| areas[r].inside);
        let mut up_place = out.places[up].clone();
        // Ruby의 `class ::A::B`는 어디에 적었든 맨 바깥의 것이다.
        if lang.name == "ruby"
            && matches!(f.kind, What::Def(k) if k.holds_methods())
            && text(f.name).starts_with("::")
        {
            up_place = Place::default();
        }
        let here = outer.map_or(0, |r| areas[r].outside.unwrap_or(areas[r].inside));
        let object = keys.get(&f.node.id()).filter(|_| f.node == f.name);
        // R의 `tryCatch(x, error = function(e) …)`는 객체에 담은 것이 아니다.
        if lang.name == "r"
            && f.node.kind() == "argument"
            && !outer.is_some_and(|r| {
                areas[r].def.is_none() && areas[r].holds && {
                    let list = f.node.parent().and_then(|l| l.parent());
                    list.is_some_and(|l| l.id() == areas[r].node.id())
                }
            })
        {
            continue;
        }
        let mut whole = text(f.name).trim();
        // C++의 `struct List<T>::Node { … }`
        let plain;
        if lang.name == "cpp" && whole.contains(">::") {
            plain = without_args(whole);
            whole = &plain;
        }
        if whole == "operator" {
            // C#과 Dart의 `operator +(…)`는 기호에 이름이 없다.
            let rest = src
                .get(f.name.start_byte()..f.node.end_byte())
                .unwrap_or_default();
            let rest = std::str::from_utf8(rest).unwrap_or(whole);
            whole = rest.split('(').next().unwrap_or(rest).trim();
        }
        let name = match f.kind {
            _ if object.is_some() => String::new(),
            _ if f.node.kind() == "companion_object" && f.node == f.name => "Companion".to_owned(),
            _ if f.node == f.name => "default".to_owned(),
            // C++의 `operator bool() const`
            _ if f.name.kind() == "operator_cast" => {
                let to = f.name.child_by_field_name("type").map_or("", text);
                format!("operator {to}")
            }
            What::Def(k) if k.holds_methods() && whole.contains("::") => last_segment(whole),
            What::Def(_) => segment(lang, whole),
            _ => whole.to_owned(),
        };
        // C#의 `void IInit.Init()`은 인터페이스로만 부른다. 이름이 `Init`인 메서드가 아니다.
        let name = {
            let mut walk = f.node.walk();
            let told = f
                .node
                .named_children(&mut walk)
                .find(|c| c.kind() == "explicit_interface_specifier");
            match told.filter(|_| f.node.kind() == "method_declaration") {
                Some(t) => format!("{}.{name}", text(t).trim_end_matches('.').trim()),
                None => name,
            }
        };
        // Dart의 `set x(v) { … }`는 이름이 같은 getter나 메서드가 아니다.
        let sets = lang.name == "dart"
            && f.name
                .parent()
                .is_some_and(|p| p.kind() == "setter_signature");
        let name = if sets { format!("{name}=") } else { name };
        if name.is_empty() && object.is_none() && f.kind != What::Space {
            continue;
        }
        // Dart는 이름이 `_`로 시작하면 그 라이브러리에서만 보인다.
        let private = f.flags.private
            || matches!(f.kind, What::Def(_))
                && is_private(
                    lang,
                    f.node,
                    outer
                        .map(|r| areas[r].node)
                        .filter(|_| outer.is_some_and(|r| areas[r].holds)),
                    &text,
                )
            || lang.name == "dart" && name.starts_with('_')
            || outer.is_some_and(|r| areas[r].private);
        let area = match (f.kind, object) {
            (_, Some(key)) => Region {
                node: f.node,
                def: None,
                holds: true,
                ext: None,
                private,
                outside: (lang.family == "js").then_some(here),
                inside: place(
                    out,
                    &mut seen,
                    Place {
                        ns: up_place.ns,
                        own: Some(Own::Object((*key).clone())),
                        up: (!matches!(lang.family, "js" | "lua")).then_some(up),
                        only: String::new(),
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
                // C++의 `inline namespace v1`에 든 것은 바깥 이름공간의 것으로도 보인다.
                let mut walk = f.node.walk();
                let open =
                    lang.name == "cpp" && f.node.children(&mut walk).any(|c| c.kind() == "inline");
                let ns = if anonymous || open {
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
                    outside: None,
                    inside: place(
                        out,
                        &mut seen,
                        Place {
                            ns: joined(&up_place.ns, &ns),
                            own: None,
                            up: None,
                            only: String::new(),
                        },
                    ),
                    label: String::new(),
                }
            }
            (What::Scope, _) => {
                let full = flow::type_name(&name).unwrap_or(name);
                // `impl T for (A, B)`는 무엇의 묶음인지까지 남긴다.
                let tuple = lang.name == "rust" && full.starts_with("()<");
                let full = if tuple {
                    full.replace(",>", ">")
                } else {
                    full.split('<').next().unwrap_or("").to_owned()
                };
                let label = last_segment(&full);
                let ext = f.ext.map(|_| full.clone());
                Region {
                    node: f.node,
                    def: None,
                    holds: true,
                    ext,
                    private,
                    outside: None,
                    inside: place(
                        out,
                        &mut seen,
                        Place {
                            ns: up_place.ns,
                            own: Some(Own::Name(match shape.info(f.node).func {
                                // 함수 안에 적은 `impl`. 같은 함수 안의 타입이면 뒤에서 그 정의로 바꾼다.
                                at if at != NONE && lang.name == "rust" => format!("{at}\0{full}"),
                                _ => full,
                            })),
                            up: None,
                            only: if lang.name == "rust" && tuple {
                                let all = bounds(f.node, &text).into_iter();
                                let all: Vec<String> = all
                                    .filter(|(_, b)| !b.is_empty())
                                    .map(|(n, b)| format!("{n}:{b}"))
                                    .collect();
                                format!("impl {}", all.join(";"))
                            } else if lang.name == "rust"
                                && f.node
                                    .child_by_field_name("type")
                                    .is_some_and(|t| t.kind() == "reference_type")
                            {
                                "&".into()
                            } else {
                                only(lang, Some(f.node).filter(|_| lang.name == "swift"), &text)
                            },
                        },
                    ),
                    label,
                }
            }
            (What::Def(mut kind), _) => {
                // 타입 몸통에 바로 적지 않고 그 안의 블록에 적은 것(Scala의 `val x = { def f … }`)은 그 블록에서만 보인다.
                let scope = shape.info(f.node).scope;
                let walled = scope != NONE
                    && flow::block_scoped(lang)
                    && outer.is_some_and(|r| {
                        let (area, b) = (areas[r].node, shape.all[scope].node);
                        areas[r].holds
                            && !b.kind().ends_with("_declaration")
                            && b.byte_range().len() < area.byte_range().len()
                            && area.byte_range().contains(&b.start_byte())
                            && shape.parent(b).is_some_and(|p| p != area)
                    });
                let nested = walled
                    || shape.info(f.node).func != NONE && !outer.is_some_and(|r| areas[r].holds);
                let nested = nested
                    || outer.is_some_and(|r| areas[r].def.is_some_and(|d| out.defs[d].nested));
                // R의 `f <<- g <- function`은 바깥에 둔다.
                let outward = lang.name == "r"
                    && std::iter::successors(Some(f.node), |n| n.parent())
                        .take_while(|n| n.kind() == "binary_operator")
                        .any(|n| {
                            n.child_by_field_name("operator")
                                .is_some_and(|o| o.kind() == "<<-")
                        });
                let nested = nested && !outward;
                // C++의 클래스 안에 `friend`로 정의한 함수는 멤버가 아니라 바깥 이름공간의 것이다.
                let friend = f
                    .node
                    .parent()
                    .is_some_and(|p| p.kind() == "friend_declaration");
                let holder = outer.filter(|r| areas[*r].holds && !walled && !friend);
                if kind == DefKind::Function && (f.parent.is_some() || holder.is_some()) {
                    kind = DefKind::Method;
                }
                // 타입 이름에 적은 이름공간(`class A::B`).
                let before = match kind.holds_methods() {
                    true => qualifier(whole)
                        .map(|q| {
                            q.replace("::", ".")
                                .replace('\\', ".")
                                .trim_start_matches('.')
                                .to_owned()
                        })
                        .unwrap_or_default(),
                    false => String::new(),
                };
                let mut at = Place {
                    ns: joined(&up_place.ns, &before),
                    ..up_place.clone()
                };
                if let Some(p) = &f.parent {
                    at.own = Some(owner_named(lang, p));
                } else if matches!(lang.name, "cpp" | "ruby") && !before.is_empty() {
                    at.own = Some(Own::Name(before.clone()));
                }
                let d = out.defs.len();
                let mut within = at.clone();
                if friend {
                    let mut around = stack.iter().rev().filter(|r| !areas[**r].holds);
                    let up = around.next().map_or(0, |r| areas[*r].inside);
                    at = out.places[up].clone();
                }
                if kind.holds_methods() {
                    within = Place {
                        ns: joined(&at.ns, &name),
                        own: Some(Own::Def(d)),
                        up: None,
                        only: String::new(),
                    };
                } else if let Some(t) = f.ext.filter(|_| lang.name == "kotlin") {
                    // Kotlin의 `fun T.f()` 안에서 `this`는 T다.
                    within.own = flow::type_name(text(t)).map(Own::Name).or(within.own);
                    // 클래스 안에 적었으면 그 클래스의 것도 이름만으로 부른다.
                    within.up = holder.map(|r| areas[r].inside);
                } else if lang.name == "cpp" && kind == DefKind::Function && within.own.is_none() {
                    within.own = macro_owner(f.node, &text).map(|t| owner_named(lang, &t));
                    // 매크로로 머리를 적은 함수마다 받는 것이 다르다.
                    let made = f.node.kind() == "function_definition"
                        && f.node.child_by_field_name("type").is_none()
                        && !name.contains(|c: char| c.is_lowercase());
                    if made && within.own.is_none() {
                        within.only = format!("#{d}");
                    }
                }
                // 객체에 담은 화살표 함수(`{ run: () => this.f() }`)의 `this`는 객체 바깥의 것이다.
                let value = ["value", "right"]
                    .iter()
                    .find_map(|n| f.node.child_by_field_name(n));
                // `class ::A::B` 안에서도 적은 곳의 이름이 보인다.
                if lang.name == "ruby"
                    && kind.holds_methods()
                    && up != 0
                    && up_place == Place::default()
                {
                    within.up = Some(up);
                }
                if lang.family == "js" && value.is_some_and(|v| v.kind() == "arrow_function") {
                    within.own = out.places[here].own.clone();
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
                    .or_else(|| {
                        // `class ::A::B`는 적은 곳의 것이 아니다.
                        let free = lang.name == "ruby" && up_place == Place::default();
                        outer
                            .filter(|_| !free && !friend)
                            .map(|r| areas[r].label.clone())
                    })
                    .filter(|l| !l.is_empty());
                let (at, inside) = (place(out, &mut seen, at), place(out, &mut seen, within));
                by_name.insert(f.name.id(), d);
                if lang.name == "rust" && nested && kind.holds_methods() {
                    local.push((shape.info(f.node).func, name.clone(), d));
                }
                let (keeps, arms) = match f.node.kind() {
                    "macro_definition" => macros::keeps(f.node, src),
                    "preproc_function_def" => macros::uses(f.node, src),
                    _ => (None, Vec::new()),
                };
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
                            | "function_signature"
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
                    later: 0,
                    most: (lang.name == "cpp").then(|| most(f.node, &text)).flatten(),
                    cased: lang.name == "scala"
                        && (0..f.node.child_count())
                            .filter_map(|i| f.node.child(i))
                            .any(|c| c.kind() == "case"),
                    variadic: false,
                    waits: lang.name == "swift"
                        && (0..f.node.child_count())
                            .filter_map(|i| f.node.child(i))
                            .any(|c| c.kind() == "async"),
                    // C# 14의 `extension(T x) { … }`는 앞에 붙은 것을 매개변수로 적지 않는다.
                    takes_self: lang.name == "csharp"
                        && f.ext
                            .and_then(|e| shape.parent(e))
                            .is_some_and(|p| p.kind() == "receiver_parameter"),
                    returns: f.alias.or_else(|| delegate(f.node, &text)),
                    written: match kind {
                        DefKind::Type if lang.family == "c" => {
                            flow::pointer_alias(f.node, f.name, src)
                        }
                        _ => String::new(),
                    },
                    same: macros::same(f.node, src),
                    heads: match lang.family {
                        "c" => macros::heads(f.node, src),
                        _ => Vec::new(),
                    },
                    ret: under(lang, f.node, &text),
                    yields: Vec::new(),
                    types: f
                        .node
                        .child_by_field_name("type_parameters")
                        .map_or(0, |l| l.named_child_count()),
                    guarded: kind == DefKind::Macro
                        && lang.family == "c"
                        && guarded(f.node, text(f.name), &text),
                    wide: lang.family == "js" && !nested && in_global(f.node),
                    generics: generics(f.node, &text),
                    defaults: if lang.name == "rust" {
                        let list = f.node.child_by_field_name("type_parameters");
                        let list = list.map_or("", text);
                        let list = list.trim().trim_start_matches('<');
                        let list = list.strip_suffix('>').unwrap_or(list);
                        let all: Vec<String> = flow::split_top(list, ',')
                            .iter()
                            .map(|g| g.split_once('=').map_or("", |g| g.1.trim()).to_owned())
                            .collect();
                        let some = all.iter().any(|a| !a.is_empty());
                        all.into_iter().filter(|_| some).collect()
                    } else {
                        Vec::new()
                    },
                    getter: f.flags.getter
                        || lang.name == "scala"
                            && f.node.kind().starts_with("function_")
                            // 형 매개변수 목록도 같은 이름의 칸에 든다.
                            && !(0..f.node.named_child_count())
                                .filter_map(|i| f.node.named_child(i as u32))
                                .any(|c| c.kind() == "parameters")
                        || lang.name == "dart" && {
                            let sign = f.node.child_by_field_name("signature");
                            sign.and_then(|s| s.named_child(0))
                                .is_some_and(|s| s.kind() == "getter_signature")
                        },
                    bounds: bounds(f.node, &text).into_iter().map(|(_, b)| b).collect(),
                    only: match f.node.child_by_field_name("name") {
                        // `template <> struct Traits<int>`의 `<int>`
                        Some(n) if n.kind() == "template_type" && kind.holds_methods() => {
                            let args = n.child_by_field_name("arguments");
                            args.map_or("<>".into(), |a| {
                                let t = flow::type_name(&format!("X{}", text(a)));
                                t.unwrap_or_default().trim_start_matches('X').to_owned()
                            })
                        }
                        // `template <> void f<int>(int x)`의 `<int>`
                        _ if lang.name == "cpp" && !kind.holds_methods() => {
                            let whole = f.name.parent();
                            let whole = whole.filter(|p| p.kind().starts_with("template_"));
                            let args = whole.and_then(|p| p.child_by_field_name("arguments"));
                            // `template <> void f(int x)`는 넘긴 타입으로만 정해진다.
                            let bare = f.node.parent().is_some_and(|p| {
                                p.kind() == "template_declaration"
                                    && p.child_by_field_name("parameters")
                                        .is_some_and(|l| l.named_child_count() == 0)
                            });
                            match args {
                                Some(_) => {
                                    let src = std::str::from_utf8(src).unwrap_or_default();
                                    format!("<{}>", filled_with(f.name, src).join(","))
                                }
                                None if bare => "<>".to_owned(),
                                None => String::new(),
                            }
                        }
                        _ => only(lang, outer.map(|r| areas[r].node), &text),
                    },
                    block: (outer.map(|r| areas[r].node))
                        .filter(|n| n.kind() == "impl_item")
                        .map(|n| n.start_byte()),
                    keeps,
                    arms,
                    members: if lang.name == "scala" && kind.holds_methods() {
                        let list = f.node.child_by_field_name("class_parameters");
                        let mut walk = f.node.walk();
                        let all = list.map(|l| l.named_children(&mut walk).collect::<Vec<_>>());
                        (all.into_iter().flatten())
                            .filter_map(|c| c.child_by_field_name("name"))
                            .map(|n| text(n).to_owned())
                            .collect()
                    } else if lang.family == "c" && kind.holds_methods() {
                        members(f.node, &text)
                    } else {
                        Vec::new()
                    },
                    branch: in_branch(shape, f.node),
                    sign: constraints(f.node, &text),
                    wants: wants(f.node, original),
                    target: match lang.name {
                        "rust" => target::of_item(shape, f.node, src),
                        "swift" => chosen
                            .iter()
                            .filter(|(a, b, _)| (*a..*b).contains(&f.node.start_byte()))
                            .fold(None, |t: Option<String>, (_, _, c)| {
                                target::both(t.as_deref(), Some(c))
                            }),
                        _ => None,
                    },
                });
                Region {
                    node: f.node,
                    def: Some(d),
                    holds: kind.holds_methods(),
                    ext: ext.filter(|_| kind.holds_methods()),
                    private,
                    outside: None,
                    inside,
                    label: name,
                }
            }
        };
        stack.push(areas.len());
        areas.push(area);
    }
    shape.place(areas.iter().enumerate().map(|(i, a)| (a.node, i)));
    for p in &mut out.places {
        if let Some(Own::Name(n)) = &p.own
            && let Some((at, name)) = n.split_once('\0')
        {
            let func = at.parse().unwrap_or(NONE);
            let mine = local.iter().find(|(f, n, _)| *f == func && n == name);
            p.own = Some(mine.map_or(Own::Name(name.to_owned()), |(_, _, d)| Own::Def(*d)));
        }
    }
    (areas, by_name)
}

/// Go의 `type List []*A`에서 `[]*A`.
fn under<'a>(lang: &Lang, def: Node, text: &impl Fn(Node) -> &'a str) -> Vec<Expr> {
    if lang.name != "go" || def.kind() != "type_spec" {
        return Vec::new();
    }
    let ty = def.child_by_field_name("type").filter(|t| {
        matches!(
            t.kind(),
            "slice_type" | "map_type" | "array_type" | "channel_type"
        )
    });
    ty.and_then(|t| flow::type_name(text(t)))
        .map(Expr::Type)
        .into_iter()
        .collect()
}

/// C 계열 구조체의 필드를 적은 차례대로. `#if`를 만나면 그 뒤는 차례를 모른다.
fn members<'a>(def: Node, text: &impl Fn(Node) -> &'a str) -> Vec<String> {
    let Some(body) = def.child_by_field_name("body") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut walk = body.walk();
    for c in body.named_children(&mut walk) {
        if c.kind().starts_with("preproc") {
            break;
        }
        let mut inside = c.walk();
        let still = |n: Node| n.kind() == "storage_class_specifier" && text(n) == "static";
        if c.kind() != "field_declaration" || c.named_children(&mut inside).any(still) {
            continue;
        }
        let mut inside = c.walk();
        let all: Vec<Node> = c
            .children_by_field_name("declarator", &mut inside)
            .collect();
        if all.is_empty() {
            out.push(String::new());
        }
        for d in all {
            let (mut at, mut method) = (d, false);
            while let Some(x) = at.child_by_field_name("declarator").or_else(|| {
                at.named_child(0)
                    .filter(|_| at.kind() == "parenthesized_declarator")
            }) {
                method = at.kind() == "function_declarator" && x.kind() == "field_identifier";
                at = x;
            }
            if !method {
                out.push(text(at).to_owned());
            }
        }
    }
    out
}

/// C#의 `delegate void Handler(Repo r);`가 뜻하는 함수 타입.
fn delegate<'a>(def: Node, text: &impl Fn(Node) -> &'a str) -> Option<String> {
    if def.kind() != "delegate_declaration" {
        return None;
    }
    let list = def.child_by_field_name("parameters")?;
    let mut walk = list.walk();
    let all: Vec<&str> = list
        .named_children(&mut walk)
        .filter_map(|p| p.child_by_field_name("type").map(text))
        .collect();
    let gives = def.child_by_field_name("type").map_or("void", text);
    flow::type_name(&format!("({}) => {gives}", all.join(", ")))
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
    // Python의 `class Box(Generic[T])`
    if let Some(all) = def.child_by_field_name("superclasses") {
        let mut walk = all.walk();
        let of = all.named_children(&mut walk).find_map(|c| {
            let (name, rest) = text(c).split_once('[')?;
            let last = name.trim().rsplit('.').next()?;
            matches!(last, "Generic" | "Protocol").then(|| rest.trim_end().trim_end_matches(']'))
        });
        if let Some(of) = of {
            return of.split(',').map(|t| t.trim().to_owned()).collect();
        }
    }
    let def = dart_sign(def).unwrap_or(def);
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

/// `#if` 안에 적은 매크로인가. 파일을 감싼 `#ifndef A_H`와, 없을 때 정하는 `#ifndef name`은 조건으로 보지 않는다.
fn guarded<'a>(n: Node, name: &str, text: &impl Fn(Node) -> &'a str) -> bool {
    let mut at = n;
    while let Some(p) = at.parent() {
        let kind = p.kind();
        if matches!(kind, "preproc_if" | "preproc_elif" | "preproc_else") {
            return true;
        }
        if kind.starts_with("preproc_ifdef") {
            let on = p.child_by_field_name("name").map_or("", text);
            let not = p.child(0).is_some_and(|c| text(c) == "#ifndef");
            let first = (0..p.named_child_count() as u32)
                .filter_map(|i| p.named_child(i))
                .find(|c| c.kind().starts_with("preproc_def"));
            let first = first.and_then(|d| d.child_by_field_name("name"));
            if !not || on != name && first.map(text) != Some(on) {
                return true;
            }
        }
        at = p;
    }
    false
}

/// C++의 `A::B::f<T>`에서 가장 안쪽의 이름 `f`와 바로 앞의 `B`.
fn innermost(n: Node) -> (Option<Node>, Node) {
    let (mut scope, mut at) = (None, n);
    while let Some(x) = at.child_by_field_name("name") {
        if at.kind() == "qualified_identifier" {
            scope = at.child_by_field_name("scope");
        }
        at = x;
    }
    (scope, at)
}

/// C++의 함수 안에서 `Lock l(m);`은 변수를 만드는 것이지만 함수를 선언한 것으로도 읽힌다. `Lock l{m};`으로 바꿔 읽는다.
/// 괄호 안이 이름과 `f(x)` · `xs[0]`뿐이고 타입 이름처럼 큰 글자로 시작하지 않는 것이 있을 때만이다.
/// `Color::Red`처럼 클래스 안의 이름과 `MAX_SIZE`도 값으로 본다.
fn with_braces(root: Node, src: &str) -> Option<String> {
    let mut found = Vec::new();
    let mut cursor = root.walk();
    let mut inside = Vec::new();
    loop {
        let n = cursor.node();
        let code = inside.last().copied().unwrap_or(false);
        if code
            && n.kind() == "declaration"
            && let Some(list) = made_with(n, src)
        {
            found.push((list.start_byte(), list.end_byte() - 1));
        }
        inside.push(match n.kind() {
            "compound_statement" => true,
            "field_declaration_list" | "declaration_list" => false,
            _ => code,
        });
        if cursor.goto_first_child() {
            continue;
        }
        inside.pop();
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return (!found.is_empty()).then(|| {
                    let mut out = src.as_bytes().to_vec();
                    for (a, b) in found {
                        (out[a], out[b]) = (b'{', b'}');
                    }
                    String::from_utf8(out).expect("괄호는 한 바이트다")
                });
            }
            inside.pop();
        }
    }
}

/// `Lock l(m);`의 `(m)`.
fn made_with<'t>(n: Node<'t>, src: &str) -> Option<Node<'t>> {
    let ty = n.child_by_field_name("type")?;
    let head = n.child_by_field_name("declarator")?;
    if ty.kind() == "primitive_type" || head.kind() != "function_declarator" {
        return None;
    }
    let list = head.child_by_field_name("parameters")?;
    let mut walk = list.walk();
    let all = list.named_children(&mut walk);
    let all: Vec<Node> = all.filter(|c| c.kind() != "comment").collect();
    // 이름과, 그것이 값임이 드러나는가.
    let name = |p: &Node| {
        let ty = p.child_by_field_name("type")?;
        let plain = matches!(ty.kind(), "type_identifier" | "qualified_identifier");
        let how = p.child_by_field_name("declarator").map(|d| d.kind());
        // `A a(f(x));`, `A a(xs[0]);`
        let used = matches!(
            how,
            Some("abstract_function_declarator" | "abstract_array_declarator")
        );
        let bare =
            p.kind() == "parameter_declaration" && p.named_child_count() == 1 + usize::from(used);
        let text = &src[ty.byte_range()];
        let (scope, last) = text.rsplit_once("::").unwrap_or(("", text));
        let small = last.starts_with(|c: char| c.is_lowercase() || c == '_');
        let class = scope.rsplit("::").next();
        let held = class.is_some_and(|c| c.starts_with(char::is_uppercase));
        // `BIG`처럼 밑줄이 없으면 이 파일에서 값을 넣은 이름이어야 한다.
        let set = || {
            let mut all = src.match_indices(last);
            all.any(|(i, _)| {
                src[i + last.len()..].trim_start().starts_with('=')
                    || src[..i].trim_end().ends_with("#define")
            })
        };
        let caps = !last.contains(char::is_lowercase) && (last.contains('_') || set());
        (plain && bare && (used || how.is_none()))
            .then(|| used || (small || held || caps) && !text.starts_with("std::"))
    };
    let names: Vec<bool> = all.iter().map(name).collect::<Option<_>>()?;
    let whole = src[list.byte_range()].ends_with(')') && head.named_child_count() == 2;
    (whole && names.contains(&true)).then_some(list)
}

/// C#의 `[Key("a")]`에 적은 이름인가.
fn is_mark(shape: &Shape, n: Node) -> bool {
    let up = shape.parent(n);
    let up = up
        .filter(|p| p.kind() == "qualified_name")
        .and_then(|p| shape.parent(p))
        .or(up);
    up.is_some_and(|p| p.kind() == "attribute" && p.child_by_field_name("name").is_some())
}

/// Rust의 `impl` 안에 적은 `Self::Item`을 같은 `impl`에 적은 `type Item = …`의 타입으로 바꾼다.
fn with_own_types(out: &mut Extracted) {
    let own: Vec<(usize, String, String)> = (out.defs.iter())
        .filter(|d| d.kind == DefKind::Type)
        .filter_map(|d| Some((d.block?, format!("Self::{}", d.name), d.returns.clone()?)))
        .collect();
    let put = |block: usize, ty: &mut Option<String>| {
        for (b, name, to) in &own {
            if *b == block
                && let Some(t) = ty.as_mut().filter(|t| t.contains(name.as_str()))
            {
                let parts: Vec<&str> = t.split(name.as_str()).collect();
                let whole = |p: &&str| !p.starts_with(|c: char| c.is_alphanumeric() || c == '_');
                if parts[1..].iter().all(whole) {
                    *t = parts.join(to);
                }
            }
        }
    };
    for d in &mut out.defs {
        if let Some(block) = d.block {
            put(block, &mut d.returns);
            for p in &d.params {
                put(block, &mut out.slots[*p].ty);
            }
        }
    }
}

/// `A<T>::B`에서 형 인자를 뺀 `A::B`.
fn without_args(s: &str) -> String {
    let mut depth = 0;
    s.chars()
        .filter(|c| {
            depth += i32::from(*c == '<');
            let keep = depth == 0;
            depth -= i32::from(*c == '>');
            keep
        })
        .collect()
}

/// 상속하며 채운 형 인자들(`extends Base<A, List<B>>`의 `A`와 `List<B>`).
fn filled_with(name: Node, src: &str) -> Vec<String> {
    let start = name.start_byte();
    let own = src[name.byte_range()].find(['<', '[']);
    let rest = &src[own.map_or(name.end_byte(), |i| start + i)..];
    let open = rest.len() - rest.trim_start().len();
    let rest = &rest[open..];
    if !rest.starts_with(['<', '[']) {
        return Vec::new();
    }
    let mut depth = 0;
    let end = rest.char_indices().take(2000).find_map(|(i, c)| {
        depth += match c {
            '<' | '[' | '(' => 1,
            '>' if rest[..i].ends_with(['-', '=']) => 0,
            '>' | ']' | ')' => -1,
            _ => 0,
        };
        (depth == 0).then_some(i)
    });
    let Some(end) = end else {
        return Vec::new();
    };
    split_top(&rest[1..end], ',')
        .into_iter()
        .map(|a| flow::type_arg(a.trim()))
        .collect()
}

/// `declare global { … }` 안에 바로 적었는가.
fn in_global(n: Node) -> bool {
    let mut at = n.parent();
    for _ in 0..4 {
        let Some(p) = at else { return false };
        if p.kind().contains("class") || p.kind().contains("interface") {
            return false;
        }
        let global = |i| p.child(i).is_some_and(|c| c.kind() == "global");
        if p.kind() == "ambient_declaration" && (0..p.child_count()).any(global) {
            return true;
        }
        at = p.parent();
    }
    false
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

/// Dart에서 함수 구문 안에 따로 있는 서명.
fn dart_sign(def: Node) -> Option<Node> {
    let mut walk = def.walk();
    let own = def.child_by_field_name("signature").or_else(|| {
        (def.kind() == "declaration")
            .then(|| def.named_children(&mut walk).next())
            .flatten()
    })?;
    let own = match own.kind() {
        "method_signature" => own.named_child(0)?,
        _ => own,
    };
    own.kind().ends_with("_signature").then_some(own)
}

/// 형 매개변수와 그 조건(`T: Shape`, `T extends Shape`, `where T: Shape`). 여럿이면 `|`로 잇는다.
fn bounds<'a>(def: Node, text: &impl Fn(Node) -> &'a str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(all) = template(def, text) {
        return all.into_iter().map(|n| (n, String::new())).collect();
    }
    let mut walk = def.walk();
    if let Some(s) = dart_sign(def) {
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

/// C++의 템플릿에 매크로로 적은 조건. 매크로는 구문을 읽기 전에 지웠으므로 `original`에서 찾는다.
fn wants(def: Node, original: &str) -> String {
    let up = def.parent().filter(|p| p.kind() == "template_declaration");
    let list = up.and_then(|u| u.child_by_field_name("parameters"));
    let list = list
        .and_then(|l| original.get(l.byte_range()))
        .unwrap_or("");
    let some = list.contains("ENABLE_IF");
    list.split_whitespace().filter(|_| some).collect()
}

/// C#의 `where T : struct`.
fn constraints<'a>(def: Node, text: &impl Fn(Node) -> &'a str) -> Vec<String> {
    // C++의 `template <typename T, enable_if_t<…> = 0>`
    if let Some(up) = def.parent().filter(|p| p.kind() == "template_declaration") {
        let all: String = up
            .child_by_field_name("parameters")
            .map_or("", text)
            .split_whitespace()
            .collect();
        let mut walk = up.walk();
        let needs: String = up
            .named_children(&mut walk)
            .filter(|c| c.kind() == "requires_clause")
            .map(text)
            .collect();
        return if needs.is_empty() && !all.contains("enable_if") {
            Vec::new()
        } else {
            vec![all + &needs]
        };
    }
    let mut walk = def.walk();
    def.named_children(&mut walk)
        .filter(|c| c.kind() == "type_parameter_constraints_clause")
        .map(|c| text(c).split_whitespace().collect())
        .collect()
}

fn only<'a>(lang: &Lang, outer: Option<Node>, text: &impl Fn(Node) -> &'a str) -> String {
    if lang.name == "rust" {
        let of = outer.and_then(|n| n.child_by_field_name("trait"));
        return of
            .and_then(|t| flow::type_name(text(t)))
            .map_or(String::new(), |t| {
                last_segment(t.split('<').next().unwrap_or(""))
            });
    }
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

/// C++의 선언을 감싼 이름공간. 함수나 타입의 안이면 `None`이다.
fn enclosing<'a>(n: Node, text: &impl Fn(Node) -> &'a str) -> Option<String> {
    let mut around = Vec::new();
    for p in std::iter::successors(n.parent(), Node::parent) {
        match p.kind() {
            "namespace_definition" => {
                let name = p.child_by_field_name("name");
                around.extend(name.map(|n| text(n).replace("::", ".")));
            }
            "translation_unit" | "declaration_list" | "linkage_specification" => {}
            k if k.starts_with("preproc_") => {}
            _ => return None,
        }
    }
    around.reverse();
    Some(around.join("."))
}

/// C++에서 클래스와 이름을 받아 몸통을 붙이는 매크로(`TEST_F(Fixture, name) { … }`)의 클래스. 몸통은 그 클래스를 상속한 것의 메서드가 된다.
fn macro_owner<'a>(def: Node, text: &impl Fn(Node) -> &'a str) -> Option<String> {
    if def.kind() != "function_definition" || def.child_by_field_name("type").is_some() {
        return None;
    }
    let mut call = def.child_by_field_name("declarator")?;
    while let Some(d) = call.child_by_field_name("declarator") {
        if d.kind() != "function_declarator" {
            break;
        }
        call = d;
    }
    let all = call.child_by_field_name("parameters")?;
    let mut walk = all.walk();
    let all: Vec<Node> = all.named_children(&mut walk).collect();
    let bare = |p: &Node| {
        p.kind() == "parameter_declaration" && p.child_by_field_name("declarator").is_none()
    };
    if all.len() < 2 || !all.iter().all(bare) {
        return None;
    }
    let t = all[0].child_by_field_name("type")?;
    Some(text(t).to_owned())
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
    (matches!(f.kind(), "do_block" | "block") && !own).then(|| (f.start_byte(), f.end_byte()))
}

/// 상속한 타입 `n`을 어떻게 이어 붙였는가.
fn joined_how<'a>(shape: &Shape, n: Node, text: &impl Fn(Node) -> &'a str) -> How {
    let mut at = shape.parent(n);
    // Dart의 `implements`
    let faced = at.is_some_and(|p| p.kind() == "interfaces");
    for _ in 0..3 {
        let Some(p) = at else { break };
        match p.kind() {
            "attribute" => return How::Derived,
            "use_declaration" | "mixins" => return How::Mixed,
            "mixin_declaration" | "self_type" => return How::Needs,
            "class_declaration" | "enum_declaration" if faced => return How::Faced,
            "call" => {
                return match p.child_by_field_name("method").map(text) {
                    // `base.send(:include, X)`
                    Some("send" | "public_send") => {
                        let list = p.child_by_field_name("arguments");
                        match list.and_then(|l| l.named_child(0)).map(text) {
                            Some(":extend") => How::Hook,
                            Some(":prepend") => How::Before,
                            _ => How::Mixed,
                        }
                    }
                    Some("include") => How::Mixed,
                    Some("prepend") => How::Before,
                    // `def self.included(base) base.extend(X) end`는 이 모듈을 섞은 클래스에 붙인다.
                    Some("extend")
                        if p.child_by_field_name("receiver")
                            .is_some_and(|r| r.kind() == "identifier") =>
                    {
                        How::Hook
                    }
                    Some("extend") => How::OnType,
                    _ => How::Parent,
                };
            }
            _ => at = shape.parent(p),
        }
    }
    How::Parent
}

/// 다른 파일에서 부를 수 없게 적은 정의인가.
fn is_private<'a>(
    lang: &Lang,
    def: Node,
    holder: Option<Node>,
    text: &impl Fn(Node) -> &'a str,
) -> bool {
    let mut walk = def.walk();
    let words: Vec<&str> = def
        .children(&mut walk)
        .filter(|c| {
            matches!(
                c.kind(),
                "modifiers"
                    | "modifier"
                    | "visibility_modifier"
                    | "access_modifier"
                    | "accessibility_modifier"
                    | "local"
            )
        })
        .flat_map(|c| text(c).split_whitespace())
        .collect();
    let has = |w: &str| words.contains(&w);
    match lang.name {
        "java" | "php" | "typescript" | "tsx" => has("private"),
        // `private[effect] class A`는 그 패키지에서 보인다. 맨 바깥에 적은 `private`도 패키지 안에서는 보인다.
        "scala" => holder.is_some() && has("private"),
        // 아무것도 적지 않은 클래스 안의 것은 비공개다. 인터페이스와 이름을 짚어 구현한 것은 아니다.
        "csharp" => {
            let named = |k: &str| {
                let mut walk = def.walk();
                def.named_children(&mut walk).any(|c| c.kind() == k)
            };
            let class = holder.is_some_and(|h| {
                matches!(
                    h.kind(),
                    "class_declaration" | "struct_declaration" | "record_declaration"
                )
            });
            class
                && !["public", "internal", "protected", "partial"]
                    .iter()
                    .any(|w| has(w))
                && !named("explicit_interface_specifier")
        }
        "lua" => {
            has("local")
                || def
                    .parent()
                    .is_some_and(|p| p.kind() == "variable_declaration")
        }
        _ => false,
    }
}

/// 이 자리를 품은 정의와 놓인 곳.
fn inside(areas: &[Region], shape: &Shape, n: Node) -> (Option<usize>, usize) {
    let first = shape.info(n).region;
    let place = (areas.get(first)).map_or(0, |a| a.outside.unwrap_or(a.inside));
    let mut at = first;
    while let Some(a) = areas.get(at) {
        if a.def.is_some() {
            return (a.def, place);
        }
        at = shape.info(a.node).region;
    }
    (None, place)
}

/// C++의 `namespace a { using namespace b; }`에서 b가 뜻할 수 있는 이름공간. 안쪽 것(`a.b`)이 먼저다.
fn opened_from<'a>(n: Node, name: &str, text: &impl Fn(Node) -> &'a str) -> Vec<String> {
    let path = name.trim_start_matches(':').replace("::", ".");
    if name.starts_with("::") {
        return vec![path];
    }
    let mut around: Vec<String> = std::iter::successors(n.parent(), Node::parent)
        .filter(|p| p.kind() == "namespace_definition")
        .filter_map(|p| p.child_by_field_name("name"))
        .map(|n| text(n).replace("::", "."))
        .collect();
    around.reverse();
    (0..=around.len())
        .rev()
        .map(|k| joined(&around[..k].join("."), &path))
        .collect()
}

/// 맨 바깥에 `FLAG(int, x, 1);`처럼 적은 매크로 뒤에 `namespace`가 오면 문법이 이름공간을 함수의 몸통으로 읽는다.
/// 그런 매크로를 같은 길이의 빈칸으로 지우고, 지운 것의 자리와 이름을 돌려준다.
fn before_spaces(src: &str) -> Option<(String, Vec<(usize, String)>)> {
    static CALL: LazyLock<Regex> = LazyLock::new(|| {
        let text = r#""(?:[^"\\\n]|\\.)*""#;
        let inner = format!(r#"(?:[^()"]|{text})*"#);
        let nested = format!(r#"(?:[^()"]|{text}|\({inner}\))*"#);
        Regex::new(&format!(r"(?m)^[ \t]*[A-Z][A-Z0-9_]+\({nested}\)[ \t]*;?"))
            .expect("정규식이 맞다")
    });
    if !src.contains("namespace") {
        return None;
    }
    // 매크로와 이름공간 사이에 지시문이 있어도 이어 읽는다.
    let bare = without_directives(&bare_code(src));
    let all: Vec<_> = CALL.find_iter(src).map(|m| m.range()).collect();
    let mut next = None;
    let mut names = Vec::new();
    let mut out: Option<Vec<u8>> = None;
    for m in all.into_iter().rev() {
        let rest = &bare[m.end..];
        let after = m.end + (rest.len() - rest.trim_start().len());
        let opens = rest.trim_start().strip_prefix("namespace");
        let opens = opens.is_some_and(|r| r.starts_with([' ', '\n', '{', '\t']));
        if !opens && next != Some(after) || bare[m.clone()].trim().is_empty() {
            continue;
        }
        let start = m.start + (bare[m.clone()].len() - bare[m.clone()].trim_start().len());
        next = Some(start);
        let name = src[start..].split('(').next().unwrap_or("").trim();
        names.push((start, name.to_owned()));
        let to = out.get_or_insert_with(|| src.as_bytes().to_vec());
        to[m]
            .iter_mut()
            .filter(|b| **b != b'\n')
            .for_each(|b| *b = b' ');
    }
    Some((String::from_utf8(out?).ok()?, names))
}

/// 이름공간을 여닫는 매크로의 이름인가(`MY_BEGIN_NAMESPACE`, `MY_NS_END`). 여는 것이면 참이다.
pub fn opens_space(name: &str) -> Option<bool> {
    let words: Vec<&str> = name.split('_').collect();
    let how = |w: &str| match w {
        "BEGIN" | "OPEN" | "START" | "ENTER" => Some(true),
        "END" | "CLOSE" | "STOP" | "EXIT" | "LEAVE" => Some(false),
        _ => None,
    };
    // Objective-C의 `NS_ASSUME_NONNULL_BEGIN`은 이름공간이 아니다. `NS`면 두 낱말이 붙어 있어야 한다.
    let near = words.windows(2).find_map(|w| match w {
        ["NAMESPACE" | "NS", x] | [x, "NAMESPACE" | "NS"] => how(x),
        _ => None,
    });
    // `MY_BEGIN_SUB_NAMESPACE`
    let mut all = words.iter().filter_map(|w| how(w));
    let one = all.next().filter(|_| all.next().is_none());
    near.or(one.filter(|_| words.contains(&"NAMESPACE")))
}

/// 매크로를 바꿔 적은 원문 `now`에서 처음 연 이름공간.
fn lost_space(before: &str, now: &str) -> Option<String> {
    let mut lines = before.lines().zip(now.lines());
    let (_, line) = lines.find(|(a, b)| a != b && b.starts_with("namespace "))?;
    let name = line["namespace ".len()..].split('{').next()?.trim();
    (!name.is_empty()).then(|| name.replace("::", "."))
}

/// `#define MY_BEGIN_NAMESPACE namespace a { inline namespace v1 {`와 `#define MY_NAMESPACE a`의 이름과 `a`.
fn space_macros(src: &str) -> Vec<(String, String)> {
    static DEFINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?m)^[ \t]*#[ \t]*define[ \t]+([A-Z]\w*)(?:\([ \t]*(\w*)[ \t]*\))?[ \t]+((?:[^\\\n]|\\\r?\n)+)$",
        )
        .expect("정규식이 맞다")
    });
    static OPEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(inline |using )?\bnamespace ([\w:]+)|\b([A-Z][A-Z0-9_]*)\b")
            .expect("정규식이 맞다")
    });
    // `#define MY_NAMESPACE a __attribute__((visibility("hidden")))`
    static MARK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r" (?:__attribute__ ?\(\(.*\)\)|\[\[.*\]\])$").expect("정규식이 맞다")
    });
    let mut out: Vec<(String, String)> = Vec::new();
    for c in DEFINE.captures_iter(src) {
        let (name, body) = (&c[1], c[3].replace('\\', " "));
        if !name.split('_').any(|w| matches!(w, "NAMESPACE" | "NS"))
            || out.iter().any(|o| o.0 == name)
        {
            continue;
        }
        let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
        // `#define B A { namespace b`처럼 다른 매크로로 열기도 한다. 그 뜻은 이을 때 푼다.
        let spaces = OPEN.captures_iter(&body).filter_map(|c| match c.get(3) {
            Some(m) => Some(m.as_str()).filter(|m| opens_space(m) == Some(true)),
            None => c.get(2).filter(|_| c.get(1).is_none()).map(|m| m.as_str()),
        });
        let mut spaces: Vec<String> = spaces.map(|s| s.replace("::", ".")).collect();
        // `#define MY_BEGIN_NAMESPACE(name) namespace a { namespace name {`의 name은 부른 자리에 적혀 있다.
        if let Some(param) = c.get(2) {
            if spaces.pop().as_deref() == Some(param.as_str())
                && !spaces.iter().any(|s| s == param.as_str())
            {
                out.push((name.to_owned(), spaces.join(".")));
            }
            continue;
        }
        let body = MARK.replace(&body, "");
        let word = body
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':'));
        if !spaces.is_empty() {
            out.push((name.to_owned(), spaces.join(".")));
        } else if word && !body.starts_with(|c: char| c.is_ascii_digit()) {
            out.push((name.to_owned(), body.trim_matches(':').replace("::", ".")));
        }
    }
    out
}

/// 이름공간을 여닫는 매크로(`#define NS_BEGIN namespace a {`)를 쓴 줄을 그 내용으로 바꾼다. 줄 수는 그대로다.
/// 이 파일에 뜻이 없는 것(`far`면)은 다른 파일의 매크로다. 이름공간을 여닫는 짝으로 바꾸고 이름은 이을 때 푼다.
fn with_spaces(src: &str, far: bool) -> Option<String> {
    static DEFINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^[ \t]*#[ \t]*define[ \t]+(\w+)[ \t]+((?:[^\\\n]|\\\r?\n)+)$")
            .expect("정규식이 맞다")
    });
    static BODY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?:(?:inline )?namespace(?: [\w:]+)? ?\{ ?)+|(?:\} ?)+)$")
            .expect("정규식이 맞다")
    });
    static ALONE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^[ \t]*(\w+)(?:\([ \t]*([\w:]*)[ \t]*\))?[ \t]*;?[ \t\r]*$")
            .expect("정규식이 맞다")
    });
    let mut all: HashMap<&str, String> = HashMap::new();
    for c in DEFINE.captures_iter(src) {
        let body = c[2].replace('\\', " ");
        let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
        if BODY.is_match(&body) {
            // 조건마다 다르게 정한 것은 맨 앞의 짝을 쓴다.
            all.entry(c.get(1)?.as_str()).or_insert(body);
        }
    }
    let count = |c: char| all.values().map(|b| b.matches(c).count()).sum::<usize>();
    if count('{') != count('}') {
        all.clear();
    }
    // 여러 줄로 적은 `#define`의 마지막 줄은 매크로를 쓴 것이 아니다.
    let within = |at: usize| {
        let before = src[..at].trim_end_matches('\n').trim_end_matches('\r');
        at > 0 && before.ends_with('\\')
    };
    if far {
        let names = ALONE
            .captures_iter(src)
            .filter(|c| c.get(0).is_some_and(|m| !within(m.start())))
            .filter_map(|c| Some(c.get(1)?.as_str()));
        let mut found: Vec<(&str, bool)> = names
            .filter(|n| !all.contains_key(n))
            .filter_map(|n| Some((n, opens_space(n)?)))
            .collect();
        // 여는 것과 닫는 것의 수가 맞아야 짝이다.
        if found.iter().filter(|x| x.1).count() * 2 == found.len() {
            for (n, open) in found.drain(..) {
                let text = if open {
                    format!("namespace {n} {{")
                } else {
                    "}".to_owned()
                };
                all.insert(n, text);
            }
        }
    }
    if all.is_empty() {
        return None;
    }
    let out = ALONE.replace_all(src, |c: &regex::Captures| {
        let used = c.get(0).is_some_and(|m| !within(m.start()));
        let Some(text) = all.get(&c[1]).filter(|_| used) else {
            return c[0].to_owned();
        };
        match c.get(2).filter(|a| !a.is_empty()) {
            Some(a) if text.starts_with("namespace ") => {
                format!("namespace {}::{} {{", &c[1], a.as_str())
            }
            _ => text.clone(),
        }
    });
    Some(out.into_owned())
}

/// 함수 밖에서 `;` 없이 한 줄을 차지한 매크로(`DISABLE_WARNINGS(4251)`)를 같은 길이의 빈칸으로 지우고, 지운 것의 자리와 이름을 돌려준다.
/// 문법은 뒤에 오는 선언을 그 매크로에 붙여 읽어 감싼 클래스나 이름공간까지 놓친다.
fn without_lone_macros(src: &str) -> Option<(String, Vec<(usize, String)>)> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        let nested = r"(?:[^()]|\((?:[^()]|\([^()]*\))*\))*";
        Regex::new(&format!(
            r"(?m)^[ \t;]*([A-Z][A-Z0-9_]{{2,}}[a-z]?)[ \t]*\({nested}\)[ \t\r]*$"
        ))
        .expect("정규식이 맞다")
    });
    static HOLDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:namespace|class|struct|union|enum|extern)\b").expect("정규식이 맞다")
    });
    let bare = bare_code(src);
    let all: Vec<_> = LINE.captures_iter(&bare).collect();
    // 자리마다 감싼 중괄호가 모두 이름공간이나 타입의 것인가.
    let mut marks = all.iter().filter_map(|c| c.get(0)).peekable();
    let (mut inside, mut head, mut outer) = (Vec::new(), 0, Vec::new());
    for (i, c) in bare.char_indices() {
        while marks.next_if(|m| m.start() <= i).is_some() {
            outer.push(!inside.contains(&false));
        }
        match c {
            '{' => {
                let h = bare[head..i].trim_end();
                let body = [")", "const", "noexcept", "override", "final", "="];
                inside.push(HOLDS.is_match(h) && !body.iter().any(|w| h.ends_with(w)));
                head = i + 1;
            }
            '}' => {
                inside.pop();
                head = i + 1;
            }
            ';' => head = i + 1,
            _ => {}
        }
    }
    let mut to = src.as_bytes().to_vec();
    let mut names = Vec::new();
    for (c, outer) in all.iter().zip(outer) {
        let (Some(whole), Some(name)) = (c.get(0), c.get(1)) else {
            continue;
        };
        let next = bare[whole.end()..].trim_start();
        // 뒤에 몸통이나 이어지는 식이 오면 매크로가 선언의 일부다.
        // `#define`의 이어진 줄이다.
        let defines = bare[..whole.start()].trim_end().ends_with('\\');
        if !outer || defines || next.starts_with(['{', ':', '=', '.', ',', '(', '<', '-', '+']) {
            continue;
        }
        names.push((name.start(), name.as_str().to_owned()));
        (to[whole.range()].iter_mut())
            .filter(|b| **b != b'\n')
            .for_each(|b| *b = b' ');
    }
    if names.is_empty() {
        return None;
    }
    Some((String::from_utf8(to).ok()?, names))
}

/// `if`를 대신하는 매크로(`#define MY_IF if constexpr`, `MY_IF (a) { … } else MY_IF (b) { … }`)를 `if`로 되돌린다.
fn with_ifs(src: &str) -> Option<String> {
    static NAMES: LazyLock<[Regex; 2]> = LazyLock::new(|| {
        let nested = r"(?:[^()]|\((?:[^()]|\([^()]*\))*\))*";
        [
            r"(?m)^[ \t]*#[ \t]*define[ \t]+([A-Za-z_]\w+)[ \t]+if(?:[ \t]+constexpr)?[ \t\r]*$",
            &format!(r"\belse[ \t]+([A-Z][A-Z0-9_]{{2,}})[ \t]*\({nested}\)\s*\{{"),
        ]
        .map(|r| Regex::new(r).expect("정규식이 맞다"))
    });
    let names: std::collections::HashSet<&str> = (NAMES.iter())
        .flat_map(|r| r.captures_iter(src))
        .filter_map(|c| Some(c.get(1)?.as_str()))
        .collect();
    let mut out = src.as_bytes().to_vec();
    for name in &names {
        for (i, _) in src.match_indices(name) {
            let end = i + name.len();
            let word = |c: char| c.is_alphanumeric() || c == '_';
            if !src[..i].ends_with(word)
                && src[end..].trim_start_matches([' ', '\t']).starts_with('(')
            {
                out[i..end].fill(b' ');
                out[i..i + 2].copy_from_slice(b"if");
            }
        }
    }
    (out != src.as_bytes()).then(|| String::from_utf8(out).ok())?
}

/// C 계열에서 선언을 꾸미기만 하는 매크로를 같은 길이의 빈칸으로 지운다. 전처리를 하지 않으므로 남겨 두면
/// `class FOO_EXPORT Bar { … }`가 클래스로 읽히지 않는다. 매크로 이름은 대문자로만 쓰는 관례를 따른다.
fn without_macros(src: &str) -> std::borrow::Cow<'_, str> {
    if let Some(s) = with_ifs(src) {
        return without_macros(&s).into_owned().into();
    }
    static MACROS: LazyLock<[Regex; 19]> = LazyLock::new(|| {
        [
            // `class FOO_EXPORT Bar`
            r"\b(?:class|struct|union|enum)\s+([A-Z][A-Z0-9_]*_[A-Z0-9_]*(?:\([^()\n]*\))?)(?:\s+([A-Z][A-Z0-9_]*_[A-Z0-9_]*))?\s+(?:\[\[[^\]\n]*\]\]\s*)*[A-Za-z_]\w*\s*(?:final\s*)?[:{]",
            // 한 줄을 혼자 차지한 매크로. 뒤에 주석을 달기도 한다.
            r"(?m)^[ \t]*([A-Z][A-Z0-9_]{3,})[ \t]*(?://.*|/\*[^*\n]*\*/[ \t]*)?$",
            // `FOO_API int f()`
            r"(?m)^[ \t]*((?:[A-Z][A-Z0-9]*_)*(?:EXPORTS?|API|EXTERN|PUBLIC|INLINE|DEPRECATED))[ \t]+[A-Za-z_]",
            // `typedef NS_ENUM(NSInteger, Kind) {` → `enum Kind {`
            r"(typedef\s+NS_(?:CLOSED_)?(?:ENUM|OPTIONS)\(\s*\w+\s*,)\s*\w+\s*(\))\s*\{",
            // `void f() const LOCKS_EXCLUDED(mu) {`
            r"\)\s*(?:const\s*)?(?:override\s*)?([A-Z][A-Z0-9]*_[A-Z0-9_]+(?:\([^()\n]*\))?)\s*(?:override\s*)?[{;]",
            // `int x GUARDED_BY(mu);`
            r"\w[ \t]+([A-Z][A-Z0-9]*_[A-Z0-9_]+\((?:[^()\n]|\([^()\n]*\))*\))\s*(?:=[^=\n]*)?;",
            // `MY_NODISCARD std::size_t count() const`. 뒤에 타입과 이름이 따로 있어야 한다.
            r"(?m)^[ \t]*(?:(?:static|inline|virtual|constexpr|explicit|friend)[ \t]+)*([A-Z][A-Z0-9]*_[A-Z0-9_]+)(?:[ \t]+([A-Z][A-Z0-9]*_[A-Z0-9_]+))?[ \t]+(?:[A-Za-z_:][\w:]*(?:<[^;{}()\n]*>)?[ \t*&]+)+~?[A-Za-z_][\w:]*[ \t]*\(",
            // `MY_CONSTEXPR Name() : a(1) {`, `constexpr MY_INLINE Name() : a(1) {`, `MY_CONSTEXPR ~Name()`
            r"(?m)^[ \t]*(?:template[ \t]*<[^;{}()\n]*>[ \t]*)?(?:(?:inline|constexpr|explicit)[ \t]+)*([A-Z][A-Z0-9]*_[A-Z0-9_]+)(?:[ \t]+([A-Z][A-Z0-9]*_[A-Z0-9_]+))?[ \t]+(?:explicit[ \t]+)?(?:~[A-Za-z_]\w*[ \t]*\(|(?:[A-Za-z_]\w*::)+operator\b|(?:[A-Za-z_]\w*::)*[A-Za-z_]\w*\([^;{}]*\)\s*(?:noexcept\s*)?:\s*\w|(?:[A-Za-z_]\w*::)+[A-Za-z_]\w*\([^;{}]*\)\s*\{)",
            // `MY_TRY {`
            r"(?m)^[ \t]*([A-Z][A-Z0-9]*_[A-Z0-9_]+)[ \t]*\{",
            // `MY_CATCH(...) {`
            r"([A-Z][A-Z0-9]*_[A-Z0-9_]+[ \t]*\(\.\.\.\))\s*\{",
            // `class LOCKABLE Mutex {`. 밑줄이 없으면 뒤의 이름이 작은 글자를 담아야 한다.
            r"\b(?:class|struct)\s+([A-Z][A-Z0-9]+)\s+[A-Z]\w*[a-z]\w*\s*(?:final\s*)?[:{]",
            // 선언 앞의 한 줄을 차지한 `MY_DEPRECATED_MSG("…")`
            r#"(?m)^[ \t]*([A-Z][A-Z0-9]*_[A-Z0-9_]+\("(?:[^"\\\n]|\\.)*"\))[ \t]*\n\s*[A-Za-z_]"#,
            // `void MY_CALL f(`, `jint JNICALL f(`
            r"(?m)^[ \t]*(?:[A-Za-z_][\w:]*(?:<[^;{}()\n]*>)?[ \t*&]+)+([A-Z][A-Z0-9_]{3,})[ \t]+[A-Za-z_][\w:]*[ \t]*\(",
            // `MY_FN static …`
            r"(?m)^[ \t]*([A-Z][A-Z0-9]*_[A-Z0-9_]+)[ \t]+(?:static|inline|constexpr|virtual|class|struct|union|enum)\b",
            // `static MY_INLINE`와 줄을 바꿔 적은 타입과 이름
            r"\b(?:static|inline|constexpr|virtual)[ \t]+([A-Z][A-Z0-9]*_[A-Z0-9_]+)[ \t]*\n\s*[A-Za-z_][\w:]*(?:<[^;{}()]*>)?[\s*&]+[A-Za-z_]\w*[ \t]*\(",
            // `extern template struct MY_API Box<int>;`
            r"\btemplate\s+(?:class|struct|union)\s+([A-Z][A-Z0-9]*_[A-Z0-9_]+)\s+[A-Za-z_][\w:]*\s*<",
            // `extern template class Box<int>;`의 `extern`. 문법이 읽지 못한다.
            r"\b(extern)[ \t]+template\s+(?:class|struct|union)\b",
            // `a < unsigned(b)` → `a < uint32_t(b)`. 문법은 한 낱말 타입의 변환만 읽는다.
            r"(?:[(,=<>!&|+\-*/%?:\[]|\breturn\b)\s*(unsigned)\(",
            // `MY_CONSTEXPR typename A<T>::type f(`. 타입 앞에 다른 타입이 올 수 없다.
            r"(?m)^[ \t]*(?:(?:static|inline|virtual|constexpr|explicit|friend)[ \t]+)*([A-Z][A-Z0-9]*_[A-Z0-9_]+)[ \t]+typename\b",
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
            let before = match i {
                1 => before_macros(&code[..whole.start()]),
                8 => code[..whole.start()].trim_end().chars().last(),
                _ => None,
            };
            let after = src[whole.end()..].trim_start().chars().next();
            if i == 8 && before.is_some_and(|c| !matches!(c, ';' | '{' | '}' | ':' | ')')) {
                continue;
            }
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
            // `(float) MY_PI;`에서 `MY_PI`는 값이다.
            let before = &src[..=whole.start()];
            if i == 4 && (after_condition(before) || !cpp::takes_params(before)) {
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
            // `MY_STATUS A::f() {`의 `MY_STATUS`는 타입일 수 있다. `A::A() {`는 생성자다.
            if i == 7 && whole.as_str().ends_with('{') {
                let name = whole.as_str().split('(').next().unwrap_or("");
                let mut segs = name.rsplit("::").map(str::trim);
                let (last, up) = (segs.next(), segs.next());
                let up = up.map(|u| u.rsplit(char::is_whitespace).next().unwrap_or(u));
                if last != up {
                    continue;
                }
            }
            // `static HANDLE open(`의 `HANDLE`은 타입이다. 앞에 타입이 따로 있어야 한다.
            if i == 12
                && (word.is_empty()
                    && !src[..c.get(1).map_or(0, |m| m.start())]
                        .trim_end()
                        .ends_with(['*', '&', '>'])
                    || matches!(
                        word,
                        "static"
                            | "inline"
                            | "extern"
                            | "const"
                            | "virtual"
                            | "constexpr"
                            | "explicit"
                            | "friend"
                            | "typedef"
                            | "struct"
                            | "class"
                            | "enum"
                            | "union"
                            | "unsigned"
                            | "signed"
                            | "volatile"
                            | "return"
                            | "else"
                            | "new"
                            | "case"
                            | "goto"
                            | "throw"
                            | "register"
                            | "define"
                            | "co_return"
                            | "co_await"
                            | "typename"
                            | "mutable"
                            | "using"
                    )
                    || word.len() > 1 && !word.contains(char::is_lowercase))
            {
                continue;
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
                if i == 17 {
                    buf[m.range()].copy_from_slice(b"uint32_t");
                }
            }
        }
    }
    out.map_or(src.into(), |b| {
        String::from_utf8(b).map_or(src.into(), Into::into)
    })
}

/// 한 줄을 혼자 차지한 매크로(`MY_PUSH`, `MY_PUSH(1)`)들을 건너뛴 앞의 글자.
fn before_macros(code: &str) -> Option<char> {
    let mut rest = code.trim_end();
    loop {
        let at = rest.rfind('\n').map_or(0, |i| i + 1);
        let line = rest[at..].trim();
        let name = line.split('(').next().unwrap_or("").trim_end();
        let caps = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
        let lone = name.len() > 3 && name.chars().all(caps);
        if !lone || line.len() > name.len() && !line.ends_with(')') {
            return rest.chars().last();
        }
        rest = rest[..at].trim_end();
    }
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

/// C에는 없는 구문이 있는가. `#ifdef __cplusplus` 안의 것은 C에서도 쓰는 머리말에 적으므로 뺀다.
fn only_cpp(src: &str) -> bool {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        let all = r"(?m)^[ \t]*(?:namespace(?:\s+[\w:]+)?\s*\{|template\s*<|class\s+\w+[^;{}()]*\{|(?:public|private|protected)\s*:)";
        Regex::new(all).expect("정규식이 맞다")
    });
    WORDS.is_match(&without_block(&bare_code(src), "__cplusplus"))
}

/// `#ifdef __OBJC__`부터 그 짝(`#else`, `#endif`)까지를 뺀 줄들.
fn without_objc(src: &str) -> String {
    without_block(src, "__OBJC__")
}

/// `name`을 정했을 때만 쓰는 줄들을 뺀 것.
fn without_block(src: &str, name: &str) -> String {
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
                && word.contains(name) =>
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

/// C++의 `struct MY_ALIGNED A { … }`는 오류 없이 매개변수가 없는 함수로 읽힌다. 그렇게 읽힌 곳의 수.
fn misread(n: Node) -> usize {
    let here = n.kind() == "function_definition"
        && (n.child_by_field_name("type")).is_some_and(|t| t.kind().ends_with("_specifier"))
        && (n.child_by_field_name("declarator")).is_some_and(|d| d.kind() == "identifier");
    // 함수의 몸통에는 드물어 이름공간과 클래스의 몸통까지만 내려간다.
    let deep = !matches!(n.kind(), "compound_statement" | "expression_statement");
    let mut c = n.walk();
    let inner = match deep {
        true => n.named_children(&mut c).map(misread).sum(),
        false => 0,
    };
    usize::from(here) + inner
}

/// 깨져서 통째로 건너뛴 곳의 크기.
fn broken(n: Node) -> usize {
    if n.is_error() {
        return n.byte_range().len();
    }
    if !n.has_error() {
        return 0;
    }
    let mut c = n.walk();
    n.children(&mut c).map(broken).sum()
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
    } else if lang.name == "kotlin" && s.trim_end().ends_with('`') {
        // `fun `이름에 빈칸이 있기도 하다`()`
        let s = s.trim_end().trim_end_matches('`');
        s.rsplit('`').next().unwrap_or(s).to_owned()
    } else if matches!(lang.name, "ruby" | "swift")
        && !s.trim().is_empty()
        && !s.contains(char::is_alphanumeric)
        && !s.contains(['_', '('])
    {
        // `[]=`, `<=>`
        s.trim().to_owned()
    } else if lang.name == "scala"
        && !s
            .trim()
            .starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '`' | '$'))
    {
        // `&>`, `*>`
        s.split_whitespace().next().unwrap_or("").to_owned()
    } else if let Some(op) = s
        .trim()
        .strip_prefix("operator")
        .filter(|o| !o.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
    {
        // `operator []`, `operator==`
        format!("operator{}", op.split_whitespace().collect::<String>())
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
