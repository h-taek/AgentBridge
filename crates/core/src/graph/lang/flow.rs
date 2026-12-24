//! 값의 흐름: 변수·매개변수·필드·돌려준 값이 어디서 왔는지 이 파일 안에서 아는 데까지 적는다.
//! 다른 파일까지 이어 타입을 알아내는 것은 잇기(`graph::link`)다.

use std::collections::{BTreeMap, HashMap};

use tree_sitter::Node;

use super::{Arg, Expr, Extracted, Field, Recv, Region, Slot, container, last_segment};

/// 이름 하나를 정하는 자리와 거기 적힌 타입·값.
struct Bind<'t> {
    node: Node<'t>,
    ty: Option<Node<'t>>,
    value: Option<Node<'t>>,
}

#[derive(Default)]
pub(super) struct Captured<'t> {
    vars: BTreeMap<usize, Bind<'t>>,
    assigns: BTreeMap<usize, Bind<'t>>,
    params: BTreeMap<usize, Bind<'t>>,
    fields: BTreeMap<usize, Bind<'t>>,
    returns: BTreeMap<usize, Node<'t>>,
    rets: BTreeMap<usize, Node<'t>>,
}

/// 새 변수 범위를 여는 구문.
const FUNCTIONS: &[&str] = &[
    "function_declaration",
    "function_definition",
    "function_item",
    "function_signature_item",
    "function_signature",
    "generator_function_declaration",
    "generator_function",
    "function_expression",
    "function",
    "arrow_function",
    "method_definition",
    "method_declaration",
    "method_signature",
    "abstract_method_signature",
    "method",
    "singleton_method",
    "constructor_declaration",
    "closure_expression",
    "lambda",
    "lambda_expression",
    "lambda_literal",
    "func_literal",
    "do_block",
    "block_argument",
    "anonymous_function",
    "anonymous_function_creation_expression",
    "local_function_statement",
    "init_declaration",
    "protocol_function_declaration",
    "modifier_definition",
    "constructor_definition",
    "method_elem",
];

const CALLS: &[&str] = &[
    "call_expression",
    "call",
    "new_expression",
    "method_invocation",
    "object_creation_expression",
    "instance_expression",
    "invocation_expression",
    "conditional_access_expression",
    "function_call",
    "function_call_expression",
    "member_call_expression",
    "nullsafe_member_call_expression",
    "scoped_call_expression",
    "message_expression",
];

/// 값은 그대로 두고 감싸기만 하는 구문.
const WRAPPERS: &[&str] = &[
    "parenthesized_expression",
    "await_expression",
    "await",
    "try_expression",
    "reference_expression",
    "unary_expression",
    "pointer_expression",
    "non_null_expression",
    "expression",
    "expression_statement",
    "expression_list",
    "argument",
    "value_argument",
    "call_argument",
];

const LITERALS: &[&str] = &[
    "string",
    "number",
    "integer",
    "float",
    "array",
    "list",
    "dictionary",
    "tuple",
    "set",
    "true",
    "false",
    "char",
    "regex",
    "boolean",
    "object",
    "macro_invocation",
    "hash",
    "template_string",
    "slice_expression",
    "table_constructor",
    "encapsed_string",
    "array_creation_expression",
];

impl<'t> Captured<'t> {
    pub(super) fn take(&mut self, captures: impl Iterator<Item = (&'t str, Node<'t>)>) {
        let (mut names, mut ty, mut value) = (Vec::new(), None, None);
        for (cap, n) in captures {
            match cap {
                "var" | "assign" | "param" | "field" => names.push((cap, n)),
                "field.first" => {
                    names.push(("field", n));
                    ty = Some(n);
                }
                "type" => ty = Some(n),
                "value" => value = Some(n),
                "returns" => {
                    self.returns.insert(n.start_byte(), n);
                }
                "ret" => {
                    self.rets.insert(n.start_byte(), n);
                }
                _ => {}
            }
        }
        for (cap, n) in names {
            let to = match cap {
                "var" => &mut self.vars,
                "assign" => &mut self.assigns,
                "param" => &mut self.params,
                _ => &mut self.fields,
            };
            // 타입과 값을 다른 규칙이 하나씩 잡기도 한다.
            let b = to.entry(n.start_byte()).or_insert(Bind {
                node: n,
                ty: None,
                value: None,
            });
            b.ty = b.ty.or(ty);
            b.value = b.value.or(value);
        }
    }

