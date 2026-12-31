//! 람다가 받는 값. 부른 함수가 우리 것이면 매개변수에 적힌 함수 타입이나 몸통에서 그 함수를 부르는 자리를 보고,
//! 기본 함수면 표(`builtins::hands`, `builtins::gives`)를 본다.

use super::super::builtins::{Gives, Hands, gives, hands, is_map, is_pair, stands_for};
use super::*;
use crate::graph::lang::{BLOCK, OUT};

/// 한 언어의 이름을 지은 함수 타입이 받는 것: 형 인자의 순번들.
fn named_function(name: &str) -> Option<&'static [usize]> {
    Some(match name {
        "Consumer"
        | "Predicate"
        | "Function"
        | "UnaryOperator"
        | "Action"
        | "Converter"
        | "ValueChanged"
        | "ValueSetter"
        | "ToIntFunction"
        | "ToLongFunction"
        | "ToDoubleFunction"
        | "IndexedWidgetBuilder" => &[0],
        "BinaryOperator" | "Comparator" | "Comparison" => &[0, 0],
        "BiConsumer" | "BiFunction" | "BiPredicate" => &[0, 1],
        "Func" => &[0, 1, 2, 3, 4],
        _ => return None,
    })
}

impl Types {
    pub(super) fn is_map(&self) -> bool {
        self.names.iter().any(|n| is_map(n))
    }

    pub(super) fn is_pair(&self) -> bool {
        self.given.len() > 1 && self.names.iter().any(|n| is_pair(n))
    }

    pub(super) fn list(of: Types) -> Types {
        Types {
            inner: of.wrapped(),
            ..Types::named("[]")
        }
    }

    pub(super) fn pair(all: Vec<Types>) -> Types {
        if all.iter().any(|t| t.depth() > 5) {
            return Types::unknown();
        }
        Types {
            given: all,
            ..Types::named("()")
        }
    }

    /// 묶은 것의 `i`째 것.
    pub(super) fn nth(&self, i: usize) -> Types {
        let mut t = self.given.get(i).cloned().unwrap_or_else(Types::unknown);
        t.guessed |= self.guessed;
        t.passed |= self.passed;
        t
    }

    /// 이 안에 우리 것이 들었는가.
    pub(super) fn holds_ours(&self) -> bool {
        self.has_ours()
            || self.inner.as_ref().is_some_and(|i| i.holds_ours())
            || self.given.iter().any(Types::holds_ours)
    }
}

impl<'a> Linker<'a> {
    /// 하나씩 꺼낸 것. 사전에서는 언어에 따라 열쇠, 값, 둘을 묶은 것이다.
    pub(super) fn each(&self, f: usize, t: Types) -> Types {
        if t.is_map() && t.given.len() == 2 {
            return match self.files[f].lang.name {
                "python" => t.nth(0),
                "go" | "php" => t.nth(1),
                _ => {
                    let mut pair = Types::pair(vec![t.nth(0), t.nth(1)]);
                    pair.guessed |= t.guessed;
                    pair
                }
            };
        }
        if t.inner.is_some() {
            t.peeled()
        } else {
            match self.iterated(&t) {
                Some(all) => all.peeled(),
                None if t.maybe != Maybe::No => t,
                None => Types::unknown(),
            }
        }
    }

    /// 하나씩 꺼낼 수 있게 만든 우리 타입(`impl Iterator for Lines { type Item = Line; }`, `class Lines : Iterable<Line>`)이 담은 것의 목록.
    pub(super) fn iterated(&self, t: &Types) -> Option<Types> {
        t.ours.iter().find_map(|d| {
            let item = if self.family(d.0) == "rust" {
                let all = self.inner(*d, "Item").into_iter();
                let x = all.into_iter().find(|x| {
                    let by = &self.def(*x).only;
                    by.ends_with("Iterator")
                })?;
                let (place, ty) = (self.def(x).place, self.def(x).returns.as_ref()?);
                let given = self.given(x.0, place, *d, ty, t);
                given.unwrap_or_else(|| self.type_named(x.0, place, ty))
            } else {
                self.line(*d).iter().find_map(|(u, _)| {
                    let all = self.filled.get(u)?.iter();
                    let (_, f, n) = all.filter(|x| x.0.is_none()).find(|(_, f, n)| {
                        let name = self.files[*f].facts.refs[*n].name.as_str();
                        matches!(name, "Iterable" | "Iterator" | "Sequence" | "IEnumerable")
                            || !stands_for(self.family(*f), name).is_empty()
                                && stands_for(self.family(*f), name).contains(&"Iterable")
                    })?;
                    let r = &self.files[*f].facts.refs[*n];
                    let [ty] = &r.given[..] else {
                        return None;
                    };
                    let me = Types {
                        ours: [*u].into(),
                        given: self
                            .handed_up(self.main(d), &t.given, *u, 0)
                            .unwrap_or_default(),
                        ..Types::default()
                    };
                    let given = self.given(*f, r.place, *u, ty, &me);
                    Some(given.unwrap_or_else(|| self.type_named(*f, r.place, ty)))
                })?
            };
            let mut list = Types::list(item);
            list.guessed |= t.guessed;
            Some(list)
        })
    }

