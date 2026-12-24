//! 잇기: 파일마다 뽑은 것을 관계로 만든다(spec/02 4.16절).
//!
//! 1. 파일 단위: import를 풀어 파일마다 어떤 이름이 어느 파일에서 왔는지와 통째로 보이는 파일들을 만든다(`Files`).
//! 2. 함수 단위: 부른 이름을 정의에 잇는다. 앞에 붙은 값의 타입을 이 파일의 선언에서 찾고, 없으면 파일 단위의 결과를 따라
//!    값이 온 곳으로 간다. 부른 함수가 돌려준 값은 그 함수로, 매개변수는 그 함수를 부르는 쪽들이 넘긴 값으로 거슬러 간다.
//!    넘긴 값을 또 넘기는 일이 있어 새로 알게 되는 타입이 없을 때까지 되풀이한다.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use super::builtins::{is_builtin, keeps_type};
use super::lang::resolve::{Layout, nearest};
use super::lang::{Def, DefKind, Expr, Extracted, Import, Imports, Lang, Ref, RefKind};

/// 되풀이 상한. 값이 이만큼 여러 함수를 거쳐 가면 그 뒤는 모르는 것으로 둔다.
const MAX_ROUNDS: usize = 12;
const MAX_DEPTH: usize = 24;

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
        old.certain |= e.certain;
        old.line = old.line.min(e.line);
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
}

/// 부른 이름을 이은 결과.
#[derive(Debug, Clone, Default)]
struct Outcome {
    targets: Vec<DefId>,
    certain: bool,
    /// 워크스페이스 밖의 것을 불렀음을 안다.
    foreign: bool,
    /// 앞에 붙은 것의 타입(부른 뒤에도 타입이 같은 메서드에 쓴다).
    recv: BTreeSet<DefId>,
}

/// 값의 타입으로 알아낸 것.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Types {
    ours: BTreeSet<DefId>,
    modules: BTreeSet<usize>,
    /// 타입 선언 없이 함수를 붙인 것(`app.use = function`, `function M.f()`): (파일, 이름).
    objects: BTreeSet<(usize, String)>,
    foreign: bool,
    unknown: bool,
    /// 이름만 보고 고른 타입이 섞였다.
    guessed: bool,
}

impl Types {
    fn foreign() -> Types {
        Types {
            foreign: true,
            ..Types::default()
        }
    }

    fn unknown() -> Types {
        Types {
            unknown: true,
            ..Types::default()
        }
    }

    fn merge(&mut self, o: Types) {
        self.ours.extend(o.ours);
        self.modules.extend(o.modules);
        self.objects.extend(o.objects);
        self.foreign |= o.foreign;
        self.unknown |= o.unknown;
        self.guessed |= o.guessed;
    }
}

/// 이름 하나가 뜻하는 것.
enum Named {
    Defs(Vec<DefId>),
    Module(Vec<usize>),
    /// 파일 맨 바깥의 변수: (파일, `fields`의 순번).
    Variable(usize, usize),
    Foreign,
    Nothing,
}

/// `self` 없이 이름만으로 자기 메서드를 부르는 언어인가.
fn calls_own_methods(family: &str) -> bool {
    matches!(
        family,
        "jvm" | "apple" | "c" | "csharp" | "ruby" | "dart" | "solidity"
    )
}

/// 파일 맨 바깥에 있어 다른 파일에서 이름으로 부를 수 있는 정의인가.
fn is_outer(d: &Def) -> bool {
    d.kind != DefKind::Method && (d.parent.is_none() || d.kind.holds_methods())
}

struct Linker<'a> {
    files: &'a [FileFacts],
    layout: Layout,
    index: HashMap<&'a str, usize>,
    /// 파일 → 이 파일에서 부르는 이름 → 온 곳. 워크스페이스 밖이면 `None`.
    bound: Vec<HashMap<&'a str, Option<Binding>>>,
    /// 파일 → 이름을 적지 않아도 보이는 파일들.
    open: Vec<Vec<usize>>,
    /// 파일 → (import한 파일, 줄).
    imports: Vec<Vec<(usize, usize)>>,
    /// (언어 묶음, 이름) → 정의.
    by_name: HashMap<(&'static str, &'a str), Vec<DefId>>,
    /// (언어 묶음, 타입 이름) → 메서드.
    methods: HashMap<(&'static str, &'a str), Vec<DefId>>,
    /// 타입 → 나눠 적은 같은 타입의 대표(C#의 partial, 다시 연 Ruby 클래스, Kotlin의 expect·actual).
    same: HashMap<DefId, DefId>,
    /// 대표 타입 → 그 타입의 메서드. 이름이 같은 다른 타입의 것과 섞이지 않는다.
    owned: HashMap<DefId, Vec<DefId>>,
    /// 대표 타입 → 필드.
    fields: HashMap<DefId, Vec<(usize, usize)>>,
    /// 대표 타입 → 상속·구현한 타입과, 확인된 것인지.
    parents: HashMap<DefId, Vec<(DefId, bool)>>,
    /// 매개변수(파일, 변수 순번) → 부르는 쪽들이 넘긴 값의 타입.
    passed: RefCell<HashMap<(usize, usize), Types>>,
    slots: RefCell<HashMap<(usize, usize), Types>>,
    calls: RefCell<HashMap<(usize, usize), Outcome>>,
}

