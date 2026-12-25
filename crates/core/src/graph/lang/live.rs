//! 변수를 쓰는 자리까지 살아서 오는 대입. 쓰는 자리에서 구문을 거슬러 오르며 앞의 대입을 모으고, 꼭 거치는 대입을 만나면 멈춘다.

use std::collections::{BTreeMap, BTreeSet};

use super::super::shape::NONE;
use super::Resolver;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Exit {
    /// `break`, `continue`. 고리의 끝이나 갈래의 뒤로 간다.
    Jump,
    /// `return`, `throw`.
    Leave,
}

/// 구문 하나를 돌고 난 뒤.
#[derive(Default)]
struct Effect {
    /// 끝까지 돌았을 때 살아 있는 대입.
    live: BTreeSet<usize>,
    /// 앞의 값을 모두 덮었다.
    kills: bool,
    /// `break`·`continue`로 빠져나간 길의 대입.
    jumped: BTreeSet<usize>,
}

struct Live<'r, 's, 't> {
    r: &'r Resolver<'s, 't>,
    /// 구문 → 대입이 든 자식들.
    tree: BTreeMap<usize, BTreeSet<usize>>,
    /// 이름을 적은 구문 → 대입.
    at: BTreeMap<usize, Vec<usize>>,
}

/// 구문 `x`를 돌면 함수에서 빠져나가거나 고리의 다음으로 가는가.
pub(super) fn leaves(r: &Resolver, x: usize) -> bool {
    let walk = Live {
        r,
        tree: BTreeMap::new(),
        at: BTreeMap::new(),
    };
    walk.exit(x).is_some()
}

/// 살아 있는 대입들(적은 순서)과, 매개변수로 받은 값이 살아 있는가.
pub(super) fn reaching(r: &Resolver, v: usize, at: Option<usize>) -> (Vec<usize>, bool) {
    let (shape, var) = (r.shape, &r.vars[v]);
    if var.sets.is_empty() {
        return (Vec::new(), var.param);
    }
    // 바깥 변수를 이 함수 안에서 꼭 덮고 왔으면 그 값이다.
    if let Some(h) = at.filter(|h| shape.all[*h].func != var.func) {
        let func = shape.all[h].func;
        let own: Vec<usize> = var
            .sets
            .iter()
            .copied()
            .filter(|i| shape.all[r.sets[*i].node].func == func)
            .collect();
        if !own.is_empty() {
            let (kept, passed) = within(r, &own, func, true, at, &var.name);
            if !passed {
                return (kept, false);
            }
        }
    }
    within(r, &var.sets, var.func, var.param, at, &var.name)
}

/// 함수 `func`의 변수에 넣은 대입 `sets` 가운데 살아 있는 것.
fn within(
    r: &Resolver,
    sets: &[usize],
    func: usize,
    param: bool,
    at: Option<usize>,
    name: &str,
) -> (Vec<usize>, bool) {
    let shape = r.shape;
    let mut walk = Live {
        r,
        tree: BTreeMap::new(),
        at: BTreeMap::new(),
    };
    let (mut kept, mut inside): (BTreeSet<usize>, Vec<usize>) = (BTreeSet::new(), Vec::new());
    for i in sets {
        let node = r.sets[*i].node;
        if shape.all[node].func != func {
            if !r.copied(shape.all[node].func, func, name) {
                inside.push(*i);
            }
        } else if param && r.is_default(node) {
            // 매개변수의 기본값은 넘긴 값을 덮지 않는다.
            kept.insert(*i);
        } else {
            walk.at.entry(node).or_default().push(*i);
            let mut c = node;
            while shape.all[c].parent != NONE && c != func {
                let p = shape.all[c].parent;
                if !walk.tree.entry(p).or_default().insert(c) {
                    break;
                }
                c = p;
            }
        }
    }
    // 변수를 선언한 함수 안에서의 자리. 안쪽 함수에서 쓰면 그 함수를 적은 곳이다.
    let mut here = at;
    let mut closure = false;
    while let Some(h) = here.filter(|h| shape.all[*h].func != func) {
        closure = true;
        here = Some(shape.all[h].func).filter(|f| *f != NONE);
    }
    let start = here.map(|h| shape.all[h].node.start_byte());
    let byte = at.map(|h| shape.all[h].node.start_byte());
    let past = |i: usize| byte.is_none_or(|b| r.sets[i].end <= b);
    let mut killed = false;
    match here {
        None => {
            let e = walk.all(if func == NONE { 0 } else { func }, &|_| true);
            kept.extend(e.live);
            killed = e.kills;
        }
        Some(h) => {
            let mut c = h;
            while c != func && shape.all[c].parent != NONE {
                let p = shape.all[c].parent;
                let e = walk.before(p, c, &past);
                kept.extend(e.live);
                killed = e.kills;
                if killed {
                    break;
                }
                if shape.is_loop(p) {
                    // 고리를 한 번 돌고 온 값.
                    let e = walk.all(p, &|_| true);
                    kept.extend(e.live);
                }
                c = p;
            }
        }
    }
    if closure {
        // 나중에 도는 함수 안에서는 뒤의 대입도 보인다.
        let later = |i: &&usize| start.is_none_or(|b| r.sets[**i].end > b);
        kept.extend(sets.iter().filter(later));
    }
    // 안쪽 함수가 넣은 값은 언제 오는지 모른다. 덮은 대입보다 앞에 적은 것만 뺀다.
    let from = kept.iter().next().copied().filter(|_| killed);
    kept.extend(inside.iter().filter(|i| from.is_none_or(|f| **i > f)));
    (kept.into_iter().collect(), param && !killed)
}