    /// 호출 `call`에 `arg`째로 넘긴 람다가 `at`째로 받는 값.
    pub(super) fn handed_value(
        &self,
        f: usize,
        call: usize,
        arg: usize,
        at: usize,
        depth: usize,
    ) -> Types {
        // 람다를 여러 번 거친 값은 같은 것을 되풀이해 묻는다. 한 번 셈한 것을 적어 둔다.
        if arg > BLOCK || at > 15 {
            return Types::unknown();
        }
        self.hands
            .get((f, (call << 14) | (arg << 4) | at), depth, || {
                self.find_handed(f, call, arg, at, depth)
            })
    }

    fn find_handed(&self, f: usize, call: usize, arg: usize, at: usize, depth: usize) -> Types {
        let r = &self.files[f].facts.refs[call];
        let o = self.outcome(f, call, depth + 1);
        if o.targets.is_empty() && at == OUT {
            // `d.TryGetValue(k, out var x)`
            let takes = r.name.starts_with("Try") && (o.recv.is_map() || o.recv.inner.is_some());
            return if takes {
                o.recv.clone().peeled()
            } else {
                Types::unknown()
            };
        }
        if o.targets.is_empty() {
            // Ruby의 `x.tap { |y| … }`은 x를 그대로 넘긴다.
            if self.family(f) == "ruby"
                && at == 0
                && matches!(r.name.as_str(), "tap" | "then" | "yield_self")
            {
                return o.recv.clone();
            }
            // `x.map_err(|e| …)`
            if self.family(f) == "rust"
                && (arg, at) == (0, 0)
                && matches!(
                    r.name.as_str(),
                    "map_err"
                        | "or_else"
                        | "unwrap_or_else"
                        | "map_or_else"
                        | "inspect_err"
                        | "is_err_and"
                )
                && let Some(t) = o.recv.failed()
            {
                return t;
            }
            let t = self.std_hands(f, r, &o, arg, at, depth);
            if self.files[f].lang.name != "dart" || !t.unknown || t.has_ours() {
                return t;
            }
            // 밖의 함수가 넘기는 것의 타입은 부르는 곳마다 같다. 다른 곳에서 적은 타입이 있으면 그것이다.
            if r.recv.is_none()
                && let Some(Some((g, place, ty))) =
                    self.handed_types.get(&(&r.name, spot(r, arg), at))
                && !ty.contains('<')
                && let said = self.type_named(*g, *place, ty)
                && said.foreign
                && !said.has_ours()
            {
                return said;
            }
            return self.outside_gives(f, r, &o, Some(arg), depth).unwrap_or(t);
        }
        let mut t = Types::default();
        for d in &o.targets {
            let makers = self.callee(*d, r, f);
            // Dart의 `Page({this.builder})`는 필드에 적힌 타입을 받는다.
            if makers.is_empty()
                && self.files[d.0].lang.name == "dart"
                && let Some(name) = r.args.get(arg).and_then(|a| a.name.as_ref())
                && let Some((g, i, _)) = self.field_at(&Owner::Type(self.main(d)), name)
                && let x = &self.files[g].facts.fields[i]
                && let Some(ty) = &x.ty
                && let Some((g, place, ty)) = self.function_param(g, x.place, ty, at, 0)
            {
                let me = Types {
                    ours: [*d].into(),
                    given: self.built_with(f, r, &o, *d, depth),
                    ..Types::default()
                };
                let given = self.given(g, place, *d, &ty, &me);
                t.merge(given.unwrap_or_else(|| self.type_named(g, place, &ty)));
            }
            for (tf, td) in makers {
                t.merge(self.own_hands((tf, td), f, r, &o, arg, at, depth));
            }
        }
        t.unknown |= t == Types::default();
        t.guessed |= !o.certain;
        t
    }

