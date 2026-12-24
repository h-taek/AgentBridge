//! 잇기: 파일마다 뽑은 것을 관계로 만든다(spec/02 4.16절).
//!
//! 1. 파일 단위: import를 풀어 파일마다 어떤 이름이 어느 파일에서 왔는지와 통째로 보이는 파일들을 만든다(`Files`).
//! 2. 함수 단위: 부른 이름을 정의에 잇는다. 앞에 붙은 값의 타입을 이 파일의 선언에서 찾고, 없으면 파일 단위의 결과를 따라
//!    값이 온 곳으로 간다. 부른 함수가 돌려준 값은 그 함수로, 매개변수는 그 함수를 부르는 쪽들이 넘긴 값으로 거슬러 간다.
//!    넘긴 값을 또 넘기는 일이 있어 새로 알게 되는 타입이 없을 때까지 되풀이한다.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use super::builtins::{Prim, derefs, is_builtin, is_map, keeps_type, macro_keeps, prim, unwraps};
use super::lang::resolve::{Layout, distance, file_name, nearest};
use super::lang::target;
use super::lang::{
    Def, DefKind, Expr, Extracted, Import, Imports, Lang, Lit, Own, Ref, RefKind, TRAILING, joined,
    split_top, written_arity,
};

/// 되풀이 상한. 값이 이만큼 여러 함수를 거쳐 가면 그 뒤는 모르는 것으로 둔다.
const MAX_ROUNDS: usize = 200;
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

/// `manifests`는 `resolve::is_manifest`인 파일의 (경로, 내용).
pub fn link(files: &[FileFacts], manifests: &[(String, String)]) -> Vec<Edge> {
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
            if let Some(line) = linker.packages[f].get(tf) {
                add(Edge {
                    kind: EdgeKind::Import,
                    from: (f, None),
                    to: (*tf, None),
                    certain: true,
                    line: *line,
                });
            }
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
    let mut edges: Vec<Edge> = edges.into_values().collect();
    edges.sort_by_key(|e| (e.from, e.line, e.kind, e.to));
    edges
}

/// import가 들여온 이름 하나가 가리키는 곳.
struct Binding {
    files: Vec<usize>,
    /// 파일 안의 이름들. 비었으면 모듈 자체다.
    rest: Vec<String>,
    public: bool,
}