    pub(super) fn resolve(
        self,
        src: &[u8],
        areas: &[Region<'t>],
        calls: &[(Node<'t>, Option<Recv<'t>>)],
        out: &mut Extracted,
    ) {
        let mut r = Resolver {
            src,
            scopes: HashMap::new(),
            by_node: HashMap::new(),
        };
        for (i, (n, _)) in calls.iter().enumerate() {
            if let Some(c) = call_node(*n) {
                r.by_node.entry(c.id()).or_insert(i);
            }
        }

        // 1. 변수 자리를 모두 만든다. 값은 다음에 채운다(값이 뒤에 나온 변수를 가리킬 수 있다).
        let mut pending: Vec<(usize, Option<Node>)> = Vec::new();
        let mut fields: Vec<(String, Bind)> = Vec::new();
        let owner_def = |f: Node<'t>| {
            areas.iter().find(|a| {
                a.def.is_some()
                    && !a.holds_methods
                    && function_in(a.node).is_some_and(|n| n.id() == f.id())
            })
        };
        let mut binds: Vec<(char, Bind)> = Vec::new();
        binds.extend(self.params.into_values().map(|b| ('p', b)));
        binds.extend(self.vars.into_values().map(|b| ('v', b)));
        binds.extend(self.assigns.into_values().map(|b| ('a', b)));
        binds.sort_by_key(|(_, b)| b.node.start_byte());
        for (how, b) in binds {
            let name = r.text(b.node).trim().to_owned();
            // Python은 `self`를 매개변수로 적는다. 변수가 아니라 자기 자신이다.
            if how == 'p' && matches!(name.as_str(), "self" | "cls") {
                continue;
            }
            let within = container(areas, b.node);
            let ty = b.ty.and_then(|t| type_name(r.text(t), within.as_deref()));
            let scope = scope_of(b.node);
            if how != 'p' && scope.is_none() {
                // 타입 몸통이나 파일 맨 바깥의 변수는 어디서나 보인다.
                fields.push((within.unwrap_or_default(), b));
                continue;
            }
            let at = b.node.start_byte();
            let known = (how == 'a').then(|| r.lookup(b.node, &name)).flatten();
            let slot = known.unwrap_or_else(|| {
                let i = out.slots.len();
                out.slots.push(Slot {
                    name: name.clone(),
                    ty: None,
                    values: Vec::new(),
                    within,
                });
                let key = scope.map_or(0, |s| s.id());
                r.scopes.entry(key).or_default().push((name.clone(), at, i));
                i
            });
            let s = &mut out.slots[slot];
            s.ty = s.ty.take().or(ty);
            pending.push((slot, b.value));
            if how == 'p'
                && let Some(d) = scope.and_then(owner_def).and_then(|a| a.def)
            {
                out.defs[d].params.push(slot);
            }
        }

        // 2. 값을 채운다.
        for (slot, value) in pending {
            match value.map(|v| r.expr(v)) {
                Some(None) => {}
                Some(Some(v)) => out.slots[slot].values.push(v),
                None if out.slots[slot].ty.is_none() && !is_param(out, slot) => {
                    out.slots[slot].values.push(Expr::Unknown);
                }
                None => {}
            }
        }
        fields.extend(
            self.fields
                .into_values()
                .map(|b| (container(areas, b.node).unwrap_or_default(), b)),
        );
        for (container, b) in fields {
            let ty = b.ty.and_then(|t| type_name(r.text(t), Some(&container)));
            let value = b.value.and_then(|v| r.expr(v)).unwrap_or(Expr::Unknown);
            // 튜플 구조체의 칸은 이름이 없고 타입이 그 자리에 있다.
            let first = b.ty.is_some_and(|t| t.id() == b.node.id());
            let name = if first {
                "0".to_owned()
            } else {
                last_segment(r.text(b.node))
                    .trim_start_matches('$')
                    .to_owned()
            };
            out.fields.push(Field {
                container,
                name,
                ty,
                value,
            });
        }
        for n in self.returns.into_values() {
            if let Some(d) = scope_of(n).and_then(owner_def).and_then(|a| a.def) {
                let within = container(areas, n);
                let ty = type_name(r.text(n), within.as_deref());
                out.defs[d].returns = out.defs[d].returns.take().or(ty);
            }
        }
        for n in self.rets.into_values() {
            if let Some(d) = scope_of(n).and_then(owner_def).and_then(|a| a.def)
                && let Some(v) = r.expr(n)
                && !out.defs[d].ret.contains(&v)
            {
                out.defs[d].ret.push(v);
            }
        }
        for (i, (n, recv)) in calls.iter().enumerate() {
            let name = out.refs[i].name.as_str();
            let local = recv.is_none() && r.lookup(*n, name).is_some();
            out.refs[i].local = local && !out.defs.iter().any(|d| d.name == name);
            out.refs[i].recv = recv.map(|v| match v {
                Recv::SelfRef => Expr::Path("self".into()),
                Recv::Node(v) => match r.expr(v).unwrap_or(Expr::Unknown) {
                    // `tempfile::f()`의 앞은 변수가 아니라 모듈·크레이트·타입이다.
                    Expr::Path(p)
                        if p != "self"
                            && p != "super"
                            && v.parent().is_some_and(|x| {
                                matches!(x.kind(), "scoped_identifier" | "qualified_identifier")
                            }) =>
                    {
                        Expr::Path(format!("{p}::"))
                    }
                    e => e,
                },
                Recv::Token(sep) => r.token(sep),
            });
            if let Some(c) = call_node(*n).filter(|c| r.by_node.get(&c.id()) == Some(&i)) {
                out.refs[i].args = r.args(c);
            }
        }
    }
}