    /// 우리 함수가 넘겨받은 함수에 넘기는 값.
    #[allow(clippy::too_many_arguments)]
    fn own_hands(
        &self,
        (tf, td): DefId,
        f: usize,
        r: &Ref,
        o: &Outcome,
        arg: usize,
        at: usize,
        depth: usize,
    ) -> Types {
        let def = self.def((tf, td));
        let facts = &self.files[tf].facts;
        let mut out = Types::default();
        let mut any = false;
        let param = if arg == BLOCK {
            for y in &def.yields {
                any = true;
                // 목록 하나를 넘기고 여럿으로 받으면 풀어서 받는다.
                match y.get(at) {
                    Some(e) => out.merge(self.eval(tf, def.inside, e, depth + 1)),
                    None => out.unknown = true,
                }
            }
            // `&block`은 마지막 매개변수다.
            let last = def.params.last().copied();
            last.filter(|p| facts.slots[*p].block)
        } else {
            let on_type = o.on_type && def.kind == DefKind::Method;
            self.param_for(def, tf, r, arg, on_type)
        };
        let Some(p) = param else {
            out.unknown |= !any;
            return out;
        };
        // Dart의 `A(this.make)`에 넘긴 람다.
        if facts.slots[p].field
            && facts.slots[p].ty.is_none()
            && self.files[tf].lang.name == "dart"
            && let Some((g, place, ty)) =
                self.formal(tf, facts.slots[p].place, &facts.slots[p].name)
        {
            return match self.function_param(g, place, ty, at, 0) {
                Some((g, place, ty)) => self.in_call((tf, td), f, r, o, (g, place, &ty), depth),
                None => Types::unknown(),
            };
        }
        if let Some(ty) = &facts.slots[p].ty {
            if at == OUT {
                return self.in_call((tf, td), f, r, o, (tf, def.inside, ty), depth);
            }
            return match self.function_param(tf, def.inside, ty, at, 0) {
                Some((g, place, ty)) => self.in_call((tf, td), f, r, o, (g, place, &ty), depth),
                None => Types::unknown(),
            };
        }
        // 몸통에서 그 함수를 부르며 넘긴 값.
        for i in self.param_calls.get(&(tf, p)).into_iter().flatten() {
            let c = &facts.refs[*i];
            any = true;
            match c.args.get(at) {
                Some(a) => out.merge(self.eval(tf, c.place, &a.value, depth + 1)),
                None => out.unknown = true,
            }
        }
        // 다른 함수에 그대로 건넸으면 그 함수가 넘기는 값이다.
        for (i, a) in self.param_passed.get(&(tf, p)).into_iter().flatten() {
            any = true;
            out.merge(self.handed_value(tf, *i, *a, at, depth + 2));
        }
        out.unknown |= !any;
        out
    }

    /// 함수 타입 `ty`의 `at`째 매개변수의 타입과 그것을 적은 곳.
    pub(super) fn function_param(
        &self,
        f: usize,
        place: usize,
        ty: &str,
        at: usize,
        depth: usize,
    ) -> Option<(usize, usize, String)> {
        if depth > 4 {
            return None;
        }
        let (base, args) = match ty.split_once('<') {
            Some((b, a)) => (b, split_top(a.strip_suffix('>')?, ',')),
            None => (ty, Vec::new()),
        };
        let one = |s: &str| (!s.is_empty()).then(|| (f, place, s.to_owned()));
        if base == "#f" {
            return one(args.get(at + 1)?);
        }
        // `type Cb<T> = (x: T) => void`
        if let Found::Defs(all, _) = self.named(f, place, base)
            && let [d] = all[..]
            && self.def(d).kind == DefKind::Type
            && let Some(to) = &self.def(d).returns
        {
            let def = self.def(d);
            let found = self.function_param(d.0, def.place, to, at, depth + 1)?;
            let given = def.generics.iter().position(|g| *g == found.2);
            return match given {
                Some(i) => one(args.get(i)?),
                None => Some(found),
            };
        }
        let t = self.type_named(f, place, base);
        let mut ours = t.ours.iter();
        if let (Some(d), None) = (ours.next(), ours.next()) {
            // 메서드가 하나뿐인 인터페이스.
            let facts = &self.files[d.0].facts;
            let mut only = facts.defs.iter().filter(|x| {
                x.bare
                    && !x.on_type
                    && x.kind == DefKind::Method
                    && facts.places[x.place].own == Some(Own::Def(d.1))
            });
            let (m, None) = (only.next()?, only.next()) else {
                return None;
            };
            let ty = facts.slots[*m.params.get(at)?].ty.clone()?;
            return Some((d.0, m.inside, ty));
        }
        let last = base.rsplit(['.', ':']).next()?;
        one(args.get(*named_function(last)?.get(at)?)?)
    }

    /// 부른 함수에 적힌 타입 `ty`가 이 호출에서 뜻하는 것. 형 매개변수면 앞에 붙은 것과 인자에서 알아낸다.
    pub(super) fn in_call(
        &self,
        (tf, td): DefId,
        f: usize,
        r: &Ref,
        o: &Outcome,
        (g, place, ty): (usize, usize, &str),
        depth: usize,
    ) -> Types {
        let def = self.def((tf, td));
        if let Some(w) = self.owner_of((tf, td))
            && let Some(t) = self.given(g, place, w, ty, &o.recv)
        {
            return t;
        }
        let Some(name) = def
            .generics
            .iter()
            .find(|n| !n.is_empty() && mentions(ty, n))
        else {
            return self.type_named(g, place, ty);
        };
        if ty.trim_start_matches('\'') != name {
            // `List<T>`처럼 감싼 것 안의 T.
            let mut t = self.type_named(g, place, ty);
            let args = ty.split_once('<').and_then(|(_, a)| a.strip_suffix('>'));
            let Some(args) = args.filter(|a| depth < MAX_DEPTH && !a.contains('|')) else {
                if t.ours.is_empty() {
                    t.inner = self.inferred((tf, td), f, r, o, name, depth).wrapped();
                }
                return t;
            };
            // 타입은 그대로고 형 인자만 이 호출에서 정해진다.
            let given: Vec<Types> = split_top(args, ',')
                .into_iter()
                .map(
                    |a| match def.generics.iter().any(|n| !n.is_empty() && mentions(a, n)) {
                        true => self.in_call((tf, td), f, r, o, (g, place, a), depth + 1),
                        false => self.type_named(g, place, a),
                    },
                )
                .collect();
            if t.ours.is_empty() {
                let one = if t.is_map() {
                    given.last()
                } else {
                    given.first()
                };
                t.inner = one.cloned().and_then(Types::wrapped);
            }
            // `type Result<T> = result::Result<T, Error>`처럼 별칭이 채운 것은 남긴다.
            if t.ours.is_empty() && t.given.len() > given.len() {
                t.given.splice(..given.len(), given);
            } else {
                t.given = given;
            }
            return t;
        }
        self.inferred((tf, td), f, r, o, name, depth)
    }

