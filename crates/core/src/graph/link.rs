//! 잇기: 파일마다 뽑은 것을 관계로 만든다(spec/02 4.16절).
//!
//! 1. 파일 단위: import를 풀어 파일마다 어떤 이름이 어느 파일에서 왔는지와 통째로 보이는 파일들을 만든다(`Files`).
//! 2. 함수 단위: 부른 이름을 정의에 잇는다. 앞에 붙은 값의 타입을 이 파일의 선언에서 찾고, 없으면 파일 단위의 결과를 따라
//!    값이 온 곳으로 간다. 부른 함수가 돌려준 값은 그 함수로, 매개변수는 그 함수를 부르는 쪽들이 넘긴 값으로 거슬러 간다.
//!    넘긴 값을 또 넘기는 일이 있어 새로 알게 되는 타입이 없을 때까지 되풀이한다.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use super::builtins::{
    Prim, closed, constant_of, derefs, in_libc, is_builtin, is_map, is_std_header, java_basic,
    java_widens, keeps_type, macro_keeps, of_shell, on_all, prim, stands_for, unwraps,
};
use super::lang::resolve::{Layout, distance, file_name, nearest};
use super::lang::target;
use super::lang::{
    Def, DefKind, Expr, Extracted, How, Import, Imports, Lang, Lit, Own, Ref, RefKind, TRAILING,
    joined, opens_space, split_top, written_arity,
};

/// C++에서 선언한 함수의 클래스와 이름.
type Declared<'a> = (Option<&'a str>, &'a str);

/// 되풀이 상한. 값이 이만큼 여러 함수를 거쳐 가면 그 뒤는 모르는 것으로 둔다.
const MAX_ROUNDS: usize = 200;
/// 값 하나의 답이 이보다 많이 바뀌면 몇 가지 답을 오가는 것이다.
const MAX_CHANGES: usize = 8;
/// 한 타입에 형 인자를 겹쳐 두는 깊이와, 그 안에 두는 타입의 수.
const MAX_NEST: usize = 8;
const MAX_PARTS: usize = 200;
/// 한 번에 거슬러 가는 깊이. 더 깊은 것은 앞 되풀이에서 알아낸 값으로 잇는다.
const MAX_DEPTH: usize = 60;

pub struct FileFacts {
    pub path: String,
    pub lang: &'static Lang,
    pub facts: Extracted,
}

/// 정의 하나: (파일 순번, 그 파일 `defs`의 순번).
pub type DefId = (usize, usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EdgeKind {
    Import,
    Call,
    Extends,
}

impl EdgeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EdgeKind::Import => "import",
            EdgeKind::Call => "call",
            EdgeKind::Extends => "extends",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub kind: EdgeKind,
    pub from: (usize, Option<usize>),
    pub to: (usize, Option<usize>),
    pub certain: bool,
    /// 관계가 적힌 줄.
    pub line: usize,
}

/// 이름공간을 여는 매크로(`MY_BEGIN_NAMESPACE`)로 적힌 곳을 그 뜻을 정한 파일에서 찾아 이름공간으로 바꾼다.
fn open_spaces(files: &mut [FileFacts]) {
    let mut all: HashMap<String, String> = HashMap::new();
    for (name, ns) in files.iter().flat_map(|f| &f.facts.opens) {
        all.entry(name.clone()).or_insert_with(|| ns.clone());
    }
    let plain = |ns: &str| {
        let mut ns = ns.to_owned();
        // 매크로의 뜻에 또 매크로가 들 수 있다.
        for _ in 0..4 {
            let segs = ns.split('.').filter_map(|s| match all.get(s) {
                Some(to) if to != s => Some(to.as_str()),
                _ => (opens_space(s) != Some(true)).then_some(s),
            });
            let next = segs.filter(|s| !s.is_empty()).collect::<Vec<_>>().join(".");
            if next == ns {
                break;
            }
            ns = next;
        }
        ns
    };
    for f in files.iter_mut().filter(|f| f.lang.name == "cpp") {
        let out = &mut f.facts;
        let spaces = out.places.iter_mut().map(|p| &mut p.ns);
        for ns in spaces
            .chain(&mut out.using)
            .chain(out.picks.iter_mut().map(|p| &mut p.0))
            .filter(|s| s.contains(|c: char| c.is_uppercase()))
        {
            *ns = plain(ns);
        }
        for (a, b) in out.shared_using.iter_mut().chain(&mut out.shared_nicks) {
            (*a, *b) = (plain(a), plain(b));
        }
        // `MY_NAMESPACE::f()`
        let named = all.keys().filter(|n| opens_space(n).is_none());
        out.nicks.extend(named.map(|n| (n.clone(), plain(n))));
    }
}

/// C++에서 이름공간 밖에 앞이름을 붙여 적은 정의(`void ns::f() { … }`)를 그 이름공간의 것으로 바꾼다.
/// 한 파일만 보아서는 `ns`가 이름공간인지 타입인지 모른다.
fn qualified_spaces(files: &mut [FileFacts]) {
    let (mut spaces, mut types) = (HashSet::new(), HashSet::new());
    for f in files.iter().filter(|f| f.lang.name == "cpp") {
        for s in f.facts.spaces() {
            let all = prefixes(&s).filter(|p| !p.is_empty());
            spaces.extend(all.map(str::to_owned));
        }
        let all = f.facts.defs.iter().filter(|d| d.kind.holds_methods());
        types.extend(all.map(|d| joined(&f.facts.places[d.place].ns, &d.name)));
    }
    for f in files.iter_mut().filter(|f| f.lang.name == "cpp") {
        let out = &mut f.facts;
        // `using namespace a; using namespace b;`의 b는 `a::b`일 수 있다. 감싼 이름공간의 것일 수도 있다.
        let full = |around: &str, seen: &[String], u: &str| {
            let seen = seen.iter().map(String::as_str);
            let mut all = prefixes(around).chain(seen).map(|r| joined(r, u));
            all.find(|s| spaces.contains(s))
        };
        for i in 0..out.using.len() {
            if let Some(s) = full("", &out.using[..i], &out.using[i]) {
                out.using[i] = s;
            }
        }
        for (around, u) in &mut out.shared_using {
            if let Some(s) = full(around, &out.using, u) {
                *u = s;
            }
        }
        let mut moved = vec![false; out.places.len()];
        for (p, moved) in out.places.iter_mut().zip(&mut moved) {
            let Some(Own::Name(n)) = &p.own else { continue };
            // 타입 안에는 앞이름을 붙여 정의하지 못한다. `static A::B (min)() { … }`를 잘못 읽은 것이다.
            if types.contains(&p.ns) {
                continue;
            }
            let path = n.trim_start_matches(':').replace("::", ".");
            let (first, rest) = path.split_once('.').unwrap_or((&path, ""));
            let path = match out.nicks.iter().find(|(a, _)| a == first) {
                Some((_, of)) => joined(of, rest),
                None => path,
            };
            let roots: Vec<&str> = if n.starts_with(':') {
                vec![""]
            } else {
                let using = out.using.iter().map(String::as_str);
                prefixes(&p.ns).chain(using).collect()
            };
            let mut all = roots.iter().map(|r| joined(r, &path));
            if let Some(ns) = all.find(|s| spaces.contains(s) || types.contains(s))
                && !types.contains(&ns)
            {
                p.ns = ns;
                p.own = None;
                *moved = true;
            }
        }
        for d in out.defs.iter_mut().filter(|d| moved[d.place]) {
            d.parent = None;
            if d.kind == DefKind::Method {
                d.kind = DefKind::Function;
            }
        }
    }
}

/// `manifests`는 `resolve::is_manifest`인 파일의 (경로, 내용).
pub fn link(files: &mut [FileFacts], manifests: &[(String, String)]) -> Vec<Edge> {
    open_spaces(files);
    qualified_spaces(files);
    let files = &*files;
    let linker = Linker::new(files, manifests);
    let outcomes = linker.settle();
    let mut edges: HashMap<(EdgeKind, _, _), Edge> = HashMap::new();
    let mut add = |e: Edge| {
        let old = edges
            .entry((e.kind, e.from, e.to))
            .or_insert_with(|| e.clone());
        // 확인된 관계의 줄은 그것을 확인한 호출의 줄이다.
        old.line = match (old.certain, e.certain) {
            (false, true) => e.line,
            (true, false) => old.line,
            _ => old.line.min(e.line),
        };
        old.certain |= e.certain;
    };
    for (f, links) in linker.imports.iter().enumerate() {
        for (to, line) in links {
            add(Edge {
                kind: EdgeKind::Import,
                from: (f, None),
                to: (*to, None),
                certain: true,
                line: *line,
            });
        }
    }
    for ((f, r), o) in outcomes {
        let r = &files[f].facts.refs[r];
        // 파일이 여럿인 패키지를 들여왔으면 실제로 쓴 파일로 선을 긋는다.
        for (tf, _) in o.targets.iter().filter(|_| o.certain) {
            if let Some(line) = linker.packages[f].get(tf).filter(|_| *tf != f) {
                add(Edge {
                    kind: EdgeKind::Import,
                    from: (f, None),
                    to: (*tf, None),
                    certain: true,
                    line: *line,
                });
            }
        }
        for (d, sure) in linker.named_functions(f, r, &o) {
            add(Edge {
                kind: EdgeKind::Call,
                from: (f, r.from),
                to: (d.0, Some(d.1)),
                certain: sure,
                line: r.line,
            });
        }
        let kind = match r.kind {
            RefKind::Call => EdgeKind::Call,
            RefKind::Extends => EdgeKind::Extends,
        };
        for (tf, td) in o.targets {
            add(Edge {
                kind,
                from: (f, r.from),
                to: (tf, Some(td)),
                certain: o.certain,
                line: r.line,
            });
        }
    }
    for (f, file) in files.iter().enumerate() {
        for (from, place, e, line) in &file.facts.hands {
            for (d, sure) in linker.as_function(f, *place, e) {
                add(Edge {
                    kind: EdgeKind::Call,
                    from: (f, *from),
                    to: (d.0, Some(d.1)),
                    certain: sure,
                    line: *line,
                });
            }
        }
    }
    for (f, file) in files.iter().enumerate() {
        for op in &file.facts.ops {
            for d in linker.operate(f, op) {
                add(Edge {
                    kind: EdgeKind::Call,
                    from: (f, op.from),
                    to: (d.0, Some(d.1)),
                    certain: true,
                    line: op.line,
                });
            }
        }
    }
    let mut edges: Vec<Edge> = edges.into_values().collect();
    edges.sort_by_key(|e| (e.from, e.line, e.kind, e.to));
    edges
}

/// (파일, 보이는 이름, 가린 이름)
type Shown = (usize, Vec<String>, Vec<String>);

/// import가 들여온 이름 하나가 가리키는 곳.
#[derive(Clone, PartialEq, Eq)]
struct Binding {
    files: Vec<usize>,
    /// 파일 안의 이름들. 비었으면 모듈 자체다.
    rest: Vec<String>,
    public: bool,
    /// 다른 갈래에서 같은 이름으로 들여온 것(Python의 `if … : import a as x`, `else: import b as x`).
    more: Vec<Binding>,
}

/// 통째로 보이는 파일 하나.
struct Open {
    file: usize,
    public: bool,
    /// 갈래 안에서 들여왔다. 앞의 것을 덮는지 모른다.
    branch: bool,
    hidden: Vec<String>,
    /// 글자 그대로 끼워 넣은 파일(`#include`). 그 안의 비공개 정의도 보인다.
    whole: bool,
}

/// 메서드와 필드를 담은 것.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Owner {
    Type(DefId),
    /// 타입 선언 없이 함수를 담은 것: (파일, 이름).
    Object(usize, String),
}

/// 부른 이름을 이은 결과.
#[derive(Debug, Clone, Default, PartialEq, Hash)]
struct Outcome {
    targets: Vec<DefId>,
    certain: bool,
    /// 어느 타입의 어느 이름인지는 확실한데 이름이 같은 것들 가운데 하나로 가리지 못했다.
    kin: bool,
    /// 워크스페이스 밖의 것을 불렀음을 안다.
    foreign: bool,
    /// 앞에 붙은 것이 타입 자체였다(`A.f(self)`).
    on_type: bool,
    /// 앞에 붙은 것의 타입(부른 뒤에도 타입이 같은 메서드에 쓴다).
    recv: Types,
}

impl Outcome {
    /// 이미 펼쳐 본 것을 또 만났다. 나온 것은 앞에서 셌으므로 답을 바꾸지 않는다.
    fn again() -> Outcome {
        Outcome {
            certain: true,
            foreign: true,
            ..Outcome::default()
        }
    }
}

/// 값의 타입으로 알아낸 것.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct Types {
    ours: BTreeSet<DefId>,
    /// 값이 아니라 타입 자체다.
    itself: bool,
    modules: BTreeSet<usize>,
    objects: BTreeSet<(usize, String)>,
    /// 이름공간.
    spaces: BTreeSet<String>,
    foreign: bool,
    /// 밖의 타입의 이름.
    names: BTreeSet<String>,
    /// 밖의 타입이 감싼 것(`Option<T>`의 T, 목록의 원소).
    inner: Option<Box<Types>>,
    unknown: bool,
    /// 우리 타입에 적어 준 형 인자(`Box<Car>`의 Car).
    given: Vec<Types>,
    /// 이름만 보고 고른 것이 섞였다.
    guessed: bool,
    /// 부르는 쪽이 넘긴 값이 섞였다.
    passed: bool,
    /// Dart에서 밖의 코드가 돌려주거나 넘겨준 것이라, 그것이 받은 것들(`ours`) 가운데 하나일 수 있다.
    maybe: Maybe,
    /// 안의 것을 바로 쓰는 껍질(`Arc<T>`)에 들었다. 껍질에도 있는 메서드(`clone`)는 껍질의 것이다.
    shell: BTreeSet<String>,
}

/// 밖의 코드가 우리 타입을 무엇으로 받았는가. 뒤의 것일수록 근거가 약하다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Maybe {
    /// 밖을 거치지 않았다.
    #[default]
    No,
    /// 형 인자로 받았다(`find<A>()`, `Provider<A>`).
    Told,
    /// 값으로 받았다(`put(a)`). 그 값을 감싼 다른 것을 돌려줄 때가 많다.
    Given,
}

/// 타입 글자와 그것을 적은 곳: (파일, 놓인 곳, 글자).
type Written<'a> = (usize, usize, &'a str);

/// 타입마다 이어 붙인 것들: (타입, 확실한가, 어떻게).
type Parents = HashMap<DefId, Vec<(DefId, bool, How)>>;

/// 타입마다 상속하며 형 인자를 채운 것들: (상속한 타입, 적은 파일, 그 파일의 몇째 참조). 밖의 타입이면 `None`이다.
type Filled = HashMap<DefId, Vec<(Option<DefId>, usize, usize)>>;

impl Types {
    fn foreign() -> Types {
        Types {
            foreign: true,
            ..Types::default()
        }
    }

    fn named(name: &str) -> Types {
        Types {
            names: [name.to_owned()].into(),
            ..Types::foreign()
        }
    }

    fn unknown() -> Types {
        Types {
            unknown: true,
            ..Types::default()
        }
    }

    fn merge(&mut self, o: Types) {
        self.itself = if self.ours.is_empty() {
            o.itself
        } else if o.ours.is_empty() {
            self.itself
        } else {
            self.itself && o.itself
        };
        if self.given.len() == o.given.len() {
            self.given
                .iter_mut()
                .zip(o.given)
                .for_each(|(a, b)| a.merge(b));
        } else if self.ours.is_empty() {
            self.given = o.given;
        } else if !o.ours.is_empty() {
            self.given.clear();
        }
        self.ours.extend(o.ours);
        self.modules.extend(o.modules);
        self.objects.extend(o.objects);
        self.spaces.extend(o.spaces);
        self.names.extend(o.names);
        self.foreign |= o.foreign;
        self.unknown |= o.unknown;
        self.guessed |= o.guessed;
        self.passed |= o.passed;
        self.maybe = self.maybe.max(o.maybe);
        self.shell.extend(o.shell.iter().cloned());
        match (&mut self.inner, o.inner) {
            (Some(a), Some(b)) => a.merge(*b),
            (a @ None, b) => *a = b,
            _ => {}
        }
    }

    /// 형 인자와 감싼 것을 겹친 깊이.
    fn depth(&self) -> usize {
        let inside = self.given.iter().chain(self.inner.as_deref());
        1 + inside.map(Types::depth).max().unwrap_or(0)
    }

    /// 안에 든 것까지 센 수.
    fn size(&self) -> usize {
        let inside = self.given.iter().chain(self.inner.as_deref());
        1 + inside.map(Types::size).sum::<usize>()
    }

    /// `depth`겹보다 깊은 것은 모르는 것으로 둔다.
    fn cut(&mut self, depth: usize) {
        for t in self.given.iter_mut().chain(self.inner.as_deref_mut()) {
            if depth <= 1 {
                *t = Types::unknown();
            } else {
                t.cut(depth - 1);
            }
        }
    }

    /// 이것을 감싼다. `f(x) { f([x]) }`에서 끝없이 겹치지 않게 어느 깊이부터는 안을 모르는 것으로 둔다.
    fn wrapped(mut self) -> Option<Box<Types>> {
        if self.depth() > 4 {
            self.cut(3);
        }
        Some(Box::new(self))
    }

    /// 우리 것이 하나라도 있는가.
    fn has_ours(&self) -> bool {
        !self.ours.is_empty()
            || !self.objects.is_empty()
            || !self.modules.is_empty()
            || !self.spaces.is_empty()
    }

    /// 감싼 것을 푼다. 감싼 것이 아니면 그대로다.
    /// Rust의 `Result<T, E>`에서 E.
    fn failed(&self) -> Option<Types> {
        let ours = self.names.contains("Result") && self.given.len() == 2;
        ours.then(|| self.given[1].clone())
    }

    fn peeled(self) -> Types {
        match self.inner {
            Some(i) => Types {
                guessed: i.guessed || self.guessed,
                passed: i.passed || self.passed,
                maybe: i.maybe.max(self.maybe),
                ..*i
            },
            None => self,
        }
    }
}

/// 이름 하나가 뜻하는 것.
#[derive(Debug, Clone)]
enum Found {
    /// 둘째 값은 확실한가.
    Defs(Vec<DefId>, bool),
    Module(Vec<usize>),
    Space(String),
    /// 파일 맨 바깥의 변수나 필드: (파일, `fields`의 순번).
    Var(usize, usize),
    /// 다른 파일이 내놓은 값.
    Value(usize, Expr),
    Foreign,
    Nothing,
    /// 후보가 여럿인데 고를 수 없다.
    Vague,
}

/// C++의 타입 글자가 가리키는 것이 `const`인가. 포인터나 참조가 아니면 안쪽이 `None`(값이면서 `const`면 참)이고, 알 수 없으면 바깥이 `None`이다.
fn pointee_const(ty: &str) -> Option<Option<bool>> {
    let ty = ty.trim();
    if ty.is_empty() || ty.contains("auto") {
        return None;
    }
    let fixed = |s: &str| {
        s.split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|w| w == "const")
    };
    let open = ty.find('<').unwrap_or(ty.len());
    let close = ty.rfind('>').map_or(open, |i| i + 1);
    let (head, args) = (&ty[..open], &ty[open.min(close)..close]);
    let tail = &ty[close.max(open)..];
    // `std::unique_ptr<const A>`
    if head.trim_end().ends_with("_ptr") {
        return Some(Some(fixed(args.trim_matches(['<', '>']))));
    }
    let outer = format!("{head} {tail}");
    match outer.find(['*', '&']) {
        Some(i) => Some(Some(fixed(outer[..i].trim()))),
        None if fixed(outer.trim()) => Some(Some(true)),
        None => Some(None),
    }
}

/// `a.b.f`를 `a.b`와 `f`로.
fn split_last(e: &Expr) -> Option<(Expr, String)> {
    match e {
        Expr::Field(x, name) => match name.rsplit_once('.') {
            Some((a, b)) => Some((Expr::Field(x.clone(), a.to_owned()), b.to_owned())),
            None => Some(((**x).clone(), name.clone())),
        },
        Expr::Slot(i, rest) if !rest.is_empty() => {
            let (a, b) = rest.rsplit_once('.').unwrap_or(("", rest));
            Some((Expr::Slot(*i, a.to_owned()), b.to_owned()))
        }
        Expr::Path(p) => {
            let (a, b) = p.rsplit_once(['.', ':'])?;
            (!b.is_empty()).then(|| (Expr::Path(a.trim_end_matches(':').to_owned()), b.to_owned()))
        }
        _ => None,
    }
}

/// `self` 없이 이름만으로 자기 메서드를 부르는 언어인가.
fn calls_own_methods(family: &str) -> bool {
    matches!(
        family,
        "jvm" | "apple" | "c" | "csharp" | "ruby" | "dart" | "solidity"
    )
}

/// 이름이 같은 함수를 매개변수로 가르는 언어인가.
fn overloads(lang: &Lang) -> bool {
    matches!(lang.family, "jvm" | "apple" | "csharp" | "solidity")
        || matches!(lang.name, "cpp" | "objc" | "typescript" | "tsx")
}

/// 연산자를 정한 메서드의 이름.
fn operator_name(lang: &str, op: &str) -> String {
    let i = match op {
        "+" => 0,
        "-" => 1,
        "*" => 2,
        "/" => 3,
        "%" => 4,
        "|" => 5,
        "&" => 6,
        "<<" => 7,
        ">>" => 8,
        "^" => 9,
        "@" => 10,
        _ => return op.to_owned(),
    };
    let python = [
        "__add__",
        "__sub__",
        "__mul__",
        "__truediv__",
        "__mod__",
        "__or__",
        "__and__",
        "__lshift__",
        "__rshift__",
        "__xor__",
        "__matmul__",
    ];
    let kotlin = ["plus", "minus", "times", "div", "rem"];
    let rust = [
        "add", "sub", "mul", "div", "rem", "bitor", "bitand", "shl", "shr", "bitxor",
    ];
    let named = match lang {
        "python" => python.get(i),
        "kotlin" => kotlin.get(i),
        "rust" => rust.get(i),
        "cpp" | "csharp" | "dart" => return format!("operator{op}"),
        _ => None,
    };
    named.map_or(op.to_owned(), |n| (*n).to_owned())
}

/// 안쪽 것부터 바깥으로: `a.b.c`, `a.b`, `a`, ``.
fn prefixes(ns: &str) -> impl Iterator<Item = &str> {
    let mut at = Some(ns);
    std::iter::from_fn(move || {
        let now = at?;
        at = match now.rfind('.') {
            Some(i) => Some(&now[..i]),
            None if now.is_empty() => None,
            None => Some(""),
        };
        Some(now)
    })
}

/// 경로의 마지막 마디.
fn last_of(name: &str) -> &str {
    name.split('<')
        .next()
        .unwrap_or(name)
        .rsplit(['.', ':'])
        .next()
        .unwrap_or(name)
}

/// Java, Kotlin, Scala가 저마다 다르게 적는 원시 타입의 이름을 맞춘다.
fn jvm_name(name: &str) -> String {
    match name {
        "Integer" => "int".to_owned(),
        "Character" => "char".to_owned(),
        _ => name.to_lowercase(),
    }
}

/// PHP의 함수와 메서드 이름은 대소문자를 가리지 않는다.
fn canon(family: &str, name: &str) -> String {
    if family == "php" {
        name.to_lowercase()
    } else {
        name.to_owned()
    }
}

type ByName<T> = HashMap<String, Vec<T>>;
/// 타입이나 물건마다 이름별 필드의 칸과, 확실한가.
type FieldsOf = HashMap<Owner, ByName<((usize, usize), bool)>>;
/// 매개변수(파일, 변수 순번) → 부르는 쪽들이 넘긴 함수와, 모르는 값이 섞였는가.
type Handed = HashMap<(usize, usize), (BTreeSet<DefId>, bool)>;
/// (파일, 호출 순번)과 그것을 이은 결과.
type Linked = Vec<((usize, usize), Outcome)>;
/// 자기부터 조상까지 찾아볼 차례와, 확실한가.
type Lineage = Rc<Vec<(DefId, bool)>>;

/// 한 번 계산한 것을 적어 둔다. 자기 자신을 거쳐 돌아오면 앞 되풀이의 값을 쓴다.
struct Memo<T> {
    now: RefCell<HashMap<(usize, usize), Option<T>>>,
    before: RefCell<HashMap<(usize, usize), Option<T>>>,
    /// 되풀이마다 답이 바뀐 횟수.
    changes: RefCell<HashMap<(usize, usize), usize>>,
    /// 서로를 가리켜 몇 가지 답을 오가는 것. 더 셈하지 않고 확실하지 않은 것으로 둔다.
    settled: RefCell<HashMap<(usize, usize), T>>,
}

impl<T> Default for Memo<T> {
    fn default() -> Self {
        Memo {
            now: RefCell::default(),
            before: RefCell::default(),
            changes: RefCell::default(),
            settled: RefCell::default(),
        }
    }
}

thread_local! {
    static PEEKING: Cell<bool> = const { Cell::new(false) };
}

/// 얕게만 셈해 본다. 도중에 끊은 값이라 적어 두지 않는다.
fn peek<T>(look: impl FnOnce() -> T) -> T {
    let before = PEEKING.replace(true);
    let t = look();
    PEEKING.set(before);
    t
}

/// 되풀이마다 커지지 않게 크기에 끝이 있는 것.
trait Bounded {
    fn bounded(self) -> Self;
    /// 이것과 저것을 오가는 것.
    fn either(self, other: Self) -> Self;
}

impl Bounded for Outcome {
    fn bounded(self) -> Self {
        self
    }

    fn either(mut self, other: Self) -> Self {
        self.certain &= other.certain && self.targets == other.targets;
        self
    }
}

impl Bounded for Types {
    /// `f(x) { f(Box(x)) }`에서는 형 인자가 되풀이마다 한 겹씩 늘어난다. 깊은 안쪽부터 모르는 것으로 둔다.
    fn bounded(mut self) -> Self {
        for depth in (2..MAX_NEST).rev() {
            if self.size() <= MAX_PARTS && self.depth() <= MAX_NEST {
                break;
            }
            self.cut(depth);
        }
        self
    }

    fn either(mut self, other: Self) -> Self {
        self.merge(other);
        self.guessed = true;
        self.bounded()
    }
}

impl<T: Clone + Default + PartialEq + Bounded> Memo<T> {
    fn get(&self, k: (usize, usize), depth: usize, make: impl FnOnce() -> T) -> T {
        if let Some(t) = self.settled.borrow().get(&k) {
            return t.clone();
        }
        match self.now.borrow().get(&k) {
            Some(Some(t)) => return t.clone(),
            Some(None) => return self.old(k),
            None if depth > MAX_DEPTH => return self.old(k),
            None => {}
        }
        self.now.borrow_mut().insert(k, None);
        let t = make().bounded();
        if PEEKING.get() {
            self.now.borrow_mut().remove(&k);
        } else {
            self.now.borrow_mut().insert(k, Some(t.clone()));
        }
        t
    }

    fn old(&self, k: (usize, usize)) -> T {
        if let Some(t) = self.settled.borrow().get(&k) {
            return t.clone();
        }
        self.before
            .borrow()
            .get(&k)
            .cloned()
            .flatten()
            .unwrap_or_default()
    }

    /// 다음 되풀이로 넘어간다. 달라진 것이 있으면 `true`.
    fn turn(&self) -> bool {
        let now = self.now.take();
        let before = self.before.replace(now);
        let now = self.before.borrow();
        let mut changed = false;
        for k in before
            .keys()
            .chain(now.keys().filter(|k| !before.contains_key(k)))
        {
            let (a, b) = (before.get(k), now.get(k));
            if a == b || self.settled.borrow().contains_key(k) {
                continue;
            }
            changed = true;
            let mut changes = self.changes.borrow_mut();
            let n = changes.entry(*k).or_default();
            *n += 1;
            if *n > MAX_CHANGES {
                let value = |x: Option<&Option<T>>| x.cloned().flatten().unwrap_or_default();
                self.settled
                    .borrow_mut()
                    .insert(*k, value(b).either(value(a)));
            }
        }
        changed
    }
}

/// 한 호출이 무엇을 부르는지 푸는 동안 펼쳐 본 것. 서로를 돌려주는 함수를 갈래마다 다시 펼치면 끝나지 않는다.
type Seen = RefCell<HashSet<(usize, Opened)>>;

#[derive(PartialEq, Eq, Hash)]
enum Opened {
    /// 변수의 순번.
    Slot(usize),
    /// 함수의 순번.
    Def(usize),
}

/// 다른 파일의 값을 거쳐 부른 것. 인자에 적은 순번은 부른 파일의 것이라 그 파일에서는 뜻이 없다.
fn abroad(r: &Ref, same: bool) -> std::borrow::Cow<'_, Ref> {
    if same || r.args.is_empty() && r.from.is_none() {
        return std::borrow::Cow::Borrowed(r);
    }
    let mut r = r.clone();
    for a in &mut r.args {
        a.value = match a.value {
            Expr::Lit(l) => Expr::Lit(l),
            _ => Expr::Unknown,
        };
        a.gives.clear();
    }
    r.from = None;
    r.place = 0;
    std::borrow::Cow::Owned(r)
}

struct Linker<'a> {
    files: &'a [FileFacts],
    layout: Layout,
    index: HashMap<&'a str, usize>,
    /// 파일 → 이 파일에서 부르는 이름 → 온 곳. 워크스페이스 밖이면 `None`.
    bound: Vec<HashMap<&'a str, Option<Binding>>>,
    /// 파일 → 이 파일에는 들이지 않고 다시 내보내기만 한 이름(`export { a } from './b'`) → 온 곳.
    given: Vec<HashMap<&'a str, Option<Binding>>>,
    /// 파일 → 함수 안에 적은 import의 순번 → 온 곳.
    bound_inside: Vec<HashMap<usize, Option<Binding>>>,
    /// 파일 → (파일 안에 적은 이름공간, 이름) → 온 곳. 그 이름공간 안에서만 보인다.
    bound_spaces: Vec<HashMap<(&'a str, &'a str), Option<Binding>>>,
    /// 파일 → 이름을 적지 않아도 보이는 파일들. 앞의 것이 먼저다.
    open: Vec<Vec<Open>>,
    /// 파일 → 이름을 적지 않아도 안의 것이 보이는 타입(`import static a.T.*`)의 자리: (파일들, 이름들).
    open_types: Vec<Vec<(Vec<usize>, Vec<String>)>>,
    /// 파일 → 통째로 들여온 C# 이름공간의 전체 이름.
    usings: Vec<Vec<String>>,
    /// Ruby에서 맨 바깥에 섞은 모듈.
    mixed: Vec<String>,
    /// Solidity의 `using L for T global`: (파일, `libs`의 순번).
    global_libs: Vec<(usize, usize)>,
    /// 매개변수(파일, 변수 순번) → 부르는 쪽들이 넘긴 함수와, 모르는 값이 섞였는가.
    handed: RefCell<Handed>,
    /// 파일마다 걸린 조건. Rust는 그 파일을 넣은 쪽(`#[cfg(unix)] mod m;`)의 것까지다.
    targets: Vec<Option<String>>,
    /// 파일 → 몸통 없이 선언만 한 C 함수.
    declares: Vec<HashSet<&'a str>>,
    /// C++ 파일 → 몸통 없이 선언만 한 함수와 그 받는 타입의 글자들.
    told: Vec<HashMap<&'a str, Vec<&'a [String]>>>,
    /// C 계열의 파일 → 그것을 바로 넣은 파일들.
    included: Vec<Vec<usize>>,
    /// C 계열의 파일이 저장소 밖의 헤더(표준은 빼고)를 넣었는가.
    outsiders: Vec<bool>,
    /// C++ 파일의 자리 → 매크로로 머리를 적은 함수(`MODULE(a, m) { … }`).
    headed: HashMap<(usize, usize), usize>,
    /// C++에서 이름을 앞에 붙이지 않아도 보이는 열거형의 값.
    choices: HashMap<&'a str, Vec<(usize, usize)>>,
    /// C++에서 선언에만 적은 기본값: (클래스, 이름)마다 받는 타입의 글자와 기본값의 수.
    defaults: HashMap<Declared<'a>, Vec<(&'a [String], usize)>>,
    /// 매개변수(파일, 변수 순번) → 그것을 함수로 부른 호출들.
    param_calls: HashMap<(usize, usize), Vec<usize>>,
    /// 매개변수 → 그것을 그대로 넘긴 (호출, 몇째 인자).
    param_passed: HashMap<(usize, usize), Vec<(usize, usize)>>,
    /// 파일 → (import한 파일, 줄).
    imports: Vec<Vec<(usize, usize)>>,
    /// 파일 → 여러 파일로 된 패키지를 들여온 것: 그 안의 파일 → 줄.
    packages: Vec<HashMap<usize, usize>>,
    /// 파일 → (이름공간, 이름) → 밖에서 이름으로 찾을 수 있는 정의.
    tops: Vec<HashMap<(&'a str, String), Vec<usize>>>,
    /// Dart 파일 → 다시 내보낸 것을 거쳐 보이는 파일. 덧붙인 함수를 볼 때 쓴다.
    seen_too: HashMap<usize, HashSet<usize>>,
    /// 파일 → 이름 → 맨 바깥 변수.
    vars: Vec<HashMap<&'a str, usize>>,
    /// (언어 묶음, 이름) → 정의.
    by_name: HashMap<(&'static str, String), Vec<DefId>>,
    /// (언어 묶음, 패키지까지 붙인 이름공간, 이름) → 정의.
    by_space: HashMap<(&'static str, String, String), Vec<DefId>>,
    /// (언어 묶음, 이름공간). 그 앞부분도 모두 든다.
    spaces: HashSet<(&'static str, String)>,
    /// 타입 → 나눠 적은 같은 타입의 대표(C#의 partial, 다시 연 Ruby 클래스, Kotlin의 expect·actual).
    same: HashMap<DefId, DefId>,
    /// 담은 것 → 이름 → 메서드와, 그 타입의 것임이 확실한지.
    members: HashMap<Owner, ByName<(DefId, bool)>>,
    fields: FieldsOf,
    /// 대표 타입 → 안에 든 타입.
    inner_types: HashMap<DefId, ByName<DefId>>,
    /// 대표 타입 → 상속·구현한 타입과, 확인된 것인지.
    parents: Parents,
    filled: Filled,
    /// Dart의 함수에 넘긴 람다의 매개변수에 적은 타입: (함수 이름, 인자의 이름이나 자리, 람다의 몇째) → (파일, 놓인 곳, 타입). 적은 것이 서로 다르면 `None`이다.
    handed_types: HashMap<(&'a str, String, usize), Option<Written<'a>>>,
    /// 대표 타입 → 그것을 상속하거나 섞은 타입들.
    children: HashMap<DefId, Vec<DefId>>,
    /// 앞이름을 붙여 들여온 Dart 파일과 거기서 보이는 이름, 가린 이름.
    limits: Vec<Vec<Shown>>,
    /// 구조체의 필드에 넣은 함수들.
    stored: RefCell<Stored>,
    /// 타입과 이름마다 거기서 부를 수 있는 메서드들.
    overloads: RefCell<HashMap<Asked, Members>>,
    /// 이름 없는 클래스 → 상속·구현한 타입.
    bases: HashMap<(usize, String), Types>,
    /// 대표 타입 → 상속·구현한 밖의 타입의 이름.
    outside: HashMap<DefId, BTreeSet<String>>,
    /// Rust 트레이트 → 그것을 구현한 밖의 타입의 이름. 모든 타입에 구현했으면 `*`다.
    implemented: HashMap<DefId, BTreeSet<String>>,
    lines: RefCell<HashMap<DefId, Lineage>>,
    typed: RefCell<HashMap<(usize, usize, String), Option<Types>>>,
    names: RefCell<HashMap<(usize, usize, String), Option<Found>>>,
    /// 별칭을 거치는 깊이.
    aliases: std::cell::Cell<usize>,
    /// 매개변수(파일, 변수 순번) → 부르는 쪽들이 넘긴 값의 타입.
    passed: RefCell<HashMap<(usize, usize), Types>>,
    slots: Memo<Types>,
    field_types: Memo<Types>,
    calls: Memo<Outcome>,
    /// 호출이 돌려준 값의 타입.
    results: Memo<Types>,
    /// 넘긴 람다가 받는 값의 타입.
    hands: Memo<Types>,
    /// 인자 자리에 와야 하는 것: 열쇠의 둘째는 호출 순번과 인자 자리를 함께 담는다.
    wants: Memo<Types>,
}

impl<'a> Linker<'a> {
    fn new(files: &'a [FileFacts], manifests: &[(String, String)]) -> Linker<'a> {
        let packages = files.iter().flat_map(|f| {
            f.facts
                .spaces()
                .into_iter()
                .map(|p| (f.path.clone(), f.lang.family, p))
        });
        let mut layout = Layout::new(files.iter().map(|f| f.path.clone()), manifests, packages);
        for f in files {
            match f.lang.imports {
                Imports::Rust => {
                    let mods = f
                        .facts
                        .imports
                        .iter()
                        .filter_map(|i| i.path.strip_prefix("self::"))
                        .map(str::to_owned);
                    layout.mods.insert(f.path.clone(), mods.collect());
                    let put = f.facts.imports.iter();
                    // 조건을 단 것(`cfg_attr(unix, path = …)`)은 조건이 맞지 않으면 제 이름의 파일이다.
                    for i in put.filter(|i| i.module && matches!(i.file[..], [(_, None)])) {
                        let to = layout.resolve(f.lang, &f.path, i);
                        if let (Some(name), Some(to)) = (&i.local, to)
                            && let [file] = &to.files[..]
                        {
                            layout.place(&f.path, name, file.clone());
                        }
                    }
                }
                Imports::Include => {
                    let names = f
                        .facts
                        .imports
                        .iter()
                        .map(|i| file_name(&i.path).to_owned());
                    layout.headers.insert(f.path.clone(), names.collect());
                }
                _ => {}
            }
        }
        let mut l = Linker {
            files,
            layout,
            index: files
                .iter()
                .enumerate()
                .map(|(i, f)| (f.path.as_str(), i))
                .collect(),
            bound: Vec::new(),
            given: Vec::new(),
            bound_inside: Vec::new(),
            bound_spaces: Vec::new(),
            open: Vec::new(),
            open_types: Vec::new(),
            usings: Vec::new(),
            mixed: files
                .iter()
                .filter(|f| f.lang.name == "ruby")
                .flat_map(|f| f.facts.refs.iter().map(move |r| (f, r)))
                .filter(|(f, r)| {
                    r.kind == RefKind::Extends
                        && r.block.is_none()
                        && r.from.is_none()
                        && r.local.is_none()
                        && f.facts.places[r.place].own.is_none()
                })
                .map(|(_, r)| match &r.recv {
                    Some(Expr::Path(q)) => joined(&q.replace("::", "."), &r.name),
                    _ => r.name.clone(),
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            global_libs: Vec::new(),
            handed: RefCell::default(),
            targets: Vec::new(),
            included: Vec::new(),
            outsiders: vec![false; files.len()],
            headed: HashMap::new(),
            choices: {
                let mut all: HashMap<_, Vec<_>> = HashMap::new();
                for (f, file) in files.iter().enumerate() {
                    for (i, x) in file.facts.fields.iter().enumerate() {
                        if x.written.starts_with("enum") {
                            all.entry(x.name.as_str()).or_default().push((f, i));
                        }
                    }
                }
                all
            },
            defaults: {
                let mut all: HashMap<_, Vec<_>> = HashMap::new();
                for (class, name, sign, n) in files.iter().flat_map(|f| &f.facts.defaults) {
                    let key = (class.as_deref(), name.as_str());
                    all.entry(key).or_default().push((sign.as_slice(), *n));
                }
                all
            },
            declares: files
                .iter()
                .map(|f| f.facts.declares.iter().map(String::as_str).collect())
                .collect(),
            told: files
                .iter()
                .map(|f| {
                    let mut all: HashMap<_, Vec<_>> = HashMap::new();
                    for (class, name, sign, _) in &f.facts.defaults {
                        if class.is_none() {
                            all.entry(name.as_str()).or_default().push(sign.as_slice());
                        }
                    }
                    all
                })
                .collect(),
            param_calls: HashMap::new(),
            param_passed: HashMap::new(),
            imports: Vec::new(),
            packages: Vec::new(),
            tops: Vec::new(),
            vars: Vec::new(),
            seen_too: HashMap::new(),
            by_name: HashMap::new(),
            by_space: HashMap::new(),
            spaces: HashSet::new(),
            same: HashMap::new(),
            members: HashMap::new(),
            fields: HashMap::new(),
            inner_types: HashMap::new(),
            parents: HashMap::new(),
            filled: HashMap::new(),
            handed_types: HashMap::new(),
            children: HashMap::new(),
            stored: RefCell::default(),
            overloads: RefCell::default(),
            limits: Vec::new(),
            bases: HashMap::new(),
            outside: HashMap::new(),
            implemented: HashMap::new(),
            lines: RefCell::default(),
            typed: RefCell::default(),
            names: RefCell::default(),
            aliases: std::cell::Cell::new(0),
            passed: RefCell::default(),
            slots: Memo::default(),
            field_types: Memo::default(),
            calls: Memo::default(),
            results: Memo::default(),
            hands: Memo::default(),
            wants: Memo::default(),
        };
        for (i, f) in files.iter().enumerate() {
            let family = f.lang.family;
            let mut tops: HashMap<_, Vec<usize>> = HashMap::new();
            for (d, def) in f.facts.defs.iter().enumerate() {
                let name = canon(family, &def.name);
                l.by_name
                    .entry((family, name.clone()))
                    .or_default()
                    .push((i, d));
                let headed = |p: &usize| f.facts.slots[*p].name.is_empty();
                if f.lang.name == "cpp"
                    && def.kind == DefKind::Function
                    && def.written.is_empty()
                    && def.inside != def.place
                    && def.params.iter().any(headed)
                {
                    l.headed.insert((i, def.inside), d);
                }
                if def.nested || def.kind == DefKind::Method {
                    continue;
                }
                // `impl` 안의 `type Error = Error;`는 `Self::Error`로만 부른다.
                if family == "rust"
                    && def.kind == DefKind::Type
                    && f.facts.places[def.place].own.is_some()
                {
                    continue;
                }
                let ns = f.facts.places[def.place].ns.as_str();
                tops.entry((ns, name.clone())).or_default().push(d);
                // 매크로는 이름공간을 모른다.
                let ns = if def.kind == DefKind::Macro { "" } else { ns };
                l.by_space
                    .entry((family, f.facts.full(ns), name))
                    .or_default()
                    .push((i, d));
            }
            for (n, r) in f.facts.refs.iter().enumerate() {
                let param = |e: &Expr| match e {
                    Expr::Slot(s, rest) if rest.is_empty() => f.facts.slots[*s].param,
                    _ => None,
                };
                // `f(x)`, Ruby의 `f.call(x)`
                let called = r.local.as_ref().and_then(param).or_else(|| {
                    let call = matches!(r.name.as_str(), "call" | "invoke" | "()" | "apply");
                    r.recv.as_ref().filter(|_| call).and_then(param)
                });
                if let Some(p) = called {
                    l.param_calls.entry((i, p)).or_default().push(n);
                }
                for (a, arg) in r.args.iter().enumerate() {
                    if let Some(p) = param(&arg.value) {
                        l.param_passed.entry((i, p)).or_default().push((n, a));
                    }
                }
            }
            for s in f.facts.spaces() {
                for p in prefixes(&s).filter(|p| !p.is_empty()) {
                    l.spaces.insert((family, p.to_owned()));
                }
            }
            l.tops.push(tops);
            let outer = f
                .facts
                .fields
                .iter()
                .enumerate()
                .filter(|(_, x)| f.facts.places[x.place].own.is_none());
            l.vars
                .push(outer.map(|(n, x)| (x.name.as_str(), n)).collect());
        }
        l.targets = l.file_targets();
        l.read_imports();
        l.gather();
        // 상속한 타입 안의 타입을 또 상속하기도 한다. 한 번 모은 것으로 다시 푼다.
        for _ in 0..2 {
            let (parents, filled, bases, outside, implemented) = l.inherit();
            (l.parents, l.filled) = (parents, filled);
            (l.bases, l.outside, l.implemented) = (bases, outside, implemented);
            l.children.clear();
            for (d, up) in &l.parents {
                for (u, ..) in up {
                    l.children.entry(*u).or_default().push(*d);
                }
            }
            l.lines.borrow_mut().clear();
            l.typed.borrow_mut().clear();
            l.names.borrow_mut().clear();
            l.overloads.borrow_mut().clear();
        }
        l.join();
        l
    }

    // ─── 1. 파일 단위 ───

    fn file_targets(&self) -> Vec<Option<String>> {
        // 넣은 쪽과 그 조건.
        let mut from: HashMap<usize, Vec<(usize, Option<String>)>> = HashMap::new();
        for (i, f) in self.files.iter().enumerate() {
            for m in f.facts.imports.iter().filter(|m| m.module) {
                let each: Vec<Import> = match m.file.len() {
                    0 | 1 => vec![m.clone()],
                    _ => m
                        .file
                        .iter()
                        .map(|x| Import {
                            file: vec![x.clone()],
                            ..m.clone()
                        })
                        .collect(),
                };
                for m in &each {
                    let Some(t) = self.layout.resolve(f.lang, &f.path, m) else {
                        continue;
                    };
                    let own = m.file.first().and_then(|x| x.1.as_deref());
                    let cond = target::both(m.cond.as_deref(), own);
                    for x in self.indexes(&t.files) {
                        from.entry(x).or_default().push((i, cond.clone()));
                    }
                }
            }
        }
        (0..self.files.len())
            .map(|i| {
                let mut out = self.files[i].facts.target.clone();
                let (mut at, mut steps) = (i, 0);
                // 여러 곳에서 넣은 파일은 어느 조건인지 모른다.
                while let Some([(up, cond)]) = from.get(&at).map(Vec::as_slice)
                    && steps < 50
                {
                    let own = self.files[*up].facts.target.as_deref();
                    out = target::both(
                        out.as_deref(),
                        target::both(cond.as_deref(), own).as_deref(),
                    );
                    (at, steps) = (*up, steps + 1);
                }
                out
            })
            .collect()
    }

    fn read_imports(&mut self) {
        let files = self.files;
        // 이름이 같은 것이 여럿이면 어느 것인지 모른다.
        let mut headers: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            let name = f.path.rsplit('/').next().unwrap_or(&f.path);
            if f.lang.imports == Imports::Include && name.contains(".h") {
                headers.entry(name).or_default().push(i);
            }
        }
        let mut implicit: HashMap<(&str, &str, String, bool), Vec<usize>> = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            let all = f.facts.libs.iter().enumerate().filter(|(_, l)| l.3);
            self.global_libs.extend(all.map(|(n, _)| (i, n)));
        }
        // `global using`은 같은 프로젝트의 모든 파일에 적은 것과 같다.
        let mut globals: HashMap<&str, Vec<(usize, &Import)>> = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            for import in f.facts.imports.iter().filter(|i| i.global) {
                let project = self.layout.project(&f.path);
                globals.entry(project).or_default().push((i, import));
            }
        }
        let globals: HashMap<String, Vec<(usize, &Import)>> = globals
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        for (i, f) in files.iter().enumerate() {
            let dir = f.path.rsplit_once('/').map_or("", |(d, _)| d);
            let package = f.facts.package.as_deref();
            let go = f.lang.imports == Imports::Go;
            let mut spaces = if matches!(f.lang.name, "csharp" | "php") {
                f.facts.spaces()
            } else {
                Vec::new()
            };
            spaces.extend(f.facts.outer.iter().rev().cloned());
            let key = (
                f.lang.name,
                dir,
                format!("{} {}", package.unwrap_or(""), spaces.join(" ")),
                go && f.path.ends_with("_test.go"),
            );
            let seen = implicit
                .entry(key)
                .or_insert_with(|| {
                    let mut all = self.indexes(&self.layout.implicit(f.lang, &f.path, package));
                    for s in spaces.iter().filter(|s| Some(s.as_str()) != package) {
                        let more = self.indexes(&self.layout.implicit(f.lang, &f.path, Some(s)));
                        all.extend(
                            more.into_iter()
                                .filter(|x| !all.contains(x))
                                .collect::<Vec<_>>(),
                        );
                    }
                    // 한 폴더에 시험용 패키지(`p_test`)가 함께 있기도 하다.
                    all.retain(|x| !go || files[*x].facts.package.as_deref() == package);
                    all
                })
                .clone();
            let mut open: Vec<Open> = seen
                .into_iter()
                .filter(|x| *x != i)
                .map(|file| Open {
                    file,
                    public: false,
                    hidden: Vec::new(),
                    branch: false,
                    whole: false,
                })
                .collect();
            let (mut inside, mut spaced, mut links) = (HashMap::new(), HashMap::new(), Vec::new());
            let mut bound: HashMap<&str, Option<Binding>> = HashMap::new();
            let mut given: HashMap<&str, Option<Binding>> = HashMap::new();
            let passes = |import: &Import| f.lang.imports == Imports::Js && import.public;
            let (mut open_types, mut packages) = (Vec::new(), HashMap::new());
            let mut usings = Vec::new();
            let mut limits = Vec::new();
            let shared = globals
                .get(self.layout.project(&f.path))
                .filter(|_| f.lang.name == "csharp")
                .into_iter()
                .flatten()
                .filter(|(g, _)| *g != i)
                .map(|(_, import)| (usize::MAX, *import));
            // 프로젝트 파일에 적은 `<Using Include="A.B" />`
            if f.lang.name == "csharp" {
                for import in self.layout.usings(&f.path) {
                    let (path, found) = self.import_target(f, &import);
                    usings.push(path);
                    let to = found.map_or(Vec::new(), |t| self.indexes(&t.files));
                    open.extend(to.into_iter().map(|file| Open {
                        file,
                        public: false,
                        hidden: Vec::new(),
                        branch: false,
                        whole: false,
                    }));
                }
            }
            for (n, import) in f.facts.imports.iter().enumerate().chain(shared) {
                let (path, found) = self.import_target(f, import);
                // 설치하면서 옮긴 헤더(`src/api.h`를 `<lib/api.h>`로 넣는다).
                let found = found.or_else(|| {
                    let (_, name) = import.path.rsplit_once('/')?;
                    let [h] = headers.get(name)?[..] else {
                        return None;
                    };
                    let moved = Import {
                        path: files[h].path.clone(),
                        ..import.clone()
                    };
                    let uses = |r: &Ref| r.recv.is_none() && self.tells(h, &r.name);
                    let same = h != i && f.facts.refs.iter().any(uses);
                    self.import_target(f, &moved).1.filter(|_| same)
                });
                if import.open && f.lang.name == "csharp" {
                    usings.push(path);
                }
                let Some(t) = found else {
                    self.outsiders[i] |=
                        f.lang.imports == Imports::Include && !is_std_header(&import.path);
                    if import.nested {
                        inside.insert(n, None);
                    } else if let Some(local) =
                        import.local.as_ref().filter(|_| !import.space.is_empty())
                    {
                        spaced.insert((import.space.as_str(), local.as_str()), None);
                    } else if let Some(local) = &import.local {
                        let to = if passes(import) {
                            &mut given
                        } else {
                            &mut bound
                        };
                        to.entry(local.as_str()).or_insert(None);
                    }
                    continue;
                };
                let to = self.indexes(&t.files);
                let linked = match n {
                    // 다른 파일에 적은 것이다.
                    usize::MAX => Vec::new(),
                    _ => self.imported(f.lang, &to, &t.rest),
                };
                if linked.is_empty() && n != usize::MAX {
                    packages.extend(to.iter().map(|x| (*x, import.line)));
                }
                links.extend(
                    linked
                        .into_iter()
                        .filter(|x| *x != i)
                        .map(|x| (x, import.line)),
                );
                let Some(local) = &import.local else {
                    if import.nested && matches!(f.lang.imports, Imports::Js | Imports::Lua) {
                        let b = Binding {
                            files: to,
                            rest: t.rest,
                            public: false,
                            more: Vec::new(),
                        };
                        inside.insert(n, Some(b));
                    } else if import.open && !t.rest.is_empty() {
                        open_types.push((to, t.rest));
                    } else if import.open {
                        // 헤더와 짝이 되는 구현 파일까지 보인다.
                        let c = f.lang.imports == Imports::Include;
                        open.extend(to.into_iter().enumerate().map(|(n, file)| Open {
                            file,
                            public: import.public,
                            hidden: import.hidden.clone(),
                            branch: import.branch,
                            whole: c && n == 0,
                        }));
                    }
                    continue;
                };
                // Go의 패키지는 폴더 이름과 다를 수 있다.
                let local = match to.first().and_then(|x| files[*x].facts.package.as_deref()) {
                    Some(p) if go && !import.hidden.is_empty() => p,
                    _ => local.as_str(),
                };
                if f.lang.name == "dart" && t.rest.is_empty() {
                    let rule = |x: &usize| (*x, import.only.clone(), import.hidden.clone());
                    limits.extend(to.iter().map(rule));
                }
                let b = Some(Binding {
                    files: to,
                    rest: t.rest,
                    public: import.public,
                    more: Vec::new(),
                });
                if passes(import) {
                    given.insert(local, b);
                } else if import.nested {
                    inside.insert(n, b);
                } else if !import.space.is_empty() {
                    spaced.insert((import.space.as_str(), local), b);
                } else if let (Imports::Dart, Some(b), Some(Some(old))) =
                    (f.lang.imports, &b, bound.get_mut(local))
                    && b.rest.is_empty()
                    && old.rest.is_empty()
                {
                    // Dart는 앞이름 하나로 여러 파일을 들여온다.
                    old.files.extend(&b.files);
                } else if let (Imports::Rust, Some(b), Some(Some(old))) =
                    (f.lang.imports, &b, bound.get_mut(local))
                    && b.rest == old.rest
                {
                    // `#[cfg(unix)] use unix::Sel; #[cfg(windows)] use windows::Sel;`
                    old.files.extend(&b.files);
                    old.public |= b.public;
                } else if let (true, Some(b), Some(Some(old))) = (
                    // `import static a.A.f; import static b.B.f;`는 둘 다 부를 수 있다.
                    import.branch || f.lang.family == "jvm" && n != usize::MAX,
                    &b,
                    bound.get_mut(local),
                ) {
                    if !old.more.contains(b) {
                        old.more.push(b.clone());
                    }
                } else {
                    bound.insert(local, b);
                }
            }
            // `import.meta.glob`이 주는 것은 모듈이 아니라 모듈의 목록이라 파일 사이만 잇는다.
            for (globs, line) in &f.facts.globs {
                let to = self.indexes(&self.layout.glob(&f.path, globs));
                links.extend(to.into_iter().filter(|x| *x != i).map(|x| (x, *line)));
            }
            self.bound.push(bound);
            self.given.push(given);
            self.bound_inside.push(inside);
            self.bound_spaces.push(spaced);
            self.open.push(open);
            self.open_types.push(open_types);
            self.usings.push(usings);
            // 하나라도 가린 것이 있을 때만 적는다.
            limits.retain(|_| {
                f.facts
                    .imports
                    .iter()
                    .any(|i| i.local.is_some() && !(i.only.is_empty() && i.hidden.is_empty()))
            });
            self.limits.push(limits);
            self.imports.push(links);
            self.packages.push(packages);
        }
        // Dart의 `part of demo;`는 이 파일을 `part 'x.dart'`로 적은 파일이다.
        for i in 0..files.len() {
            let named = |i: &super::lang::Import| i.path == super::lang::PART_OF;
            if files[i].lang.name != "dart" || !files[i].facts.imports.iter().any(named) {
                continue;
            }
            let whole = (0..files.len())
                .find(|x| *x != i && self.open[*x].iter().any(|o| o.file == i && o.public));
            if let Some(x) = whole {
                self.open[i].push(Open {
                    file: x,
                    public: true,
                    hidden: Vec::new(),
                    branch: false,
                    whole: false,
                });
                self.imports[i].push((x, 0));
            }
        }
        // Dart의 `export`는 들여온 파일에서도 보인다.
        let shown: Vec<Vec<usize>> = self
            .open
            .iter()
            .map(|o| o.iter().filter(|o| o.public).map(|o| o.file).collect())
            .collect();
        for i in (0..files.len()).filter(|i| files[*i].lang.name == "dart") {
            let mut seen: HashSet<usize> = self.open[i].iter().map(|o| o.file).chain([i]).collect();
            let mut queue: Vec<usize> = self.open[i].iter().map(|o| o.file).collect();
            while let Some(x) = queue.pop() {
                for y in &shown[x] {
                    if seen.insert(*y) {
                        queue.push(*y);
                        self.seen_too.entry(i).or_default().insert(*y);
                    }
                }
            }
        }
        // Dart의 `part` 파일은 본 파일이 들여온 것까지 함께 쓴다. 본 파일에서도 그 파일이 보인다.
        // 헤더가 넣은 헤더도 보인다. 구현 파일이 넣은 것까지는 따라가지 않는다. 적은 차례대로다.
        let direct: Vec<Vec<(usize, bool)>> = self
            .open
            .iter()
            .map(|o| o.iter().map(|o| (o.file, o.whole)).collect())
            .collect();
        self.included = vec![Vec::new(); files.len()];
        for i in (0..files.len()).filter(|i| files[*i].lang.imports == Imports::Include) {
            // 헤더와 짝이 되는 구현 파일은 넣은 것이 아니다.
            for (x, _) in direct[i].iter().filter(|(x, whole)| *whole && *x != i) {
                self.included[*x].push(i);
            }
            let mut seen: HashSet<usize> = HashSet::from([i]);
            let mut queue: std::collections::VecDeque<(usize, bool)> =
                direct[i].iter().copied().collect();
            let mut all = Vec::new();
            // C++의 `a.inl`은 그것을 넣은 헤더의 한 조각이라 그 헤더에서 보이는 것이 모두 보인다.
            let end = files[i].path.rsplit('.').next().unwrap_or("");
            if matches!(end, "inl" | "ipp" | "tpp" | "tcc" | "txx" | "inc") {
                let has = |g: &usize| direct[*g].iter().any(|(x, _)| *x == i);
                // 여러 곳에 넣은 것은 넣는 곳마다 보이는 것이 다르다.
                let mut by = (0..files.len()).filter(has);
                if let (Some(g), None) = (by.next(), by.next()) {
                    queue.push_back((g, true));
                }
            }
            while let Some((x, whole)) = queue.pop_front().filter(|_| all.len() < 400) {
                if seen.insert(x) {
                    all.push(Open {
                        file: x,
                        public: false,
                        hidden: Vec::new(),
                        branch: false,
                        whole,
                    });
                    let p = &files[x].path;
                    if whole || p.rsplit('.').next().is_some_and(|e| e.starts_with('h')) {
                        queue.extend(&direct[x]);
                    }
                }
            }
            self.open[i] = all;
        }
    }

    /// C 계열의 헤더 `h`가 이 이름의 함수나 매크로를 적었는가.
    fn tells(&self, h: usize, name: &str) -> bool {
        self.declares[h].contains(name)
            || self.told[h].contains_key(name)
            || self.tops[h].contains_key(&("", canon("c", name)))
    }

    /// import가 뜻하는 파일. Rust에서 `#[path = "x.rs"] mod m;`의 m은 그 파일이다.
    fn located(&self, f: &FileFacts, import: &Import) -> Option<super::lang::resolve::Target> {
        let mut t = self.layout.resolve(f.lang, &f.path, import)?;
        while f.lang.name == "rust"
            && let ([at], [first, ..]) = (&t.files[..], &t.rest[..])
            && let Some(up) = self.index.get(at.as_str()).map(|x| &self.files[*x])
            && let Some(m) = up
                .facts
                .imports
                .iter()
                .find(|m| m.module && !m.file.is_empty() && m.local.as_ref() == Some(first))
            && let Some(next) = self.layout.resolve(up.lang, &up.path, m)
        {
            t.files = next.files;
            t.rest.remove(0);
        }
        Some(t)
    }

    /// import가 뜻하는 전체 이름과 파일. C#과 Scala는 놓인 이름공간에서 이어지는 이름도 적는다.
    fn import_target(
        &self,
        f: &FileFacts,
        import: &Import,
    ) -> (String, Option<super::lang::resolve::Target>) {
        let whole = || self.located(f, import);
        if !matches!(f.lang.name, "csharp" | "scala") {
            return (String::new(), whole());
        }
        // 이름공간까지만 맞고 나머지 이름이 거기 없으면 다른 것이다.
        let real = |t: &super::lang::resolve::Target| {
            t.rest.first().is_none_or(|n| {
                self.indexes(&t.files)
                    .iter()
                    .any(|x| self.files[*x].facts.defs.iter().any(|d| d.name == *n))
            })
        };
        for s in f.facts.spaces().iter().rev() {
            for p in prefixes(s).filter(|p| !p.is_empty()) {
                let path = joined(p, &import.path);
                let near = Import {
                    path: path.clone(),
                    ..import.clone()
                };
                let open = f.lang.name == "csharp" && import.open;
                let found = self.layout.resolve(f.lang, &f.path, &near);
                if let Some(t) = found.filter(|t| {
                    real(t) && !(open && !t.rest.is_empty() && !self.is_type(f.lang.family, &path))
                }) {
                    return (path, Some(t));
                }
            }
        }
        (import.path.clone(), whole())
    }

    /// `이름공간.타입`인가(C#의 `using static`).
    fn is_type(&self, family: &'static str, path: &str) -> bool {
        let (ns, name) = path.rsplit_once('.').unwrap_or(("", path));
        self.by_space
            .contains_key(&(family, ns.to_owned(), name.to_owned()))
    }

    fn indexes(&self, paths: &[String]) -> Vec<usize> {
        paths
            .iter()
            .filter_map(|p| self.index.get(p.as_str()).copied())
            .collect()
    }

    /// import 하나가 만드는 파일 사이의 선. 파일이 여럿인 것(패키지)은 가져온 이름을 정의한 파일만 센다.
    fn imported(&self, lang: &Lang, to: &[usize], rest: &[String]) -> Vec<usize> {
        match (to, rest.first()) {
            ([one], _) => vec![*one],
            (_, _) if lang.imports == Imports::Include => to[..to.len().min(1)].to_vec(),
            (_, Some(name)) => to
                .iter()
                .copied()
                .filter(|f| self.files[*f].facts.defs.iter().any(|d| d.name == *name))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// 메서드와 필드를 어느 타입의 것인지로 모은다.
    fn gather(&mut self) {
        let files = self.files;
        for (i, f) in files.iter().enumerate().filter(|x| x.1.lang.name == "dart") {
            for s in &f.facts.slots {
                let ([Expr::Handed(c, a, at)], Some(ty)) = (&s.values[..], s.ty.as_deref()) else {
                    continue;
                };
                let r = &f.facts.refs[*c];
                if r.recv.is_none() {
                    let one = Some((i, s.place, ty));
                    self.handed_types
                        .entry((&r.name, spot(r, *a), *at))
                        .and_modify(|old| *old = old.filter(|x| x.2 == ty))
                        .or_insert(one);
                }
            }
        }
        let mut groups: HashMap<_, DefId> = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            for (d, def) in f
                .facts
                .defs
                .iter()
                .enumerate()
                .filter(|(_, d)| d.kind.holds_methods())
            {
                let arity = if f.lang.name == "csharp" {
                    def.generics.len()
                } else {
                    0
                };
                let main = if !def.nested && (def.split || f.lang.family == "ruby") {
                    let ns = f.facts.full(&f.facts.places[def.place].ns);
                    *groups
                        .entry((f.lang.family, ns, &def.name, arity))
                        .or_insert((i, d))
                } else {
                    (i, d)
                };
                self.same.insert((i, d), main);
            }
        }
        for (i, f) in files.iter().enumerate() {
            for (d, def) in f
                .facts
                .defs
                .iter()
                .enumerate()
                .filter(|(_, d)| d.kind.holds_methods())
            {
                // 함수 안에 적은 타입은 그 함수에서만 보인다. 그 타입 안의 타입은 그 타입의 것이다.
                if let Some(Own::Def(o)) = &f.facts.places[def.place].own
                    && (!def.nested || f.facts.defs[*o].nested)
                {
                    self.inner_types
                        .entry(self.main(&(i, *o)))
                        .or_default()
                        .entry(def.name.clone())
                        .or_default()
                        .push((i, d));
                }
            }
        }
        // 바깥 타입의 밖에 적은 것(`struct A::B { … }`, `extension A { struct B … }`).
        // `extension A.B { struct C … }`는 A 안의 B를 안 다음에야 안다.
        let mut told: HashSet<(DefId, DefId)> = HashSet::new();
        loop {
            let mut far: Vec<(DefId, String, DefId)> = Vec::new();
            for (i, f) in files.iter().enumerate() {
                for (d, def) in f
                    .facts
                    .defs
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| d.kind.holds_methods())
                {
                    if let Some(Own::Name(_)) = &f.facts.places[def.place].own {
                        for (o, _) in self.owners(i, def.place) {
                            if let Owner::Type(t) = o
                                && !told.contains(&(t, (i, d)))
                            {
                                far.push((t, def.name.clone(), (i, d)));
                            }
                        }
                    }
                }
            }
            if far.is_empty() {
                break;
            }
            for (t, name, d) in far {
                told.insert((t, d));
                self.inner_types
                    .entry(t)
                    .or_default()
                    .entry(name)
                    .or_default()
                    .push(d);
            }
            self.lines.borrow_mut().clear();
        }
        self.lines.borrow_mut().clear();
        let mut members: HashMap<Owner, ByName<(DefId, bool)>> = HashMap::new();
        let mut fields: FieldsOf = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            let owners: Vec<Vec<(Owner, bool)>> = (0..f.facts.places.len())
                .map(|p| self.owners(i, p))
                .collect();
            for (d, def) in f
                .facts
                .defs
                .iter()
                .enumerate()
                .filter(|(_, d)| d.kind == DefKind::Method)
            {
                for (o, sure) in &owners[def.place] {
                    members
                        .entry(o.clone())
                        .or_default()
                        .entry(canon(f.lang.family, &def.name))
                        .or_default()
                        .push(((i, d), *sure));
                }
            }
            for (n, x) in f.facts.fields.iter().enumerate() {
                for (o, sure) in &owners[x.place] {
                    fields
                        .entry(o.clone())
                        .or_default()
                        .entry(x.name.clone())
                        .or_default()
                        .push(((i, n), *sure));
                }
            }
        }
        for (i, f) in files.iter().enumerate() {
            for (place, new, old, line) in &f.facts.renames {
                for (o, _) in self.owners(i, *place) {
                    let Some(m) = members.get_mut(&o) else {
                        continue;
                    };
                    if let Some(mut all) = m.get(old).cloned().filter(|_| !m.contains_key(new)) {
                        // 별칭은 그때까지 정한 메서드를 가리킨다. 뒤에 다시 적어도 바뀌지 않는다.
                        let last = |((g, d), _): &(DefId, bool)| {
                            let at = files[*g].facts.defs[*d].line;
                            (*g == i && at < *line).then_some(at)
                        };
                        if let Some(at) = all.iter().filter_map(last).max() {
                            all.retain(|x| last(x) == Some(at));
                        }
                        m.insert(new.clone(), all);
                    }
                }
            }
        }
        self.members = members;
        self.fields = fields;
        // PHP의 `use A, B { B::f insteadof A; A::f as g; }`
        let mut adapted = Vec::new();
        for (i, f) in files.iter().enumerate() {
            for (place, from, method, new) in &f.facts.adapts {
                let extends = f.facts.refs.iter().filter(|r| r.kind == RefKind::Extends);
                let of: Vec<DefId> = match from {
                    Some(t) => self.type_named(i, *place, t).ours.into_iter().collect(),
                    None => extends
                        .filter(|r| r.place == *place && r.how == How::Mixed)
                        .flat_map(|r| self.extended(i, r).ours)
                        .collect(),
                };
                let key = canon(f.lang.family, method);
                let found = of.iter().find_map(|t| {
                    self.members
                        .get(&Owner::Type(self.main(t)))?
                        .get(&key)
                        .cloned()
                });
                let Some(found) = found else { continue };
                for (o, _) in self.owners(i, *place) {
                    adapted.push((o, canon(f.lang.family, new), found.clone()));
                }
            }
        }
        for (o, name, found) in adapted {
            // 클래스에 직접 적은 것이 먼저다.
            self.members
                .entry(o)
                .or_default()
                .entry(name)
                .or_insert(found);
        }
        self.typed.borrow_mut().clear();
        self.names.borrow_mut().clear();
        self.lines.borrow_mut().clear();
    }

    /// C++의 `using Base::f;`는 가려진 부모의 오버로드를 함께 놓는다.
    fn join(&mut self) {
        let mut joined: Vec<(DefId, &(usize, String, String))> = Vec::new();
        for (i, f) in self.files.iter().enumerate() {
            for j in &f.facts.joins {
                joined.extend(
                    self.owners(i, j.0)
                        .into_iter()
                        .filter_map(|(o, _)| match o {
                            Owner::Type(t) => Some((t, j)),
                            Owner::Object(..) => None,
                        }),
                );
            }
        }
        joined.sort_by_cached_key(|(t, _)| (self.line(*t).len(), *t));
        for (t, (place, base, name)) in joined {
            let line = self.line(t);
            let of = self.type_named(
                t.0,
                *place,
                &super::lang::type_name(base).unwrap_or_default(),
            );
            let from = line.iter().map(|x| x.0).skip(1).filter(|u| {
                of.ours.is_empty()
                    || of
                        .ours
                        .iter()
                        .any(|b| self.line(*b).iter().any(|x| x.0 == *u))
            });
            let found = from
                .filter_map(|u| self.members.get(&Owner::Type(u))?.get(name).cloned())
                .next();
            let Some(found) = found else { continue };
            let sign = |d: &DefId| {
                let def = self.def(*d);
                (def.sign.clone(), def.params.len())
            };
            let own = self.members.get(&Owner::Type(t)).and_then(|m| m.get(name));
            let own: Vec<_> = own.into_iter().flatten().map(|(d, _)| sign(d)).collect();
            let new: Vec<_> = found
                .into_iter()
                .filter(|(d, _)| !own.contains(&sign(d)))
                .collect();
            let all = self.members.entry(Owner::Type(t)).or_default();
            all.entry(name.clone()).or_default().extend(new);
        }
        self.typed.borrow_mut().clear();
        self.names.borrow_mut().clear();
    }

    /// 이 자리에서 자기 자신이 뜻하는 것.
    fn owners(&self, f: usize, place: usize) -> Vec<(Owner, bool)> {
        match &self.files[f].facts.places[place].own {
            None => Vec::new(),
            Some(Own::Def(d)) => vec![(Owner::Type(self.main(&(f, *d))), true)],
            Some(Own::Name(n)) => {
                let mut t = self.type_named(f, place, n);
                // 이름이 같은 프로토콜이 있어도 `@implementation`은 클래스의 것이다.
                let class = |d: &DefId| self.def(*d).kind != DefKind::Interface;
                if self.files[f].lang.name == "objc" && t.ours.iter().any(class) {
                    t.ours.retain(class);
                }
                t.ours
                    .iter()
                    .map(|d| (Owner::Type(self.main(d)), !t.guessed))
                    .collect()
            }
            Some(Own::Object(n)) => {
                let class = self.tops[f]
                    .get(&("", n.clone()))
                    .and_then(|d| d.iter().find(|d| self.def((f, **d)).kind.holds_methods()));
                match class {
                    Some(d) => vec![(Owner::Type(self.main(&(f, *d))), true)],
                    None => vec![(Owner::Object(f, n.clone()), true)],
                }
            }
        }
    }

    /// 상속 관계를 모은다: 타입이 상속한 것, 이름 없는 클래스가 상속한 것, 상속한 밖의 타입, 밖의 타입에 구현한 트레이트.
    #[allow(clippy::type_complexity)]
    fn inherit(
        &self,
    ) -> (
        Parents,
        Filled,
        HashMap<(usize, String), Types>,
        HashMap<DefId, BTreeSet<String>>,
        HashMap<DefId, BTreeSet<String>>,
    ) {
        let (mut parents, mut filled, mut bases, mut outside, mut implemented) = (
            HashMap::<_, Vec<_>>::new(),
            Filled::new(),
            HashMap::<_, Types>::new(),
            HashMap::<_, BTreeSet<String>>::new(),
            HashMap::<_, BTreeSet<String>>::new(),
        );
        for (i, f) in self.files.iter().enumerate() {
            let all = f.facts.refs.iter().enumerate();
            for (n, r) in all.filter(|(_, r)| r.kind == RefKind::Extends) {
                let t = self.extended(i, r);
                if let Some(Expr::Object(k)) = &r.local {
                    bases.entry((i, k.clone())).or_default().merge(t);
                    continue;
                }
                let me = match &f.facts.places[r.place].own {
                    // 다른 파일에 있는 타입에 구현한 것(`impl T for a::S`)도 그 타입의 것이다.
                    // Rust의 함수 안에 적은 `impl T for S`는 S의 정의를 바로 가리킨다.
                    Some(Own::Name(_) | Own::Def(_))
                        if !matches!(f.facts.places[r.place].own, Some(Own::Def(_)))
                            || f.lang.name == "rust"
                                && r.from
                                    .is_none_or(|d| !self.def((i, d)).kind.holds_methods()) =>
                    {
                        self.owners(i, r.place)
                            .into_iter()
                            .filter_map(|(o, s)| {
                                if let Owner::Type(d) = o {
                                    Some((d, s))
                                } else {
                                    None
                                }
                            })
                            .collect()
                    }
                    _ => r
                        .from
                        .filter(|d| self.def((i, *d)).kind.holds_methods())
                        .map(|d| vec![(self.main(&(i, d)), true)])
                        .unwrap_or_default(),
                };
                for (d, sure) in &me {
                    let up: Vec<_> = t
                        .ours
                        .iter()
                        .map(|u| self.main(u))
                        .filter(|u| u != d)
                        .map(|u| (u, *sure && !t.guessed, r.how))
                        .collect();
                    if !r.given.is_empty() {
                        let of = filled.entry(*d).or_default();
                        of.extend(up.iter().map(|u| (Some(u.0), i, n)));
                        if t.ours.is_empty() {
                            of.push((None, i, n));
                        }
                    }
                    parents.entry(*d).or_default().extend(up);
                    if t.ours.is_empty() && !matches!(r.how, How::Needs | How::Hook | How::Derived)
                    {
                        outside.entry(*d).or_default().insert(r.name.clone());
                    }
                }
                if let (true, Some(Own::Name(n))) = (me.is_empty(), &f.facts.places[r.place].own) {
                    let name = n.split('<').next().unwrap_or(n).to_owned();
                    let any = name.len() == 1
                        && name.starts_with(char::is_uppercase)
                        && f.facts.places[r.place].only != "&";
                    for u in &t.ours {
                        implemented.entry(self.main(u)).or_default().insert(if any {
                            "*".into()
                        } else {
                            name.clone()
                        });
                    }
                }
            }
        }
        (parents, filled, bases, outside, implemented)
    }

    fn main(&self, t: &DefId) -> DefId {
        self.same.get(t).copied().unwrap_or(*t)
    }

    /// 이 자리와 그것을 감싼 자리들. 안쪽 것이 먼저다.
    fn outward(&self, f: usize, place: usize) -> Vec<(usize, usize)> {
        let mut out = vec![(f, place)];
        while let Some((f, p)) = out.last().copied().filter(|_| out.len() < 20) {
            let here = &self.files[f].facts.places[p];
            let next = match &here.own {
                _ if here.up.is_some() => here.up.map(|u| (f, u)),
                Some(Own::Def(d)) => Some((f, self.def((f, *d)).place)),
                Some(Own::Name(_)) => self.owners(f, p).into_iter().find_map(|(o, _)| {
                    if let Owner::Type(t) = o {
                        Some((t.0, self.def(t).place))
                    } else {
                        None
                    }
                }),
                _ => None,
            };
            match next.filter(|n| !out.contains(n)) {
                Some(n) => out.push(n),
                None => break,
            }
        }
        out
    }

    /// 나눠 적는 타입이거나 그 안에 든 것인가(Kotlin의 `expect class` 안의 함수).
    fn is_split(&self, d: DefId) -> bool {
        self.def(d).split
            || matches!(self.files[d.0].facts.places[self.def(d).place].own, Some(Own::Def(o)) if o != d.1 && self.is_split((d.0, o)))
    }

    fn def(&self, (f, d): DefId) -> &'a Def {
        &self.files[f].facts.defs[d]
    }

    fn family(&self, f: usize) -> &'static str {
        self.files[f].lang.family
    }

    fn ns(&self, f: usize, place: usize) -> &'a str {
        &self.files[f].facts.places[place].ns
    }

    /// 이 타입과 상속한 타입들을 메서드를 찾는 차례로. 둘째 값은 확실한가.
    fn line(&self, t: DefId) -> Rc<Vec<(DefId, bool)>> {
        let t = self.main(&t);
        if let Some(l) = self.lines.borrow().get(&t) {
            return l.clone();
        }
        // 서로 상속하는 깨진 코드에서도 끝나게 한다.
        self.lines.borrow_mut().insert(t, Rc::new(vec![(t, true)]));
        let all = self.parents.get(&t).map(Vec::as_slice).unwrap_or_default();
        let of = |how: How| -> Vec<(DefId, bool)> {
            let mut some: Vec<_> = all
                .iter()
                .filter(|x| x.2 == how)
                .map(|x| (x.0, x.1))
                .collect();
            // 나중에 섞은 것이 앞의 것을 가린다. PHP는 이름이 겹치게 섞을 수 없다.
            if matches!(how, How::Mixed | How::Before) && self.family(t.0) != "php" {
                some.reverse();
            }
            some
        };
        if self.files[t.0].lang.name == "dart" {
            // 몸통을 물려받는 것들이 먼저고, 모양만 맞춘 것은 모두 그 뒤다.
            let (mut out, mut at) = (Vec::new(), 0);
            self.bodies(t, true, &mut out);
            while let Some((u, sure)) = out.get(at).copied() {
                let all = self.parents.get(&u).into_iter().flatten();
                for x in all.filter(|x| matches!(x.2, How::Faced | How::Needs)) {
                    self.bodies(x.0, sure && x.1, &mut out);
                }
                at += 1;
            }
            let out = Rc::new(out);
            self.lines.borrow_mut().insert(t, out.clone());
            return out;
        }
        let scala = self.files[t.0].lang.name == "scala";
        let up = if scala {
            [of(How::Needs), of(How::Parent)].concat()
        } else {
            [
                of(How::Mixed),
                of(How::Parent),
                of(How::Derived),
                of(How::Needs),
            ]
            .concat()
        };
        let mut out: Vec<(DefId, bool)> = of(How::Before)
            .iter()
            .flat_map(|(u, s)| {
                self.line(*u)
                    .iter()
                    .map(|(x, c)| (*x, *c && *s))
                    .collect::<Vec<_>>()
            })
            .collect();
        out.push((t, true));
        let mut lists: Vec<Vec<(DefId, bool)>> = up
            .iter()
            .map(|(u, s)| self.line(*u).iter().map(|(x, c)| (*x, *c && *s)).collect())
            .collect();
        // 뒤에 적은 부모를 먼저 보는 언어
        let last_first =
            matches!(self.family(t.0), "solidity") || self.files[t.0].lang.name == "scala";
        if last_first {
            lists.reverse();
        }
        if up.len() > 1 && (self.family(t.0) == "python" || last_first) {
            // 여러 부모가 함께 가진 조상은 그 부모들 뒤에 온다.
            lists.push(if last_first {
                up.into_iter().rev().collect()
            } else {
                up
            });
            loop {
                lists.retain(|l| !l.is_empty());
                let next = lists
                    .iter()
                    .map(|l| l[0])
                    .find(|(h, _)| !lists.iter().any(|l| l[1..].iter().any(|(x, _)| x == h)));
                let Some(next) = next.or(lists.first().map(|l| l[0])) else {
                    break;
                };
                out.push(next);
                for l in &mut lists {
                    l.retain(|(x, _)| *x != next.0);
                }
            }
        } else {
            let mut seen: HashSet<DefId> = out.iter().map(|x| x.0).collect();
            out.extend(lists.into_iter().flatten().filter(|(x, _)| seen.insert(*x)));
        }
        let out = Rc::new(out);
        self.lines.borrow_mut().insert(t, out.clone());
        out
    }

    /// Dart의 타입 `t`가 몸통을 물려받는 차례: 자기 자신, 나중에 섞은 것부터, 부모.
    fn bodies(&self, t: DefId, sure: bool, out: &mut Vec<(DefId, bool)>) {
        if out.iter().any(|x| x.0 == t) {
            return;
        }
        out.push((t, sure));
        let all = self.parents.get(&t).map(Vec::as_slice).unwrap_or_default();
        let mixed = all.iter().rev().filter(|x| x.2 == How::Mixed);
        let up = all.iter().filter(|x| x.2 == How::Parent);
        for (u, s, _) in mixed.chain(up) {
            self.bodies(*u, sure && *s, out);
        }
    }

    // ─── 이름 풀기 ───

    /// 이름이 같은 정의가 여러 파일에 있을 때 `f`에서 볼 것을 고른다.
    fn pick(&self, f: usize, all: Vec<DefId>) -> Found {
        let files: BTreeSet<usize> = all.iter().map(|d| d.0).collect();
        if files.len() < 2 {
            return if all.is_empty() {
                Found::Nothing
            } else {
                Found::Defs(all, true)
            };
        }
        // 나눠 적은 한 타입이거나, 한 폴더에서 조건에 따라 골라 쓰는 것(`x_linux.go`, `x_darwin.go`)이면 모두다.
        let mains: BTreeSet<DefId> = all.iter().map(|d| self.main(d)).collect();
        let dir = |x: usize| self.files[x].path.rsplit_once('/').map_or("", |(d, _)| d);
        let split = all.iter().all(|d| self.is_split(*d));
        let same_dir = || files.iter().all(|x| dir(*x) == dir(all[0].0));
        // 파일을 골라 넣어 빌드하는 언어다. 다른 언어에서는 저마다 다른 프로그램의 것이다.
        let chosen = matches!(self.family(all[0].0), "go" | "c" | "ruby")
            // 한 패키지의 여러 파일에 나눠 적은 오버로드. 고르는 일은 `select`가 한다.
            || overloads(self.files[all[0].0].lang)
                // Kotlin은 타입과 이름이 같은 함수를 함께 두기도 한다.
                && all.iter().any(|d| self.def(*d).kind == DefKind::Function)
                && all.iter().filter(|d| self.def(**d).kind != DefKind::Function).map(|d| self.main(d)).collect::<BTreeSet<_>>().len() < 2
                && self.files[all[0].0].lang.imports != Imports::Js;
        // C#의 `Box`와 `Box<T>`는 다른 타입이다. 고르는 일은 형 인자의 수를 아는 쪽이 한다.
        let mut sizes: Vec<usize> = mains.iter().map(|d| self.def(*d).generics.len()).collect();
        sizes.sort_unstable();
        sizes.dedup();
        let arity = self.family(all[0].0) == "csharp"
            && sizes.len() == mains.len()
            && mains.iter().all(|d| self.def(*d).kind.holds_methods());
        // C++의 템플릿과 여러 파일에 적은 그 특수화들. 고르는 일은 형 인자를 아는 쪽이 한다.
        let whole = |d: &&DefId| self.def(**d).only.is_empty();
        let special = self.family(all[0].0) == "c"
            && all.iter().all(|d| self.def(*d).kind.holds_methods())
            && all.iter().filter(whole).count() < 2
            && !all.iter().all(|d| whole(&d));
        if mains.len() == 1 || split || arity || special || chosen && same_dir() {
            return Found::Defs(all, true);
        }
        // R 패키지는 파일을 이름순으로 읽어 뒤의 것이 앞의 것을 덮는다. 순서를 따로 정하기도 하니 추정이다.
        if self.files[all[0].0].lang.name == "r" && same_dir() {
            let last = all
                .iter()
                .copied()
                .max_by_key(|d| (&self.files[d.0].path, d.1));
            return Found::Defs(last.into_iter().collect(), false);
        }
        let me = &self.files[f].path;
        let least = files
            .iter()
            .map(|x| distance(me, &self.files[*x].path))
            .min()
            .unwrap_or(0);
        let near: Vec<DefId> = all
            .into_iter()
            .filter(|d| distance(me, &self.files[d.0].path) == least)
            .collect();
        let one = near.iter().all(|d| d.0 == near[0].0);
        if one || chosen && near.iter().all(|d| dir(d.0) == dir(near[0].0)) {
            Found::Defs(near, least == 0)
        } else {
            Found::Vague
        }
    }

    /// 이 파일의 이 이름공간에 있는 정의.
    fn own(&self, f: usize, ns: &'a str, name: &str) -> Vec<DefId> {
        let key = (ns, canon(self.family(f), name));
        let all = self.tops[f].get(&key).into_iter().flatten();
        self.spelled(name, all.map(|d| (f, *d)).collect())
    }

    /// PHP의 `note()`와 `Note`는 대소문자만 다르다. 적은 그대로인 것이 있으면 그것이다.
    fn spelled(&self, name: &str, mut all: Vec<DefId>) -> Vec<DefId> {
        if all.len() > 1 && self.family(all[0].0) == "php" {
            let same = |d: &DefId| self.def(*d).name == name;
            if all.iter().any(same) {
                all.retain(same);
            }
        }
        all
    }

    /// 다른 파일(`from`)에서 이 파일의 이름을 찾는다. 다시 내보낸 것도 따라간다.
    fn top(&self, f: usize, name: &str, from: usize, seen: &mut HashSet<usize>) -> Found {
        if !seen.insert(f) || seen.len() > 200 {
            return Found::Nothing;
        }
        let facts = &self.files[f].facts;
        let export = |n: &str| facts.exports.iter().find(|(x, _)| x == n).map(|(_, e)| e);
        // 내보낸 것이 이름이 같은 안쪽 함수보다 먼저다.
        let object = || {
            let key = match export("=")? {
                Expr::Object(k) => k.clone(),
                Expr::Path(p) => p.clone(),
                Expr::Slot(i, r) if r.is_empty() => facts.slots[*i]
                    .key
                    .clone()
                    .unwrap_or_else(|| facts.slots[*i].name.clone()),
                _ => return None,
            };
            self.in_object(f, &key, name)
        };
        // Lua는 파일이 돌려준 값만 밖에서 보인다. 다른 것을 이어받은 값에서는 부른 쪽이 찾는다.
        if self.family(f) == "lua" && f != from && export("=").is_some() {
            return object().unwrap_or(Found::Nothing);
        }
        let mut own = self.own(f, "", name);
        let part = self.files[f].lang.name == "dart"
            && self.open[f].iter().any(|o| o.file == from && o.public)
            && self.open[from].iter().any(|o| o.file == f && o.public);
        own.retain(|d| f == from || part || !self.def(*d).private);
        // `export { a } from './b'`는 이 파일에 있는 a가 아니라 b의 것을 내놓는다.
        if f != from
            && let Some(b) = self.given[f].get(name)
        {
            return match b {
                Some(b) => self.binding(f, b, seen),
                None => Found::Foreign,
            };
        }
        if f != from
            && export(name).is_none()
            && let Some(found) = object()
        {
            // `module.exports = { a, b }`
            return found;
        }
        if !own.is_empty() && (f == from || export(name).is_none()) {
            return Found::Defs(own, true);
        }
        if let Some(e) = export(name).or_else(|| export("=").filter(|_| name == "default")) {
            return match e {
                Expr::Path(p) if !p.contains(['.', ':']) => self.named(f, 0, p),
                Expr::Def(d, r) if r.is_empty() => Found::Defs(vec![(f, *d)], true),
                e => Found::Value(f, e.clone()),
            };
        }
        if let Some(i) = self.vars[f].get(name) {
            return Found::Var(f, *i);
        }
        if let found @ Found::Space(_) = self.local_space(f, name) {
            return found;
        }
        if let Some(found) = object() {
            return found;
        }
        let lang = self.files[f].lang;
        let again = matches!(
            lang.imports,
            Imports::Js | Imports::Rust | Imports::Python | Imports::Dart | Imports::Path
        );
        let within = || match lang.imports {
            Imports::Rust => self
                .layout
                .rust_within(&self.files[from].path, &self.files[f].path),
            Imports::Python => true,
            Imports::Path => lang.family == "solidity",
            // 나눠 적은 파일끼리는 본 파일이 들여온 것도 보인다.
            Imports::Dart => {
                self.open[f].iter().any(|o| o.file == from && o.public)
                    && self.open[from].iter().any(|o| o.file == f && o.public)
            }
            _ => false,
        };
        match self.bound[f].get(name) {
            Some(Some(b)) if again && (b.public || within()) => {
                let found = self.binding(f, b, seen);
                // Rust에서 매크로와 타입은 이름을 따로 쓴다. `pub use derive::T;`와 `pub use traits::*;`는 둘 다 T를 내놓는다.
                if lang.name != "rust" || !matches!(found, Found::Nothing) {
                    return found;
                }
            }
            Some(None) if again && within() => return Found::Foreign,
            _ => {}
        }
        if again {
            // Rust에서 `pub use a::*; pub use b::*;`의 이름이 같으면 조건에 따라 하나만 있다.
            let mut each: Vec<DefId> = Vec::new();
            for o in self.opened(f) {
                if (o.public || within())
                    && !o.hidden.iter().any(|h| h == name)
                    && self.starred(o.file, name)
                {
                    match self.top(o.file, name, f, seen) {
                        Found::Nothing => {}
                        Found::Defs(d, true) if lang.name == "rust" || o.branch => each.extend(d),
                        Found::Defs(d, true) if lang.name == "python" => {
                            each.extend(d);
                            break;
                        }
                        found if each.is_empty() => return found,
                        _ => {}
                    }
                }
            }
            if !each.is_empty() {
                each.sort_unstable();
                each.dedup();
                return Found::Defs(each, true);
            }
        }
        Found::Nothing
    }

    /// 통째로 들여온 것들. Python은 뒤에 적은 것이 앞의 것을 덮어 뒤부터 본다.
    fn opened(&self, f: usize) -> impl Iterator<Item = &Open> {
        let all = &self.open[f];
        let back = self.files[f].lang.name == "python";
        (0..all.len()).map(move |i| {
            if back {
                &all[all.len() - 1 - i]
            } else {
                &all[i]
            }
        })
    }

    /// Python에서 `import *`가 이 이름을 들여오는가. `__all__`에 적은 것만, 없으면 밑줄로 시작하지 않는 것만이다.
    fn starred(&self, f: usize, name: &str) -> bool {
        if self.files[f].lang.name != "python" {
            return true;
        }
        match &self.files[f].facts.all {
            Some(all) => all.iter().any(|x| x == name || x == "*"),
            None => !name.starts_with('_'),
        }
    }

    /// 객체에 든 함수나 값.
    fn in_object(&self, f: usize, key: &str, name: &str) -> Option<Found> {
        self.within_object(f, key, name, 0)
    }

    /// Lua의 `setmetatable(M, meta)`에서 M의 meta에 든 `name`.
    fn in_meta(&self, f: usize, key: &str, name: &str) -> Option<Types> {
        let o = Owner::Object(f, key.to_owned());
        let ((g, i), _) = *self.fields.get(&o)?.get("setmetatable")?.last()?;
        let meta = self.field_type(g, i, 1);
        self.field(&meta, name, 1)
    }

    fn within_object(&self, f: usize, key: &str, name: &str, depth: usize) -> Option<Found> {
        let o = Owner::Object(f, key.to_owned());
        if let Some(m) = self.members.get(&o).and_then(|m| m.get(name)) {
            return Some(Found::Defs(m.iter().map(|(d, _)| *d).collect(), true));
        }
        let own = self
            .fields
            .get(&o)
            .and_then(|m| m.get(name)?.last().copied());
        let Some(((f, i), _)) = own else {
            if self.family(f) == "lua"
                && depth < 8
                && let Some(from) = self.in_meta(f, key, "__index")
            {
                let mut all = from
                    .objects
                    .iter()
                    .filter(|(g, k)| (*g, k.as_str()) != (f, key));
                return all.find_map(|(g, k)| self.within_object(*g, k, name, depth + 1));
            }
            // R6의 `inherit = Base`
            if self.family(f) == "r" && depth < 8 && name != "inherit" {
                let ((g, i), _) = *self.fields.get(&o)?.get("inherit")?.last()?;
                let from = self.field_type(g, i, 1).objects;
                return from
                    .iter()
                    .filter(|(g, k)| (*g, k.as_str()) != (f, key))
                    .find_map(|(g, k)| self.within_object(*g, k, name, depth + 1));
            }
            let base = self.bases.get(&(f, key.to_owned()))?;
            return base.ours.iter().find_map(|b| {
                let method = self
                    .member(*b, name)
                    .map(|(d, s)| Found::Defs(d, s && !base.guessed));
                method.or_else(|| {
                    self.field_at(&Owner::Type(self.main(b)), name)
                        .map(|(f, i, _)| Found::Var(f, i))
                })
            });
        };
        Some(match &self.files[f].facts.fields[i].value {
            Expr::Path(p) if !p.contains(['.', ':']) && p != "self" => self.named(f, 0, p),
            Expr::Def(d, r) if r.is_empty() => Found::Defs(vec![(f, *d)], true),
            _ => Found::Var(f, i),
        })
    }

    /// 이 자리에서 이름이 뜻하는 것: 이 파일의 것, 들여온 것, 적지 않아도 보이는 것 순이다.
    fn named(&self, f: usize, place: usize, name: &str) -> Found {
        // Objective-C의 클래스와 규약은 이름을 따로 쓴다. 규약은 `<P>`로만 적는다.
        if self.files[f].lang.name == "objc" && !self.objc_types(name, true).is_empty() {
            let all = self.objc_types(name, false);
            if !all.is_empty() {
                let one = all.len() == 1;
                return Found::Defs(all.into_iter().collect(), one);
            }
        }
        let key = (f, place, name.to_owned());
        // 서로를 가리키는 이름은 뜻하는 것이 없다.
        match self.names.borrow().get(&key) {
            Some(Some(found)) => return found.clone(),
            Some(None) => return Found::Nothing,
            None => {}
        }
        self.names.borrow_mut().insert(key.clone(), None);
        // C++의 `int a::B::f() {}`에서는 B를 적은 이름공간의 것도 보인다.
        let found = match self.around(f, place, name) {
            Some(ns) => self.name_at(f, ns, name),
            None => self.name_at(f, self.ns(f, place), name),
        };
        let found = match found {
            // 감싼 클래스 안의 이름은 바깥의 것보다 먼저다.
            Found::Nothing if self.enclosed(f, place, name).is_none() => {
                self.through_includers(f, self.ns(f, place), name)
            }
            found => found,
        };
        // 메서드를 모으는 동안에는 타입 안의 것을 아직 모른다.
        if self.members.is_empty() {
            self.names.borrow_mut().remove(&key);
        } else {
            self.names.borrow_mut().insert(key, Some(found.clone()));
        }
        found
    }

    /// `all` 가운데 C 계열의 파일 `f`에서 보이는 것.
    fn seen_from(&self, f: usize, all: Vec<DefId>) -> Vec<DefId> {
        let sees = |d: &DefId| {
            let mut open = self.open[f].iter().filter(|o| o.file == d.0);
            d.0 == f || open.any(|o| o.whole || !self.def(*d).private)
        };
        let mut here: Vec<DefId> = all.iter().copied().filter(sees).collect();
        here.extend(self.told(f, &all));
        here
    }

    /// 여러 헤더에 나눠 적은 C++의 오버로드들. 고르는 일은 `select`가 한다. 오버로드가 아니면 `None`이다.
    fn spread(&self, f: usize, all: &[DefId]) -> Option<Vec<DefId>> {
        let apart = |d: &DefId| {
            self.files[d.0].lang.name == "cpp"
                && self.def(*d).kind == DefKind::Function
                && self.def(*d).sign != self.def(all[0]).sign
        };
        if !all.iter().any(apart) {
            return None;
        }
        let open = || self.open[f].iter().map(|o| o.file).chain([f]);
        let far = all.iter().map(|d| d.0).filter(|g| !open().any(|o| o == *g));
        let mut kept: Vec<DefId> = Vec::new();
        for g in open().chain(far) {
            for d in all.iter().filter(|d| d.0 == g) {
                let again =
                    |k: &DefId| k == d || k.0 != d.0 && self.def(*k).sign == self.def(*d).sign;
                if !kept.iter().any(again) {
                    kept.push(*d);
                }
            }
        }
        (kept.iter().all(|d| self.def(*d).kind == DefKind::Function)).then_some(kept)
    }

    /// C 계열의 헤더나 조각(`a.inc`)에서 쓰는 이름을 스스로 넣은 것에서 찾지 못하면, 그것을 넣은 파일에서 보이는 것이다.
    /// 넣은 곳마다 다른 것이 보이면 어느 것인지 모른다.
    fn through_includers(&self, f: usize, ns: &str, name: &str) -> Found {
        // 이 파일이 저장소 밖의 헤더도 넣었으면 그 헤더의 이름일 수 있다.
        let mut files = self.open[f].iter().map(|o| o.file).chain([f]);
        // C의 헤더는 머리말에 선언한 것으로 찾는다. 조각(`#include "part.inc.c"`)만 넣은 쪽에서 찾는다.
        let whole = self.files[f].lang.name == "cpp" || !self.files[f].path.ends_with(".h");
        if !whole
            || self.included[f].is_empty()
            || in_libc(name)
            || !self.by_name.contains_key(&("c", canon("c", name)))
            || files.any(|g| self.outsiders[g])
        {
            return Found::Nothing;
        }
        let mut seen = HashSet::from([f]);
        let mut queue: Vec<usize> = self.included[f].clone();
        let mut hits: Vec<(Vec<DefId>, bool)> = Vec::new();
        while let Some(g) = queue.pop() {
            if !seen.insert(g) {
                continue;
            }
            match self.name_at(g, ns, name) {
                Found::Defs(all, sure) => {
                    if !hits.iter().any(|h| h.0 == all) {
                        hits.push((all, sure));
                    }
                }
                Found::Nothing => queue.extend(&self.included[g]),
                _ => return Found::Nothing,
            }
        }
        match hits.len() {
            0 => Found::Nothing,
            1 => {
                let (all, sure) = hits.remove(0);
                Found::Defs(all, sure)
            }
            _ => {
                let all: BTreeSet<DefId> = hits.into_iter().flat_map(|h| h.0).collect();
                Found::Defs(all.into_iter().collect(), false)
            }
        }
    }

    /// `using namespace a;`로 이 파일에서 이름 없이 보이는 이름공간들. C++은 넣은 헤더에 적은 것도 보인다.
    fn using(&self, f: usize, ns: &str) -> impl Iterator<Item = &'a str> {
        let own = self.files[f].facts.using.iter();
        let far = self.open[f].iter().map(|o| &self.files[o.file].facts);
        // `namespace n { using namespace a; }`는 n의 안에서만 보인다.
        let far = far.flat_map(|x| &x.shared_using);
        let far = far.filter(move |(n, _)| prefixes(ns).any(|p| p == n));
        own.chain(far.map(|(_, a)| a)).map(String::as_str)
    }

    /// C++에서 클래스 밖에 정의한 메서드의 클래스를 적은 이름공간. 그 자리의 이름공간보다 깊을 때만이다.
    fn around(&self, f: usize, place: usize, name: &str) -> Option<&'a str> {
        let Some(Own::Name(n)) = &self.files[f].facts.places[place].own else {
            return None;
        };
        // 클래스의 이름 자체를 풀 때는 아직 모른다.
        if self.files[f].lang.name != "cpp"
            || self.members.is_empty()
            || n.split(['.', ':', '<']).any(|s| s == name)
        {
            return None;
        }
        let ns = self.ns(f, place);
        let (o, _) = self.owners(f, place).into_iter().next()?;
        let Owner::Type(d) = o else { return None };
        Some(self.ns(d.0, self.def(d).place)).filter(|x| x.len() > ns.len())
    }

    /// 포인터에 붙인 다른 이름이면 그것이 가리키는 타입의 글자(`const struct A*`).
    fn pointer_alias(&self, f: usize, place: usize, ty: &str) -> Option<&'a str> {
        if self.family(f) != "c" || ty.is_empty() {
            return None;
        }
        let Found::Defs(all, _) = self.named(f, place, ty) else {
            return None;
        };
        let text = self.def(*all.first()?).written.as_str();
        let same = |d: &DefId| self.def(*d).kind == DefKind::Type && self.def(*d).written == text;
        (text.ends_with('*') && all.iter().all(same)).then_some(text)
    }

    /// C 계열의 변수가 포인터인가. 포인터에 붙인 다른 이름으로 적은 것도 포인터다.
    fn slot_points(&self, f: usize, i: usize) -> bool {
        let s = &self.files[f].facts.slots[i];
        let ty = s.ty.as_deref().unwrap_or("");
        s.pointer
            || self.files[f].lang.name == "cpp" && self.pointer_alias(f, s.place, ty).is_some()
    }

    fn name_at(&self, f: usize, ns: &str, name: &str) -> Found {
        let family = self.family(f);
        for p in prefixes(ns) {
            let own = self.own(f, p, name);
            if !own.is_empty() {
                // C++의 오버로드는 다른 헤더에 적은 같은 이름공간의 것까지 함께 보인다.
                let free = |d: &DefId| self.def(*d).kind == DefKind::Function;
                if self.files[f].lang.name == "cpp" && own.iter().all(free) {
                    let key = (family, p.to_owned(), name.to_owned());
                    let all = self.by_space.get(&key).cloned().unwrap_or_default();
                    if let Some(all) = self.spread(f, &self.seen_from(f, all)) {
                        return Found::Defs(all, true);
                    }
                }
                return Found::Defs(own, true);
            }
            match self.bound_spaces[f].get(&(p, name)) {
                Some(None) => return Found::Foreign,
                Some(Some(b)) => return self.binding(f, b, &mut HashSet::new()),
                None => {}
            }
        }
        if let Some(i) = self.vars[f].get(name) {
            return Found::Var(f, *i);
        }
        match self.bound[f].get(name) {
            Some(None) => return Found::Foreign,
            Some(Some(b)) => return self.binding(f, b, &mut HashSet::new()),
            None => {}
        }
        if let (found @ Found::Space(_), "js") = (self.local_space(f, name), family) {
            return found;
        }
        // 이름공간을 여러 파일에 나눠 적는 언어는 보이는 이름공간마다 찾는다.
        let facts = &self.files[f].facts;
        let views: Vec<String> = match family {
            "c" => {
                let picks = facts.picks.iter().filter(|(_, n)| n == name);
                let picks = picks.map(|(q, _)| q.as_str());
                let using = self.using(f, ns);
                let own = prefixes(ns).filter(|p| !p.is_empty());
                let all = own.chain(picks).chain([""]).chain(using);
                all.map(str::to_owned).collect()
            }
            "csharp" => {
                let full = facts.full(ns);
                let using = self.usings[f].iter().cloned();
                prefixes(&full).map(str::to_owned).chain(using).collect()
            }
            // 맨 바깥에서 `include M`을 하면 M의 상수가 어디서나 보인다.
            "ruby" => prefixes(ns)
                .map(str::to_owned)
                .chain(self.mixed.iter().cloned())
                .collect(),
            _ => Vec::new(),
        };
        if !views.is_empty() {
            let visible: HashMap<usize, bool> = self.open[f]
                .iter()
                .map(|o| (o.file, o.whole))
                .chain([(f, true)])
                .collect();
            let sees = |d: &DefId| {
                visible
                    .get(&d.0)
                    .is_some_and(|whole| *whole || !self.def(*d).private)
            };
            for v in &views {
                let key = (family, v.clone(), canon(family, name));
                let mut all: Vec<DefId> = self.by_space.get(&key).cloned().unwrap_or_default();
                // Ruby의 상수는 어디서나 같은 것이다. 나머지는 이 파일에서 보이는 것만이다.
                let mut here: Vec<DefId> = all.iter().copied().filter(sees).collect();
                if family == "c" {
                    here.extend(self.told(f, &all));
                }
                if family != "ruby" || !here.is_empty() {
                    all = here;
                }
                if family == "ruby"
                    && all
                        .iter()
                        .any(|d| !self.def(*d).kind.holds_methods() && !visible.contains_key(&d.0))
                {
                    continue;
                }
                if family == "c"
                    && let Some(all) = self.spread(f, &all)
                {
                    return Found::Defs(all, true);
                }
                // C는 먼저 넣은 헤더의 것이다.
                if family == "c"
                    && let Some(o) = self.open[f]
                        .iter()
                        .find(|o| all.iter().any(|d| d.0 == o.file))
                {
                    all.retain(|d| d.0 == o.file);
                }
                match self.pick(f, all) {
                    Found::Nothing => {}
                    found => return found,
                }
            }
            // `using namespace a;`로 보이는 다른 헤더의 변수.
            if self.files[f].lang.name == "cpp" {
                let var = |v: &String| {
                    self.open[f].iter().find_map(|o| {
                        let i = *self.vars[o.file].get(name)?;
                        let x = &self.files[o.file].facts;
                        (x.places[x.var_place(i)].ns == *v).then_some(Found::Var(o.file, i))
                    })
                };
                if let Some(found) = views.iter().filter(|v| !v.is_empty()).find_map(var) {
                    return found;
                }
            }
            // `class Env;`처럼 선언만 보이는 것. 이름공간까지 같은 정의는 프로그램에 하나뿐이다.
            if family == "c" {
                for v in views.iter().filter(|v| !v.is_empty()) {
                    let all = self
                        .by_space
                        .get(&(family, v.clone(), name.to_owned()))
                        .cloned()
                        .unwrap_or_default();
                    let all: Vec<DefId> = all
                        .into_iter()
                        .filter(|d| !self.def(*d).private && self.def(*d).kind.holds_methods())
                        .collect();
                    if all.len() == 1 {
                        return Found::Defs(all, true);
                    }
                }
            }
        } else {
            // 같은 패키지의 것이 통째로 들여온 것보다 앞선다.
            let mut hits: Vec<DefId> = Vec::new();
            for o in self
                .opened(f)
                .filter(|o| !o.hidden.iter().any(|h| h == name) && self.starred(o.file, name))
            {
                match self.top(o.file, name, f, &mut HashSet::new()) {
                    Found::Defs(d, true) => hits.extend(d),
                    Found::Nothing => {}
                    found if hits.is_empty() => return found,
                    _ => {}
                }
                // 이름을 통째로 들여오는 언어는 뒤의 import가 앞의 것을 덮거나 겹치면 오류다. 패키지는 모두 본다.
                if !hits.is_empty()
                    && !o.branch
                    && !matches!(
                        self.files[f].lang.imports,
                        Imports::Package | Imports::Go | Imports::Swift | Imports::Path
                    )
                {
                    break;
                }
            }
            hits.sort_unstable();
            hits.dedup();
            let package = &facts.package;
            let near: Vec<DefId> = hits
                .iter()
                .copied()
                // Scala는 거꾸로 다른 파일에 적은 같은 패키지의 것이 맨 뒤다.
                .filter(|d| {
                    (self.files[d.0].facts.package == *package)
                        != (family == "jvm" && self.files[f].lang.name == "scala")
                })
                .collect();
            match self.pick(f, if near.is_empty() { hits } else { near }) {
                Found::Nothing => {}
                found => return found,
            }
        }
        for (to, rest) in &self.open_types[f] {
            let mut rest = rest.clone();
            let holder = self.dig(f, to, &rest, &mut HashSet::new());
            rest.push(name.to_owned());
            let found = self.dig(f, to, &rest, &mut HashSet::new());
            // 그 타입에 없는 이름이다.
            if let (Found::Defs(a, _), Found::Defs(b, _)) = (&holder, &found)
                && a == b
            {
                continue;
            }
            if matches!(found, Found::Defs(..) | Found::Var(..)) {
                return found;
            }
        }
        // PHP의 함수는 이름공간에 없으면 맨 바깥 것이다.
        if family == "php"
            && let Some(d) = self
                .by_space
                .get(&(family, String::new(), canon(family, name)))
        {
            let functions = d
                .iter()
                .copied()
                .filter(|d| self.def(*d).kind == DefKind::Function)
                .collect();
            return self.pick(f, functions);
        }
        // `declare global { … }`와, 들여오고 내보내는 것이 없는 선언 파일의 것은 어디서나 보인다.
        if family == "js" {
            let all = self.by_name.get(&(family, canon(family, name)));
            let wide = |d: &&DefId| {
                let (def, file) = (self.def(**d), &self.files[d.0]);
                def.wide
                    || !file.facts.module
                        && file.path.ends_with(".d.ts")
                        && !def.nested
                        && file.facts.places[def.place].own.is_none()
                        && file.facts.places[def.place].ns.is_empty()
            };
            let all: Vec<DefId> = all.into_iter().flatten().filter(wide).copied().collect();
            if !all.is_empty() {
                return Found::Defs(all, true);
            }
        }
        Found::Nothing
    }

    fn binding(&self, f: usize, b: &Binding, seen: &mut HashSet<usize>) -> Found {
        if !b.more.is_empty() {
            let one = |b: &Binding, seen: &mut HashSet<usize>| match b.rest.is_empty() {
                true => Found::Module(b.files.clone()),
                false => self.dig(f, &b.files, &b.rest, seen),
            };
            let mut out = one(b, seen);
            for x in &b.more {
                out = match (out, one(x, seen)) {
                    (Found::Defs(mut a, s), Found::Defs(b, t)) => {
                        a.extend(b);
                        a.sort_unstable();
                        a.dedup();
                        Found::Defs(a, s && t)
                    }
                    (Found::Module(mut a), Found::Module(b)) => {
                        a.extend(b);
                        Found::Module(a)
                    }
                    (Found::Nothing | Found::Foreign, x) => x,
                    (x, _) => x,
                };
            }
            return out;
        }
        if b.rest.is_empty() {
            return Found::Module(b.files.clone());
        }
        self.dig(f, &b.files, &b.rest, seen)
    }

    /// 파일들 안에서 `Outer.Inner.name`을 찾는다. 앞부분은 이름공간이거나 타입이다.
    /// Python에서 꾸러미에 적지 않은 이름은 그 폴더의 모듈이다(`import attr`의 `attr.validators`).
    fn submodule(&self, f: usize, name: &str) -> Option<Found> {
        let dir = self.files[f].path.strip_suffix("__init__.py")?;
        let all = [
            format!("{dir}{name}.py"),
            format!("{dir}{name}/__init__.py"),
        ];
        let m = all.iter().find_map(|p| self.index.get(p.as_str()))?;
        Some(Found::Module(vec![*m]))
    }

    /// 섞어 쓰거나 상속한 쪽에만 있는 메서드. 자기에게 부른 것이 자기와 조상에 없으면 이것들이다.
    fn below(&self, t: DefId, name: &str) -> Vec<DefId> {
        let line = self.line(t);
        // 밖의 것을 상속했으면 그것의 메서드일 수 있다.
        if on_all(self.family(t.0), name)
            || line
                .iter()
                .any(|(u, sure)| !sure || self.outside.contains_key(u))
        {
            return Vec::new();
        }
        let (mut out, mut seen) = (Vec::new(), HashSet::from([self.main(&t)]));
        let mut open: Vec<DefId> = vec![self.main(&t)];
        while let Some(t) = open.pop() {
            for d in self.children.get(&t).into_iter().flatten() {
                if !seen.insert(*d) {
                    continue;
                }
                match self.member(*d, name) {
                    Some((all, _)) => out.extend(all),
                    None => open.push(*d),
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        if out.len() > 20 { Vec::new() } else { out }
    }

    fn dig(&self, f: usize, files: &[usize], rest: &[String], seen: &mut HashSet<usize>) -> Found {
        // Dart의 `import 'a.dart' as p show f`는 p에 f만 담는다.
        let allowed: Vec<usize>;
        let files = if self.limits[f].is_empty() {
            files
        } else {
            let sees = |x: &usize| {
                let mut rules = self.limits[f].iter().filter(|l| l.0 == *x).peekable();
                rules.peek().is_none()
                    || rules.any(|(_, only, hidden)| {
                        !hidden.contains(&rest[0]) && (only.is_empty() || only.contains(&rest[0]))
                    })
            };
            allowed = files.iter().copied().filter(sees).collect();
            if allowed.is_empty() {
                return Found::Nothing;
            }
            &allowed
        };
        let last = rest.len() - 1;
        for k in 0..=last {
            let ns = rest[..k].join(".");
            // `namespace A { … }`로 적은 것은 파일의 패키지가 아니라 그 안의 이름공간에 있다.
            let block = |x: usize| {
                let facts = &self.files[x].facts;
                let mut all = self.tops[x].iter().filter(|((n, name), _)| {
                    !n.is_empty() && *name == canon(self.family(x), &rest[0])
                });
                let one = all.next().filter(|_| all.next().is_none())?;
                (matches!(self.family(x), "csharp" | "php") && facts.package.is_none())
                    .then(|| Found::Defs(one.1.iter().map(|d| (x, *d)).collect(), true))
            };
            let mut hits = Vec::new();
            for x in files {
                let found = if k == 0 {
                    if files.len() == 1 {
                        self.top(*x, &rest[0], f, seen)
                    } else {
                        self.top(*x, &rest[0], f, &mut seen.clone())
                    }
                } else {
                    let own = self.tops[*x].iter().find(|((n, name), _)| {
                        *n == ns && *name == canon(self.family(*x), &rest[k])
                    });
                    let again = || {
                        let b = self.bound_spaces[*x]
                            .iter()
                            .find(|((n, l), _)| *n == ns && *l == rest[k]);
                        b.and_then(|(_, b)| b.as_ref())
                    };
                    match own {
                        Some((_, d)) => {
                            let all = d.iter().map(|d| (*x, *d)).collect();
                            Found::Defs(self.spelled(&rest[k], all), true)
                        }
                        // Rust의 `pub mod prelude { pub use crate::a::T; }`
                        None => match again().filter(|b| b.public && seen.len() < 200) {
                            Some(b) => self.binding(*x, b, seen),
                            None => Found::Nothing,
                        },
                    }
                };
                let found = match found {
                    Found::Nothing if k == 0 => block(*x)
                        .or_else(|| self.submodule(*x, &rest[0]))
                        .unwrap_or(Found::Nothing),
                    found => found,
                };
                match found {
                    Found::Defs(d, _) => hits.extend(d),
                    Found::Nothing => {}
                    found if k == last => return found,
                    Found::Module(m) if k == 0 && seen.len() < 200 => {
                        return self.dig(f, &m, &rest[1..], seen);
                    }
                    _ => {}
                }
            }
            let hits = self.spelled(&rest[k], hits);
            // Rust에서 한 모듈의 이름이 여럿이면 조건에 따라 그 하나를 쓰는 것이다.
            let one = !hits.is_empty() && self.family(files[0]) == "rust";
            let found = if one {
                Found::Defs(hits, true)
            } else {
                self.pick(f, hits)
            };
            let Found::Defs(mut d, mut sure) = found else {
                continue;
            };
            for name in &rest[k + 1..] {
                let types: Vec<DefId> = d
                    .iter()
                    .copied()
                    .filter(|d| self.def(*d).kind.holds_methods())
                    .collect();
                let inner: Vec<DefId> = types.iter().flat_map(|t| self.inner(*t, name)).collect();
                if !inner.is_empty() {
                    d = inner;
                    continue;
                }
                if name == "Companion" {
                    continue;
                }
                // 대상마다 나눠 적은 타입이면 저마다의 것이다.
                let all: Vec<_> = types.iter().filter_map(|t| self.member(*t, name)).collect();
                let split = types.iter().all(|t| self.is_split(*t));
                let found = all.into_iter().take(if split { usize::MAX } else { 1 });
                match found.reduce(|a, b| ([a.0, b.0].concat(), a.1 && b.1)) {
                    Some((m, s)) => {
                        d = m;
                        d.sort_unstable();
                        d.dedup();
                        sure &= s;
                    }
                    None => {
                        let field = types.iter().find_map(|t| {
                            self.fields
                                .get(&Owner::Type(self.main(t)))?
                                .get(name)?
                                .last()
                        });
                        // C++의 `A::Red`는 A 안의 열거형의 값이기도 하다. A의 값이 아니다.
                        let cpp = self.files[f].lang.name == "cpp";
                        if cpp
                            && field.is_none()
                            && d.iter().any(|d| self.def(*d).kind != DefKind::Enum)
                        {
                            return Found::Nothing;
                        }
                        // 열거형의 값 같은 것은 그 타입이다.
                        return field
                            .map_or(Found::Defs(d, sure), |((f, i), _)| Found::Var(*f, *i));
                    }
                }
            }
            return Found::Defs(d, sure);
        }
        Found::Nothing
    }

    /// 다른 타입 안에 든 정의인가. 바깥 이름 없이는 부르지 못한다.
    fn within_type(&self, d: DefId) -> bool {
        self.files[d.0].facts.places[self.def(d).place]
            .own
            .is_some()
    }

    /// 타입 안에 든 타입.
    fn inner(&self, t: DefId, name: &str) -> Vec<DefId> {
        let line = self.line(t);
        line.iter()
            .find_map(|(u, _)| {
                let all = self.inner_types.get(u)?.get(name)?;
                let seen = |d: &&DefId| *u == self.main(&t) || !self.def(**d).private;
                let all: Vec<DefId> = all.iter().filter(seen).copied().collect();
                (!all.is_empty()).then_some(all)
            })
            .unwrap_or_default()
    }

    /// 이름공간 `space` 안의 이름.
    fn in_space(&self, f: usize, space: &str, name: &str) -> Found {
        let found = self.in_space_only(f, space, name);
        if !matches!(found, Found::Nothing) || self.files[f].lang.name != "cpp" {
            return found;
        }
        // `namespace n { using namespace a; }`면 `n::f`가 a의 것이기도 하다.
        let mut seen = vec![space.to_owned()];
        let mut at = 0;
        while at < seen.len() {
            let files = self.open[f].iter().map(|o| o.file).chain([f]);
            for (n, to) in files.flat_map(|g| &self.files[g].facts.shared_using) {
                if *n == seen[at] && !seen.contains(to) {
                    seen.push(to.clone());
                }
            }
            at += 1;
        }
        let mut more = seen[1..].iter().map(|s| self.in_space_only(f, s, name));
        more.find(|x| !matches!(x, Found::Nothing))
            .unwrap_or(Found::Nothing)
    }

    fn in_space_only(&self, f: usize, space: &str, name: &str) -> Found {
        let family = self.family(f);
        // 파일 안에만 있는 이름공간(Rust의 `mod m { … }`, TypeScript의 `namespace`).
        if let Some((g, ns)) = space
            .split_once('#')
            .and_then(|(g, ns)| Some((g.parse::<usize>().ok()?, ns)))
        {
            let own: Vec<usize> = self.tops[g]
                .iter()
                .find(|((n, x), _)| *n == ns && x == name)
                .map(|(_, d)| d.clone())
                .unwrap_or_default();
            if !own.is_empty() {
                return Found::Defs(own.into_iter().map(|d| (g, d)).collect(), true);
            }
            return self.local_space(g, &joined(ns, name));
        }
        let mut all = self
            .by_space
            .get(&(family, space.to_owned(), canon(family, name)))
            .cloned()
            .unwrap_or_default();
        all = self.spelled(name, all);
        if family == "c" {
            let mut visible: Vec<DefId> = all
                .iter()
                .copied()
                .filter(|d| {
                    d.0 == f
                        || self.open[f]
                            .iter()
                            .any(|o| o.file == d.0 && (o.whole || !self.def(*d).private))
                })
                .collect();
            let told = self.told(f, &all);
            if !told.is_empty() {
                visible.extend(told);
                return Found::Defs(visible, true);
            }
            if visible.is_empty() {
                // 이름공간 안의 변수.
                let var = self.open[f]
                    .iter()
                    .map(|o| o.file)
                    .chain([f])
                    .find_map(|g| {
                        let i = *self.vars[g].get(name)?;
                        let x = &self.files[g].facts;
                        (x.places[x.var_place(i)].ns == space).then_some(Found::Var(g, i))
                    });
                if all.is_empty()
                    && let Some(v) = var
                {
                    return v;
                }
                all.retain(|d| !self.def(*d).private);
                // 선언만 보이고 정의는 다른 파일에 있다. 이름공간까지 적었으니 정의한 파일이 하나뿐이면 그것이다.
                let one = !space.is_empty() && all.iter().all(|d| d.0 == all[0].0);
                return match self.pick(f, all) {
                    Found::Defs(d, _) => Found::Defs(d, one),
                    found => found,
                };
            }
            all = visible;
        }
        match self.pick(f, all) {
            Found::Nothing if self.spaces.contains(&(family, joined(space, name))) => {
                Found::Space(joined(space, name))
            }
            found => found,
        }
    }

    /// 파일 안에 적은 이름공간.
    fn local_space(&self, f: usize, ns: &str) -> Found {
        let has = |p: &&super::lang::Place| {
            p.own.is_none()
                && !p.ns.is_empty()
                && (p.ns == ns || p.ns.starts_with(&format!("{ns}.")))
        };
        match self.files[f].facts.places.iter().find(has) {
            Some(_) if matches!(self.family(f), "rust" | "js") => Found::Space(format!("{f}#{ns}")),
            _ => Found::Nothing,
        }
    }

    /// 앞부분이 이름공간인 경로인가. 남은 마디도 돌려준다. 다른 이름은 풀어서 본다.
    fn space_of<'s>(
        &'s self,
        f: usize,
        place: usize,
        segs: &[&'s str],
        absolute: bool,
    ) -> Vec<(String, Vec<&'s str>)> {
        let family = self.family(f);
        if !matches!(family, "c" | "csharp" | "ruby" | "php" | "jvm") {
            return Vec::new();
        }
        let facts = &self.files[f].facts;
        // C++의 `namespace fs = a::b;`. 조건(`#if`)마다 다르게 적기도 한다.
        let nicks = segs
            .first()
            .map_or(Vec::new(), |s| self.nicks(f, self.ns(f, place), s));
        let whole: Vec<Vec<&str>> = match nicks.is_empty() {
            false => (nicks.iter())
                .map(|of| of.split('.').chain(segs[1..].iter().copied()).collect())
                .collect(),
            true => vec![segs.to_vec()],
        };
        let full = facts.full(self.ns(f, place));
        // Java 계열의 패키지 이름은 늘 전체를 적는다.
        let mut roots: Vec<&str> = if absolute || family == "jvm" {
            vec![""]
        } else {
            prefixes(&full).collect()
        };
        roots.extend(self.using(f, self.ns(f, place)));
        let mut out = Vec::new();
        for segs in whole {
            out.extend((1..=segs.len()).rev().find_map(|n| {
                let path = segs[..n].join(".");
                let hit = roots
                    .iter()
                    .map(|r| joined(r, &path))
                    .find(|s| self.spaces.contains(&(family, s.clone())))?;
                Some((hit, segs[n..].to_vec()))
            }));
        }
        out
    }

    /// C++에서 `namespace name = a::b;`로 붙인 이름이 뜻하는 이름공간. 넣은 헤더에 적은 것도 보인다.
    fn nicks(&self, f: usize, ns: &str, name: &str) -> Vec<&'a str> {
        let own = &self.files[f].facts.nicks;
        let own = own.iter().filter(|(a, _)| a == name);
        let own: Vec<&'a str> = own.map(|(_, of)| of.as_str()).take(1).collect();
        if !own.is_empty() || self.files[f].lang.name != "cpp" {
            return own;
        }
        prefixes(ns)
            .map(|p| {
                let full = joined(p, name);
                let far = self.open[f].iter().map(|o| &self.files[o.file].facts);
                let far = far.flat_map(|x| &x.shared_nicks);
                let far: BTreeSet<&'a str> = far
                    .filter(|(a, _)| *a == full)
                    .map(|(_, of)| of.as_str())
                    .collect();
                far.into_iter().collect::<Vec<_>>()
            })
            .find(|all| !all.is_empty())
            .unwrap_or_default()
    }

    // ─── 타입 이름 ───

    /// 이 이름의 Objective-C 규약들, 또는 클래스들.
    fn objc_types(&self, name: &str, protocol: bool) -> BTreeSet<DefId> {
        let all = self
            .by_name
            .get(&("c", name.to_owned()))
            .into_iter()
            .flatten();
        all.filter(|d| {
            let def = self.def(**d);
            self.files[d.0].lang.name == "objc"
                && def.kind.holds_methods()
                && (def.kind == DefKind::Interface) == protocol
        })
        .map(|d| self.main(d))
        .collect()
    }

    /// 상속·구현한 타입.
    fn extended(&self, f: usize, r: &Ref) -> Types {
        let name = match &r.recv {
            Some(Expr::Path(q)) => format!("{q}.{}", r.name),
            _ => r.name.clone(),
        };
        // C#의 `class Handler : Handler<int>`
        let name = match r.types {
            0 => name,
            n => format!("{name}<{}>", ",".repeat(n - 1)),
        };
        let mut t = self.type_named(f, r.place, &name);
        if r.types > 0 {
            t.given.clear();
        }
        // `class A : public Base<A, 0>`
        if self.files[f].lang.name == "cpp" && !t.ours.is_empty() {
            let args: Vec<&str> = r.given.iter().map(String::as_str).collect();
            t.ours = self.specialized(f, r.place, t.ours, &args);
            if t.ours.is_empty() {
                t = Types::named(&r.name);
            }
        }
        // Objective-C의 클래스와 규약은 이름을 따로 쓴다.
        if self.files[f].lang.name == "objc" {
            let ours = self.objc_types(&r.name, r.protocol);
            if !ours.is_empty() {
                return Types {
                    guessed: ours.len() > 1,
                    ours,
                    ..Types::default()
                };
            }
        }
        // `class Handler(Handler)`: 자기 자신이 아니라 들여온 것이다.
        if r.from.is_some_and(|d| t.ours.remove(&(f, d))) && t.ours.is_empty() {
            t = match self.bound[f].get(r.name.as_str()) {
                Some(Some(b)) => self.types_of(self.binding(f, b, &mut HashSet::new()), &r.name),
                _ => Types::named(&r.name),
            };
        }
        t
    }

    /// 타입 글자(`flow::type_name`이 맞춘 것)를 이 자리에서 보이는 타입으로 푼다. 변수를 거치지 않으므로 되돌아오지 않는다.
    fn type_named(&self, f: usize, place: usize, name: &str) -> Types {
        if let Some(d) = name.strip_prefix('#').and_then(|d| d.parse().ok()) {
            return Types {
                ours: [(f, d)].into(),
                ..Types::default()
            };
        }
        // Python의 `type[X]`는 X의 객체가 아니라 X 자체다.
        if self.family(f) == "python"
            && let Some(x) = ["type<", "Type<", "typing.Type<"]
                .iter()
                .find_map(|w| name.strip_prefix(w)?.strip_suffix('>'))
        {
            return Types {
                itself: true,
                ..self.type_named(f, place, x)
            };
        }
        let key = (f, place, name.to_owned());
        // 서로를 가리키는 타입은 풀지 못한다.
        match self.typed.borrow().get(&key) {
            Some(Some(t)) => return t.clone(),
            Some(None) => return Types::unknown(),
            None => {}
        }
        self.typed.borrow_mut().insert(key.clone(), None);
        let mut t = Types::default();
        for one in split_top(name, '|') {
            t.merge(self.type_one(f, place, one));
        }
        // 메서드를 모으는 동안에는 상속한 타입 안의 것을 아직 모른다.
        if self.members.is_empty() {
            self.typed.borrow_mut().remove(&key);
        } else {
            self.typed.borrow_mut().insert(key, Some(t.clone()));
        }
        t
    }

    /// C++에서 형 인자 `args`를 준 타입의 특수화들(`Traits<int>`, `Traits<T*>`) 가운데 가장 꼭 맞는 것.
    /// 형 인자가 부르는 쪽의 형 매개변수면 어느 것이든 될 수 있어 그대로 둔다.
    fn specialized(
        &self,
        f: usize,
        place: usize,
        all: BTreeSet<DefId>,
        args: &[&str],
    ) -> BTreeSet<DefId> {
        if self.family(f) != "c" {
            return all;
        }
        let special = |d: &DefId| !self.def(*d).only.is_empty();
        // `std::vector`의 특수화만 적어 둔 것이면 나머지는 밖의 것이다.
        let std = |d: &DefId| self.ns(d.0, self.def(*d).place).split('.').next() == Some("std");
        let far = !all.is_empty() && all.iter().all(|d| special(d) && std(d));
        if args.is_empty() {
            return if far { BTreeSet::new() } else { all };
        }
        // 특수화는 다른 파일에도 적는다.
        let mut every = all.clone();
        if let Some(d) = all.first().filter(|d| self.def(**d).kind.holds_methods()) {
            let def = self.def(*d);
            let key = ("c", self.ns(d.0, def.place).to_owned(), def.name.clone());
            let more = self.by_space.get(&key).into_iter().flatten();
            every.extend(more.filter(|d| special(d)));
        }
        if !far && (every.len() < 2 || !every.iter().any(special)) {
            return all;
        }
        let plain = |a: &str| a.trim_end_matches('*').to_owned();
        // 무엇인지 모르는 형 인자.
        let vague = |a: &&str| {
            let a = plain(a);
            let bare = !a.contains([':', '<', '.']) && prim(&a).is_none() && a != "void";
            bare && a.starts_with(|c: char| c.is_alphabetic())
                && !self.type_named(f, place, &a).has_ours()
        };
        let fit = |d: &DefId| -> Option<usize> {
            let def = self.def(*d);
            if def.only.is_empty() {
                return Some(0);
            }
            let only = def.only.strip_prefix('<').unwrap_or(&def.only);
            let only = split_top(only.strip_suffix('>').unwrap_or(only), ',');
            let free = |p: &str| def.generics.iter().any(|g| g == p);
            // 적지 않은 형 인자는 기본값이다. 특수화가 그 자리를 정해 두었으면 다른 것이다.
            if only
                .iter()
                .skip(args.len())
                .any(|p| !free(p) && !p.is_empty())
            {
                return None;
            }
            only.iter().zip(args).try_fold(0, |sum, (p, a)| {
                let base = |t: &str| last_of(t.split('<').next().unwrap_or(t)).to_owned();
                let one = if free(p) {
                    0
                } else if free(&plain(p)) {
                    a.ends_with('*').then_some(1)?
                } else {
                    let open = def.generics.iter().any(|g| hands::mentions(p, g));
                    let same = base(p) == base(a) && p.ends_with('*') == a.ends_with('*');
                    (same && (open || last_of(p) == last_of(a) || p.contains('<')))
                        .then_some(3 - usize::from(open))?
                };
                Some(sum + one)
            })
        };
        let best = every.iter().filter_map(fit).max();
        if best < Some(3) && args.iter().any(vague) {
            return if far { BTreeSet::new() } else { all };
        }
        match best {
            None if far => BTreeSet::new(),
            Some(_) => every.into_iter().filter(|d| fit(d) == best).collect(),
            None => all,
        }
    }

    /// C 계열에서 보이는 머리말에 없는 타입. 이름만 선언해 두고(`class A;`) 쓴 것이니, 이름공간까지 같은 정의가 저장소에 하나뿐이면 그것이다.
    fn declared(&self, f: usize, place: usize, name: &str) -> Option<DefId> {
        if self.family(f) != "c" {
            return None;
        }
        let path = name
            .split("::")
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        let (last, before) = path.split_last()?;
        let mut space = self.ns(f, place);
        if name.starts_with("::") {
            space = "";
        }
        loop {
            let mut full: Vec<&str> = space.split('.').filter(|s| !s.is_empty()).collect();
            full.extend(before);
            let key = ("c", full.join("."), (*last).to_owned());
            let all = self.by_space.get(&key).into_iter().flatten().copied();
            let mut all = all.filter(|d| {
                let def = self.def(*d);
                let class = def.kind.holds_methods() && def.kind != DefKind::Type;
                class && def.only.is_empty() && !self.within_type(*d)
            });
            match (all.next(), all.next()) {
                (Some(d), None) => return Some(d),
                (Some(_), Some(_)) => return None,
                _ if space.is_empty() => return None,
                _ => space = space.rsplit_once('.').map_or("", |(s, _)| s),
            }
        }
    }

    fn type_one(&self, f: usize, place: usize, one: &str) -> Types {
        let one = one.trim_end_matches('*');
        let (base, args) = match one.split_once('<') {
            Some((b, a)) => (b, split_top(a.strip_suffix('>').unwrap_or(a), ',')),
            None => (one, Vec::new()),
        };
        if base.is_empty() {
            return Types::foreign();
        }
        if base == "#f" {
            return Types::named("#f");
        }
        if base == "()" {
            return Types::pair(args.iter().map(|a| self.type_named(f, place, a)).collect());
        }
        if base.starts_with('{') {
            return Types {
                objects: [(f, base.to_owned())].into(),
                ..Types::default()
            };
        }
        // `Obj['a']`
        if let Some((of, key)) = base.split_once(".#") {
            let of = self.type_named(f, place, of);
            return self.field(&of, key, 1).unwrap_or_else(Types::unknown);
        }
        if let Some(x) = base.strip_prefix("typeof.") {
            return self.path(f, place, x, 1);
        }
        // 함수 안에 적은 타입 속의 타입.
        if let Some((d, rest)) = base.strip_prefix('#').and_then(|b| b.split_once('.'))
            && let Ok(d) = d.parse::<usize>()
        {
            let mut ours = vec![(f, d)];
            for name in rest.split('.') {
                ours = ours.iter().flat_map(|t| self.inner(*t, name)).collect();
            }
            return Types {
                unknown: ours.is_empty(),
                ours: ours.into_iter().collect(),
                ..Types::default()
            };
        }
        if base == "ReturnType"
            && let Some(x) = args.first().and_then(|a| a.strip_prefix("typeof."))
        {
            let Some(all) = self.function_value(f, place, &Expr::Path(x.to_owned())) else {
                return Types::unknown();
            };
            let mut t = Types::default();
            for d in all {
                t.merge(self.yielded(d, &Types::default(), 1));
            }
            return t;
        }
        let family = self.family(f);
        let last = base.rsplit(['.', ':', '\\']).next().unwrap_or(base);
        let t = if base == "[]" {
            Types::named("[]")
        } else if let Some(i) = base.strip_prefix('@').and_then(|i| i.parse::<usize>().ok()) {
            let name = self.files[f].facts.imports[i]
                .local
                .as_deref()
                .unwrap_or("");
            match self.bound_inside[f].get(&i) {
                Some(Some(b)) => self.types_of(self.binding(f, b, &mut HashSet::new()), name),
                _ => Types::named(name),
            }
        } else if matches!(base, "Self" | "self" | "static" | "this" | "instancetype")
            || last == "Self" && family == "python"
        {
            self.myself(f, place)
        } else if base.starts_with('\'') {
            Types::unknown()
        } else if let Some(bound) = self.type_param(f, place, base) {
            // 감싼 타입의 형 매개변수. 이름이 같은 우리 타입이 아니다.
            if bound.is_empty() || bound == base {
                Types::unknown()
            } else {
                self.type_named(f, place, &bound)
            }
        } else {
            let t = self.type_path(f, place, base);
            match self
                .declared(f, place, base)
                .filter(|_| t.guessed || !t.has_ours())
            {
                Some(d) => Types {
                    ours: [d].into(),
                    ..Types::default()
                },
                None => t,
            }
        };
        let mut t = self.of_arity(f, t, args.len());
        if !t.ours.is_empty() {
            t.ours = self.specialized(f, place, t.ours, &args);
            if t.ours.is_empty() {
                t = Types::named(last);
            }
        }
        // 조건(`#if`)마다 따로 적은 별칭은 저마다 가리키는 타입 가운데 하나다.
        if (2..=4).contains(&t.ours.len())
            && args.is_empty()
            && self.aliases.get() < 8
            && t.ours.iter().all(|d| self.def(*d).kind == DefKind::Type)
        {
            self.aliases.set(self.aliases.get() + 1);
            let real: Vec<Types> = (t.ours.iter())
                .filter_map(|d| {
                    let to = self.def(*d).returns.as_ref()?;
                    Some(self.type_named(d.0, self.def(*d).place, to))
                })
                .collect();
            self.aliases.set(self.aliases.get() - 1);
            if real.len() == t.ours.len() && real.iter().all(Types::has_ours) {
                let mut all = Types::default();
                real.into_iter().for_each(|x| all.merge(x));
                all.guessed |= t.guessed;
                return all;
            }
        }
        // 별칭은 가리키는 타입이다. 뜻을 모르는 별칭(객체 모양 등)은 그 자신이다.
        if let Some(d) = t.ours.first().filter(|_| t.ours.len() == 1)
            && self.def(*d).kind == DefKind::Type
            && let Some(to) = &self.def(*d).returns
            && self.aliases.get() < 8
        {
            self.aliases.set(self.aliases.get() + 1);
            let real = self.type_named(d.0, self.def(*d).place, to);
            let arg = args.first().map(|a| self.type_named(f, place, a));
            self.aliases.set(self.aliases.get() - 1);
            if real.has_ours() || real.foreign {
                // `type Result<T, E = Error> = std::result::Result<T, E>`
                let list = to
                    .split_once('<')
                    .map(|(_, a)| a.strip_suffix('>').unwrap_or(a));
                let list = list.map_or(Vec::new(), |a| split_top(a, ','));
                if family == "rust"
                    && !real.has_ours()
                    && list.len() > 1
                    && !is_map(last_of(to.split('<').next().unwrap_or(to)))
                {
                    let def = self.def(*d);
                    let given: Vec<Types> = list
                        .iter()
                        .map(|a| {
                            let k = def.generics.iter().position(|g| g == a.trim());
                            let set = k.map(|k| (args.get(k), def.defaults.get(k)));
                            match set {
                                Some((Some(a), _)) => self.type_named(f, place, a),
                                Some((None, Some(a))) if !a.is_empty() => {
                                    self.type_named(d.0, def.place, a)
                                }
                                Some(_) => Types::unknown(),
                                None => self.type_named(d.0, def.place, a),
                            }
                        })
                        .collect();
                    return Types {
                        inner: given.first().cloned().map(Box::new),
                        given,
                        guessed: real.guessed || t.guessed,
                        ..real
                    };
                }
                let inner = arg
                    .filter(|_| !real.has_ours())
                    .map(Box::new)
                    .or(real.inner);
                let mut given = real.given;
                if let (Some(first), Some(x)) = (given.first_mut(), inner.as_ref()) {
                    *first = Types::clone(x);
                }
                return Types {
                    inner,
                    given,
                    guessed: real.guessed || t.guessed,
                    ..real
                };
            }
        }
        if !t.ours.is_empty() {
            let mut given: Vec<Types> = args.iter().map(|a| self.type_named(f, place, a)).collect();
            // Rust에서 적지 않은 형 인자는 기본값이다(`struct Regex<A = Dfa>`를 `Regex`로).
            if let [d] = t.ours.iter().copied().collect::<Vec<_>>()[..]
                && !args.iter().any(|a| a.starts_with('\''))
            {
                let def = self.def(d);
                given.extend(
                    def.defaults
                        .iter()
                        .skip(args.len())
                        .map(|a| match a.is_empty() {
                            true => Types::unknown(),
                            false => self.type_named(d.0, def.place, a),
                        }),
                );
            }
            return Types { given, ..t };
        }
        // 목록과 사전은 마지막 것이, 나머지는 첫 것이 안에 든 것이다.
        let map = is_map(last);
        let arg = if map { args.last() } else { args.first() };
        let Some(arg) = arg.filter(|a| !a.is_empty()) else {
            return t;
        };
        let mut inner = self.type_named(f, place, arg);
        if self.files[f].lang.name == "objc" {
            let ours = self.objc_types(arg, true);
            if !ours.is_empty() && (last == "id" || !inner.has_ours()) {
                inner = Types {
                    guessed: ours.len() > 1,
                    ours,
                    ..Types::default()
                };
            }
        }
        // Objective-C의 `id<P>`, `UIView<P> *`. 클래스와 프로토콜은 이름이 같을 수 있다.
        if self.files[f].lang.name == "objc" {
            let of = |d: &DefId| self.def(*d).kind == DefKind::Interface;
            let ours: BTreeSet<DefId> = inner.ours.iter().copied().filter(of).collect();
            if !ours.is_empty() && (last == "id" || ours.len() == inner.ours.len()) {
                return Types { ours, ..inner };
            }
        }
        if derefs(family, last) {
            inner.shell.insert(last.to_owned());
            return inner;
        }
        let given = if args.len() > 1 {
            args.iter().map(|a| self.type_named(f, place, a)).collect()
        } else {
            Vec::new()
        };
        Types {
            inner: Some(Box::new(inner)),
            given,
            ..t
        }
    }

    /// 감싼 타입이 정한 형 매개변수면 그 조건(없으면 빈 글자).
    fn type_param(&self, f: usize, place: usize, name: &str) -> Option<String> {
        if name.contains(['.', ':', '\\'])
            || self.lines.borrow().is_empty() && self.members.is_empty()
        {
            return None;
        }
        self.outward(f, place).into_iter().find_map(|(g, p)| {
            let Some(Own::Def(d)) = self.files[g].facts.places[p].own else {
                // `impl<A: T> T for (A,)`
                let rule = self.files[g].facts.places[p].only.strip_prefix("impl ");
                let mut rules = rule.into_iter().flat_map(|r| r.split(';'));
                if let Some((_, b)) = rules.find_map(|r| r.split_once(':').filter(|r| r.0 == name))
                {
                    return Some(b.to_owned());
                }
                // `impl Machine<State>`처럼 이름으로만 적은 것.
                return self.owners(g, p).into_iter().find_map(|(o, _)| match o {
                    Owner::Type(t) if self.family(g) == "rust" => self.own_param(t, name),
                    _ => None,
                });
            };
            self.own_param((g, d), name)
        })
    }

    fn own_param(&self, t: DefId, name: &str) -> Option<String> {
        let def = self.def(t);
        let i = def.generics.iter().position(|g| g == name)?;
        Some(def.bounds.get(i).cloned().unwrap_or_default())
    }

    /// C#에서는 `Policy`와 `Policy<T>`가 다른 타입이다. 형 인자의 수가 맞는 것만 남긴다.
    fn of_arity(&self, f: usize, mut t: Types, n: usize) -> Types {
        if self.files[f].lang.name == "csharp" && t.ours.len() > 1 {
            let same = |d: &DefId| self.def(*d).generics.len() == n;
            if t.ours.iter().any(same) {
                t.ours.retain(same);
            }
        }
        t
    }

    /// PHP에서 들여온 이름공간 아래의 것(`use A\B;` 뒤의 `B\C\D`)을 온전한 이름으로 적는다.
    fn php_full(&self, f: usize, name: &str) -> Option<String> {
        if self.family(f) != "php" || name.starts_with('\\') {
            return None;
        }
        let (first, rest) = name.split_once('\\')?;
        let imports = &self.files[f].facts.imports;
        let found = imports.iter().find(|i| i.local.as_deref() == Some(first))?;
        Some(format!("\\{}\\{rest}", found.path.trim_matches('\\')))
    }

    fn type_path(&self, f: usize, place: usize, name: &str) -> Types {
        if let Some(full) = self.php_full(f, name) {
            let t = self.type_path(f, place, &full);
            if t.has_ours() {
                return t;
            }
        }
        let segs: Vec<&str> = name
            .split(['.', ':', '\\'])
            .filter(|s| !s.is_empty())
            .collect();
        let Some((last, before)) = segs.split_last() else {
            return Types::foreign();
        };
        let absolute = name.starts_with(['\\', ':']);
        if before.is_empty() && absolute && self.family(f) == "php" {
            return self.types_of(self.in_space(f, "", last), last);
        }
        if before.is_empty() && !absolute {
            if let Some(t) = self.enclosed(f, place, last) {
                return t;
            }
            let t = self.types_of(self.named(f, place, last), last);
            if !t.unknown {
                // `use std::result::Result as StdResult;`의 StdResult는 Result다.
                if t.foreign && self.family(f) == "rust" {
                    let all = &self.files[f].facts.imports;
                    let from = all.iter().find(|i| i.local.as_deref() == Some(last));
                    let real = from.and_then(|i| i.path.rsplit("::").next());
                    return Types::named(real.unwrap_or(last));
                }
                return t;
            }
            // PHP의 함수와 클래스는 이름이 같아도 된다(`note()`와 `new Note`).
            if self.family(f) == "php" {
                let space = self.files[f].facts.package.clone().unwrap_or_default();
                let key = ("php", space, canon("php", last));
                let all = self.by_space.get(&key).into_iter().flatten().copied();
                let all: Vec<DefId> = all.filter(|d| self.def(*d).kind.holds_methods()).collect();
                if !all.is_empty() {
                    return self.types_of(self.pick(f, all), last);
                }
            }
            // 형 매개변수
            if last.len() == 1 && last.starts_with(char::is_uppercase) {
                return Types::unknown();
            }
            // 타입 이름은 들여온 자취가 없어도 저장소에 있으면 그것일 때가 많다(이름만 보고 고른 것으로 적는다).
            let all = self
                .by_name
                .get(&(self.family(f), canon(self.family(f), last)))
                .map(Vec::as_slice)
                .unwrap_or_default();
            let all: Vec<DefId> = all
                .iter()
                .copied()
                .filter(|d| {
                    self.def(*d).kind.holds_methods()
                        && !self.def(*d).nested
                        && !self.def(*d).private
                        && !self.within_type(*d)
                })
                .collect();
            // Rust와 Go는 들여오거나 같은 패키지에 있어야 보인다. 못 찾았으면 언어의 것이다.
            if all.is_empty()
                || prim(last).is_some()
                || is_builtin(self.family(f), last)
                || matches!(self.family(f), "rust" | "go")
            {
                return Types::named(last);
            }
            return match self.nearest(f, &all) {
                Some(near) => Types {
                    ours: near.into_iter().collect(),
                    guessed: true,
                    ..Types::default()
                },
                None => Types {
                    names: [(*last).to_owned()].into(),
                    ..Types::unknown()
                },
            };
        }
        let found = self.type_place(f, place, before, absolute, name);
        let mut t = Types::default();
        for m in &found.modules {
            t.merge(self.types_of(
                self.dig(f, &[*m], &[(*last).to_owned()], &mut HashSet::new()),
                last,
            ));
        }
        for s in &found.spaces {
            t.merge(self.types_of(self.in_space(f, s, last), last));
        }
        for d in &found.ours {
            t.ours.extend(self.inner(self.unaliased(*d), last));
        }
        if !t.ours.is_empty() {
            return Types {
                ours: t.ours,
                guessed: t.guessed || found.guessed,
                ..Types::default()
            };
        }
        // Ruby에서 밖의 모듈 안에 있는 클래스를 다시 연 것(`class ::HTTP::Jar`).
        if self.family(f) == "ruby" {
            let key = ("ruby", before.join("."), canon("ruby", last));
            let all = self.by_space.get(&key).into_iter().flatten().copied();
            let all: Vec<DefId> = all.filter(|d| self.def(*d).kind.holds_methods()).collect();
            if !all.is_empty() {
                return self.types_of(Found::Defs(all, true), last);
            }
        }
        // 앞부분을 못 찾았으면 밖의 것이다. 이름이 같은 우리 타입으로 보지 않는다.
        Types::named(last)
    }

    /// 감싼 타입(과 그것이 상속한 타입) 안의 타입. 바깥의 이름보다 먼저다.
    fn enclosed(&self, f: usize, place: usize, name: &str) -> Option<Types> {
        // 이 자리의 이름(`extension T`의 T) 자체를 풀 때는 감싼 것이 아직 없다.
        let me = matches!(&self.files[f].facts.places[place].own, Some(Own::Name(n)) if last_of(n) == name || n.split(['.', ':']).next() == Some(name));
        if me
            || self.inner_types.is_empty()
            || !matches!(
                self.family(f),
                "jvm" | "csharp" | "c" | "apple" | "ruby" | "solidity"
            )
        {
            return None;
        }
        self.outward(f, place).into_iter().find_map(|(g, p)| {
            self.owners(g, p).into_iter().find_map(|(o, sure)| {
                let Owner::Type(d) = o else { return None };
                let inner = self.inner(d, name);
                (!inner.is_empty()).then(|| Types {
                    ours: inner.into_iter().collect(),
                    guessed: !sure,
                    ..Types::default()
                })
            })
        })
    }

    /// Rust의 `T::Output`: 트레이트에 적은 연관 타입이 지켜야 하는 트레이트.
    fn associated(&self, t: &Types, name: &str) -> Option<Types> {
        let find = |d: &DefId| {
            let line = self.line(*d);
            line.iter().find_map(|(u, _)| {
                let mut all = self.inner(*u, name).into_iter();
                all.find(|x| self.def(*x).kind == DefKind::Type)
            })
        };
        let d = t.ours.iter().find_map(find)?;
        let def = self.def(d);
        let to = self.type_named(d.0, def.place, def.returns.as_deref()?);
        to.has_ours().then_some(Types {
            itself: true,
            guessed: t.guessed || to.guessed,
            ..to
        })
    }

    /// 타입 경로의 앞부분. 변수는 보지 않는다.
    fn type_place(
        &self,
        f: usize,
        place: usize,
        segs: &[&str],
        absolute: bool,
        whole: &str,
    ) -> Types {
        if self.files[f].lang.imports == Imports::Rust {
            // `Self::Iter`, `T::Iter`는 트레이트에 적은 연관 타입이다.
            if let ["Self"] = segs {
                return self.myself(f, place);
            }
            if let [one] = segs
                && let Some(bound) = self
                    .type_param(f, place, one)
                    .filter(|b| !b.is_empty() && b != one)
            {
                return self.type_named(f, place, &bound);
            }
            let n = whole.len() - whole.rsplit("::").next().map_or(0, str::len);
            return match self.rust_path(f, place, &whole[..n]) {
                Some(found) => self.types_of(found, segs[segs.len() - 1]),
                None => Types::foreign(),
            };
        }
        if !absolute {
            // `import a.b`는 `a.b` 전체가 이름이다.
            for n in (1..=segs.len()).rev() {
                let head = segs[..n].join(".");
                if n == 1
                    && let Some(t) = self.enclosed(f, place, segs[0])
                {
                    return Types {
                        ours: segs[1..].iter().fold(t.ours, |ours, s| {
                            ours.iter().flat_map(|d| self.inner(*d, s)).collect()
                        }),
                        guessed: t.guessed,
                        ..Types::default()
                    };
                }
                let found = if n == 1 {
                    self.named(f, place, &head)
                } else {
                    self.bound[f]
                        .get(head.as_str())
                        .map_or(Found::Nothing, |b| {
                            b.as_ref()
                                .map_or(Found::Foreign, |b| self.binding(f, b, &mut HashSet::new()))
                        })
                };
                // 타입 자리의 이름은 변수가 아니다. 변수와 이름이 같은 이름공간일 수 있다.
                let found = if matches!(found, Found::Nothing | Found::Var(..)) {
                    self.local_space(f, &head)
                } else {
                    found
                };
                if matches!(
                    found,
                    Found::Nothing | Found::Var(..) | Found::Value(..) | Found::Vague
                ) {
                    continue;
                }
                let mut t = self.types_of(found, segs[n - 1]);
                for s in &segs[n..] {
                    let mut next = Types::default();
                    for m in &t.modules {
                        next.merge(self.types_of(
                            self.dig(f, &[*m], &[(*s).to_owned()], &mut HashSet::new()),
                            s,
                        ));
                    }
                    for x in &t.spaces {
                        next.merge(self.types_of(self.in_space(f, x, s), s));
                    }
                    next.ours
                        .extend(t.ours.iter().flat_map(|d| self.inner(*d, s)));
                    next.guessed |= t.guessed;
                    t = next;
                }
                return t;
            }
        }
        match self.space_of(f, place, segs, absolute) {
            all if all.is_empty() => Types::foreign(),
            all => {
                let mut out = Types::default();
                for (space, left) in all {
                    let Some((first, rest)) = left.split_first() else {
                        out.spaces.insert(space);
                        continue;
                    };
                    let mut t = self.types_of(self.in_space(f, &space, first), "");
                    for s in rest {
                        t.ours = t.ours.iter().flat_map(|d| self.inner(*d, s)).collect();
                    }
                    out.merge(t);
                }
                out
            }
        }
    }

    /// 이름이 뜻하는 것을 타입으로만 본다.
    fn types_of(&self, found: Found, name: &str) -> Types {
        match found {
            Found::Defs(d, sure) => {
                let ours: BTreeSet<DefId> = d
                    .into_iter()
                    .filter(|d| self.def(*d).kind.holds_methods())
                    .collect();
                Types {
                    unknown: ours.is_empty(),
                    ours,
                    guessed: !sure,
                    ..Types::default()
                }
            }
            Found::Module(m) => Types {
                modules: m.into_iter().collect(),
                ..Types::default()
            },
            Found::Space(s) => Types {
                spaces: [s].into(),
                ..Types::default()
            },
            Found::Foreign => Types::named(name),
            Found::Value(f, Expr::Def(d, _)) if self.def((f, d)).kind.holds_methods() => Types {
                ours: [(f, d)].into(),
                ..Types::default()
            },
            _ => Types::unknown(),
        }
    }

    /// 자기 자신.
    fn myself(&self, f: usize, place: usize) -> Types {
        let own = &self.files[f].facts.places[place].own;
        let mut t = Types::default();
        match own {
            None => return Types::unknown(),
            Some(Own::Name(n)) => {
                let mut t = self.type_named(f, place, n);
                // `impl<A> Regex<A>` 안에서는 형 인자가 무엇인지 모른다.
                let own = |d: &DefId| self.def(*d).name == last_of(n);
                if self.family(f) == "rust" && !n.contains('<') && t.ours.iter().all(own) {
                    t.given.clear();
                }
                let rule = &self.files[f].facts.places[place].only;
                if let Some(rule) = rule.strip_prefix("where")
                    && let [d] = t.ours.iter().copied().collect::<Vec<_>>()[..]
                {
                    let rules: Vec<(&str, &str)> = split_top(rule, ',')
                        .into_iter()
                        .filter_map(|r| r.split_once("==").or_else(|| r.split_once(':')))
                        .collect();
                    let of = |g: &String| match rules.iter().find(|(n, _)| n == g) {
                        Some((_, ty)) => self.type_named(f, 0, ty),
                        None => Types::unknown(),
                    };
                    t.given = self.def(d).generics.iter().map(of).collect();
                }
                return t;
            }
            Some(_) => {}
        }
        for (o, sure) in self.owners(f, place) {
            match o {
                Owner::Type(d) => {
                    t.ours.insert(d);
                }
                Owner::Object(f, n) => {
                    t.objects.insert((f, n));
                }
            }
            t.guessed |= !sure;
        }
        t
    }

    fn supers(&self, f: usize, place: usize) -> Types {
        let me = self.myself(f, place);
        let mut t = Types::default();
        for d in &me.ours {
            for (u, sure, how) in self.parents.get(&self.main(d)).into_iter().flatten() {
                if matches!(how, How::OnType | How::Hook) {
                    continue;
                }
                t.ours.insert(*u);
                t.guessed |= !sure;
            }
        }
        // 상속한 것이 워크스페이스 밖에 있으면 우리 것이 아니다.
        t.foreign = t.ours.is_empty();
        t
    }

    // ─── 2. 함수 단위 ───

    /// 더 알게 되는 타입이 없을 때까지 되풀이하고 마지막 결과를 낸다.
    fn settle(&self) -> Linked {
        for _ in 0..MAX_ROUNDS {
            let (all, changed) = self.round();
            if !changed {
                return all;
            }
        }
        self.round().0
    }

    /// 모든 호출을 한 번 잇는다. 둘째 값은 앞 되풀이와 달라졌는가.
    fn round(&self) -> (Linked, bool) {
        let mut next: HashMap<(usize, usize), Types> = HashMap::new();
        let mut handed: Handed = HashMap::new();
        let mut all = Vec::new();
        for (f, file) in self.files.iter().enumerate() {
            for (i, r) in file.facts.refs.iter().enumerate() {
                let o = self.outcome(f, i, 0);
                if o.certain && r.kind == RefKind::Call {
                    self.pass_args(f, r, &o, &mut next, &mut handed);
                }
                if o.targets.is_empty() && r.kind == RefKind::Call && !r.args.is_empty() {
                    self.pass_to_named(f, i, &mut next);
                }
                if !o.targets.is_empty() || !r.args.is_empty() {
                    all.push(((f, i), o));
                }
            }
        }
        let stored = self.store();
        handed.retain(|_, h| !h.0.is_empty());
        let mut changed = self.calls.turn();
        changed |= self.slots.turn();
        changed |= self.results.turn();
        changed |= self.hands.turn();
        changed |= self.wants.turn();
        changed |= self.field_types.turn();
        changed |= *self.passed.borrow() != next;
        changed |= *self.handed.borrow() != handed;
        changed |= *self.stored.borrow() != stored;
        *self.stored.borrow_mut() = stored;
        *self.passed.borrow_mut() = next;
        *self.handed.borrow_mut() = handed;
        (all, changed)
    }

    /// 기호가 부르는, 우리가 정한 연산자. 확실한 것만이다. 대부분은 언어의 것이라 짐작하지 않는다.
    fn operate(&self, f: usize, op: &super::lang::Op) -> Vec<DefId> {
        let family = self.family(f);
        if !op
            .names
            .iter()
            .any(|n| self.by_name.contains_key(&(family, n.clone())))
        {
            return Vec::new();
        }
        let t = self.eval(f, op.place, &op.on, 0);
        if t.itself || t.unknown || t.guessed || t.foreign || !t.has_ours() {
            return Vec::new();
        }
        let lang = self.files[f].lang.name;
        for name in &op.names {
            let whole = matches!(lang, "csharp" | "swift")
                && !matches!(name.as_str(), "this" | "subscript");
            let first = whole.then(|| super::lang::Arg {
                value: op.on.clone(),
                ..super::lang::Arg::default()
            });
            let r = Ref {
                name: name.clone(),
                recv: Some(op.on.clone()),
                args: first.into_iter().chain(op.with.iter().cloned()).collect(),
                from: op.from,
                place: op.place,
                line: op.line,
                ..Ref::default()
            };
            let o = self.on_ours(f, &r, &t, 0);
            if !o.targets.is_empty() {
                return if o.certain { o.targets } else { Vec::new() };
            }
            // Kotlin의 `operator fun A.plus(b: B)`
            let (all, sure) = self.added(f, &r, &t);
            if !all.is_empty() {
                return if sure { all } else { Vec::new() };
            }
            // 타입 밖에 적은 `A operator+(A a, A b)`, Swift의 `func + (a: A, b: A)`
            if matches!(self.files[f].lang.name, "cpp" | "swift") {
                let seen = |d: &DefId| {
                    d.0 == f || family == "apple" || self.open[f].iter().any(|o| o.file == d.0)
                };
                let all = self
                    .by_name
                    .get(&(family, name.clone()))
                    .into_iter()
                    .flatten();
                let all: Vec<DefId> = all
                    .copied()
                    .filter(|d| {
                        let def = self.def(*d);
                        def.kind == DefKind::Function
                            && def.params.len() == op.with.len() + 1
                            && seen(d)
                            && self.files[d.0].facts.slots[def.params[0]]
                                .ty
                                .as_ref()
                                .is_some_and(|ty| {
                                    self.fits(family, &self.type_named(d.0, def.inside, ty), &t)
                                        == Some(true)
                                })
                    })
                    .collect();
                if !all.is_empty() {
                    let whole = Ref {
                        recv: None,
                        args: std::iter::once(super::lang::Arg {
                            value: op.on.clone(),
                            ..super::lang::Arg::default()
                        })
                        .chain(op.with.iter().cloned())
                        .collect(),
                        ..r
                    };
                    let (all, one) = self.select(f, all, &whole, false);
                    return if one { all } else { Vec::new() };
                }
            }
        }
        Vec::new()
    }

    /// 구조체의 `n`째 필드.
    fn nth_field(&self, d: DefId, n: usize) -> Option<&'a String> {
        let all = &self.def(self.unaliased(d)).members;
        all.get(n).filter(|x| !x.is_empty())
    }

    /// `typedef struct S { … } T;`의 T면 S.
    fn unaliased(&self, d: DefId) -> DefId {
        let def = self.def(d);
        let named = def
            .returns
            .as_ref()
            .filter(|_| def.kind == DefKind::Type)
            .map(|t| self.type_named(d.0, def.place, t).ours);
        named.and_then(|all| all.first().copied()).unwrap_or(d)
    }

    /// 별칭을 불러 만드는 타입. 만들 수 있는 타입의 별칭이 아니면 그대로다.
    fn makes_real(&self, d: DefId) -> DefId {
        let real = self.unaliased(d);
        let kind = self.def(real).kind;
        let made = kind.holds_methods() && !matches!(kind, DefKind::Type | DefKind::Interface);
        if made { real } else { d }
    }

    /// 필드에 넣은 함수를 구조체와 필드마다 모은다.
    fn store(&self) -> Stored {
        let mut out = Stored::new();
        // 부르지 않는 필드는 볼 것이 없다.
        let called: HashSet<&str> = (self.files.iter())
            .flat_map(|f| &f.facts.refs)
            .filter(|r| r.kind == RefKind::Call)
            .map(|r| match &r.local {
                // PHP의 `($b->f)()`
                Some(Expr::Path(p) | Expr::Slot(_, p) | Expr::Field(_, p)) if r.name.is_empty() => {
                    p.rsplit('.').next().unwrap_or(p)
                }
                _ => r.name.as_str(),
            })
            .collect();
        for (f, file) in self.files.iter().enumerate() {
            for (place, of, field, v) in &file.facts.stores {
                if !field.starts_with('#') && !called.contains(field.as_str()) {
                    continue;
                }
                let all = self.function_value(f, *place, v).unwrap_or_default();
                let from = (all.is_empty())
                    .then(|| owner_of_field(v, field))
                    .flatten()
                    .map(|x| self.eval(f, *place, &x, 0).ours);
                for d in &self.eval(f, *place, of, 0).ours {
                    // 같은 필드를 옮겨 적은 것(`o.read = other.read`)은 새로 넣은 것이 아니다.
                    if from.as_ref().is_some_and(|x| x.contains(d)) {
                        continue;
                    }
                    let name = match field.strip_prefix('#').and_then(|n| n.parse().ok()) {
                        Some(n) => self.nth_field(*d, n).cloned(),
                        None => Some(field.clone()),
                    };
                    let Some(name) = name else { continue };
                    let e = out.entry((self.home(*d, &name), name)).or_default();
                    e.0.extend(all.iter().copied());
                    e.1 |= all.is_empty();
                }
            }
        }
        out
    }

    /// 값으로 적은 함수와, 확실한가.
    fn as_function(&self, f: usize, place: usize, e: &Expr) -> Vec<(DefId, bool)> {
        // Java의 `A::new`
        if self.files[f].lang.name == "java"
            && let Expr::Path(p) = e
            && !p.contains('.')
            && let Found::Defs(d, sure) = self.named(f, place, p)
            && d.iter().all(|d| self.def(*d).kind.holds_methods())
        {
            return d.into_iter().map(|d| (d, sure)).collect();
        }
        let all = self.function_value(f, place, e).unwrap_or_default();
        // 이름이 같은 것이 여럿이면 어느 것을 넘겼는지 모른다.
        let one = !overloads(self.files[f].lang) || all.len() == 1;
        all.into_iter().map(|d| (d, one)).collect()
    }

    /// 인자로 이름을 적어 넘긴 함수들. 람다로 감싸 넘긴 것과 같이 넘긴 쪽이 부르는 것으로 본다.
    fn named_functions(&self, f: usize, r: &Ref, o: &Outcome) -> Vec<(DefId, bool)> {
        let mut out = Vec::new();
        // 받은 코드를 버리는 매크로다.
        if o.targets.iter().any(|d| self.def(*d).keeps == Some(false)) {
            return out;
        }
        // C#의 `nameof(F)`는 이름을 글자로 바꿀 뿐이다.
        if self.files[f].lang.name == "csharp" && r.recv.is_none() && r.name == "nameof" {
            return out;
        }
        // R의 `list(run = f)`는 담기만 한다. `library(f)`, `quote(f)`는 적은 글자를 쓴다.
        if self.files[f].lang.name == "r"
            && o.targets.is_empty()
            && matches!(
                r.name.as_str(),
                "list"
                    | "c"
                    | "structure"
                    | "setNames"
                    | "library"
                    | "require"
                    | "requireNamespace"
                    | "loadNamespace"
                    | "quote"
                    | "bquote"
                    | "substitute"
                    | "missing"
                    | "rm"
            )
        {
            return out;
        }
        for (i, a) in r.args.iter().enumerate() {
            if let Expr::Path(p) = &a.value
                && let Some(name) = p.strip_prefix("&:")
            {
                // Ruby의 `xs.each(&:run)`
                let Some(call) = self.files[f]
                    .facts
                    .refs
                    .iter()
                    .position(|x| std::ptr::eq(x, r))
                else {
                    continue;
                };
                let t = self.handed_value(f, call, i, 0, 0);
                let one = Ref {
                    name: name.to_owned(),
                    args: Vec::new(),
                    ..r.clone()
                };
                let o = self.on_ours(f, &one, &t, 0);
                out.extend(o.targets.into_iter().map(|d| (d, o.certain && !t.unknown)));
                continue;
            }
            let drops = |d: &DefId| self.def(*d).takes_code(Some((i, r.args.len()))) == Some(false);
            if !a.refers || o.targets.iter().any(drops) {
                continue;
            }
            // 넘겨받은 함수를 또 넘긴 것은 처음 넘긴 쪽에 이미 적었다.
            let passed = matches!(&a.value, Expr::Slot(i, rest) if rest.is_empty() && self.files[f].facts.slots[*i].param.is_some());
            if passed {
                continue;
            }
            out.extend(self.as_function(f, r.place, &a.value));
        }
        out
    }

    /// 인자 `i`가 들어가는 매개변수.
    fn param_for(&self, def: &Def, tf: usize, r: &Ref, i: usize, on_type: bool) -> Option<usize> {
        // 목록을 풀어 넘긴 뒤의 것은 몇째인지 모른다.
        if r.args[..=i].iter().any(|a| a.spread) {
            return None;
        }
        let slots = &self.files[tf].facts.slots;
        let name = r.args[i].name.as_ref();
        if name.is_some_and(|n| n == TRAILING) {
            return def.params.last().copied();
        }
        if let Some(p) = name.and_then(|n| {
            def.params
                .iter()
                .find(|p| slots[**p].name.trim_start_matches('$') == n)
        }) {
            return Some(*p);
        }
        // `Base.f(self, x)`는 자기 자신을 첫 인자로 넘긴다.
        let explicit =
            def.takes_self && on_type && matches!(self.family(tf), "python" | "lua" | "rust");
        // C#의 확장 메서드와 Solidity의 `using … for`는 첫 매개변수가 앞에 붙은 것이다.
        let before =
            (def.ext.is_some() && self.family(tf) == "csharp" && !def.takes_self && !on_type
                || self.family(tf) == "solidity")
                && r.recv.is_some()
                && r.args.len() < def.params.len();
        let at = (i + usize::from(before)).checked_sub(usize::from(explicit))?;
        let last = def.params.last().filter(|p| slots[**p].rest);
        def.params.get(at).or(last).copied()
    }

    /// 넘긴 값의 타입을 부른 함수의 매개변수에 모은다.
    fn pass_args(
        &self,
        f: usize,
        r: &Ref,
        o: &Outcome,
        next: &mut HashMap<(usize, usize), Types>,
        handed: &mut Handed,
    ) {
        for t in o.targets.iter().filter(|_| !r.args.is_empty()) {
            for (tf, td) in self.callee(*t, r, f) {
                let def = self.def((tf, td));
                for (i, a) in r.args.iter().enumerate() {
                    let Some(p) =
                        self.param_for(def, tf, r, i, o.on_type && def.kind == DefKind::Method)
                    else {
                        continue;
                    };
                    if matches!(
                        a.value,
                        Expr::Lit(super::lang::Lit::Fn)
                            | Expr::Def(..)
                            | Expr::Slot(..)
                            | Expr::Path(_)
                            | Expr::Field(..)
                    ) {
                        let v = self.function_value(f, r.place, &a.value);
                        let h = handed.entry((tf, p)).or_default();
                        match v {
                            Some(v) => h.0.extend(v),
                            None => h.1 = true,
                        }
                    }
                    if self.files[tf].facts.slots[p].ty.is_none() {
                        let mut v = self.eval(f, r.place, &a.value, 0);
                        if self.files[tf].facts.slots[p].rest {
                            v = Types::list(v);
                        }
                        v.passed = true;
                        next.entry((tf, p)).or_default().merge(v);
                    }
                }
            }
        }
    }

    /// 타입을 부르면 그 생성자가 불린다.
    fn callee(&self, t: DefId, r: &Ref, f: usize) -> Vec<DefId> {
        let def = self.def(t);
        if !def.kind.holds_methods() {
            return vec![t];
        }
        let name = match self.family(t.0) {
            "js" | "solidity" => "constructor",
            "python" => "__init__",
            "apple" => "init",
            "php" => "__construct",
            "ruby" => "initialize",
            _ => &def.name,
        };
        match self.member(t, name) {
            Some((all, true)) => self.select(f, all, r, false).0,
            _ => Vec::new(),
        }
    }

    /// 매크로 호출 `i`가 넘겨받은 코드를 실행하는가. 정의를 볼 수 없으면 `None`이다.
    fn runs(&self, f: usize, i: usize, at: Option<(usize, usize)>, depth: usize) -> Option<bool> {
        let r = &self.files[f].facts.refs[i];
        let outer = match r.via {
            Some(m) if m != i && depth < MAX_DEPTH => self.runs_in(f, m, r, depth + 1),
            _ => Some(true),
        };
        let o = self.outcome(f, i, depth + 1);
        let mut each = o.targets.iter().map(|d| self.def(*d).takes_code(at));
        // C에서는 정의를 못 본 것이 매크로인지 함수인지도 모른다. 모두 버릴 때만 부르지 않은 것이다.
        if self.family(f) == "c" {
            let drops = !o.targets.is_empty() && each.all(|k| k == Some(false));
            return Some(!drops && outer != Some(false));
        }
        let own = match each.next() {
            Some(first) => first.filter(|_| each.all(|k| k == first)),
            None => macro_keeps(&r.name),
        };
        match (outer, own) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        }
    }

    /// 매크로 `m`에 넘긴 코드에 든 `r`이 실행되는가. 넘긴 코드가 함수 정의면(`quickcheck! { fn f() { … } }`) 그 안의 것은 그 함수가 부른다.
    fn runs_in(&self, f: usize, m: usize, r: &Ref, depth: usize) -> Option<bool> {
        let whole = self.files[f].facts.refs[m].from != r.from;
        let runs = self.runs(f, m, r.via_arg, depth);
        runs.or(whole.then_some(true))
    }

    fn outcome(&self, f: usize, i: usize, depth: usize) -> Outcome {
        self.calls.get((f, i), depth, || {
            let mut o = self.reached(f, i, depth);
            let r = &self.files[f].facts.refs[i];
            if o.certain
                && r.via
                    .is_some_and(|m| self.runs_in(f, m, r, depth).is_none())
            {
                o.certain = false;
            }
            o
        })
    }

    /// `#[macro_export]`를 붙인 매크로는 크레이트의 뿌리에서 부른다. 우리 크레이트의 이름을 거쳐 부른 매크로가 저장소에 하나뿐이면 그것이다.
    fn exported(&self, f: usize, r: &Ref) -> Option<DefId> {
        let head = match &r.recv {
            Some(Expr::Path(p)) => p.trim_start_matches("::").split("::").next()?,
            None => {
                let mut all = self.files[f].facts.imports.iter();
                let from = all.find(|i| i.local.as_ref() == Some(&r.name))?;
                from.path.trim_start_matches("::").split("::").next()?
            }
            _ => return None,
        };
        if !matches!(head, "crate" | "self" | "super") && !self.layout.is_crate(head) {
            return None;
        }
        let all = self.by_name.get(&("rust", canon("rust", &r.name)))?;
        let mut macros = all.iter().filter(|d| self.def(**d).kind == DefKind::Macro);
        match (macros.next(), macros.next()) {
            (Some(one), None) => Some(*one),
            _ => None,
        }
    }

    fn reached(&self, f: usize, i: usize, depth: usize) -> Outcome {
        let r = &self.files[f].facts.refs[i];
        let long = r.mark.then(|| Ref {
            name: format!("{}Attribute", r.name),
            ..r.clone()
        });
        let long = long.map(|r| self.first_reached(f, &r, depth));
        let o = long
            .filter(|o| !o.targets.is_empty())
            .unwrap_or_else(|| self.first_reached(f, r, depth));
        if r.bang
            && (!o.certain || o.targets.is_empty())
            && let Some(d) = self.exported(f, r)
        {
            return Outcome {
                targets: vec![d],
                certain: true,
                foreign: false,
                ..o
            };
        }
        o
    }

    fn first_reached(&self, f: usize, r: &Ref, depth: usize) -> Outcome {
        {
            match (&r.recv, r.kind) {
                // 상속한 것이 아니라 섞을 자리를 적은 것이다.
                (_, RefKind::Extends) if matches!(r.how, How::Needs | How::Derived) => {
                    Outcome::default()
                }
                (_, RefKind::Extends) => {
                    let t = self.extended(f, r);
                    Outcome {
                        certain: !t.guessed,
                        targets: t.ours.into_iter().collect(),
                        ..Outcome::default()
                    }
                }
                (_, RefKind::Call)
                    if r.via
                        .is_some_and(|m| self.runs(f, m, r.via_arg, depth) == Some(false)) =>
                {
                    Outcome {
                        foreign: true,
                        ..Outcome::default()
                    }
                }
                (None, RefKind::Call) if self.is_generic(f, r) => Outcome::default(),
                // `A() : name(1) {}`의 name은 필드다. 이름이 같은 바깥의 타입이 아니다.
                (None, _)
                    if r.lit
                        && self.files[f].lang.name == "cpp"
                        && self.field_made(f, r).is_none()
                        && self.own_place(f, r.place, &r.name).is_some()
                        && !self.is_base(f, r) =>
                {
                    Outcome {
                        foreign: true,
                        ..Outcome::default()
                    }
                }
                (None, _) if r.lit => match self.field_made(f, r) {
                    Some(t) => {
                        let made = Found::Defs(t.ours.into_iter().collect(), !t.guessed);
                        self.call_found(f, made, r, depth, &Seen::default())
                    }
                    None => self.makes(f, r, &r.name, depth),
                },
                (Some(Expr::Path(p)), _) if r.lit => {
                    let sep = if self.family(f) == "go" { "." } else { "::" };
                    let path = p.trim_end_matches("::");
                    self.makes(f, r, &format!("{path}{sep}{}", r.name), depth)
                }
                (None, _) => self.bare(f, r, depth),
                // C++의 `::f()`는 맨 바깥 이름공간의 것이다.
                (Some(Expr::Path(p)), _) if p == "::" => {
                    match self.callables(f, self.named(f, 0, &r.name)) {
                        Found::Nothing | Found::Vague => Outcome {
                            foreign: true,
                            ..Outcome::default()
                        },
                        found => self.call_found(f, found, r, depth, &Seen::default()),
                    }
                }
                (Some(recv), _) if self.is_super(f, recv) => self.on_super(f, r),
                (Some(recv), _) => {
                    // JavaScript의 `f.call(x)`, `f.apply(x)`는 f를 부른다.
                    if self.family(f) == "js" && matches!(r.name.as_str(), "call" | "apply") {
                        let o = self.through(f, r.place, recv, r, depth, &Seen::default());
                        if !o.targets.is_empty() {
                            return o;
                        }
                    }
                    let t = self.eval(f, r.place, recv, depth + 1);
                    let lang = self.files[f].lang.name;
                    // C#의 `new()`, Swift의 `.init()`
                    let made = matches!(recv, Expr::TypeOf(_))
                        && (lang == "csharp" && r.name == "new"
                            || lang == "swift"
                                && r.name == "init"
                                && !t.ours.iter().any(|d| self.member(*d, "init").is_some()));
                    if made {
                        return Outcome {
                            certain: !t.guessed && !t.unknown && !t.ours.is_empty(),
                            foreign: t.foreign && t.ours.is_empty(),
                            targets: t.ours.iter().copied().collect(),
                            ..Outcome::default()
                        };
                    }
                    // Ruby의 `x.send(:run, 1)`
                    if lang == "ruby"
                        && matches!(r.name.as_str(), "send" | "public_send" | "__send__")
                        && let Some(Expr::Path(p)) = r.args.first().map(|a| &a.value)
                        && let Some(name) = p.strip_prefix(':').filter(|n| !n.starts_with(':'))
                    {
                        let r = Ref {
                            name: name.to_owned(),
                            args: r.args[1..].to_vec(),
                            ..r.clone()
                        };
                        return self.on(f, &r, t, depth);
                    }
                    // 밖의 타입의 속성에 담긴 것을 부른다(`entry.key(1)`).
                    let props = matches!(lang, "dart" | "cpp");
                    let held = (props && t.ours.is_empty() && t.foreign && depth < MAX_DEPTH)
                        .then(|| {
                            self.walk(f, t.clone(), std::iter::once(r.name.as_str()), depth + 1)
                        })
                        .filter(|v| v.has_ours() && !v.itself);
                    if let Some(o) = held.and_then(|v| self.call_value(f, &v, r)) {
                        return o;
                    }
                    self.on(f, r, t, depth)
                }
            }
        }
    }

    fn defs(&self, f: usize, d: Vec<DefId>, sure: bool, r: &Ref) -> Outcome {
        let (targets, one) = self.select(f, d, r, false);
        Outcome {
            targets,
            certain: sure && one,
            kin: sure && !one,
            ..Outcome::default()
        }
    }

    /// 값으로 든 함수를 부른 것(`const f = g; f()`, `{ run: go }`).
    fn through(
        &self,
        f: usize,
        place: usize,
        e: &Expr,
        r: &Ref,
        depth: usize,
        seen: &Seen,
    ) -> Outcome {
        if depth > MAX_DEPTH {
            return Outcome::default();
        }
        match e {
            Expr::Def(d, rest) if rest.is_empty() => {
                // `#[cfg(unix)] fn f`와 `#[cfg(windows)] fn f`는 골라 쓰는 한 함수다.
                let me = self.def((f, *d));
                let twin = |x: &Def| {
                    x.nested
                        && x.name == me.name
                        && x.place == me.place
                        && x.parent == me.parent
                        && x.target.is_some()
                        && me.target.is_some()
                };
                let all = self.files[f]
                    .facts
                    .defs
                    .iter()
                    .enumerate()
                    .filter(|(i, x)| i == d || self.family(f) == "rust" && me.nested && twin(x));
                self.defs(f, all.map(|(i, _)| (f, i)).collect(), true, r)
            }
            Expr::Import(i, rest) if rest.is_empty() => match self.brought(f, *i) {
                Some(Some(b)) => self.call_found(
                    f,
                    self.binding(f, b, &mut HashSet::new()),
                    r,
                    depth + 1,
                    seen,
                ),
                _ => Outcome {
                    foreign: true,
                    ..Outcome::default()
                },
            },
            Expr::Path(p)
                if !p.trim_start_matches("::").contains(['.', ':', '\\'])
                    && !matches!(p.as_str(), "self" | "super") =>
            {
                match self.named(f, place, p.trim_start_matches("::")) {
                    // 자기 메서드를 이름만으로 담았다(`Action f = Hit; f()`).
                    Found::Nothing => match self.function_value(f, place, e) {
                        Some(d) if !d.is_empty() => self.defs(f, d.into_iter().collect(), true, r),
                        _ => Outcome::default(),
                    },
                    Found::Var(..) => Outcome::default(),
                    found => self.call_found(f, found, r, depth + 1, seen),
                }
            }
            Expr::Slot(i, rest) if rest.is_empty() => {
                if !seen.borrow_mut().insert((f, Opened::Slot(*i))) {
                    return Outcome::again();
                }
                let (all, passed) = self.held(f, *i);
                let mut o = self.through_all(f, &all, passed, r, depth, seen);
                // 넘겨받은 함수.
                let param = self.files[f].facts.slots[*i].param;
                if let Some((d, vague)) =
                    param.and_then(|p| self.handed.borrow().get(&(f, p)).cloned())
                    && !d.is_empty()
                {
                    o.certain = !vague && (all.is_empty() || o.certain);
                    o.foreign = false;
                    o.targets.extend(d);
                    o.targets.sort_unstable();
                    o.targets.dedup();
                }
                o
            }
            Expr::Either(all) => {
                let all: Vec<_> = all.iter().map(|e| (place, e)).collect();
                self.through_all(f, &all, false, r, depth, seen)
            }
            // 함수를 담은 표에서 고른 것(`table[i]()`). 어느 것인지는 모른다.
            Expr::List(all) if self.family(f) == "c" => {
                let one = all.len() == 1;
                let all: Vec<_> = all.iter().map(|e| (place, e)).collect();
                let mut o = self.through_all(f, &all, false, r, depth, seen);
                o.certain &= one;
                o
            }
            // 람다가 받은 값이 함수다(`give(function(run) run())`).
            Expr::Handed(call, arg, at) => {
                let all = self.handed_calls(f, *call, *arg, *at, depth + 1);
                let mut out: Option<Outcome> = None;
                for (g, p, e) in &all {
                    let one = self.through(*g, *p, e, &abroad(r, f == *g), depth + 1, seen);
                    match &mut out {
                        Some(o) => {
                            o.targets.extend(one.targets);
                            o.certain &= one.certain;
                        }
                        None => out = Some(one),
                    }
                }
                let mut o = out.unwrap_or_default();
                o.targets.sort_unstable();
                o.targets.dedup();
                o
            }
            // `local a, b = make()`, `const [a, b] = make()`
            Expr::Part(x, at) if matches!(**x, Expr::Call(_)) => {
                let Expr::Call(i) = **x else {
                    return Outcome::default();
                };
                let o = self.outcome(f, i, depth + 1);
                let mut out: Option<Outcome> = None;
                for d in &o.targets {
                    let def = self.def(*d);
                    if def.kind.holds_methods()
                        || !seen.borrow_mut().insert((d.0, Opened::Def(d.1)))
                    {
                        return Outcome::default();
                    }
                    let pieces: Vec<_> = def
                        .ret
                        .iter()
                        .map(|e| (def.inside, piece(e, *at)))
                        .collect();
                    let all: Vec<_> = pieces
                        .iter()
                        .filter_map(|(p, e)| Some((*p, (*e)?)))
                        .collect();
                    if all.len() != pieces.len() {
                        return Outcome::default();
                    }
                    let one =
                        self.through_all(d.0, &all, false, &abroad(r, f == d.0), depth + 1, seen);
                    match &mut out {
                        Some(o) => {
                            o.targets.extend(one.targets);
                            o.certain &= one.certain;
                        }
                        None => out = Some(one),
                    }
                }
                let mut out = out.unwrap_or_default();
                out.targets.sort_unstable();
                out.targets.dedup();
                out.certain &= o.certain;
                out
            }
            Expr::Tuple(all) if self.family(f) == "lua" && !all.is_empty() => {
                self.through(f, place, &all[0], r, depth + 1, seen)
            }
            // 함수가 돌려준 함수.
            Expr::Call(i) => {
                let made = &self.files[f].facts.refs[*i];
                if made.name == "bind"
                    && self.family(f) == "js"
                    && let Some(of) = &made.recv
                {
                    return self.through(f, place, of, r, depth + 1, seen);
                }
                let o = self.outcome(f, *i, depth + 1);
                let mut out: Option<Outcome> = None;
                for d in &o.targets {
                    let def = self.def(*d);
                    if def.kind.holds_methods() {
                        return Outcome::default();
                    }
                    // 받은 것을 그대로 돌려주면 넘긴 그것이다.
                    let back = |e: &Expr| {
                        let Expr::Slot(p, rest) = e else { return None };
                        self.files[d.0].facts.slots[*p].param?;
                        let on_type = o.on_type && def.kind == DefKind::Method;
                        let arg = (0..made.args.len())
                            .find(|a| self.param_for(def, d.0, made, *a, on_type) == Some(*p));
                        arg.filter(|_| rest.is_empty())
                    };
                    if let [e] = &def.ret[..]
                        && let Some(a) = back(e)
                    {
                        let v = &made.args[a].value;
                        let one = self.through(f, made.place, v, r, depth + 1, seen);
                        match &mut out {
                            Some(o) => {
                                o.targets.extend(one.targets);
                                o.certain &= one.certain;
                            }
                            None => out = Some(one),
                        }
                        continue;
                    }
                    // JavaScript의 `f.bind(x)`는 f다.
                    let one = if seen.borrow_mut().insert((d.0, Opened::Def(d.1))) {
                        let all: Vec<_> = def.ret.iter().map(|e| (def.inside, e)).collect();
                        self.through_all(d.0, &all, false, &abroad(r, f == d.0), depth + 1, seen)
                    } else {
                        Outcome::again()
                    };
                    match &mut out {
                        Some(o) => {
                            o.targets.extend(one.targets);
                            o.certain &= one.certain;
                        }
                        None => out = Some(one),
                    }
                }
                let mut out = out.unwrap_or_default();
                out.targets.sort_unstable();
                out.targets.dedup();
                out.certain &= o.certain;
                out.foreign = o.foreign;
                out
            }
            Expr::Import(i, rest) => {
                let base = Expr::Import(*i, String::new());
                let (head, name) = rest.rsplit_once('.').unwrap_or(("", rest));
                let t = self.walk(
                    f,
                    self.eval(f, place, &base, depth + 1),
                    head.split('.'),
                    depth + 1,
                );
                let r = Ref {
                    name: name.to_owned(),
                    recv: None,
                    ..r.clone()
                };
                let mut o = self.on_ours(f, &r, &t, depth + 1);
                o.certain &= !t.unknown;
                o.foreign = t.foreign && !t.has_ours() && !t.unknown;
                o
            }
            // `const f = a.go`, `B.fire = A.go`
            Expr::Slot(..) | Expr::Field(..) | Expr::Path(_) if split_last(e).is_some() => {
                let Some((of, name)) = split_last(e) else {
                    return Outcome::default();
                };
                let t = self.eval(f, place, &of, depth + 1);
                let r = Ref {
                    name,
                    recv: None,
                    ..r.clone()
                };
                let mut o = self.on_ours(f, &r, &t, depth + 1);
                o.certain &= !t.unknown;
                o.foreign = t.foreign && !t.has_ours() && !t.unknown;
                o
            }
            _ => Outcome::default(),
        }
    }

    /// 호출 `call`에 `arg`째로 넘긴 람다가 `at`째로 받는 값들을 적은 곳: (파일, 놓인 곳, 값).
    fn handed_calls(
        &self,
        f: usize,
        call: usize,
        arg: usize,
        at: usize,
        depth: usize,
    ) -> Vec<(usize, usize, &'a Expr)> {
        let r = &self.files[f].facts.refs[call];
        if depth > MAX_DEPTH {
            return Vec::new();
        }
        let o = self.outcome(f, call, depth + 1);
        let mut out = Vec::new();
        for d in &o.targets {
            for (tf, td) in self.callee(*d, r, f) {
                let def = self.def((tf, td));
                let facts = &self.files[tf].facts;
                if arg >= r.args.len() {
                    continue;
                }
                let on_type = o.on_type && def.kind == DefKind::Method;
                let Some(p) = self.param_for(def, tf, r, arg, on_type) else {
                    continue;
                };
                for i in self.param_calls.get(&(tf, p)).into_iter().flatten() {
                    let c = &facts.refs[*i];
                    out.extend(c.args.get(at).map(|a| (tf, c.place, &a.value)));
                }
            }
        }
        // 기본 함수에 넘겼으면 목록에 적은 원소들이다.
        if o.targets.is_empty() && at == 0 {
            let lists = r.recv.iter().chain(
                r.args
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != arg)
                    .map(|(_, a)| &a.value),
            );
            for e in lists {
                out.extend(
                    self.elements(f, r.place, e, 0)
                        .into_iter()
                        .map(|(p, e)| (f, p, e)),
                );
            }
        }
        out
    }

    /// 그 자리에 적은 목록의 원소들.
    fn elements(
        &self,
        f: usize,
        place: usize,
        e: &'a Expr,
        depth: usize,
    ) -> Vec<(usize, &'a Expr)> {
        let facts = &self.files[f].facts;
        match e {
            _ if depth > 4 => Vec::new(),
            Expr::List(all) => all.iter().map(|e| (place, e)).collect(),
            Expr::Slot(i, rest) if rest.is_empty() => {
                let (all, _) = self.held(f, *i);
                all.into_iter()
                    .flat_map(|(p, e)| self.elements(f, p, e, depth + 1))
                    .collect()
            }
            // R의 `list(f, g)`
            Expr::Call(i)
                if self.files[f].lang.name == "r"
                    && matches!(facts.refs[*i].name.as_str(), "list" | "c") =>
            {
                let r = &facts.refs[*i];
                r.args.iter().map(|a| (r.place, &a.value)).collect()
            }
            _ => Vec::new(),
        }
    }

    /// 함수처럼 부를 수 있게 만든 객체를 부른 것.
    fn call_value(&self, f: usize, t: &Types, r: &Ref) -> Option<Outcome> {
        if self.family(f) == "lua" {
            for m in &t.modules {
                if let Some(Expr::Def(d, rest)) = self.export_all(*m)
                    && rest.is_empty()
                {
                    return Some(self.defs(f, vec![(*m, *d)], !t.guessed, r));
                }
            }
            // 모듈이 내놓은 것이 곧 그 모듈이다.
            let given = t.modules.iter().filter_map(|m| {
                let e = self.export_all(*m)?;
                Some(self.eval(*m, 0, e, 1).objects)
            });
            let mut all = t.objects.clone();
            all.extend(given.flatten());
            let (d, sure) = all.iter().find_map(|(g, k)| {
                let o = Owner::Object(*g, k.clone());
                let ((h, i), _) = *self.fields.get(&o)?.get("setmetatable")?.last()?;
                let meta = self.field_type(h, i, 1);
                meta.objects
                    .iter()
                    .find_map(|(g, k)| match self.in_object(*g, k, "__call") {
                        Some(Found::Defs(d, s)) => Some((d, s)),
                        _ => None,
                    })
            })?;
            return Some(self.defs(f, d, sure && !t.guessed && all.len() == 1, r));
        }
        let name = match self.files[f].lang.name {
            "python" => "__call__",
            "swift" => "callAsFunction",
            "php" => "__invoke",
            "kotlin" => "invoke",
            "scala" => "apply",
            "dart" => "call",
            "cpp" => "operator()",
            _ => return None,
        };
        if t.itself || t.ours.is_empty() {
            return None;
        }
        let r = Ref {
            name: name.to_owned(),
            ..r.clone()
        };
        let only = Types {
            ours: t.ours.clone(),
            guessed: t.guessed,
            ..Types::default()
        };
        Some(self.on_ours(f, &r, &only, 0)).filter(|o| !o.targets.is_empty())
    }

    /// 값으로 넘긴 함수. 함수가 아니거나 모르면 `None`이다.
    fn function_value(&self, f: usize, place: usize, e: &Expr) -> Option<BTreeSet<DefId>> {
        let plain = |d: Vec<DefId>| {
            // 속성을 읽은 것은 함수를 가리킨 것이 아니다.
            if d.iter().any(|d| self.def(*d).getter) && self.files[f].lang.name != "scala" {
                return None;
            }
            let all: BTreeSet<DefId> = d
                .into_iter()
                .filter(|d| matches!(self.def(*d).kind, DefKind::Function | DefKind::Method))
                .collect();
            (!all.is_empty()).then_some(all)
        };
        match e {
            Expr::Lit(super::lang::Lit::Fn) => Some(BTreeSet::new()),
            Expr::Def(d, rest) if rest.is_empty() => plain(vec![(f, *d)]),
            // Python의 갈래마다 하나씩 적은 안쪽 함수.
            Expr::Either(all) if all.iter().all(|e| matches!(e, Expr::Def(..))) => {
                let mut out = BTreeSet::new();
                for e in all {
                    out.extend(self.function_value(f, place, e)?);
                }
                Some(out)
            }
            Expr::Slot(i, rest) if rest.is_empty() => {
                if let Some(p) = self.files[f].facts.slots[*i].param {
                    return self
                        .handed
                        .borrow()
                        .get(&(f, p))
                        .filter(|h| !h.1)
                        .map(|h| h.0.clone());
                }
                let (all, _) = self.held(f, *i);
                let mut out = BTreeSet::new();
                for (p, v) in all.iter().filter(|(_, v)| !matches!(v, Expr::Slot(..))) {
                    out.extend(self.function_value(f, *p, v)?);
                }
                (!all.is_empty()).then_some(out)
            }
            // Kotlin의 `::f`
            Expr::Path(p) if !p.trim_start_matches("::").contains(['.', ':', '\\']) => {
                let name = p.trim_start_matches("::");
                let mine = calls_own_methods(self.family(f));
                // 자기 메서드를 이름만으로 적는다.
                let own = self
                    .outward(f, place)
                    .into_iter()
                    .filter(|_| mine)
                    .flat_map(|(g, p)| self.myself(g, p).ours)
                    .find_map(|d| match self.field_at(&Owner::Type(self.main(&d)), name) {
                        // 이름이 같은 필드를 읽은 것이다.
                        Some(_) => Some(None),
                        None => self.member(d, name).filter(|m| m.1).map(Some),
                    });
                // 이름 없는 클래스의 필드.
                let inner = self.outward(f, place).into_iter().any(|(g, p)| {
                    let me = self.myself(g, p);
                    !me.objects.is_empty() && peek(|| self.field(&me, name, 0)).is_some()
                });
                if inner && mine {
                    return None;
                }
                match own {
                    Some(Some((_, _))) if self.family(f) == "c" => return None,
                    Some(Some((d, _))) => return plain(d),
                    Some(None) => return None,
                    None => {}
                }
                match self.named(f, place, name) {
                    // C++의 메서드는 앞에 아무것도 없이 밖에서 가리키지 못한다.
                    Found::Defs(d, true)
                        if self.family(f) == "c"
                            && d.iter().any(|d| self.def(*d).kind == DefKind::Method) =>
                    {
                        None
                    }
                    Found::Defs(d, true) => plain(d),
                    Found::Value(g, e) if g != f => self.function_value(g, 0, &e),
                    _ => None,
                }
            }
            Expr::Import(i, rest) if rest.is_empty() => {
                let b = self.brought(f, *i)?.as_ref()?;
                match self.binding(f, b, &mut HashSet::new()) {
                    Found::Defs(d, true) => plain(d),
                    _ => None,
                }
            }
            Expr::Path(_) | Expr::Slot(..) | Expr::Field(..) | Expr::Import(..) => {
                // 이 언어들에서 `x.f`는 필드를 읽거나 f를 부르는 것이지 f를 가리키는 것이 아니다.
                if matches!(
                    self.files[f].lang.name,
                    "rust" | "ruby" | "objc" | "c" | "cpp" | "php"
                ) && !matches!(e, Expr::Path(p) if p.contains(':'))
                {
                    return None;
                }
                let (of, name) = split_last(e)?;
                let t = peek(|| self.eval(f, place, &of, MAX_DEPTH));
                if t.guessed || t.unknown {
                    return None;
                }
                let mut out = BTreeSet::new();
                for d in &t.ours {
                    if self.field_at(&Owner::Type(self.main(d)), &name).is_some() {
                        return None;
                    }
                    out.extend(plain(self.member(*d, &name)?.0)?);
                }
                for m in &t.modules {
                    match self.dig(f, &[*m], std::slice::from_ref(&name), &mut HashSet::new()) {
                        Found::Defs(d, true) => out.extend(plain(d)?),
                        _ => return None,
                    }
                }
                (!out.is_empty()).then_some(out)
            }
            _ => None,
        }
    }

    /// 갈래마다 다른 함수를 넣었으면 모두다. 모르는 값이 섞였으면 확실하지 않다.
    fn through_all(
        &self,
        f: usize,
        all: &[(usize, &Expr)],
        passed: bool,
        r: &Ref,
        depth: usize,
        seen: &Seen,
    ) -> Outcome {
        if all.is_empty() {
            return Outcome::default();
        }
        let each: Vec<Outcome> = all
            .iter()
            .map(|(p, v)| self.through(f, *p, v, r, depth + 1, seen))
            .collect();
        let mut targets: Vec<DefId> = each
            .iter()
            .flat_map(|o| o.targets.iter().copied())
            .collect();
        targets.sort_unstable();
        targets.dedup();
        Outcome {
            targets,
            certain: !passed && each.iter().all(|o| o.certain),
            foreign: each.iter().all(|o| o.foreign),
            ..Outcome::default()
        }
    }

    /// 변수에 든 값들과 그것을 적은 곳. 다른 변수를 거쳐 온 것은 끝까지 푼다. 둘째는 넘겨받은 값이 섞였는가.
    fn held(&self, f: usize, i: usize) -> (Vec<(usize, &'a Expr)>, bool) {
        let slots = &self.files[f].facts.slots;
        let (mut out, mut passed): (Vec<(usize, &'a Expr)>, bool) = (Vec::new(), false);
        let (mut seen, mut next) = (HashSet::from([i]), vec![i]);
        while let Some(i) = next.pop() {
            // 람다가 받은 것은 부른 함수가 무엇을 넘기는지 다 안다.
            let known = slots[i]
                .values
                .iter()
                .any(|v| matches!(v, Expr::Handed(..)));
            passed |= slots[i].param.is_some() && !known;
            for v in &slots[i].values {
                match v {
                    Expr::Slot(j, rest) if rest.is_empty() => {
                        if seen.insert(*j) {
                            next.push(*j);
                        }
                    }
                    v if out.iter().any(|(_, o)| *o == v) => {}
                    v => out.push((slots[i].place, v)),
                }
            }
        }
        (out, passed)
    }

    /// 앞에 아무것도 적지 않고 부른 이름이 이 타입의 필드인가. Java는 필드를 이렇게 부르지 못한다.
    fn own_field(&self, f: usize, d: DefId, r: &Ref, depth: usize) -> Option<Outcome> {
        let lang = self.files[f].lang.name;
        if depth > MAX_DEPTH || !matches!(lang, "kotlin" | "swift" | "dart" | "cpp" | "csharp") {
            return None;
        }
        let (g, i, _) = self.field_at(&Owner::Type(self.main(&d)), &r.name)?;
        // Kotlin에서 함수 타입의 값은 인자 이름을 적어 부르지 못한다. 람다를 받는 것도 거의 이름이 같은 함수다.
        let told = |a: &super::lang::Arg| a.arity.is_some() || a.name.is_some();
        if lang == "kotlin" && r.args.iter().any(told) {
            return None;
        }
        let o = self.in_field(f, d, r, depth)?;
        // Kotlin은 부를 수 없는 필드면 바깥에서 같은 이름의 함수를 찾는다.
        if o.targets.is_empty() && lang == "kotlin" {
            let t = self.field_type(g, i, depth + 1);
            if t.has_ours() || t.names.iter().any(|n| n == "[]" || prim(n).is_some()) {
                return None;
            }
        }
        Some(o)
    }

    /// 필드에 든 함수를 부른다. 프로그램 전체에서 넣은 것을 모으고, 여럿이거나 모르는 것도 넣었으면 어느 것인지 모른다.
    fn in_field(&self, f: usize, d: DefId, r: &Ref, depth: usize) -> Option<Outcome> {
        let at = self.field_at(&Owner::Type(self.main(&d)), &r.name);
        let stored = self.stored.borrow();
        let stored = stored
            .get(&(self.home(d, &r.name), r.name.clone()))
            .filter(|(all, _)| (1..=8).contains(&all.len()));
        if at.is_none() && stored.is_none() {
            return None;
        }
        let mut o = Outcome::default();
        if let Some((g, i, s)) = at {
            o = self.call_found(f, Found::Var(g, i), r, depth + 1, &Seen::default());
            o.certain &= s;
        }
        if let Some((all, vague)) = stored {
            o.targets.extend(all);
            o.targets.sort_unstable();
            o.targets.dedup();
            o.certain = o.targets.len() == 1 && !vague;
        }
        // 함수처럼 부를 수 있는 객체를 담은 필드.
        if o.targets.is_empty()
            && calls_own_methods(self.family(f))
            && let Some((g, i, s)) = at
            && let x = &self.files[g].facts.fields[i]
            && let Some(ty) = &x.ty
            && let Some(v) = self.call_value(f, &self.type_named(g, x.place, ty), r)
        {
            return Some(Outcome {
                certain: v.certain && s,
                ..v
            });
        }
        Some(o)
    }

    /// 이 이름의 필드를 적은 타입. 부모의 필드면 부모다.
    fn home(&self, d: DefId, name: &str) -> DefId {
        let d = self.main(&d);
        let has = |u: &DefId| {
            let all = self.fields.get(&Owner::Type(*u));
            all.is_some_and(|m| m.contains_key(name))
        };
        let line = self.line(d);
        line.iter().map(|(u, _)| *u).find(has).unwrap_or(d)
    }

    /// 이름이 뜻하는 것을 부른다.
    fn call_found(&self, f: usize, found: Found, r: &Ref, depth: usize, seen: &Seen) -> Outcome {
        match found {
            Found::Defs(d, sure) => self.defs(f, d, sure, r),
            Found::Foreign => Outcome {
                foreign: true,
                ..Outcome::default()
            },
            Found::Value(g, e) => self.through(g, 0, &e, &abroad(r, f == g), depth + 1, seen),
            Found::Var(g, i) => {
                let x = &self.files[g].facts.fields[i];
                self.through(g, x.place, &x.value, &abroad(r, f == g), depth + 1, seen)
            }
            // `const f = require('./f')`는 그 파일이 내놓은 값이다.
            Found::Module(m) => {
                // Rust의 `mod join; pub use join::join;`은 이름 하나로 모듈과 함수를 함께 내놓는다. 부르는 것은 함수다.
                if self.family(f) == "rust" {
                    let item = m.iter().find_map(|x| {
                        let (up, name) = self.layout.rust_parent(&self.files[*x].path)?;
                        let up = *self.indexes(&[up]).first()?;
                        match self.top(up, &name, f, &mut HashSet::new()) {
                            Found::Defs(d, s) => Some((d, s)),
                            _ => None,
                        }
                    });
                    return item.map_or(Outcome::default(), |(d, s)| self.defs(f, d, s, r));
                }
                let all = m.iter().find_map(|m| Some((*m, self.export_all(*m)?)));
                all.map_or(Outcome::default(), |(m, e)| {
                    self.through(m, 0, e, &abroad(r, f == m), depth + 1, seen)
                })
            }
            Found::Space(_) | Found::Nothing | Found::Vague => Outcome::default(),
        }
    }

    /// 들여온 것 하나가 가리키는 곳. 맨 바깥에서 들여온 것은 이름으로 적어 두었다.
    fn brought(&self, f: usize, i: usize) -> Option<&Option<Binding>> {
        self.bound_inside[f].get(&i).or_else(|| {
            let local = self.files[f].facts.imports[i].local.as_deref()?;
            self.bound[f].get(local)
        })
    }

    fn export_all(&self, f: usize) -> Option<&'a Expr> {
        self.files[f]
            .facts
            .exports
            .iter()
            .rev()
            .find(|(n, _)| n == "=")
            .map(|(_, e)| e)
    }

    /// C++에서 인자의 타입과 같은 이름공간에 적은, 이 파일에서 보이는 함수들.
    fn beside(&self, f: usize, r: &Ref, depth: usize) -> Vec<DefId> {
        let types = (r.args.iter()).flat_map(|a| self.eval(f, r.place, &a.value, depth + 1).ours);
        let spaces: BTreeSet<String> = types
            .map(|d| self.ns(d.0, self.def(d).place).to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        let all = (spaces.into_iter())
            .filter_map(|s| self.by_space.get(&("c", s, r.name.clone())))
            .flatten();
        let sees = |d: &&DefId| d.0 == f || self.open[f].iter().any(|o| o.file == d.0);
        all.filter(|d| self.def(**d).kind == DefKind::Function)
            .filter(sees)
            .copied()
            .collect()
    }

    /// `new` 없이 타입의 값을 만드는 것. 그 타입에 적은 생성자가 있으면 생성자다.
    fn makes(&self, f: usize, r: &Ref, name: &str, depth: usize) -> Outcome {
        let t = self.type_named(f, r.place, name);
        let real = |d: &DefId| {
            let kind = self.def(*d).kind;
            kind.holds_methods() && !matches!(kind, DefKind::Type | DefKind::Interface)
        };
        let ours: Vec<DefId> = t.ours.iter().copied().filter(real).collect();
        if ours.is_empty() || !t.shell.is_empty() {
            return Outcome {
                foreign: t.foreign,
                ..Outcome::default()
            };
        }
        let made: Vec<DefId> = (ours.iter())
            .filter(|_| self.files[f].lang.name == "cpp")
            .filter_map(|d| self.member(*d, &self.def(*d).name))
            .flat_map(|(all, _)| all)
            .collect();
        let all = if made.is_empty() { ours } else { made };
        let mut o = self.call_found(f, Found::Defs(all, !t.guessed), r, depth, &Seen::default());
        o.recv = t;
        o
    }

    /// 앞에 아무것도 없는 호출.
    fn bare(&self, f: usize, r: &Ref, depth: usize) -> Outcome {
        // PHP의 `($this->f)(1)`은 이름이 같은 메서드가 아니라 속성에 든 함수를 부른다.
        if r.name.is_empty()
            && self.family(f) == "php"
            && depth < MAX_DEPTH
            && let Some((of, name)) = match &r.local {
                Some(Expr::Path(p)) => p.rsplit_once('.').map(|(q, n)| (Expr::Path(q.into()), n)),
                Some(Expr::Field(x, n)) => Some(((**x).clone(), n.as_str())),
                Some(Expr::Slot(i, rest)) => rest
                    .rsplit_once('.')
                    .or((!rest.is_empty()).then_some(("", rest.as_str())))
                    .map(|(q, n)| (Expr::Slot(*i, q.to_owned()), n)),
                _ => None,
            }
        {
            let t = self.eval(f, r.place, &of, depth + 1);
            let r = Ref {
                name: name.to_owned(),
                ..r.clone()
            };
            let found = t
                .ours
                .iter()
                .find_map(|d| self.in_field(f, *d, &r, depth + 1));
            return found.unwrap_or_default();
        }
        // 클래스의 메서드가 클래스 밖에 적은 변수보다 가깝다.
        let hidden = matches!(&r.local, Some(Expr::Slot(i, _)) if {
            let places = &self.files[f].facts.places;
            let at = self.files[f].facts.slots[*i].place;
            at != r.place && places[at].own.is_none() && places[r.place].own.is_some()
        }) && calls_own_methods(self.family(f))
            && self.owners(f, r.place).iter().any(|(o, _)| match o {
                Owner::Type(d) => self.member(*d, &r.name).is_some(),
                Owner::Object(..) => false,
            });
        if let Some(e) = r.local.as_ref().filter(|_| !hidden) {
            let o = self.through(f, r.place, e, r, depth, &Seen::default());
            if !o.targets.is_empty() || depth > MAX_DEPTH {
                return o;
            }
            let t = self.eval(f, r.place, e, depth + 1);
            if let Some(o) = self.call_value(f, &t, r) {
                return o;
            }
            // TypeScript의 `f: typeof run`
            if self.family(f) == "js"
                && let Some((g, p, ty)) = self.held_type(f, r, &o)
                && let Some(x) = ty.strip_prefix("typeof.").filter(|x| !x.contains('.'))
                && let found @ Found::Defs(..) = self.named(g, p, x)
            {
                return self.call_found(f, found, r, depth, &Seen::default());
            }
            // R은 함수가 아닌 값을 건너뛰고 바깥에서 함수를 찾는다.
            if self.files[f].lang.name == "r"
                && matches!(e, Expr::Slot(..))
                && !t.unknown
                && !t.names.contains("#f")
                && (t.foreign || t.has_ours())
                && o.targets.is_empty()
                && let found @ Found::Defs(..) = self.named(f, r.place, &r.name)
            {
                return self.call_found(f, found, r, depth, &Seen::default());
            }
            // 변수가 함수를 담았는지 모르면 바깥의 함수일 때가 많다. 매개변수면 받은 것을 부른 것이다.
            if self.files[f].lang.name == "r"
                && matches!(e, Expr::Slot(v, _) if self.files[f].facts.slots[*v].param.is_none())
                && t.unknown
                && o.targets.is_empty()
                && let found @ Found::Defs(..) = self.named(f, r.place, &r.name)
            {
                return Outcome {
                    certain: false,
                    ..self.call_found(f, found, r, depth, &Seen::default())
                };
            }
            // 변수와 함수의 이름이 따로인 언어에서 부를 수 없는 변수면 이름이 같은 함수를 부른 것이다.
            let lang = self.files[f].lang.name;
            let apart = matches!(e, Expr::Slot(..)) && matches!(lang, "kotlin" | "scala");
            if !apart || t.unknown || t.names.contains("#f") {
                return o;
            }
            if lang == "scala" && t.inner.is_some() {
                // `xs(0)`
                return Outcome {
                    foreign: true,
                    recv: t,
                    ..o
                };
            }
        }
        if r.name.is_empty() {
            return Outcome::default();
        }
        // `new T()`는 이름이 같은 함수나 메서드가 아니라 타입이다.
        if r.made && r.local.is_none() && !matches!(self.files[f].lang.name, "scala" | "cpp") {
            // C#의 `new Box<int>()`는 `Box`가 아니라 `Box<T>`다.
            let whole = match self.files[f].lang.name {
                "csharp" if r.types > 0 => format!("{}<{}>", r.name, r.given.join(",")),
                _ => r.name.clone(),
            };
            let t = self.type_named(f, r.place, &whole);
            if !t.ours.is_empty() {
                let found = Found::Defs(t.ours.iter().copied().collect(), !t.guessed);
                return self.call_found(f, found, r, depth, &Seen::default());
            }
            // 저장소 어디에도 없는 이름이면 밖의 타입이다(`new NullPointerException()`).
            let family = self.family(f);
            let same = self.by_name.get(&(family, canon(family, &r.name)));
            let ours = |d: &DefId| self.def(*d).kind.holds_methods();
            if matches!(family, "jvm" | "csharp") && !same.is_some_and(|all| all.iter().any(ours)) {
                return Outcome {
                    foreign: true,
                    ..Outcome::default()
                };
            }
        }
        // Lua의 `local M = require "m"; M(1)`
        if self.family(f) == "lua" && r.local.is_none() && depth < MAX_DEPTH {
            let t = self.path(f, r.place, &r.name, depth + 1);
            if let Some(o) = self.call_value(f, &t, r) {
                return o;
            }
        }
        if let Some(e) = &r.implicit {
            let all: Vec<Types> = match e {
                Expr::Receiver(calls) => self.receivers(f, calls, depth).collect(),
                e => vec![self.eval(f, r.place, e, depth + 1)],
            };
            for t in &all {
                let o = self.on_ours(f, r, t, depth);
                if !o.targets.is_empty() {
                    return o;
                }
            }
        }
        // Python의 클래스 메서드에서 `cls()`는 자기 클래스를 만든다.
        if self.family(f) == "python" && r.name == "cls" {
            let me = self.myself(f, r.place);
            return Outcome {
                certain: !me.guessed && !me.ours.is_empty(),
                targets: me.ours.into_iter().collect(),
                ..Outcome::default()
            };
        }
        // C#의 `: base(1)`, `: this(1)`, Java의 `super(1);`, `this(1);`, Dart의 `: this(1)`은 생성자를 부른다.
        if matches!(r.name.as_str(), "this" | "base" | "super")
            && matches!(self.files[f].lang.name, "java" | "csharp" | "dart")
        {
            let me = self.myself(f, r.place).ours;
            let up = |d: &DefId| self.parents.get(&self.main(d)).into_iter().flatten();
            let of: Vec<(DefId, bool)> = if r.name == "this" {
                me.iter().map(|d| (self.main(d), true)).collect()
            } else {
                me.iter()
                    .flat_map(up)
                    .filter(|x| self.def(x.0).kind != DefKind::Interface)
                    .map(|x| (x.0, x.1))
                    .collect()
            };
            let mut out = Outcome {
                certain: !of.is_empty(),
                foreign: of.is_empty(),
                ..Outcome::default()
            };
            for (t, sure) in of {
                let own = self.members.get(&Owner::Type(t));
                let own = own.and_then(|m| m.get(&self.def(t).name));
                let all: Vec<DefId> = own.into_iter().flatten().map(|x| x.0).collect();
                let all = if all.is_empty() { vec![t] } else { all };
                let (d, one) = self.select(f, all, r, false);
                out.targets.extend(d);
                out.certain &= sure && one;
            }
            return out;
        }
        // Scala의 `this(…)`는 먼저 적은 보조 생성자나 주 생성자를 부른다.
        if self.files[f].lang.name == "scala"
            && r.name == "this"
            && let Some(d) = self.myself(f, r.place).ours.first()
        {
            let made = self.member(*d, "this").map_or(Vec::new(), |x| x.0);
            let all: Vec<DefId> = made
                .into_iter()
                .filter(|x| x.0 == f && self.def(*x).line < r.line)
                .filter(|x| r.from != Some(x.1) && self.takes(x, r.args.len()))
                .collect();
            // 머리에 적은 매개변수의 수도 맞으면 어느 것인지 모른다.
            let main = all.is_empty();
            return Outcome {
                certain: main || all.len() == 1 && self.def(*d).members.len() != r.args.len(),
                targets: if main { vec![*d] } else { all },
                ..Outcome::default()
            };
        }
        let family = self.family(f);
        // 이 언어들은 `self` 없이 자기 메서드를 부른다. 안에 든 타입에서는 바깥 타입의 것도 부른다.
        if calls_own_methods(family) {
            for (g, p) in self.outward(f, r.place) {
                let t = self.myself(g, p);
                for (g, k) in &t.objects {
                    if let Some(found) = self.in_object(*g, k, &r.name) {
                        return self.call_found(f, found, r, depth + 1, &Seen::default());
                    }
                }
                for d in &t.ours {
                    // 클래스 메서드에서는 클래스 메서드를, 값의 메서드에서는 값의 메서드를 부른다.
                    // 클래스 몸통에 바로 적은 것도 클래스 자신이 부른다. 블록 안은 누가 부를지 모른다(`it "…" do … end`).
                    let me = r.from.is_some_and(|x| {
                        let from = self.def((f, x));
                        from.on_type || from.kind.holds_methods() && !r.boxed
                    });
                    if family == "ruby"
                        && me
                        && let Some((all, sure)) = self.on_class(self.main(d), &r.name)
                    {
                        return self.defs(f, all, sure && !t.guessed, r);
                    }
                    let kind = (family == "ruby").then_some(me);
                    if let Some((mut all, mut sure)) = self.callable(f, *d, r, kind) {
                        if family == "ruby" {
                            let same = |d: &DefId| self.def(*d).on_type == me;
                            if all.iter().any(same) {
                                all.retain(same);
                            } else {
                                sure &= !me || self.def(*d).bare;
                            }
                        }
                        let (targets, one) = self.select(f, all, r, false);
                        let sure = sure && !t.guessed;
                        return Outcome {
                            targets,
                            certain: sure && one,
                            kin: sure && !one,
                            ..Outcome::default()
                        };
                    }
                    if let Some((all, sure)) = self.in_companions(f, *d, r) {
                        return self.defs(f, all, sure && !t.guessed, r);
                    }
                    // `attr_reader :name`으로 언어가 만들어 준 것.
                    if family == "ruby" && r.args.is_empty() && self.reads(self.main(d), &r.name) {
                        return Outcome::default();
                    }
                    // 자기 필드에 든 함수. 바깥에 이름이 같은 함수가 있어도 이것이 먼저다.
                    if let Some(o) = self.own_field(f, *d, r, depth) {
                        return o;
                    }
                    let inner = self.inner(*d, &r.name);
                    if !inner.is_empty() {
                        let (targets, one) = match family {
                            "ruby" => (inner.iter().map(|d| self.makes_real(*d)).collect(), true),
                            _ => self.select(f, inner, r, false),
                        };
                        return Outcome {
                            targets,
                            certain: one && !t.guessed,
                            ..Outcome::default()
                        };
                    }
                }
            }
        }
        if family == "ruby" {
            // `self.new`에서 앞을 뺀 것.
            if r.name == "new" && r.from.is_some_and(|x| self.def((f, x)).on_type) {
                let me = self.myself(f, r.place);
                if !me.ours.is_empty() {
                    return Outcome {
                        certain: !me.guessed,
                        targets: me.ours.into_iter().collect(),
                        ..Outcome::default()
                    };
                }
            }
            // `describe "x" do include M … end`. 안쪽 블록의 것이 먼저다.
            let mut mixed: Vec<(usize, &Ref)> = self.files[f]
                .facts
                .refs
                .iter()
                .filter(|x| x.kind == RefKind::Extends)
                .filter_map(|x| Some((x.block?, x)))
                .filter(|((a, b), _)| (*a..*b).contains(&r.at))
                .map(|((a, _), x)| (a, x))
                .collect();
            mixed.sort_by_key(|(a, x)| (std::cmp::Reverse(*a), std::cmp::Reverse(x.line)));
            for (_, x) in mixed {
                let t = self.extended(f, x);
                for d in &t.ours {
                    if let Some((all, sure)) = self.callable(f, *d, r, None) {
                        let mut o = self.defs(f, all, sure && !t.guessed, r);
                        o.recv = t.clone();
                        return o;
                    }
                }
            }
        }
        let found = self.named(f, r.place, &r.name);
        // C++의 `new T()`는 이름이 같은 함수가 있어도 타입을 만든다.
        let made = r.made && self.files[f].lang.name == "cpp";
        let found = if made {
            found
        } else {
            self.callables(f, found)
        };
        // C++은 인자의 타입을 적은 이름공간에서도 함수를 찾는다.
        let found = match found {
            Found::Nothing if self.files[f].lang.name == "cpp" && depth < MAX_DEPTH => {
                let all = self.beside(f, r, depth);
                match all.is_empty() {
                    true => Found::Nothing,
                    false => Found::Defs(all, true),
                }
            }
            found => found,
        };
        match found {
            Found::Nothing => {}
            Found::Vague => return Outcome::default(),
            Found::Defs(all, sure) => {
                let (all, one) = self.added_to_self(f, r, all, depth);
                return self.call_found(
                    f,
                    Found::Defs(all, sure && one),
                    r,
                    depth,
                    &Seen::default(),
                );
            }
            found => {
                let var = matches!(found, Found::Var(..) | Found::Value(..));
                let o = self.call_found(f, found.clone(), r, depth, &Seen::default());
                if var && o.targets.is_empty() && depth <= MAX_DEPTH {
                    let t = self.known(found, depth + 1);
                    return self.call_value(f, &t, r).unwrap_or(o);
                }
                return o;
            }
        }
        if is_builtin(family, &r.name) {
            return Outcome {
                foreign: true,
                ..Outcome::default()
            };
        }
        // 다른 파일에서 이름만으로 부를 수 있는 것만 본다. Rust는 매크로뿐이다.
        // 메서드를 이름만으로 부를 수 있는 것은 타입 안이나 `this`가 정해진 람다 안이다.
        let mut around = self.outward(f, r.place).into_iter();
        let inside = r.implicit.is_some()
            || family == "ruby"
            || around.any(|(g, p)| self.files[g].facts.places[p].own.is_some());
        let own_methods = calls_own_methods(family) && inside;
        // Ruby의 블록 안에 적은 메서드(`RSpec.configure do … def capture … end`)는 섞은 곳에서 부른다. 저장소에 하나뿐이면 그것일 때가 많다.
        if family == "ruby" {
            let all = self.by_name.get(&(family, canon(family, &r.name)));
            if let Some([d]) = all.map(Vec::as_slice)
                && self.def(*d).nested
                && !self.def(*d).kind.holds_methods()
            {
                return Outcome {
                    targets: vec![*d],
                    ..Outcome::default()
                };
            }
        }
        self.guess(f, r, |d, inner| {
            !(d.nested || inner && d.kind.holds_methods())
                && match d.kind {
                    DefKind::Macro => true,
                    _ if family == "rust" => false,
                    DefKind::Method => own_methods,
                    DefKind::Type | DefKind::Interface => false,
                    k if k.holds_methods() => {
                        self.files[f].lang.name != "c" && self.files[f].lang.name != "objc"
                    }
                    _ => true,
                }
        })
    }

    /// C++의 `A() : b(1) {}`에서 필드 b에 만드는 우리 타입. 포인터와 참조는 만들지 않는다.
    fn field_made(&self, f: usize, r: &Ref) -> Option<Types> {
        if self.files[f].lang.name != "cpp" {
            return None;
        }
        let (g, i, sure) = self.own_place(f, r.place, &r.name)?;
        let x = &self.files[g].facts.fields[i];
        let plain = !x.written.is_empty() && !x.written.ends_with(['*', '&']);
        let mut t =
            Some(self.field_type(g, i, 1)).filter(|t| plain && !t.unknown && !t.ours.is_empty())?;
        // 필드와 이름이 같은 타입을 만드는 것일 수도 있다.
        let ty = |d: &DefId| self.def(*d).kind.holds_methods();
        if matches!(self.named(f, r.place, &r.name), Found::Defs(all, _) if all.iter().any(ty)) {
            return None;
        }
        t.guessed |= !sure;
        Some(t)
    }

    /// C++의 `T(1)`에서 T가 감싼 템플릿의 형 매개변수인가. 무엇을 만드는지는 부르는 쪽이 정한다.
    fn is_generic(&self, f: usize, r: &Ref) -> bool {
        self.files[f].lang.name == "cpp"
            && (r
                .from
                .is_some_and(|d| self.def((f, d)).generics.contains(&r.name))
                || self.type_param(f, r.place, &r.name).is_some())
    }

    /// 부른 이름이 자기나 상속한 타입의 이름인가.
    fn is_base(&self, f: usize, r: &Ref) -> bool {
        let me = self.myself(f, r.place).ours;
        me.iter().any(|d| {
            let line = self.line(self.main(d));
            self.def(*d).name == r.name || line.iter().any(|(u, _)| self.def(*u).name == r.name)
        })
    }

    /// 앞에 아무것도 없이 적은 이름이 뜻하는 자기 필드.
    fn own_place(&self, f: usize, place: usize, name: &str) -> Option<(usize, usize, bool)> {
        let me = self.myself(f, place);
        let mut all = me.ours.iter().map(|d| Owner::Type(self.main(d)));
        let (g, i, sure) = all.find_map(|o| self.field_at(&o, name))?;
        Some((g, i, sure && !me.guessed))
    }

    /// 앞에 아무것도 없이 부른 확장 함수는 `this`에 부른 것이다. 이름이 같은 것 가운데 `this`의 타입에 덧붙인 것만 남긴다.
    fn added_to_self(
        &self,
        f: usize,
        r: &Ref,
        all: Vec<DefId>,
        depth: usize,
    ) -> (Vec<DefId>, bool) {
        let ext = |d: &DefId| self.def(*d).ext.as_deref().filter(|e| e.len() > 1);
        if all.len() < 2
            || self.files[f].lang.name != "kotlin"
            || !all.iter().any(|d| ext(d).is_some())
        {
            return (all, true);
        }
        let implicit = r
            .implicit
            .iter()
            .map(|e| self.eval(f, r.place, e, depth + 1));
        let outer = self
            .outward(f, r.place)
            .into_iter()
            .map(|(g, p)| self.myself(g, p));
        let mut maybe: BTreeSet<DefId> = all.iter().copied().filter(|d| ext(d).is_none()).collect();
        for t in implicit.chain(outer) {
            let fits = |d: &DefId| {
                ext(d).and_then(|e| {
                    self.fits(
                        self.family(f),
                        &self.type_named(d.0, self.def(*d).place, e),
                        &t,
                    )
                })
            };
            let fit: Vec<DefId> = all
                .iter()
                .copied()
                .filter(|d| fits(d) == Some(true))
                .collect();
            if !fit.is_empty() {
                return (fit, true);
            }
            maybe.extend(all.iter().filter(|d| ext(d).is_some() && fits(d).is_none()));
        }
        if maybe.is_empty() {
            return (all, false);
        }
        let plain = maybe.iter().all(|d| ext(d).is_none());
        (maybe.into_iter().collect(), plain)
    }

    /// 앞에 붙은 것이 `super`인가.
    fn is_super(&self, f: usize, e: &Expr) -> bool {
        match e {
            Expr::Path(p) => p == "super" && self.family(f) != "rust",
            Expr::Call(i) => {
                let r = &self.files[f].facts.refs[*i];
                r.name == "super" && r.recv.is_none() && self.family(f) == "python"
            }
            _ => false,
        }
    }

    /// `super.f()`는 찾는 차례에서 자기 다음에 처음 나오는 것이다.
    fn on_super(&self, f: usize, r: &Ref) -> Outcome {
        let me = self.myself(f, r.place);
        let mut out = Outcome {
            certain: true,
            ..Outcome::default()
        };
        let mut outside = false;
        for d in &me.ours {
            // 이 언어들의 `super`는 부모 클래스만 가리킨다. 프로토콜과 인터페이스에는 부를 몸통이 없다.
            let real = |u: &DefId| {
                !matches!(self.files[d.0].lang.name, "objc" | "swift" | "csharp")
                    || self.def(*u).kind != DefKind::Interface
            };
            let me = self.main(d);
            let line = if self.family(d.0) == "php" {
                // `parent::f()`는 섞은 것을 보지 않는다.
                let up = self.parents.get(&me).into_iter().flatten();
                let up = up.filter(|x| x.2 == How::Parent);
                let mut all = vec![(me, true)];
                for (u, s, _) in up {
                    all.extend(self.line(*u).iter().map(|(x, c)| (*x, *c && *s)));
                }
                Rc::new(all)
            } else {
                self.line(me)
            };
            let hit = line
                .iter()
                .skip_while(|(u, _)| *u != me)
                .skip(1)
                .filter(|(u, _)| real(u))
                .find_map(|(u, sure)| {
                    let all = self.members.get(&Owner::Type(*u))?;
                    let all = all.get(&canon(self.family(f), &r.name))?;
                    // 이 언어들은 더 위에서 상속한 오버로드도 함께 놓고 고른다.
                    if matches!(
                        self.files[d.0].lang.name,
                        "java" | "kotlin" | "csharp" | "swift"
                    ) && r.name != "init"
                        && let Some((all, s)) = self.callable(f, *u, r, None)
                    {
                        return Some((all, s && *sure));
                    }
                    Some((all.iter().map(|x| x.0).collect::<Vec<_>>(), *sure))
                });
            let Some((all, sure)) = hit else {
                outside = true;
                continue;
            };
            let (all, one) = self.select(f, all, r, false);
            out.certain &= sure && one;
            out.targets.extend(all);
        }
        out.certain &= !me.guessed && !out.targets.is_empty();
        out.foreign = out.targets.is_empty() && outside;
        out.recv = self.supers(f, r.place);
        out
    }

    /// 값에 붙은 메서드와 타입에 붙은 메서드가 이름을 함께 쓰는 언어에서, 타입에 부른 것인가.
    fn on_type(&self, f: usize, r: &Ref, t: &Types) -> bool {
        // 타입에 붙은 메서드 안의 `this`는 타입이다.
        match (&r.recv, r.from) {
            (Some(Expr::Path(p)), Some(d)) if p == "self" => self.def((f, d)).on_type,
            _ => t.itself,
        }
    }

    /// 앞에 붙은 것이 우리 것일 때만 본다.
    fn on_ours(&self, f: usize, r: &Ref, t: &Types, depth: usize) -> Outcome {
        // C++에서 형 인자를 모르면 원래 템플릿의 것이고, 거기에 없으면 특수화들의 것이다.
        if t.ours.len() > 1 && self.family(f) == "c" {
            let plain = |d: &&DefId| self.def(**d).only.is_empty();
            let first: BTreeSet<DefId> = t.ours.iter().filter(plain).copied().collect();
            if !first.is_empty() && first.len() < t.ours.len() {
                let first = Types {
                    ours: first,
                    ..t.clone()
                };
                let o = self.on_ours(f, r, &first, depth);
                if !o.targets.is_empty() {
                    return o;
                }
            }
        }
        let mut targets: Vec<DefId> = Vec::new();
        let (mut sure, mut alone) = (!t.guessed, true);
        let mut add = |d: Vec<DefId>, s: bool, me: &mut Vec<DefId>| {
            let (d, one) = self.select(f, d, r, t.itself);
            sure &= s;
            alone &= one || d.is_empty();
            me.extend(d);
        };
        for m in &t.modules {
            match self.dig(f, &[*m], std::slice::from_ref(&r.name), &mut HashSet::new()) {
                Found::Defs(d, s) => add(d, s, &mut targets),
                found @ Found::Module(_) if self.family(f) == "rust" => {
                    let o = self.call_found(f, found, r, depth + 1, &Seen::default());
                    add(o.targets, o.certain, &mut targets);
                }
                Found::Nothing | Found::Vague | Found::Module(_) => {
                    // 파일이 값 하나를 내놓는 언어는 그 값에서 찾는다.
                    if let Some(e) = self.export_all(*m).filter(|_| depth < MAX_DEPTH) {
                        let v = self.eval(*m, 0, e, depth + 1);
                        let o = self.on_ours(
                            f,
                            r,
                            &Types {
                                modules: BTreeSet::new(),
                                ..v
                            },
                            depth + 1,
                        );
                        add(o.targets, o.certain, &mut targets);
                    }
                }
                found => {
                    let o = self.call_found(f, found, r, depth + 1, &Seen::default());
                    add(o.targets, o.certain, &mut targets);
                }
            }
        }
        for s in &t.spaces {
            if let Found::Defs(mut d, s) = self.in_space(f, s, &r.name) {
                if r.made && d.iter().any(|d| self.def(*d).kind.holds_methods()) {
                    d.retain(|d| self.def(*d).kind.holds_methods());
                }
                add(d, s, &mut targets);
            }
        }
        let on_type = self.on_type(f, r, t);
        let mut fields: Vec<Outcome> = Vec::new();
        // Scala의 클래스와 동반 객체는 이름이 같다. 타입에 부르면 객체의 것이고 값에 부르면 클래스의 것이다.
        let companion = |x: &DefId| {
            self.files[x.0].lang.name != "scala"
                || self.def(*x).on_type == t.itself
                || !t.ours.iter().any(|y| {
                    self.def(*y).on_type == t.itself && self.def(*y).name == self.def(*x).name
                })
        };
        for x in t.ours.iter().filter(|x| companion(x)) {
            let kinds = matches!(self.family(x.0), "ruby" | "js" | "apple")
                || self.files[x.0].lang.name == "objc";
            let mut found = self
                .in_companions(f, *x, r)
                .filter(|_| t.itself)
                .or_else(|| {
                    let on = on_type && self.family(x.0) == "ruby";
                    on.then(|| self.on_class(self.main(x), &r.name)).flatten()
                });
            let settled = found.is_some();
            if !settled {
                found = self.callable(f, *x, r, kinds.then_some(on_type));
            }
            // Dart에서 타입에 붙은 것은 값으로 부르지 못한다.
            if self.files[x.0].lang.name == "dart"
                && !on_type
                && r.recv.is_some()
                && let Some((d, _)) = &found
                && d.iter().all(|d| self.def(*d).on_type)
            {
                continue;
            }
            // 클래스의 메서드와 그 객체의 메서드가 이름을 함께 쓰기도 한다.
            if let Some((d, s)) = found.as_mut().filter(|_| !settled)
                && (matches!(self.family(x.0), "ruby" | "js" | "apple")
                    || self.files[x.0].lang.name == "objc")
            {
                let kind: Vec<DefId> = d
                    .iter()
                    .copied()
                    .filter(|d| self.def(*d).on_type == on_type)
                    .collect();
                if !kind.is_empty() {
                    *d = kind;
                } else if self.family(x.0) == "ruby" && !(on_type && self.def(*x).bare) {
                    // 모듈의 메서드는 `extend self`로 모듈에서 바로 부른다.
                    *s = false;
                }
            }
            match found {
                Some((d, s)) => add(d, s, &mut targets),
                None => {
                    let inner = self.inner(*x, &r.name);
                    if t.itself && !inner.is_empty() {
                        add(inner, true, &mut targets);
                    } else if let Some(o) = self.in_field(f, *x, r, depth) {
                        fields.push(o);
                    }
                }
            }
        }
        // 필드에 넣은 것은 저마다 다른 함수다. 이름이 같은 것처럼 하나를 고르지 않는다.
        for o in fields {
            sure &= o.certain;
            targets.extend(o.targets);
        }
        let mut add = |d: Vec<DefId>, s: bool, me: &mut Vec<DefId>| {
            let (d, one) = self.select(f, d, r, t.itself);
            sure &= s;
            alone &= one || d.is_empty();
            me.extend(d);
        };
        // Lua에서 이어받은 쪽과 물려준 쪽에 같은 이름이 있으면 이어받은 쪽의 것이다.
        let mut hidden: BTreeSet<(usize, String)> = BTreeSet::new();
        if self.family(f) == "lua" && t.objects.len() > 1 && depth < MAX_DEPTH {
            for (g, k) in t
                .objects
                .iter()
                .filter(|(g, k)| self.in_object(*g, k, &r.name).is_some())
            {
                if let Some(i) = self.vars[*g].get(k.as_str()) {
                    let mut up = self.field_type(*g, *i, depth + 1).objects;
                    up.remove(&(*g, k.clone()));
                    hidden.extend(up);
                }
            }
        }
        for (g, k) in t.objects.iter().filter(|o| !hidden.contains(o)) {
            match self.in_object(*g, k, &r.name) {
                Some(Found::Defs(d, s)) => add(d, s, &mut targets),
                Some(found) => {
                    let o = self.call_found(f, found, r, depth + 1, &Seen::default());
                    add(o.targets, o.certain, &mut targets);
                }
                // Lua의 `setmetatable({}, { __index = Base })`처럼 다른 객체에서 이어받은 것.
                None => {
                    if let Some(i) = self.vars[*g].get(k.as_str()).filter(|_| depth < MAX_DEPTH) {
                        let mut v = self.field_type(*g, *i, depth + 1);
                        v.objects.remove(&(*g, k.clone()));
                        if v.has_ours() {
                            let o = self.on_ours(f, r, &v, depth + 1);
                            add(o.targets, o.certain, &mut targets);
                        }
                    }
                }
            }
        }
        let me = matches!(&r.recv, Some(Expr::Path(p)) if matches!(p.as_str(), "self" | "static" | "cls"));
        if targets.is_empty() && me && matches!(self.family(f), "php" | "ruby" | "python" | "js") {
            for x in &t.ours {
                for d in self.below(*x, &r.name) {
                    add(vec![d], true, &mut targets);
                }
            }
        }
        targets.sort_unstable();
        targets.dedup();
        // `<A as T>::f()`는 A가 T를 구현하며 적은 것이고, 없으면 T의 것이다.
        if let Some(by) = &r.by {
            let name = last_of(by.split('<').next().unwrap_or(by));
            targets.retain(|d| {
                let owner = self.owner_of(*d);
                self.def(*d).only == name || owner.is_some_and(|o| self.def(o).name == name)
            });
            if targets.is_empty() {
                for x in self.type_named(f, r.place, by).ours {
                    if let Some((d, s)) = self.member(x, &r.name) {
                        sure &= s;
                        targets.extend(d);
                    }
                }
            }
        }
        // Dart에서 여러 타입이 섞인 값의 타입은 그것들이 함께 물려받은 타입이다.
        if self.family(f) == "dart" && targets.len() > 1 && t.maybe == Maybe::No {
            let lines: Vec<_> = t.ours.iter().map(|d| self.line(*d)).collect();
            let shared = lines[0].iter().find_map(|(u, _)| {
                let all = lines.iter().all(|l| l.iter().any(|(x, _)| x == u));
                all.then(|| self.member(*u, &r.name)).flatten()
            });
            if let Some((d, s)) = shared {
                (targets, sure) = (d, sure && s);
            }
        }
        // 대상마다 따로 적은 타입이면 부르는 쪽과 같은 대상의 것이다.
        if self.family(f) == "rust" {
            targets = self.same_condition(f, r, targets);
        }
        Outcome {
            certain: sure && alone && !targets.is_empty(),
            kin: sure && !alone && !targets.is_empty(),
            targets,
            foreign: false,
            on_type: t.itself || !t.modules.is_empty() || r.explicit_self,
            recv: Types::default(),
        }
    }

    /// `x.f()`, `a::b::f()`.
    fn on(&self, f: usize, r: &Ref, t: Types, depth: usize) -> Outcome {
        let family = self.family(f);
        // `Arc<T>`의 `clone`, `Cow<T>`의 `into_owned`는 T의 것이 아니다.
        if t.shell.iter().any(|s| of_shell(s, &r.name)) {
            return Outcome {
                foreign: true,
                recv: t,
                ..Outcome::default()
            };
        }
        // 멤버가 이 인자를 받지 못하면 이름이 같은 확장 함수를 부른다.
        if matches!(self.files[f].lang.name, "kotlin" | "csharp" | "scala")
            && !t.ours.is_empty()
            && let Some((all, _)) = t.ours.iter().find_map(|d| self.member(*d, &r.name))
            && !all.iter().any(|d| self.applies(f, *d, r))
        {
            let (d, sure) = self.added(f, r, &t);
            if !d.is_empty() {
                return Outcome {
                    targets: d,
                    certain: sure,
                    recv: t,
                    ..Outcome::default()
                };
            }
        }
        // C++의 `p->f()`와 `(*p).f()`는 p가 포인터가 아니면 그 클래스의 연산자가 내놓은 것에 부른다.
        // 포인터인지 모르면 그 클래스에 없는 이름일 때만 그렇다.
        let star = match &r.recv {
            Some(Expr::Field(x, op)) if op == "*" => Some((&**x, "operator*")),
            Some(x) if r.arrow => Some((x, "operator->")),
            _ => None,
        };
        let through = star
            .filter(|_| self.files[f].lang.name == "cpp" && depth < MAX_DEPTH)
            .and_then(|(x, op)| Some((self.pointed(&t, op, depth + 1)?, self.points(f, x, 0))));
        if let Some((to, Some(false))) = &through {
            let mut o = self.on_ours(f, r, to, depth);
            if !o.targets.is_empty() {
                o.recv = to.clone();
                return o;
            }
        }
        let mut o = self.on_ours(f, r, &t, depth);
        // 받은 것 가운데 하나만 이 이름을 가졌을 때만 그것이다. 모든 값에 있는 이름으로는 가리지 못한다.
        // 덧붙인 함수에도 있는 이름이면 받은 것을 감싼 밖의 타입에 부른 것일 수 있다.
        if t.maybe != Maybe::No && !o.targets.is_empty() {
            let same = self.by_name.get(&(family, canon(family, &r.name)));
            let added = |d: &DefId| self.def(*d).ext.is_some();
            let common = matches!(r.name.as_str(), "toString" | "noSuchMethod")
                || t.maybe == Maybe::Given && is_builtin(family, &r.name);
            if common || same.is_some_and(|all| all.iter().any(added)) {
                o = Outcome::default();
            }
            o.certain &= o.targets.len() == 1 && t.maybe == Maybe::Told;
            // 물려받은 쪽과 물려준 쪽을 함께 받았으면 물려준 쪽의 것으로 본다.
            if o.targets.len() > 1 {
                let up = |a: &DefId, b: &DefId| {
                    let (a, b) = (self.owner_of(*a), self.owner_of(*b));
                    (a.zip(b)).is_some_and(|(a, b)| {
                        a != b && self.line(b).iter().any(|(u, _)| *u == self.main(&a))
                    })
                };
                let all = std::mem::take(&mut o.targets);
                let top = |a: &&DefId| all.iter().all(|b| *a == b || up(a, b));
                o.targets.extend(all.iter().find(top));
            }
        }
        if o.targets.is_empty()
            && let Some((to, None)) = &through
        {
            o = self.on_ours(f, r, to, depth);
            if !o.targets.is_empty() {
                o.recv = to.clone();
                return o;
            }
        }
        // 밖의 타입이 감싼 것(`Option<T>`)의 메서드는 안의 것이 아니다. 안의 것에 바로 닿는 것만 본다.
        if o.targets.is_empty()
            && let Some(inner) = &t.inner
        {
            if family == "c" && r.arrow || t.names.contains("Guard") {
                // `p->f()`, `m.lock().f()`
                o = self.on_ours(f, r, inner, depth);
            } else if family == "rust"
                && !is_builtin(family, &r.name)
                && !keeps_type(&r.name)
                && !t.names.iter().any(|n| closed(n))
            {
                // 모르는 껍질(`State<T>`)은 안의 것에 닿게 만들었을 수도 있다.
                o = self.on_ours(f, r, inner, depth);
                o.certain = false;
                o.kin = false;
            }
        }
        // Rust의 `Deref`를 구현한 타입에는 가리키는 것의 메서드도 부른다.
        if o.targets.is_empty()
            && family == "rust"
            && depth < MAX_DEPTH
            && let Some(to) = self.dereffed(&t)
        {
            o = self.on(f, r, to, depth + 1);
            if !o.targets.is_empty() {
                return o;
            }
        }
        if o.targets.is_empty() {
            let (d, sure) = self.added(f, r, &t);
            if !d.is_empty() {
                o = Outcome {
                    targets: d,
                    certain: sure && t.maybe != Maybe::Given,
                    ..Outcome::default()
                };
            }
        }
        if o.targets.is_empty() {
            let known = t.has_ours() || t.foreign;
            if known && !t.unknown || is_builtin(family, &r.name) {
                o.foreign = !t.has_ours() && !t.unknown;
            } else {
                o = self.guess(f, r, |d, _| d.kind == DefKind::Method);
            }
        }
        // `#[macro_export]`를 붙인 매크로는 어디에 적었든 `crate::이름!`으로 부른다.
        if r.bang && o.targets.is_empty() {
            let plain = Ref {
                recv: None,
                local: None,
                ..r.clone()
            };
            o = self.guess(f, &plain, |d, _| d.kind == DefKind::Macro);
        }
        o.recv = t;
        o
    }

    /// 남의 타입에 덧붙인 함수 가운데 이 파일에서 보이고 앞에 붙은 것에 맞는 것.
    fn added(&self, f: usize, r: &Ref, t: &Types) -> (Vec<DefId>, bool) {
        let family = self.family(f);
        // Solidity의 `using L for T`. 상속한 계약에 적은 것도 쓴다.
        if family == "solidity" {
            let line: Vec<DefId> = self
                .myself(f, r.place)
                .ours
                .iter()
                .flat_map(|d| self.line(*d).iter().map(|x| x.0).collect::<Vec<_>>())
                .collect();
            let files: BTreeSet<usize> = line.iter().map(|d| d.0).chain([f]).collect();
            let mut hits = Vec::new();
            let far = self.global_libs.iter().filter(|(g, _)| !files.contains(g));
            let near = files
                .iter()
                .flat_map(|g| (0..self.files[*g].facts.libs.len()).map(move |i| (*g, i)));
            for (g, i) in near.chain(far.copied()).collect::<Vec<_>>() {
                {
                    let (place, lib, ty, global) = &self.files[g].facts.libs[i];
                    let own = &self.files[g].facts.places[*place].own;
                    let mine = own
                        .as_ref()
                        .is_none_or(|o| matches!(o, Own::Def(d) if line.contains(&(g, *d))));
                    let to = self.type_named(g, *place, ty);
                    // 어디서나 보이는 것은 타입이 꼭 맞을 때만이다.
                    let mine =
                        mine && (!global || g == f || self.fits(family, &to, t) == Some(true));
                    if mine && (ty.is_empty() || self.fits(family, &to, t) != Some(false)) {
                        let l = self.type_named(g, *place, lib);
                        // `using { f, L.g } for T`는 짚은 함수만 붙인다.
                        if l.ours.is_empty() {
                            let (of, name) = lib.rsplit_once('.').unwrap_or(("", lib));
                            if name != r.name {
                                continue;
                            }
                            if of.is_empty() {
                                if let Found::Defs(d, _) = self.named(g, *place, name) {
                                    hits.extend(d);
                                }
                                continue;
                            }
                            let of = self.type_named(g, *place, of).ours;
                            hits.extend(
                                of.iter()
                                    .filter_map(|l| self.member(*l, name))
                                    .flat_map(|(d, _)| d),
                            );
                            continue;
                        }
                        hits.extend(
                            l.ours
                                .iter()
                                .filter_map(|l| self.member(*l, &r.name))
                                .flat_map(|(d, _)| d),
                        );
                    }
                }
            }
            hits.sort_unstable();
            hits.dedup();
            // 앞에 붙은 것을 첫 매개변수로 받지 못하는 오버로드를 뺀다.
            let first = |d: &DefId| {
                let def = self.def(*d);
                let ty = self.files[d.0].facts.slots[*def.params.first()?]
                    .ty
                    .as_ref()?;
                self.fits(family, &self.type_named(d.0, def.inside, ty), t)
            };
            if hits.iter().any(|d| first(d) != Some(false)) {
                hits.retain(|d| first(d) != Some(false));
            }
            let (hits, one) = self.select_as(f, hits, r, false, true);
            return (
                hits,
                one && (!t.unknown || t.has_ours() || !t.names.is_empty()),
            );
        }
        // Kotlin에서 밖의 확장 함수를 짚어 들여왔으면(`import kotlin.concurrent.withLock`) 그것이다.
        // 우리 타입에 부른 것이면 이 파일에 적은 것이 맞을 때가 있다.
        if self.files[f].lang.name == "kotlin"
            && t.ours.is_empty()
            && matches!(self.bound[f].get(r.name.as_str()), Some(None))
        {
            return (Vec::new(), true);
        }
        // Ruby에서는 표준 클래스를 다시 열어 메서드를 덧붙인다.
        if family == "ruby" && t.ours.is_empty() && !t.unknown {
            let names = t.names.iter().flat_map(|n| {
                let up = stands_for("ruby", n).iter().copied();
                std::iter::once(n.as_str())
                    .chain(up)
                    .chain(["Object", "Kernel"])
            });
            let opened = names.flat_map(|n| self.by_name.get(&("ruby", canon("ruby", n))));
            let hit = opened
                .flatten()
                .filter(|d| self.def(**d).kind.holds_methods() && !self.within_type(**d))
                .find_map(|d| self.member(*d, &r.name));
            if let Some((d, _)) = hit {
                let (d, one) = self.select(f, d, r, false);
                return (d, one && !t.guessed);
            }
        }
        let all = self
            .by_name
            .get(&(family, canon(family, &r.name)))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let (mut fit, mut maybe) = (Vec::new(), Vec::new());
        // 어떤 타입에나 붙는 것(`implicit class X[T](v: T)`)은 앞에 붙은 것에 같은 이름의 메서드가 없을 때만 불린다.
        let mut loose = false;
        let shift = |d: &DefId| {
            usize::from(self.files[f].lang.name == "csharp" && !self.def(*d).takes_self)
        };
        for d in all.iter().copied().filter(|d| {
            self.def(*d).ext.is_some()
                && (family == "rust" || self.takes(d, r.args.len() + shift(d)))
                // Kotlin과 Swift에서 파일에 적은 `private`은 그 파일에서만 보인다.
                && !(self.def(*d).private && d.0 != f && matches!(family, "jvm" | "apple"))
                && self.sees(f, r, *d)
        }) {
            let def = self.def(d);
            let ext = def.ext.as_deref().unwrap_or("");
            let fits = if family == "rust" {
                self.implements(d, t)
            } else if ext.is_empty()
                || self
                    .owner_of(d)
                    .is_some_and(|o| self.def(o).generics.iter().any(|g| g == ext))
                // C#의 `extension<T>(T x)`는 형 매개변수를 메서드에 적지 않는다.
                || family == "csharp" && ext.len() == 1
            {
                loose |= t.foreign && !t.has_ours() && is_builtin(family, &r.name);
                Some(true)
            } else if let Some(i) = def.generics.iter().position(|g| g == ext) {
                // `fun <T : Shape> T.draw()`는 Shape에 붙는다. 조건이 없으면 어떤 타입에나 붙는다.
                let mut bound = def.bounds.get(i);
                // `<T : Shape, U : T>`의 U는 T의 조건을 따른다.
                for _ in 0..4 {
                    let on = bound.and_then(|b| def.generics.iter().position(|g| g == b));
                    bound = on.map_or(bound, |i| def.bounds.get(i));
                }
                match bound.filter(|b| !b.is_empty()) {
                    Some(b) => self.fits(family, &self.type_named(d.0, def.place, b), t),
                    None => {
                        loose |= t.foreign && !t.has_ours() && is_builtin(family, &r.name);
                        Some(true)
                    }
                }
            } else {
                let mut to = self.type_named(d.0, def.place, ext);
                // 원소가 형 매개변수면 무엇이든 될 수 있다.
                let owner = self.owner_of(d).map(|o| &self.def(o).generics);
                let mut free = def.generics.iter().chain(owner.into_iter().flatten());
                let words = |c: char| !c.is_alphanumeric() && c != '_';
                if free.any(|g| ext.split(words).any(|w| w == g)) {
                    to.inner = None;
                }
                self.fits(family, &to, t)
            };
            // Rust에서 모든 타입에 붙인 것보다 표준의 것이 먼저다.
            loose |= family == "rust" && !t.has_ours() && is_builtin(family, &r.name);
            // 목록에 원래 있는 메서드가 덧붙인 것보다 먼저다.
            // `List`에 딱 맞춰 붙인 것은 원래 있는 것과 받는 것이 다르다.
            let over = || {
                let to = self.type_named(d.0, def.place, ext);
                family == "csharp" && !t.has_ours() && to.names.is_disjoint(&t.names)
            };
            loose |= is_builtin(family, &r.name) && (t.names.contains("[]") || over());
            match fits {
                Some(true) => fit.push(d),
                None => maybe.push(d),
                Some(false) => {}
            }
        }
        if fit.len() > 1 && matches!(family, "jvm" | "csharp" | "dart" | "apple") {
            fit = self.closest(fit, t);
        }
        // Dart에서 더 좁은 것이 없는 확장들은 어느 것인지 가리지 않는다.
        if self.files[f].lang.name == "dart"
            && fit.iter().any(|d| {
                let (a, b) = (self.def(*d), self.def(fit[0]));
                (d.0, a.place) != (fit[0].0, b.place)
            })
        {
            return (fit, false);
        }
        if !fit.is_empty() {
            return match self.pick(f, fit) {
                Found::Defs(d, sure) => {
                    let (d, one) = self.select(f, d, r, false);
                    let d = if family == "rust" {
                        self.written_for(d, t)
                    } else {
                        d
                    };
                    // 앞에 붙은 것을 모르면 그것에 같은 이름의 메서드가 있는지도 모른다.
                    let known = !t.unknown || t.has_ours() || !t.names.is_empty();
                    (d, sure && one && known && !t.guessed && !loose)
                }
                _ => (Vec::new(), false),
            };
        }
        // 맞는지 알 수 없으면 하나뿐이거나 한곳에 적은 오버로드일 때만 추정으로 잇는다.
        let place = |d: &DefId| (d.0, self.def(*d).place);
        let one = maybe.iter().all(|d| place(d) == place(&maybe[0]));
        // 밖의 꾸러미의 함수가 돌려준 것(`check(x).parse()`)은 표준 타입이 아니라서 표준 이름이라도 덧붙인 것일 수 있다.
        let far = matches!(&r.recv, Some(Expr::Call(i)) if {
            let from = &self.files[f].facts.refs[*i];
            from.recv.is_none()
                && !is_builtin(family, &from.name)
                && !self.by_name.contains_key(&(family, canon(family, &from.name)))
        });
        if one && !maybe.is_empty() && (far || !is_builtin(family, &r.name)) {
            let maybe = match maybe.len() {
                1 => maybe,
                _ => self.select(f, maybe, r, false).0,
            };
            (maybe, false)
        } else {
            (Vec::new(), false)
        }
    }

    /// 받는 것이 같은 확장 함수들 가운데 앞에 붙은 것 `t`에 더 가까운 타입에 붙인 것들.
    /// `List`에 부르면 `Iterable`보다 `List`에 붙인 것이다.
    fn closest(&self, all: Vec<DefId>, t: &Types) -> Vec<DefId> {
        let dart = (all.first()).is_some_and(|d| self.files[d.0].lang.name == "dart");
        let far = |d: &DefId| -> usize {
            let def = self.def(*d);
            let ext = def.ext.as_deref().unwrap_or("");
            if def.generics.iter().any(|g| g == ext) {
                return usize::MAX;
            }
            let to = self.type_named(d.0, def.place, ext);
            // Dart의 `int`는 `num`보다 `int`에 붙인 것이 먼저다. 셈한 값은 어느 수인지 모른다.
            if dart && t.ours.is_empty() && to.names.is_disjoint(&t.names) {
                let num = |t: &Types| t.names.iter().any(|n| prim(n) == Some(Prim::Num));
                let up = t.names.iter().flat_map(|n| stands_for("dart", n));
                let at = up.enumerate().find(|(_, n)| to.names.contains(**n));
                return match at {
                    Some((i, _)) => i + 1,
                    None if t.names.contains("#n") && num(&to) => 0,
                    None => usize::MAX - 1,
                };
            }
            let near = t.ours.iter().filter_map(|o| {
                let line = self.line(*o);
                line.iter().position(|(u, _)| to.ours.contains(u))
            });
            // `[A]`와 `Array<A>`, `<A>[]`와 `List<A>`는 같은 타입을 적은 것이다.
            let list = t.names.contains("[]")
                && to
                    .names
                    .iter()
                    .any(|n| matches!(n.as_str(), "Array" | "List"));
            let same = list || !to.names.is_disjoint(&t.names);
            near.min().unwrap_or(if same { 0 } else { usize::MAX - 1 })
        };
        let takes = |d: &DefId| -> Vec<String> {
            let def = self.def(*d);
            let slots = &self.files[d.0].facts.slots;
            let own = usize::from(self.files[d.0].lang.name == "csharp" && !def.takes_self);
            let ty = |p: &usize| slots[*p].ty.as_deref().unwrap_or("");
            (def.params.iter().skip(own).map(ty))
                .map(|t| match def.generics.iter().any(|g| g == t) {
                    true => String::new(),
                    false => last_of(t).to_owned(),
                })
                .collect()
        };
        let known: Vec<(usize, Vec<String>)> = all.iter().map(|d| (far(d), takes(d))).collect();
        // Dart는 받는 것이 달라도 더 좁은 타입에 붙인 것 하나를 고른다.
        let hidden =
            |x: &(usize, Vec<String>)| (known.iter()).any(|y| y.0 < x.0 && (dart || y.1 == x.1));
        (all.iter().zip(&known))
            .filter(|(_, x)| !hidden(x))
            .map(|(d, _)| *d)
            .collect()
    }

    /// Rust의 트레이트에 선언한 메서드 `all`을 밖의 타입 `t`에 구현하며 적은 것(`impl T for Vec<A>`)으로 바꾼다. 없으면 어떤 타입에나 구현한 것(`impl<I> T for I`)이고, 그것도 없으면 그대로다.
    fn written_for(&self, all: Vec<DefId>, t: &Types) -> Vec<DefId> {
        let [d] = all[..] else { return all };
        let Some(of) = self.owner_of(d).filter(|_| t.ours.is_empty()) else {
            return all;
        };
        let name = &self.def(d).name;
        let same = self.by_name.get(&("rust", canon("rust", name)));
        let (mut exact, mut any) = (Vec::new(), Vec::new());
        for x in same.into_iter().flatten().copied() {
            let def = self.def(x);
            let Some(Own::Name(on)) = &self.files[x.0].facts.places[def.place].own else {
                continue;
            };
            if def.only != self.def(of).name {
                continue;
            }
            // `impl T for &A`는 A의 것으로 넘기는 구현이라 모든 타입에 붙인 것이 아니다.
            let refers = self.files[x.0].facts.places[def.place].only == "&";
            let on = last_of(on.split('<').next().unwrap_or(on));
            if t.names.contains(on) {
                exact.push((x, refers));
            } else if !refers && on.len() == 1 && on.starts_with(char::is_uppercase) {
                any.push(x);
            }
        }
        // 값에 구현한 것이 참조에 구현한 것보다 먼저다. 배열과 조각은 적은 것만으로 가려지지 않는다.
        let list = t.names.contains("[]");
        let plain: Vec<DefId> = (exact.iter().filter(|x| !x.1 && !list))
            .map(|x| x.0)
            .collect();
        match (&plain[..], &exact[..]) {
            ([one], _) | ([], [(one, _)]) => vec![*one],
            ([], []) if self.def(d).bare && any.len() == 1 => any,
            _ => all,
        }
    }

    /// 덧붙인 타입 `to`에 앞에 붙은 것이 맞는가. 알 수 없으면 `None`.
    fn fits(&self, family: &str, to: &Types, t: &Types) -> Option<bool> {
        let mains: BTreeSet<DefId> = to.ours.iter().map(|d| self.main(d)).collect();
        if !t.ours.is_empty() {
            let mut lines = t.ours.iter().map(|d| self.line(*d));
            if !mains.is_empty() {
                return Some(lines.any(|l| l.iter().any(|(u, _)| mains.contains(u))))
                    .filter(|x| *x || !t.unknown);
            }
            let outside = lines.any(|l| {
                l.iter().any(|(u, _)| {
                    self.outside
                        .get(u)
                        .is_some_and(|o| !o.is_disjoint(&to.names))
                })
            });
            if outside {
                return Some(true);
            }
            return to.names.iter().all(|n| prim(n).is_some()).then_some(false);
        }
        if t.unknown || t.names.is_empty() {
            return None;
        }
        if !mains.is_empty() {
            return Some(false);
        }
        let class = |n: &String| prim(n);
        // `List<A>`에 붙인 것을 `List<B>`에 부르지 못한다.
        let solid = |a: &Types| {
            a.has_ours() || a.inner.is_some() || a.names.iter().any(|n| prim(n).is_some())
        };
        // `Iterable<num>`에 붙인 것은 `List<int>`에도 부른다.
        let near = |a: &Types, b: &Types| {
            let kinds = |t: &Types| t.names.iter().filter_map(|n| prim(n)).collect::<Vec<_>>();
            let b = kinds(b);
            kinds(a).iter().any(|p| b.contains(p))
        };
        if let (Some(a), Some(b)) = (&to.inner, &t.inner)
            && matches!(family, "csharp" | "dart" | "jvm")
            && solid(a)
            && !near(a, b)
            && (b.has_ours() || !b.unknown && !b.names.is_empty())
            && self.fits(family, a, b) == Some(false)
        {
            return Some(false);
        }
        let same = to.names.iter().any(|a| {
            t.names
                .iter()
                .any(|b| a == b || class(a).is_some() && class(a) == class(b) && b.starts_with('#'))
        });
        let list = (t.names.iter())
            .flat_map(|n| stands_for(family, n))
            .any(|n| to.names.contains(*n));
        // C#의 `DbConnection`은 이름대로 `IDbConnection`을 구현한 것이다.
        let role = family == "csharp"
            && to.names.iter().any(|a| {
                let of = a
                    .strip_prefix('I')
                    .filter(|r| r.starts_with(char::is_uppercase));
                of.is_some_and(|r| t.names.iter().any(|b| b.ends_with(r)))
            });
        if same || list || role {
            return Some(true);
        }
        // 글자나 수처럼 더 나뉘지 않는 타입이면 이름이 다르면 다른 것이다.
        to.names
            .iter()
            .chain(&t.names)
            .any(|n| prim(n).is_some())
            .then_some(false)
    }

    /// Rust 트레이트의 메서드를 이 값에 부를 수 있는가.
    fn implements(&self, d: DefId, t: &Types) -> Option<bool> {
        let place = self.def(d).place;
        let owner = self.owners(d.0, place).into_iter().find_map(|(o, _)| {
            if let Owner::Type(t) = o {
                Some(t)
            } else {
                None
            }
        })?;
        let to = self.implemented.get(&owner);
        if to.is_some_and(|x| x.contains("*")) {
            // 표준 타입이 제 것으로 가진 메서드(`Option::map`)가 먼저다.
            let std = !t.has_ours() && is_builtin("rust", &self.def(d).name);
            return match std {
                true if t.unknown || t.names.is_empty() => None,
                std => Some(!std),
            };
        }
        if t.unknown || !t.has_ours() && t.names.is_empty() {
            return None;
        }
        let same = |a: &String, b: &String| {
            a == b
                || matches!((prim(a), prim(b)), (Some(x), Some(y)) if x == y && (b.starts_with('#') || x == Prim::Str))
        };
        Some(to.is_some_and(|x| x.iter().any(|a| t.names.iter().any(|b| same(a, b)))))
    }

    /// 부르는 자리에서 `d`를 적은 Rust 트레이트가 보이는가.
    fn knows(&self, f: usize, r: &Ref, d: DefId) -> bool {
        let def = self.def(d);
        if def.only.is_empty() {
            return true;
        }
        let here = self.type_named(f, r.place, &def.only).ours;
        if here.is_empty() {
            return self.bound[f].contains_key(def.only.as_str());
        }
        let there = self.type_named(d.0, def.place, &def.only).ours;
        there.is_empty() || !here.is_disjoint(&there)
    }

    /// 이 파일에서 덧붙인 함수 `d`가 보이는가. Dart에서 나눠 적은 파일은 본 파일이 들여온 것도 본다.
    fn sees(&self, f: usize, r: &Ref, d: DefId) -> bool {
        self.sees_in(f, r, d)
            || self.files[f].lang.name == "dart"
                && (self.open[f].iter())
                    .filter(|o| o.file != f && self.one_library(f, o.file))
                    .any(|o| self.sees_in(o.file, r, d))
    }

    fn sees_in(&self, f: usize, r: &Ref, d: DefId) -> bool {
        let def = self.def(d);
        let lang = self.files[d.0].lang;
        // 클래스 안에 적은 Kotlin 확장 함수는 그 안에서만 보인다. 이름을 짚어 들여오면 보인다.
        let inside = lang.name == "kotlin" && def.kind == DefKind::Method;
        if d.0 == f && !inside {
            return true;
        }
        if let Some(Some(b)) = self.bound[f].get(r.name.as_str())
            && let Found::Defs(all, _) = self.binding(f, b, &mut HashSet::new())
            && all.contains(&d)
        {
            return true;
        }
        if inside {
            let mine: Vec<DefId> = self
                .outward(f, r.place)
                .into_iter()
                .flat_map(|(g, p)| self.myself(g, p).ours)
                .collect();
            let owners = self.owners(d.0, def.place);
            let holds = |u: &DefId| owners.iter().any(|(o, _)| *o == Owner::Type(self.main(u)));
            // 동반 객체에 적은 것은 그 클래스 안에서 보인다.
            return mine.iter().any(|m| {
                let line = self.line(*m);
                line.iter()
                    .any(|(u, _)| holds(u) || self.companions(*u).iter().any(holds))
            });
        }
        if self.open[f].iter().any(|o| o.file == d.0)
            || self.seen_too.get(&f).is_some_and(|s| s.contains(&d.0))
        {
            return true;
        }
        // Dart는 앞이름을 붙여 들여와도(`as p`) 덧붙인 함수는 그대로 보인다.
        if lang.name == "dart"
            && self.bound[f]
                .values()
                .flatten()
                .any(|b| b.files.contains(&d.0) && b.rest.is_empty())
        {
            return true;
        }
        // 담은 것(트레이트, 확장 묶음)을 들여왔다.
        let owners = self.owners(d.0, def.place);
        // Rust의 `use a::prelude::*`는 그 파일이 다시 내놓은 트레이트도, Dart의 `import`는 골라 내보낸(`export … show E`) 확장도 들여온다.
        if matches!(lang.name, "rust" | "dart")
            && owners.iter().any(|(o, _)| {
                let Owner::Type(t) = o else { return false };
                let name = &self.def(*t).name;
                let is = |found| matches!(found, Found::Defs(all, _) if all.iter().any(|x| self.main(x) == *t));
                // 이름을 바꿔 내놓은 것(`pub use a::T as _;`)도 들어온다.
                let gives = |g: usize, b: &Option<Binding>| {
                    (b.as_ref().filter(|b| b.public))
                        .is_some_and(|b| is(self.binding(g, b, &mut HashSet::new())))
                };
                self.open[f].iter().any(|o| {
                    is(self.top(o.file, name, f, &mut HashSet::new()))
                        || self.bound[o.file].values().any(|b| gives(o.file, b))
                }) || self.open_types[f].iter().any(|(to, rest)| {
                        let ns = rest.join(".");
                        let again = to.iter().any(|g| {
                            let all = self.bound_spaces[*g].iter();
                            all.filter(|((n, _), _)| *n == ns).any(|(_, b)| gives(*g, b))
                        });
                        if again {
                            return true;
                        }
                        let rest: Vec<String> = rest.iter().chain([name]).cloned().collect();
                        is(self.dig(f, to, &rest, &mut HashSet::new()))
                    })
            })
        {
            return true;
        }
        let holder = |x: &DefId| owners.iter().any(|(o, _)| *o == Owner::Type(self.main(x)));
        self.bound[f].values().chain(self.bound_spaces[f].values()).flatten().filter(|b| b.files.contains(&d.0) || lang.imports != Imports::Js).any(|b| matches!(self.binding(f, b, &mut HashSet::new()), Found::Defs(all, _) if all.iter().any(holder)))
            || self.open_types[f].iter().any(|(to, rest)| matches!(self.dig(f, to, rest, &mut HashSet::new()), Found::Defs(all, _) if all.iter().any(holder)))
    }

    /// 이름만 보고 가장 가까운 폴더의 정의에 잇는다.
    fn guess(&self, f: usize, r: &Ref, keep: impl Fn(&Def, bool) -> bool) -> Outcome {
        let family = self.family(f);
        let all = self
            .by_name
            .get(&(family, canon(family, &r.name)))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let dir = |x: usize| self.files[x].path.rsplit_once('/').map_or("", |(d, _)| d);
        // 다른 파일에서 볼 수 없는 것은 고르지 않는다.
        let hidden = |d: &DefId| {
            let def = self.def(*d);
            def.private
                || r.recv.is_none() && self.files[d.0].facts.module
                || family == "go" && !def.name.starts_with(char::is_uppercase) && dir(f) != dir(d.0)
        };
        let all: Vec<DefId> = all
            .iter()
            .copied()
            .filter(|d| keep(self.def(*d), self.within_type(*d)) && (d.0 == f || !hidden(d)))
            .collect();
        let seen = |all: &[DefId]| {
            family == "c"
                && r.recv.is_none()
                && !all.is_empty()
                && self.open[f]
                    .iter()
                    .map(|o| o.file)
                    .chain([f])
                    .any(|x| self.declares[x].contains(r.name.as_str()))
        };
        // 머리말은 하나인데 대상마다 정의를 나눠 적은 것.
        if seen(&all)
            && let Some(each) = self.by_target(f, r, &all)
        {
            return Outcome {
                certain: true,
                targets: each,
                ..Outcome::default()
            };
        }
        // 이름이 같은 함수가 다른 프로그램에도 있으면, 같은 머리말을 넣고 정의한 것이다.
        let all = match seen(&all) {
            true => {
                let same: Vec<DefId> = all
                    .iter()
                    .copied()
                    .filter(|d| self.shares(f, &r.name, d.0))
                    .collect();
                if same.is_empty() { all } else { same }
            }
            false => all,
        };
        let Some(near) = self.nearest(f, &all) else {
            return Outcome::default();
        };
        // 한 파일 안에서 담은 타입이 다른 것이 여럿이면 고르지 않는다.
        let parents: HashSet<_> = near.iter().map(|d| self.def(*d).place).collect();
        if parents.len() > 1 {
            return Outcome::default();
        }
        // 넣은 머리말에 선언한 C 함수는 프로그램에 정의가 하나뿐이다.
        let declared = seen(&all) && all.iter().map(|d| d.0).collect::<BTreeSet<_>>().len() == 1;
        // 이름을 적지 않아도 보이는 Rust 매크로가 이 크레이트에 하나뿐이다.
        let declared = declared
            || r.bang
                && all.len() == 1
                && self
                    .layout
                    .rust_same(&self.files[f].path, &self.files[all[0].0].path);
        let (targets, one) = self.select(f, near, r, false);
        Outcome {
            certain: declared && one && !targets.is_empty(),
            targets,
            ..Outcome::default()
        }
    }

    /// C 계열의 `f`에서 보이는, `name`을 선언한 머리말을 `g`도 넣었는가.
    fn shares(&self, f: usize, name: &str, g: usize) -> bool {
        let tells = |x: usize| self.declares[x].contains(name) || self.told[x].contains_key(name);
        let mut heads = self.open[f].iter().map(|o| o.file).filter(|x| tells(*x));
        heads.any(|x| x == g || self.open[g].iter().any(|o| o.file == x))
    }

    /// 폴더가 가장 가까운 파일의 것. 거리가 같은 파일이 여럿이면 `None`.
    fn nearest(&self, f: usize, all: &[DefId]) -> Option<Vec<DefId>> {
        let files: BTreeSet<usize> = all.iter().map(|d| d.0).collect();
        let found = nearest(
            &self.files[f].path,
            files.iter().map(|x| &self.files[*x].path),
        )?;
        let near = *self.index.get(found.as_str())?;
        Some(all.iter().copied().filter(|d| d.0 == near).collect())
    }

    /// 타입의 메서드. 없으면 상속한 타입에서 찾는다. 이름이 같은 것이 여럿이면 모두 낸다.
    fn member(&self, t: DefId, name: &str) -> Option<(Vec<DefId>, bool)> {
        self.member_of(t, name, None)
    }

    /// `on_type`이면 타입 자체에 붙은 것만, 거짓이면 값에 붙은 것만 본다.
    fn member_of(&self, t: DefId, name: &str, on_type: Option<bool>) -> Option<(Vec<DefId>, bool)> {
        let name = canon(self.family(t.0), name);
        let line = self.line(t);
        let of = |u: &DefId| -> Option<Vec<(DefId, bool)>> {
            let all = self.members.get(&Owner::Type(*u))?.get(&name)?;
            let mut all = all.clone();
            all.retain(|(d, _)| on_type.is_none_or(|on| self.def(*d).on_type == on));
            // Ruby에서 모듈 자신에 붙인 메서드는 섞은 쪽으로 오지 않는다.
            if self.family(t.0) == "ruby" && *u != self.main(&t) && self.mixes(t, *u) {
                all.retain(|(d, _)| !self.def(*d).on_type);
            }
            (!all.is_empty()).then_some(all)
        };
        // 인터페이스에 선언만 한 것보다 상속하거나 섞어 넣은 몸통이 먼저다.
        let declared = |u: &DefId| {
            self.def(*u).kind == DefKind::Interface
                && of(u).is_some_and(|all| all.iter().all(|(d, _)| self.def(*d).bare))
        };
        let bodies: Vec<DefId> = (line.iter().map(|(u, _)| *u))
            .filter(|u| of(u).is_some() && !declared(u))
            .collect();
        // 그 몸통을 물려받은 인터페이스가 다시 선언만 했으면 그 선언이 먼저다.
        let covered = |u: &DefId| {
            let up = self.line(*u);
            bodies.iter().any(|b| !up.iter().any(|(x, _)| x == b))
        };
        line.iter().find_map(|(u, sure)| {
            if declared(u) && covered(u) {
                return None;
            }
            let all = of(u)?;
            let own = all.iter().all(|(_, s)| *s);
            // 여러 파일에 있으면 나눠 적은 한 타입의 것이다. 부른 것을 고르는 일은 `select`가 한다.
            Some((all.iter().map(|(d, _)| *d).collect(), own && *sure))
        })
    }

    /// 이름이 같은 정의들 가운데 이 호출이 부른 것. 둘째 값은 하나로 가려졌는가.
    fn select(&self, f: usize, all: Vec<DefId>, r: &Ref, on_type: bool) -> (Vec<DefId>, bool) {
        self.select_as(f, all, r, on_type, false)
    }

    /// `used`는 Solidity의 `using … for`로 붙인 것을 부른 것이다. 앞에 붙은 것이 첫 인자다.
    fn select_as(
        &self,
        f: usize,
        mut all: Vec<DefId>,
        r: &Ref,
        on_type: bool,
        used: bool,
    ) -> (Vec<DefId>, bool) {
        // C의 `f(STR("a"))`에서 STR이 받은 것을 그대로 내놓으면 넘긴 것은 "a"다.
        if self.family(f) == "c" && all.len() > 1 {
            let plain: Vec<_> = r
                .args
                .iter()
                .map(|a| self.unwrapped(f, &a.value, 0))
                .collect();
            if plain.iter().any(Option::is_some) {
                let mut r = r.clone();
                for (a, v) in r.args.iter_mut().zip(plain) {
                    a.value = v.unwrap_or_else(|| a.value.clone());
                }
                return self.select_as(f, all, &r, on_type, used);
            }
        }
        // `typealias B = A; B(1)`은 A를 만든다.
        if r.kind == RefKind::Call {
            all.iter_mut().for_each(|x| *x = self.makes_real(*x));
        }
        all.sort_unstable();
        all.dedup();
        let Some(first) = all.first().copied() else {
            return (all, false);
        };
        let lang = self.files[first.0].lang;
        let makes = |d: &DefId| {
            let def = self.def(*d);
            def.kind.holds_methods()
                || lang.name == "cpp"
                    && def.kind == DefKind::Method
                    && self
                        .owner_of(*d)
                        .is_some_and(|o| self.def(o).name == def.name)
        };
        if r.made && all.iter().any(makes) {
            all.retain(makes);
        }
        if lang.name == "rust" {
            // 매크로와 함수는 이름을 따로 쓴다.
            all.retain(|d| (self.def(*d).kind == DefKind::Macro) == r.bang);
            if all.is_empty() {
                return (all, false);
            }
        }
        if (matches!(lang.name, "rust" | "go" | "swift" | "scala") || lang.family == "c")
            && all.len() > 1
        {
            all = self.same_condition(f, r, all);
        }
        if lang.name == "kotlin"
            && all
                .iter()
                .all(|d| self.def(*d).split && self.def(*d).kind == DefKind::Function)
        {
            // 선언한 파일에서 부르면 그 파일의 것만 보인다. 대상마다 적은 것을 모두 모은다.
            let facts = &self.files[first.0].facts;
            let ns = facts.full(&facts.places[self.def(first).place].ns);
            let twins = self
                .by_space
                .get(&(lang.family, ns, self.def(first).name.clone()));
            all.extend(twins.into_iter().flatten().filter(|d| self.def(**d).split));
            all.sort_unstable();
            all.dedup();
        }
        if lang.name == "kotlin" && all.iter().any(|d| self.is_split(*d)) {
            all = self.same_target(f, all);
        }
        // Kotlin의 인터페이스는 부를 수 없다. 이름이 같은 함수를 부른 것이다.
        if lang.name == "kotlin" && all.iter().any(|d| !self.def(*d).kind.holds_methods()) {
            all.retain(|d| self.def(*d).kind != DefKind::Interface);
        }
        let keep = |all: Vec<DefId>, test: &dyn Fn(&DefId) -> bool| -> Vec<DefId> {
            let kept: Vec<DefId> = all.iter().copied().filter(|d| test(d)).collect();
            if kept.is_empty() { all } else { kept }
        };
        // Rust는 타입에 바로 적은 메서드가 먼저고, 트레이트의 것은 그 트레이트가 보일 때만 불린다.
        if lang.name == "rust" && r.by.is_none() && all.len() > 1 {
            let own = |d: &DefId| {
                let def = self.def(*d);
                def.kind == DefKind::Method
                    && def.only.is_empty()
                    && self
                        .owner_of(*d)
                        .is_some_and(|o| self.def(o).kind != DefKind::Interface)
            };
            if all.iter().any(own) {
                all.retain(own);
            } else {
                let of = |d: &DefId| self.def(*d).only.as_str();
                // `impl T for A`와 `impl T for &A`에서 `self.f()`는 그 안에 함께 적은 것이다.
                if !on_type && matches!(&r.recv, Some(Expr::Path(p)) if p == "self") {
                    let me = r.from.and_then(|d| self.def((f, d)).block);
                    all = keep(all, &|d| {
                        d.0 == f && me.is_some() && self.def(*d).block == me
                    });
                }
                all = keep(all, &|d| self.knows(f, r, *d));
                if all.iter().any(|d| of(d) != of(&all[0])) {
                    return (all, false);
                }
            }
        }
        let types = all.iter().all(|d| self.def(*d).kind.holds_methods());
        // `def self.new`를 적었으면 `X.new`는 그것을 부른다.
        if types && lang.name == "ruby" && r.name == self.def(all[0]).name {
            let own = all.iter().find_map(|d| self.on_class(self.main(d), "new"));
            if let Some((d, _)) = own {
                return (d, true);
            }
        }
        if types && lang.name == "scala" {
            // `new T()`는 클래스를 만들고 `T()`는 동반 객체의 `apply`를 부른다.
            let (objects, classes): (Vec<DefId>, Vec<DefId>) =
                all.iter().partition(|d| self.def(**d).on_type);
            if !r.made {
                let apply: Vec<DefId> = objects
                    .iter()
                    .filter_map(|o| self.member(*o, "apply"))
                    .flat_map(|(d, _)| d)
                    .filter(|d| self.takes(d, r.args.len()))
                    .collect();
                if !apply.is_empty() {
                    // `case class`에 저절로 생긴 `apply`도 받을 수 있으면 어느 것인지 모른다.
                    let both = classes
                        .iter()
                        .any(|c| self.def(*c).cased && self.def(*c).members.len() == r.args.len());
                    let (d, one) = self.select(f, apply, r, on_type);
                    // 인자의 타입이 꼭 맞으면 적어 둔 것이다.
                    let exact = |d: &DefId| {
                        r.args.iter().enumerate().all(|(i, a)| {
                            let to = self.param_for(self.def(*d), d.0, r, i, on_type);
                            let to = to.and_then(|p| self.takes_type(*d, p));
                            to.is_some_and(|to| {
                                self.exact(false, &to, &self.eval(f, r.place, &a.value, 1))
                            })
                        })
                    };
                    let one = one && (!both || d.iter().all(exact));
                    return (d, one);
                }
            }
            if !classes.is_empty() {
                all = classes;
            }
        }
        if types && lang.name == "csharp" {
            all = keep(all, &|d| self.def(*d).generics.len() == r.types);
        }
        if types && lang.name == "cpp" && !r.given.is_empty() {
            let args: Vec<&str> = r.given.iter().map(String::as_str).collect();
            let some = self.specialized(f, r.place, all.into_iter().collect(), &args);
            all = some.into_iter().collect();
        }
        // C++의 `f<int>(x)`는 그 형 인자에 맞춘 특수화를, 없으면 원래 템플릿을 부른다.
        if !types && lang.name == "cpp" && !r.given.is_empty() {
            let given = format!("<{}", r.given.join(","));
            let only = |d: &DefId| self.def(*d).only.as_str();
            // 뒤의 형 인자는 넘긴 값에서 정해지므로 적지 않기도 한다.
            let rest = |d: &DefId| only(d).strip_prefix(given.as_str()).map(str::to_owned);
            if all.iter().any(|d| rest(d).as_deref() == Some(">")) {
                all.retain(|d| rest(d).as_deref() == Some(">"));
            } else if all
                .iter()
                .any(|d| rest(d).is_some_and(|r| r.starts_with(',')))
            {
                all.retain(|d| only(d).is_empty() || rest(d).is_some_and(|r| r.starts_with(',')));
            } else if all.iter().any(|d| only(d).is_empty()) {
                all.retain(|d| only(d).is_empty());
            } else {
                return (all, false);
            }
        }
        // 형 인자를 적지 않으면 원래 템플릿 가운데서 고르고, 넘긴 타입이 꼭 맞는 특수화가 있으면 그것이 불린다.
        if !types && lang.name == "cpp" && r.given.is_empty() {
            let (special, plain): (Vec<DefId>, Vec<DefId>) =
                all.iter().partition(|d| !self.def(**d).only.is_empty());
            if !special.is_empty() && !plain.is_empty() {
                let args: Vec<Types> = (r.args.iter())
                    .map(|a| self.shallow(f, r.place, &a.value))
                    .collect();
                let fits = |d: &DefId| {
                    args.iter().enumerate().all(|(i, a)| {
                        let to = self.param_for(self.def(*d), d.0, r, i, on_type);
                        let to = to.and_then(|p| self.takes_type(*d, p));
                        !a.guessed && to.is_some_and(|to| self.exact(false, &to, a))
                    })
                };
                let hit: Vec<DefId> = special.into_iter().filter(fits).collect();
                let template = plain.iter().all(|d| !self.def(*d).generics.is_empty());
                all = if template && hit.len() == 1 && !args.is_empty() {
                    hit
                } else {
                    plain
                };
            }
        }
        if types && lang.name != "kotlin" {
            all = all
                .iter()
                .map(|d| self.main(d))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
        }
        if lang.name == "objc" {
            // 셀렉터가 다르면 다른 메서드다.
            let names: Vec<&str> = r
                .args
                .iter()
                .skip(1)
                .filter_map(|a| a.name.as_deref())
                .collect();
            all.retain(|d| {
                let def = self.def(*d);
                def.kind != DefKind::Method
                    || def.labels == names && def.params.is_empty() == r.args.is_empty()
            });
        }
        if all.len() < 2 || types {
            // C++에서 하나뿐인 것이 이 수의 인자를 받지 못하면 보지 못한 다른 것을 부른 것이다.
            let most = (all.first().filter(|_| !types)).and_then(|d| self.def(*d).most);
            let one = most.is_none_or(|m| r.args.len() <= m);
            let one = one && !(all.len() == 1 && self.def(all[0]).guarded && in_libc(&r.name));
            return (all, one);
        }
        // 몸통이 있는 것이 정의다. 오버로드가 있으면 매개변수가 같은 선언만 그 정의의 것이다.
        let solid: Vec<DefId> = (all.iter().copied())
            .filter(|d| !self.def(*d).bare)
            .collect();
        if overloads(lang) && !matches!(lang.name, "objc" | "typescript" | "tsx") {
            let takes = |d: &DefId| {
                let x = self.def(*d);
                &x.sign[x.sign.len() - x.params.len()..]
            };
            let same = |s: &DefId, d: &DefId| match lang.name {
                // Swift는 이름표까지가 이름이다. 타입은 프로토콜과 다르게 적기도 한다.
                "swift" => {
                    let (a, b) = (self.def(*s), self.def(*d));
                    a.labels == b.labels && a.params.len() == b.params.len()
                }
                _ => self.overrides(*s, *d),
            };
            let told: HashSet<&[String]> = solid.iter().map(takes).collect();
            all.retain(|d| {
                !self.def(*d).bare || !(told.contains(takes(d)) || solid.iter().any(|s| same(s, d)))
            });
        } else if !solid.is_empty() {
            all = solid;
        }
        // Rust에서 `From<A>`와 `From<B>`를 구현하면 이름이 같은 메서드가 여럿이다.
        let rust = lang.name == "rust"
            && all
                .iter()
                .all(|d| self.def(*d).target.is_none() && self.targets[d.0].is_none())
            && all
                .iter()
                .any(|d| self.def(*d).sign != self.def(all[0]).sign);
        // C++에서 부르면 C로 읽힌 머리말에도 오버로드가 있다.
        let cpp = lang.name == "c" && self.files[f].lang.name == "cpp";
        if !overloads(lang) && !rust && !cpp {
            if !matches!(lang.name, "rust" | "go" | "c") {
                // 다시 적으면 뒤의 것이 덮는다.
                let mut last: HashMap<usize, Vec<DefId>> = HashMap::new();
                // 함수 밖에서 부르면 거기까지 정한 것 가운데 마지막이다.
                let so_far =
                    |d: &DefId| r.from.is_some() || d.0 != f || self.def(*d).line <= r.line;
                for d in &all {
                    let kept = last.entry(d.0).or_default();
                    if kept.is_empty() {
                        kept.push(*d);
                    } else if so_far(d) {
                        // 갈래 안에 적은 것은 앞의 것을 덮는지 알 수 없다.
                        if !self.def(*d).branch {
                            kept.clear();
                        }
                        kept.push(*d);
                    }
                }
                all = last.into_values().flatten().collect();
                all.sort_unstable();
            }
            return (all, true);
        }
        let n = r.args.len();
        // Swift에서 조건이 다른 확장(`extension Box where T: A`)의 것은 서로 다른 함수다.
        let only = |d: &DefId| self.def(*d).only.as_str();
        let mut here = None;
        if lang.name == "swift" {
            all = keep(all, &|d| self.def(*d).waits == r.waits);
            let own = r.recv.is_none() || matches!(&r.recv, Some(Expr::Path(p)) if p == "self");
            here = r.from.filter(|_| own).map(|x| only(&(f, x)));
        }
        // 조건이 붙은 확장 안에서는 그 확장의 것과 조건 없이 적은 것이 보인다.
        if let Some(me) = here {
            all = keep(all, &|d| only(d) == me || only(d).is_empty());
        }
        all = keep(all, &|d| {
            let shift = usize::from(
                self.def(*d).ext.is_some()
                    && !self.def(*d).takes_self
                    && lang.name == "csharp"
                    && r.recv.is_some()
                    && !on_type
                    || lang.name == "solidity" && used,
            );
            self.takes(d, n + shift)
        });
        if lang.name == "swift" {
            all = keep(all, &|d| {
                let mut labels = self.def(*d).labels.iter();
                r.args.iter().all(|a| {
                    labels.any(|l| {
                        a.name.as_deref() == Some(TRAILING) || l == a.name.as_deref().unwrap_or("_")
                    })
                })
            });
        } else {
            all = keep(all, &|d| {
                r.args
                    .iter()
                    .filter_map(|a| a.name.as_ref())
                    .filter(|n| *n != TRAILING)
                    .all(|n| self.def(*d).labels.is_empty() || self.def(*d).labels.contains(n))
            });
        }
        // Swift의 `.fit`은 그 자리의 타입에 있는 것이다.
        if lang.name == "swift" && all.len() > 1 {
            for (i, a) in r.args.iter().enumerate() {
                let Expr::Field(x, name) = &a.value else {
                    continue;
                };
                if !matches!(&**x, Expr::TypeOf(w) if matches!(**w, Expr::Wanted(..))) {
                    continue;
                }
                let has = |d: &DefId| -> Option<bool> {
                    let def = self.def(*d);
                    let p = self.param_for(def, d.0, r, i, on_type)?;
                    let ty = self.files[d.0].facts.slots[p].ty.as_ref()?;
                    let to = self.type_named(d.0, def.inside, ty);
                    let ours = to.ours.iter().map(|t| {
                        self.member(*t, name).is_some()
                            || [name.clone(), format!("{name}.0")]
                                .iter()
                                .any(|n| self.field_at(&Owner::Type(self.main(t)), n).is_some())
                    });
                    (!to.unknown && !to.foreign && !to.ours.is_empty())
                        .then(|| ours.fold(false, |a, b| a | b))
                };
                all = keep(all, &|d| has(d) != Some(false));
                all = keep(all, &|d| has(d) == Some(true));
            }
        }
        // C#의 `F(ref x)`는 `ref`로 받는 것만 부른다.
        if lang.name == "csharp" {
            all = keep(all, &|d| {
                let def = self.def(*d);
                let first = def.sign.len() - def.params.len();
                (0..n).all(|i| {
                    let p = self.param_for(def, d.0, r, i, on_type);
                    let at = p.and_then(|p| def.params.iter().position(|x| *x == p));
                    at.is_none_or(|a| {
                        let by = ["ref", "out"]
                            .iter()
                            .any(|w| def.sign[first + a].starts_with(w));
                        by == (r.args[i].points > 0)
                    })
                })
            });
        }
        // Solidity의 `using L for T`로 붙인 것은 앞에 붙은 것이 첫 인자다.
        if r.types > 0 {
            all = keep(all, &|d| self.def(*d).types == r.types);
        } else if lang.name == "csharp" {
            // 인자에서 형 인자를 알 수 없으면 적지 않고 부를 수 없다.
            all = keep(all, &|d| {
                let def = self.def(*d);
                let params = &def.sign[def.sign.len() - def.params.len()..];
                let told = |g: &String| params.iter().any(|s| hands::mentions(s, g));
                def.types == 0 || def.generics.iter().all(told)
            });
        }
        // 그 자리에 적은 람다가 받는 인자의 수.
        if all.len() > 1 && r.args.iter().any(|a| a.arity.is_some()) {
            all = keep(all, &|d| self.same_arity(*d, r, on_type));
        }
        // C++의 `begin()`과 `begin() const`. 앞에 붙은 것이 바꿀 수 없는 것이면 뒤의 것을 부른다.
        let fixed = |d: &DefId| self.def(*d).sign.first().is_some_and(|s| s == "const");
        if all.len() > 1 && lang.family == "c" && all.iter().any(fixed) && !all.iter().all(fixed) {
            let want = match &r.recv {
                None => r.from.map(|x| fixed(&(f, x))),
                Some(e) => self.frozen(f, r, e, 0),
            };
            if let Some(want) = want {
                all = keep(all, &|d| fixed(d) == want);
            }
        }
        // C++에서 글자는 포인터를 받는 것이 클래스로 바꿔 받는 것보다 먼저고, 수는 포인터에 넣지 못한다.
        if all.len() > 1 && self.files[f].lang.name == "cpp" {
            for i in 0..n {
                let pointer = |d: &DefId| {
                    let p = self.param_for(self.def(*d), d.0, r, i, on_type);
                    p.map(|p| {
                        let s = &self.files[d.0].facts.slots[p];
                        let ty = s.ty.as_deref().unwrap_or("");
                        s.pointer
                            && self
                                .type_named(d.0, self.def(*d).inside, ty)
                                .ours
                                .is_empty()
                    })
                };
                match &r.args[i].value {
                    Expr::Lit(Lit::Str) => all = keep(all, &|d| pointer(d) == Some(true)),
                    Expr::Lit(Lit::Num | Lit::Bool) => {
                        all = keep(all, &|d| pointer(d) != Some(true));
                    }
                    _ => {}
                }
            }
        }
        // C 계열의 포인터와 값.
        // 꼭 맞는 것이 없으면 C++의 `template <class I> f(I first)`가 포인터도 받는다.
        // C++의 함수 이름을 넘기면 `R (*)(A...)`가 `F&&`보다 더 좁게 받아 이긴다.
        if all.len() > 1 && self.files[f].lang.name == "cpp" {
            for i in 0..n {
                let Expr::Path(name) = &r.args[i].value else {
                    continue;
                };
                let free = |d: &DefId| self.def(*d).kind == DefKind::Function;
                if !matches!(self.named(f, r.place, name), Found::Defs(x, _) if x.iter().all(free))
                {
                    continue;
                }
                let takes: Vec<DefId> = (all.iter().copied())
                    .filter(|d| {
                        let def = self.def(*d);
                        let p = self.param_for(def, d.0, r, i, on_type);
                        let at = p.and_then(|p| def.params.iter().position(|x| *x == p));
                        at.is_some_and(|a| {
                            def.sign[def.sign.len() - def.params.len() + a].contains("(*)")
                        })
                    })
                    .collect();
                if !takes.is_empty() {
                    all = takes;
                }
            }
        }
        for free in [false, true] {
            if all.len() < 2 || lang.family != "c" || free && self.files[f].lang.name != "cpp" {
                break;
            }
            let before = all.len();
            all = keep(all, &|d| {
                (0..n).all(|i| {
                    let slots = &self.files[f].facts.slots;
                    let points = r.args[i].points;
                    let have = match &r.args[i].value {
                        Expr::Slot(s, rest) if rest.is_empty() && slots[*s].ty.is_some() => {
                            i8::from(self.slot_points(f, *s)) + points > 0
                        }
                        Expr::Type(_) => points > 0,
                        // `"…"`는 포인터이고, 문자열 클래스로도 바뀌지만 수는 되지 않는다.
                        Expr::Lit(Lit::Str) => {
                            let p = self.param_for(self.def(*d), d.0, r, i, on_type);
                            return p.is_none_or(|p| {
                                let s = &self.files[d.0].facts.slots[p];
                                let number =
                                    s.ty.as_deref()
                                        .and_then(prim)
                                        .is_some_and(|x| x != Prim::Str);
                                // 열거형에도 넣지 못한다.
                                let to = self.takes_type(*d, p).unwrap_or_default();
                                let choice = !to.ours.is_empty()
                                    && to.ours.iter().all(|t| self.def(*t).kind == DefKind::Enum);
                                s.pointer || !number && !choice
                            });
                        }
                        e => match self.points(f, e, 0) {
                            Some(b) => i8::from(b) + points > 0,
                            None => return true,
                        },
                    };
                    let p = self.param_for(self.def(*d), d.0, r, i, on_type);
                    p.is_none_or(|p| {
                        let s = &self.files[d.0].facts.slots[p];
                        let any = |t: &str| self.def(*d).generics.iter().any(|g| g == t);
                        let ty = s.ty.as_deref().unwrap_or("").trim_start_matches('\'');
                        let pointer = self.slot_points(d.0, p);
                        let to = self.files[f].lang.name == "cpp" && have && pointer;
                        pointer == have && (!to || self.points_to(f, r, i, *d, p))
                            || free && have && any(ty)
                    })
                })
            });
            if all.len() < before {
                break;
            }
        }
        if all.len() > 1 && self.files[f].lang.name == "cpp" {
            all = self.by_reference(f, all, r, on_type);
        }
        // C++에서 조건(`enable_if`)이 참인지 모르는 것들. 받을 수 있는 다른 것을 제치고 남으면 확실하지 않다.
        let mut doubtful: (usize, Vec<DefId>) = (0, Vec::new());
        let mut one = true;
        let mut args_known = true;
        let mut loose = false;
        let mut hands: Vec<Option<bool>> = Vec::new();
        if all.len() > 1 {
            let args: Vec<Types> = r
                .args
                .iter()
                .map(|a| match &a.value {
                    Expr::Slot(i, rest) if rest.is_empty() && self.files[f].facts.slots[*i].any => {
                        Types {
                            foreign: true,
                            ..Types::named("object")
                        }
                    }
                    v => self.shallow(f, r.place, v),
                })
                .collect();
            // C++의 후보들이 똑같이 받는 자리에 넘긴 것은 몰라도 무엇을 고를지 바꾸지 않는다.
            let alike = |i: usize| {
                let sign = |d: &DefId| {
                    let def = self.def(*d);
                    let own = &def.sign[def.sign.len() - def.params.len()..];
                    own.get(i).filter(|_| !def.variadic)
                };
                let first = sign(&all[0]);
                self.files[f].lang.name == "cpp"
                    && first.is_some()
                    && all.iter().all(|d| sign(d) == first)
            };
            args_known = (args.iter().enumerate())
                .all(|(i, a)| !a.unknown && !a.guessed && *a != Types::default() || alike(i));
            // C#의 람다가 값을 돌려주는가.
            hands = (r.args.iter())
                .map(|a| match a.gives[..] {
                    _ if lang.name != "csharp" || a.arity.is_none() => None,
                    [] => Some(false),
                    [Expr::Call(i)] => {
                        let o = self.outcome(f, i, 1);
                        let d = self.def(*o.targets.first()?);
                        let ty = d.returns.as_deref();
                        Some(d.kind.holds_methods() || ty.is_some_and(|t| t != "void"))
                    }
                    _ => Some(true),
                })
                .collect();
            if lang.name == "csharp" {
                all = keep(all, &|d| self.allows(*d, r, &args));
            }
            if lang.name == "cpp" {
                all = keep(all, &|d| self.enabled(f, *d, r, &args) != Some(false));
            }
            all = keep(all, &|d| {
                (0..n).all(|i| {
                    let def = self.def(*d);
                    let slots = &self.files[d.0].facts.slots;
                    let p = self.param_for(def, d.0, r, i, on_type);
                    let ty = p.and_then(|p| slots[p].ty.as_ref());
                    let rest = p.is_some_and(|p| slots[p].rest);
                    // C#의 람다는 타입이 없어 `T`가 될 수 없다. 값을 돌려주지 않으면 `Func`에도 못 넣는다.
                    if lang.name == "csharp" && r.args[i].arity.is_some() {
                        let first = def.sign.len() - def.params.len();
                        let at = p.and_then(|p| def.params.iter().position(|x| *x == p));
                        let written = at.map_or("", |a| def.sign[first + a].as_str());
                        if matches!(
                            written.trim_end_matches('?'),
                            "object" | "string" | "dynamic"
                        ) {
                            return false;
                        }
                        // `x => ok = true`를 `Func<X, ValueTask>`에 넣을 수는 없다.
                        let last = written.trim_end_matches(['>', '?', ' ']);
                        let task = last.rsplit([',', ' ']).next().unwrap_or("");
                        let task = task.split('<').next().unwrap_or("");
                        let basic = match &r.args[i].gives[..] {
                            [e @ (Expr::Lit(_) | Expr::Type(_))] => {
                                let t = self.shallow(f, r.place, e);
                                t.names.iter().any(|n| prim(n).is_some())
                            }
                            _ => false,
                        };
                        if basic
                            && written.contains("Func<")
                            && matches!(task, "Task" | "ValueTask")
                        {
                            return false;
                        }
                        if def
                            .generics
                            .iter()
                            .any(|g| g == written.trim_end_matches('?'))
                            || hands[i] == Some(false) && written.contains("Func<")
                        {
                            return false;
                        }
                    }
                    // `object`라고 적은 것은 `object`를 받는 자리에만 넣는다.
                    if self.is_any(f, &r.args[i].value) {
                        return ty.is_none_or(|t| t.starts_with('\''));
                    }
                    ty.is_none_or(|_| {
                        let Some(to) = p.and_then(|p| self.takes_for(*d, p, &args[i])) else {
                            return true;
                        };
                        // 남은 인자를 모두 받는 자리에는 배열을 통째로 넘기기도 한다.
                        let packs = matches!(lang.name, "java" | "csharp");
                        let whole = args[i]
                            .inner
                            .as_deref()
                            .filter(|_| packs && rest && args[i].names.contains("[]"));
                        // Java의 `double`은 `float`나 `Long`에 넣지 못한다.
                        let number = |t: &Types| match lang.name {
                            "java" if t.ours.is_empty() && t.names.len() == 1 => {
                                t.names.first().cloned()
                            }
                            _ => None,
                        };
                        if let (Some(a), Some(b)) = (number(&args[i]), number(&to))
                            && java_widens(&a, &b) == Some(false)
                        {
                            return false;
                        }
                        // Java의 배열은 `Iterable`이 아니다.
                        let holds = ["[]", "Object", "Cloneable", "Serializable"];
                        if lang.name == "java"
                            && args[i].names.contains("[]")
                            && !rest
                            && !to.unknown
                            && !to.names.is_empty()
                            && !holds.iter().any(|n| to.names.contains(*n))
                        {
                            return false;
                        }
                        // Java의 `float[]`는 `T[]`나 `int[]`에 넣지 못한다.
                        let element = |t: &Types| -> Option<String> {
                            let of = t.inner.as_deref().filter(|_| t.names.contains("[]"))?;
                            of.names.first().cloned()
                        };
                        if lang.name == "java"
                            && !rest
                            && let (Some(a), true) = (element(&args[i]), to.names.contains("[]"))
                            && let b = element(&to)
                            && (java_basic(&a) || b.as_deref().is_some_and(java_basic))
                            && b.as_ref() != Some(&a)
                        {
                            return false;
                        }
                        self.accepts(lang.family, &to, &args[i])
                            || whole.is_some_and(|x| self.accepts(lang.family, &to, x))
                    })
                })
            });
            if lang.name == "cpp" && all.len() > 1 {
                let unsure = |d: &&DefId| self.enabled(f, **d, r, &args).is_none();
                doubtful = (all.len(), all.iter().filter(unsure).copied().collect());
                // 생성자를 불러 바꾸지 않고 받는 것이 이긴다.
                all = keep(all, &|d| {
                    !(0..n).any(|i| {
                        let p = self.param_for(self.def(*d), d.0, r, i, on_type);
                        let to = p.and_then(|p| self.takes_type(*d, p));
                        to.is_some_and(|t| self.turns(&t, &args[i]))
                    })
                });
            }
            let before = all.len();
            let mut cut = false;
            // Java는 가변 인자가 아닌 것 가운데 받을 수 있는 것이 있으면 거기서 고른다.
            // 배열은 가변 인자에 통째로 넘긴 것일 수 있다.
            if lang.name == "java"
                && args_known
                && !args.iter().any(|a| a.names.contains("[]"))
                && !r.args.iter().any(|a| match &a.value {
                    Expr::Slot(i, rest) => rest.is_empty() && self.files[f].facts.slots[*i].rest,
                    _ => false,
                })
            {
                // 글자와 수는 이런 타입에만 넣는다. `Supplier<String>`에는 넣지 못한다.
                let base = |t: &str| {
                    let t = t
                        .split('<')
                        .next()
                        .unwrap_or(t)
                        .rsplit('.')
                        .next()
                        .unwrap_or(t);
                    prim(t).is_some()
                        || matches!(t, "Object" | "CharSequence" | "Comparable" | "Serializable")
                };
                let fits = |d: &DefId| {
                    let def = self.def(*d);
                    (0..n).all(|i| {
                        let p = self.param_for(def, d.0, r, i, on_type);
                        let ty = p.and_then(|p| self.files[d.0].facts.slots[p].ty.as_deref());
                        args[i].names.iter().all(|a| prim(a).is_none())
                            || ty.is_none_or(|t| base(t) || def.generics.iter().any(|g| g == t))
                    })
                };
                all = keep(all, &|d| !self.def(*d).variadic && fits(d));
                cut = before > all.len();
            }
            // 받을 수 있는 것이 여럿이면 타입이 꼭 맞는 것이 이긴다. 모르는 인자가 있으면 확실하지 않다.
            if all.len() > 1 {
                let exact = |d: &DefId| {
                    let def = self.def(*d);
                    let hit = |i: &usize| {
                        let slots = &self.files[d.0].facts.slots;
                        let p = self.param_for(def, d.0, r, *i, on_type);
                        let ty = p.and_then(|p| slots[p].ty.as_ref());
                        ty.map_or(0, |t| {
                            let to = self.type_named(d.0, def.inside, t);
                            let one = p.and_then(|p| self.takes_for(*d, p, &args[*i]));
                            let to = one.filter(|_| lang.name == "csharp").unwrap_or(to);
                            let whole = args[*i].inner.as_deref().filter(|_| {
                                matches!(lang.name, "java" | "csharp")
                                    && p.is_some_and(|p| slots[p].rest)
                                    && args[*i].names.contains("[]")
                            });
                            // Java는 껍질(`Integer`)에 담거나 꺼내기 전에 `long`으로 넓힐 수 있는지부터 본다.
                            let raw = |t: &Types| {
                                let n = t.names.iter().find(|n| prim(n).is_some());
                                n.map(|n| n.starts_with(char::is_lowercase))
                            };
                            let given = match r.args[*i].value {
                                Expr::Lit(super::lang::Lit::Num) => Some(true),
                                _ => raw(&args[*i]),
                            };
                            let text = |t: &Types| t.names.contains("String");
                            if lang.name == "java"
                                && let (Some(a), Some(b)) = (given, raw(&to))
                                && a != b
                                && !text(&to)
                            {
                                return 2;
                            }
                            if self.exact(lang.name == "rust", &to, whole.unwrap_or(&args[*i])) {
                                return 6;
                            }
                            // C++의 `T`는 넘긴 타입 그대로가 된다. 똑같은 타입을 적은 것 다음이고 바꿔 받는 것보다 먼저다.
                            // 조건(`enable_if`)이 붙었으면 그것이 참이어야 한다.
                            let first = def.sign.len() - def.params.len();
                            let at = p.and_then(|p| def.params.iter().position(|x| *x == p));
                            if lang.name == "cpp"
                                && !args[*i].unknown
                                && self.enabled(f, *d, r, &args) == Some(true)
                                && at.is_some_and(|a| {
                                    let s = def.sign[first + a].trim_end_matches('&');
                                    let s = s.strip_prefix("const").unwrap_or(s);
                                    def.generics.iter().any(|g| g == s)
                                })
                            {
                                return 5;
                            }
                            // C++의 열거형은 `int`로 바꾸는 것이 다른 수로 바꾸는 것보다 먼저다.
                            if lang.family == "c"
                                && to.ours.is_empty()
                                && let Some(first) = self.promoted(&args[*i])
                            {
                                return 2 + 2 * usize::from(to.names.contains(first));
                            }
                            // `List`를 `Iterable`에 넘기는 것처럼 표준 타입의 상위다.
                            let over = |a: &Types, b: &Types| {
                                (a.names.iter().flat_map(|n| stands_for(lang.family, n)))
                                    .any(|n| b.names.contains(*n))
                            };
                            if args[*i].ours.is_empty() && over(&args[*i], &to) {
                                return 4;
                            }
                            // C#의 `T`는 넘긴 것과 똑같은 타입이 되어 `object`나 넓은 수보다 꼭 맞는다.
                            // `where T : I`가 있으면 칸의 타입에는 I가 적혀 있다.
                            let written = at.map(|a| def.sign[first + a].trim_end_matches('?'));
                            if lang.name == "csharp"
                                && written.is_some_and(|w| def.generics.iter().any(|g| g == w))
                            {
                                return 4;
                            }
                            // `int`를 `Number`에 넘기는 것처럼 갈래만 같다. 글자 하나는 수가 아니다.
                            let class = |t: &Types| t.names.iter().find_map(|n| prim(n));
                            let letter = |t: &Types| {
                                t.names
                                    .iter()
                                    .any(|n| matches!(n.as_str(), "char" | "Char" | "Character"))
                            };
                            let alike = class(&to).is_some()
                                && class(&to) == class(&args[*i])
                                && letter(&to) == letter(&args[*i]);
                            2 * (usize::from(alike) + usize::from(alike && lang.name == "java"))
                        })
                    };
                    (0..n).map(|i| hit(&i)).sum::<usize>()
                };
                let best = all.iter().map(exact).max().unwrap_or(0);
                let before = all.len();
                all.retain(|d| exact(d) == best);
                one = all.len() == before || args_known;
            }
            // 가변 인자를 빼고 골랐는데 남은 것에 넣을 수 있는지 모르면 확실하지 않다.
            let told = |d: &DefId| {
                (0..n).all(|i| {
                    let p = self.param_for(self.def(*d), d.0, r, i, on_type);
                    let to = p.and_then(|p| self.takes_type(*d, p));
                    let known = |t: &Types| {
                        !t.ours.is_empty() && args[i].has_ours()
                            || t.names.contains("Object")
                            || !t.names.is_disjoint(&args[i].names)
                            || t.names.iter().any(|a| prim(a).is_some())
                    };
                    let basic = args[i].names.iter().any(|a| prim(a).is_some());
                    basic || to.is_none_or(|t| known(&t))
                })
            };
            loose |= cut && !all.iter().all(told);
        }
        // 값을 돌려주는 람다는 `Action`보다 `Func`에 꼭 맞는다.
        if lang.name == "csharp" && all.len() > 1 {
            for i in (0..n).filter(|i| r.args[*i].arity.is_some()) {
                let gives = |d: &DefId| {
                    let def = self.def(*d);
                    let first = def.sign.len() - def.params.len();
                    let p = self.param_for(def, d.0, r, i, on_type);
                    let at = p.and_then(|p| def.params.iter().position(|x| *x == p));
                    at.is_some_and(|a| def.sign[first + a].contains("Func<"))
                };
                let before = all.len();
                all = keep(all, &gives);
                loose |= all.len() < before && hands.get(i) == Some(&None);
            }
        }
        one &= !loose;
        // `() -> R`과 `(T) -> R`을 받는 것이 다 있으면 아무것도 받지 않은 람다는 앞의 것이다.
        if all.len() > 1 && lang.name == "kotlin" && r.args.iter().any(|a| a.arity == Some(0)) {
            all = keep(all, &|d| {
                let def = self.def(*d);
                let first = def.sign.len() - def.params.len();
                r.args.iter().enumerate().all(|(i, a)| {
                    let p = self.param_for(def, d.0, r, i, on_type);
                    let at = p.and_then(|p| def.params.iter().position(|x| *x == p));
                    a.arity != Some(0)
                        || at.is_some_and(|i| written_arity(&def.sign[first + i]) == Some(0))
                })
            });
        }
        // 넘긴 것을 모두 받으면 받는 타입이 더 좁은 것이 이긴다.
        if all.len() > 1 && args_known {
            let to = |d: &DefId| -> Vec<Option<Types>> {
                (0..n)
                    .map(|i| {
                        let p = self.param_for(self.def(*d), d.0, r, i, on_type)?;
                        self.takes_type(*d, p)
                    })
                    .collect()
            };
            let takes: Vec<Vec<Option<Types>>> = all.iter().map(to).collect();
            let narrow = |a: usize, b: usize| {
                takes[a].iter().zip(&takes[b]).all(|(x, y)| {
                    let (Some(x), Some(y)) = (x, y) else {
                        return false;
                    };
                    let top = |n: &String| matches!(n.as_str(), "Object" | "object" | "Any");
                    let over = (x.names.iter().flat_map(|n| stands_for(lang.family, n)))
                        .any(|n| y.names.contains(*n));
                    let wider = lang.name == "java"
                        && x.names.len() == 1
                        && y.names.len() == 1
                        && (x.names.iter().zip(&y.names))
                            .all(|(a, b)| java_widens(a, b) == Some(true));
                    x == y
                        || wider
                        || over && x.names != y.names
                        || !x.ours.is_empty()
                            && (y.names.iter().any(top)
                                || !y.ours.is_empty()
                                    && x.ours.iter().all(|t| {
                                        let line = self.line(*t);
                                        line.iter().any(|(u, _)| y.ours.contains(u))
                                    }))
                })
            };
            // 가장 좁은 것 하나를 골라 두고, 정말 모두보다 좁은지 본다.
            let best = (1..all.len()).fold(0, |best, i| if narrow(i, best) { i } else { best });
            if (0..all.len()).all(|i| i == best || narrow(best, i)) {
                // 받는 것이 똑같은 것들은 함께 남는다.
                let twins: Vec<usize> = (0..all.len()).filter(|i| narrow(*i, best)).collect();
                all = twins.into_iter().map(|i| all[i]).collect();
            }
        }
        // 가변 인자를 쓰지 않고 받는 것이 이긴다.
        if all.len() > 1 && args_known {
            all = keep(all, &|d| !self.def(*d).variadic);
        }
        // 받을 수 있는 것이 여럿이면 기본값을 쓰지 않는 것이 이긴다.
        let full = |d: &DefId| {
            self.def(*d).params.len()
                == n + usize::from(
                    self.def(*d).ext.is_some()
                        && !self.def(*d).takes_self
                        && lang.name == "csharp"
                        && r.recv.is_some()
                        && !on_type,
                )
        };
        if all.len() > 1
            && matches!(lang.name, "kotlin" | "csharp" | "swift" | "scala")
            && !all.iter().any(|d| {
                self.is_split(*d) && !self.def(*d).kind.holds_methods() && lang.name == "kotlin"
            })
        {
            // 그 앞까지의 타입이 서로 다르면 모르는 인자가 다른 것을 고를 수 있다.
            let head = |d: &DefId| -> Vec<Option<&String>> {
                let slots = &self.files[d.0].facts.slots;
                let of = |i| self.param_for(self.def(*d), d.0, r, i, on_type);
                (0..n)
                    .map(|i| of(i).and_then(|p| slots[p].ty.as_ref()))
                    .collect()
            };
            let alike = all.iter().all(|d| head(d) == head(&all[0]));
            let before = all.len();
            all = keep(all, &full);
            one &= args_known || alike || all.len() == before;
        }
        // 둘 다 받을 수 있으면 조건이 붙은 쪽이 더 꼭 맞는다.
        if let Some(me) = here.filter(|_| all.iter().any(|d| only(d) != only(&all[0]))) {
            let alike = all
                .iter()
                .all(|d| self.def(*d).sign == self.def(all[0]).sign);
            all = keep(all, &|d| only(d) == me);
            let told = |a: &super::lang::Arg| {
                let t = self.shallow(f, r.place, &a.value);
                !t.unknown && (t.has_ours() || !t.names.is_empty())
            };
            one &= alike || r.args.iter().all(told);
        }
        one &= all.len() >= doubtful.0 || !all.iter().any(|d| doubtful.1.contains(d));
        // 매개변수까지 같으면 조건에 따라 골라 쓰는 한 함수다.
        let shape = |d: &DefId| (self.def(*d).types, &self.def(*d).sign, only(d));
        if all.len() < 2 || all.iter().all(|d| shape(d) == shape(&all[0])) {
            return (all, one);
        }
        (vec![all[0]], false)
    }

    /// C++의 `std::move(x)`에서 x.
    fn moved(&self, f: usize, r: &'a Ref) -> Option<&'a Expr> {
        let std = matches!(&r.recv, Some(Expr::Path(p)) if p == "std::");
        (self.files[f].lang.name == "cpp"
            && std
            && matches!(r.name.as_str(), "move" | "forward")
            && r.args.len() == 1)
            .then(|| &r.args[0].value)
    }

    /// C 계열의 식이 포인터인가. 모르면 `None`이다.
    fn points(&self, f: usize, e: &Expr, depth: usize) -> Option<bool> {
        if depth > 4 {
            return None;
        }
        let star = |s: &str| {
            let open = s.find('<').unwrap_or(s.len());
            let close = s.rfind('>').map_or(open, |i| i + 1);
            (!s.is_empty() && !s.contains("auto"))
                .then(|| s[..open].contains('*') || s[close.max(open)..].contains('*'))
        };
        match e {
            Expr::Slot(i, rest) if rest.is_empty() => {
                let s = &self.files[f].facts.slots[*i];
                s.ty.is_some().then(|| self.slot_points(f, *i))
            }
            // `x.ps`, `this->ps`
            Expr::Slot(i, rest) => {
                let (head, last) = rest.rsplit_once('.').unwrap_or(("", rest));
                let t = self.eval(f, 0, &Expr::Slot(*i, head.to_owned()), 1);
                let of = t.ours.first().filter(|_| t.ours.len() == 1)?;
                let (g, i, _) = self.field_at(&Owner::Type(self.main(of)), last)?;
                let x = &self.files[g].facts.fields[i];
                let array = x.ty.as_deref().is_some_and(|t| t.starts_with("[]"));
                star(&x.written).filter(|_| !array)
            }
            Expr::Item(x) => match &**x {
                Expr::Slot(i, rest) if rest.is_empty() => {
                    let s = &self.files[f].facts.slots[*i];
                    (s.pointer && s.ty.is_some()).then_some(s.each)
                }
                _ => None,
            },
            Expr::Call(i) => {
                let r = &self.files[f].facts.refs[*i];
                // `new A(1)`
                if r.made && !r.lit {
                    return Some(true);
                }
                let o = self.outcome(f, *i, 1);
                let of = |d: &DefId| match self.def(*d).kind.holds_methods() {
                    true => Some(false),
                    false => star(&self.def(*d).written),
                };
                let first = of(o.targets.first()?)?;
                (o.targets.iter().all(|d| of(d) == Some(first))).then_some(first)
            }
            // `c ? p : 0`의 0은 빈 포인터다.
            Expr::Either(all) => {
                let zero = |e: &&Expr| !matches!(e, Expr::Type(_) | Expr::Unknown);
                let mut all = all.iter().filter(zero);
                let first = self.points(f, all.next()?, depth + 1)?;
                all.all(|e| self.points(f, e, depth + 1) == Some(first))
                    .then_some(first)
            }
            // 표준 C의 `FILE*`
            Expr::Path(p) => {
                let p = p.strip_prefix("std::").unwrap_or(p);
                matches!(p, "stdin" | "stdout" | "stderr").then_some(true)
            }
            // `p + 1`
            Expr::Field(x, op) if op == "+()" => self.points(f, x, depth + 1).filter(|p| *p),
            // `a == b`
            Expr::Field(_, op) if op.ends_with("=()") || matches!(&**op, "<()" | ">()") => {
                Some(false)
            }
            _ => None,
        }
    }

    /// 포인터로 넘긴 `i`째 인자를 포인터 매개변수 `p`에 넣을 수 있는가. 가리키는 타입이 다르면 넣지 못한다.
    fn points_to(&self, f: usize, r: &Ref, i: usize, d: DefId, p: usize) -> bool {
        // 배열은 첫 원소의 포인터가 된다.
        let first = |t: Types| match &t.inner {
            Some(x) if t.names.contains("[]") => Types::clone(x),
            _ => t,
        };
        let of = first(self.shallow(f, r.place, &r.args[i].value));
        let Some(to) = self.takes_type(d, p).map(first) else {
            return true;
        };
        let vague = |t: &Types| t.unknown || t.guessed || *t == Types::default();
        let number = |t: &Types| t.names.iter().any(|n| prim(n).is_some());
        if vague(&of) || vague(&to) || to.names.contains("void") {
            return true;
        }
        match (of.ours.is_empty(), to.ours.is_empty()) {
            (false, false) => self.fits("c", &to, &of) != Some(false),
            (false, true) => !number(&to),
            (true, false) => !number(&of),
            (true, true) => !number(&of) || !number(&to) || self.exact(false, &to, &of),
        }
    }

    /// C++의 `enum`(`enum class`가 아닌 것)의 값이 먼저 바뀌는 수 타입.
    fn promoted(&self, t: &Types) -> Option<&'a str> {
        // 작은 정수는 `int`로, `float`는 `double`로 바꾸는 것이 먼저다.
        if t.ours.is_empty() && t.names.len() == 1 {
            return match t.names.first()?.as_str() {
                "#b" | "bool" | "char" | "signedchar" | "unsignedchar" | "short"
                | "unsignedshort" | "int8_t" | "uint8_t" | "int16_t" | "uint16_t" => Some("int"),
                "float" => Some("double"),
                _ => None,
            };
        }
        let mut to = None;
        for d in &t.ours {
            let def = self.def(*d);
            if !matches!(def.kind, DefKind::Enum | DefKind::Type) {
                return None;
            }
            let mut all = self.files[d.0].facts.fields.iter();
            let one = all.find(|x| {
                x.place == def.place
                    && x.ty.as_ref() == Some(&def.name)
                    && x.written.starts_with("enum")
            })?;
            let base = match one.written.trim_start_matches("enum").trim() {
                "" | "char" | "short" | "signed char" | "unsigned char" | "unsigned short" => "int",
                b if b.contains("int8") || b.contains("int16") => "int",
                b => b,
            };
            if to.is_some_and(|t| t != base) {
                return None;
            }
            to = Some(base);
        }
        to
    }

    /// C의 매크로가 받은 것을 그대로 내놓으면 그 받은 것.
    fn unwrapped(&self, f: usize, e: &Expr, depth: usize) -> Option<Expr> {
        let Expr::Call(i) = e else { return None };
        let r = &self.files[f].facts.refs[*i];
        let passes = |name: &str| {
            let all = self.by_name.get(&("c", canon("c", name)))?;
            let mut all = all.iter().filter(|d| self.def(**d).kind == DefKind::Macro);
            let k = self.def(*all.next()?).same.clone()?;
            all.all(|d| self.def(*d).same.as_ref().is_some_and(|s| s.0 == k.0))
                .then_some(k)
        };
        let (k, mut by) = passes(&r.name).filter(|_| r.recv.is_none())?;
        for _ in 0..4 {
            if by.is_empty() {
                break;
            }
            by = passes(&by)?.1;
        }
        let v = &r.args.get(k)?.value;
        match depth < 4 {
            true => self.unwrapped(f, v, depth + 1).or_else(|| Some(v.clone())),
            false => None,
        }
    }

    /// C++의 식이 가리키는 것을 바꿀 수 없는가(`const A*`, `const A&`). 모르면 `None`이다.
    fn frozen(&self, f: usize, r: &Ref, e: &Expr, depth: usize) -> Option<bool> {
        if depth > 6 {
            return None;
        }
        let facts = &self.files[f].facts;
        let me = || {
            let from = r.from?;
            Some(facts.defs[from].sign.first().is_some_and(|s| s == "const"))
        };
        match e {
            Expr::Path(p) if p == "self" => me(),
            Expr::Slot(i, rest) if rest.is_empty() => {
                let s = &facts.slots[*i];
                let ty = s.ty.as_deref().unwrap_or("");
                let alias = self.pointer_alias(f, s.place, ty);
                match &s.values[..] {
                    // `Ref`가 `A*`면 `const Ref`로 가리키는 것은 바꿀 수 있다.
                    _ if alias.is_some() => pointee_const(alias?)?,
                    _ if s.fixed => Some(true),
                    _ if s.ty.is_some() => Some(false),
                    [v] => self.frozen(f, r, v, depth + 1),
                    _ => None,
                }
            }
            Expr::Call(i) => {
                let o = self.outcome(f, *i, depth + 1);
                if !o.certain || o.targets.is_empty() {
                    return None;
                }
                let of = |d: &DefId| match self.def(*d).kind.holds_methods() {
                    true => Some(false),
                    // 값을 돌려주면 새것이라 바꿀 수 있다.
                    false => pointee_const(&self.def(*d).written).map(|b| b.unwrap_or(false)),
                };
                let first = of(&o.targets[0])?;
                (o.targets.iter().all(|d| of(d) == Some(first))).then_some(first)
            }
            Expr::Path(_) | Expr::Slot(..) | Expr::Field(..) => {
                let (of, name) = split_last(e).unwrap_or_else(|| match e {
                    Expr::Path(p) => (Expr::Path("self".into()), p.clone()),
                    e => (e.clone(), String::new()),
                });
                let t = match &of {
                    Expr::Path(p) if p == "self" => self.myself(f, r.place),
                    of => self.shallow(f, r.place, of),
                };
                let (g, i, _) = (t.ours.iter())
                    .find_map(|d| self.field_at(&Owner::Type(self.main(d)), &name))?;
                let x = &self.files[g].facts.fields[i];
                match pointee_const(&x.written)? {
                    Some(b) => Some(b),
                    // 값으로 든 칸은 담은 객체를 따른다.
                    None => self.frozen(f, r, &of, depth + 1),
                }
            }
            _ => None,
        }
    }

    /// C++에서 같은 타입을 `const A&`, `A&`, `A&&`, `const A*`, `A*`로 달리 받는 오버로드들 가운데 넘긴 것에 맞는 것.
    fn by_reference(&self, f: usize, all: Vec<DefId>, r: &Ref, on_type: bool) -> Vec<DefId> {
        let mut all = all;
        for (i, a) in r.args.iter().enumerate() {
            // 받는 타입의 글자와 그 이름.
            let takes = |d: &DefId| -> Option<(String, Types)> {
                let def = self.def(*d);
                let p = self.param_for(def, d.0, r, i, on_type)?;
                let at = def.params.iter().position(|x| *x == p)?;
                let sign = &def.sign[def.sign.len() - def.params.len() + at];
                let free = |g: &String| hands::mentions(sign, g);
                if def.generics.iter().any(free) {
                    return None;
                }
                // 서명은 빈칸을 빼고 적는다(`constA&`, `Aconst&`).
                let ty = self.files[d.0].facts.slots[p].ty.as_deref().unwrap_or("");
                if let Some(text) = self.pointer_alias(d.0, def.inside, ty) {
                    return Some((text.to_owned(), self.takes_type(*d, p)?));
                }
                let head = sign
                    .strip_prefix("const")
                    .filter(|_| !ty.starts_with("const"));
                let sign = head.map_or_else(|| sign.clone(), |s| format!("const {s}"));
                let sign = sign
                    .replace("const&", " const&")
                    .replace("const*", " const*");
                Some((sign, self.takes_type(*d, p)?))
            };
            if let Some(keep) = self.by_category(f, &all, r, i) {
                let mut keep = keep.into_iter();
                all.retain(|_| keep.next() == Some(true));
                continue;
            }
            let to: Option<Vec<(String, Types)>> = all.iter().map(takes).collect();
            let Some(to) = to else { continue };
            let known = |t: &Types| t.has_ours() || t.names.len() == 1;
            if to.len() < 2 || !known(&to[0].1) || to.iter().any(|t| t.1 != to[0].1) {
                continue;
            }
            let temp = |s: &str| s.ends_with("&&");
            let plain = |s: &str| s.ends_with('&') && !temp(s);
            let mut keep: Option<Vec<bool>> = None;
            if to.iter().any(|t| temp(&t.0)) && to.iter().any(|t| plain(&t.0)) {
                let have = self.shallow(f, r.place, &a.value);
                let same = !have.unknown
                    && !have.guessed
                    && have.ours == to[0].1.ours
                    && have.names == to[0].1.names;
                let other = !have.unknown && !have.guessed && have != Types::default() && !same;
                let new = match &a.value {
                    Expr::Lit(_) => Some(true),
                    Expr::Call(i) if self.moved(f, &self.files[f].facts.refs[*i]).is_some() => {
                        // `std::forward<T>(x)`는 받은 대로 넘긴다.
                        (self.files[f].facts.refs[*i].name == "move").then_some(true)
                    }
                    Expr::Call(i) => {
                        let o = self.outcome(f, *i, 1);
                        // 어느 생성자인지 몰라도 새로 만든 것이다.
                        let made = |d: &DefId| {
                            let def = self.def(*d);
                            def.kind.holds_methods()
                                || (self.owner_of(*d)).is_some_and(|t| self.def(t).name == def.name)
                        };
                        let one = o
                            .targets
                            .first()
                            .filter(|_| o.certain && o.targets.len() == 1);
                        match one {
                            _ if !o.targets.is_empty() && o.targets.iter().all(made) => Some(true),
                            one => one.map(|d| !self.def(*d).written.ends_with('&')),
                        }
                    }
                    // 타입이 달라 새로 만든 것을 넘긴다.
                    _ if other => Some(true),
                    Expr::Slot(..) | Expr::Path(_) | Expr::Field(..) if same => Some(false),
                    _ => None,
                };
                keep = new.map(|n| to.iter().map(|t| temp(&t.0) == n).collect());
            }
            let by_const = |s: &str| pointee_const(s).flatten();
            if keep.is_none()
                && to.iter().all(|t| by_const(&t.0).is_some())
                && to.iter().any(|t| by_const(&t.0) != by_const(&to[0].0))
                && let Some(want) = self.frozen(f, r, &a.value, 0)
            {
                keep = Some(to.iter().map(|t| by_const(&t.0) == Some(want)).collect());
            }
            if let Some(keep) = keep.filter(|k| k.contains(&true)) {
                let mut keep = keep.into_iter();
                all.retain(|_| keep.next() == Some(true));
            }
        }
        all
    }

    /// C++의 `Box<T>&`와 `Box<T>&&`처럼 형 매개변수를 담은 같은 타입을 받는 것 가운데, 이름을 적은 값은 앞의 것이 받는다.
    /// `T&&`는 무엇이든 받으므로 보지 않는다.
    fn by_category(&self, f: usize, all: &[DefId], r: &Ref, i: usize) -> Option<Vec<bool>> {
        if self.files[f].lang.name != "cpp" || all.len() < 2 {
            return None;
        }
        let Expr::Slot(slot, rest) = &r.args[i].value else {
            return None;
        };
        let signs: Vec<&str> = all
            .iter()
            .map(|d| {
                let def = self.def(*d);
                let p = self.param_for(def, d.0, r, i, false)?;
                let at = def.params.iter().position(|x| *x == p)?;
                let sign = &def.sign[def.sign.len() - def.params.len() + at];
                let free = def.generics.iter().any(|g| hands::mentions(sign, g));
                (free && sign.contains('<')).then_some(sign.as_str())
            })
            .collect::<Option<_>>()?;
        let base = |s: &str| {
            let s = s.trim_end_matches('&');
            s.strip_prefix("const").unwrap_or(s).to_owned()
        };
        let temp = |s: &str| s.ends_with("&&");
        let plain = |s: &str| s.ends_with('&') && !temp(s);
        if !signs.iter().all(|s| temp(s) || plain(s))
            || signs.iter().all(|s| temp(s) == temp(signs[0]))
            || signs.iter().any(|s| base(s) != base(signs[0]))
        {
            return None;
        }
        // 형 인자를 적어 부르면 타입이 달라 새로 만든 것을 넘길 수 있다(`forward<A>(b)`).
        let given = r.given.first();
        let ty = self.files[f].facts.slots[*slot].ty.as_deref();
        let same = given.zip(ty).is_some_and(|(g, t)| {
            rest.is_empty() && g.trim_end_matches('&') == t.trim_start_matches('\'')
        });
        (same || r.types == 0).then(|| signs.iter().map(|s| plain(s)).collect())
    }

    /// C++의 `enable_if`가 이 인자들에서 참인가. 조건이 없으면 참이고, 정할 수 없으면 `None`이다.
    fn enabled(&self, f: usize, d: DefId, r: &Ref, args: &[Types]) -> Option<bool> {
        let def = self.def(d);
        let first = def.sign.len() - def.params.len();
        let back: String = def.written.split_whitespace().collect();
        let texts = || def.sign.iter().chain([&back, &def.wants]);
        let all: Vec<&str> = texts().flat_map(|t| traits::needs(t)).collect();
        if all.is_empty() {
            let free = def.wants.is_empty()
                && def.sign[..first]
                    .iter()
                    .all(|s| matches!(s.as_str(), "const" | "explicit"));
            return free.then_some(true);
        }
        let ty = |t: &str| {
            let (i, a) = args.iter().enumerate().find(|(i, _)| {
                let p = self.param_for(def, d.0, r, *i, false);
                let at = p.and_then(|p| def.params.iter().position(|x| *x == p));
                at.is_some_and(|a| {
                    let s = def.sign[first + a].trim_end_matches('&');
                    s.strip_prefix("const").unwrap_or(s) == t
                })
            })?;
            let value = &r.args[i];
            // `"a"`는 배열이고, 값으로 받으면 포인터가 된다.
            if let Expr::Lit(Lit::Str) = value.value {
                let p = self.param_for(def, d.0, r, i, false)?;
                let at = def.params.iter().position(|x| *x == p)?;
                let kind = match def.sign[first + at].ends_with('&') {
                    true => traits::Kind::Array,
                    false => traits::Kind::Pointer,
                };
                return Some((kind, String::new()));
            }
            if value.points > 0
                || value.points == 0 && self.points(f, &value.value, 0) == Some(true)
            {
                return Some((traits::Kind::Pointer, String::new()));
            }
            self.trait_kind(a)
        };
        let all: Vec<Option<bool>> = all
            .iter()
            .map(|c| traits::holds(c, &ty, &|name, kind| self.detects(d, name, kind)))
            .collect();
        if all.contains(&Some(false)) {
            return Some(false);
        }
        all.iter().all(Option::is_some).then_some(true)
    }

    /// 우리 코드에 적은 조건이 이 갈래의 타입에서 참인가. `struct has_x : false_type`과
    /// `struct has_x<T, void_t<decltype(T::x())>> : true_type`이면, 클래스가 아닌 T에는 `T::x`가 없어 거짓이다.
    fn detects(&self, d: DefId, name: &str, kind: traits::Kind) -> Option<bool> {
        use traits::Kind;
        if matches!(kind, Kind::Class | Kind::Enum) {
            return None;
        }
        let path: Vec<&str> = name.split("::").collect();
        let first = self.type_place(d.0, self.def(d).inside, &path, false, name);
        let one = *first.ours.first()?;
        let of = self.def(one);
        let (g, facts) = (one.0, &self.files[one.0].facts);
        let same = |x: &Def| x.name == of.name && x.place == of.place && x.kind.holds_methods();
        let all = (0..facts.defs.len()).filter(|i| same(&facts.defs[*i]));
        let (main, special): (Vec<usize>, Vec<usize>) =
            all.partition(|i| self.def((g, *i)).only.is_empty());
        let inside = |i: usize| facts.refs.iter().filter(move |r| r.from == Some(i));
        let no = main
            .iter()
            .any(|i| inside(*i).any(|r| r.kind == RefKind::Extends && r.name == "false_type"));
        let asks = |i: &usize| {
            let own = &self.def((g, *i)).generics;
            inside(*i).any(|r| match &r.recv {
                Some(Expr::Path(p)) => own.iter().any(|t| p.strip_suffix("::") == Some(t)),
                _ => false,
            })
        };
        (no && !special.is_empty() && special.iter().all(asks)).then_some(false)
    }

    /// `<type_traits>`가 가르는 갈래와 이름.
    fn trait_kind(&self, t: &Types) -> Option<(traits::Kind, String)> {
        use traits::Kind;
        if t.unknown || t.guessed {
            return None;
        }
        if !t.ours.is_empty() {
            let is = |k: fn(DefKind) -> bool| t.ours.iter().all(|d| k(self.def(*d).kind));
            return if is(|k| k == DefKind::Enum) {
                Some((Kind::Enum, String::new()))
            } else if is(|k| matches!(k, DefKind::Class | DefKind::Struct)) {
                Some((Kind::Class, String::new()))
            } else {
                None
            };
        }
        let name = t.names.first().filter(|_| t.names.len() == 1)?;
        let long = ["ptrdiff_t", "intptr_t", "ssize_t", "intmax_t"];
        if long.contains(&name.as_str()) {
            return Some((Kind::Int, name.clone()));
        }
        let kind = match prim(name)? {
            _ if name.starts_with('#') && name != "#b" => return None,
            Prim::Bool => Kind::Bool,
            Prim::Str => Kind::Class,
            Prim::Num if matches!(name.as_str(), "float" | "double" | "longdouble") => Kind::Float,
            Prim::Num => Kind::Int,
        };
        let name = if name == "#b" { "bool" } else { name };
        Some((kind, name.to_owned()))
    }

    /// C#의 `where T : struct`, `where T : class`를 이 인자들이 지키는가. 모르면 지키는 것으로 본다.
    fn allows(&self, d: DefId, r: &Ref, args: &[Types]) -> bool {
        let def = self.def(d);
        let rules = &def.sign[..def.sign.len() - def.params.len()];
        rules.iter().all(|rule| {
            let Some((name, rule)) = rule.strip_prefix("where").and_then(|w| w.split_once(':'))
            else {
                return true;
            };
            let value = match rule.split(',').next() {
                Some("struct" | "unmanaged") => true,
                Some("class" | "class?") => false,
                Some(base) => {
                    let base = self.type_named(d.0, def.inside, base);
                    return base.ours.is_empty()
                        || args.iter().enumerate().all(|(i, a)| {
                            let p = self.param_for(def, d.0, r, i, false);
                            let ty = p.and_then(|p| self.files[d.0].facts.slots[p].ty.as_deref());
                            ty.map(|t| t.trim_start_matches('\'')) != Some(name)
                                || a.unknown
                                || a.guessed
                                || *a == Types::default()
                                || self.has_base(a, &base)
                        });
                }
                None => return true,
            };
            args.iter().enumerate().all(|(i, a)| {
                let p = self.param_for(def, d.0, r, i, false);
                let ty = p.and_then(|p| self.files[d.0].facts.slots[p].ty.as_deref());
                if ty.map(|t| t.trim_start_matches('\'')) != Some(name) || a.unknown || a.guessed {
                    return true;
                }
                let is_value = if let Some(x) = a.ours.first() {
                    Some(matches!(self.def(*x).kind, DefKind::Struct | DefKind::Enum))
                } else {
                    a.names.iter().find_map(|n| prim(n)).map(|p| p != Prim::Str)
                };
                is_value.is_none_or(|v| v == value)
            })
        })
    }

    /// 이 값의 타입이 그 타입이거나 그것을 상속했는가.
    fn has_base(&self, t: &Types, base: &Types) -> bool {
        let mains: BTreeSet<DefId> = base.ours.iter().map(|d| self.main(d)).collect();
        !t.ours.is_empty()
            && t.ours.iter().all(|d| {
                let line = self.line(*d);
                line.iter().any(|(u, _)| mains.contains(&self.main(u)))
            })
    }

    /// 부르는 쪽의 조건(`cfg(unix)`, `x_linux.go`)과 함께 참일 수 없는 것을 뺀다.
    fn same_condition(&self, f: usize, r: &Ref, all: Vec<DefId>) -> Vec<DefId> {
        let of = |x: usize, d: Option<usize>| {
            let facts = &self.files[x].facts;
            let own = d.and_then(|d| facts.defs[d].target.as_deref());
            target::both(self.targets[x].as_deref(), own)
        };
        let Some(me) = of(f, r.from) else { return all };
        let kept: Vec<DefId> = all
            .iter()
            .copied()
            .filter(|d| !of(d.0, Some(d.1)).is_some_and(|c| target::apart(&me, &c)))
            .collect();
        kept
    }

    /// Java의 함수형 인터페이스(선언만 한 메서드가 하나인 것)를 받는 칸이면 그 메서드의 매개변수 수.
    fn single(&self, d: DefId, p: usize) -> Option<usize> {
        if self.files[d.0].lang.name != "java" {
            return None;
        }
        let t = self.takes_type(d, p)?;
        let of = t.ours.first().filter(|_| t.ours.len() == 1)?;
        if self.def(*of).kind != DefKind::Interface {
            return None;
        }
        let line = self.line(*of);
        let mut bare = (line.iter())
            .filter_map(|(u, _)| self.members.get(&Owner::Type(*u)))
            .flat_map(|m| m.values().flatten())
            .filter(|(x, _)| self.def(*x).bare);
        let one = bare.next()?;
        bare.next().is_none().then(|| self.def(one.0).params.len())
    }

    /// 그 자리에 적은 람다가 받는 인자의 수가 매개변수에 적은 함수 타입과 같은가.
    fn same_arity(&self, d: DefId, r: &Ref, on_type: bool) -> bool {
        let def = self.def(d);
        let first = def.sign.len() - def.params.len();
        r.args.iter().enumerate().all(|(i, a)| {
            let Some(have) = a.arity else {
                return true;
            };
            let at = self.param_for(def, d.0, r, i, on_type);
            let at = at.and_then(|p| def.params.iter().position(|x| *x == p));
            let want = at.and_then(|x| {
                let p = def.params[x];
                let written = def.sign[first + x].as_str();
                let csharp = self.files[d.0].lang.name == "csharp";
                if csharp && written.rsplit('.').next() == Some("Action") {
                    return Some(0);
                }
                written_arity(written).or_else(|| self.single(d, p))
            });
            // Kotlin의 `{ "m" }`는 받는 것이 하나여도 `it`을 쓰지 않은 것이다.
            let unused = self.files[d.0].lang.name == "kotlin" && have == 0;
            want.is_none_or(|w| w == have || unused && w == 1)
        })
    }

    /// 이 인자들로 부를 수 있는가. 모르는 것은 부를 수 있는 것으로 본다.
    fn applies(&self, f: usize, d: DefId, r: &Ref) -> bool {
        let def = self.def(d);
        self.takes(&d, r.args.len())
            && self.same_arity(d, r, false)
            && r.args.iter().enumerate().all(|(i, a)| {
                let ty = self
                    .param_for(def, d.0, r, i, false)
                    .and_then(|p| self.files[d.0].facts.slots[p].ty.as_ref());
                if self.is_any(f, &a.value) {
                    return ty.is_none_or(|t| t.starts_with('\''));
                }
                ty.is_none_or(|t| {
                    let arg = self.shallow(f, r.place, &a.value);
                    self.accepts(self.family(d.0), &self.type_named(d.0, def.inside, t), &arg)
                })
            })
    }

    /// 매개변수 `p`에 넣을 수 있는 것의 타입. Swift의 `@autoclosure () -> T`에는 T를 적는다.
    /// 인자 `arg`를 받는 자리의 타입. C#의 `params A[] all`에 배열이 아닌 것을 넘기면 A다.
    fn takes_for(&self, d: DefId, p: usize, arg: &Types) -> Option<Types> {
        let to = self.takes_type(d, p)?;
        let def = self.def(d);
        let one = self.files[d.0].lang.name == "csharp"
            && def.variadic
            && def.params.last() == Some(&p)
            && !arg.names.contains("[]");
        match &to.inner {
            Some(of) if one => Some(Types::clone(of)),
            _ => Some(to),
        }
    }

    fn takes_type(&self, d: DefId, p: usize) -> Option<Types> {
        let def = self.def(d);
        let first = def.sign.len() - def.params.len();
        let sign = def
            .params
            .iter()
            .position(|x| *x == p)
            .map(|i| &def.sign[first + i]);
        let auto = sign.filter(|s| s.contains("@autoclosure"));
        let ty = match auto.and_then(|s| s.split_once("->")) {
            Some((_, t)) => super::lang::type_name(t)?,
            None => self.files[d.0].facts.slots[p].ty.clone()?,
        };
        Some(self.type_named(d.0, def.inside, &ty))
    }

    /// `object`라고 적은 변수인가.
    fn is_any(&self, f: usize, e: &Expr) -> bool {
        matches!(self.files[f].lang.name, "csharp" | "java" | "scala")
            && matches!(e, Expr::Slot(i, rest) if rest.is_empty() && self.files[f].facts.slots[*i].any)
    }

    /// C++에서 받는 타입의 글자가 `told`인 선언이 이 정의의 것인가. 이름공간은 선언과 몸통에서 달리 적는다.
    fn is_told(&self, d: DefId, told: &[String]) -> bool {
        let def = self.def(d);
        let sign = &def.sign[def.sign.len() - def.params.len()..];
        let plain = |s: &str| {
            let mut out = String::new();
            for part in s.split_inclusive("::") {
                match part.strip_suffix("::") {
                    Some(p) => {
                        let keep = p.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_');
                        out.push_str(keep);
                        if p.starts_with("const") {
                            out.push_str("const");
                        }
                    }
                    None => out.push_str(part),
                }
            }
            // 값에 붙인 `const`는 선언과 몸통에서 달라도 같은 함수다. 배열로 적은 것은 포인터다.
            if let Some((head, _)) = out.split_once('[') {
                out = format!("{head}*");
            }
            if !out.contains(['*', '&', '<']) {
                out = out.replace("const", "");
            }
            out
        };
        told.len() == sign.len() && told.iter().zip(sign).all(|(a, b)| plain(a) == plain(b))
    }

    /// `all` 가운데 C++ 파일 `f`에서 선언만 보이는 함수. 정의를 적은 파일은 넣지 않아도 부른다.
    fn told(&self, f: usize, all: &[DefId]) -> Vec<DefId> {
        if self.files[f].lang.name != "cpp" {
            return Vec::new();
        }
        let opened = |g: usize| g == f || self.open[f].iter().any(|o| o.file == g);
        let sign = |d: &DefId| {
            let def = self.def(*d);
            &def.sign[def.sign.len() - def.params.len()..]
        };
        all.iter()
            .copied()
            .filter(|d| {
                let def = self.def(*d);
                if def.kind != DefKind::Function || def.private || opened(d.0) {
                    return false;
                }
                // 다른 파일에도 같은 것이 있으면 어느 것을 넣어 빌드하는지 모른다.
                let near = |x: &DefId| self.shares(f, &def.name, x.0);
                let again = |x: &DefId| x.0 != d.0 && sign(x) == sign(d) && (near(x) || !near(d));
                let views = self.open[f].iter().map(|o| o.file).chain([f]);
                let mut told = views.filter_map(|g| self.told[g].get(def.name.as_str()));
                !all.iter().any(again) && told.any(|t| t.iter().any(|s| self.is_told(*d, s)))
            })
            .collect()
    }

    /// 인자 `n`개로 부를 수 있는가.
    fn takes(&self, d: &DefId, n: usize) -> bool {
        let def = self.def(*d);
        let most = def.params.len() - def.later;
        let least = |d: &Def| most.saturating_sub(d.optional);
        // Scala의 `f(1)(s)`는 이어진 목록까지 다 넘긴 것이다.
        if def.later > 0 && n == def.params.len() {
            return true;
        }
        if n >= least(def) && (n <= most || def.variadic) {
            return true;
        }
        // C++은 기본값을 선언에만 적는다. 이름공간은 선언과 몸통에서 달리 적는다.
        if self.files[d.0].lang.name == "cpp" && n <= most {
            let class = self.owner_of(*d).map(|t| self.def(t).name.as_str());
            let all = self.defaults.get(&(class, def.name.as_str()));
            let mut all = all.into_iter().flatten();
            return all.any(|(s, k)| n + k >= most && self.is_told(*d, s));
        }
        // Kotlin에서 다시 정의한 함수는 기본값을 적지 못하고 부모의 것을 물려받는다.
        self.files[d.0].lang.name == "kotlin"
            && n <= most
            && self.owner_of(*d).is_some_and(|t| {
                let line = self.line(self.main(&t));
                line.iter().skip(1).any(|(u, _)| {
                    let all = self
                        .members
                        .get(&Owner::Type(*u))
                        .and_then(|m| m.get(&def.name));
                    all.into_iter()
                        .flatten()
                        .any(|(p, _)| n >= least(self.def(*p)) && self.overrides(*d, *p))
                })
            })
    }

    /// Ruby에서 이 타입이나 그 부모가 `attr_reader` 따위로 이 이름을 만들었는가.
    fn reads(&self, t: DefId, name: &str) -> bool {
        self.line(t).iter().any(|(u, _)| {
            let all = self.fields.get(&Owner::Type(*u)).and_then(|m| m.get(name));
            all.into_iter().flatten().any(|((g, i), _)| {
                let x = &self.files[*g].facts.fields[*i];
                x.ty.is_none() && x.value == Expr::Unknown
            })
        })
    }

    /// 부를 수 있는 멤버. Kotlin은 인자 수가 맞는 멤버가 없으면 이름이 같은 확장 함수를 부른다.
    fn callable(
        &self,
        f: usize,
        t: DefId,
        r: &Ref,
        on_type: Option<bool>,
    ) -> Option<(Vec<DefId>, bool)> {
        let lang = self.files[t.0].lang.name;
        // Dart에서 `_`로 시작하는 멤버는 적은 라이브러리에서만 보인다.
        if lang == "dart" && r.name.starts_with('_') {
            return self.line(t).iter().find_map(|(u, s)| {
                let all = self.members.get(&Owner::Type(*u))?.get(&r.name)?;
                let all: Vec<DefId> = (all.iter().map(|x| x.0))
                    .filter(|d| self.one_library(f, d.0))
                    .collect();
                (!all.is_empty()).then_some((all, *s))
            });
        }
        let (mut all, mut sure) = self.overloaded(t, &r.name, on_type)?;
        // C#에서 인터페이스에만 있는 메서드는 클래스의 값으로 부를 수 없다.
        if lang == "csharp" && self.def(t).kind != DefKind::Interface {
            let face = |d: &DefId| {
                self.owner_of(*d)
                    .is_some_and(|o| self.def(o).kind == DefKind::Interface)
            };
            if all.iter().all(face) {
                let name = canon(self.family(t.0), &r.name);
                let up = self.line(t).iter().find_map(|(u, s)| {
                    let more = self.members.get(&Owner::Type(*u))?.get(&name)?;
                    let more: Vec<DefId> =
                        more.iter().map(|(d, _)| *d).filter(|d| !face(d)).collect();
                    (!more.is_empty()).then_some((more, *s))
                });
                (all, sure) = up?;
            }
        }
        // C#은 자기 타입의 것으로 부를 수 없을 때만 상속한 것을 본다. 인터페이스는 조상마다 따로 본다.
        // 인자에서 형 인자를 알 수 없으면 적지 않고 부를 수 없다.
        let fits = |d: &DefId| {
            let def = self.def(*d);
            let params = &def.sign[def.sign.len() - def.params.len()..];
            let told = |g: &String| params.iter().any(|s| hands::mentions(s, g));
            self.applies(f, *d, r)
                && match r.types {
                    0 => def.types == 0 || def.generics.iter().all(told),
                    n => def.types == n,
                }
        };
        if lang == "csharp" && !all.iter().any(fits) {
            let name = canon(self.family(t.0), &r.name);
            for (u, s) in self.line(t).iter() {
                let more = self
                    .members
                    .get(&Owner::Type(*u))
                    .and_then(|m| m.get(&name));
                let more: Vec<DefId> = more.into_iter().flatten().map(|(d, _)| *d).collect();
                if more.iter().any(|d| !all.contains(d) && fits(d)) {
                    return Some((more, *s));
                }
            }
        }
        if self.files[t.0].lang.name == "kotlin" {
            all.retain(|d| self.takes(d, r.args.len()));
        }
        (!all.is_empty()).then_some((all, sure))
    }

    /// Dart의 두 파일이 `part`로 나눠 적은 한 라이브러리인가.
    fn one_library(&self, f: usize, g: usize) -> bool {
        let holds = |a: usize, b: usize| self.open[a].iter().any(|o| o.file == b && o.public);
        let joined = |a: usize, b: usize| holds(a, b) && holds(b, a);
        f == g
            || joined(f, g)
            || (self.open[f].iter()).any(|o| joined(f, o.file) && joined(o.file, g))
    }

    /// 이 이름의 메서드들. 같은 것을 부른 곳마다 다시 모으지 않는다.
    fn overloaded(
        &self,
        t: DefId,
        name: &str,
        on_type: Option<bool>,
    ) -> Option<(Vec<DefId>, bool)> {
        let at = (t, name.to_owned(), on_type);
        if let Some(found) = self.overloads.borrow().get(&at) {
            return found.clone();
        }
        let found = self.all_overloads(t, name, on_type);
        if !self.members.is_empty() {
            self.overloads.borrow_mut().insert(at, found.clone());
        }
        found
    }

    fn all_overloads(
        &self,
        t: DefId,
        name: &str,
        on_type: Option<bool>,
    ) -> Option<(Vec<DefId>, bool)> {
        let kind = on_type.and_then(|on| self.member_of(t, name, Some(on)));
        let (mut all, mut sure) = kind.or_else(|| self.member(t, name))?;
        let lang = self.files[t.0].lang.name;
        // 이 언어들은 상속한 오버로드도 함께 놓고 가장 꼭 맞는 것을 고른다. 다시 정의한 것은 뺀다.
        if matches!(lang, "java" | "scala" | "kotlin" | "swift" | "objc") {
            let key = canon(self.family(t.0), name);
            let own = all.clone();
            let mut seen: HashSet<DefId> = all.iter().copied().collect();
            for (u, s) in self.line(t).iter() {
                let more = self.members.get(&Owner::Type(*u)).and_then(|m| m.get(&key));
                for (d, _) in more.into_iter().flatten() {
                    let same = own
                        .iter()
                        .any(|o| self.def(*o).on_type == self.def(*d).on_type);
                    if same && !seen.contains(d) && !all.iter().any(|x| self.overrides(*x, *d)) {
                        seen.insert(*d);
                        all.push(*d);
                        sure &= *s;
                    }
                }
            }
        }
        Some((all, sure))
    }

    /// `x`가 상속한 `d`를 다시 정의한 것인가. 매개변수의 수와 이름표와 타입이 같다.
    fn overrides(&self, x: DefId, d: DefId) -> bool {
        let (a, b) = (self.def(x), self.def(d));
        // Objective-C의 메서드는 이름표까지가 이름이다. 타입으로 나누지 않는다.
        if self.files[x.0].lang.name == "objc" {
            return a.labels == b.labels && a.params.len() == b.params.len();
        }
        if a.params.len() != b.params.len() || a.labels != b.labels && self.family(x.0) == "apple" {
            return false;
        }
        let owner = self.owner_of(d).map(|o| &self.def(o).generics);
        let ty = |d: DefId, p: usize| self.files[d.0].facts.slots[p].ty.as_deref();
        a.params.iter().zip(&b.params).all(|(p, q)| {
            // 상속하며 형 매개변수가 무엇인지 정했다.
            let free = ty(d, *q).is_some_and(|n| {
                n.starts_with('\'')
                    || owner.is_some_and(|g| g.iter().any(|g| hands::mentions(n, g)))
            });
            // Java의 형 매개변수는 `int`가 되지 못한다.
            if free
                && self.files[x.0].lang.name == "java"
                && ty(x, *p).is_some_and(|m| m.starts_with(char::is_lowercase) && prim(m).is_some())
            {
                return false;
            }
            let (Some(m), Some(n)) = (ty(x, *p), ty(d, *q)) else {
                // 무엇이든 받는 자리(`Object`)는 같은 자리끼리만 같다.
                return free || ty(x, *p).is_none() == ty(d, *q).is_none();
            };
            // Java의 `long`과 Kotlin의 `Long`은 같은 타입이다.
            let jvm = self.files[x.0].lang.name != self.files[d.0].lang.name
                && prim(last_of(m)).is_some()
                && jvm_name(last_of(m)) == jvm_name(last_of(n));
            free || m == n || last_of(m) == last_of(n) || jvm
        })
    }

    /// Kotlin의 `companion object`들.
    fn companions(&self, t: DefId) -> Vec<DefId> {
        if self.files[t.0].lang.name != "kotlin" {
            return Vec::new();
        }
        let inner = self.inner_types.get(&self.main(&t));
        let all = inner.into_iter().flat_map(HashMap::values).flatten();
        all.copied().filter(|d| self.def(*d).on_type).collect()
    }

    /// 동반 객체의 것. 대상마다 나눠 적은 타입이면 저마다 있다.
    fn in_companions(&self, f: usize, t: DefId, r: &Ref) -> Option<(Vec<DefId>, bool)> {
        let mut out: Option<(Vec<DefId>, bool)> = None;
        for c in self.companions(t) {
            if let Some((all, sure)) = self.callable(f, c, r, None) {
                let o = out.get_or_insert((Vec::new(), true));
                o.0.extend(all);
                o.1 &= sure;
            }
        }
        out
    }

    /// 이 타입이나 그 조상이 `u`를 섞었는가.
    fn mixes(&self, t: DefId, u: DefId) -> bool {
        let line = self.line(t);
        let mut all = (line.iter())
            .filter_map(|(v, _)| self.parents.get(v))
            .flatten();
        all.any(|(x, _, how)| *x == u && matches!(how, How::Mixed | How::Before))
    }

    /// Ruby에서 타입 자체에 부른 것. 타입마다 직접 적은 것이 먼저고 `extend`한 모듈의 것이 다음이다.
    fn on_class(&self, t: DefId, name: &str) -> Option<(Vec<DefId>, bool)> {
        let line = self.line(t);
        let mixed_in = |u: &DefId| self.mixes(t, *u);
        line.iter().find_map(|(u, sure)| {
            let own = self.members.get(&Owner::Type(*u)).and_then(|m| m.get(name));
            let own: Vec<DefId> = own
                .into_iter()
                .flatten()
                .map(|x| x.0)
                .filter(|d| self.def(*d).on_type)
                .collect();
            // 모듈 자신에 붙인 것은 섞은 쪽으로 오지 않는다.
            if !own.is_empty() && !mixed_in(u) {
                return Some((own, *sure));
            }
            let mixed = self.parents.get(u).into_iter().flatten().rev();
            // 섞은 모듈이 스스로 `extend`한 것은 그 모듈의 것이다. 섞은 쪽에는 `included`에서 붙인 것만 온다.
            let how = if mixed_in(u) { How::Hook } else { How::OnType };
            mixed.filter(|x| x.2 == how).find_map(|(m, s, _)| {
                self.member_of(*m, name, Some(false))
                    .map(|(d, c)| (d, c && *s && *sure))
            })
        })
    }

    /// 앞에 아무것도 없이 부른 이름이 가리킬 수 있는 것만 남긴다.
    fn callables(&self, f: usize, found: Found) -> Found {
        let Found::Defs(mut all, sure) = found else {
            return found;
        };
        match self.files[f].lang.name {
            // 별칭과 트레이트는 부를 수 없다(연관 타입 `Ok`와 `Ok(x)`).
            "rust" => all.retain(|d| {
                !matches!(
                    self.def(*d).kind,
                    DefKind::Type | DefKind::Interface | DefKind::Enum
                )
            }),
            // 인터페이스와 타입 별칭은 이름이 같은 함수나 클래스와 함께 적을 수 있다. 부르는 것은 뒤의 것이다.
            "typescript" | "tsx" => {
                let typed =
                    |d: &DefId| matches!(self.def(*d).kind, DefKind::Interface | DefKind::Type);
                if !all.iter().all(typed) {
                    all.retain(|d| !typed(d));
                }
            }
            // C에는 만드는 문법이 없다. 구조체와 함수가 이름을 함께 쓸 수 있다.
            "c" | "objc" => all.retain(|d| !self.def(*d).kind.holds_methods()),
            "cpp" if all.iter().any(|d| !self.def(*d).kind.holds_methods()) => {
                all.retain(|d| !self.def(*d).kind.holds_methods());
            }
            // 어느 대상에서는 밖의 타입에 붙인 별칭이다(`actual typealias IOException = java.io.IOException`).
            "kotlin" if all.iter().any(|d| self.def(*d).kind != DefKind::Type) => {
                all.retain(|d| self.def(*d).kind != DefKind::Type);
            }
            _ => {}
        }
        if all.is_empty() {
            Found::Nothing
        } else {
            Found::Defs(all, sure)
        }
    }

    /// 대상(OS)이 달라 함께 쓰일 수 없는 정의들이면 부르는 쪽의 대상에 맞는 것 모두.
    fn by_target(&self, f: usize, r: &Ref, all: &[DefId]) -> Option<Vec<DefId>> {
        let of = |d: &DefId| self.targets[d.0].as_deref();
        let apart = all.iter().enumerate().all(|(i, a)| {
            all[..i].iter().all(|b| {
                a.0 == b.0
                    && (self.files[a.0].lang.name != "cpp"
                        || self.def(*a).sign == self.def(*b).sign)
                    || matches!((of(a), of(b)), (Some(x), Some(y)) if x == y || target::apart(x, y))
            })
        });
        (apart && all.len() > 1).then(|| self.same_condition(f, r, all.to_vec()))
    }

    /// Kotlin 멀티플랫폼은 대상마다 폴더(`src/jvmMain`, `src/jsMain`)를 나눠 같은 함수를 적는다. 부른 쪽과 같은 대상의 것이고,
    /// 없으면 공통에 선언한 것이다. 공통 코드에서 부르면 모두다.
    fn same_target(&self, f: usize, all: Vec<DefId>) -> Vec<DefId> {
        let target = |x: usize| -> &str {
            let path = &self.files[x].path;
            let (before, after) = path
                .rsplit_once("src/")
                .or_else(|| path.rsplit_once("test/"))
                .unwrap_or(("", ""));
            let set = after.split('/').next().unwrap_or("");
            if matches!(set, "main" | "test") {
                return set;
            }
            // `jvm/src/…`, `common/test/…`처럼 대상 폴더를 바깥에 두기도 한다.
            set.strip_suffix("Main")
                .or_else(|| set.strip_suffix("Test"))
                .or_else(|| {
                    before
                        .trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .filter(|b| !b.is_empty())
                })
                .unwrap_or(set)
        };
        // Java 코드는 JVM에서만 돈다.
        let me = if self.files[f].lang.name == "java" {
            "jvm"
        } else {
            target(f)
        };
        if me == "common" {
            return all;
        }
        for want in [me, "common"] {
            let kept: Vec<DefId> = all
                .iter()
                .copied()
                .filter(|d| target(d.0) == want)
                .collect();
            if !kept.is_empty() {
                return kept;
            }
        }
        all
    }

    /// 오버로드를 가를 만큼만 보는 인자의 타입. 되풀이 계산의 앞 값을 쓴다.
    fn shallow(&self, f: usize, place: usize, e: &Expr) -> Types {
        match e {
            Expr::Lit(_) | Expr::Type(_) => self.eval(f, place, e, 0),
            Expr::Slot(i, rest) if rest.is_empty() => match &self.files[f].facts.slots[*i].ty {
                Some(t) => self.type_named(f, self.files[f].facts.slots[*i].place, t),
                None => match self.slots.old((f, *i)) {
                    // 아직 아무도 묻지 않은 변수.
                    t if t == Types::default() => peek(|| self.eval(f, place, e, MAX_DEPTH - 4)),
                    t => t,
                },
            },
            Expr::Call(i) if let Some(x) = self.moved(f, &self.files[f].facts.refs[*i]) => {
                self.shallow(f, place, x)
            }
            Expr::Call(i) => peek(|| {
                self.results.get((f, *i), MAX_DEPTH, || {
                    let o = self.calls.old((f, *i));
                    self.result(f, &self.files[f].facts.refs[*i], &o, MAX_DEPTH)
                })
            }),
            Expr::Path(p) if p == "self" => self.myself(f, place),
            Expr::Def(d, rest) if rest.is_empty() && !self.def((f, *d)).kind.holds_methods() => {
                Types::named("#f")
            }
            Expr::Path(p) => {
                // 이름으로 넘긴 함수.
                let found = match p.rsplit_once(['.', ':']) {
                    None => self.named(f, place, p),
                    Some((head, last)) => {
                        let t = self.type_named(f, place, head.trim_end_matches(':'));
                        let all = t.ours.iter().find_map(|d| self.member(*d, last));
                        all.map_or(Found::Nothing, |(d, s)| Found::Defs(d, s))
                    }
                };
                match found {
                    Found::Defs(d, true)
                        if d.iter().all(|d| {
                            matches!(self.def(*d).kind, DefKind::Function | DefKind::Method)
                        }) =>
                    {
                        Types::named("#f")
                    }
                    _ => peek(|| self.eval(f, place, e, MAX_DEPTH - 4)),
                }
            }
            Expr::Item(_) | Expr::Either(_) if self.files[f].lang.name == "cpp" => {
                peek(|| self.eval(f, place, e, MAX_DEPTH - 4))
            }
            Expr::Slot(..) | Expr::Field(..) | Expr::Object(_) => {
                peek(|| self.eval(f, place, e, MAX_DEPTH - 4))
            }
            _ => Types::unknown(),
        }
    }

    /// 매개변수의 타입이 이 인자를 받을 수 있는가. 모르면 받을 수 있는 것으로 본다.
    fn accepts(&self, family: &str, to: &Types, arg: &Types) -> bool {
        if arg.unknown || arg == &Types::default() || to.unknown || to.guessed || arg.guessed {
            return true;
        }
        let is = |t: &Types, n: &str| t.names.contains(n);
        let basic = |t: &Types| t.names.iter().any(|n| prim(n).is_some());
        // 함수를 받는 것은 함수 타입이거나 메서드 하나짜리 인터페이스다.
        if is(arg, "#f") {
            // C#의 람다는 대리자에만 넣는다. 클래스나 인터페이스는 메서드가 하나여도 받지 못한다.
            let not_delegate = |n: &String| {
                let mut c = n.chars();
                n == "Type" || c.next() == Some('I') && c.next().is_some_and(char::is_uppercase)
            };
            if family == "csharp" && (!to.ours.is_empty() || to.names.iter().any(not_delegate)) {
                return false;
            }
            let ours = to
                .ours
                .iter()
                .any(|d| matches!(self.def(*d).kind, DefKind::Interface | DefKind::Type));
            return if to.ours.is_empty() {
                !basic(to) && !is(to, "[]")
            } else {
                ours
            };
        }
        // 글자나 수는 대리자가 아니다.
        let delegate = ["Action", "Func", "Predicate", "Comparison", "EventHandler"];
        if family == "csharp"
            && (basic(arg) || is(arg, "Type"))
            && delegate.iter().any(|n| is(to, n))
        {
            return false;
        }
        if is(to, "#f") {
            return arg.ours.is_empty() && !basic(arg) && !is(arg, "[]");
        }
        // 글자나 수는 목록이 아니다. C의 글자는 `char[]`이기도 하다.
        if family != "c" && (is(to, "[]") && basic(arg) || is(arg, "[]") && basic(to)) {
            return false;
        }
        if family == "solidity"
            && to.ours.is_empty()
            && arg.ours.is_empty()
            && !to.names.is_empty()
            && !arg.names.is_empty()
        {
            return self.exact(false, to, arg) || arg.names.iter().any(|n| n.starts_with('#'));
        }
        let want: BTreeSet<Prim> = to.names.iter().filter_map(|n| prim(n)).collect();
        let have: BTreeSet<Prim> = arg.names.iter().filter_map(|n| prim(n)).collect();
        if !arg.ours.is_empty() {
            if family == "c"
                && to.ours.is_empty()
                && !arg.ours.is_empty()
                && self.promoted(arg).is_some()
            {
                return !want.contains(&Prim::Str);
            }
            return if to.ours.is_empty() {
                // 밖의 타입을 상속하지 않은 우리 타입은 밖의 타입을 받는 자리에 넣지 못한다.
                let closed = matches!(family, "jvm" | "csharp")
                    && arg.ours.iter().all(|d| {
                        // Java의 애너테이션은 적지 않아도 밖의 타입을 상속한다.
                        self.def(*d).kind != DefKind::Interface
                            && self.line(*d).iter().all(|(u, _)| {
                                let mark = |n: &String| {
                                    matches!(
                                        n.as_str(),
                                        "Serializable" | "Comparable" | "Cloneable"
                                    ) && !to.names.contains(n)
                                };
                                let all = self.outside.get(u);
                                all.is_none_or(|x| x.iter().all(mark))
                            })
                    });
                want.is_empty() && !(closed && to.foreign && !to.names.is_empty())
            } else {
                self.fits(family, to, arg) != Some(false) || self.converts(to, arg)
            };
        }
        if !to.ours.is_empty() {
            return have.is_empty() && !arg.foreign || self.converts(to, arg);
        }
        // 밖의 타입의 값은 수나 참거짓 자리에 넣지 못한다. 별칭은 이름만 다른 수일 수 있다.
        if family == "csharp" && have.is_empty() && arg.foreign && !arg.names.is_empty() {
            let plain = |p: &Prim| matches!(p, Prim::Num | Prim::Bool);
            return !want.iter().all(plain) || want.is_empty();
        }
        want.is_empty() || have.is_empty() || !want.is_disjoint(&have)
    }

    /// C++에서 우리 클래스를 받는 자리에 그 클래스가 아닌 것을 넘겼는가.
    fn turns(&self, to: &Types, arg: &Types) -> bool {
        let vague = |t: &Types| t.unknown || t.guessed || *t == Types::default();
        !vague(to)
            && !vague(arg)
            && !to.ours.is_empty()
            && match arg.ours.is_empty() {
                true => arg.names.iter().any(|n| prim(n).is_some()),
                false => self.fits("c", to, arg) == Some(false),
            }
    }

    /// C++에서 우리 클래스를 받는 자리에 넘긴 값이 인자 하나를 받는 생성자로 바뀌어 들어가는가.
    fn converts(&self, to: &Types, arg: &Types) -> bool {
        to.ours.iter().map(|d| self.main(d)).any(|t| {
            if self.files[t.0].lang.name != "cpp" {
                return false;
            }
            let def = self.def(t);
            // 무엇의 별칭인지 풀지 못했다.
            if def.kind == DefKind::Type {
                return true;
            }
            let all = (self.members.get(&Owner::Type(t))).and_then(|m| m.get(def.name.as_str()));
            all.into_iter().flatten().any(|(c, _)| {
                // `explicit`을 붙인 것은 저절로 불리지 않는다.
                let free = !self.def(*c).sign.iter().any(|s| s == "explicit");
                let one = self.def(*c).params.first();
                let Some(p) = one.filter(|_| free && self.takes(c, 1)) else {
                    return false;
                };
                let ty = self.files[c.0].facts.slots[*p].ty.as_deref();
                if ty.is_none_or(|t| {
                    self.def(*c)
                        .generics
                        .iter()
                        .any(|g| g == t.trim_start_matches('\''))
                }) {
                    return true;
                }
                let own = self.takes_type(*c, *p).unwrap_or_default();
                // `const char*`와 `const char (&)[N]`에는 글자가 들고 수는 들지 않는다.
                let list = self.def(*c).sign.last().is_some_and(|s| s.ends_with(']'));
                if (list || self.slot_points(c.0, *p)) && own.ours.is_empty() {
                    let text = |n: &String| prim(n) == Some(Prim::Str);
                    return own.names.contains("char") && arg.names.iter().any(text);
                }
                match own.ours.is_empty() && arg.ours.is_empty() {
                    true => self.accepts("c", &own, arg),
                    false => self.exact(false, &own, arg),
                }
            })
        })
    }

    /// 매개변수의 타입이 인자의 타입과 같은가.
    fn exact(&self, rust: bool, to: &Types, arg: &Types) -> bool {
        if to.unknown || arg.unknown {
            return false;
        }
        let mains =
            |t: &Types| -> BTreeSet<DefId> { t.ours.iter().map(|d| self.main(d)).collect() };
        if !arg.ours.is_empty() {
            return !mains(to).is_disjoint(&mains(arg));
        }
        if to.names.contains("[]") && arg.names.contains("[]") {
            return match (&to.inner, &arg.inner) {
                (Some(a), Some(b)) => self.exact(rust, a, b) || **a == **b,
                _ => true,
            };
        }
        // C의 `uint32_t`는 `unsigned int`다.
        let plain = |n: &str| match n {
            "int8_t" => "signedchar".to_owned(),
            "uint8_t" => "unsignedchar".to_owned(),
            "int16_t" => "short".to_owned(),
            "uint16_t" => "unsignedshort".to_owned(),
            "int32_t" => "int".to_owned(),
            "uint32_t" => "unsigned".to_owned(),
            n => n.to_owned(),
        };
        let same = |a: &String, b: &String| {
            // Rust에서 `"…"`는 `str`이고 `String`이 아니다.
            a == b
                || plain(a) == plain(b)
                || b.starts_with('#')
                    && prim(a).is_some()
                    && prim(a) == prim(b)
                    && !(rust && a == "String")
        };
        to.names
            .iter()
            .any(|a| arg.names.iter().any(|b| same(a, b)))
    }

    // ─── 값의 타입 ───

    fn eval(&self, f: usize, place: usize, e: &Expr, depth: usize) -> Types {
        // 서로를 가리키는 값들.
        if depth > MAX_DEPTH * 2 {
            return Types::unknown();
        }
        match e {
            Expr::Unknown => Types::unknown(),
            Expr::Lit(l) => match l {
                Lit::Str => Types::named("#s"),
                Lit::Num => Types::named("#n"),
                Lit::Bool => Types::named("#b"),
                Lit::Fn => Types::named("#f"),
                Lit::Other => Types::foreign(),
            },
            Expr::Type(t) => self.type_named(f, place, t),
            Expr::Object(k) => Types {
                objects: [(f, k.clone())].into(),
                ..Types::default()
            },
            Expr::Slot(i, rest) => {
                let mut t = self.slot(f, *i, depth);
                let key = self.files[f].facts.slots[*i].key.as_ref();
                if let Some(key) = key.filter(|k| self.is_object(f, k)) {
                    // 무엇을 붙였는지는 알아도 원래 무엇이었는지는 모른다.
                    t.guessed |= t.unknown && key.contains('@');
                    t.objects.insert((f, key.clone()));
                    t.unknown = false;
                }
                self.walk(f, t, rest.split('.'), depth)
            }
            Expr::Def(d, rest) => self.walk(
                f,
                self.known(Found::Defs(vec![(f, *d)], true), depth),
                rest.split('.'),
                depth,
            ),
            Expr::Import(i, rest) => match self.brought(f, *i) {
                Some(Some(b)) => self.walk(
                    f,
                    self.known(self.binding(f, b, &mut HashSet::new()), depth),
                    rest.split('.'),
                    depth,
                ),
                _ => Types::foreign(),
            },
            // Ruby의 심볼.
            Expr::Path(p)
                if self.family(f) == "ruby"
                    && (p.starts_with("&:") || p.starts_with(':') && !p.starts_with("::")) =>
            {
                Types::named("Symbol")
            }
            Expr::Path(p) => self.path(f, place, p, depth),
            Expr::Call(i) => {
                let t = self.called(f, *i, depth);
                // Lua에서 여럿을 돌려준 것을 하나로 받으면 첫째다.
                if self.family(f) == "lua" && t.is_pair() {
                    return t.nth(0);
                }
                t
            }
            // `x is A`의 뒤. A가 밖의 타입이면 x에 적힌 타입의 것도 쓸 수 있다.
            Expr::Field(x, name) if name == "is()" => {
                let Expr::Either(all) = &**x else {
                    return Types::unknown();
                };
                let mut t = self.eval(f, place, &all[0], depth + 1);
                if t.has_ours() {
                    return t;
                }
                let whole = self.eval(f, place, &all[1], depth + 1);
                if whole.has_ours() {
                    return whole;
                }
                t.names.extend(whole.names);
                t
            }
            // C++의 포인터에 수를 더한 것은 같은 포인터다.
            Expr::Field(x, op)
                if op == "+()"
                    && self.files[f].lang.name == "cpp"
                    && self.points(f, x, 0) == Some(true) =>
            {
                self.eval(f, place, x, depth + 1)
            }
            Expr::Field(x, name) => {
                let t = self.eval(f, place, x, depth + 1);
                // 포인터가 아닌 것의 `*x`는 그 클래스의 연산자가 내놓은 것이다.
                if name == "*" && self.files[f].lang.name == "cpp" {
                    match self.points(f, x, 0) {
                        Some(true) => return t,
                        Some(false) => {
                            if let Some(to) = self.pointed(&t, "operator*", depth + 1) {
                                return to;
                            }
                        }
                        None => {}
                    }
                }
                if t.itself
                    && self.family(f) == "rust"
                    && let Some(t) = self.associated(&t, name)
                {
                    return t;
                }
                self.walk(f, t, std::iter::once(name.as_str()), depth + 1)
            }
            Expr::Inner(x) => self.eval(f, place, x, depth + 1).peeled(),
            Expr::Failed(x) => {
                (self.eval(f, place, x, depth + 1).failed()).unwrap_or_else(Types::unknown)
            }
            Expr::List(all) => {
                let mut t = Types::default();
                for x in all {
                    t.merge(self.eval(f, place, x, depth + 1));
                }
                Types {
                    inner: t.wrapped(),
                    ..Types::named("[]")
                }
            }
            Expr::Map(all) => {
                let mut t = Types::default();
                for x in all {
                    t.merge(self.eval(f, place, x, depth + 1));
                }
                Types {
                    given: vec![Types::unknown(), t.clone()],
                    inner: t.wrapped(),
                    ..Types::named("Dictionary")
                }
            }
            Expr::Receiver(calls) => self
                .receivers(f, calls, depth)
                .next()
                .unwrap_or_else(Types::unknown),
            Expr::Either(all) => {
                let mut t = Types::default();
                for x in all {
                    t.merge(self.eval(f, place, x, depth + 1));
                }
                t
            }
            Expr::Part(x, i) => self.part(f, place, x, *i, depth + 1),
            Expr::Tuple(all) => Types::pair(
                all.iter()
                    .map(|x| self.eval(f, place, x, depth + 1))
                    .collect(),
            ),
            Expr::Each(x) => {
                let t = self.under(self.eval(f, place, x, depth + 1));
                self.each(f, t)
            }
            Expr::Handed(call, arg, at) => self.handed_value(f, *call, *arg, *at, depth + 1),
            Expr::TypeOf(x) => {
                let t = self.eval(f, place, x, depth + 1);
                Types {
                    itself: true,
                    shell: BTreeSet::new(),
                    ..t
                }
            }
            Expr::Wanted(call, i) => {
                let key = (f, call << 10 | i.min(&1023));
                self.wants
                    .get(key, depth, || self.wanted(f, *call, *i, depth + 1))
            }
            Expr::Taken(ty, i) => match self.function_param(f, place, ty, *i, 0) {
                Some((g, p, ty)) => self.type_named(g, p, &ty),
                None => Types::unknown(),
            },
            Expr::Item(x) => {
                let t = self.under(self.eval(f, place, x, depth + 1));
                // C++의 `A* p`에서 `p[i]`는 `A`다. A에 `operator[]`가 있어도 포인터에는 쓰지 않는다.
                let field = |p: &str| {
                    let (g, i, _) = self.own_place(f, place, p)?;
                    let x = &self.files[g].facts.fields[i];
                    let array = x.ty.as_deref().is_some_and(|t| t.starts_with("[]"));
                    (x.written.ends_with('*') && !array).then_some(())
                };
                if self.files[f].lang.name == "cpp"
                    && !t.ours.is_empty()
                    && (self.points(f, x, 0) == Some(true)
                        || matches!(&**x, Expr::Path(p) if field(p).is_some()))
                {
                    return t;
                }
                // C++의 `int* p`에서 `p[i]`는 `int`다.
                if self.files[f].lang.name == "cpp"
                    && t.ours.is_empty()
                    && t.names.iter().any(|n| prim(n).is_some())
                    && self.points(f, x, 0) == Some(true)
                {
                    return t;
                }
                if !t.ours.is_empty() {
                    let name = match self.files[f].lang.name {
                        "python" => "__getitem__",
                        "swift" => "subscript",
                        "csharp" => "this",
                        "cpp" | "dart" => "operator[]",
                        "ruby" => "[]",
                        "kotlin" => "get",
                        "php" => "offsetGet",
                        _ => return Types::unknown(),
                    };
                    self.operator(&t, name, depth + 1)
                        .or_else(|| (t.maybe != Maybe::No).then(|| t.clone()))
                        .unwrap_or_else(Types::unknown)
                } else if t.inner.is_some() {
                    t.peeled()
                } else {
                    Types::unknown()
                }
            }
        }
    }

    /// Go의 `type List []*A`는 목록처럼 쓴다.
    fn under(&self, t: Types) -> Types {
        let Some(d) = t.ours.first().filter(|_| t.ours.len() == 1 && !t.itself) else {
            return t;
        };
        let def = self.def(*d);
        match def.ret.first() {
            Some(Expr::Type(ty)) if def.kind == DefKind::Type && def.returns.is_none() => Types {
                guessed: t.guessed,
                ..self.type_named(d.0, def.place, ty)
            },
            _ => t,
        }
    }

    /// 우리 타입에 정한 연산자(`name`)가 돌려주는 것.
    fn operator(&self, t: &Types, name: &str, depth: usize) -> Option<Types> {
        if t.itself || t.ours.is_empty() || depth > MAX_DEPTH {
            return None;
        }
        let mut out = Types::default();
        for d in &t.ours {
            let (all, sure) = self.member(*d, name)?;
            out.guessed |= !sure || all.len() > 1;
            for m in all {
                out.merge(self.yielded(m, t, depth + 1));
            }
        }
        out.guessed |= t.guessed;
        Some(out)
    }

    /// C++에서 `operator->`나 앞에 붙는 `operator*`가 내놓는 우리 것. const 짝은 같은 것을 내놓는다.
    fn pointed(&self, t: &Types, name: &str, depth: usize) -> Option<Types> {
        if t.itself || t.unknown || t.ours.is_empty() || depth > MAX_DEPTH {
            return None;
        }
        let mut out: Option<Types> = None;
        for d in &t.ours {
            let (all, sure) = self.member(*d, name)?;
            for m in all.iter().filter(|m| self.def(**m).params.is_empty()) {
                let mut one = self.yielded(*m, t, depth + 1);
                one.guessed |= t.guessed || !sure;
                match &mut out {
                    Some(o) if *o != one => {
                        o.merge(one);
                        o.guessed = true;
                    }
                    Some(_) => {}
                    None => out = Some(one),
                }
            }
        }
        out.filter(|o| !o.ours.is_empty() && o.ours != t.ours)
    }

    /// C++의 클래스 밖에 적은 연산자(`A operator+(const A&, const B&)`)가 돌려주는 것. 타입이 갈리면 모른다.
    fn free_operator(&self, t: &Types, op: &str) -> Types {
        let all = self.by_name.get(&("c", format!("operator{op}")));
        let mut out: Option<Types> = None;
        for d in all.into_iter().flatten() {
            let def = self.def(*d);
            let first = def.params.first().and_then(|p| self.takes_type(*d, *p));
            if def.kind != DefKind::Function
                || first.is_none_or(|to| self.fits("c", &to, t) != Some(true))
            {
                continue;
            }
            let one = def.returns.as_ref();
            let one = one.map_or_else(Types::unknown, |r| self.type_named(d.0, def.inside, r));
            if out.as_ref().is_some_and(|o| *o != one) {
                return Types::unknown();
            }
            out = Some(one);
        }
        out.map_or_else(Types::unknown, |o| Types {
            guessed: t.guessed,
            ..o
        })
    }

    /// 호출 `call`의 `i`째 인자 자리에 와야 하는 것.
    fn wanted(&self, f: usize, call: usize, i: usize, depth: usize) -> Types {
        let r = &self.files[f].facts.refs[call];
        if depth > MAX_DEPTH || i >= r.args.len() {
            return Types::unknown();
        }
        let o = self.outcome(f, call, depth + 1);
        let mut t = Types::default();
        for d in &o.targets {
            for (tf, td) in self.callee(*d, r, f) {
                let def = self.def((tf, td));
                let on_type = o.on_type && def.kind == DefKind::Method;
                let ty = self
                    .param_for(def, tf, r, i, on_type)
                    .and_then(|p| self.files[tf].facts.slots[p].ty.as_ref());
                match ty {
                    Some(ty) => {
                        t.merge(self.in_call((tf, td), f, r, &o, (tf, def.inside, ty), depth))
                    }
                    None => t.unknown = true,
                }
            }
        }
        t.unknown |= t == Types::default();
        t.guessed |= !o.certain && !o.targets.is_empty();
        t
    }

    /// 이 호출들에 넘긴 람다 안의 `this`. 수신자를 정하지 않은 람다는 뺀다.
    fn receivers<'s>(
        &'s self,
        f: usize,
        calls: &'s [usize],
        depth: usize,
    ) -> impl Iterator<Item = Types> + 's {
        calls.iter().filter_map(move |c| {
            let o = self.outcome(f, *c, depth + 1);
            let mut t = Types::default();
            for d in &o.targets {
                let def = self.def(*d);
                let ty = self.files[d.0].facts.slots[*def.params.last()?]
                    .ty
                    .as_ref()?;
                let ty = split_top(ty.strip_prefix("#f<")?.strip_suffix('>')?, ',')[0];
                if ty.is_empty() {
                    return None;
                }
                t.merge(self.type_named(d.0, def.inside, ty));
            }
            t.guessed |= !o.certain;
            (!t.ours.is_empty()).then_some(t)
        })
    }

    /// 형 매개변수로 적은 타입 `ty`가 이 값에서 뜻하는 것. `owner`의 형 매개변수가 아니면 `None`.
    fn given(&self, f: usize, place: usize, owner: DefId, ty: &str, t: &Types) -> Option<Types> {
        let names = &self.def(owner).generics;
        let of = |n: &str| {
            let n = n.trim_end_matches('*');
            names.iter().position(|g| g == n && !g.is_empty())
        };
        let has = t.ours.iter().any(|d| self.main(d) == self.main(&owner));
        let above = std::cell::LazyCell::new(|| {
            let mut all = t.ours.iter().filter(|_| !has);
            all.find_map(|d| self.handed_up(self.main(d), &t.given, self.main(&owner), 0))
        });
        let value = |i: usize| {
            let known = match has {
                true => t.given.get(i).cloned(),
                false => (above.as_ref())
                    .and_then(|all| all.get(i))
                    .filter(|x| !x.unknown && **x != Types::default())
                    .cloned(),
            };
            let rust = self.family(owner.0) == "rust";
            let known = known.filter(|x| !rust || !x.unknown || x.has_ours());
            known.unwrap_or_else(|| match self.def(owner).bounds.get(i) {
                Some(b) if !b.is_empty() => self.type_named(owner.0, self.def(owner).place, b),
                _ => Types::unknown(),
            })
        };
        if let Some(i) = of(ty) {
            return Some(value(i));
        }
        // `Optional<T>`, `List<T>`
        let (_, inside) = ty.split_once('<')?;
        let args = split_top(inside.strip_suffix('>')?, ',');
        let at = args.iter().rposition(|a| of(a).is_some())?;
        let mut out = self.type_named(f, place, ty);
        let v = value(of(args[at])?);
        if out.ours.is_empty() {
            for (i, a) in args.iter().enumerate() {
                if let (Some(k), Some(x)) = (of(a), out.given.get_mut(i)) {
                    *x = value(k);
                }
            }
            // `Result<T, E>`에 든 것은 T다.
            let first = args.len() > 1 && !out.is_map();
            out.inner = match of(args[0]).filter(|_| first) {
                Some(k) => value(k).wrapped(),
                None if first => out.inner,
                None => v.wrapped(),
            };
        } else if v.depth() < 4 {
            *out.given.get_mut(at)? = v;
        }
        Some(out)
    }

    /// `d`의 형 인자가 `given`일 때, 상속하며 채운 것을 따라 올라가 `to`의 형 인자를 구한다.
    fn handed_up(&self, d: DefId, given: &[Types], to: DefId, depth: usize) -> Option<Vec<Types>> {
        if d == to {
            return Some(given.to_vec());
        }
        if depth > MAX_DEPTH {
            return None;
        }
        let me = Types {
            ours: [d].into(),
            given: given.to_vec(),
            ..Types::default()
        };
        let Some(filled) = self.filled.get(&d) else {
            // Dart에서 형 인자를 적지 않고 상속했으면 그 부모가 채운 것을 본다.
            let up = self.parents.get(&d).into_iter().flatten();
            let dart = self.files[d.0].lang.name == "dart";
            return (up.filter(|_| dart)).find_map(|x| self.handed_up(x.0, &[], to, depth + 1));
        };
        filled.iter().find_map(|(up, f, n)| {
            let up = (*up)?;
            if up != to && !self.line(up).iter().any(|(u, _)| *u == to) {
                return None;
            }
            let r = &self.files[*f].facts.refs[*n];
            let all: Vec<Types> = (r.given.iter())
                .map(|ty| {
                    let known = self.given(*f, r.place, d, ty, &me);
                    known.unwrap_or_else(|| self.type_named(*f, r.place, ty))
                })
                .collect();
            self.handed_up(up, &all, to, depth + 1)
        })
    }

    /// Rust의 `impl Deref for Lock<T> { type Target = T; }`에 적은 `T`가 이 값에서 뜻하는 것.
    fn dereffed(&self, t: &Types) -> Option<Types> {
        t.ours.iter().find_map(|d| {
            let all = self.inner(*d, "Target").into_iter();
            let x = all
                .into_iter()
                .find(|x| self.def(*x).only.ends_with("Deref"))?;
            let (place, ty) = (self.def(x).place, self.def(x).returns.as_ref()?);
            let given = self.given(x.0, place, *d, ty, t);
            let mut to = given.unwrap_or_else(|| self.type_named(x.0, place, ty));
            to.guessed |= t.guessed;
            (to.ours != t.ours).then_some(to)
        })
    }

    /// 필드처럼 읽는 메서드가 돌려주는 것.
    fn yielded(&self, d: DefId, t: &Types, depth: usize) -> Types {
        let def = self.def(d);
        if let Some(ty) = &def.returns {
            let owner = self.owner_of(d);
            let given = owner.and_then(|o| self.given(d.0, def.inside, o, ty, t));
            return given.unwrap_or_else(|| self.type_named(d.0, def.inside, ty));
        }
        let mut out = Types::default();
        for v in &def.ret {
            out.merge(self.eval(d.0, def.inside, v, depth + 1));
        }
        out.unknown |= def.ret.is_empty();
        out
    }

    /// 이 메서드를 담은 타입.
    fn owner_of(&self, d: DefId) -> Option<DefId> {
        self.owners(d.0, self.def(d).place)
            .into_iter()
            .find_map(|(o, _)| match o {
                Owner::Type(t) => Some(t),
                Owner::Object(..) => None,
            })
    }

    /// 묶은 것의 `i`째 것. 목록을 풀어 받았으면 원소다.
    /// 만들 때 넘긴 `i`째 것을 담은 필드.
    fn built(&self, t: &Types, i: usize, depth: usize) -> Option<Types> {
        let mut out = Types::default();
        for d in &t.ours {
            let place = self.def(*d).inside;
            let fields = self.files[d.0].facts.fields.iter().enumerate();
            let (at, _) = fields.filter(|(_, x)| x.place == place).nth(i)?;
            out.merge(self.field_type(d.0, at, depth + 1));
        }
        out.guessed |= t.guessed;
        Some(out).filter(|_| !t.ours.is_empty())
    }

    fn called(&self, f: usize, i: usize, depth: usize) -> Types {
        self.results.get((f, i), depth, || {
            let o = self.outcome(f, i, depth + 1);
            let mut t = self.result(f, &self.files[f].facts.refs[i], &o, depth);
            // Lua의 `Base:extend()`가 `setmetatable({}, self)`를 돌려주면 `Base`를 이어받은 것이다.
            let r = &self.files[f].facts.refs[i];
            if self.family(f) == "lua"
                && let Some(on) = &r.recv
                && !o.targets.is_empty()
            {
                let on = self.eval(f, r.place, on, depth + 1);
                let mut recv = on.objects;
                for m in &on.modules {
                    if let Some(e) = self.export_all(*m).filter(|_| depth < MAX_DEPTH) {
                        recv.extend(self.eval(*m, 0, e, depth + 1).objects);
                    }
                }
                let mine = o.targets.iter();
                let mine = mine.flat_map(|d| self.myself(d.0, self.def(*d).inside).objects);
                // `local s = {}; setmetatable(s, self); return s`
                let metas = t.objects.iter().filter_map(|(g, k)| {
                    let fields = self.fields.get(&Owner::Object(*g, k.clone()))?;
                    let ((h, i), _) = *fields.get("setmetatable")?.last()?;
                    Some(self.field_type(h, i, depth + 1).objects)
                });
                let from: BTreeSet<_> = metas.flatten().chain(t.objects.clone()).collect();
                if mine.collect::<Vec<_>>().iter().any(|o| from.contains(o)) {
                    t.objects.extend(recv);
                }
            }
            t
        })
    }

    fn part(&self, f: usize, place: usize, x: &Expr, i: usize, depth: usize) -> Types {
        let t = match x {
            Expr::Call(c) if self.family(f) == "lua" => self.called(f, *c, depth),
            _ => self.eval(f, place, x, depth),
        };
        // Lua에서 하나만 돌려주는 줄 안 것의 첫째.
        if i == 0 && self.family(f) == "lua" && !t.is_pair() {
            return t;
        }
        // Swift의 `for (k, v)`처럼 사전의 것을 그대로 푼 것도 묶은 것이다.
        if t.is_pair() {
            return t.nth(i);
        }
        if t.names.contains("[]") && t.inner.is_some() {
            return t.peeled();
        }
        if t.foreign && !t.has_ours() && !t.unknown && t.inner.is_none() {
            return Types::foreign();
        }
        if self.family(f) == "c"
            && !t.unknown
            && let [d] = t.ours.iter().copied().collect::<Vec<_>>()[..]
            && let Some(name) = self.nth_field(d, i)
            && let Some((g, n, _)) = self.field_at(&Owner::Type(self.main(&d)), name)
        {
            let mut one = self.field_type(g, n, depth + 1);
            one.guessed |= t.guessed;
            return one;
        }
        // Go에서 하나만 돌려주는 줄 안 것의 첫째.
        if i == 0 && self.family(f) == "go" {
            return t;
        }
        Types {
            guessed: t.guessed,
            ..Types::unknown()
        }
    }

    /// 타입으로 선언하지 않았는데 함수가 붙어 있는 이름인가.
    fn is_object(&self, f: usize, name: &str) -> bool {
        matches!(self.family(f), "js" | "lua" | "r") && {
            let o = Owner::Object(f, name.to_owned());
            self.members.contains_key(&o) || self.fields.contains_key(&o)
        }
    }

    fn slot(&self, f: usize, i: usize, depth: usize) -> Types {
        self.slots.get((f, i), depth, || {
            let s = &self.files[f].facts.slots[i];
            let mut t = Types::default();
            for v in &s.values {
                t.merge(self.eval(f, s.place, v, depth + 1));
            }
            if let Some(ty) = &s.ty {
                let mut said = self.type_named(f, s.place, ty);
                if s.rest {
                    said = Types::list(said);
                }
                // 적힌 타입보다 좁은 것을 넣었음을 알면 그것이다.
                let mains: BTreeSet<DefId> = said.ours.iter().map(|d| self.main(d)).collect();
                let narrower = s.param.is_none()
                    && !t.ours.is_empty()
                    && !t.unknown
                    && !t.foreign
                    && !t.guessed
                    && !t.itself
                    && t.ours.iter().all(|d| {
                        self.line(*d)
                            .iter()
                            .any(|(u, sure)| *sure && mains.contains(u))
                    });
                return if narrower { t } else { said };
            }
            // Dart의 `A(this.x)`에서 x는 그 필드에 적힌 타입이다.
            if s.field
                && s.param == Some(i)
                && self.files[f].lang.name == "dart"
                && let Some((g, place, ty)) = self.formal(f, s.place, &s.name)
            {
                return self.type_named(g, place, ty);
            }
            // 함수 안에서 필드에 넣은 것이 무엇인지 모르면 필드에 적힌 타입이다.
            if s.field && !t.has_ours() {
                let own = self.myself(f, s.place);
                let name = s.name.strip_prefix("self.").unwrap_or(&s.name);
                if let Some(said) = self.field(&own, name, depth + 1) {
                    return said;
                }
            }
            if let Some(p) = s.param {
                match self.passed.borrow().get(&(f, p)) {
                    Some(p) => t.merge(p.clone()),
                    None if s.values.is_empty() => t.unknown = true,
                    None => {}
                }
            } else if s.values.is_empty() {
                t.unknown = true;
            }
            t
        })
    }

    /// 호출이 돌려준 값.
    fn result(&self, f: usize, r: &Ref, o: &Outcome, depth: usize) -> Types {
        // Python의 `super()`
        if r.name == "super" && r.recv.is_none() {
            return self.supers(f, r.place);
        }
        // Kotlin의 `fun name(x: T) = apply { … }`는 자기 자신을 돌려준다.
        if self.files[f].lang.name == "kotlin"
            && matches!(r.name.as_str(), "apply" | "also")
            && r.recv.is_none()
            && r.implicit.is_none()
            && o.targets.is_empty()
        {
            return Types {
                itself: false,
                ..self.myself(f, r.place)
            };
        }
        if depth < MAX_DEPTH
            && let Some(x) = self.moved(f, r)
        {
            return self.eval(f, r.place, x, depth + 1);
        }
        // Lua에서 객체를 만드는 방식. 둘째 인자의 것을 이어받는다.
        if r.name == "setmetatable"
            && r.recv.is_none()
            && self.family(f) == "lua"
            && depth < MAX_DEPTH
        {
            let Some(a) = r.args.get(1) else {
                return Types::foreign();
            };
            let mut t = self.eval(f, r.place, &r.args[0].value, depth + 1);
            let meta = self.eval(f, r.place, &a.value, depth + 1);
            let from = self.field(&meta, "__index", depth + 1).unwrap_or_default();
            t.merge(meta);
            t.merge(from);
            t.unknown &= !t.has_ours();
            t.foreign &= !t.has_ours();
            return t;
        }
        // `xs(0)`
        if o.targets.is_empty()
            && r.recv.is_none()
            && r.local.is_some()
            && self.files[f].lang.name == "scala"
            && o.recv.inner.is_some()
        {
            return if o.recv.is_map() {
                o.recv.nth(1)
            } else {
                o.recv.clone().peeled()
            };
        }
        // Ruby의 `self.class`
        if o.targets.is_empty()
            && r.name == "class"
            && r.args.is_empty()
            && o.recv.has_ours()
            && self.family(f) == "ruby"
        {
            return Types {
                itself: true,
                ..o.recv.clone()
            };
        }
        // 필드를 읽는 메서드를 언어가 만들어 준다(Java의 record, Ruby의 `attr_reader`).
        if o.targets.is_empty()
            && r.args.is_empty()
            && !o.recv.itself
            && matches!(self.files[f].lang.name, "java" | "ruby" | "solidity")
        {
            let own = r.recv.is_none().then(|| self.myself(f, r.place));
            let of = own.as_ref().unwrap_or(&o.recv);
            if !of.ours.is_empty()
                && let Some(t) = self.field(of, &r.name, depth + 1)
            {
                return t;
            }
        }
        // Dart에서 이름만 보고 짐작한 것보다 밖의 함수에 적어 넘긴 형 인자가 먼저다.
        if !(o.certain || o.kin || o.targets.is_empty())
            && let Some(t) = self.outside_gives(f, r, o, None, depth)
            && t.maybe == Maybe::Told
        {
            return t;
        }
        let mut t = Types::default();
        for d in &o.targets {
            let def = self.def(*d);
            let mut one = Types::default();
            let constructs = def.kind == DefKind::Method
                && matches!(
                    def.name.as_str(),
                    "init" | "constructor" | "__construct" | "__init__" | "initialize"
                );
            // C++의 생성자. 어느 것을 골랐든 만들어지는 타입은 같다.
            let built = (self.family(d.0) == "c" && def.kind == DefKind::Method)
                .then(|| self.owner_of(*d))
                .flatten()
                .filter(|w| self.def(*w).name == def.name);
            if def.kind.holds_methods() {
                one.ours.insert(*d);
                one.given = self.built_with(f, r, o, *d, depth);
            } else if let Some(w) = built {
                one.ours.insert(w);
                one.given = self.built_with(f, r, o, w, depth);
            } else if constructs && matches!(self.family(d.0), "apple" | "js" | "php") {
                one = self.myself(d.0, def.place);
            } else if let Some(ty) = &def.returns {
                let owner = self
                    .owner_of(*d)
                    .filter(|o| !self.def(*o).generics.is_empty());
                // 앞을 적지 않았으면 자기 자신에게 부른 것이다.
                let me = (r.recv.is_none() && o.recv.ours.is_empty() && owner.is_some())
                    .then(|| self.myself(f, r.place));
                // Dart의 `extension E<T> on List<T>`의 T는 앞에 붙은 것에서 정해진다.
                let widened = owner
                    .filter(|w| self.files[w.0].lang.name == "dart" && o.recv.ours.is_empty())
                    .and_then(|w| Some((w, self.def(*d).ext.as_deref()?)))
                    .map(|(w, ext)| Types {
                        ours: [w].into(),
                        given: (self.def(w).generics.iter())
                            .map(|g| hands::find_in(ext, &o.recv, g, 0))
                            .map(Option::unwrap_or_default)
                            .collect(),
                        ..Types::default()
                    });
                let on = widened.as_ref().or(me.as_ref()).unwrap_or(&o.recv);
                let given = owner.and_then(|w| self.given(d.0, def.inside, w, ty, on));
                let mine = given.is_none()
                    && depth < MAX_DEPTH
                    && def
                        .generics
                        .iter()
                        .any(|g| !g.is_empty() && hands::mentions(ty, g));
                one = match given {
                    Some(t) => t,
                    // 부른 쪽에서 무엇인지 정해진다(`identity(a)`, `make<A>()`).
                    None if mine => self.in_call(*d, f, r, o, (d.0, def.inside, ty), depth + 1),
                    None => self.type_named(d.0, def.inside, ty),
                };
                // `-> Box<Self>`의 Self는 부른 쪽의 타입이다.
                if ty.contains('<') && hands::mentions(ty, "Self") && !o.recv.ours.is_empty() {
                    let me = self.myself(d.0, def.inside).ours;
                    let real = Types {
                        itself: false,
                        ..o.recv.clone()
                    };
                    let all = one.given.iter_mut().chain(one.inner.as_deref_mut());
                    all.filter(|t| t.ours == me).for_each(|t| *t = real.clone());
                }
            } else if self.is_object(d.0, &def.name)
                && def.kind == DefKind::Function
                && r.name.starts_with(char::is_uppercase)
            {
                // `function Foo() {}`에 `Foo.prototype.f = …`를 붙인 옛 방식의 클래스.
                one.objects.insert((d.0, def.name.clone()));
            } else if def.ret.is_empty() {
                one.unknown = !matches!(self.family(d.0), "js") || !self.is_object(d.0, &def.name);
                if !one.unknown {
                    one.objects.insert((d.0, def.name.clone()));
                }
            } else if def.kind == DefKind::Macro {
                // 규칙마다 남기는 값이 다르기도 하다. 우리 타입을 남기는 규칙이 있으면 그것을 쓴 것으로 본다.
                let all: Vec<Types> = (def.ret.iter())
                    .map(|v| self.returned(f, r, o, *d, v, depth))
                    .collect();
                let ours = all.iter().any(|t| t.has_ours() && !t.unknown);
                for t in all {
                    if !ours || t.has_ours() && !t.unknown {
                        one.merge(t);
                    }
                }
            } else {
                for v in &def.ret {
                    one.merge(self.returned(f, r, o, *d, v, depth));
                }
            }
            // 어느 것을 불렀든 돌려주는 타입이 같으면 그 타입은 확실하다.
            let same = built.is_some()
                || o.kin && !def.kind.holds_methods() && {
                    let family = self.family(d.0);
                    let owner = |x: &DefId| self.owner_of(*x).map(|o| self.main(&o));
                    let mine = owner(d);
                    let kin = self
                        .by_name
                        .get(&(family, canon(family, &def.name)))
                        .into_iter()
                        .flatten()
                        .filter(|x| {
                            x.0 == d.0 && self.def(**x).place == def.place
                                || self.def(**x).kind == def.kind && owner(x) == mine
                        })
                        .filter(|x| *x == d || self.takes(x, r.args.len()));
                    def.returns.is_some()
                        && kin.into_iter().all(|k| {
                            let x = self.def(*k);
                            x.returns.as_ref().is_some_and(|r| {
                                let t = self.type_named(k.0, x.inside, r);
                                t.ours == one.ours && t.names == one.names
                            })
                        })
                };
            one.guessed |= !o.certain && !same;
            t.merge(one);
        }
        if !o.targets.is_empty() {
            return t;
        }
        // 함수 타입으로 적은 변수나 필드를 불렀으면 그 타입에 적힌 것을 돌려준다.
        if self.files[f].lang.name == "csharp"
            && let Some((g, p, ty)) = self.held_type(f, r, o)
            && let Some((name, args)) = ty.trim_end_matches('?').split_once('<')
            && name.rsplit('.').next() == Some("Func")
            && let Some(ty) = split_top(args.strip_suffix('>').unwrap_or(args), ',').last()
        {
            return self.type_named(g, p, ty);
        }
        if let Some((g, p, ty)) = self.held_type(f, r, o)
            && let Some(ty) = ty
                .strip_prefix("#f<")
                .and_then(|t| t.strip_suffix('>'))
                .and_then(|t| split_top(t, ',').last().copied())
                .and_then(|t| t.strip_prefix('='))
        {
            return self.type_named(g, p, ty);
        }
        // `let make = |x| f(x); make(1)`
        if let Some(Expr::Slot(s, rest)) = &r.local
            && rest.is_empty()
            && let s = &self.files[f].facts.slots[*s]
            && s.ty.is_none()
            && !s.gives.is_empty()
        {
            let mut t = Types::default();
            for x in &s.gives {
                t.merge(self.eval(f, s.place, x, depth + 1));
            }
            return t;
        }
        if let Some(t) = self.std_made(f, r, o, depth) {
            return t;
        }
        // `Kind::Variant(x)`는 `Kind`다.
        let variant = matches!(r.recv, Some(Expr::Path(_) | Expr::TypeOf(_)))
            && (r.name.starts_with(char::is_uppercase)
                || matches!(self.files[f].lang.name, "swift" | "dart") && o.recv.has_ours())
            && o.recv.itself;
        // `Vec::<A>::new()`
        if self.family(f) == "rust"
            && matches!(r.recv, Some(Expr::TypeOf(_)))
            && o.recv.foreign
            && matches!(
                r.name.as_str(),
                "new" | "with_capacity" | "default" | "from"
            )
        {
            return Types {
                itself: false,
                ..o.recv.clone()
            };
        }
        // `new Map<string, B>()`
        if !r.given.is_empty()
            && r.recv.is_none()
            && r.name.starts_with(char::is_uppercase)
            && o.targets.is_empty()
        {
            return self.type_named(f, r.place, &format!("{}<{}>", r.name, r.given.join(",")));
        }
        let made = matches!(&r.recv, Some(Expr::Path(p)) if self.family(f) == "rust" && prim(p.trim_end_matches(':')).is_none() && p.trim_end_matches(':').rsplit(':').next().is_some_and(|n| n.starts_with(char::is_uppercase)))
            && matches!(r.name.as_str(), "new" | "from");
        let first = |depth| {
            r.args
                .first()
                .map(|a| self.eval(f, r.place, &a.value, depth))
        };
        // 밖의 타입을 상속했으면 그 타입의 메서드일 수 있다.
        let copies = |name: &str| {
            if self.family(f) == "rust" {
                return !matches!(
                    name,
                    "get"
                        | "first"
                        | "last"
                        | "next"
                        | "pop"
                        | "join"
                        | "filter"
                        | "iter"
                        | "iter_mut"
                        | "into_iter"
                        | "values"
                        | "result"
                );
            }
            matches!(
                name,
                "clone" | "copy" | "dup" | "freeze" | "also" | "apply" | "new" | "alloc" | "init"
            ) && (name != "copy" || self.files[f].lang.name == "kotlin")
        };
        if variant || o.recv.has_ours() && keeps_type(&r.name) && copies(&r.name) {
            return Types {
                itself: false,
                ..o.recv.clone()
            };
        }
        if self.family(f) == "rust" {
            if r.name == "clone" && r.args.is_empty() && !o.recv.names.is_empty() {
                return Types {
                    itself: false,
                    ..o.recv.clone()
                };
            }
            let own = match r.name.as_str() {
                "unwrap_err" | "expect_err" | "into_err" => {
                    if let Some(t) = o.recv.failed() {
                        return t;
                    }
                    None
                }
                "err" => {
                    if let Some(t) = o.recv.failed() {
                        return Types {
                            inner: Some(Box::new(t)),
                            ..Types::named("Option")
                        };
                    }
                    None
                }
                "to_vec" | "into_bytes" => Some("Vec"),
                "vec" if r.bang => Some("Vec"),
                "to_string" => Some("String"),
                "format" if r.bang => Some("String"),
                "to_owned" if o.recv.names.iter().any(|n| prim(n) == Some(Prim::Str)) => {
                    Some("String")
                }
                _ => None,
            };
            if let Some(name) = own {
                return Types {
                    inner: o.recv.inner.clone(),
                    ..Types::named(name)
                };
            }
        }
        if self.family(f) == "dart"
            && let Some(t) = dart_number(&o.recv, &r.name)
                .map(Types::named)
                .or_else(|| dart_string(&o.recv, &r.name))
                .or_else(|| self.dart_gathered(f, r, o, depth))
        {
            return t;
        }
        if let Some(t) = self.std_gives(f, r, o, &r.name, depth) {
            return t;
        }
        if o.recv.inner.is_some() && keeps_type(&r.name) {
            return if self.family(f) == "rust" && matches!(r.name.as_str(), "lock" | "try_lock") {
                Types {
                    names: ["Guard".to_owned()].into(),
                    ..o.recv.clone()
                }
            } else if unwraps(&r.name) {
                o.recv.clone().peeled()
            } else {
                o.recv.clone()
            };
        }
        if made
            && depth < MAX_DEPTH
            && let Some(x) = first(depth + 1)
        {
            // `Arc::new(x)`는 x와 같고 `Mutex::new(x)`는 x를 감싼 것이다.
            let name = match &r.recv {
                Some(Expr::Path(p)) => p.trim_end_matches(':').rsplit("::").next().unwrap_or(""),
                _ => "",
            };
            if derefs("rust", name) {
                return x;
            }
            return Types {
                inner: x.wrapped(),
                ..Types::named(name)
            };
        }
        if r.recv.is_none()
            && self.family(f) == "rust"
            && matches!(r.name.as_str(), "Some" | "Ok")
            && depth < MAX_DEPTH
        {
            return Types {
                inner: first(depth + 1).and_then(Types::wrapped),
                ..Types::named("Option")
            };
        }
        // Dart의 이름 붙은 생성자(`Client.open()`, `List<A>.of(xs)`).
        if self.family(f) == "dart"
            && o.recv.itself
            && (!o.recv.ours.is_empty() || matches!(r.recv, Some(Expr::TypeOf(_))))
        {
            return Types {
                itself: false,
                ..o.recv.clone()
            };
        }
        // Dart에서 이 파일에 보이지 않는 대문자 이름을 부른 것은 밖의 클래스를 만든 것이다(`Request()`, `http.Request()`).
        if self.family(f) == "dart"
            && r.name.starts_with(char::is_uppercase)
            && r.local.is_none()
            && (r.recv.is_none() || o.recv.foreign && o.recv.names.is_empty())
        {
            return Types::named(&r.name);
        }
        // Solidity의 `type T is …`에 딸린 `T.wrap(x)`는 T다.
        if self.family(f) == "solidity"
            && o.recv.itself
            && r.name == "wrap"
            && !o.recv.ours.is_empty()
        {
            return Types {
                itself: false,
                ..o.recv.clone()
            };
        }
        // Solidity의 형 변환(`uint160(x)`).
        if self.family(f) == "solidity"
            && r.recv.is_none()
            && ["uint", "int", "bytes", "address", "string", "bool"]
                .iter()
                .any(|p| r.name.starts_with(p))
        {
            return Types::named(&r.name);
        }
        if matches!(r.name.as_str(), "Pair" | "Triple" | "make_pair")
            && r.args.len() > 1
            && depth < MAX_DEPTH
        {
            let all = r.args.iter();
            return Types::pair(
                all.map(|a| self.eval(f, r.place, &a.value, depth + 1))
                    .collect(),
            );
        }
        if o.foreign
            && r.recv.is_none()
            && let Some(t) = self.std_bare(f, r, depth)
        {
            return t;
        }
        // 밖의 클래스를 만든 것(`File(x)`, `new Date()`).
        if o.foreign && r.recv.is_none() && r.name.starts_with(char::is_uppercase) {
            return Types::named(&r.name);
        }
        if let Some(t) = self.outside_gives(f, r, o, None, depth) {
            return t;
        }
        // 표에 없는 함수가 우리 것을 담은 목록에서 무엇을 꺼냈는지는 모른다.
        if o.foreign && !o.recv.has_ours() && !o.recv.holds_ours() {
            Types::foreign()
        } else {
            Types::unknown()
        }
    }

    /// Dart의 클래스 안(`place`)에서 이 이름의 필드에 적힌 타입과 그것을 적은 곳.
    fn formal(&self, f: usize, place: usize, name: &str) -> Option<Written<'a>> {
        self.myself(f, place).ours.iter().find_map(|d| {
            let (g, i, _) = self.field_at(&Owner::Type(self.main(d)), name)?;
            let x = &self.files[g].facts.fields[i];
            Some((g, x.place, x.ty.as_deref()?))
        })
    }

    /// 부른 변수나 필드에 적힌 타입과 그것을 적은 곳.
    fn held_type(&self, f: usize, r: &Ref, o: &Outcome) -> Option<(usize, usize, &'a str)> {
        if r.recv.is_some() {
            let own = o.recv.ours.iter().map(|d| Owner::Type(self.main(d)));
            return own
                .filter_map(|x| self.field_at(&x, &r.name))
                .find_map(|(g, i, _)| {
                    let x = &self.files[g].facts.fields[i];
                    Some((g, x.place, x.ty.as_deref()?))
                });
        }
        let Some(local) = &r.local else {
            // 자기 필드(`factory()`).
            let me = self.myself(f, r.place).ours;
            return me.iter().find_map(|d| {
                let (g, i, _) = self.field_at(&Owner::Type(self.main(d)), &r.name)?;
                let x = &self.files[g].facts.fields[i];
                Some((g, x.place, x.ty.as_deref()?))
            });
        };
        match local {
            Expr::Slot(i, rest) if rest.is_empty() => {
                let s = &self.files[f].facts.slots[*i];
                Some((f, s.place, s.ty.as_deref()?))
            }
            _ => None,
        }
    }

    /// 타입을 만들며 적거나 인자로 정해진 형 인자들(`Box<A>()`, `Box(a)`).
    fn built_with(&self, f: usize, r: &Ref, o: &Outcome, d: DefId, depth: usize) -> Vec<Types> {
        let generics = &self.def(d).generics;
        if generics.is_empty() || depth > MAX_DEPTH {
            return Vec::new();
        }
        if r.given.len() == generics.len() {
            let all = r.given.iter();
            return all.map(|g| self.type_named(f, r.place, g)).collect();
        }
        let makers = self.callee(d, r, f);
        let all: Vec<Types> = generics
            .iter()
            .map(|g| {
                let of = |m: &DefId| Some(self.inferred(*m, f, r, o, g, depth + 1));
                let t = makers.iter().filter(|m| **m != d).find_map(of);
                t.unwrap_or_else(Types::unknown)
            })
            .collect();
        if all.iter().all(|t| *t == Types::unknown()) {
            return Vec::new();
        }
        all
    }

    /// 돌려준 값 하나. 받은 것을 그대로 돌려주면 이 호출이 넘긴 것이다.
    fn returned(&self, f: usize, r: &Ref, o: &Outcome, d: DefId, v: &Expr, depth: usize) -> Types {
        let def = self.def(d);
        if let Expr::Slot(i, rest) = v {
            let s = &self.files[d.0].facts.slots[*i];
            if let (Some(p), None, true) = (s.param, &s.ty, s.values.is_empty()) {
                let on_type = o.on_type && def.kind == DefKind::Method;
                let arg =
                    (0..r.args.len()).find(|a| self.param_for(def, d.0, r, *a, on_type) == Some(p));
                if let Some(a) = arg.filter(|_| depth < MAX_DEPTH) {
                    let t = self.eval(f, r.place, &r.args[a].value, depth + 1);
                    return self.walk(d.0, t, rest.split('.'), depth);
                }
            }
        }
        let mut t = self.eval(d.0, def.inside, v, depth + 1);
        // 다른 곳에서 부르며 넘긴 값까지 섞여 있다. 여럿이면 이 호출의 것이라고 말할 수 없다.
        t.guessed |= t.passed && t.ours.len() + t.objects.len() > 1;
        t
    }

    /// Rust의 경로. 풀리지 않으면 다른 크레이트다.
    fn rust_path(&self, f: usize, place: usize, p: &str) -> Option<Found> {
        let segs: Vec<&str> = p.split("::").filter(|s| !s.is_empty()).collect();
        let first = *segs.first()?;
        let mut path = segs.join("::");
        let ns = self.ns(f, place);
        if matches!(first, "self" | "super") {
            // 파일 안에 적은 모듈에서는 그 모듈이 기준이다. 타입 안에서도 모듈은 그대로다.
            let spaces = &self.files[f].facts;
            let module = prefixes(ns)
                .find(|p| {
                    p.is_empty() || spaces.places.iter().any(|x| x.ns == *p && x.own.is_none())
                })
                .unwrap_or("");
            let mut inline: Vec<&str> = module.split('.').filter(|s| !s.is_empty()).collect();
            let supers = segs.iter().take_while(|s| **s == "super").count();
            let above = supers.saturating_sub(inline.len());
            inline.truncate(inline.len().saturating_sub(supers));
            let head = if above > 0 {
                vec!["super"; above]
            } else {
                vec!["self"]
            };
            path = [&head[..], &inline[..], &segs[supers.max(1)..]]
                .concat()
                .join("::");
        } else if first != "crate" {
            // 이 파일에서 보이는 이름이 먼저다.
            let found = self.named(f, place, first);
            if !matches!(found, Found::Nothing) {
                let rest: Vec<String> = segs[1..].iter().map(|s| (*s).to_owned()).collect();
                return Some(match found {
                    _ if rest.is_empty() => found,
                    Found::Module(m) => self.dig(f, &m, &rest, &mut HashSet::new()),
                    Found::Defs(d, sure) => self.within_types(d, sure, &rest),
                    found => found,
                });
            }
            // 파일 안에 적은 모듈.
            for p in prefixes(ns) {
                let full = joined(p, &segs.join("."));
                let (at, last) = full.rsplit_once('.').unwrap_or(("", &full));
                let facts = &self.files[f].facts;
                if let found @ Found::Space(_) = self.local_space(f, &full) {
                    return Some(found);
                }
                if let Some(x) = facts
                    .places
                    .iter()
                    .find(|x| x.own.is_none() && x.ns == at && !at.is_empty())
                {
                    let own = self.own(f, &x.ns, last);
                    return Some(if own.is_empty() {
                        Found::Nothing
                    } else {
                        Found::Defs(own, true)
                    });
                }
            }
        }
        let import = Import {
            path,
            ..Import::default()
        };
        let t = self.located(&self.files[f], &import)?;
        let files = self.indexes(&t.files);
        if t.rest.is_empty() {
            return Some(Found::Module(files));
        }
        // 파일 안에 적은 모듈까지만 적은 경로.
        let ns = t.rest.join(".");
        if let Some(x) = files.iter().find(|x| {
            self.files[**x]
                .facts
                .places
                .iter()
                .any(|p| p.own.is_none() && p.ns == ns)
        }) {
            return Some(self.local_space(*x, &ns));
        }
        Some(self.dig(f, &files, &t.rest, &mut HashSet::new()))
    }

    fn within_types(&self, mut d: Vec<DefId>, sure: bool, rest: &[String]) -> Found {
        for name in rest {
            let inner: Vec<DefId> = d.iter().flat_map(|t| self.inner(*t, name)).collect();
            if inner.is_empty() {
                return d
                    .iter()
                    .find_map(|t| self.member(*t, name))
                    .map_or(Found::Defs(d, sure), |(m, s)| Found::Defs(m, s && sure));
            }
            d = inner;
        }
        Found::Defs(d, sure)
    }

    /// 지역 변수가 아닌 이름이나 경로.
    fn path(&self, f: usize, place: usize, p: &str, depth: usize) -> Types {
        if let Some(full) = self.php_full(f, p) {
            let t = self.path(f, place, &full, depth);
            if t.has_ours() || !t.spaces.is_empty() {
                return t;
            }
        }
        if self.files[f].lang.name == "csharp" {
            // 첫 마디가 형 인자의 수만 다른 여러 타입일 수 있다.
            let (first, rest) = p.split_once('.').unwrap_or((p, ""));
            let (plain, n) = first.split_once('`').unwrap_or((first, "0"));
            let t = self.plain_path(f, place, plain, depth);
            if t.itself && t.ours.len() > 1 {
                let t = self.of_arity(f, t, n.parse().unwrap_or(0));
                return self.walk(f, t, rest.split('.'), depth);
            }
            if p.contains('`') {
                let bare: Vec<&str> = p
                    .split('.')
                    .map(|s| s.split('`').next().unwrap_or(s))
                    .collect();
                return self.plain_path(f, place, &bare.join("."), depth);
            }
        }
        let t = self.plain_path(f, place, p, depth);
        // 어디에도 없는 이름은 그 이름의 밖의 것으로 온다.
        let bare = t.names.iter().all(|n| n == p);
        if self.files[f].lang.name == "cpp" && !t.has_ours() && bare {
            let last = p.rsplit([':', '.']).next().unwrap_or(p);
            let mut all = self.choices.get(last).into_iter().flatten().map(|(g, i)| {
                let x = &self.files[*g].facts.fields[*i];
                self.type_named(*g, x.place, x.ty.as_deref().unwrap_or(""))
            });
            // 이름이 같은 값이 여러 열거형에 있으면 어느 것인지 모른다.
            if let Some(first) = all.next()
                && all.all(|x| x == first)
            {
                return Types {
                    itself: false,
                    ..first
                };
            }
        }
        if t.has_ours() || !matches!(self.family(f), "jvm" | "csharp") {
            return t;
        }
        // `Float.NaN`, `import static java.lang.Float.NaN;`으로 들여온 `NaN`.
        let mut all = self.files[f].facts.imports.iter();
        let from = all.find(|i| i.local.as_deref() == Some(p) && i.item.is_none());
        let mut segs = from.map_or(p, |i| i.path.as_str()).rsplit('.');
        let (name, owner) = (segs.next().unwrap_or(""), segs.next().unwrap_or(""));
        constant_of(self.family(f), owner, name).map_or(t, Types::named)
    }

    /// Rust의 별칭에 부른 것(`type Map = Table<u8>;`의 `Map::new()`)은 가리키는 타입에 부른 것이다.
    fn behind(&self, t: Types) -> Types {
        let [d] = t.ours.iter().copied().collect::<Vec<_>>()[..] else {
            return t;
        };
        let def = self.def(d);
        if !t.itself || def.kind != DefKind::Type {
            return t;
        }
        let real = self.type_named(d.0, def.place, &def.name);
        if real.ours.contains(&d) || !real.has_ours() && !real.foreign {
            return t;
        }
        Types {
            itself: true,
            guessed: t.guessed || real.guessed,
            ..real
        }
    }

    /// C++에서 매크로로 머리를 적은 함수(`MODULE(a, m) { … }`) 안의 m이 무엇인가. 받는 타입은 매크로의 정의에 있다.
    fn headed_param(&self, f: usize, place: usize, name: &str) -> Option<Types> {
        let def = self.def((f, *self.headed.get(&(f, place))?));
        let first = def.sign.len() - def.params.len();
        let mut k = def.sign[first..].iter().position(|s| s == name)?;
        let mut by = def.name.clone();
        for _ in 0..4 {
            let all = self.by_name.get(&("c", canon("c", &by)))?;
            let head = |d: &DefId| self.def(*d).heads.iter().find(|h| h.0 == k);
            let seen = |d: &&DefId| d.0 == f || self.open[f].iter().any(|o| o.file == d.0);
            let mut heads = all.iter().filter(seen).filter_map(|d| Some((*d, head(d)?)));
            let (d, (_, ty)) = heads.next()?;
            match ty.strip_prefix('@').and_then(|t| t.split_once(':')) {
                Some((next, i)) => (by, k) = (next.to_owned(), i.parse().ok()?),
                None => return Some(self.type_named(d.0, self.def(d).place, ty)),
            }
        }
        None
    }

    fn plain_path(&self, f: usize, place: usize, p: &str, depth: usize) -> Types {
        let rust = self.files[f].lang.imports == Imports::Rust;
        let head = p.split(['.', ':']).next().unwrap_or(p);
        if !(rust && p.contains("::")) && matches!(head, "self" | "super") {
            let t = if head == "self" {
                self.myself(f, place)
            } else {
                self.supers(f, place)
            };
            return self.walk(f, t, p[head.len()..].split('.'), depth);
        }
        if rust && p.contains("::") {
            // 형 매개변수(`S::Error::new`)는 무엇인지 모른다.
            if head.len() == 1
                && head.starts_with(char::is_uppercase)
                && matches!(self.named(f, place, head), Found::Nothing)
            {
                return Types::unknown();
            }
            return match self.rust_path(f, place, p) {
                Some(Found::Space(s)) => Types {
                    spaces: [s].into(),
                    ..Types::default()
                },
                Some(Found::Nothing) => {
                    // 모듈은 우리 것인데 그 이름은 못 찾았다.
                    Types::unknown()
                }
                Some(found) => self.behind(self.known(found, depth)),
                None => Types::named(p.trim_end_matches(':').rsplit("::").next().unwrap_or("")),
            };
        }
        if p.starts_with('\\') && self.family(f) == "php" && !p[1..].contains('\\') {
            return if p.len() == 1 {
                Types {
                    spaces: [String::new()].into(),
                    ..Types::default()
                }
            } else {
                Types {
                    itself: true,
                    ..self.type_named(f, place, p)
                }
            };
        }
        if self.files[f].lang.name == "r" {
            let files = self.indexes(&self.layout.r_package(p.trim_matches(':')));
            if !files.is_empty() {
                return Types {
                    modules: files.into_iter().collect(),
                    ..Types::default()
                };
            }
        }
        let absolute = p.starts_with(['\\', ':']);
        let segs: Vec<&str> = p
            .split(['.', ':', '\\'])
            .filter(|s| !s.is_empty())
            .collect();
        let Some(first) = segs.first().copied() else {
            return Types::unknown();
        };
        if !absolute {
            // Python의 `import a.b`는 `a.b` 전체가 이름이다.
            for n in (2..=segs.len()).rev() {
                match self.bound[f].get(segs[..n].join(".").as_str()) {
                    Some(Some(b)) => {
                        return self.walk(
                            f,
                            self.known(self.binding(f, b, &mut HashSet::new()), depth),
                            segs[n..].iter().copied(),
                            depth,
                        );
                    }
                    Some(None) => return Types::foreign(),
                    None => {}
                }
            }
            if let Some(t) = self.headed_param(f, place, first) {
                return self.walk(f, t, segs[1..].iter().copied(), depth);
            }
            // 자기 필드를 `self` 없이 쓰는 언어에서는 그것이 바깥의 이름보다 먼저다.
            if calls_own_methods(self.family(f)) {
                for (g, p) in self.outward(f, place) {
                    let me = self.myself(g, p);
                    let own = self.field(&me, first, depth).or_else(|| {
                        // Objective-C의 `@property a`는 `_a`에 담긴다.
                        let name = first.strip_prefix('_')?;
                        (self.files[f].lang.name == "objc").then(|| self.field(&me, name, depth))?
                    });
                    let own = own.or_else(|| self.read_getter(&me, first, depth));
                    if let Some(t) = own {
                        return self.walk(f, t, segs[1..].iter().copied(), depth);
                    }
                }
            }
            match self.named(f, place, first) {
                Found::Nothing => {}
                found => {
                    return self.walk(
                        f,
                        self.known(found, depth),
                        segs[1..].iter().copied(),
                        depth,
                    );
                }
            }
            if self.is_object(f, first) {
                let t = Types {
                    objects: [(f, first.to_owned())].into(),
                    ..Types::default()
                };
                return self.walk(f, t, segs[1..].iter().copied(), depth);
            }
        }
        // `패키지.타입`을 import 없이 적기도 한다.
        let all = self.space_of(f, place, &segs, absolute);
        if let Some((_, left)) = all.first().cloned() {
            let same = all.into_iter().filter(|x| x.1 == left);
            let t = Types {
                spaces: same.map(|x| x.0).collect(),
                ..Types::default()
            };
            return self.walk(f, t, left.into_iter(), depth);
        }
        if p.contains("::") || p.contains('\\') || absolute {
            // `std::`, `boost::`. 우리 이름공간이 아니다. 앞이 타입이면 그 타입의 것이다.
            let t = self.type_named(f, place, p.trim_end_matches(':'));
            return if t.ours.is_empty() {
                Types::foreign()
            } else {
                Types { itself: true, ..t }
            };
        }
        // 밖의 부모에게서 물려받은 것(`State<Page>`의 `widget`).
        if self.files[f].lang.name == "dart"
            && !first.starts_with(char::is_uppercase)
            && prim(first).is_none()
        {
            let mut around = self.outward(f, place).into_iter();
            if let Some(t) = around.find_map(|(g, p)| self.beyond(&self.myself(g, p), depth)) {
                return self.walk(f, t, segs[1..].iter().copied(), depth);
            }
        }
        // 대문자로 시작하면 타입 이름이다.
        if first.starts_with(char::is_uppercase) {
            let t = self.type_named(f, place, first);
            return self.walk(
                f,
                Types { itself: true, ..t },
                segs[1..].iter().copied(),
                depth,
            );
        }
        Types::unknown()
    }

    /// Dart에서 밖의 코드는 우리 타입을 모른다. 그것이 내놓는 우리 것은 형 인자나 값으로 받은 것(`all`) 가운데 하나다.
    fn flowed(&self, f: usize, all: impl IntoIterator<Item = (Types, Maybe)>) -> Option<Types> {
        fn gather(t: &Types, how: Maybe, out: &mut Types) {
            if !t.ours.is_empty() {
                out.ours.extend(&t.ours);
                let how = if t.maybe == Maybe::No { how } else { t.maybe };
                out.maybe = out.maybe.max(how);
            }
            // 목록을 넘긴 것은 그 원소를 넘긴 것이다. 밖의 타입에 적은 형 인자는 그 타입이 무엇을 내놓는지 말해 준다.
            let list = t.is_map() || t.names.iter().any(|n| !stands_for("dart", n).is_empty());
            let how = if list || !t.ours.is_empty() {
                how
            } else {
                Maybe::Told
            };
            let inside = t.given.iter().chain(t.inner.as_deref());
            inside.for_each(|i| gather(i, how, out));
        }
        if self.files[f].lang.name != "dart" {
            return None;
        }
        let mut out = Types::unknown();
        all.into_iter()
            .for_each(|(t, how)| gather(&t, how, &mut out));
        (!out.ours.is_empty()).then_some(out)
    }

    /// 우리 타입 `t`에 없는 이름이 내놓는 것. 밖의 부모에게 형 인자로 넘긴 것(`State<Page>`의 `Page`) 가운데 하나다.
    fn beyond(&self, t: &Types, depth: usize) -> Option<Types> {
        let f = t.ours.first()?.0;
        if t.maybe != Maybe::No {
            return Some(t.clone());
        }
        if self.files[f].lang.name != "dart" || depth > MAX_DEPTH {
            return None;
        }
        let all = t.ours.iter().flat_map(|d| {
            let line = self.line(*d);
            let filled = line.iter().filter_map(|(u, _)| self.filled.get(u));
            let refs = filled.flatten().filter(|x| x.0.is_none());
            refs.flat_map(|(_, g, n)| {
                let r = &self.files[*g].facts.refs[*n];
                r.given
                    .iter()
                    .map(|a| (self.type_named(*g, r.place, a), Maybe::Told))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
        });
        self.flowed(f, all)
    }

    /// 밖의 함수를 부른 것이 돌려주거나, 넘긴 람다에 건네는 우리 것. `skip`은 그 람다를 넘긴 자리다.
    fn outside_gives(
        &self,
        f: usize,
        r: &Ref,
        o: &Outcome,
        skip: Option<usize>,
        depth: usize,
    ) -> Option<Types> {
        if self.files[f].lang.name != "dart" || depth > MAX_DEPTH {
            return None;
        }
        let given = r.given.iter();
        let given = given.map(|a| (self.type_named(f, r.place, a), Maybe::Told));
        let given = self.flowed(f, given);
        let on = if o.recv.has_ours() {
            self.beyond(&o.recv, depth)
        } else {
            Some(o.recv.clone())
        };
        let args = (r.args.iter().enumerate())
            .filter(|(i, _)| Some(*i) != skip)
            .flat_map(|(_, a)| std::iter::once(&a.value).chain(&a.gives))
            .map(|e| (self.eval(f, r.place, e, depth + 1), Maybe::Given));
        let args: Vec<_> = args.collect();
        if let Some(mut t) = given {
            // 그 타입의 값까지 넘겼으면(`check<A>(a)`) 그것을 감싼 것을 돌려줄 때가 많다.
            let value = |a: &Types| a.maybe == Maybe::No && !a.itself;
            let same = |a: &Types| a.ours.iter().any(|x| t.ours.contains(x));
            if args.iter().any(|a| value(&a.0) && same(&a.0)) {
                t.maybe = Maybe::Given;
            }
            return Some(t);
        }
        self.flowed(f, on.map(|t| (t, Maybe::Told)).into_iter().chain(args))
    }

    /// Dart의 클래스 안에서 이름만 적어 읽은 getter가 돌려주는 것.
    fn read_getter(&self, me: &Types, name: &str, depth: usize) -> Option<Types> {
        let d = me.ours.first().filter(|_| depth < MAX_DEPTH)?;
        if self.files[d.0].lang.name != "dart" {
            return None;
        }
        let (all, sure) = self.member(*d, name)?;
        let one = all.into_iter().find(|d| self.def(*d).getter)?;
        let mut t = self.yielded(one, me, depth + 1);
        t.guessed |= !sure || me.guessed;
        Some(t)
    }

    fn known(&self, found: Found, depth: usize) -> Types {
        match found {
            // Dart의 맨 바깥에 적은 `T get x => …`은 부르지 않고 읽는다.
            Found::Defs(d, sure) if matches!(d[..], [d] if self.def(d).getter && self.family(d.0) == "dart") =>
            {
                let mut t = self.yielded(d[0], &Types::default(), depth + 1);
                t.guessed |= !sure;
                t
            }
            Found::Defs(d, sure) => {
                let mut t = Types {
                    itself: true,
                    guessed: !sure,
                    ..Types::default()
                };
                for d in d {
                    if self.def(d).kind.holds_methods() {
                        t.ours.insert(d);
                    } else if self.is_object(d.0, &self.def(d).name) {
                        t.objects.insert((d.0, self.def(d).name.clone()));
                    }
                }
                t.unknown = !t.has_ours();
                t
            }
            Found::Module(m) => Types {
                modules: m.into_iter().collect(),
                ..Types::default()
            },
            Found::Space(s) => Types {
                spaces: [s].into(),
                ..Types::default()
            },
            Found::Var(g, i) => self.field_type(g, i, depth + 1),
            Found::Value(g, e) => self.eval(g, 0, &e, depth + 1),
            Found::Foreign => Types::foreign(),
            Found::Nothing | Found::Vague => Types::unknown(),
        }
    }

    /// 뒤에 이은 이름들을 따라간다(필드, 모듈 안의 이름, 안에 든 타입).
    fn walk<'s>(
        &self,
        f: usize,
        mut t: Types,
        segs: impl Iterator<Item = &'s str>,
        depth: usize,
    ) -> Types {
        for s in segs.filter(|s| !s.is_empty()) {
            // Solidity의 `f.selector`는 언제나 bytes4다.
            if s == "selector"
                && self.files[f].lang.name == "solidity"
                && self.field(&t, s, depth).is_none()
            {
                t = Types::named("bytes4");
                continue;
            }
            if s == "with()" {
                // `with x as y`의 y는 x의 `__enter__`가 돌려준 것이다.
                // `@contextmanager`를 붙인 함수는 `Iterator[A]`를 돌려준다고 적는다.
                let gives = t.ours.is_empty() && t.objects.is_empty() && t.inner.is_some();
                t = if t.names.contains("[]") || gives {
                    t.peeled()
                } else {
                    ["__enter__", "__aenter__"]
                        .iter()
                        .find_map(|n| self.operator(&t, n, depth + 1))
                        .unwrap_or(t)
                };
                continue;
            }
            if s == "*" {
                let bare = self.files[f].lang.name == "cpp" && t.inner.is_none();
                t = if t.has_ours() || bare { t } else { t.peeled() };
                continue;
            }
            if s == "<-()" {
                t = if t.names.contains("chan") {
                    t.peeled()
                } else {
                    Types::named("#n")
                };
                continue;
            }
            // `x.f[Int]`에서 f가 값을 돌려주면 그 값이다.
            if s == "apply"
                && self.files[f].lang.name == "scala"
                && !t.itself
                && (!t.ours.is_empty() || t.inner.is_some())
                && t.ours.iter().all(|d| self.member(*d, s).is_none())
            {
                continue;
            }
            if let Some(op) = s.strip_suffix("()") {
                if self.files[f].lang.name == "dart"
                    && let Some(n) = dart_number(&t, op)
                {
                    t = Types::named(n);
                    continue;
                }
                let same = matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=")
                    && self.files[f].lang.name == "cpp"
                    && !t.unknown
                    && t.ours.iter().all(|d| self.def(*d).kind == DefKind::Enum);
                t = self
                    .operator(&t, &operator_name(self.files[f].lang.name, op), depth + 1)
                    .unwrap_or_else(|| match same {
                        true => Types::named("#b"),
                        false if self.files[f].lang.name == "cpp" && !t.ours.is_empty() => {
                            self.free_operator(&t, op)
                        }
                        false => Types::foreign(),
                    });
                continue;
            }
            let s = s.trim_matches(':');
            let mut next = Types::default();
            let mut any = false;
            for m in &t.modules {
                any = true;
                match self.dig(f, &[*m], &[s.to_owned()], &mut HashSet::new()) {
                    Found::Nothing | Found::Vague => {
                        let all = self
                            .export_all(*m)
                            .filter(|_| depth < MAX_DEPTH)
                            .map(|e| self.eval(*m, 0, e, depth + 1));
                        let v = all.and_then(|a| self.field(&a, s, depth + 1));
                        next.merge(v.unwrap_or(Types::unknown()));
                    }
                    found => next.merge(self.known(found, depth + 1)),
                }
            }
            for x in &t.spaces {
                any = true;
                next.merge(self.known(self.in_space(f, x, s), depth + 1));
            }
            if !t.ours.is_empty() || !t.objects.is_empty() {
                any = true;
                // C++의 `struct { … } v;`는 필드 v의 이름을 붙인 타입이다.
                let inner: BTreeSet<DefId> = t
                    .ours
                    .iter()
                    .filter(|d| t.itself || self.files[d.0].lang.name == "cpp")
                    .flat_map(|d| self.inner(*d, s))
                    .collect();
                if !inner.is_empty() {
                    next.merge(Types {
                        ours: inner,
                        itself: t.itself,
                        ..Types::default()
                    });
                } else {
                    // 열거형의 값(`Kind.A`)은 그 타입이다.
                    let value =
                        t.itself && t.ours.iter().all(|d| self.def(*d).kind == DefKind::Enum);
                    let nth = s.strip_prefix('#').and_then(|i| i.parse::<usize>().ok());
                    let v = match nth {
                        // 만들 때 넘긴 것의 몇째 것(`case Point(x, y)`).
                        Some(i) => self.built(&t, i, depth),
                        None => self.field(&t, s, depth),
                    };
                    let v = v.or_else(|| {
                        let mut out: Option<Types> = None;
                        for d in t.ours.iter().filter(|_| depth < MAX_DEPTH) {
                            // Scala의 객체와 클래스는 이름이 같아 하나에만 있을 수 있다.
                            let Some((all, sure)) = self.member(*d, s) else {
                                continue;
                            };
                            let scala = self.files[d.0].lang.name == "scala";
                            let Some(one) = all.iter().copied().find(|d| {
                                let def = self.def(*d);
                                let dot = self.files[d.0].lang.name == "objc"
                                    && def.params.is_empty()
                                    && def.on_type == t.itself;
                                dot || (def.getter || s == "apply" && scala)
                                    && (!t.itself || def.on_type || scala)
                            }) else {
                                continue;
                            };
                            let mut y = self.yielded(one, &t, depth + 1);
                            y.guessed |= !sure;
                            out.get_or_insert_default().merge(y);
                        }
                        out
                    });
                    next.merge(v.unwrap_or_else(|| {
                        if value && s == "values" && self.files[f].lang.name == "dart" {
                            Types::list(Types {
                                itself: false,
                                ..t.clone()
                            })
                        } else if value {
                            Types {
                                itself: false,
                                ..t.clone()
                            }
                        } else {
                            self.beyond(&t, depth).unwrap_or_else(Types::unknown)
                        }
                    }));
                }
            }
            if !any {
                let as_call = Ref {
                    kind: RefKind::Call,
                    name: s.to_owned(),
                    recv: None,
                    local: None,
                    implicit: None,
                    args: Vec::new(),
                    gives: Vec::new(),
                    boxed: false,
                    explicit_self: false,
                    waits: false,
                    types: 0,
                    given: Vec::new(),
                    how: How::Parent,
                    arrow: false,
                    at: 0,
                    bang: false,
                    made: false,
                    mark: false,
                    lit: false,
                    protocol: false,
                    via: None,
                    via_arg: None,
                    by: None,
                    block: None,
                    from: None,
                    place: 0,
                    line: 0,
                };
                let of = Outcome {
                    recv: t.clone(),
                    ..Outcome::default()
                };
                if let Some(v) = self.std_gives(f, &as_call, &of, s, depth + 1) {
                    t = v;
                    continue;
                }
                // 감싼 것의 값(`ref.value`)은 안의 것이다.
                if t.inner.is_some() && unwraps(s) {
                    next = t.clone().peeled();
                } else if let Some(i) = t
                    .inner
                    .as_ref()
                    .filter(|i| i.has_ours() && matches!(self.family(f), "rust" | "c"))
                {
                    next = self.walk(f, (**i).clone(), std::iter::once(s), depth + 1);
                } else if let Some(v) = self.flowed(f, [(t.clone(), Maybe::Told)]) {
                    next = v;
                } else {
                    return Types {
                        names: BTreeSet::new(),
                        inner: None,
                        ..t
                    };
                }
            }
            next.guessed |= t.guessed;
            next.passed |= t.passed;
            next.maybe = next.maybe.max(t.maybe);
            t = next;
        }
        t
    }

    /// 상속한 것까지 보아 이 이름의 필드 하나.
    fn field_at(&self, o: &Owner, name: &str) -> Option<(usize, usize, bool)> {
        let at = |o: &Owner| {
            self.fields
                .get(o)?
                .get(name)?
                .last()
                .map(|((f, i), s)| (*f, *i, *s))
        };
        match o {
            Owner::Type(t) => self
                .line(*t)
                .iter()
                .find_map(|(u, sure)| at(&Owner::Type(*u)).map(|(f, i, s)| (f, i, s && *sure))),
            o => at(o),
        }
    }

    fn field(&self, t: &Types, name: &str, depth: usize) -> Option<Types> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut out: Option<Types> = None;
        let mut add = |all: &Vec<((usize, usize), bool)>, sure: bool, given: Option<Types>| {
            let mut one = given.unwrap_or_default();
            let written = |(f, i): (usize, usize)| self.files[f].facts.fields[i].ty.is_some();
            // 타입을 적은 필드에 담은 값에서 짐작한 것은 보태지 않는다(`node = node->next();`).
            let typed = all
                .iter()
                .any(|(at, _)| written(*at) && self.field_type(at.0, at.1, depth + 1).has_ours());
            for ((f, i), s) in all {
                let mut x = self.field_type(*f, *i, depth + 1);
                if typed && !written((*f, *i)) && (x.guessed || x.unknown) {
                    continue;
                }
                x.guessed |= !(sure && *s);
                one.merge(x);
            }
            // 타입을 적은 자리가 하나라도 있으면 값에서 모르는 것은 버린다.
            one.unknown &= one.ours.is_empty();
            out.get_or_insert_default().merge(one);
        };
        let mut ours: Vec<DefId> = t.ours.iter().copied().collect();
        // Kotlin의 `Path.SEP`은 동반 객체의 것이다. 클래스 안에서는 이름만으로 쓴다.
        ours.extend(t.ours.iter().flat_map(|d| self.companions(*d)));
        for d in &ours {
            let line = self.line(*d);
            let hit = line
                .iter()
                .find_map(|(u, sure)| Some((self.fields.get(&Owner::Type(*u))?.get(name)?, *sure)));
            if let Some((all, sure)) = hit {
                // 형 매개변수로 적은 필드.
                let ty = all.last().and_then(|((g, i), _)| {
                    let x = &self.files[*g].facts.fields[*i];
                    let own = self
                        .owners(*g, x.place)
                        .into_iter()
                        .find_map(|(o, _)| match o {
                            Owner::Type(t) => Some(t),
                            Owner::Object(..) => None,
                        })?;
                    self.given(*g, x.place, own, x.ty.as_deref()?, t)
                });
                match ty {
                    Some(ty) => add(&Vec::new(), true, Some(ty)),
                    None => add(all, sure, None),
                }
            }
        }
        for (g, k) in &t.objects {
            if let Some(all) = self
                .fields
                .get(&Owner::Object(*g, k.clone()))
                .and_then(|m| m.get(name))
            {
                add(all, true, None);
            } else if let Some(Found::Var(g, i)) = self
                .bases
                .get(&(*g, k.clone()))
                .and_then(|_| self.in_object(*g, k, name))
            {
                add(&vec![((g, i), true)], true, None);
            }
        }
        // C++의 `p->x`에서 p의 클래스에 x가 없으면 `operator->`가 내놓은 것의 x다.
        let cpp = t.ours.iter().all(|d| self.files[d.0].lang.name == "cpp");
        if out.is_none()
            && cpp
            && let Some(to) = self.pointed(t, "operator->", depth + 1)
        {
            out = self.field(&to, name, depth + 1);
        }
        if let Some(o) = &mut out {
            o.guessed |= t.guessed;
        }
        out
    }

    fn field_type(&self, f: usize, i: usize, depth: usize) -> Types {
        self.field_types.get((f, i), depth, || {
            let x = &self.files[f].facts.fields[i];
            // 이름공간 안의 변수에 적은 타입은 그 이름공간에서 찾는다.
            let at = match self.family(f) {
                "c" if self.files[f].facts.places[x.place].own.is_none() => {
                    self.files[f].facts.var_place(i)
                }
                _ => x.place,
            };
            let mut t = match &x.ty {
                Some(t) => self.type_named(f, at, t),
                None => self.eval(f, x.place, &x.value, depth + 1),
            };
            if self.files[f].facts.places[x.place].own.is_none() && self.is_object(f, &x.name) {
                t.objects.insert((f, x.name.clone()));
                t.unknown = false;
            }
            t
        })
    }
}

mod hands;
mod traits;

#[cfg(test)]
mod tests;

/// Dart의 글자 `t`에 붙은 메서드가 돌려주는 것. `toString`은 어떤 값에나 있다.
fn dart_string(t: &Types, name: &str) -> Option<Types> {
    let own = !t.unknown && t.names.iter().any(|n| prim(n) == Some(Prim::Str));
    Some(match name {
        "toString" => Types::named("String"),
        _ if !own => return None,
        "trim" | "trimLeft" | "trimRight" | "substring" | "toLowerCase" | "toUpperCase"
        | "padLeft" | "padRight" | "replaceAll" | "replaceAllMapped" | "replaceFirst"
        | "replaceRange" => Types::named("String"),
        "split" => Types::list(Types::named("String")),
        "indexOf" | "lastIndexOf" | "compareTo" | "codeUnitAt" => Types::named("int"),
        "contains" | "startsWith" | "endsWith" => Types::named("bool"),
        _ => return None,
    })
}

/// 몇째 인자인지, 이름을 붙여 넘겼으면 그 이름.
fn spot(r: &Ref, i: usize) -> String {
    let name = r.args.get(i).and_then(|a| a.name.clone());
    name.unwrap_or_else(|| i.to_string())
}

/// Dart에서 수 `t`를 앞에 두고 셈하거나(`op`) 그것의 메서드를 부른 값의 타입. 모르는 이름이면 `None`이다.
fn dart_number(t: &Types, op: &str) -> Option<&'static str> {
    let is = |n: &str| t.names.contains(n);
    let num = !t.unknown && !t.has_ours() && t.names.iter().all(|n| prim(n) == Some(Prim::Num));
    let one = |n: &str| is(n) && t.names.len() == 1;
    let kept = match op {
        "/" | "toDouble" => "double",
        "~/" | "|" | "&" | "^" | "<<" | ">>" => "int",
        "round" | "floor" | "ceil" | "truncate" | "toInt" => "int",
        "abs" if one("int") => "int",
        "+" | "-" | "*" | "%" | "abs" if one("double") => "double",
        "+" | "-" | "*" | "%" | "abs" => "#n",
        _ => return None,
    };
    (num && !t.names.is_empty()).then_some(kept)
}

/// `a.b.read`처럼 이 필드를 읽은 것이면 그것을 담은 `a.b`.
fn owner_of_field(e: &Expr, field: &str) -> Option<Expr> {
    let cut = |p: &str| {
        let (a, last) = p.rsplit_once('.').unwrap_or(("", p));
        (last == field).then(|| a.to_owned())
    };
    Some(match e {
        Expr::Field(x, n) if n == field => (**x).clone(),
        Expr::Slot(i, rest) => Expr::Slot(*i, cut(rest)?),
        Expr::Import(i, rest) => Expr::Import(*i, cut(rest)?),
        Expr::Path(p) => Expr::Path(cut(p).filter(|a| !a.is_empty())?),
        _ => return None,
    })
}

/// 타입, 이름, 타입 자체에 붙은 것만 보는가.
type Asked = (DefId, String, Option<bool>);
/// 메서드들과, 확실한가. 없으면 `None`이다.
type Members = Option<(Vec<DefId>, bool)>;

/// 구조체와 필드마다, 거기에 넣은 함수들과 무엇인지 모르는 것도 넣었는가.
type Stored = HashMap<(DefId, String), (BTreeSet<DefId>, bool)>;

/// 여럿을 묶어 돌려준 것의 몇째.
fn piece(e: &Expr, i: usize) -> Option<&Expr> {
    match e {
        Expr::Tuple(all) | Expr::List(all) => all.get(i),
        _ => None,
    }
}