fn is_param(out: &Extracted, slot: usize) -> bool {
    out.defs.iter().any(|d| d.params.contains(&slot))
}

struct Resolver<'s> {
    src: &'s [u8],
    /// 범위(함수 구문의 id) → (이름, 선언 자리, 변수 순번). 자리 순서다.
    scopes: HashMap<usize, Vec<(String, usize, usize)>>,
    /// 호출 구문의 id → 호출 순번.
    by_node: HashMap<usize, usize>,
}

impl<'s> Resolver<'s> {
    fn text(&self, n: Node) -> &'s str {
        n.utf8_text(self.src).unwrap_or_default()
    }

    /// 이 자리에서 보이는 변수. 안쪽 범위부터, 이 자리보다 앞의 마지막 선언을 고른다.
    fn lookup(&self, at: Node, name: &str) -> Option<usize> {
        let mut scope = scope_of(at);
        while let Some(s) = scope {
            if let Some(all) = self.scopes.get(&s.id()) {
                let mut same = all.iter().filter(|(n, ..)| n == name);
                let before = same.clone().rfind(|(_, p, _)| *p <= at.start_byte());
                if let Some((.., i)) = before.or_else(|| same.next()) {
                    return Some(*i);
                }
            }
            scope = scope_of(s);
        }
        None
    }

    /// `null`이면 `None`(다른 값이 정한다).
    fn expr(&self, n: Node) -> Option<Expr> {
        let kind = n.kind();
        if matches!(
            kind,
            "null" | "none" | "nil" | "null_literal" | "undefined" | "null_pointer"
        ) {
            return None;
        }
        if let Some(i) = self.by_node.get(&n.id()) {
            return Some(Expr::Call(*i));
        }
        if WRAPPERS.contains(&kind) {
            let inner = (0..n.named_child_count())
                .filter_map(|i| n.named_child(i as u32))
                .find(|c| !c.kind().contains("comment") && c.kind() != "mutable_specifier");
            return inner.map_or(Some(Expr::Unknown), |c| self.expr(c));
        }
        if kind == "as_expression" || kind == "type_cast_expression" || kind == "cast_expression" {
            let ty = n.child_by_field_name("type").or_else(|| n.named_child(1));
            let ty = ty.and_then(|t| type_name(self.text(t), None));
            return Some(ty.map_or(Expr::Unknown, Expr::Type));
        }
        if let Some(t) = match kind {
            "struct_expression" => n.child_by_field_name("name"),
            "composite_literal" => n.child_by_field_name("type"),
            _ => None,
        } {
            return Some(type_name(self.text(t), None).map_or(Expr::Unknown, Expr::Type));
        }
        if LITERALS.contains(&kind) || kind.ends_with("_literal") || kind.ends_with("comprehension")
        {
            return Some(Expr::Builtin);
        }
        Some(self.path(n, &normalize(self.text(n))))
    }

    fn path(&self, at: Node, s: &str) -> Expr {
        if s.is_empty() || s == "null" || s == "nil" {
            return Expr::Unknown;
        }
        let first = s.split('.').next().unwrap_or(s);
        match self.lookup(at, first) {
            Some(i) => Expr::Slot(i, s[first.len()..].trim_start_matches('.').to_owned()),
            None => Expr::Path(s.to_owned()),
        }
    }

    /// Rust 매크로 인자 안의 이름 앞. `.`이나 `::`에서 거슬러 읽는다.
    fn token(&self, sep: Node) -> Expr {
        let link = sep.kind();
        let mut parts = Vec::new();
        let mut at = Some(sep);
        while let Some(s) = at.filter(|s| s.kind() == link) {
            match s.prev_sibling() {
                Some(p) if matches!(p.kind(), "identifier" | "self" | "crate" | "super") => {
                    parts.push(self.text(p));
                    at = p.prev_sibling();
                }
                _ => return Expr::Unknown,
            }
        }
        parts.reverse();
        self.path(sep, &normalize(&parts.join(link)))
    }

    fn args(&self, call: Node) -> Vec<Arg> {
        let children = |n: Node<'_>| -> Vec<usize> { (0..n.named_child_count()).collect() };
        let list = call.child_by_field_name("arguments").or_else(|| {
            children(call)
                .into_iter()
                .filter_map(|i| call.named_child(i as u32))
                .find(|c| {
                    matches!(
                        c.kind(),
                        "arguments" | "argument_list" | "value_arguments" | "call_suffix"
                    )
                })
        });
        let list = match list {
            Some(l) if l.kind() == "call_suffix" => l.named_child(0).unwrap_or(l),
            Some(l) => l,
            None => call,
        };
        let direct = list.id() == call.id();
        let mut out = Vec::new();
        for i in children(list) {
            let Some(c) = list.named_child(i as u32) else {
                continue;
            };
            let kind = c.kind();
            if kind.contains("comment") || kind == "comma" {
                continue;
            }
            // 인자 묶음이 따로 없는 언어: Solidity는 `call_argument`, Objective-C는 콜론 뒤의 값이다.
            if direct {
                let skip = match call.kind() {
                    "message_expression" => {
                        let field = list
                            .children(&mut list.walk())
                            .position(|x| x.id() == c.id());
                        field
                            .and_then(|f| list.field_name_for_child(f as u32))
                            .is_some()
                    }
                    _ => kind != "call_argument",
                };
                if skip {
                    continue;
                }
            }
            let named = matches!(
                kind,
                "keyword_argument" | "named_argument" | "argument" | "value_argument" | "pair"
            );
            let last = c.named_child((c.named_child_count().max(1) - 1) as u32);
            let (name, value) = if named && c.named_child_count() > 1 {
                let name = c.child_by_field_name("name").or_else(|| c.named_child(0));
                let name = name.map(|n| self.text(n).trim_end_matches(':').trim().to_owned());
                (name, c.child_by_field_name("value").or(last).unwrap_or(c))
            } else {
                (None, c)
            };
            out.push(Arg {
                name,
                value: self.expr(value).unwrap_or(Expr::Unknown),
            });
        }
        out
    }
}