    /// 형 매개변수 `name`이 이 호출에서 무엇인가.
    pub(super) fn inferred(
        &self,
        (tf, td): DefId,
        f: usize,
        r: &Ref,
        o: &Outcome,
        name: &str,
        depth: usize,
    ) -> Types {
        let def = self.def((tf, td));
        // 적어 준 형 인자.
        // 수명(`'a`)은 이름을 비워 적어 두었고 부를 때는 적지 않는다.
        let mut named = def.generics.iter().filter(|g| !g.is_empty());
        let nth = named.position(|g| g == name);
        if let Some(g) = nth.and_then(|i| r.given.get(i)).filter(|g| !g.is_empty()) {
            return self.type_named(f, r.place, g);
        }
        if let Some(t) = def
            .ext
            .as_deref()
            .and_then(|e| find_in(e, &o.recv, name, 0))
        {
            return t;
        }
        let slots = &self.files[tf].facts.slots;
        let mut best: Option<Types> = None;
        for (i, a) in r.args.iter().enumerate() {
            let p = self.param_for(def, tf, r, i, o.on_type && def.kind == DefKind::Method);
            let Some(ty) = p.and_then(|p| slots[p].ty.as_deref()) else {
                continue;
            };
            if ty.starts_with("#f") || !mentions(ty, name) {
                continue;
            }
            let have = self.eval(f, r.place, &a.value, depth + 1);
            if let Some(t) = find_in(ty, &have, name, 0) {
                // 이름이 같은 것을 여러 인자에서 정하면 아는 것으로 정한다.
                if !t.unknown {
                    return t;
                }
                best = best.or(Some(t));
            }
        }
        best.unwrap_or_else(Types::unknown)
    }

    /// 기본 함수가 넘겨받은 함수에 넘기는 값.
    fn std_hands(
        &self,
        f: usize,
        r: &Ref,
        o: &Outcome,
        arg: usize,
        at: usize,
        depth: usize,
    ) -> Types {
        let family = self.family(f);
        let nth = |i: usize| {
            r.args.get(i).map_or_else(Types::unknown, |a| {
                self.eval(f, r.place, &a.value, depth + 1)
            })
        };
        if r.recv.is_none() || family == "c" {
            // `map(f, xs)`, `array_filter($xs, 'f')`, `std::for_each(xs.begin(), …)`
            if !o.foreign && !is_builtin(family, &r.name) {
                return Types::unknown();
            }
            let list = match (family, r.name.as_str()) {
                ("python", "map") => Some(at + 1),
                ("python", "filter") if at == 0 => Some(1),
                ("python", "reduce") if at == 1 => Some(1),
                ("python", "sorted" | "min" | "max") if at == 0 && arg > 0 => Some(0),
                ("php", "array_map") => Some(at + 1),
                ("php", "array_filter" | "array_walk") if at == 0 => Some(0),
                ("php", "usort" | "uasort") => Some(0),
                ("php", "array_reduce") if at == 1 => Some(0),
                (
                    "c",
                    "for_each" | "find_if" | "any_of" | "all_of" | "none_of" | "count_if"
                    | "transform" | "remove_if",
                ) if at == 0 => Some(0),
                ("c", "sort" | "stable_sort" | "max_element" | "min_element") => Some(0),
                _ => None,
            };
            return list.map_or_else(Types::unknown, |i| self.each(f, nth(i)));
        }
        let listed = self.iterated(&o.recv);
        let t = listed.as_ref().unwrap_or(&o.recv);
        if t.unknown || t.has_ours() || t.inner.is_none() && !t.is_map() {
            return Types::unknown();
        }
        // `Either<A, B>`처럼 무엇을 넘길지 모르는 것은 뺀다.
        let single = t.given.len() < 2 || t.is_map() || t.names.contains("Result");
        let Some(how) = hands(family, &r.name).filter(|_| single) else {
            return Types::unknown();
        };
        let lang = self.files[f].lang.name;
        let arity = r.args.get(arg).and_then(|a| a.arity);
        if t.is_map() && t.given.len() == 2 {
            let (k, v) = (t.nth(0), t.nth(1));
            // 열쇠와 값을 따로 받는 언어.
            let apart = matches!(lang, "java" | "dart")
                || lang == "ruby"
                || lang == "kotlin" && arity == Some(2) && how == Hands::Item;
            return match (how, at) {
                (Hands::Key, 0) => k,
                (Hands::Value, 0) => v,
                (Hands::IndexItem, 0) if r.name.starts_with("compute") => k,
                (Hands::IndexItem, 1) if r.name.starts_with("compute") => v,
                (Hands::Item, 0) if matches!(lang, "javascript" | "typescript" | "tsx") => v,
                (Hands::Item, 1) if matches!(lang, "javascript" | "typescript" | "tsx") => k,
                (Hands::Item, 0) if apart => k,
                (Hands::Item, 1) if apart => v,
                (Hands::Item, 0) | (Hands::IndexItem | Hands::FoldItem, 1) => {
                    self.each(f, t.clone())
                }
                _ => Types::unknown(),
            };
        }
        let item = || self.each(f, t.clone());
        let start = || {
            // 처음 값을 적었으면 그것이 모으는 값이다.
            let first = r
                .args
                .iter()
                .find(|a| a.arity.is_none() && a.gives.is_empty());
            first.map_or_else(item, |a| self.eval(f, r.place, &a.value, depth + 1))
        };
        match (how, at) {
            // Ruby는 여럿으로 받으면 원소를 풀어서 받는다.
            (Hands::Item, i) if lang == "ruby" && item().is_pair() && arg == BLOCK => item().nth(i),
            (Hands::Item, 0) | (Hands::IndexItem | Hands::FoldItem, 1) | (Hands::ItemFold, 0) => {
                item()
            }
            (Hands::Two, 0) => item(),
            (Hands::Two, 1) => item(),
            (Hands::FoldItem, 0) | (Hands::ItemFold, 1) => start(),
            (Hands::IndexItem, 0) => Types::named("#n"),
            (Hands::Item, 1) if family == "js" => Types::named("#n"),
            _ => Types::unknown(),
        }
    }