impl<'a> Linker<'a> {
    fn new(files: &'a [FileFacts], manifests: &[(String, String)]) -> Linker<'a> {
        let packages = files
            .iter()
            .filter_map(|f| Some((f.path.clone(), f.lang.family, f.facts.package.clone()?)));
        let layout = Layout::new(files.iter().map(|f| f.path.clone()), manifests, packages);
        let mut l = Linker {
            files,
            layout,
            index: files
                .iter()
                .enumerate()
                .map(|(i, f)| (f.path.as_str(), i))
                .collect(),
            bound: Vec::new(),
            open: Vec::new(),
            imports: Vec::new(),
            by_name: HashMap::new(),
            methods: HashMap::new(),
            same: HashMap::new(),
            owned: HashMap::new(),
            fields: HashMap::new(),
            parents: HashMap::new(),
            passed: RefCell::default(),
            slots: RefCell::default(),
            calls: RefCell::default(),
        };
        for (i, f) in files.iter().enumerate() {
            let family = f.lang.family;
            for (d, def) in f.facts.defs.iter().enumerate() {
                l.by_name
                    .entry((family, &def.name))
                    .or_default()
                    .push((i, d));
                if let (DefKind::Method, Some(p)) = (def.kind, &def.parent) {
                    l.methods.entry((family, p)).or_default().push((i, d));
                }
            }
        }
        // 1. 파일 단위.
        let implicit: Vec<Vec<usize>> = {
            let mut same: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
            files
                .iter()
                .map(|f| {
                    let dir = f.path.rsplit_once('/').map_or("", |(d, _)| d);
                    let key = (dir, f.facts.package.as_deref().unwrap_or(""));
                    same.entry(key)
                        .or_insert_with(|| {
                            l.indexes(&l.layout.implicit(
                                f.lang,
                                &f.path,
                                f.facts.package.as_deref(),
                            ))
                        })
                        .clone()
                })
                .collect()
        };
        for (i, f) in files.iter().enumerate() {
            let (mut bound, mut links) = (HashMap::new(), Vec::new());
            // 같은 패키지의 것이 통째로 들여온 것보다 앞선다.
            let mut open: Vec<usize> = implicit[i].iter().copied().filter(|x| *x != i).collect();
            for import in &f.facts.imports {
                let target = l.layout.resolve(f.lang, &f.path, import);
                let Some(t) = target else {
                    if let Some(local) = &import.local {
                        bound.entry(local.as_str()).or_insert(None);
                    }
                    continue;
                };
                let to = l.indexes(&t.files);
                links.extend(
                    l.imported(f.lang, &to, &t.rest)
                        .into_iter()
                        .filter(|x| *x != i)
                        .map(|x| (x, import.line)),
                );
                match &import.local {
                    Some(local) => {
                        bound.insert(
                            local.as_str(),
                            Some(Binding {
                                files: to,
                                rest: t.rest,
                            }),
                        );
                    }
                    None => open.extend(to),
                }
            }
            l.bound.push(bound);
            l.open.push(open);
            l.imports.push(links);
        }
        // 헤더가 넣은 헤더도 보인다.
        for i in (0..files.len()).filter(|i| files[*i].lang.imports == Imports::Include) {
            let mut seen: HashSet<usize> = HashSet::from([i]);
            let mut queue = l.open[i].clone();
            let mut all = Vec::new();
            while let Some(x) = queue.pop().filter(|_| all.len() < 400) {
                if seen.insert(x) {
                    all.push(x);
                    queue.extend(&l.open[x]);
                }
            }
            all.sort_unstable();
            l.open[i] = all;
        }
        l.gather();
        for (i, f) in files.iter().enumerate() {
            for r in f.facts.refs.iter().filter(|r| r.kind == RefKind::Extends) {
                if let Some(d) = r.from {
                    let t = l.extended(i, r);
                    let up = t
                        .ours
                        .into_iter()
                        .filter(|u| *u != (i, d))
                        .map(|u| (u, !t.guessed));
                    l.parents.entry(l.main(&(i, d))).or_default().extend(up);
                }
            }
        }
        l
    }

    /// 메서드와 필드를 어느 타입의 것인지로 모은다.
    fn gather(&mut self) {
        let mut groups: HashMap<_, DefId> = HashMap::new();
        for (i, f) in self.files.iter().enumerate() {
            // 여러 파일에 나눠 적을 수 있는 언어는 이름공간이, 나머지는 파일이 같아야 같은 타입이다.
            let split = matches!(f.lang.family, "csharp" | "ruby" | "jvm");
            for (d, def) in f
                .facts
                .defs
                .iter()
                .enumerate()
                .filter(|(_, d)| d.kind.holds_methods())
            {
                let place = if split {
                    (None, f.facts.package.as_deref())
                } else {
                    (Some(i), None)
                };
                let main = *groups
                    .entry((f.lang.family, &def.name, &def.parent, place))
                    .or_insert((i, d));
                self.same.insert((i, d), main);
            }
        }
        let (mut owned, mut fields): (HashMap<DefId, Vec<_>>, HashMap<DefId, Vec<_>>) =
            Default::default();
        for (i, f) in self.files.iter().enumerate() {
            let mut owners: HashMap<&str, BTreeSet<DefId>> = HashMap::new();
            let mut owner = |name: &'a str| -> BTreeSet<DefId> {
                owners
                    .entry(name)
                    .or_insert_with(|| {
                        self.type_named(i, name)
                            .ours
                            .iter()
                            .map(|t| self.main(t))
                            .collect()
                    })
                    .clone()
            };
            for (d, def) in f
                .facts
                .defs
                .iter()
                .enumerate()
                .filter(|(_, d)| d.kind == DefKind::Method)
            {
                for t in def.parent.as_deref().map(&mut owner).unwrap_or_default() {
                    owned.entry(t).or_default().push((i, d));
                }
            }
            for (n, x) in f
                .facts
                .fields
                .iter()
                .enumerate()
                .filter(|(_, x)| !x.container.is_empty())
            {
                for t in owner(&x.container) {
                    fields.entry(t).or_default().push((i, n));
                }
            }
        }
        self.owned = owned;
        self.fields = fields;
    }