/// 감싼 함수 구문. 자기 자신은 빼고 찾는다.
fn scope_of(n: Node) -> Option<Node> {
    let mut at = n.parent();
    while let Some(p) = at {
        if FUNCTIONS.contains(&p.kind()) && !signature_only(p) {
            return Some(p);
        }
        at = p.parent();
    }
    None
}

/// Dart는 서명 구문이 함수 구문 안에 따로 있다. 바깥 것을 범위로 본다.
fn signature_only(n: Node) -> bool {
    matches!(n.kind(), "function_signature" | "method_signature")
        && n.parent().is_some_and(|p| FUNCTIONS.contains(&p.kind()))
}

/// 정의 구문이 품은 함수 구문(`const f = () => …`의 화살표 함수).
fn function_in(n: Node) -> Option<Node> {
    if FUNCTIONS.contains(&n.kind()) {
        return Some(n);
    }
    ["value", "right", "rhs"]
        .iter()
        .find_map(|f| n.child_by_field_name(f))
        .or_else(|| n.named_child((n.named_child_count().max(1) - 1) as u32))
        .and_then(|c| {
            if FUNCTIONS.contains(&c.kind()) {
                Some(c)
            } else {
                c.named_child(0).filter(|c| FUNCTIONS.contains(&c.kind()))
            }
        })
}

/// 부른 이름에서 그 호출 구문으로 올라간다.
fn call_node(name: Node) -> Option<Node> {
    let mut at = name;
    for _ in 0..5 {
        at = at.parent()?;
        if CALLS.contains(&at.kind()) {
            return Some(at);
        }
    }
    None
}