    /// 기본 함수가 돌려주는 것. 표에 없으면 `None`.
    pub(super) fn std_gives(
        &self,
        f: usize,
        r: &Ref,
        o: &Outcome,
        name: &str,
        depth: usize,
    ) -> Option<Types> {
        let listed = self.iterated(&o.recv);
        let t = listed.as_ref().unwrap_or(&o.recv);
        if t.unknown || t.has_ours() || depth > MAX_DEPTH {
            return None;
        }
        if t.is_pair() {
            return Some(match name {
                "getKey" | "key" | "Key" | "first" | "component1" | "_1" | "0" | "Item1"
                | "index" => t.nth(0),
                "getValue" | "value" | "Value" | "second" | "component2" | "_2" | "1" | "Item2" => {
                    t.nth(1)
                }
                _ => return None,
            });
        }
        t.inner.as_ref()?;
        let map = t.is_map() && t.given.len() == 2;
        if !map && t.given.len() > 1 && !t.names.contains("Result") {
            return None;
        }
        let family = self.family(f);
        let how = gives(family, name).or_else(|| {
            // Java의 `collect(Collectors.toList())`
            let to = match r.args.first().map(|a| &a.value) {
                Some(Expr::Call(i)) => self.files[f].facts.refs[*i].name.as_str(),
                _ => "",
            };
            (name == "collect" && matches!(to, "toList" | "toSet" | "toUnmodifiableList"))
                .then_some(Gives::Same)
        })?;
        let mut out = match how {
            Gives::Same if map && name.starts_with(['t', 'T']) && !name.starts_with("take") => {
                Types::list(self.each(f, t.clone()))
            }
            Gives::Same => t.clone(),
            Gives::One if matches!(name, "get" | "pop") && map => t.nth(1),
            Gives::One => self.each(f, t.clone()),
            Gives::Maybe => Types {
                inner: self.each(f, t.clone()).wrapped(),
                ..Types::named("Option")
            },
            Gives::Indexed => Types::list(Types::pair(vec![
                Types::named("#n"),
                self.each(f, t.clone()),
            ])),
            Gives::IndexedAfter => Types::list(Types::pair(vec![
                self.each(f, t.clone()),
                Types::named("#n"),
            ])),
            Gives::Zipped => {
                let other = r.args.first().map_or_else(Types::unknown, |a| {
                    self.eval(f, r.place, &a.value, depth + 1)
                });
                Types::list(Types::pair(vec![
                    self.each(f, t.clone()),
                    self.each(f, other),
                ]))
            }
            Gives::Joined => {
                let each = self.each(f, t.clone());
                // `[a, [b, c]].flat()`처럼 목록이 아닌 것은 그대로 남는다.
                each.inner.as_ref()?;
                Types::list(self.each(f, each))
            }
            Gives::Halves => {
                let half = Types::list(self.each(f, t.clone()));
                Types::pair(vec![half.clone(), half])
            }
            Gives::Keys if map => Types::list(t.nth(0)),
            Gives::Values if map => Types::list(t.nth(1)),
            Gives::Entries if map => Types::list(Types::pair(vec![t.nth(0), t.nth(1)])),
            Gives::Entries if family == "js" => Types::list(Types::pair(vec![
                Types::named("#n"),
                self.each(f, t.clone()),
            ])),
            Gives::Values if family == "js" => t.clone(),
            Gives::Mapped | Gives::Flat => {
                let mut v = Types::default();
                for e in &r.gives {
                    v.merge(self.eval(f, r.place, e, depth + 1));
                }
                for a in &r.args {
                    if let Expr::Path(p) = &a.value
                        && let Some(n) = p.strip_prefix("&:")
                    {
                        // `xs.map(&:name)`
                        let of = self.each(f, t.clone());
                        v.merge(
                            self.operator(&of, n, depth + 1)
                                .unwrap_or_else(Types::unknown),
                        );
                        continue;
                    }
                    if a.gives.is_empty() {
                        let of = self.function_value(f, r.place, &a.value)?;
                        for d in &of {
                            let def = self.def(*d);
                            v.merge(match &def.returns {
                                Some(ty) => self.type_named(d.0, def.inside, ty),
                                None => Types::unknown(),
                            });
                        }
                        v.unknown |= of.is_empty();
                    }
                    for e in &a.gives {
                        v.merge(self.eval(f, r.place, e, depth + 1));
                    }
                }
                v.unknown |= v == Types::default();
                // 감싼 것을 돌려주면 벗기는 것들.
                let peel = how == Gives::Flat
                    || matches!(name, "filter_map" | "find_map" | "filterMap") && v.inner.is_some()
                    || name == "then" && v.names.contains("Promise");
                if peel {
                    v = self.each(f, v);
                }
                if map || how == Gives::Flat && t.names.contains("[]") {
                    Types::list(v)
                } else {
                    Types {
                        given: Vec::new(),
                        inner: v.wrapped(),
                        ..t.clone()
                    }
                }
            }
            _ => return None,
        };
        // Java와 Kotlin에서 배열이 아닌 목록이다.
        let plain = |t: &Types| t.names.len() == 1 && t.names.contains("[]");
        if family == "jvm" && plain(&out) && !plain(t) && name != "toArray" {
            out.names = ["List".to_owned()].into();
        }
        out.guessed |= t.guessed;
        out.passed |= t.passed;
        Some(out)
    }