    fn main(&self, t: &DefId) -> DefId {
        self.same.get(t).copied().unwrap_or(*t)
    }

    fn supers(&self, f: usize, within: Option<&str>) -> Types {
        let own = within
            .map(|w| self.type_named(f, w).ours)
            .unwrap_or_default();
        let up: Vec<(DefId, bool)> = own
            .iter()
            .filter_map(|t| self.parents.get(&self.main(t)))
            .flatten()
            .copied()
            .collect();
        let guessed = up.iter().any(|(_, sure)| !sure);
        let ours: BTreeSet<DefId> = up.into_iter().map(|(t, _)| t).collect();
        // 상속한 것이 워크스페이스 밖에 있으면 우리 것이 아니다.
        Types {
            foreign: ours.is_empty(),
            ours,
            guessed,
            ..Types::default()
        }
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

    fn def(&self, (f, d): DefId) -> &'a Def {
        &self.files[f].facts.defs[d]
    }

    fn family(&self, f: usize) -> &'static str {
        self.files[f].lang.family
    }

    // ─── 2. 함수 단위 ───

    /// 더 알게 되는 타입이 없을 때까지 되풀이하고 마지막 결과를 낸다.
    fn settle(&self) -> Vec<((usize, usize), Outcome)> {
        for round in 0.. {
            self.slots.borrow_mut().clear();
            self.calls.borrow_mut().clear();
            let mut next: HashMap<(usize, usize), Types> = HashMap::new();
            let mut all = Vec::new();
            for (f, file) in self.files.iter().enumerate() {
                for (i, r) in file.facts.refs.iter().enumerate() {
                    let o = self.outcome(f, i, 0);
                    if o.certain && r.kind == RefKind::Call {
                        self.pass_args(f, r, &o.targets, &mut next);
                    }
                    if !o.targets.is_empty() {
                        all.push(((f, i), o));
                    }
                }
            }
            if round >= MAX_ROUNDS || *self.passed.borrow() == next {
                return all;
            }
            *self.passed.borrow_mut() = next;
        }
        unreachable!()
    }

    /// 넘긴 값의 타입을 부른 함수의 매개변수에 모은다.
    fn pass_args(
        &self,
        f: usize,
        r: &Ref,
        targets: &[DefId],
        next: &mut HashMap<(usize, usize), Types>,
    ) {
        if r.args.is_empty() {
            return;
        }
        for t in targets {
            let Some((tf, td)) = self.callee(*t) else {
                continue;
            };
            let def = self.def((tf, td));
            let slots = &self.files[tf].facts.slots;
            for (i, a) in r.args.iter().enumerate() {
                let named = a.name.as_ref().and_then(|n| {
                    def.params
                        .iter()
                        .find(|p| slots[**p].name.trim_start_matches('$') == n)
                });
                // C#의 확장 메서드는 첫 매개변수가 앞에 붙은 것이다.
                let shift = usize::from(
                    def.ext && self.family(tf) == "csharp" && r.args.len() < def.params.len(),
                );
                let Some(p) = named.or(def.params.get(i + shift)) else {
                    continue;
                };
                if slots[*p].ty.is_none() {
                    next.entry((tf, *p)).or_default().merge(self.eval(
                        f,
                        r.within.as_deref(),
                        &a.value,
                        0,
                    ));
                }
            }
        }
    }

    /// 타입을 부르면 그 생성자가 불린다.
    fn callee(&self, t: DefId) -> Option<DefId> {
        let def = self.def(t);
        if !def.kind.holds_methods() {
            return Some(t);
        }
        [
            "constructor",
            "__init__",
            "init",
            "__construct",
            "initialize",
            def.name.as_str(),
        ]
        .iter()
        .find_map(|n| {
            self.member(t, n, None, 0)
                .filter(|(_, sure)| *sure)
                .map(|(d, _)| d)
        })
    }

    fn outcome(&self, f: usize, i: usize, depth: usize) -> Outcome {
        if let Some(o) = self.calls.borrow().get(&(f, i)) {
            return o.clone();
        }
        // 자기 자신을 거쳐 돌아오면 모르는 것으로 본다.
        self.calls.borrow_mut().insert((f, i), Outcome::default());
        let r = &self.files[f].facts.refs[i];
        let o = match (&r.recv, r.kind) {
            (_, RefKind::Extends) => {
                let t = self.extended(f, r);
                Outcome {
                    certain: !t.guessed,
                    targets: t.ours.into_iter().collect(),
                    ..Outcome::default()
                }
            }
            _ if r.local => Outcome::default(),
            (None, _) => self.bare(f, r),
            (Some(recv), _) => self.on(f, r, recv, depth),
        };
        self.calls.borrow_mut().insert((f, i), o.clone());
        o
    }

    /// 앞에 아무것도 없는 호출.
    fn bare(&self, f: usize, r: &Ref) -> Outcome {
        // 이 언어들은 `self` 없이 자기 메서드를 부른다.
        if let Some(w) = &r.within
            && calls_own_methods(self.family(f))
        {
            let own = self.type_named(f, w);
            if let Some((d, sure)) = own
                .ours
                .iter()
                .find_map(|t| self.member(*t, &r.name, Some(r), 0))
            {
                return Outcome {
                    targets: vec![d],
                    certain: sure && !own.guessed,
                    ..Outcome::default()
                };
            }
        }
        match self.named(f, &r.name, 0) {
            Named::Defs(d) => Outcome {
                targets: self.overload(d, Some(r)),
                certain: true,
                ..Outcome::default()
            },
            Named::Foreign => Outcome {
                foreign: true,
                ..Outcome::default()
            },
            Named::Nothing if is_builtin(self.family(f), &r.name) => Outcome {
                foreign: true,
                ..Outcome::default()
            },
            Named::Nothing => {
                // 다른 파일에서 이름만으로 부를 수 있는 것만 본다. Rust는 매크로뿐이다.
                let rust = self.family(f) == "rust";
                let own_methods = calls_own_methods(self.family(f));
                self.guess(f, r, |d| {
                    (own_methods || is_outer(d))
                        && if rust {
                            d.kind == DefKind::Macro
                        } else {
                            !matches!(d.kind, DefKind::Type | DefKind::Interface)
                        }
                })
            }
            Named::Module(_) | Named::Variable(..) => Outcome::default(),
        }
    }

    /// `x.f()`, `a::b::f()`.
    fn on(&self, f: usize, r: &Ref, recv: &Expr, depth: usize) -> Outcome {
        let t = self.eval(f, r.within.as_deref(), recv, depth + 1);
        let mut targets: Vec<DefId> = Vec::new();
        for m in &t.modules {
            if let Some(d) = self.top(*m, &r.name, 0) {
                targets.extend(self.overload(d, Some(r)));
            }
        }
        let mut sure = !t.guessed;
        for (d, c) in t
            .ours
            .iter()
            .filter_map(|x| self.member(*x, &r.name, Some(r), 0))
        {
            targets.push(d);
            sure &= c;
        }
        for (of, object) in &t.objects {
            targets.extend(self.attached(*of, Some(object), &r.name));
        }
        if targets.is_empty() {
            targets.extend(
                t.modules
                    .iter()
                    .flat_map(|m| self.attached(*m, None, &r.name)),
            );
        }
        targets.sort_unstable();
        targets.dedup();
        if !targets.is_empty() {
            return Outcome {
                targets,
                certain: sure,
                foreign: false,
                recv: t.ours,
            };
        }
        if !is_builtin(self.family(f), &r.name)
            && let Some((d, only)) = self.extension(f, &r.name)
        {
            return Outcome {
                targets: vec![d],
                certain: only,
                foreign: false,
                recv: t.ours,
            };
        }
        let known = !t.ours.is_empty() || !t.modules.is_empty() || t.foreign;
        if known && !t.unknown || is_builtin(self.family(f), &r.name) {
            return Outcome {
                foreign: t.ours.is_empty() && !t.unknown,
                recv: t.ours,
                ..Outcome::default()
            };
        }
        let mut o = self.guess(f, r, |d| d.kind == DefKind::Method);
        o.recv = t.ours;
        o
    }

    /// 타입 선언 없이 `object`에 붙인 함수. `object`가 없으면(모듈을 통째로 들여옴) 그 파일에서 하나뿐일 때만 고른다.
    fn attached(&self, f: usize, object: Option<&str>, name: &str) -> Option<DefId> {
        let defs = &self.files[f].facts.defs;
        let mut all = (0..defs.len()).filter(|i| {
            let d = &defs[*i];
            d.name == name
                && d.kind == DefKind::Method
                && match object {
                    Some(o) => d.parent.as_deref() == Some(o),
                    None => d.parent.as_ref().is_some_and(|p| self.is_object(f, p)),
                }
        });
        let first = all.next()?;
        (object.is_some() || all.next().is_none()).then_some((f, first))
    }

    /// 타입으로 선언하지 않았는데 함수가 붙어 있는 이름인가.
    fn is_object(&self, f: usize, name: &str) -> bool {
        matches!(self.family(f), "js" | "lua")
            && self
                .methods
                .get(&(self.family(f), name))
                .is_some_and(|m| m.iter().any(|d| d.0 == f))
            && !self.files[f]
                .facts
                .defs
                .iter()
                .any(|d| d.name == name && d.kind.holds_methods())
    }

    /// 이 파일에서 보이는 확장 함수와, 보이는 것이 그 하나뿐인지.
    fn extension(&self, f: usize, name: &str) -> Option<(DefId, bool)> {
        // 이름을 짚어 들여왔으면 그것이다(`import a.Type.Companion.f`).
        if let Some(Some(b)) = self.bound[f].get(name)
            && let Named::Defs(d) = self.binding(b, 0)
            && let Some(d) = d.into_iter().find(|d| self.def(*d).ext)
        {
            return Some((d, true));
        }
        let all = self.by_name.get(&(self.family(f), name))?;
        let seen = |x: usize| {
            x == f
                || self.open[f].contains(&x)
                || self.bound[f]
                    .values()
                    .flatten()
                    .any(|b| b.files.contains(&x))
        };
        let all: Vec<DefId> = all
            .iter()
            .copied()
            .filter(|d| self.def(*d).ext && seen(d.0))
            // Kotlin에서 클래스 안에 적은 확장 함수는 그 안에서만 보인다.
            .filter(|d| {
                self.files[d.0].lang.name != "kotlin"
                    || self.def(*d).kind != DefKind::Method
                    || d.0 == f
            })
            .collect();
        let near = self.nearest(f, &all).or(all.first().map(|d| d.0))?;
        Some((*all.iter().find(|d| d.0 == near)?, all.len() == 1))
    }

    /// 이름만 보고 가장 가까운 폴더의 정의에 잇는다.
    fn guess(&self, f: usize, r: &Ref, keep: impl Fn(&Def) -> bool) -> Outcome {
        let all = self
            .by_name
            .get(&(self.family(f), r.name.as_str()))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let all: Vec<DefId> = all.iter().copied().filter(|d| keep(self.def(*d))).collect();
        let Some(near) = self.nearest(f, &all) else {
            return Outcome::default();
        };
        let same: Vec<DefId> = all.into_iter().filter(|d| d.0 == near).collect();
        // 한 파일 안에서 담은 타입이 다른 것이 여럿이면 고르지 않는다.
        let parents: HashSet<_> = same.iter().map(|d| &self.def(*d).parent).collect();
        if parents.len() > 1 {
            return Outcome::default();
        }
        Outcome {
            targets: self.overload(same, Some(r)),
            ..Outcome::default()
        }
    }

    fn nearest(&self, f: usize, all: &[DefId]) -> Option<usize> {
        if all.iter().any(|d| d.0 == f) {
            return Some(f);
        }
        let files: BTreeSet<usize> = all.iter().map(|d| d.0).collect();
        let found = nearest(
            &self.files[f].path,
            files.iter().map(|x| &self.files[*x].path),
        )?;
        self.index.get(found.as_str()).copied()
    }

    /// 이름이 같은 정의가 여럿이면(오버로드) 인자 수가 맞는 첫 것.
    fn overload(&self, all: Vec<DefId>, r: Option<&Ref>) -> Vec<DefId> {
        let fits = |d: &&DefId| r.is_some_and(|r| self.def(**d).params.len() == r.args.len());
        all.iter()
            .find(fits)
            .or(all.first())
            .copied()
            .into_iter()
            .collect()
    }

    /// 타입의 메서드. 없으면 상속한 타입에서 찾는다.
    fn member(&self, t: DefId, name: &str, r: Option<&Ref>, depth: usize) -> Option<(DefId, bool)> {
        let main = self.main(&t);
        let own = self.owned.get(&main).map(Vec::as_slice).unwrap_or_default();
        let own: Vec<DefId> = own
            .iter()
            .copied()
            .filter(|d| self.def(*d).name == name)
            .collect();
        if let Some(near) = self.nearest(t.0, &own) {
            let own = own.into_iter().filter(|d| d.0 == near).collect();
            return self.overload(own, r).pop().map(|d| (d, true));
        }
        if depth > 8 {
            return None;
        }
        let up = self.parents.get(&main)?;
        up.iter().find_map(|(p, sure)| {
            self.member(*p, name, r, depth + 1)
                .map(|(d, c)| (d, c && *sure))
        })
    }

    /// 파일 맨 바깥의 정의. 다른 파일에서 들여와 다시 내보낸 것도 따라간다.
    fn top(&self, f: usize, name: &str, depth: usize) -> Option<Vec<DefId>> {
        let defs = &self.files[f].facts.defs;
        let own: Vec<DefId> = (0..defs.len())
            .filter(|i| defs[*i].name == name && is_outer(&defs[*i]))
            .map(|i| (f, i))
            .collect();
        if !own.is_empty() {
            return Some(own);
        }
        if depth > 4 {
            return None;
        }
        if let Some(Some(b)) = self.bound[f].get(name) {
            let last = b.rest.last()?;
            return b.files.iter().find_map(|x| self.top(*x, last, depth + 1));
        }
        self.reexports(f).find_map(|x| self.top(x, name, depth + 1))
    }

    /// `export * from`, `pub use x::*`처럼 통째로 다시 내보낸 파일.
    fn reexports(&self, f: usize) -> impl Iterator<Item = usize> {
        let again = matches!(
            self.files[f].lang.imports,
            Imports::Js | Imports::Rust | Imports::Python | Imports::Dart
        );
        self.open[f].iter().copied().filter(move |_| again)
    }

    /// 이 파일에서 이름이 뜻하는 것: 이 파일의 것, 들여온 것, 적지 않아도 보이는 것 순이다.
    fn named(&self, f: usize, name: &str, depth: usize) -> Named {
        let facts = &self.files[f].facts;
        let own: Vec<DefId> = (0..facts.defs.len())
            .filter(|i| facts.defs[*i].name == name && facts.defs[*i].kind != DefKind::Method)
            .map(|i| (f, i))
            .collect();
        if !own.is_empty() {
            return Named::Defs(own);
        }
        if let Some(i) = facts
            .fields
            .iter()
            .position(|x| x.container.is_empty() && x.name == name)
        {
            return Named::Variable(f, i);
        }
        match self.bound[f].get(name) {
            Some(None) => return Named::Foreign,
            Some(Some(b)) => return self.binding(b, depth),
            None => {}
        }
        // 다른 타입 안에 든 타입은 바깥 이름 없이 부르지 못하는 언어가 많다. 맨 바깥의 것을 먼저 고른다.
        let seen: Vec<Vec<DefId>> = self.open[f]
            .iter()
            .filter_map(|x| self.top(*x, name, 1))
            .collect();
        let outer = seen
            .iter()
            .find(|d| d.iter().any(|d| self.def(*d).parent.is_none()));
        if let Some(d) = outer.or(seen.first()) {
            return Named::Defs(d.clone());
        }
        Named::Nothing
    }

    fn binding(&self, b: &Binding, depth: usize) -> Named {
        let Some(first) = b.rest.first() else {
            return Named::Module(b.files.clone());
        };
        let Some(d) = b.files.iter().find_map(|f| self.top(*f, first, 0)) else {
            // 다른 파일의 맨 바깥 변수이거나, 그 파일이 들여온 것을 다시 들여온 것이다.
            let next = b.files.first().filter(|_| depth < 4 && b.rest.len() == 1);
            return next.map_or(Named::Nothing, |f| self.named(*f, first, depth + 1));
        };
        match &b.rest[1..] {
            [] => Named::Defs(d),
            // `use a::Type::method`, `import static a.Type.method`
            rest => {
                let found = d
                    .iter()
                    .find_map(|t| self.member(*t, rest.last()?, None, 0));
                Named::Defs(found.map_or(d, |(m, _)| vec![m]))
            }
        }
    }

    /// 상속·구현한 타입.
    fn extended(&self, f: usize, r: &Ref) -> Types {
        match &r.recv {
            Some(Expr::Path(q)) => self.type_named(f, &format!("{q}.{}", r.name)),
            _ => self.type_named(f, &r.name),
        }
    }

    /// 타입 이름을 이 파일에서 보이는 타입으로 푼다.
    fn type_named(&self, f: usize, name: &str) -> Types {
        if name.is_empty() {
            return Types::foreign();
        }
        let last = name.rsplit(['.', ':', '\\']).next().unwrap_or(name);
        if last.len() < name.len() {
            let before = name[..name.len() - last.len()].trim_end_matches(['.', ':', '\\']);
            let before = if self.family(f) == "c" {
                format!("{before}::")
            } else {
                before.to_owned()
            };
            let place = self.path(f, None, &before, 0);
            let mut t = Types::default();
            for m in &place.modules {
                t.merge(self.known(self.named(*m, last, 0), 0));
            }
            // `Outer.Inner`
            for d in &place.ours {
                let outer = &self.def(*d).name;
                let defs = &self.files[d.0].facts.defs;
                let inner =
                    |x: &&usize| defs[**x].name == last && defs[**x].parent.as_ref() == Some(outer);
                t.ours.extend(
                    (0..defs.len())
                        .collect::<Vec<_>>()
                        .iter()
                        .filter(inner)
                        .map(|x| (d.0, *x)),
                );
            }
            if !t.ours.is_empty() {
                t.unknown = false;
                return t;
            }
            if place.foreign {
                return Types::foreign();
            }
            // 어디 것인지 풀지 못했다. 이름만으로 고른 것으로 적는다.
            let t = self.type_named(f, last);
            return Types { guessed: true, ..t };
        }
        let types = |d: Vec<DefId>| -> BTreeSet<DefId> {
            d.into_iter()
                .filter(|d| self.def(*d).kind.holds_methods())
                .collect()
        };
        match self.named(f, name, 0) {
            Named::Defs(d) => {
                let ours = types(d);
                Types {
                    unknown: ours.is_empty(),
                    ours,
                    ..Types::default()
                }
            }
            Named::Nothing => {
                // 타입 이름은 들여온 자취가 없어도 저장소에 있으면 그것일 때가 많다(이름만 보고 고른 것으로 적는다).
                let all = self
                    .by_name
                    .get(&(self.family(f), name))
                    .cloned()
                    .unwrap_or_default();
                let all: Vec<DefId> = types(all).into_iter().collect();
                match self.nearest(f, &all) {
                    Some(near) => Types {
                        ours: all.into_iter().filter(|d| d.0 == near).collect(),
                        guessed: true,
                        ..Types::default()
                    },
                    None => Types {
                        foreign: all.is_empty(),
                        unknown: !all.is_empty(),
                        ..Types::default()
                    },
                }
            }
            _ => Types::foreign(),
        }
    }

    /// 값의 타입.
    fn eval(&self, f: usize, within: Option<&str>, e: &Expr, depth: usize) -> Types {
        if depth > MAX_DEPTH {
            return Types::unknown();
        }
        match e {
            Expr::Unknown => Types::unknown(),
            Expr::Builtin => Types::foreign(),
            Expr::Type(t) => self.type_named(f, t),
            Expr::Slot(i, rest) => self.walk(self.slot(f, *i, depth), rest.split('.'), depth),
            Expr::Path(p) => self.path(f, within, p, depth),
            Expr::Call(i) => {
                let r = &self.files[f].facts.refs[*i];
                let o = self.outcome(f, *i, depth + 1);
                self.result(f, r, &o, depth)
            }
        }
    }

    fn slot(&self, f: usize, i: usize, depth: usize) -> Types {
        if let Some(t) = self.slots.borrow().get(&(f, i)) {
            return t.clone();
        }
        self.slots.borrow_mut().insert((f, i), Types::default());
        let s = &self.files[f].facts.slots[i];
        let mut t = Types::default();
        if let Some(ty) = &s.ty {
            t = self.type_named(f, ty);
        } else {
            for v in &s.values {
                t.merge(self.eval(f, s.within.as_deref(), v, depth + 1));
            }
            match self.passed.borrow().get(&(f, i)) {
                Some(p) => t.merge(p.clone()),
                None if s.values.is_empty() => t.unknown = true,
                None => {}
            }
        }
        self.slots.borrow_mut().insert((f, i), t.clone());
        t
    }

    /// 호출이 돌려준 값.
    fn result(&self, f: usize, r: &Ref, o: &Outcome, depth: usize) -> Types {
        // Python의 `super()`
        if r.name == "super" && r.recv.is_none() {
            return self.supers(f, r.within.as_deref());
        }
        let mut t = Types::default();
        for d in &o.targets {
            let def = self.def(*d);
            if def.kind.holds_methods() {
                t.ours.insert(*d);
            } else if let Some(ty) = &def.returns {
                t.merge(self.type_named(d.0, ty));
            } else if def.kind == DefKind::Method
                && matches!(def.name.as_str(), "init" | "constructor" | "__construct")
            {
                t.merge(self.type_named(d.0, def.parent.as_deref().unwrap_or("")));
            } else if self.is_object(d.0, &def.name) {
                // `function Foo() {}`에 `Foo.prototype.f = …`를 붙인 옛 방식의 클래스.
                t.objects.insert((d.0, def.name.clone()));
            } else if def.ret.is_empty() {
                t.unknown = true;
            } else {
                let within = def
                    .parent
                    .as_deref()
                    .filter(|_| def.kind == DefKind::Method);
                for v in &def.ret {
                    t.merge(self.eval(d.0, within, v, depth + 1));
                }
            }
            t.guessed |= !o.certain;
        }
        if o.targets.is_empty() {
            // `Kind::Variant(x)`는 `Kind`다.
            let variant =
                matches!(r.recv, Some(Expr::Path(_))) && r.name.starts_with(char::is_uppercase);
            // `Arc::new(x)`는 x와 같은 것으로 본다.
            let wraps = matches!(&r.recv, Some(Expr::Path(p)) if matches!(p.trim_end_matches(':'), "Arc" | "Rc" | "Box" | "Some" | "Mutex" | "RwLock" | "RefCell"));
            let wraps = wraps && r.name == "new"
                || r.recv.is_none() && matches!(r.name.as_str(), "Some" | "Ok");
            if !o.recv.is_empty() && (variant || keeps_type(&r.name)) {
                t.ours = o.recv.clone();
            } else if let (true, Some(a)) = (wraps, r.args.first()) {
                return self.eval(f, r.within.as_deref(), &a.value, depth + 1);
            } else if o.foreign && o.recv.is_empty() {
                t.foreign = true;
            } else {
                t.unknown = true;
            }
        }
        t
    }

    /// 지역 변수가 아닌 이름이나 경로.
    fn path(&self, f: usize, within: Option<&str>, p: &str, depth: usize) -> Types {
        if p == "super" || p.starts_with("super.") {
            return self.walk(self.supers(f, within), p.split('.').skip(1), depth);
        }
        if p == "self" || p.starts_with("self.") {
            let own = match within {
                Some(w) if self.is_object(f, w) => Types {
                    objects: [(f, w.to_owned())].into(),
                    ..Types::default()
                },
                Some(w) => self.type_named(f, w),
                None => Types::unknown(),
            };
            return self.walk(own, p.split('.').skip(1), depth);
        }
        // C++의 이름공간은 어느 파일에나 나눠 적는다. 이 파일에서 보이는 것 전부에서 찾는다.
        if self.family(f) == "c" && p.contains("::") {
            let mut segs = p.split("::").filter(|s| !s.is_empty()).peekable();
            if segs.peek() == Some(&"std") {
                return Types::foreign();
            }
            while let Some(s) = segs.peek() {
                match self.named(f, s, 0) {
                    Named::Nothing => segs.next(),
                    n => return self.walk(self.known(n, depth), segs.skip(1), depth),
                };
            }
            let modules = self.open[f].iter().copied().chain([f]).collect();
            return Types {
                modules,
                ..Types::default()
            };
        }
        // Rust 경로는 모듈 경로로 먼저 푼다.
        if p.contains("::") || self.files[f].lang.imports == Imports::Rust {
            let import = Import {
                path: p.to_owned(),
                local: None,
                item: None,
                line: 0,
            };
            if let Some(t) = self
                .layout
                .resolve(self.files[f].lang, &self.files[f].path, &import)
            {
                let files = self.indexes(&t.files);
                return self.known(
                    self.binding(
                        &Binding {
                            files,
                            rest: t.rest,
                        },
                        0,
                    ),
                    depth,
                );
            }
            // 풀리지 않는 경로는 다른 크레이트다(`std::thread`). 첫 이름이 이 파일의 것이면 아래에서 본다.
            let first = p.split("::").next().unwrap_or(p);
            if p.contains("::") && matches!(self.named(f, first, 0), Named::Nothing) {
                return Types::foreign();
            }
        }
        let sep = if p.contains("::") { "::" } else { "." };
        let mut segs = p
            .split(sep)
            .flat_map(|s| s.split('\\'))
            .filter(|s| !s.is_empty());
        let first = segs.next().unwrap_or("");
        // Python의 `import a.b`는 `a.b` 전체가 이름이다.
        if let Some(Some(b)) = self.bound[f].get(p) {
            return self.known(self.binding(b, 0), depth);
        }
        if p == first && self.is_object(f, first) {
            return Types {
                objects: [(f, first.to_owned())].into(),
                ..Types::default()
            };
        }
        // `패키지.타입`을 import 없이 적기도 한다.
        if self.files[f].lang.imports == Imports::Package
            && matches!(self.named(f, first, 0), Named::Nothing)
        {
            let ends: Vec<usize> = p
                .match_indices(sep)
                .map(|(i, _)| i)
                .chain([p.len()])
                .collect();
            for end in ends.into_iter().rev() {
                let files = self
                    .layout
                    .package(self.files[f].lang, &p[..end].replace('\\', "."));
                if !files.is_empty() {
                    let modules = self.indexes(files).into_iter().collect();
                    return self.walk(
                        Types {
                            modules,
                            ..Types::default()
                        },
                        p[end..].split(sep),
                        depth,
                    );
                }
            }
        }
        let start = match self.named(f, first, 0) {
            Named::Nothing => {
                // 자기 필드를 `self` 없이 쓰는 언어가 있다.
                let own = within.map(|w| self.type_named(f, w));
                if let Some(t) = own.and_then(|o| self.field(&o, first, depth)) {
                    return self.walk(t, segs, depth);
                }
                // 대문자로 시작하면 타입 이름이다.
                if first.starts_with(char::is_uppercase) {
                    self.type_named(f, first)
                } else {
                    Types::unknown()
                }
            }
            n => self.known(n, depth),
        };
        self.walk(start, segs, depth)
    }

    fn known(&self, n: Named, depth: usize) -> Types {
        match n {
            Named::Defs(d) => {
                let ours: BTreeSet<DefId> = d
                    .into_iter()
                    .filter(|d| self.def(*d).kind.holds_methods())
                    .collect();
                Types {
                    unknown: ours.is_empty(),
                    ours,
                    ..Types::default()
                }
            }
            Named::Module(m) => Types {
                modules: m.into_iter().collect(),
                ..Types::default()
            },
            Named::Variable(f, i) => {
                let name = &self.files[f].facts.fields[i].name;
                if self.is_object(f, name) {
                    return Types {
                        objects: [(f, name.clone())].into(),
                        ..Types::default()
                    };
                }
                self.field_type(f, i, depth)
            }
            Named::Foreign => Types::foreign(),
            Named::Nothing => Types::unknown(),
        }
    }

    /// 뒤에 이은 이름들을 따라간다(필드, 모듈 안의 이름).
    fn walk<'s>(&self, mut t: Types, segs: impl Iterator<Item = &'s str>, depth: usize) -> Types {
        for s in segs.filter(|s| !s.is_empty()) {
            if !t.modules.is_empty() {
                let mut next = Types::default();
                for m in &t.modules {
                    next.merge(self.known(self.named(*m, s, 0), depth + 1));
                }
                t = next;
            } else if !t.ours.is_empty() {
                t = self.field(&t, s, depth).unwrap_or(Types::unknown());
            } else {
                return t;
            }
        }
        t
    }

    fn field(&self, t: &Types, name: &str, depth: usize) -> Option<Types> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut out: Option<Types> = None;
        for d in &t.ours {
            let mut at = vec![*d];
            let mut seen = HashSet::new();
            while let Some(d) = at.pop().filter(|_| seen.len() < 16) {
                if !seen.insert(d) {
                    continue;
                }
                let d = self.main(&d);
                let all = self.fields.get(&d).map(Vec::as_slice).unwrap_or_default();
                let same: Vec<_> = all
                    .iter()
                    .filter(|(f, i)| self.files[*f].facts.fields[*i].name == name)
                    .collect();
                for (f, i) in same {
                    out.get_or_insert_default()
                        .merge(self.field_type(*f, *i, depth + 1));
                }
                if out.is_none() {
                    at.extend(self.parents.get(&d).into_iter().flatten().map(|(t, _)| *t));
                }
            }
        }
        // 타입을 적은 자리가 하나라도 있으면 값에서 모르는 것은 버린다.
        if let Some(o) = out.as_mut().filter(|o| !o.ours.is_empty()) {
            o.unknown = false;
        }
        out
    }

    fn field_type(&self, f: usize, i: usize, depth: usize) -> Types {
        let x = &self.files[f].facts.fields[i];
        match &x.ty {
            Some(t) => self.type_named(f, t),
            None => self.eval(
                f,
                Some(&x.container)
                    .filter(|c| !c.is_empty())
                    .map(|c| c.as_str()),
                &x.value,
                depth + 1,
            ),
        }
    }
}

#[cfg(test)]
mod tests;