/// 이름과 경로만 남긴다. 자기 자신은 `self`로, 이음표는 `.`으로 맞춘다(Rust의 `::`는 경로라 둔다). 그 밖의 식은 빈 글자다.
fn normalize(s: &str) -> String {
    let s: String = s
        .trim()
        .replace("->", ".")
        .replace("?.", ".")
        .replace("!.", ".");
    let s = s.trim_start_matches(['&', '*']);
    let s = match s.strip_prefix('@') {
        Some(ivar) => format!("self.{}", ivar.trim_start_matches('@')),
        None => s.to_owned(),
    };
    let first = s.split(['.', ':']).next().unwrap_or("");
    let s = match first {
        "this" | "$this" | "Self" | "cls" | "static" => {
            format!("self{}", &s[first.len()..])
        }
        "base" | "parent" if s == first => "super".to_owned(),
        _ => s,
    };
    let ok = s.len() <= 200
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ':' | '\\'))
        && !s.starts_with(|c: char| c.is_ascii_digit());
    if ok { s } else { String::new() }
}

/// 안에 든 것과 같은 것으로 보는 타입: 가리키기만 하거나, 풀면 안의 것이 나온다.
const TRANSPARENT: &[&str] = &[
    "Arc",
    "Rc",
    "Box",
    "Option",
    "Result",
    "Cow",
    "MutexGuard",
    "RefMut",
    "Ref",
    "Pin",
    "Weak",
    "OnceLock",
    "Mutex",
    "RwLock",
    "RefCell",
    "State",
    "Optional",
    "Promise",
    "Awaitable",
    "Coroutine",
    "Annotated",
    "Final",
    "ClassVar",
    "Readonly",
    "Partial",
    "Future",
    "FutureOr",
    "Task",
    "ValueTask",
    "Nullable",
    "Lazy",
    "unique_ptr",
    "shared_ptr",
    "weak_ptr",
    "Accessor",
];

/// 타입 글자에서 이름 하나를 고른다. 목록·튜플처럼 언어의 타입이면 빈 글자, 정할 수 없으면 `None`.
pub(super) fn type_name(s: &str, within: Option<&str>) -> Option<String> {
    let mut s = s
        .trim()
        .trim_start_matches("->")
        .trim_start_matches(':')
        .trim();
    s = s.trim_matches(['"', '\'']).trim();
    loop {
        let before = s;
        s = s.trim_start_matches(['&', '*', '?', '(']).trim_start();
        if s.starts_with('\'') {
            s = s.split_once(' ').map_or("", |(_, r)| r);
        }
        for w in [
            "mut ",
            "const ",
            "dyn ",
            "impl ",
            "some ",
            "any ",
            "struct ",
            "enum ",
            "class ",
            "final ",
            "readonly ",
        ] {
            s = s.strip_prefix(w).unwrap_or(s).trim_start();
        }
        s = s.trim_end_matches(['?', '!', '*', '&', ')', ' ']);
        if s == before {
            break;
        }
    }
    if s.starts_with(['[', '{']) || s.ends_with(']') && !s.contains('[') || s.ends_with("[]") {
        return Some(String::new());
    }
    // `A | null`은 A다. 둘 이상이면 정할 수 없다.
    let parts: Vec<&str> = split_top(s, '|')
        .into_iter()
        .filter(|p| !matches!(*p, "null" | "undefined" | "None" | "nil" | "false"))
        .collect();
    if parts.len() != 1 {
        return None;
    }
    // Go의 `(*Log, error)`, Rust의 `Foo + Send`는 앞의 것이다.
    let s = split_top(split_top(parts[0], ',')[0], '+')[0];
    let (name, inner) = match s.find(['<', '[']) {
        Some(i) => (&s[..i], Some(s[i + 1..].trim_end_matches(['>', ']']))),
        None => (s, None),
    };
    // 어디 것인지 적혀 있으면(`log.Log`) 그대로 둔다.
    let full = name.trim().trim_start_matches('\\');
    let name = last_segment(name);
    match (name.as_str(), inner) {
        ("var" | "auto" | "let" | "val" | "", _) => None,
        ("Self" | "self" | "static" | "this", _) => within.map(str::to_owned),
        (n, Some(inner)) if TRANSPARENT.contains(&n) => split_top(inner, ',')
            .into_iter()
            .find(|p| !p.starts_with('\''))
            .and_then(|p| type_name(p, within)),
        _ if full
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ':' | '\\')) =>
        {
            Some(full.to_owned())
        }
        _ => Some(name),
    }
}

/// 괄호 밖의 `sep`으로만 나눈다.
fn split_top(s: &str, sep: char) -> Vec<&str> {
    let (mut depth, mut start, mut out) = (0i32, 0, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' | ')' | ']' | '}' => depth -= 1,
            _ if c == sep && depth <= 0 => {
                out.push(s[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}