    /// Dart의 목록을 하나로 모은 것(`fold`, `reduce`)과 흐름을 목록으로 바꾼 것.
    pub(super) fn dart_gathered(
        &self,
        f: usize,
        r: &Ref,
        o: &Outcome,
        depth: usize,
    ) -> Option<Types> {
        let t = &o.recv;
        if t.unknown || t.has_ours() || t.is_map() || depth > MAX_DEPTH {
            return None;
        }
        let item = || self.each(f, t.clone());
        t.inner.as_ref()?;
        match r.name.as_str() {
            "reduce" => Some(item()),
            "fold" => Some(match (r.given.first(), r.args.first()) {
                (Some(ty), _) => self.type_named(f, r.place, ty),
                (None, Some(a)) => self.eval(f, r.place, &a.value, depth + 1),
                (None, None) => return None,
            }),
            "toList" | "toSet" if t.names.contains("Stream") => Some(Types {
                inner: Types::list(item()).wrapped(),
                ..Types::named("Future")
            }),
            _ => None,
        }
    }

    /// 기본 함수가 만들어 준 것(`List.of(a)`, `Some(a)`, `std::move(a)`). 표에 없으면 `None`.
    pub(super) fn std_made(&self, f: usize, r: &Ref, o: &Outcome, depth: usize) -> Option<Types> {
        if depth > MAX_DEPTH || o.recv.has_ours() {
            return None;
        }
        let nth = |i: usize| {
            r.args.get(i).map_or_else(Types::unknown, |a| {
                self.eval(f, r.place, &a.value, depth + 1)
            })
        };
        let all = || {
            let mut t = Types::default();
            for i in 0..r.args.len() {
                t.merge(nth(i));
            }
            t
        };
        let (family, name) = (self.family(f), r.name.as_str());
        let of = match &r.recv {
            Some(Expr::Path(p)) => {
                let p = p.trim_end_matches(':');
                Some(p.rsplit(['.', ':']).next().unwrap_or(p))
            }
            Some(_) => return None,
            // `import static java.util.Arrays.asList;`
            None if self.files[f].lang.name == "java" => {
                let mut all = self.files[f].facts.imports.iter();
                let from = all.find(|i| i.local.as_deref() == Some(name));
                from.and_then(|i| i.path.rsplit('.').nth(1))
            }
            None => None,
        };
        if of.is_none()
            && !o.foreign
            && !is_builtin(family, name)
            && !name.starts_with(char::is_uppercase)
            && self.files[f].lang.name != "kotlin"
        {
            return None;
        }
        // 밖의 타입의 이름을 앞에 붙여 부른 만드는 함수(`ImmutableMap.of()`)는 그 타입을 돌려준다.
        let made = |t: &str| {
            family == "jvm"
                && t.starts_with(char::is_uppercase)
                && matches!(name, "of" | "copyOf" | "create" | "valueOf")
                && !stands_for(family, t).is_empty()
        };
        // Dart의 표준 타입을 이름 붙은 생성자로 만든 것.
        let core = ["DateTime", "Duration", "Uri", "RegExp", "BigInt"];
        if family == "dart"
            && let Some(of) = of
            && let Some(t) = match (of, name) {
                ("List" | "Set" | "Stream" | "Iterable" | "Queue", _) => {
                    let item = match name {
                        "of" | "from" | "fromIterable" | "unmodifiable" => self.each(f, nth(0)),
                        "value" => nth(0),
                        "filled" => nth(1),
                        "generate" => {
                            let mut t = Types::default();
                            for e in r.args.get(1).into_iter().flat_map(|a| &a.gives) {
                                t.merge(self.eval(f, r.place, e, depth + 1));
                            }
                            t
                        }
                        _ => Types::unknown(),
                    };
                    Some(Types {
                        inner: item.wrapped(),
                        ..Types::named(of)
                    })
                }
                ("Map", "of" | "from" | "unmodifiable") => Some(nth(0)),
                ("Future", "value") => Some(Types {
                    inner: nth(0).wrapped(),
                    ..Types::named(of)
                }),
                // 저마다의 약속을 푼 것들의 목록을 약속한다.
                ("Future", "wait") => Some(Types {
                    inner: Types::list(self.each(f, self.each(f, nth(0)))).wrapped(),
                    ..Types::named(of)
                }),
                ("int" | "double" | "num", "parse" | "tryParse") => Some(Types::named(of)),
                _ => core.contains(&of).then(|| Types::named(of)),
            }
        {
            return Some(t);
        }
        // 배열(`[]`)이 아니라 이 이름의 목록이다.
        let listed = |name: &str, of: Types| Types {
            names: [name.to_owned()].into(),
            ..Types::list(of)
        };
        Some(match (family, of, name) {
            ("jvm", Some(t), _) if made(t) && (r.args.is_empty() || t.ends_with("ap")) => {
                Types::named(t)
            }
            ("jvm", Some("Collections"), "emptyList") => listed("List", Types::unknown()),
            ("jvm", Some("Collections"), "emptySet") => listed("Set", Types::unknown()),
            ("jvm", Some("Collections"), "emptyMap") => Types::named("Dictionary"),
            ("jvm", Some("Math" | "StrictMath"), _) => match name {
                "abs" | "nextAfter" | "nextUp" | "nextDown" | "ulp" | "signum" => nth(0),
                "max" | "min" => {
                    let (a, b) = (nth(0), nth(1));
                    let wider = match (a.names.first(), b.names.first()) {
                        (Some(x), Some(y)) => java_widens(x, y) == Some(true),
                        _ => false,
                    };
                    if wider { b } else { a }
                }
                "sqrt" | "pow" | "random" | "floor" | "ceil" | "sin" | "cos" | "tan" | "exp"
                | "log" | "log10" | "rint" | "hypot" | "cbrt" | "atan2" => Types::named("double"),
                _ => return None,
            },
            (
                "jvm",
                Some(
                    t @ ("Integer" | "Long" | "Short" | "Byte" | "Float" | "Double" | "Boolean"
                    | "Character" | "String"),
                ),
                "valueOf",
            ) => Types::named(t),
            ("jvm", Some("Integer"), "parseInt") => Types::named("int"),
            ("jvm", Some("Long"), "parseLong") => Types::named("long"),
            ("jvm", Some("Float"), "parseFloat") => Types::named("float"),
            ("jvm", Some("Double"), "parseDouble") => Types::named("double"),
            ("jvm", Some("Boolean"), "parseBoolean") => Types::named("boolean"),
            ("jvm", Some("String"), "format" | "join") => Types::named("String"),
            _ if r.args.is_empty() => return None,
            (
                "jvm",
                Some("Collections"),
                "unmodifiableList"
                | "unmodifiableSet"
                | "unmodifiableCollection"
                | "unmodifiableMap"
                | "synchronizedList"
                | "synchronizedSet"
                | "synchronizedMap",
            ) => nth(0),
            ("c", Some("std"), "move" | "forward" | "ref" | "cref" | "as_const" | "exchange") => {
                nth(0)
            }
            ("rust", Some("mem"), "replace" | "take") => nth(0),
            ("js", Some("Promise"), "all" | "allSettled") => {
                // 저마다의 약속을 푼 것들의 목록을 약속한다.
                let each = self.each(f, self.each(f, nth(0)));
                Types {
                    inner: Types::list(each).wrapped(),
                    ..Types::named("Promise")
                }
            }
            ("js", Some("Promise"), "resolve") | ("python", _, "create_task" | "ensure_future") => {
                Types {
                    inner: nth(0).wrapped(),
                    ..Types::named("Promise")
                }
            }
            ("js", Some("Array"), "from" | "of") => Types::list(self.each(f, nth(0))),
            ("jvm", Some("Set" | "ImmutableSet"), "of") => listed("Set", all()),
            ("jvm", Some("Stream"), "of") => listed("Stream", all()),
            ("jvm", Some("List" | "Arrays" | "ImmutableList"), "of" | "asList") => {
                listed("List", all())
            }
            (
                "jvm",
                Some("Optional" | "Mono" | "Flux" | "Single" | "Observable"),
                "of" | "ofNullable" | "just",
            ) => Types {
                inner: nth(0).wrapped(),
                ..Types::named("Option")
            },
            ("jvm", Some("Collections"), "singletonList") => listed("List", nth(0)),
            ("jvm", Some("Collections"), "singleton") => listed("Set", nth(0)),
            ("jvm", None, "listOf" | "mutableListOf" | "arrayListOf" | "listOfNotNull") => {
                listed("List", all())
            }
            ("jvm", None, "setOf" | "mutableSetOf" | "hashSetOf" | "linkedSetOf") => {
                listed("Set", all())
            }
            (
                "jvm",
                None,
                "arrayOf" | "sequenceOf" | "List" | "Seq" | "Set" | "Vector" | "Array"
                | "IndexedSeq" | "Iterator",
            ) => Types::list(all()),
            (
                "jvm",
                None,
                "mapOf" | "mutableMapOf" | "hashMapOf" | "linkedMapOf" | "sortedMapOf" | "Map",
            ) => Types::named("Dictionary"),
            (
                "jvm",
                None,
                "Some" | "Option" | "Try" | "Future" | "Success" | "Right" | "flowOf",
            ) => Types {
                inner: nth(0).wrapped(),
                ..Types::named("Option")
            },
            _ => return None,
        })
    }