impl<'t> Live<'_, '_, 't> {
    fn children(&self, p: usize) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.tree.get(&p).into_iter().flatten().copied()
    }

    /// `p`의 자식 `c`에 이르기 전에 `p` 안에서 있었던 일.
    fn before(&self, p: usize, c: usize, past: &dyn Fn(usize) -> bool) -> Effect {
        let shape = self.r.shape;
        let earlier = self.children(p).filter(|x| *x < c);
        if shape.is_either(p) && shape.is_arm(c) {
            // 다른 갈래의 값은 오지 않는다. `break` 없이 이어지는 바로 앞 갈래의 것은 온다.
            let mut e = self.sequence(earlier.filter(|x| !shape.is_arm(*x)), past);
            if self.falls(p) {
                let arms = self.arms(p);
                let me = arms.iter().position(|a| *a == c).unwrap_or(0);
                for a in arms[..me]
                    .iter()
                    .rev()
                    .take_while(|a| self.exit(**a).is_none())
                {
                    let one = self.all(*a, past);
                    e.live.extend(one.live);
                    e.kills = false;
                    if one.kills {
                        break;
                    }
                }
            }
            return e;
        }
        if shape.is_try(p) && self.handles(c) {
            // 어디까지 돌다 왔는지 모른다.
            let mut e = Effect::default();
            for x in earlier {
                e.live.extend(self.every(x));
            }
            return e;
        }
        self.sequence(earlier, past)
    }

    /// 차례로 도는 구문들.
    fn sequence(
        &self,
        all: impl DoubleEndedIterator<Item = usize>,
        past: &dyn Fn(usize) -> bool,
    ) -> Effect {
        let mut out = Effect::default();
        for x in all.rev() {
            let e = self.all(x, past);
            out.jumped.extend(e.jumped);
            if !out.kills {
                out.live.extend(e.live);
                out.kills = e.kills;
            }
        }
        out
    }

    /// 구문 `x` 전체.
    fn all(&self, x: usize, past: &dyn Fn(usize) -> bool) -> Effect {
        let shape = self.r.shape;
        if let Some(sets) = self.at.get(&x) {
            let live: BTreeSet<usize> = sets.iter().copied().filter(|i| past(*i)).collect();
            return Effect {
                kills: !live.is_empty(),
                live,
                ..Effect::default()
            };
        }
        let arms: Vec<usize> = self.children(x).filter(|c| shape.is_arm(*c)).collect();
        if shape.is_loop(x) {
            let mut e = self.sequence(self.children(x), past);
            e.live.append(&mut e.jumped);
            // 한 번도 돌지 않을 수 있다. 머리에서 넣은 값은 늘 들어간다.
            // `do … while`은 한 번은 돈다.
            let once = shape.runs_once(x) && {
                let node = shape.all[x].node;
                let body = &self.r.src[node.byte_range()];
                !["break", "continue", "goto"]
                    .iter()
                    .any(|w| body.windows(w.len()).any(|b| b == w.as_bytes()))
            };
            if !once {
                e.kills = self
                    .sequence(self.children(x).filter(|c| !shape.is_arm(*c)), past)
                    .kills;
            }
            return e;
        }
        if shape.is_try(x) {
            let last =
                |c: &usize| matches!(self.kind(*c), "finally_clause" | "finally_block" | "ensure");
            let done = self.sequence(self.children(x).filter(last), past);
            if done.kills {
                return done;
            }
            let body = self.sequence(self.children(x).filter(|c| !self.handles(*c)), past);
            let mut out = Effect {
                kills: body.kills,
                ..body
            };
            for c in 0..shape.all[x].node.named_child_count() {
                let Some(n) = shape.all[x].node.named_child(c as u32) else {
                    continue;
                };
                let c = shape.of(n);
                if !self.handles(c) || last(&c) || self.exit(c) == Some(Exit::Leave) {
                    continue;
                }
                let e = self.all(c, past);
                if !e.kills {
                    out.live.extend(
                        self.children(x)
                            .filter(|b| !self.handles(*b))
                            .flat_map(|b| self.every(b)),
                    );
                }
                out.kills &= e.kills;
                out.live.extend(e.live);
                out.jumped.extend(e.jumped);
            }
            out.live.extend(done.live);
            return out;
        }
        if shape.is_either(x) && !arms.is_empty() {
            let head = self.sequence(self.children(x).filter(|c| !shape.is_arm(*c)), past);
            let switch = self.is_switch(x);
            let mut out = Effect {
                kills: self.covers_all(x),
                ..Effect::default()
            };
            let falls = self.falls(x);
            let all = self.arms(x);
            // `break` 없이 앞 갈래에서 이어져 온 값.
            let mut carry: BTreeSet<usize> = BTreeSet::new();
            for (i, c) in all.iter().copied().enumerate() {
                let exit = self.exit(c);
                if exit == Some(Exit::Leave) {
                    carry.clear();
                    continue;
                }
                let mut e = self.all(c, past);
                if falls {
                    if !e.kills {
                        e.live.append(&mut carry);
                    }
                    carry.clear();
                    if exit.is_none() && i + 1 < all.len() {
                        carry = e.live;
                        out.live.extend(e.jumped);
                        continue;
                    }
                }
                if exit == Some(Exit::Jump) && !switch {
                    out.jumped.extend(e.live);
                    out.jumped.extend(e.jumped);
                    continue;
                }
                out.kills &= e.kills;
                out.live.extend(e.live);
                if switch {
                    out.live.extend(e.jumped);
                } else {
                    out.jumped.extend(e.jumped);
                }
            }
            if !out.kills {
                out.live.extend(head.live);
                out.kills = head.kills;
            }
            return out;
        }
        self.sequence(self.children(x), past)
    }

    /// 구문 `x` 안의 대입 전부.
    fn every(&self, x: usize) -> BTreeSet<usize> {
        let mut out: BTreeSet<usize> = self.at.get(&x).into_iter().flatten().copied().collect();
        for c in self.children(x) {
            out.extend(self.every(c));
        }
        out
    }

    fn kind(&self, i: usize) -> &'t str {
        self.r.shape.all[i].node.kind()
    }

    /// `try`에 딸린 갈래인가. 아니면 `try`의 몸통이다.
    fn handles(&self, c: usize) -> bool {
        let k = self.kind(c);
        ["catch", "rescue", "except", "finally", "ensure", "else"]
            .iter()
            .any(|w| k.contains(w))
    }

    /// 대입이 없는 것까지 갈래 전부.
    fn arms(&self, x: usize) -> Vec<usize> {
        let (shape, n) = (self.r.shape, self.r.shape.all[x].node);
        let all = (0..n.named_child_count()).filter_map(|i| n.named_child(i as u32));
        all.map(|c| shape.of(c))
            .filter(|c| shape.is_arm(*c) && !self.kind(*c).contains("comment"))
            .collect()
    }

    fn is_switch(&self, x: usize) -> bool {
        let k = self.kind(x);
        !k.starts_with("if")
            && !k.starts_with("el")
            && !k.starts_with("unless")
            && !k.starts_with("guard")
    }

    /// `break`가 없으면 다음 갈래로 이어지는 `switch`인가.
    fn falls(&self, x: usize) -> bool {
        self.is_switch(x)
            && (matches!(
                self.r.lang.name,
                "javascript" | "typescript" | "tsx" | "c" | "cpp" | "objc" | "php"
            ) || matches!(self.r.lang.name, "java" | "csharp" | "dart")
                && self.arms(x).iter().all(|a| {
                    matches!(
                        self.kind(*a),
                        "switch_block_statement_group"
                            | "switch_section"
                            | "switch_statement_case"
                            | "switch_statement_default"
                    )
                }))
    }

    /// 갈래 가운데 하나는 꼭 도는가.
    fn covers_all(&self, x: usize) -> bool {
        let n = self.r.shape.all[x].node;
        let k = n.kind();
        if k.starts_with("ternary") || k.starts_with("conditional") {
            return true;
        }
        // `else if` 하나만 담은 구문은 바깥 `if`가 판단한다.
        if matches!(k, "elif_clause" | "else_if_clause" | "elseif_statement") {
            return true;
        }
        if self.is_switch(x) {
            let arms = self.arms(x);
            // `switch (x) { … }`의 갈래는 몸통 안에 있다.
            if let [one] = arms[..]
                && self.r.shape.is_either(one)
            {
                return true;
            }
            return matches!(self.r.lang.name, "rust" | "scala" | "swift")
                || arms.iter().any(|a| {
                    let t = self.r.text(self.r.shape.all[*a].node).trim_start();
                    ["default", "else", "_ ", "_=", "case _:", "case _ "]
                        .iter()
                        .any(|w| t.starts_with(w))
                });
        }
        let mut walk = n.walk();
        n.children(&mut walk).any(|c| {
            matches!(c.kind(), "else" | "else_clause" | "else_statement")
                || c.kind() == "elsif" && self.covers_all(self.r.shape.of(c))
        })
    }

    /// 이 구문을 돌면 그 뒤로 이어지지 않는가.
    fn exit(&self, x: usize) -> Option<Exit> {
        if let Some(e) = self.r.exits.borrow().get(&x) {
            return *e;
        }
        let shape = self.r.shape;
        let n = shape.all[x].node;
        let k = n.kind();
        let word = || {
            self.r
                .text(n)
                .split(|c: char| !c.is_alphanumeric())
                .next()
                .unwrap_or("")
        };
        let named = |t: &str| match t {
            "return" | "throw" | "raise" | "revert" => Some(Exit::Leave),
            "break" | "continue" | "next" => Some(Exit::Jump),
            _ => None,
        };
        let e = if shape.is_func(x) || shape.is_loop(x) {
            None
        } else if matches!(k, "jump_expression" | "control_transfer_statement")
            || k == "macro_invocation"
        {
            named(word()).or_else(|| {
                (k == "macro_invocation"
                    && matches!(word(), "panic" | "unreachable" | "todo" | "unimplemented"))
                .then_some(Exit::Leave)
            })
        } else if let Some(e) = named(k.split('_').next().unwrap_or(k))
            .filter(|_| n.is_named() && !k.ends_with("_type"))
        {
            Some(e)
        } else if shape.is_either(x) {
            let all: Option<Vec<Exit>> = self.arms(x).into_iter().map(|a| self.exit(a)).collect();
            let least = all
                .and_then(|a| a.into_iter().min())
                .filter(|_| self.covers_all(x));
            // `switch` 안의 `break`는 그 뒤로 간다.
            least.filter(|e| *e == Exit::Leave || !self.is_switch(x))
        } else if shape.is_try(x) {
            None
        } else if k.contains("block")
            || k.contains("statement")
            || k.contains("clause")
            || k.contains("case")
            || k.contains("else")
            || k.contains("then")
            || k.contains("entry")
            || k.contains("arm")
            || k.contains("section")
            || k.contains("body")
            || k.contains("group")
        {
            (0..n.named_child_count())
                .filter_map(|i| n.named_child(i as u32))
                .find_map(|c| self.exit(shape.of(c)))
        } else {
            None
        };
        self.r.exits.borrow_mut().insert(x, e);
        e
    }
}