/// 통째로 보이는 파일 하나.
struct Open {
    file: usize,
    public: bool,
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
}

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

    /// 이것을 감싼다. `f(x) { f([x]) }`에서 끝없이 겹치지 않게 어느 깊이부터는 안을 모르는 것으로 둔다.
    fn wrapped(self) -> Option<Box<Types>> {
        (self.depth() < 5).then(|| Box::new(self))
    }

    /// 우리 것이 하나라도 있는가.
    fn has_ours(&self) -> bool {
        !self.ours.is_empty()
            || !self.objects.is_empty()
            || !self.modules.is_empty()
            || !self.spaces.is_empty()
    }

    /// 감싼 것을 푼다. 감싼 것이 아니면 그대로다.
    fn peeled(self) -> Types {
        match self.inner {
            Some(i) => Types {
                guessed: i.guessed || self.guessed,
                passed: i.passed || self.passed,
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
}

impl<T> Default for Memo<T> {
    fn default() -> Self {
        Memo {
            now: RefCell::default(),
            before: RefCell::default(),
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

impl<T: Clone + Default + PartialEq> Memo<T> {
    fn get(&self, k: (usize, usize), depth: usize, make: impl FnOnce() -> T) -> T {
        match self.now.borrow().get(&k) {
            Some(Some(t)) => return t.clone(),
            Some(None) => return self.old(k),
            None if depth > MAX_DEPTH => return self.old(k),
            None => {}
        }
        self.now.borrow_mut().insert(k, None);
        let t = make();
        if PEEKING.get() {
            self.now.borrow_mut().remove(&k);
        } else {
            self.now.borrow_mut().insert(k, Some(t.clone()));
        }
        t
    }

    fn old(&self, k: (usize, usize)) -> T {
        self.before
            .borrow()
            .get(&k)
            .cloned()
            .flatten()
            .unwrap_or_default()
    }

    /// 지금까지 알아낸 것 전체의 지문. 순서와 상관없다.
    fn print(&self) -> u64
    where
        T: std::hash::Hash,
    {
        sum(self.before.borrow().iter())
    }

    /// 다음 되풀이로 넘어간다. 달라진 것이 있으면 `true`.
    fn turn(&self) -> bool {
        let now = self.now.take();
        let changed = *self.before.borrow() != now;
        *self.before.borrow_mut() = now;
        changed
    }
}

fn sum(all: impl Iterator<Item = impl std::hash::Hash>) -> u64 {
    use std::hash::BuildHasher;
    let how = std::hash::BuildHasherDefault::<std::hash::DefaultHasher>::default();
    all.fold(0, |n: u64, x| n.wrapping_add(how.hash_one(x)))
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
    /// 파일 → 몸통 없이 선언만 한 C 함수.
    declares: Vec<HashSet<&'a str>>,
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
    parents: HashMap<DefId, Vec<(DefId, bool)>>,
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
            declares: files
                .iter()
                .map(|f| f.facts.declares.iter().map(String::as_str).collect())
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
                if def.nested || def.kind == DefKind::Method {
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
        l.read_imports();
        l.gather();
        // 상속한 타입 안의 타입을 또 상속하기도 한다. 한 번 모은 것으로 다시 푼다.
        for _ in 0..2 {
            let (parents, bases, outside, implemented) = l.inherit();
            (l.parents, l.bases, l.outside, l.implemented) = (parents, bases, outside, implemented);
            l.lines.borrow_mut().clear();
            l.typed.borrow_mut().clear();
            l.names.borrow_mut().clear();
        }
        l
    }

    // ─── 1. 파일 단위 ───

    fn read_imports(&mut self) {
        let files = self.files;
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
                    whole: false,
                })
                .collect();
            let (mut inside, mut spaced, mut links) = (HashMap::new(), HashMap::new(), Vec::new());
            let mut bound: HashMap<&str, Option<Binding>> = HashMap::new();
            let mut given: HashMap<&str, Option<Binding>> = HashMap::new();
            let passes = |import: &Import| f.lang.imports == Imports::Js && import.public;
            let (mut open_types, mut packages) = (Vec::new(), HashMap::new());
            let mut usings = Vec::new();
            let shared = globals
                .get(self.layout.project(&f.path))
                .filter(|_| f.lang.name == "csharp")
                .into_iter()
                .flatten()
                .filter(|(g, _)| *g != i)
                .map(|(_, import)| (usize::MAX, *import));
            for (n, import) in f.facts.imports.iter().enumerate().chain(shared) {
                let (path, found) = self.import_target(f, import);
                if import.open && f.lang.name == "csharp" {
                    usings.push(path);
                }
                let Some(t) = found else {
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
                let b = Some(Binding {
                    files: to,
                    rest: t.rest,
                    public: import.public,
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
                } else {
                    bound.insert(local, b);
                }
            }
            self.bound.push(bound);
            self.given.push(given);
            self.bound_inside.push(inside);
            self.bound_spaces.push(spaced);
            self.open.push(open);
            self.open_types.push(open_types);
            self.usings.push(usings);
            self.imports.push(links);
            self.packages.push(packages);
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
        for i in (0..files.len()).filter(|i| files[*i].lang.imports == Imports::Include) {
            let mut seen: HashSet<usize> = HashSet::from([i]);
            let mut queue: std::collections::VecDeque<(usize, bool)> =
                direct[i].iter().copied().collect();
            let mut all = Vec::new();
            while let Some((x, whole)) = queue.pop_front().filter(|_| all.len() < 400) {
                if seen.insert(x) {
                    all.push(Open {
                        file: x,
                        public: false,
                        hidden: Vec::new(),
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

    /// import가 뜻하는 전체 이름과 파일. C#과 Scala는 놓인 이름공간에서 이어지는 이름도 적는다.
    fn import_target(
        &self,
        f: &FileFacts,
        import: &Import,
    ) -> (String, Option<super::lang::resolve::Target>) {
        let whole = || self.layout.resolve(f.lang, &f.path, import);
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
                if let Some(Own::Def(o)) = &f.facts.places[def.place].own {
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
                    let owners = self.owners(i, def.place).into_iter();
                    far.extend(owners.filter_map(|(o, _)| {
                        if let Owner::Type(t) = o {
                            Some((t, def.name.clone(), (i, d)))
                        } else {
                            None
                        }
                    }));
                }
            }
        }
        for (t, name, d) in far {
            self.inner_types
                .entry(t)
                .or_default()
                .entry(name)
                .or_default()
                .push(d);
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
        self.members = members;
        self.fields = fields;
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
        HashMap<DefId, Vec<(DefId, bool)>>,
        HashMap<(usize, String), Types>,
        HashMap<DefId, BTreeSet<String>>,
        HashMap<DefId, BTreeSet<String>>,
    ) {
        let (mut parents, mut bases, mut outside, mut implemented) = (
            HashMap::<_, Vec<_>>::new(),
            HashMap::<_, Types>::new(),
            HashMap::<_, BTreeSet<String>>::new(),
            HashMap::<_, BTreeSet<String>>::new(),
        );
        for (i, f) in self.files.iter().enumerate() {
            for r in f.facts.refs.iter().filter(|r| r.kind == RefKind::Extends) {
                let t = self.extended(i, r);
                if let Some(Expr::Object(k)) = &r.local {
                    bases.entry((i, k.clone())).or_default().merge(t);
                    continue;
                }
                let me = match &f.facts.places[r.place].own {
                    // 다른 파일에 있는 타입에 구현한 것(`impl T for a::S`)도 그 타입의 것이다.
                    Some(Own::Name(_)) => self
                        .owners(i, r.place)
                        .into_iter()
                        .filter_map(|(o, s)| {
                            if let Owner::Type(d) = o {
                                Some((d, s))
                            } else {
                                None
                            }
                        })
                        .collect(),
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
                        .map(|u| (u, *sure && !t.guessed))
                        .collect();
                    parents.entry(*d).or_default().extend(up);
                    if t.ours.is_empty() {
                        outside.entry(*d).or_default().insert(r.name.clone());
                    }
                }
                if let (true, Some(Own::Name(n))) = (me.is_empty(), &f.facts.places[r.place].own) {
                    let name = n.split('<').next().unwrap_or(n).to_owned();
                    let any = name.len() == 1 && name.starts_with(char::is_uppercase);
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
        (parents, bases, outside, implemented)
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
        let up = self.parents.get(&t).cloned().unwrap_or_default();
        let mut out = vec![(t, true)];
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
            let mut seen = HashSet::from([t]);
            out.extend(lists.into_iter().flatten().filter(|(x, _)| seen.insert(*x)));
        }
        let out = Rc::new(out);
        self.lines.borrow_mut().insert(t, out.clone());
        out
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
        if mains.len() == 1 || split || chosen && same_dir() {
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
        self.tops[f]
            .get(&key)
            .into_iter()
            .flatten()
            .map(|d| (f, *d))
            .collect()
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
            Some(Some(b)) if again && (b.public || within()) => return self.binding(f, b, seen),
            Some(None) if again && within() => return Found::Foreign,
            _ => {}
        }
        if again {
            for o in &self.open[f] {
                if (o.public || within()) && !o.hidden.iter().any(|h| h == name) {
                    match self.top(o.file, name, f, seen) {
                        Found::Nothing => {}
                        found => return found,
                    }
                }
            }
        }
        Found::Nothing
    }

    /// 객체에 든 함수나 값.
    fn in_object(&self, f: usize, key: &str, name: &str) -> Option<Found> {
        let o = Owner::Object(f, key.to_owned());
        if let Some(m) = self.members.get(&o).and_then(|m| m.get(name)) {
            return Some(Found::Defs(m.iter().map(|(d, _)| *d).collect(), true));
        }
        let own = self
            .fields
            .get(&o)
            .and_then(|m| m.get(name)?.last().copied());
        let Some(((f, i), _)) = own else {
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
        let key = (f, place, name.to_owned());
        // 서로를 가리키는 이름은 뜻하는 것이 없다.
        match self.names.borrow().get(&key) {
            Some(Some(found)) => return found.clone(),
            Some(None) => return Found::Nothing,
            None => {}
        }
        self.names.borrow_mut().insert(key.clone(), None);
        let found = self.name_at(f, place, name);
        // 메서드를 모으는 동안에는 타입 안의 것을 아직 모른다.
        if self.members.is_empty() {
            self.names.borrow_mut().remove(&key);
        } else {
            self.names.borrow_mut().insert(key, Some(found.clone()));
        }
        found
    }

    fn name_at(&self, f: usize, place: usize, name: &str) -> Found {
        let (ns, family) = (self.ns(f, place), self.family(f));
        for p in prefixes(ns) {
            let own = self.own(f, p, name);
            if !own.is_empty() {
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
                let using = facts.using.iter().map(String::as_str);
                prefixes(ns).chain(using).map(str::to_owned).collect()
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
                let here: Vec<DefId> = all.iter().copied().filter(sees).collect();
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
            for o in self.open[f]
                .iter()
                .filter(|o| !o.hidden.iter().any(|h| h == name))
            {
                match self.top(o.file, name, f, &mut HashSet::new()) {
                    Found::Defs(d, true) => hits.extend(d),
                    Found::Nothing => {}
                    found if hits.is_empty() => return found,
                    _ => {}
                }
                // 이름을 통째로 들여오는 언어는 뒤의 import가 앞의 것을 덮거나 겹치면 오류다. 패키지는 모두 본다.
                if !hits.is_empty()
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
                .filter(|d| self.files[d.0].facts.package == *package)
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
        Found::Nothing
    }

    fn binding(&self, f: usize, b: &Binding, seen: &mut HashSet<usize>) -> Found {
        if b.rest.is_empty() {
            return Found::Module(b.files.clone());
        }
        self.dig(f, &b.files, &b.rest, seen)
    }

    /// 파일들 안에서 `Outer.Inner.name`을 찾는다. 앞부분은 이름공간이거나 타입이다.
    fn dig(&self, f: usize, files: &[usize], rest: &[String], seen: &mut HashSet<usize>) -> Found {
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
                    match own {
                        Some((_, d)) => Found::Defs(d.iter().map(|d| (*x, *d)).collect(), true),
                        None => Found::Nothing,
                    }
                };
                let found = match found {
                    Found::Nothing if k == 0 => block(*x).unwrap_or(Found::Nothing),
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
            let Found::Defs(mut d, mut sure) = self.pick(f, hits) else {
                continue;
            };
            for name in rest[k + 1..].iter().filter(|n| *n != "Companion") {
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
                match types.iter().find_map(|t| self.member(*t, name)) {
                    Some((m, s)) => {
                        d = m;
                        sure &= s;
                    }
                    None => {
                        let field = types.iter().find_map(|t| {
                            self.fields
                                .get(&Owner::Type(self.main(t)))?
                                .get(name)?
                                .last()
                        });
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
            .find_map(|(u, _)| self.inner_types.get(u)?.get(name))
            .cloned()
            .unwrap_or_default()
    }

    /// 이름공간 `space` 안의 이름.
    fn in_space(&self, f: usize, space: &str, name: &str) -> Found {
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
        if family == "c" {
            let visible: Vec<DefId> = all
                .iter()
                .copied()
                .filter(|d| {
                    d.0 == f
                        || self.open[f]
                            .iter()
                            .any(|o| o.file == d.0 && (o.whole || !self.def(*d).private))
                })
                .collect();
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
                // 선언만 보이고 정의는 다른 파일에 있다. 이름공간까지 같으니 하나뿐이면 그것이다.
                return match self.pick(f, all) {
                    Found::Defs(d, _) => Found::Defs(d, false),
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

    /// 앞부분이 이름공간인 경로인가. 남은 마디 수도 돌려준다.
    fn space_of(
        &self,
        f: usize,
        place: usize,
        segs: &[&str],
        absolute: bool,
    ) -> Option<(String, usize)> {
        let family = self.family(f);
        if !matches!(family, "c" | "csharp" | "ruby" | "php" | "jvm") {
            return None;
        }
        let facts = &self.files[f].facts;
        let full = facts.full(self.ns(f, place));
        // Java 계열의 패키지 이름은 늘 전체를 적는다.
        let mut roots: Vec<&str> = if absolute || family == "jvm" {
            vec![""]
        } else {
            prefixes(&full).collect()
        };
        roots.extend(facts.using.iter().map(String::as_str));
        (1..=segs.len()).rev().find_map(|n| {
            let path = segs[..n].join(".");
            let hit = roots
                .iter()
                .map(|r| joined(r, &path))
                .find(|s| self.spaces.contains(&(family, s.clone())))?;
            Some((hit, segs.len() - n))
        })
    }

    // ─── 타입 이름 ───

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
        // `class Handler(Handler)`: 자기 자신이 아니라 들여온 것이다.
        if let Some(d) = r.from.filter(|d| t.ours.remove(&(f, *d)))
            && t.ours.is_empty()
        {
            let _ = d;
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

    fn type_one(&self, f: usize, place: usize, one: &str) -> Types {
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
        let family = self.family(f);
        let last = base.rsplit(['.', ':', '\\']).next().unwrap_or(base);
        let t = if base == "[]" {
            Types::named("[]")
        } else if matches!(base, "Self" | "self" | "static" | "this" | "instancetype") {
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
            self.type_path(f, place, base)
        };
        let t = self.of_arity(f, t, args.len());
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
                // `type Result<T> = std::result::Result<T, Error>`
                let inner = arg
                    .filter(|_| !real.has_ours())
                    .map(Box::new)
                    .or(real.inner);
                return Types {
                    inner,
                    guessed: real.guessed || t.guessed,
                    ..real
                };
            }
        }
        if !t.ours.is_empty() {
            let given = args.iter().map(|a| self.type_named(f, place, a)).collect();
            return Types { given, ..t };
        }
        // 목록과 사전은 마지막 것이, 나머지는 첫 것이 안에 든 것이다.
        let map = is_map(last);
        let arg = if map { args.last() } else { args.first() };
        let Some(arg) = arg.filter(|a| !a.is_empty()) else {
            return t;
        };
        let inner = self.type_named(f, place, arg);
        if derefs(family, last) {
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
                return t;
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
            t.ours.extend(self.inner(*d, last));
        }
        if !t.ours.is_empty() {
            return Types {
                ours: t.ours,
                guessed: t.guessed || found.guessed,
                ..Types::default()
            };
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
            Some((space, 0)) => Types {
                spaces: [space].into(),
                ..Types::default()
            },
            Some((space, left)) => {
                let mut t = self.types_of(self.in_space(f, &space, segs[segs.len() - left]), "");
                for s in &segs[segs.len() - left + 1..] {
                    t.ours = t.ours.iter().flat_map(|d| self.inner(*d, s)).collect();
                }
                t
            }
            None => Types::foreign(),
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
            Some(Own::Name(n)) => return self.type_named(f, place, n),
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
            for (u, sure) in self.parents.get(&self.main(d)).into_iter().flatten() {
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
        let mut seen: HashMap<u64, usize> = HashMap::new();
        for round in 0..MAX_ROUNDS {
            let (all, changed) = self.round();
            if !changed {
                return all;
            }
            // 서로를 가리키는 값들은 몇 가지 답을 오가기도 한다. 같은 상태로 돌아오면 더 돌아도 같다.
            if round >= 8
                && let Some(before) = seen.insert(self.print(), round)
            {
                return self.agreed(all, round - before);
            }
        }
        self.agreed(self.round().0, 1)
    }

    /// 다음 `more`번의 답이 모두 같은 것만 확실하다.
    fn agreed(&self, all: Linked, more: usize) -> Linked {
        let mut out: HashMap<(usize, usize), Outcome> = all.into_iter().collect();
        for _ in 0..more {
            let next: HashMap<_, _> = self.round().0.into_iter().collect();
            for (k, o) in &mut out {
                o.certain &= next
                    .get(k)
                    .is_some_and(|n| n.certain && n.targets == o.targets);
            }
        }
        let mut out: Vec<_> = out.into_iter().collect();
        out.sort_unstable_by_key(|(k, _)| *k);
        out
    }

    fn print(&self) -> u64 {
        [
            self.calls.print(),
            self.slots.print(),
            self.results.print(),
            self.hands.print(),
            self.field_types.print(),
            sum(self.passed.borrow().iter()),
            sum(self.handed.borrow().iter()),
        ]
        .into_iter()
        .fold(0, |a, b| a.rotate_left(7) ^ b)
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
                if !o.targets.is_empty() {
                    all.push(((f, i), o));
                }
            }
        }
        handed.retain(|_, h| !h.0.is_empty());
        let mut changed = self.calls.turn();
        changed |= self.slots.turn();
        changed |= self.results.turn();
        changed |= self.hands.turn();
        changed |= self.field_types.turn();
        changed |= *self.passed.borrow() != next;
        changed |= *self.handed.borrow() != handed;
        *self.passed.borrow_mut() = next;
        *self.handed.borrow_mut() = handed;
        (all, changed)
    }

    /// 인자 `i`가 들어가는 매개변수.
    fn param_for(&self, def: &Def, tf: usize, r: &Ref, i: usize, on_type: bool) -> Option<usize> {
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
        let before = (def.ext.is_some() && self.family(tf) == "csharp"
            || self.family(tf) == "solidity")
            && r.recv.is_some()
            && r.args.len() < def.params.len();
        let at = (i + usize::from(before)).checked_sub(usize::from(explicit))?;
        def.params.get(at).copied()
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
    fn runs(&self, f: usize, i: usize, depth: usize) -> Option<bool> {
        let r = &self.files[f].facts.refs[i];
        let outer = match r.via {
            Some(m) if m != i && depth < MAX_DEPTH => self.runs(f, m, depth + 1),
            _ => Some(true),
        };
        let o = self.outcome(f, i, depth + 1);
        let mut each = o.targets.iter().map(|d| self.def(*d).keeps);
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

    fn outcome(&self, f: usize, i: usize, depth: usize) -> Outcome {
        self.calls.get((f, i), depth, || {
            let mut o = self.reached(f, i, depth);
            let via = self.files[f].facts.refs[i].via;
            if o.certain && via.is_some_and(|m| self.runs(f, m, depth).is_none()) {
                o.certain = false;
            }
            o
        })
    }

    fn reached(&self, f: usize, i: usize, depth: usize) -> Outcome {
        {
            let r = &self.files[f].facts.refs[i];
            match (&r.recv, r.kind) {
                (_, RefKind::Extends) => {
                    let t = self.extended(f, r);
                    Outcome {
                        certain: !t.guessed,
                        targets: t.ours.into_iter().collect(),
                        ..Outcome::default()
                    }
                }
                (_, RefKind::Call)
                    if r.via.is_some_and(|m| self.runs(f, m, depth) == Some(false)) =>
                {
                    Outcome {
                        foreign: true,
                        ..Outcome::default()
                    }
                }
                (None, _) => self.bare(f, r, depth),
                (Some(recv), _) if self.is_super(f, recv) => self.on_super(f, r),
                (Some(recv), _) => {
                    let t = self.eval(f, r.place, recv, depth + 1);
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
                    x.nested && x.name == me.name && x.place == me.place && x.parent == me.parent
                };
                let all = self.files[f]
                    .facts
                    .defs
                    .iter()
                    .enumerate()
                    .filter(|(i, x)| i == d || self.family(f) == "rust" && me.nested && twin(x));
                self.defs(f, all.map(|(i, _)| (f, i)).collect(), true, r)
            }
            Expr::Import(i, rest) if rest.is_empty() => match self.bound_inside[f].get(i) {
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
                if !p.contains(['.', ':', '\\']) && !matches!(p.as_str(), "self" | "super") =>
            {
                match self.named(f, place, p) {
                    Found::Var(..) | Found::Nothing => Outcome::default(),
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
            // 함수가 돌려준 함수.
            Expr::Call(i) => {
                let o = self.outcome(f, *i, depth + 1);
                let mut out: Option<Outcome> = None;
                for d in &o.targets {
                    let def = self.def(*d);
                    if def.kind.holds_methods() {
                        return Outcome::default();
                    }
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

    /// 함수처럼 부를 수 있게 만든 객체를 부른 것.
    fn call_value(&self, f: usize, t: &Types, r: &Ref) -> Option<Outcome> {
        let name = match self.files[f].lang.name {
            "python" => "__call__",
            "swift" => "callAsFunction",
            "php" => "__invoke",
            "kotlin" => "invoke",
            "scala" => "apply",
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
            let all: BTreeSet<DefId> = d
                .into_iter()
                .filter(|d| matches!(self.def(*d).kind, DefKind::Function | DefKind::Method))
                .collect();
            (!all.is_empty()).then_some(all)
        };
        match e {
            Expr::Lit(super::lang::Lit::Fn) => Some(BTreeSet::new()),
            Expr::Def(d, rest) if rest.is_empty() => plain(vec![(f, *d)]),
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
            Expr::Path(p) if !p.contains(['.', ':', '\\']) => match self.named(f, place, p) {
                Found::Defs(d, true) => plain(d),
                _ => None,
            },
            Expr::Path(_) | Expr::Slot(..) | Expr::Field(..) => {
                let (of, name) = split_last(e)?;
                let t = peek(|| self.eval(f, place, &of, MAX_DEPTH));
                if t.guessed || t.unknown {
                    return None;
                }
                let mut out = BTreeSet::new();
                for d in &t.ours {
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
            passed |= slots[i].param.is_some();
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
                let all = m.iter().find_map(|m| Some((*m, self.export_all(*m)?)));
                all.map_or(Outcome::default(), |(m, e)| {
                    self.through(m, 0, e, &abroad(r, f == m), depth + 1, seen)
                })
            }
            Found::Space(_) | Found::Nothing | Found::Vague => Outcome::default(),
        }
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

    /// 앞에 아무것도 없는 호출.
    fn bare(&self, f: usize, r: &Ref, depth: usize) -> Outcome {
        if let Some(e) = &r.local {
            let o = self.through(f, r.place, e, r, depth, &Seen::default());
            if !o.targets.is_empty() || depth > MAX_DEPTH {
                return o;
            }
            let t = self.eval(f, r.place, e, depth + 1);
            return self.call_value(f, &t, r).unwrap_or(o);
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
                    if let Some((mut all, mut sure)) = self.callable(f, *d, r) {
                        if family == "ruby" {
                            // 클래스 메서드에서는 클래스 메서드를, 값의 메서드에서는 값의 메서드를 부른다.
                            let me = r.from.is_some_and(|x| self.def((f, x)).on_type);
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
                    let inner = self.inner(*d, &r.name);
                    if !inner.is_empty() {
                        return Outcome {
                            targets: inner,
                            certain: !t.guessed,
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
                .filter(|((a, b), _)| (*a..=*b).contains(&r.line))
                .map(|((a, _), x)| (a, x))
                .collect();
            mixed.sort_by_key(|(a, x)| (std::cmp::Reverse(*a), std::cmp::Reverse(x.line)));
            for (_, x) in mixed {
                let t = self.extended(f, x);
                for d in &t.ours {
                    if let Some((all, sure)) = self.callable(f, *d, r) {
                        let mut o = self.defs(f, all, sure && !t.guessed, r);
                        o.recv = t.clone();
                        return o;
                    }
                }
            }
        }
        match self.named(f, r.place, &r.name) {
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
                    let t = self.known(f, found, depth + 1);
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
        self.guess(f, r, |d, inner| {
            !(d.nested || inner && d.kind.holds_methods())
                && match d.kind {
                    DefKind::Macro => true,
                    _ if family == "rust" => false,
                    DefKind::Method => own_methods,
                    DefKind::Type | DefKind::Interface => false,
                    _ => true,
                }
        })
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
                ext(d).and_then(|e| self.fits(&self.type_named(d.0, self.def(*d).place, e), &t))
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
            // Objective-C의 프로토콜에는 부를 몸통이 없다.
            let real = |u: &DefId| {
                self.files[d.0].lang.name != "objc" || self.def(*u).kind != DefKind::Interface
            };
            let line = self.line(*d);
            let hit = line
                .iter()
                .skip(1)
                .filter(|(u, _)| real(u))
                .find_map(|(u, sure)| {
                    let all = self.members.get(&Owner::Type(*u))?;
                    let all = all.get(&canon(self.family(f), &r.name))?;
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
            if let Found::Defs(d, s) = self.in_space(f, s, &r.name) {
                add(d, s, &mut targets);
            }
        }
        let on_type = self.on_type(f, r, t);
        // Scala의 클래스와 동반 객체는 이름이 같다. 타입에 부르면 객체의 것이고 값에 부르면 클래스의 것이다.
        let companion = |x: &DefId| {
            self.files[x.0].lang.name != "scala"
                || self.def(*x).on_type == t.itself
                || !t.ours.iter().any(|y| {
                    self.def(*y).on_type == t.itself && self.def(*y).name == self.def(*x).name
                })
        };
        for x in t.ours.iter().filter(|x| companion(x)) {
            let mut found = self.callable(f, *x, r);
            // 클래스의 메서드와 그 객체의 메서드가 이름을 함께 쓰기도 한다.
            if let Some((d, s)) = &mut found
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
                    } else if let Some((g, i, s)) =
                        self.field_at(&Owner::Type(self.main(x)), &r.name)
                    {
                        let o =
                            self.call_found(f, Found::Var(g, i), r, depth + 1, &Seen::default());
                        add(o.targets, o.certain && s, &mut targets);
                    }
                }
            }
        }
        for (g, k) in &t.objects {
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
        targets.sort_unstable();
        targets.dedup();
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
        let mut o = self.on_ours(f, r, &t, depth);
        // 밖의 타입이 감싼 것(`Option<T>`)에서, 감싼 타입의 메서드 이름이 아니면 안의 것을 부른 것이다.
        if o.targets.is_empty()
            && let Some(inner) = &t.inner
            && !is_builtin(family, &r.name)
            && !keeps_type(&r.name)
            && !t.names.contains("[]")
        {
            o = self.on_ours(f, r, inner, depth);
        }
        if o.targets.is_empty() {
            let (d, sure) = self.added(f, r, &t);
            if !d.is_empty() {
                o = Outcome {
                    targets: d,
                    certain: sure,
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
                    let mine = mine && (!global || g == f || self.fits(&to, t) == Some(true));
                    if mine && (ty.is_empty() || self.fits(&to, t) != Some(false)) {
                        let l = self.type_named(g, *place, lib);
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
            let (hits, one) = self.select_as(f, hits, r, false, true);
            return (
                hits,
                one && (!t.unknown || t.has_ours() || !t.names.is_empty()),
            );
        }
        let all = self
            .by_name
            .get(&(family, canon(family, &r.name)))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let (mut fit, mut maybe) = (Vec::new(), Vec::new());
        // 어떤 타입에나 붙는 것(`implicit class X[T](v: T)`)은 앞에 붙은 것에 같은 이름의 메서드가 없을 때만 불린다.
        let mut loose = false;
        let shift = usize::from(self.files[f].lang.name == "csharp");
        for d in all.iter().copied().filter(|d| {
            self.def(*d).ext.is_some()
                && (family == "rust" || self.takes(d, r.args.len() + shift))
                && self.sees(f, r, *d)
        }) {
            let def = self.def(d);
            let ext = def.ext.as_deref().unwrap_or("");
            let fits = if family == "rust" {
                self.implements(d, t)
            } else if ext.is_empty() || ext.len() == 1 {
                loose |= t.foreign && !t.has_ours() && is_builtin(family, &r.name);
                Some(true)
            } else if let Some(i) = def.generics.iter().position(|g| g == ext) {
                // `fun <T : Shape> T.draw()`는 Shape에 붙는다. 조건이 없으면 어떤 타입에나 붙는다.
                match def.bounds.get(i).filter(|b| !b.is_empty()) {
                    Some(b) => self.fits(&self.type_named(d.0, def.place, b), t),
                    None => {
                        loose |= t.foreign && !t.has_ours() && is_builtin(family, &r.name);
                        Some(true)
                    }
                }
            } else {
                self.fits(&self.type_named(d.0, def.place, ext), t)
            };
            match fits {
                Some(true) => fit.push(d),
                None => maybe.push(d),
                Some(false) => {}
            }
        }
        if !fit.is_empty() {
            return match self.pick(f, fit) {
                Found::Defs(d, sure) => {
                    let (d, one) = self.select(f, d, r, false);
                    // 앞에 붙은 것을 모르면 그것에 같은 이름의 메서드가 있는지도 모른다.
                    let known = !t.unknown || t.has_ours() || !t.names.is_empty();
                    (d, sure && one && known && !t.guessed && !loose)
                }
                _ => (Vec::new(), false),
            };
        }
        // 맞는지 알 수 없으면 하나뿐일 때만 추정으로 잇는다.
        if maybe.len() == 1 && !is_builtin(family, &r.name) {
            (maybe, false)
        } else {
            (Vec::new(), false)
        }
    }

    /// 덧붙인 타입 `to`에 앞에 붙은 것이 맞는가. 알 수 없으면 `None`.
    fn fits(&self, to: &Types, t: &Types) -> Option<bool> {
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
        let same = to.names.iter().any(|a| {
            t.names
                .iter()
                .any(|b| a == b || class(a).is_some() && class(a) == class(b) && b.starts_with('#'))
        });
        if same {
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
            return Some(true);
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

    /// 이 파일에서 덧붙인 함수 `d`가 보이는가.
    fn sees(&self, f: usize, r: &Ref, d: DefId) -> bool {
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
            return d.0 == f
                && mine.iter().any(|m| {
                    self.line(*m).iter().any(|(u, _)| {
                        self.owners(d.0, def.place)
                            .iter()
                            .any(|(o, _)| *o == Owner::Type(*u))
                    })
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
        let all: Vec<DefId> = all
            .iter()
            .copied()
            .filter(|d| {
                keep(self.def(*d), self.within_type(*d)) && (d.0 == f || !self.def(*d).private)
            })
            .collect();
        let Some(near) = self.nearest(f, &all) else {
            return Outcome::default();
        };
        // 한 파일 안에서 담은 타입이 다른 것이 여럿이면 고르지 않는다.
        let parents: HashSet<_> = near.iter().map(|d| self.def(*d).place).collect();
        if parents.len() > 1 {
            return Outcome::default();
        }
        // 넣은 머리말에 선언한 C 함수는 프로그램에 정의가 하나뿐이다.
        let declared = family == "c"
            && r.recv.is_none()
            && all.iter().map(|d| d.0).collect::<BTreeSet<_>>().len() == 1
            && self.open[f]
                .iter()
                .map(|o| o.file)
                .chain([f])
                .any(|x| self.declares[x].contains(r.name.as_str()));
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
        let name = canon(self.family(t.0), name);
        let line = self.line(t);
        let of = |u: &DefId| self.members.get(&Owner::Type(*u))?.get(&name);
        // 인터페이스에 선언만 한 것보다 상속하거나 섞어 넣은 몸통이 먼저다.
        let declared = |u: &DefId| {
            self.def(*u).kind == DefKind::Interface
                && of(u).is_some_and(|all| all.iter().all(|(d, _)| self.def(*d).bare))
        };
        let bodies = line.iter().any(|(u, _)| of(u).is_some() && !declared(u));
        line.iter().find_map(|(u, sure)| {
            if bodies && declared(u) {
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
        all.sort_unstable();
        all.dedup();
        let Some(first) = all.first().copied() else {
            return (all, false);
        };
        let lang = self.files[first.0].lang;
        if lang.name == "rust" {
            // 매크로와 함수는 이름을 따로 쓴다.
            all.retain(|d| (self.def(*d).kind == DefKind::Macro) == r.bang);
            if all.is_empty() {
                return (all, false);
            }
        }
        if matches!(lang.name, "rust" | "go") && all.len() > 1 {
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
        let types = all.iter().all(|d| self.def(*d).kind.holds_methods());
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
                    return self.select(f, apply, r, on_type);
                }
            }
            if !classes.is_empty() {
                all = classes;
            }
        }
        if types && lang.name == "csharp" {
            all = keep(all, &|d| self.def(*d).generics.len() == r.types);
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
            all.retain(|d| self.def(*d).kind != DefKind::Method || self.def(*d).labels == names);
        }
        if all.len() < 2 || types {
            return (all, true);
        }
        // 몸통이 있는 것이 정의다.
        if all.iter().any(|d| !self.def(*d).bare) {
            all.retain(|d| !self.def(*d).bare);
        }
        // Rust에서 `From<A>`와 `From<B>`를 구현하면 이름이 같은 메서드가 여럿이다.
        let rust = lang.name == "rust"
            && all
                .iter()
                .all(|d| self.def(*d).target.is_none() && self.files[d.0].facts.target.is_none())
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
        if lang.name == "swift" && all.iter().any(|d| only(d) != only(&all[0])) {
            let own = r.recv.is_none() || matches!(&r.recv, Some(Expr::Path(p)) if p == "self");
            if let Some(x) = r.from.filter(|_| own) {
                let me = only(&(f, x));
                all = keep(all, &|d| only(d) == me);
            }
        }
        all = keep(all, &|d| {
            let shift = usize::from(
                self.def(*d).ext.is_some() && lang.name == "csharp" && r.recv.is_some()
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
            all = keep(all, &|d| {
                let def = self.def(*d);
                let first = def.sign.len() - def.params.len();
                (0..n).all(|i| {
                    let Some(have) = r.args[i].arity else {
                        return true;
                    };
                    let at = self.param_for(def, d.0, r, i, on_type);
                    let at = at.and_then(|p| def.params.iter().position(|x| *x == p));
                    let want = at.and_then(|i| written_arity(&def.sign[first + i]));
                    want.is_none_or(|w| w == have)
                })
            });
        }
        // C++의 `begin()`과 `begin() const`. 앞에 붙은 것이 바꿀 수 없는 것이면 뒤의 것을 부른다.
        let fixed = |d: &DefId| self.def(*d).sign.first().is_some_and(|s| s == "const");
        if all.len() > 1 && lang.family == "c" && all.iter().any(fixed) && !all.iter().all(fixed) {
            let slots = &self.files[f].facts.slots;
            let want = match &r.recv {
                None => r.from.map(|x| fixed(&(f, x))),
                Some(Expr::Path(p)) if p == "self" => r.from.map(|x| fixed(&(f, x))),
                Some(Expr::Slot(i, rest)) if rest.is_empty() && slots[*i].ty.is_some() => {
                    Some(slots[*i].fixed)
                }
                _ => None,
            };
            if let Some(want) = want {
                all = keep(all, &|d| fixed(d) == want);
            }
        }
        // C 계열의 포인터와 값.
        if all.len() > 1 && lang.family == "c" {
            all = keep(all, &|d| {
                (0..n).all(|i| {
                    let slots = &self.files[f].facts.slots;
                    let points = r.args[i].points;
                    let have = match &r.args[i].value {
                        Expr::Slot(s, rest) if rest.is_empty() && slots[*s].ty.is_some() => {
                            i8::from(slots[*s].pointer) + points > 0
                        }
                        Expr::Type(_) => points > 0,
                        _ => return true,
                    };
                    let p = self.param_for(self.def(*d), d.0, r, i, on_type);
                    p.is_none_or(|p| self.files[d.0].facts.slots[p].pointer == have)
                })
            });
        }
        let mut one = true;
        let mut args_known = true;
        if all.len() > 1 {
            let args: Vec<Types> = r
                .args
                .iter()
                .map(|a| self.shallow(f, r.place, &a.value))
                .collect();
            args_known = args
                .iter()
                .all(|a| !a.unknown && !a.guessed && *a != Types::default());
            if lang.name == "csharp" {
                all = keep(all, &|d| self.allows(*d, r, &args));
            }
            all = keep(all, &|d| {
                (0..n).all(|i| {
                    let def = self.def(*d);
                    let slots = &self.files[d.0].facts.slots;
                    let ty = self
                        .param_for(def, d.0, r, i, on_type)
                        .and_then(|p| slots[p].ty.as_ref());
                    ty.is_none_or(|t| {
                        self.accepts(lang.family, &self.type_named(d.0, def.inside, t), &args[i])
                    })
                })
            });
            // 받을 수 있는 것이 여럿이면 타입이 꼭 맞는 것이 이긴다. 모르는 인자가 있으면 확실하지 않다.
            if all.len() > 1 {
                let exact = |d: &DefId| {
                    let def = self.def(*d);
                    let hit = |i: &usize| {
                        let ty = self
                            .param_for(def, d.0, r, *i, on_type)
                            .and_then(|p| self.files[d.0].facts.slots[p].ty.as_ref());
                        ty.map_or(0, |t| {
                            let to = self.type_named(d.0, def.inside, t);
                            if self.exact(lang.name == "rust", &to, &args[*i]) {
                                return 3;
                            }
                            // `int`를 `Number`에 넘기는 것처럼 갈래만 같다. 글자 하나는 수가 아니다.
                            let class = |t: &Types| t.names.iter().find_map(|n| prim(n));
                            let letter = |t: &Types| {
                                t.names
                                    .iter()
                                    .any(|n| matches!(n.as_str(), "char" | "Char" | "Character"))
                            };
                            usize::from(
                                class(&to).is_some()
                                    && class(&to) == class(&args[*i])
                                    && letter(&to) == letter(&args[*i]),
                            )
                        })
                    };
                    (0..n).map(|i| hit(&i)).sum::<usize>()
                };
                let best = all.iter().map(exact).max().unwrap_or(0);
                let before = all.len();
                all.retain(|d| exact(d) == best);
                one = all.len() == before
                    || args
                        .iter()
                        .all(|a| !a.unknown && !a.guessed && *a != Types::default());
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
                    self.def(*d).ext.is_some() && lang.name == "csharp" && r.recv.is_some(),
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
        // 매개변수까지 같으면 조건에 따라 골라 쓰는 한 함수다.
        let shape = |d: &DefId| (self.def(*d).types, &self.def(*d).sign, only(d));
        if all.len() < 2 || all.iter().all(|d| shape(d) == shape(&all[0])) {
            return (all, one);
        }
        (vec![all[0]], false)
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
                _ => return true,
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

    /// 부르는 쪽의 조건(`cfg(unix)`, `x_linux.go`)과 함께 참일 수 없는 것을 뺀다.
    fn same_condition(&self, f: usize, r: &Ref, all: Vec<DefId>) -> Vec<DefId> {
        let of = |x: usize, d: Option<usize>| {
            let facts = &self.files[x].facts;
            let own = d.and_then(|d| facts.defs[d].target.as_deref());
            target::both(facts.target.as_deref(), own)
        };
        let Some(me) = of(f, r.from) else { return all };
        let kept: Vec<DefId> = all
            .iter()
            .copied()
            .filter(|d| !of(d.0, Some(d.1)).is_some_and(|c| target::apart(&me, &c)))
            .collect();
        if kept.is_empty() { all } else { kept }
    }

    /// 이 인자들로 부를 수 있는가. 모르는 것은 부를 수 있는 것으로 본다.
    fn applies(&self, f: usize, d: DefId, r: &Ref) -> bool {
        let def = self.def(d);
        self.takes(&d, r.args.len())
            && r.args.iter().enumerate().all(|(i, a)| {
                let ty = self
                    .param_for(def, d.0, r, i, false)
                    .and_then(|p| self.files[d.0].facts.slots[p].ty.as_ref());
                ty.is_none_or(|t| {
                    let arg = self.shallow(f, r.place, &a.value);
                    self.accepts(self.family(d.0), &self.type_named(d.0, def.inside, t), &arg)
                })
            })
    }

    /// 인자 `n`개로 부를 수 있는가.
    fn takes(&self, d: &DefId, n: usize) -> bool {
        let def = self.def(*d);
        let most = def.params.len();
        n >= most.saturating_sub(def.optional) && (n <= most || def.variadic)
    }

    /// 부를 수 있는 멤버. Kotlin은 인자 수가 맞는 멤버가 없으면 이름이 같은 확장 함수를 부른다.
    fn callable(&self, f: usize, t: DefId, r: &Ref) -> Option<(Vec<DefId>, bool)> {
        let (mut all, sure) = self.member(t, &r.name)?;
        // 자기 타입의 것으로 부를 수 없으면 상속한 타입의 오버로드다.
        if matches!(
            self.files[t.0].lang.name,
            "java" | "csharp" | "scala" | "kotlin"
        ) && !all.iter().any(|d| self.applies(f, *d, r))
        {
            let name = canon(self.family(t.0), &r.name);
            for (u, s) in self.line(t).iter() {
                let more = self
                    .members
                    .get(&Owner::Type(*u))
                    .and_then(|m| m.get(&name));
                let more: Vec<DefId> = more.into_iter().flatten().map(|(d, _)| *d).collect();
                if more
                    .iter()
                    .any(|d| !all.contains(d) && self.applies(f, *d, r))
                {
                    return Some((more, *s));
                }
            }
        }
        if self.files[t.0].lang.name == "kotlin" {
            all.retain(|d| self.takes(d, r.args.len()));
        }
        (!all.is_empty()).then_some((all, sure))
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
            return if to.ours.is_empty() {
                // 밖의 타입을 상속하지 않은 우리 타입은 밖의 타입을 받는 자리에 넣지 못한다.
                let closed = matches!(family, "jvm" | "csharp")
                    && arg.ours.iter().all(|d| {
                        // Java의 애너테이션은 적지 않아도 밖의 타입을 상속한다.
                        self.def(*d).kind != DefKind::Interface
                            && self
                                .line(*d)
                                .iter()
                                .all(|(u, _)| self.outside.get(u).is_none_or(BTreeSet::is_empty))
                    });
                want.is_empty() && !(closed && to.foreign && !to.names.is_empty())
            } else {
                self.fits(to, arg) != Some(false)
            };
        }
        if !to.ours.is_empty() {
            return have.is_empty() && !arg.foreign;
        }
        // 밖의 타입의 값은 수나 참거짓 자리에 넣지 못한다. 별칭은 이름만 다른 수일 수 있다.
        if family == "csharp" && have.is_empty() && arg.foreign && !arg.names.is_empty() {
            let plain = |p: &Prim| matches!(p, Prim::Num | Prim::Bool);
            return !want.iter().all(plain) || want.is_empty();
        }
        want.is_empty() || have.is_empty() || !want.is_disjoint(&have)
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
        let same = |a: &String, b: &String| {
            // Rust에서 `"…"`는 `str`이고 `String`이 아니다.
            a == b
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
                self.known(f, Found::Defs(vec![(f, *d)], true), depth),
                rest.split('.'),
                depth,
            ),
            Expr::Import(i, rest) => match self.bound_inside[f].get(i) {
                Some(Some(b)) => self.walk(
                    f,
                    self.known(f, self.binding(f, b, &mut HashSet::new()), depth),
                    rest.split('.'),
                    depth,
                ),
                _ => Types::foreign(),
            },
            Expr::Path(p) => self.path(f, place, p, depth),
            Expr::Call(i) => self.results.get((f, *i), depth, || {
                let o = self.outcome(f, *i, depth + 1);
                self.result(f, &self.files[f].facts.refs[*i], &o, depth)
            }),
            Expr::Field(x, name) => {
                let t = self.eval(f, place, x, depth + 1);
                self.walk(f, t, std::iter::once(name.as_str()), depth + 1)
            }
            Expr::Inner(x) => self.eval(f, place, x, depth + 1).peeled(),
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
                let t = self.eval(f, place, x, depth + 1);
                self.each(f, t)
            }
            Expr::Handed(call, arg, at) => self.handed_value(f, *call, *arg, *at, depth + 1),
            Expr::Item(x) => {
                let t = self.eval(f, place, x, depth + 1);
                if t.inner.is_some() {
                    t.peeled()
                } else {
                    Types::unknown()
                }
            }
        }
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
        let of = |n: &str| names.iter().position(|g| g == n && !g.is_empty());
        let has = t.ours.iter().any(|d| self.main(d) == self.main(&owner));
        let value = |i: usize| {
            let known = t.given.get(i).filter(|_| has).cloned();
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
            out.inner = v.wrapped();
        } else if v.depth() < 4 {
            *out.given.get_mut(at)? = v;
        }
        Some(out)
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

    fn part(&self, f: usize, place: usize, x: &Expr, i: usize, depth: usize) -> Types {
        let t = self.eval(f, place, x, depth);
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
        matches!(self.family(f), "js" | "lua") && {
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
                let said = self.type_named(f, s.place, ty);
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
            let from = self
                .field(f, &meta, "__index", depth + 1)
                .unwrap_or_default();
            t.merge(meta);
            t.merge(from);
            t.unknown &= !t.has_ours();
            t.foreign &= !t.has_ours();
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
            if def.kind.holds_methods() {
                one.ours.insert(*d);
            } else if constructs && matches!(self.family(d.0), "apple" | "js" | "php") {
                one = self.myself(d.0, def.place);
            } else if let Some(ty) = &def.returns {
                let owner = self
                    .owner_of(*d)
                    .filter(|o| !self.def(*o).generics.is_empty());
                let given = owner.and_then(|w| self.given(d.0, def.inside, w, ty, &o.recv));
                one = given.unwrap_or_else(|| self.type_named(d.0, def.inside, ty));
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
            } else {
                for v in &def.ret {
                    one.merge(self.returned(f, r, o, *d, v, depth));
                }
            }
            // 어느 것을 불렀든 돌려주는 타입이 같으면 그 타입은 확실하다.
            let same = o.kin && !def.kind.holds_methods() && {
                let facts = &self.files[d.0].facts;
                let kin = facts
                    .defs
                    .iter()
                    .filter(|x| x.name == def.name && x.place == def.place);
                def.returns.is_some()
                    && kin.into_iter().all(|x| {
                        x.returns.as_ref().is_some_and(|r| {
                            let t = self.type_named(d.0, x.inside, r);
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
        // `Kind::Variant(x)`는 `Kind`다.
        let variant = matches!(r.recv, Some(Expr::Path(_)))
            && r.name.starts_with(char::is_uppercase)
            && o.recv.itself;
        let made = matches!(&r.recv, Some(Expr::Path(p)) if self.family(f) == "rust" && prim(p.trim_end_matches(':')).is_none() && p.starts_with(char::is_uppercase))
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
            let own = match r.name.as_str() {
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
        if let Some(t) = self.std_gives(f, r, o, &r.name, depth) {
            return t;
        }
        if o.recv.inner.is_some() && keeps_type(&r.name) {
            return if unwraps(&r.name) {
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
        // Dart의 이름 붙은 생성자(`Client.open()`).
        if self.family(f) == "dart" && o.recv.itself && !o.recv.ours.is_empty() {
            return Types {
                itself: false,
                ..o.recv.clone()
            };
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
        // 표에 없는 함수가 우리 것을 담은 목록에서 무엇을 꺼냈는지는 모른다.
        if o.foreign && !o.recv.has_ours() && !o.recv.holds_ours() {
            Types::foreign()
        } else {
            Types::unknown()
        }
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
        let t = self
            .layout
            .resolve(self.files[f].lang, &self.files[f].path, &import)?;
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
        self.plain_path(f, place, p, depth)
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
                Some(found) => self.known(f, found, depth),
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
                            self.known(f, self.binding(f, b, &mut HashSet::new()), depth),
                            segs[n..].iter().copied(),
                            depth,
                        );
                    }
                    Some(None) => return Types::foreign(),
                    None => {}
                }
            }
            // 자기 필드를 `self` 없이 쓰는 언어에서는 그것이 바깥의 이름보다 먼저다.
            if calls_own_methods(self.family(f)) {
                for (g, p) in self.outward(f, place) {
                    let me = self.myself(g, p);
                    let own = self.field(g, &me, first, depth).or_else(|| {
                        // Objective-C의 `@property a`는 `_a`에 담긴다.
                        let name = first.strip_prefix('_')?;
                        (self.files[f].lang.name == "objc")
                            .then(|| self.field(g, &me, name, depth))?
                    });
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
                        self.known(f, found, depth),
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
        if let Some((space, left)) = self.space_of(f, place, &segs, absolute) {
            let t = Types {
                spaces: [space].into(),
                ..Types::default()
            };
            return self.walk(f, t, segs[segs.len() - left..].iter().copied(), depth);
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

    fn known(&self, f: usize, found: Found, depth: usize) -> Types {
        match found {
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
            Found::Nothing | Found::Vague => {
                let _ = f;
                Types::unknown()
            }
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
                        let v = all.and_then(|a| self.field(f, &a, s, depth + 1));
                        next.merge(v.unwrap_or(Types::unknown()));
                    }
                    found => next.merge(self.known(f, found, depth + 1)),
                }
            }
            for x in &t.spaces {
                any = true;
                next.merge(self.known(f, self.in_space(f, x, s), depth + 1));
            }
            if !t.ours.is_empty() || !t.objects.is_empty() {
                any = true;
                let inner: BTreeSet<DefId> = t
                    .ours
                    .iter()
                    .filter(|_| t.itself)
                    .flat_map(|d| self.inner(*d, s))
                    .collect();
                if !inner.is_empty() {
                    next.merge(Types {
                        ours: inner,
                        itself: true,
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
                        None => self.field(f, &t, s, depth),
                    };
                    let v = v.or_else(|| {
                        let mut out: Option<Types> = None;
                        for d in t.ours.iter().filter(|_| !t.itself && depth < MAX_DEPTH) {
                            let (all, sure) = self.member(*d, s)?;
                            let one = all.iter().copied().find(|d| {
                                self.def(*d).getter
                                    || s == "apply" && self.files[d.0].lang.name == "scala"
                            })?;
                            let mut y = self.yielded(one, &t, depth + 1);
                            y.guessed |= !sure;
                            out.get_or_insert_default().merge(y);
                        }
                        out
                    });
                    next.merge(v.unwrap_or_else(|| {
                        if value {
                            Types {
                                itself: false,
                                ..t.clone()
                            }
                        } else {
                            Types::unknown()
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
                    explicit_self: false,
                    types: 0,
                    bang: false,
                    made: false,
                    via: None,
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
                } else if let Some(i) = t.inner.as_ref().filter(|i| i.has_ours()) {
                    next = self.walk(f, (**i).clone(), std::iter::once(s), depth + 1);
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

    fn field(&self, f: usize, t: &Types, name: &str, depth: usize) -> Option<Types> {
        let _ = f;
        if depth > MAX_DEPTH {
            return None;
        }
        let mut out: Option<Types> = None;
        let mut add = |all: &Vec<((usize, usize), bool)>, sure: bool, given: Option<Types>| {
            let mut one = given.unwrap_or_default();
            for ((f, i), s) in all {
                let mut x = self.field_type(*f, *i, depth + 1);
                x.guessed |= !(sure && *s);
                one.merge(x);
            }
            // 타입을 적은 자리가 하나라도 있으면 값에서 모르는 것은 버린다.
            one.unknown &= one.ours.is_empty();
            out.get_or_insert_default().merge(one);
        };
        for d in &t.ours {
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
        if let Some(o) = &mut out {
            o.guessed |= t.guessed;
        }
        out
    }

    fn field_type(&self, f: usize, i: usize, depth: usize) -> Types {
        self.field_types.get((f, i), depth, || {
            let x = &self.files[f].facts.fields[i];
            let mut t = match &x.ty {
                Some(t) => self.type_named(f, x.place, t),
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

#[cfg(test)]
mod tests;