    /// 앞에 아무것도 없이 부른 기본 함수(`enumerate(xs)`, `array_values($xs)`)가 돌려주는 것. 표에 없으면 `None`.
    pub(super) fn std_bare(&self, f: usize, r: &Ref, depth: usize) -> Option<Types> {
        if depth > MAX_DEPTH {
            return None;
        }
        let nth = |i: usize| {
            r.args.get(i).map_or_else(Types::unknown, |a| {
                self.eval(f, r.place, &a.value, depth + 1)
            })
        };
        let list = |t: Types| t.inner.is_some() || t.is_map();
        let t = match (self.family(f), r.name.as_str()) {
            ("python", "enumerate") => {
                Types::list(Types::pair(vec![Types::named("#n"), self.each(f, nth(0))]))
            }
            ("python", "zip") if r.args.len() > 1 => Types::list(Types::pair(
                (0..r.args.len()).map(|i| self.each(f, nth(i))).collect(),
            )),
            ("python", "list" | "tuple" | "set" | "sorted" | "reversed" | "iter" | "frozenset") => {
                Types::list(self.each(f, nth(0)))
            }
            ("python", "filter") => Types::list(self.each(f, nth(1))),
            ("python", "next" | "min" | "max") if list(nth(0)) => self.each(f, nth(0)),
            (
                "php",
                "array_values" | "array_filter" | "array_reverse" | "array_merge" | "array_slice"
                | "array_unique",
            ) => nth(0),
            ("php", "current" | "end" | "reset" | "next" | "array_pop" | "array_shift") => {
                self.each(f, nth(0))
            }
            ("python", "map") | ("php", "array_map") => {
                let gives = &r.args.first()?.gives;
                if gives.is_empty() {
                    return None;
                }
                let mut v = Types::default();
                for e in gives {
                    v.merge(self.eval(f, r.place, e, depth + 1));
                }
                Types::list(v)
            }
            _ => return None,
        };
        Some(t)
    }

    /// 이름으로 넘긴 함수(`xs.forEach(run)`)의 매개변수에 기본 함수가 넘기는 값을 모은다.
    pub(super) fn pass_to_named(
        &self,
        f: usize,
        call: usize,
        next: &mut HashMap<(usize, usize), Types>,
    ) {
        let r = &self.files[f].facts.refs[call];
        for (i, a) in r.args.iter().enumerate() {
            if !a.gives.is_empty()
                || !a.refers
                || !matches!(
                    a.value,
                    Expr::Def(..) | Expr::Path(_) | Expr::Field(..) | Expr::Slot(..)
                )
            {
                continue;
            }
            for (tf, td) in self
                .function_value(f, r.place, &a.value)
                .into_iter()
                .flatten()
            {
                let def = self.def((tf, td));
                for (at, p) in def.params.iter().enumerate() {
                    if self.files[tf].facts.slots[*p].ty.is_none() {
                        let mut v = self.handed_value(f, call, i, at, 0);
                        v.passed = true;
                        next.entry((tf, *p)).or_default().merge(v);
                    }
                }
            }
        }
    }
}

/// 타입 글자에 이 이름이 있는가.
pub(super) fn mentions(ty: &str, name: &str) -> bool {
    ty.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|w| w == name)
}

/// 타입 글자 `ty`와 값의 타입 `have`를 맞대어 `name` 자리에 온 것을 찾는다.
pub(super) fn find_in(ty: &str, have: &Types, name: &str, depth: usize) -> Option<Types> {
    if ty.trim_start_matches('\'') == name {
        return Some(have.clone());
    }
    if depth > 4 {
        return None;
    }
    let (_, args) = ty.split_once('<')?;
    let args = split_top(args.strip_suffix('>')?, ',');
    let i = args.iter().position(|a| mentions(a, name))?;
    let inside = if args.len() == have.given.len() {
        have.given.get(i)?
    } else if args.len() == 1 {
        have.inner.as_deref()?
    } else {
        return None;
    };
    find_in(args[i], inside, name, depth + 1)
}
