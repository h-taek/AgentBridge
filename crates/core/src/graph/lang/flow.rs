//! 값의 흐름: 변수·매개변수·필드·돌려준 값이 어디서 왔는지 이 파일 안에서 아는 데까지 적는다.
//! 다른 파일까지 이어 타입을 알아내는 것은 잇기(`graph::link`)다.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use tree_sitter::Node;

#[path = "live.rs"]
mod live;

use super::shape::{NONE, Shape};
use super::{Arg, Expr, Extracted, Field, Lang, Lit, Own, Recv, Region, Slot, last_segment};

#[derive(Clone, Copy)]
enum Value<'t> {
    Is(Node<'t>),
    Inner(Node<'t>),
    Item(Node<'t>),
    /// 여럿을 한 번에 돌려준 것의 몇째 것.
    Part(Node<'t>, usize),
    /// 무엇이 드는지 모른다(여럿을 한 번에 풀어 받은 것).
    Unknown,
}

/// 이름 하나를 정하는 자리와 거기 적힌 타입·값.
struct Bind<'t> {
    node: Node<'t>,
    /// `x.f = v`의 x. 타입이 아닌 객체에 붙인 필드다.
    of: Option<Node<'t>>,
    ty: Option<Node<'t>>,
    value: Option<Value<'t>>,
}

#[derive(Default)]
pub(super) struct Captured<'t> {
    /// 바깥 것임을 적은 이름(`global x`).
    outer: Vec<Node<'t>>,
    vars: BTreeMap<usize, Bind<'t>>,
    assigns: BTreeMap<usize, Bind<'t>>,
    params: BTreeMap<usize, Bind<'t>>,
    fields: BTreeMap<usize, Bind<'t>>,
    returns: BTreeMap<usize, Node<'t>>,
    rets: BTreeMap<usize, Node<'t>>,
    labels: BTreeMap<usize, Node<'t>>,
    optional: BTreeMap<usize, Node<'t>>,
    variadic: BTreeMap<usize, Node<'t>>,
    exports: Vec<(Option<Node<'t>>, Node<'t>, bool)>,
    /// 함수 안에 적은 import: (구문, `Extracted::imports`의 자리).
    pub(super) imported: Vec<(Node<'t>, Range<usize>)>,
}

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
    "cascade_call_expression",
    "const_object_expression",
    "constructor_expression",
];

/// 값은 그대로 두고 감싸기만 하는 구문.
const WRAPPERS: &[&str] = &[
    "parenthesized_expression",
    "reference_expression",
    "pointer_expression",
    "non_null_expression",
    "postfix_unary_expression",
    "null_assertion_expression",
    "postfix_expression",
    "expression",
    "expression_statement",
    "expression_list",
    "argument",
    "value_argument",
    "call_argument",
    "satisfies_expression",
    // Dart의 `x..f()..g()`는 x다.
    "cascade",
];

/// 감싼 것을 푸는 구문.
const UNWRAPS: &[&str] = &["await_expression", "await", "try_expression"];

const INDEXES: &[&str] = &[
    "subscript_expression",
    "subscript",
    "index_expression",
    "element_access_expression",
    "array_access",
    "bracket_index_expression",
    "element_reference",
    "indexing_expression",
    "array_index_expression",
];

/// `x.y`
const FIELDS: &[&str] = &[
    "member_expression",
    "selector_expression",
    "field_expression",
    "member_access_expression",
    "attribute",
    "navigation_expression",
    "field_access",
    "dot_index_expression",
    "null_aware_member_expression",
];

fn literal(kind: &str) -> Option<Lit> {
    let has = |all: &[&str]| all.iter().any(|w| kind.contains(w));
    Some(match kind {
        "string" | "template_string" | "encapsed_string" | "heredoc" | "concatenated_string" => {
            Lit::Str
        }
        "number" | "integer" | "float" | "decimal" | "complex" => Lit::Num,
        "true" | "false" | "boolean" | "not_operator" | "comparison_operator" => Lit::Bool,
        "array"
        | "list"
        | "dictionary"
        | "tuple"
        | "set"
        | "char"
        | "regex"
        | "object"
        | "macro_invocation"
        | "hash"
        | "slice_expression"
        | "table_constructor"
        | "array_creation_expression"
        | "binary_expression"
        | "binary_operator"
        | "unary_expression"
        | "unary_operator"
        | "prefix_expression" => Lit::Other,
        "arrow_function"
        | "function_expression"
        | "lambda"
        | "lambda_expression"
        | "closure_expression"
        | "lambda_literal"
        | "func_literal"
        | "anonymous_function"
        | "annotated_lambda" => Lit::Fn,
        _ if kind.ends_with("comprehension") => Lit::Other,
        _ if kind.contains("literal") && has(&["string", "text"]) => Lit::Str,
        _ if kind.contains("literal")
            && has(&[
                "integer", "float", "number", "decimal", "real", "hex", "octal", "binary",
            ]) =>
        {
            Lit::Num
        }
        _ if kind.ends_with("boolean_literal") => Lit::Bool,
        _ if kind.ends_with("_literal") => Lit::Other,
        _ => return None,
    })
}

/// 변수가 블록 단위로 보이는 언어인가. 아니면 함수 단위다.
fn block_scoped(lang: &Lang) -> bool {
    !matches!(lang.name, "python" | "php" | "ruby" | "r")
}

impl<'t> Captured<'t> {
    pub(super) fn take(&mut self, captures: impl Iterator<Item = (&'t str, Node<'t>)>) {
        let (mut names, mut ty, mut value) = (Vec::new(), None, None);
        let (mut lists, mut export, mut of) = (None, None, None);
        for (cap, n) in captures {
            match cap {
                "field.of" => of = Some(n),
                "var" | "assign" | "param" | "field" => names.push((cap, n)),
                "param.unnamed" => names.push(("param", n)),
                "outer" => self.outer.push(n),
                "field.first" => {
                    names.push(("field", n));
                    ty = Some(n);
                }
                "type" => ty = Some(n),
                "value" => value = Some(Value::Is(n)),
                "value.inner" => value = Some(Value::Inner(n)),
                "value.item" => value = Some(Value::Item(n)),
                "value.unknown" => value = Some(Value::Unknown),
                "vars" | "assigns" => lists = Some((cap, n)),
                "values" => {
                    if let Some((cap, l)) = lists {
                        self.pairs(cap, l, n);
                    }
                }
                "label" => {
                    self.labels.insert(n.start_byte(), n);
                }
                "optional" => {
                    self.optional.insert(n.start_byte(), n);
                }
                "variadic" => {
                    self.variadic.insert(n.start_byte(), n);
                }
                "returns" => {
                    self.returns.insert(n.start_byte(), n);
                }
                "ret" => {
                    self.rets.insert(n.start_byte(), n);
                }
                "export" => self.exports.push((None, n, false)),
                "export.all" => self.exports.push((None, n, true)),
                "export.name" => export = Some(n),
                _ => {}
            }
        }
        if let (Some(name), Some(Value::Is(v))) = (export, value) {
            self.exports.push((Some(name), v, false));
        }
        for (cap, n) in names {
            self.add(cap, n, ty, value);
            if let Some(b) = self
                .fields
                .get_mut(&n.start_byte())
                .filter(|_| cap == "field")
            {
                b.of = b.of.or(of);
            }
        }
    }

    fn add(&mut self, cap: &str, n: Node<'t>, ty: Option<Node<'t>>, value: Option<Value<'t>>) {
        let to = match cap {
            "var" | "vars" => &mut self.vars,
            "assign" | "assigns" => &mut self.assigns,
            "param" => &mut self.params,
            _ => &mut self.fields,
        };
        // 타입과 값을 다른 규칙이 하나씩 잡기도 한다.
        let b = to.entry(n.start_byte()).or_insert(Bind {
            node: n,
            of: None,
            ty: None,
            value: None,
        });
        b.ty = b.ty.or(ty);
        b.value = b.value.or(value);
    }

    /// `a, b = x, y`. 오른쪽이 하나면(여럿을 돌려주는 호출) 첫 이름만 그 값으로 본다.
    fn pairs(&mut self, cap: &str, names: Node<'t>, values: Node<'t>) {
        let list = |n: Node<'t>| -> Vec<Node<'t>> {
            (0..n.named_child_count())
                .filter_map(|i| n.named_child(i as u32))
                .filter(|c| !c.kind().contains("comment"))
                .collect()
        };
        let parts = names.kind() == "tuple_pattern";
        let many = matches!(
            values.kind(),
            "expression_list"
                | "tuple"
                | "tuple_expression"
                | "right_assignment_list"
                | "array"
                | "list"
        );
        let (names, values) = (list(names), if many { list(values) } else { vec![values] });
        for (i, n) in names.iter().enumerate() {
            if !n.kind().contains("identifier") {
                continue;
            }
            let v = match values.get(i) {
                _ if parts && values.len() == 1 => Value::Part(values[0], i),
                Some(v) if values.len() == names.len() || i == 0 && v.kind().contains("call") => {
                    Value::Is(*v)
                }
                _ => Value::Unknown,
            };
            self.add(cap, *n, None, Some(v));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve(
        self,
        lang: &Lang,
        src: &[u8],
        shape: &Shape<'t>,
        areas: &[Region<'t>],
        by_name: &HashMap<usize, usize>,
        calls: &[(Node<'t>, Option<Recv<'t>>)],
        out: &mut Extracted,
    ) {
        let mut r = Resolver {
            lang,
            src,
            shape,
            areas,
            scopes: HashMap::new(),
            by_node: HashMap::new(),
            by_name: calls
                .iter()
                .enumerate()
                .map(|(i, (n, _))| (n.id(), i))
                .collect(),
            defs: HashMap::new(),
            required: HashMap::new(),
            nested_types: Vec::new(),
            vars: Vec::new(),
            sets: Vec::new(),
            versions: HashMap::new(),
            exits: RefCell::default(),
            nest: 0,
            outer: HashSet::new(),
        };
        for (i, (n, _)) in calls.iter().enumerate() {
            if let Some(c) = call_node(shape, *n) {
                r.by_node.entry(c.id()).or_insert(i);
            }
        }
        // import가 바로 들여온 이름(`const { a } = require('m')`)은 따로 선언한 변수가 아니다.
        let brought: HashSet<(usize, &str)> = out
            .imports
            .iter()
            .filter_map(|i| Some((i.line, i.local.as_deref()?)))
            .collect();
        for n in &self.outer {
            r.outer.insert((shape.info(*n).func, r.text(*n).to_owned()));
        }
        // 같은 함수나 그것을 감싼 함수에서 선언한 이름만 본다.
        let mut declared_in: HashSet<(usize, String)> = HashSet::new();
        for b in self.vars.values().chain(self.params.values()) {
            if !brought.contains(&(b.node.start_position().row + 1, r.text(b.node))) {
                declared_in.insert((shape.info(b.node).func, r.text(b.node).to_owned()));
            }
        }
        let declared: HashSet<String> = self
            .vars
            .values()
            .chain(self.params.values())
            .filter(|b| !brought.contains(&(b.node.start_position().row + 1, r.text(b.node))))
            .map(|b| r.text(b.node).to_owned())
            .collect();
        // `let f = () => {}; f = g`의 f는 정의가 아니라 값이 바뀌는 변수다.
        let changed: HashSet<&str> = self.assigns.values().map(|b| r.text(b.node)).collect();
        let mut variable: HashSet<usize> = HashSet::new();
        for a in areas {
            if let Some(d) = a.def.filter(|_| !a.holds)
                && let Some(f) = function_in(shape, a.node)
            {
                r.defs.insert(shape.of(f), d);
            }
            if let Some(d) = a.def.filter(|d| out.defs[*d].nested) {
                let def = &out.defs[d];
                if def.kind.holds_methods() {
                    r.nested_types.push(def.name.clone());
                }
                // 먼저 선언한 변수에 나중에 넣은 함수(`let f; f = function () {}`)는 그 변수의 값이다.
                let filled = matches!(
                    a.node.kind(),
                    "assignment_expression" | "assignment_statement"
                ) || lang.name == "lua"
                    && a.node.kind() == "function_declaration"
                    && a.node.child(0).is_none_or(|c| c.kind() != "local");
                if filled && declared.contains(def.name.as_str()) {
                    continue;
                }
                if a.node.kind() == "variable_declarator" && changed.contains(def.name.as_str()) {
                    variable.extend(a.node.child_by_field_name("name").map(|n| n.id()));
                    continue;
                }
                if def.kind != super::DefKind::Method {
                    let scope = r.scope_for(a.node, block_scoped(lang));
                    // Lua의 `local function`은 적은 뒤부터 보인다.
                    let from = if lang.name == "lua" {
                        a.node.start_byte()
                    } else {
                        0
                    };
                    r.declare(scope, &def.name, from, Sym::Def(d));
                }
            }
        }
        for (n, range) in &self.imported {
            let scope = r.scope_for(*n, block_scoped(lang));
            for i in range.clone() {
                if let Some(local) = &out.imports[i].local {
                    // `let m; … m = require('m')`는 그 변수의 값이다.
                    if range.len() == 1
                        && let Some(c) = call_node(shape, *n)
                    {
                        r.required.insert(c.id(), i);
                    }
                    let mut func = shape.info(*n).func;
                    let taken = loop {
                        if declared_in.contains(&(func, local.clone())) {
                            break true;
                        }
                        if func == NONE || lang.name == "python" {
                            break false;
                        }
                        func = shape.all[func].func;
                    };
                    if !taken {
                        r.declare(scope, local, 0, Sym::Import(i));
                    }
                }
            }
        }
        let imported = |name: &str, line: usize| {
            out.imports
                .iter()
                .any(|i| i.line == line && i.local.as_deref() == Some(name))
        };

        // 1. 변수 자리와 대입을 모두 적는다. 값은 다음에 채운다(값이 뒤에 나온 변수를 가리킬 수 있다).
        let mut fields: Vec<(usize, Bind)> = Vec::new();
        let mut tops: Vec<usize> = Vec::new();
        let mut binds: Vec<(char, Bind)> = Vec::new();
        binds.extend(self.params.into_values().map(|b| ('p', b)));
        binds.extend(self.vars.into_values().map(|b| ('v', b)));
        binds.extend(self.assigns.into_values().map(|b| ('a', b)));
        // Lua의 `local f`를 먼저 적고 `function f() end`로 채우는 것도 대입이다.
        for a in areas.iter().filter(|a| {
            lang.name == "lua"
                && a.node.kind() == "function_declaration"
                && a.node.child(0).is_none_or(|c| c.kind() != "local")
        }) {
            if let Some(name) = a
                .node
                .child_by_field_name("name")
                .filter(|n| n.kind() == "identifier")
            {
                binds.push((
                    'a',
                    Bind {
                        node: name,
                        of: None,
                        ty: None,
                        value: Some(Value::Is(a.node)),
                    },
                ));
            }
        }
        binds.sort_by_key(|(_, b)| b.node.start_byte());
        let mut last_param = NONE;
        for (how, b) in binds {
            let unnamed = b.node.kind() == "parameter_declaration";
            let name = if unnamed {
                String::new()
            } else {
                r.text(b.node).trim().to_owned()
            };
            let info = shape.info(b.node);
            // 몸통 없는 선언(`Status(Code code);`)의 매개변수는 쓰이는 곳이 없다.
            if how == 'p' && info.func == NONE {
                continue;
            }
            let place = areas.get(info.region).map_or(0, |a| a.inside);
            let func = info.func;
            // 매개변수가 정의에 바로 딸린 것인가. 함수 타입이나 안쪽 함수의 것이면 아니다.
            let owner = r.defs.get(&func).copied().filter(|_| how == 'p');
            // Python은 `self`를 매개변수로 적는다. 변수가 아니라 자기 자신이다.
            if how == 'p'
                && matches!(lang.name, "python" | "lua")
                && matches!(name.as_str(), "self" | "cls")
            {
                if let Some(d) = owner {
                    out.defs[d].takes_self = true;
                }
                continue;
            }
            // `const f = () => …`는 정의로 이미 잡혔다. import로 들여온 이름도 변수가 아니다.
            let filled = how == 'a' && matches!(r.lookup(b.node, &name), Some(Sym::Var(_)));
            if by_name.contains_key(&b.node.id()) && !filled && !variable.contains(&b.node.id())
                || how != 'p' && !filled && imported(&name, b.node.start_position().row + 1)
            {
                continue;
            }
            // 타입 몸통에 바로 적은 변수는 필드다.
            let in_type = areas.get(info.region).is_some_and(|a| {
                a.holds
                    && (func == NONE
                        || shape.holds(func, a.node.start_byte()) && shape.of(a.node) > func)
            });
            if how != 'p' && in_type {
                fields.push((place, b));
                continue;
            }
            let ty = b.ty.and_then(|t| r.ty(t));
            let known = (how == 'a').then(|| r.lookup(b.node, &name)).flatten();
            // 함수 안에서 대입한 이름은 그 함수의 것인 언어가 있다.
            let known = known.filter(|s| match s {
                Sym::Var(v) if r.vars[*v].func != func => match lang.name {
                    "python" => r.outer.contains(&(func, name.clone())),
                    "r" => shape.parent(b.node).is_some_and(|p| {
                        p.child_by_field_name("operator")
                            .is_some_and(|o| o.kind() == "<<-")
                    }),
                    _ => true,
                },
                _ => true,
            });
            let var = match known {
                Some(Sym::Var(v)) => v,
                _ => {
                    let v = r.vars.len();
                    r.vars.push(Var {
                        slot: out.slots.len(),
                        func,
                        name: name.clone(),
                        sets: Vec::new(),
                        param: how == 'p',
                    });
                    out.slots.push(Slot {
                        name: name.clone(),
                        ty: None,
                        values: Vec::new(),
                        param: (how == 'p').then_some(out.slots.len()),
                        place,
                        pointer: shape.parent(b.node).is_some_and(|p| {
                            matches!(p.kind(), "pointer_declarator" | "array_declarator")
                        }) || b.node.kind() == "parameter_declaration"
                            && r.text(b.node).contains(['*', '[']),
                    });
                    let scope = match how {
                        'p' => func,
                        'v' => {
                            r.scope_for(b.node, block_scoped(lang) && !function_wide(shape, b.node))
                        }
                        _ => r.scope_for(
                            b.node,
                            lang.name == "lua"
                                && shape
                                    .parent(b.node)
                                    .and_then(|p| shape.parent(p))
                                    .and_then(|p| shape.parent(p))
                                    .is_some_and(|p| p.kind() == "variable_declaration"),
                        ),
                    };
                    // `let x = x.f()`의 뒤쪽 x는 앞서 선언한 것이다.
                    let from = match b.value {
                        Some(Value::Is(n) | Value::Inner(n) | Value::Part(n, _))
                            if how == 'v' && block_scoped(lang) =>
                        {
                            n.end_byte()
                        }
                        _ => b.node.start_byte(),
                    };
                    r.declare(scope, &name, from, Sym::Var(v));
                    if func == NONE && scope == NONE {
                        tops.push(v);
                    }
                    v
                }
            };
            let slot = r.vars[var].slot;
            out.slots[slot].ty = out.slots[slot].ty.take().or(ty);
            if how != 'p' || b.value.is_some() {
                let end = b.value.map_or(b.node.end_byte(), |v| match v {
                    Value::Is(n) | Value::Inner(n) | Value::Item(n) | Value::Part(n, _) => {
                        n.end_byte().max(b.node.end_byte())
                    }
                    Value::Unknown => b.node.end_byte(),
                });
                let i = r.sets.len();
                r.sets.push(Set {
                    end,
                    node: shape.of(b.node),
                    value: b.value,
                    typed: b.ty.is_some()
                        || how == 'v'
                            && b.value.is_none()
                            && matches!(
                                lang.name,
                                "lua" | "rust" | "javascript" | "typescript" | "tsx"
                            ),
                });
                r.vars[var].sets.push(i);
            }
            // Kotlin의 `x.use { y -> … }`에서 y는 x다.
            if how == 'p'
                && owner.is_none()
                && let Some(x) = r.scoped(func, &["let", "also", "use"])
            {
                r.vars[var].sets.push(r.sets.len());
                r.sets.push(Set {
                    end: b.node.end_byte(),
                    node: shape.of(b.node),
                    value: Some(Value::Is(x)),
                    typed: false,
                });
            }
            if let Some(d) = owner {
                out.defs[d].params.push(slot);
                out.defs[d].sign.push(r.written(b.node));
                last_param = d;
            }
        }
        let _ = last_param;
        for (at, n) in self.labels {
            // 이름표는 바로 뒤의 매개변수에 붙는다.
            if let Some(d) = r
                .defs
                .get(&shape.of(n))
                .or_else(|| r.defs.get(&shape.info(n).func))
            {
                let _ = at;
                out.defs[*d].labels.push(r.text(n).to_owned());
            }
        }
        for (at, n) in self.variadic {
            if let Some(d) = r.defs.get(&shape.info(n).func) {
                out.defs[*d].variadic = true;
                // 하나도 넘기지 않아도 된다.
                out.defs[*d].optional += usize::from(!self.optional.contains_key(&at));
            }
        }
        for n in self.optional.into_values() {
            if let Some(d) = r.defs.get(&shape.info(n).func) {
                out.defs[*d].optional += 1;
            }
        }

        // 2. 값을 채운다. 쓰는 자리마다 거기서 살아 있는 값만 담은 변수를 가리킨다.
        let values: Vec<Option<Expr>> = (0..r.sets.len())
            .map(|i| {
                let s = r.sets[i];
                match s.value {
                    Some(v) => r.value(v, out),
                    // 타입만 적은 선언은 타입이 말해 준다.
                    None => (!s.typed).then_some(Expr::Unknown),
                }
            })
            .collect();

        fields.extend(self.fields.into_values().filter_map(|b| {
            if let Some(of) = b.of {
                let own = Some(Own::Object(r.text(of).to_owned()));
                let at = out
                    .places
                    .iter()
                    .position(|p| p.ns.is_empty() && p.own == own)
                    .unwrap_or_else(|| {
                        out.places.push(super::Place {
                            ns: String::new(),
                            own,
                            up: None,
                        });
                        out.places.len() - 1
                    });
                return Some((at, b));
            }
            let region = shape.info(b.node).region;
            let a = areas.get(region)?;
            // 객체 리터럴의 칸은 그 객체에 바로 든 것만 센다.
            let object = matches!(out.places[a.inside].own, Some(Own::Object(_)));
            let direct = !object
                || shape.info(b.node).parent == shape.of(a.node)
                || shape
                    .parent(b.node)
                    .is_some_and(|p| shape.info(p).parent == shape.of(a.node))
                || shape.info(b.node).func != NONE
                    && !shape.holds(shape.info(b.node).func, a.node.start_byte());
            direct.then_some((a.inside, b))
        }));
        for (place, b) in fields {
            if by_name.contains_key(&b.node.id()) {
                continue;
            }
            let ty = b.ty.and_then(|t| r.ty(t));
            let value = b
                .value
                .and_then(|v| r.value(v, out))
                .unwrap_or(Expr::Unknown);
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
                place,
                name,
                ty,
                value,
            });
        }
        // 맨 바깥의 변수는 다른 파일에서도 보인다. 파일을 다 돈 뒤의 값이다.
        for v in tops {
            let slot = r.version(v, None, out);
            let s = &out.slots[slot];
            out.fields.push(Field {
                place: 0,
                name: s.name.trim_start_matches('$').to_owned(),
                ty: s.ty.clone(),
                value: Expr::Slot(slot, String::new()),
            });
        }
        for n in self.returns.into_values() {
            if let Some(d) = r
                .defs
                .get(&shape.info(n).func)
                .or_else(|| r.defs.get(&shape.of(n)))
                .copied()
            {
                let ty = if lang.name == "go" {
                    go_result(r.text(n))
                } else {
                    r.ty(n)
                };
                out.defs[d].returns = out.defs[d].returns.take().or(ty);
            }
        }
        for n in self.rets.into_values() {
            // 몸통이 블록인 화살표 함수의 블록은 돌려준 값이 아니다.
            if n.kind().ends_with("block") {
                continue;
            }
            if let Some(d) = r.defs.get(&shape.info(n).func).copied()
                && let Some(v) = r.expr(n, out)
                && !out.defs[d].ret.contains(&v)
            {
                out.defs[d].ret.push(v);
            }
        }
        for (name, n, all) in self.exports {
            let value = r.expr(n, out).unwrap_or(Expr::Unknown);
            let name = match name {
                Some(n) => r.text(n).to_owned(),
                None if all => "=".to_owned(),
                None => "default".to_owned(),
            };
            out.exports.push((name, value));
        }
        for (i, (n, recv)) in calls.iter().enumerate() {
            let name = out.refs[i].name.clone();
            if recv.is_none() {
                out.refs[i].local = r.called(*n, &name, out);
                out.refs[i].implicit = r.implicit(*n, out);
            }
            out.refs[i].recv = recv.map(|v| match v {
                Recv::SelfRef => Expr::Path("self".into()),
                Recv::Node(v)
                    if shape
                        .parent(v)
                        .is_some_and(|p| p.kind() == "qualified_identifier") =>
                {
                    Expr::Path(format!("{}::", scope_path(shape, v, src)))
                }
                // `!x.f()`를 `(!x).f()`로 읽는 문법이 있다. 부정은 식 전체의 것이다.
                Recv::Node(v) => match r
                    .expr(negated(v).unwrap_or(v), out)
                    .unwrap_or(Expr::Unknown)
                {
                    // `tempfile::f()`의 앞은 변수가 아니라 모듈·크레이트·타입이다.
                    Expr::Path(p)
                        if !(p == "self" && r.text(v) == "Self")
                            && shape.parent(v).is_some_and(|x| {
                                matches!(x.kind(), "scoped_identifier" | "qualified_identifier")
                            }) =>
                    {
                        Expr::Path(format!("{p}::"))
                    }
                    e => e,
                },
                Recv::Token(sep) => r.token(sep, out),
            });
            out.refs[i].explicit_self = shape
                .parent(*n)
                .is_some_and(|p| p.kind() == "dot_index_expression");
            if let Some(c) = call_node(shape, *n).filter(|c| r.by_node.get(&c.id()) == Some(&i)) {
                out.refs[i].args = r.args(c, out);
            }
        }
        // 3. 자리마다 살아 있는 값을 적어 넣는다.
        for ((_, sets, _), slot) in &r.versions {
            out.slots[*slot].values = sets.iter().filter_map(|i| values[*i].clone()).collect();
        }
        for v in &r.vars {
            out.slots[v.slot].values = v.sets.iter().filter_map(|i| values[*i].clone()).collect();
        }
    }
}

/// 변수 하나에 넣은 대입의 한도.
const MOST_SETS: usize = 1000;

/// 변수 하나를 쓰는 자리마다 나누어 적는 값의 한도.
const MANY: usize = 64;

/// 함수 타입이나 람다를 화살표 앞뒤로 나눈다.
fn split_arrow(s: &str) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    let b = s.as_bytes();
    for i in 0..b.len() {
        match b[i] {
            b'(' | b'[' | b'<' => depth += 1,
            b')' | b']' => depth -= 1,
            b'>' if i > 0 && matches!(b[i - 1], b'-' | b'=') => {
                if depth == 0 {
                    return Some((&s[..i - 1], &s[i + 1..]));
                }
            }
            b'>' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// 매개변수를 적은 글자가 함수 타입이면 그 함수가 받는 인자의 수.
pub(in crate::graph) fn written_arity(written: &str) -> Option<usize> {
    let count = |s: &str| {
        split_top(s, ',')
            .iter()
            .filter(|p| !p.trim().is_empty())
            .count()
    };
    // C#의 `Func<A, B, R>`, `Action<A>`
    for (name, less) in [("Func<", 1), ("Action<", 0)] {
        if let Some(i) = written.find(name) {
            let inside = &written[i + name.len()..];
            return Some(count(&inside[..inside.rfind('>')?]).saturating_sub(less));
        }
    }
    let (head, _) = split_arrow(written)?;
    let head = head.trim_start_matches([':', '_']).trim();
    let from = head.rfind('(').filter(|_| head.ends_with(')'));
    match from {
        // `(A, B) -> R`의 괄호가 겹치면 첫 괄호부터다.
        Some(_) => {
            let start = head.find('(')?;
            Some(count(&head[start + 1..head.len() - 1]))
        }
        None => Some(1),
    }
}

/// 갈래의 끝이 값이 아니라 빠져나가는 것이다.
fn leaves(kind: &str) -> bool {
    [
        "return",
        "throw",
        "raise",
        "break",
        "continue",
        "jump_expression",
    ]
    .iter()
    .any(|w| kind.starts_with(w))
}

/// 갈래마다 값이 다른 식의 값들. 그런 식이 아니면 `None`.
fn alternatives<'t>(lang: &Lang, n: Node<'t>) -> Option<Vec<Node<'t>>> {
    let field = |f: &str| n.child_by_field_name(f);
    let named = || {
        (0..n.named_child_count())
            .filter_map(|i| n.named_child(i as u32))
            .filter(|c| !c.kind().contains("comment"))
    };
    let all: Vec<Node> = match n.kind() {
        "conditional_expression" if lang.name == "python" => named()
            .enumerate()
            .filter(|(i, _)| *i != 1)
            .map(|(_, c)| c)
            .collect(),
        "ternary_expression" if lang.name == "solidity" => named().skip(1).collect(),
        "conditional_expression" if lang.name == "php" => {
            vec![field("body").or(field("condition"))?, field("alternative")?]
        }
        "if_expression" if lang.name == "kotlin" => {
            let c = field("condition").map(|c| c.id());
            named().filter(|x| Some(x.id()) != c).collect()
        }
        "ternary_expression" | "conditional_expression" | "conditional" | "if_expression" => {
            ["consequence", "alternative", "if_true", "if_false"]
                .iter()
                .filter_map(|f| field(f))
                .collect()
        }
        "when_expression" => named().filter(|c| c.kind() == "when_entry").collect(),
        "match_expression" if lang.name == "rust" => {
            let body = field("body")?;
            (0..body.named_child_count())
                .filter_map(|i| body.named_child(i as u32)?.child_by_field_name("value"))
                .collect()
        }
        "try_expression" if lang.name == "kotlin" => {
            named().filter(|c| c.kind() != "finally_block").collect()
        }
        "nil_coalescing_expression" => vec![field("value")?, field("if_nil")?],
        "if_null_expression" => named().collect(),
        "binary_expression" | "boolean_operator" | "binary" => {
            let op = (0..n.child_count())
                .filter_map(|i| n.child(i))
                .find(|c| !c.is_named())?
                .kind();
            let loose = matches!(lang.name, "ruby" | "python" | "lua") || lang.family == "js";
            match op {
                "??" | "?:" => vec![field("left")?, field("right")?],
                "||" | "or" if loose => vec![field("left")?, field("right")?],
                // 거짓이면 왼쪽이지만 그때는 부를 것이 없는 값이다.
                "&&" | "and" if loose => vec![field("right")?],
                _ => return None,
            }
        }
        "assignment" | "assignment_expression" | "named_expression" => {
            vec![field("right").or(field("value"))?]
        }
        _ => return None,
    };
    let tail = |mut n: Node<'t>| {
        while matches!(
            n.kind(),
            "block"
                | "else_clause"
                | "when_entry"
                | "catch_block"
                | "statements"
                | "control_structure_body"
        ) {
            n = n.named_child(n.named_child_count().checked_sub(1)? as u32)?;
        }
        (!leaves(n.kind())).then_some(n)
    };
    Some(all.into_iter().filter_map(tail).collect())
}

/// 식을 겹쳐 담는 한도. 이보다 깊은 것은 자동으로 만든 코드이고 저장한 것을 다시 읽지 못한다.
const MOST: usize = 40;

fn deep(e: &Expr) -> bool {
    let (mut e, mut n) = (e, 0);
    while let Expr::Field(x, _) | Expr::Inner(x) | Expr::Item(x) | Expr::Part(x, _) = e {
        (e, n) = (x, n + 1);
    }
    n >= MOST
}

/// 조건 글자가 이름의 타입을 묻는 것이면 그 타입. `||`나 `!`가 섞이면 모른다.
fn tested<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    let head = head
        .trim_start_matches("if")
        .trim()
        .trim_end_matches(['{', ':'])
        .trim();
    if head.contains("||") || head.contains(" or ") || head.contains('!') || head.contains("not ") {
        return None;
    }
    let ends = |c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '$'));
    head.split("&&")
        .flat_map(|p| p.split(" and "))
        .find_map(|p| {
            let p = p.trim().trim_start_matches('(').trim();
            if let Some(r) = p.strip_prefix("isinstance(") {
                let (x, t) = r.split_once(',')?;
                let t = t.trim();
                return (x.trim() == name && !t.starts_with('('))
                    .then(|| t.split(ends).next())
                    .flatten();
            }
            let r = p.strip_prefix(name)?.trim_start();
            let r = r
                .strip_prefix("instanceof ")
                .or_else(|| r.strip_prefix("is "))?
                .trim_start();
            r.split(ends).next().filter(|t| !t.is_empty())
        })
}

/// 글자로 적은 수의 타입. 문맥에 따라 정해지는 언어면 `None`.
fn number(lang: &Lang, s: &str) -> Option<&'static str> {
    let upper = matches!(lang.name, "kotlin" | "scala");
    if !upper && !matches!(lang.name, "java" | "csharp" | "cpp") {
        return None;
    }
    let hex = s.starts_with("0x") || s.starts_with("0X");
    let low = s.to_ascii_lowercase();
    let t = if low.ends_with('l') {
        ("long", "Long")
    } else if low.ends_with('m') && lang.name == "csharp" {
        ("decimal", "Decimal")
    } else if low.ends_with('f') && !hex {
        ("float", "Float")
    } else if !hex && low.contains(['.', 'e', 'd']) {
        ("double", "Double")
    } else {
        ("int", "Int")
    };
    Some(if upper { t.1 } else { t.0 })
}

fn negated(n: Node) -> Option<Node> {
    let n = if n.kind() == "expression" {
        n.named_child(0)?
    } else {
        n
    };
    let not = n.kind() == "unary_expression" && n.child(0).is_some_and(|c| c.kind() == "!");
    n.child_by_field_name("argument").filter(|_| not)
}

/// `var x`는 블록 안에 적어도 함수 전체에서 보인다.
fn function_wide(shape: &Shape, n: Node) -> bool {
    let up = shape.parent(n).and_then(|p| shape.parent(p));
    up.is_some_and(|p| {
        p.kind() == "variable_declaration" && p.child(0).is_some_and(|c| c.kind() == "var")
    })
}

#[derive(Clone, Copy)]
enum Sym {
    /// `Resolver::vars`의 순번.
    Var(usize),
    Def(usize),
    Import(usize),
}

struct Var {
    slot: usize,
    func: usize,
    name: String,
    sets: Vec<usize>,
    param: bool,
}

/// 대입 하나.
#[derive(Clone, Copy)]
struct Set<'t> {
    /// 이 자리부터 값이 바뀐다.
    end: usize,
    node: usize,
    value: Option<Value<'t>>,
    typed: bool,
}

struct Resolver<'s, 't> {
    lang: &'s Lang,
    src: &'s [u8],
    shape: &'s Shape<'t>,
    areas: &'s [Region<'t>],
    /// 범위 → 이름 → (선언 자리, 뜻하는 것). 자리 순서다.
    scopes: HashMap<usize, HashMap<String, Vec<(usize, Sym)>>>,
    /// 호출 구문의 id → 호출 순번.
    by_node: HashMap<usize, usize>,
    /// 갈래를 겹쳐 읽는 깊이.
    nest: usize,
    /// (함수, 이름): Python의 `global`, `nonlocal`로 바깥 것임을 적은 이름.
    outer: HashSet<(usize, String)>,
    /// 부른 이름의 id → 호출 순번.
    by_name: HashMap<usize, usize>,
    /// 함수 구문의 자리 → 정의.
    defs: HashMap<usize, usize>,
    /// 함수 안의 `require('m')` 호출 구문의 id → `Extracted::imports`의 순번.
    required: HashMap<usize, usize>,
    nested_types: Vec<String>,
    vars: Vec<Var>,
    sets: Vec<Set<'t>>,
    /// (변수, 살아 있는 대입들, 매개변수로 받은 값이 살아 있는가) → 그 값만 담은 `Extracted::slots`의 순번.
    versions: HashMap<(usize, Vec<usize>, bool), usize>,
    /// 구문 → 끝까지 돌지 않고 어떻게 빠져나가는가.
    exits: RefCell<HashMap<usize, Option<live::Exit>>>,
}

impl<'s, 't> Resolver<'s, 't> {
    fn text(&self, n: Node) -> &'s str {
        n.utf8_text(self.src).unwrap_or_default()
    }

    fn scope_for(&self, n: Node, block: bool) -> usize {
        let i = self.shape.info(n);
        if block { i.scope } else { i.func }
    }

    fn declare(&mut self, scope: usize, name: &str, at: usize, sym: Sym) {
        self.scopes
            .entry(scope)
            .or_default()
            .entry(name.to_owned())
            .or_default()
            .push((at, sym));
    }

    /// 이 자리에서 이름이 뜻하는 것. 안쪽 범위부터 본다. 아직 선언하지 않은 것은 나중에 도는 안쪽 함수에서만 보인다.
    fn lookup(&self, at: Node, name: &str) -> Option<Sym> {
        let here = self.shape.info(at);
        let mut scope = here.scope;
        loop {
            if let Some(all) = self.scopes.get(&scope).and_then(|s| s.get(name)) {
                let later = !block_scoped(self.lang)
                    || scope == NONE && here.func != NONE
                    || scope != NONE
                        && !self.shape.is_func(scope)
                        && self.shape.all[scope].func != here.func
                    || scope != NONE && self.shape.is_func(scope) && scope != here.func;
                let before = all.iter().rev().find(|(p, _)| *p <= at.start_byte());
                if let Some((_, s)) = before.or_else(|| all.first().filter(|_| later)) {
                    if matches!(s, Sym::Var(v) if self.walled(here.func, self.vars[*v].func)) {
                        return None;
                    }
                    return Some(*s);
                }
            }
            if scope == NONE {
                return None;
            }
            scope = self.shape.all[scope].scope;
        }
    }

    /// Ruby의 `def`와 PHP의 함수 안에서는 바깥의 지역 변수가 보이지 않는다.
    fn walled(&self, mut func: usize, of: usize) -> bool {
        if !matches!(self.lang.name, "ruby" | "php") {
            return false;
        }
        while func != of && func != NONE {
            let kind = self.shape.all[func].node.kind();
            if matches!(
                kind,
                "method" | "singleton_method" | "function_definition" | "method_declaration"
            ) {
                return true;
            }
            func = self.shape.all[func].func;
        }
        false
    }

    /// 변수를 쓰는 자리에서 살아 있는 값만 담은 변수. `at`이 없으면 파일을 다 돈 뒤다.
    fn version(&mut self, v: usize, at: Option<Node>, out: &mut Extracted) -> usize {
        // 대입이 너무 많으면 자리마다 가리는 데 드는 일이 대입 수의 제곱이다. 무엇이 들었는지 모르는 것으로 둔다.
        let (sets, param) = if self.vars[v].sets.len() > MOST_SETS {
            (Vec::new(), false)
        } else {
            live::reaching(self, v, at.map(|n| self.shape.of(n)))
        };
        // 살아 있는 값이 아주 많은 것도 같다. 자리 수와 값 수의 곱으로 커진다.
        let (sets, param) = if sets.len() > MANY {
            (Vec::new(), false)
        } else {
            (sets, param)
        };
        let var = &self.vars[v];
        if sets.len() == var.sets.len() && param == var.param {
            return var.slot;
        }
        let (base, name) = (var.slot, var.name.clone());
        *self.versions.entry((v, sets, param)).or_insert_with(|| {
            let old = &out.slots[base];
            let new = Slot {
                name,
                ty: old.ty.clone(),
                values: Vec::new(),
                param: param.then_some(base),
                place: old.place,
                pointer: old.pointer,
            };
            out.slots.push(new);
            out.slots.len() - 1
        })
    }

    fn is_default(&self, node: usize) -> bool {
        let mut at = self.shape.all[node].parent;
        for _ in 0..3 {
            let Some(i) = self.shape.all.get(at) else {
                return false;
            };
            if i.node.kind().contains("parameter") {
                return true;
            }
            at = i.parent;
        }
        false
    }

    /// 타입 글자. 이 함수 안에 적은 타입이면 `#순번`이다.
    fn ty(&self, n: Node) -> Option<String> {
        let t = type_name(self.text(n))?;
        if self.nested_types.contains(&t)
            && let Some(Sym::Def(d)) = self.lookup(n, &t)
        {
            return Some(format!("#{d}"));
        }
        Some(t)
    }

    /// 이름만으로 부른 것이 이 함수 안의 무엇인가.
    fn called(&mut self, n: Node, name: &str, out: &mut Extracted) -> Option<Expr> {
        let sym = self.lookup(n, name)?;
        if let Sym::Var(v) = sym {
            // 변수와 함수의 이름이 따로인 언어에서 괄호를 붙여 부르면 함수다.
            let apart = match self.lang.name {
                "java" | "php" => true,
                "ruby" => self.shape.parent(n).is_some_and(|p| p.kind() == "call"),
                "kotlin" | "scala" => out.slots[self.vars[v].slot]
                    .ty
                    .as_ref()
                    .is_some_and(|t| !t.is_empty()),
                _ => false,
            };
            if apart {
                return None;
            }
        }
        Some(self.symbol(sym, n, "", out))
    }

    fn symbol(&mut self, sym: Sym, at: Node, rest: &str, out: &mut Extracted) -> Expr {
        let rest = rest.to_owned();
        match sym {
            Sym::Var(v) => {
                if let Some(t) = self.narrowed(v, at) {
                    return if rest.is_empty() {
                        Expr::Type(t)
                    } else {
                        Expr::Field(Box::new(Expr::Type(t)), rest)
                    };
                }
                Expr::Slot(self.version(v, Some(at), out), rest)
            }
            Sym::Def(d) => Expr::Def(d, rest),
            Sym::Import(i) => Expr::Import(i, rest),
        }
    }

    /// `if (x instanceof A) { … }`의 안에서 x는 A다.
    fn narrowed(&self, v: usize, at: Node) -> Option<String> {
        if !matches!(self.lang.family, "js" | "php" | "python" | "dart" | "go")
            && self.lang.name != "kotlin"
        {
            return None;
        }
        let (shape, name) = (self.shape, self.vars[v].name.as_str());
        let mut c = shape.of(at);
        while shape.all[c].parent != NONE && !shape.is_func(c) {
            let p = shape.all[c].parent;
            let n = shape.all[p].node;
            // Go의 `switch v := x.(type) { case *A: … }`, Kotlin의 `when (x) { is A -> … }`
            let here = shape.all[c].node;
            let subject = match here.kind() {
                "type_case" => n.child_by_field_name("alias"),
                "when_entry" => n.named_child(0).filter(|s| s.kind() == "when_subject"),
                _ => None,
            };
            if let Some(s) = subject {
                let of = self
                    .text(s)
                    .trim_matches(['(', ')'])
                    .split('=')
                    .next()
                    .unwrap_or("");
                let of = of
                    .trim()
                    .trim_start_matches("val ")
                    .split(':')
                    .next()
                    .unwrap_or("")
                    .trim();
                let mut walk = here.walk();
                let field = if here.kind() == "type_case" {
                    "type"
                } else {
                    "condition"
                };
                let tests: Vec<Node> = here
                    .children_by_field_name(field, &mut walk)
                    .filter(Node::is_named)
                    .collect();
                if let ([one], true) = (tests.as_slice(), of == name) {
                    let ty = if one.kind() == "type_test" {
                        one.named_child(0)
                    } else {
                        Some(*one)
                    };
                    if one.kind() == "type_test" || here.kind() == "type_case" {
                        return ty.and_then(|t| self.ty(t));
                    }
                }
            }
            if n.kind().starts_with("if_") && shape.is_arm(c) {
                let first = (0..n.named_child_count())
                    .filter_map(|i| n.named_child(i as u32))
                    .find(|x| shape.is_arm(shape.of(*x)));
                if first.is_some_and(|f| shape.of(f) == c) {
                    let start = shape.all[c].node.start_byte();
                    let head = std::str::from_utf8(&self.src[n.start_byte()..start]).unwrap_or("");
                    let changed = self.vars[v]
                        .sets
                        .iter()
                        .any(|s| (start..at.start_byte()).contains(&self.sets[*s].end));
                    if let Some(t) = tested(head, name).filter(|_| !changed) {
                        return type_name(t).filter(|t| !t.is_empty());
                    }
                }
            }
            c = p;
        }
        None
    }

    /// Kotlin의 `with(x) { f() }`와 `x.apply { f() }`. 가장 안쪽 것이다.
    fn implicit(&mut self, n: Node, out: &mut Extracted) -> Option<Expr> {
        if self.lang.name != "kotlin" {
            return None;
        }
        let mut f = self.shape.info(n).func;
        let mut calls = Vec::new();
        while f != NONE && self.shape.all[f].node.kind() == "lambda_literal" {
            if let Some(x) = self.scoped(f, &["with", "apply", "run"]) {
                return self.expr(x, out);
            }
            let mut up = self.shape.parent(self.shape.all[f].node);
            while let Some(p) = up.filter(|p| {
                matches!(
                    p.kind(),
                    "annotated_lambda" | "value_argument" | "value_arguments"
                )
            }) {
                up = self.shape.parent(p);
            }
            let call = up.and_then(|c| {
                self.by_node
                    .get(&c.id())
                    .or_else(|| self.by_node.get(&c.named_child(0)?.id()))
            });
            calls.extend(call.copied());
            f = self.shape.all[f].func;
        }
        (!calls.is_empty()).then_some(Expr::Receiver(calls))
    }

    /// Kotlin의 람다 `f`가 `x.이름 { … }`이나 `이름(x) { … }`에 넘긴 것이면 x.
    fn scoped(&self, f: usize, names: &[&str]) -> Option<Node<'t>> {
        let lambda = self.shape.all.get(f)?.node;
        if self.lang.name != "kotlin" || lambda.kind() != "lambda_literal" {
            return None;
        }
        let call = self.shape.parent(lambda).and_then(|p| {
            if p.kind() == "annotated_lambda" {
                self.shape.parent(p)
            } else {
                Some(p)
            }
        });
        let c = call?.named_child(0)?;
        if c.kind() == "call_expression"
            && c.named_child(0).is_some_and(|w| self.text(w) == "with")
            && names.contains(&"with")
        {
            return c.named_child(1).and_then(|a| a.named_child(0));
        }
        let last = c.named_child((c.named_child_count().max(1) - 1) as u32)?;
        (c.kind() == "navigation_expression" && names.contains(&self.text(last)))
            .then(|| c.named_child(0))
            .flatten()
    }

    fn value(&mut self, v: Value, out: &mut Extracted) -> Option<Expr> {
        match v {
            Value::Is(n) => self.expr(n, out),
            Value::Inner(n) => self.expr(n, out).map(|e| Expr::Inner(Box::new(e))),
            Value::Item(n) => self.expr(n, out).map(|e| Expr::Item(Box::new(e))),
            Value::Part(n, i) => self.expr(n, out).map(|e| Expr::Part(Box::new(e), i)),
            Value::Unknown => Some(Expr::Unknown),
        }
    }

    /// 매개변수를 적은 글자에서 이름과 기본값을 뺀 것.
    fn written(&self, name: Node) -> String {
        let mut at = name;
        while !at.kind().contains("parameter") {
            match self.shape.parent(at) {
                Some(p) if !self.shape.is_func(self.shape.of(p)) => at = p,
                _ => return String::new(),
            }
        }
        let (whole, from) = (self.text(at), at.start_byte());
        let (a, b) = (name.start_byte() - from, name.end_byte() - from);
        let whole = if at.id() == name.id() {
            whole.to_owned()
        } else {
            format!("{} {}", &whole[..a], &whole[b..])
        };
        // 기본값의 `=`이지 화살표의 `=>`가 아니다.
        let end = whole
            .match_indices('=')
            .map(|(i, _)| i)
            .find(|i| !whole[i + 1..].starts_with('>'));
        whole[..end.unwrap_or(whole.len())]
            .split_whitespace()
            .collect()
    }

    /// `null`이면 `None`(다른 값이 정한다).
    fn expr(&mut self, n: Node, out: &mut Extracted) -> Option<Expr> {
        let mut n = n;
        let mut inner = 0;
        let mut items = 0;
        let e = loop {
            let kind = n.kind();
            if matches!(
                kind,
                "null" | "none" | "nil" | "null_literal" | "undefined" | "null_pointer"
            ) {
                return None;
            }
            if let Some(i) = self.required.get(&n.id()) {
                break Expr::Import(*i, String::new());
            }
            if let Some(i) = self.by_node.get(&n.id()) {
                break Expr::Call(*i);
            }
            // Scala의 `Ref[IO]`는 `Ref.apply[IO]`다.
            if kind == "generic_function"
                && self.lang.name == "scala"
                && self.nest < MOST
                && let Some(f) = n.child_by_field_name("function")
            {
                self.nest += 1;
                let of = self.expr(f, out);
                self.nest -= 1;
                break of.map_or(Expr::Unknown, |e| Expr::Field(Box::new(e), "apply".into()));
            }
            if let Some(all) = alternatives(self.lang, n) {
                if self.nest >= MOST {
                    break Expr::Unknown;
                }
                self.nest += 1;
                let mut each: Vec<Expr> = Vec::new();
                for x in all {
                    if let Some(e) = self.expr(x, out).filter(|e| !each.contains(e)) {
                        each.push(e);
                    }
                }
                self.nest -= 1;
                match each.len() {
                    0 => return None,
                    1 => break each.remove(0),
                    2..=MANY => break Expr::Either(each),
                    _ => break Expr::Unknown,
                }
            }
            let child = || {
                (0..n.named_child_count())
                    .filter_map(|i| n.named_child(i as u32))
                    .find(|c| !c.kind().contains("comment") && c.kind() != "mutable_specifier")
            };
            // `&x`, `*x`는 x와 같고 `!x`, `-x`는 아니다.
            let points = matches!(kind, "unary_expression" | "prefix_expression")
                && n.child(0)
                    .is_some_and(|c| c.is_named() || matches!(c.kind(), "&" | "*" | "<-"));
            // Swift·Kotlin의 `Foo(x) { … }`는 클로저를 뒤에 붙인 `Foo(x)`다.
            if kind == "call_expression"
                && matches!(self.lang.name, "swift" | "kotlin")
                && let Some(c) = child().filter(|c| c.kind() == "call_expression")
                && self.trailing(n)
            {
                n = c;
                continue;
            }
            // Swift의 `x!`, Dart의 `x!`
            if WRAPPERS.contains(&kind) || points || UNWRAPS.contains(&kind) {
                // Swift의 `try`는 던질 수 있음을 적을 뿐이고 `try?`만 감싼다. 값은 뒤에 있다.
                let tried = n
                    .child_by_field_name("expr")
                    .filter(|_| self.lang.name == "swift");
                inner += usize::from(UNWRAPS.contains(&kind) && tried.is_none());
                match tried.or_else(child) {
                    Some(c) => {
                        n = c;
                        continue;
                    }
                    None => break Expr::Unknown,
                }
            }
            if INDEXES.contains(&kind) {
                match child() {
                    // `x["이름"]`은 목록의 원소로 보지 않는다.
                    Some(c) if inner == 0 && items < 4 => {
                        items += 1;
                        n = c;
                        continue;
                    }
                    _ => break Expr::Unknown,
                }
            }
            if matches!(
                kind,
                "as_expression"
                    | "type_cast_expression"
                    | "cast_expression"
                    | "type_cast"
                    | "as_pattern"
                    | "type_assertion_expression"
            ) {
                let second = usize::from(self.lang.name != "solidity");
                let ty = n
                    .child_by_field_name("type")
                    .or_else(|| n.named_child(second as u32));
                break ty
                    .and_then(|t| self.ty(t))
                    .map_or(Expr::Unknown, Expr::Type);
            }
            if let Some(t) = match kind {
                "struct_expression" => n.child_by_field_name("name"),
                "composite_literal" => n.child_by_field_name("type"),
                _ => None,
            } {
                break self.ty(t).map_or(Expr::Unknown, Expr::Type);
            }
            let at = self.shape.of(n);
            if let Some(d) = self.defs.get(&at) {
                break Expr::Def(*d, String::new());
            }
            if kind == "object_literal" {
                let body = nameless_body(n)
                    .and_then(|b| self.areas.iter().find(|a| a.node.id() == b.id()));
                if let Some(Own::Object(k)) = body.and_then(|a| out.places[a.inside].own.as_ref()) {
                    break Expr::Object(k.clone());
                }
            }
            if matches!(
                kind,
                "object"
                    | "table_constructor"
                    | "class"
                    | "class_declaration"
                    | "function_declaration"
            ) {
                let own = self.areas.iter().find(|a| a.node.id() == n.id());
                match own.map(|a| (a.def, &out.places[a.inside].own)) {
                    Some((Some(d), _)) => break Expr::Def(d, String::new()),
                    Some((_, Some(Own::Object(k)))) => break Expr::Object(k.clone()),
                    _ => {}
                }
            }
            // `A.class`, `typeof(A)`, `A::class`는 타입을 나타내는 값이다.
            if let Some(class) = match kind {
                "class_literal" => Some("Class"),
                "typeof_expression" => Some("Type"),
                "callable_reference" if self.text(n).ends_with("::class") => Some("KClass"),
                _ => None,
            } {
                break Expr::Type(class.into());
            }
            if matches!(
                kind,
                "list" | "array" | "array_literal" | "list_literal" | "array_expression"
            ) && (1..=MANY).contains(&n.named_child_count())
                && self.nest < MOST
            {
                self.nest += 1;
                let mut each: Vec<Expr> = Vec::new();
                for i in 0..n.named_child_count() {
                    let c = n
                        .named_child(i as u32)
                        .filter(|c| !c.kind().contains("comment"));
                    if let Some(e) = c
                        .and_then(|c| self.expr(c, out))
                        .filter(|e| !each.contains(e))
                    {
                        each.push(e);
                    }
                }
                self.nest -= 1;
                if !each.is_empty() {
                    break Expr::List(each);
                }
            }
            if let Some(l) = literal(kind) {
                break number(self.lang, self.text(n))
                    .filter(|_| l == Lit::Num)
                    .map_or(Expr::Lit(l), |t| Expr::Type(t.into()));
            }
            let text = self.text(n);
            // 길게 겹친 식의 글자를 층마다 다시 훑지 않는다.
            let path = if text.len() > 300 {
                String::new()
            } else {
                normalize(text, self.lang)
            };
            if path.is_empty()
                && FIELDS.contains(&kind)
                && n.named_child_count() > 1
                && text.len() < 2000
            {
                let last = n.named_child((n.named_child_count() - 1) as u32);
                let name = last
                    .map(|l| self.text(l).trim_start_matches(['.', '?']).to_owned())
                    .unwrap_or_default();
                let of = child()
                    .and_then(|c| self.expr(c, out))
                    .unwrap_or(Expr::Unknown);
                break if of == Expr::Unknown || deep(&of) {
                    Expr::Unknown
                } else {
                    Expr::Field(Box::new(of), name)
                };
            }
            break self.path(n, &path, out);
        };
        let mut e = if inner > MOST { Expr::Unknown } else { e };
        for _ in 0..inner.min(MOST) {
            e = Expr::Inner(Box::new(e));
        }
        for _ in 0..items {
            e = Expr::Item(Box::new(e));
        }
        Some(e)
    }

    /// 부른 것에 클로저만 덧붙인 구문인가.
    fn trailing(&self, n: Node) -> bool {
        let Some(last) = n.named_child((n.named_child_count().max(1) - 1) as u32) else {
            return false;
        };
        let closure = |k: &str| matches!(k, "lambda_literal" | "annotated_lambda");
        closure(last.kind())
            || last.kind() == "call_suffix"
                && last.named_child(0).is_some_and(|c| closure(c.kind()))
    }

    fn path(&mut self, at: Node, s: &str, out: &mut Extracted) -> Expr {
        if s.is_empty() || matches!(s, "null" | "nil") {
            return Expr::Unknown;
        }
        // R은 이름에 점을 쓴다.
        let dots = self.lang.name != "r";
        let first = s
            .split(|c| matches!(c, ':' | '\\') || c == '.' && dots)
            .next()
            .unwrap_or(s);
        match self.lookup(at, first) {
            Some(sym) => {
                let rest = s[first.len()..]
                    .trim_start_matches(['.', ':', '\\'])
                    .replace("::", ".");
                self.symbol(sym, at, &rest, out)
            }
            None if first == "it" && self.lang.name == "kotlin" => {
                // 이름을 적지 않은 람다의 매개변수.
                let x = self
                    .scoped(self.shape.info(at).func, &["let", "also", "use"])
                    .and_then(|x| self.expr(x, out));
                let rest = s[first.len()..].split('.').filter(|p| !p.is_empty());
                x.map_or(Expr::Path(s.to_owned()), |x| {
                    rest.fold(x, |e, p| Expr::Field(Box::new(e), p.to_owned()))
                })
            }
            None => Expr::Path(s.to_owned()),
        }
    }

    /// Rust 매크로 인자 안의 이름 앞. `.`이나 `::`에서 거슬러 읽는다.
    fn token(&mut self, sep: Node, out: &mut Extracted) -> Expr {
        let link = sep.kind();
        let mut parts = Vec::new();
        let mut at = Some(sep);
        while let Some(s) = at.filter(|s| s.kind() == link) {
            match s.prev_sibling() {
                // `A::make().check()`의 앞은 안쪽 호출이 돌려준 값이다.
                Some(p)
                    if link == "."
                        && parts.is_empty()
                        && matches!(p.kind(), "token_tree" | "?") =>
                {
                    let tried = p.kind() == "?";
                    let list = if tried { p.prev_sibling() } else { Some(p) };
                    let called = list
                        .filter(|l| l.kind() == "token_tree")
                        .and_then(|l| self.by_name.get(&l.prev_sibling()?.id()));
                    return called.map_or(Expr::Unknown, |i| {
                        if tried {
                            Expr::Inner(Box::new(Expr::Call(*i)))
                        } else {
                            Expr::Call(*i)
                        }
                    });
                }
                Some(p) if matches!(p.kind(), "identifier" | "self" | "crate" | "super") => {
                    parts.push(self.text(p));
                    at = p.prev_sibling();
                }
                _ => return Expr::Unknown,
            }
        }
        parts.reverse();
        let whole = parts.join(link);
        let e = self.path(sep, &normalize(&whole, self.lang), out);
        match e {
            Expr::Path(p) if link == "::" && whole != "Self" => Expr::Path(format!("{p}::")),
            e => e,
        }
    }

    /// 그 자리에 적은 람다가 받는 인자의 수. 람다가 아니면 `None`.
    fn arity(&self, n: Node) -> Option<usize> {
        let mut n = n;
        while matches!(n.kind(), "annotated_lambda" | "value_argument" | "argument") {
            n = n.named_child(n.named_child_count().checked_sub(1)? as u32)?;
        }
        let kind = n.kind();
        if !matches!(
            kind,
            "lambda_literal" | "lambda_expression" | "arrow_function"
        ) {
            return None;
        }
        let text = self.text(n);
        let list = |s: &str| {
            split_top(s, ',')
                .iter()
                .filter(|p| !p.trim().is_empty())
                .count()
        };
        if kind == "lambda_literal" {
            // `{ a, b -> … }`, `{ a, b in … }`
            let mut walk = n.walk();
            let head = n
                .named_children(&mut walk)
                .find(|c| matches!(c.kind(), "lambda_parameters" | "lambda_function_type"));
            if let Some(h) = head {
                let t = self.text(h).trim();
                let t = t
                    .strip_prefix('(')
                    .filter(|_| self.lang.name == "swift")
                    .map_or(t, |t| t.split(')').next().unwrap_or(t));
                return Some(list(t));
            }
            let word = |w: &str| {
                text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                    .any(|x| x == w)
            };
            return Some(match self.lang.name {
                "kotlin" => usize::from(word("it")),
                _ => (0..9)
                    .rev()
                    .find(|i| word(&format!("${i}")))
                    .map_or(0, |i| i + 1),
            });
        }
        let head = split_arrow(text)?.0.trim();
        let inside = head.strip_prefix('(').and_then(|h| h.strip_suffix(')'));
        Some(inside.map_or(1, list))
    }

    fn args(&mut self, call: Node, out: &mut Extracted) -> Vec<Arg> {
        let children = |n: Node<'_>| -> Vec<usize> { (0..n.named_child_count()).collect() };
        // Kotlin은 뒤에 붙인 람다가 바깥 호출이고 괄호 안의 인자는 안쪽 호출에 있다.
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
            Some(l) if l.kind() == "call_suffix" => l
                .named_child(0)
                .filter(|c| c.kind() == "value_arguments")
                .unwrap_or(call),
            Some(l) => l,
            None => call,
        };
        let direct = list.id() == call.id();
        let mut result: Vec<Arg> = Vec::new();
        // Objective-C는 인자마다 이름표가 앞에 온다. 첫 이름표는 메서드 이름이다.
        let mut label: Option<String> = None;
        let mut labels = 0;
        for i in 0..list.child_count() {
            let Some(c) = list.child(i) else {
                continue;
            };
            let kind = c.kind();
            if !c.is_named() || kind.contains("comment") || kind == "comma" {
                continue;
            }
            if direct {
                let field = list.field_name_for_child(i);
                let skip = match call.kind() {
                    "message_expression" => {
                        if field == Some("method") {
                            labels += 1;
                            label = (labels > 1).then(|| self.text(c).to_owned());
                        }
                        field.is_some()
                    }
                    _ => !matches!(kind, "call_argument"),
                };
                if skip {
                    continue;
                }
            }
            let named = matches!(
                kind,
                "keyword_argument"
                    | "named_argument"
                    | "argument"
                    | "value_argument"
                    | "pair"
                    | "assignment_expression"
            ) && (kind != "assignment_expression" || self.lang.name == "scala");
            let last = c.named_child((c.named_child_count().max(1) - 1) as u32);
            let (name, value) = if named && c.named_child_count() > 1 {
                let name = c.child_by_field_name("name").or_else(|| c.named_child(0));
                let name = name.map(|n| self.text(n).trim_end_matches(':').trim().to_owned());
                (name, c.child_by_field_name("value").or(last).unwrap_or(c))
            } else {
                (label.take(), c)
            };
            result.push(Arg {
                name,
                arity: self.arity(value),
                value: self.expr(value, out).unwrap_or(Expr::Unknown),
            });
        }
        // 괄호 뒤에 붙인 클로저도 인자다.
        let after = match self.lang.name {
            "swift" => children(call)
                .into_iter()
                .filter_map(|i| call.named_child(i as u32))
                .find(|c| c.kind() == "call_suffix"),
            "kotlin" => Some(
                self.shape
                    .parent(call)
                    .filter(|p| {
                        p.kind() == "call_expression"
                            && p.named_child(0).is_some_and(|c| c.id() == call.id())
                    })
                    .unwrap_or(call),
            ),
            _ => None,
        };
        if let Some(a) = after {
            for c in children(a)
                .into_iter()
                .filter_map(|i| a.named_child(i as u32))
            {
                if matches!(c.kind(), "lambda_literal" | "annotated_lambda") {
                    result.push(Arg {
                        name: Some(TRAILING.to_owned()),
                        arity: self.arity(c),
                        value: Expr::Lit(Lit::Fn),
                    });
                }
            }
        }
        result
    }
}

/// 괄호 뒤에 붙인 클로저의 이름표 자리에 적는 것. 매개변수의 이름을 적지 않으므로 마지막 매개변수로 본다.
pub(in crate::graph) const TRAILING: &str = "{}";

/// 이름 없는 클래스를 만드는 구문의 몸통.
fn nameless_body(n: Node) -> Option<Node> {
    let body = match n.kind() {
        "object_creation_expression" | "object_literal" => "class_body",
        "instance_expression" => "template_body",
        "anonymous_class" => "declaration_list",
        _ => return None,
    };
    (0..n.named_child_count())
        .filter_map(|i| n.named_child(i as u32))
        .find(|c| c.kind() == body)
}

/// 상속한 타입 `n`을 적은 것이 이름 없는 클래스면 그 몸통.
pub(super) fn nameless<'t>(shape: &Shape<'t>, n: Node<'t>) -> Option<Node<'t>> {
    let mut at = n;
    for _ in 0..5 {
        at = shape.parent(at)?;
        if let Some(b) = nameless_body(at) {
            return Some(b);
        }
        if at.kind().ends_with("_body")
            || at.kind().ends_with("_declaration")
            || at.kind().ends_with("_definition")
        {
            return None;
        }
    }
    None
}

/// 함수를 담은 객체 리터럴과 이름 없는 클래스, 그 이름. 맨 바깥 변수에 바로 든 것은 그 변수의 이름이고 나머지는 자리로 짓는다.
pub(super) fn objects<'t>(lang: &Lang, shape: &Shape<'t>, src: &[u8]) -> Vec<(Node<'t>, String)> {
    if !matches!(lang.family, "js" | "lua") {
        let bodies = shape.all.iter().filter_map(|i| nameless_body(i.node));
        return bodies
            .map(|b| {
                let p = b.start_position();
                (b, format!("{{{}:{}}}", p.row + 1, p.column))
            })
            .collect();
    }
    let text = |n: Node| n.utf8_text(src).unwrap_or_default();
    let mut out = Vec::new();
    for i in &shape.all {
        let n = i.node;
        if !n.is_named() || !matches!(n.kind(), "object" | "table_constructor") {
            continue;
        }
        let mut walk = n.walk();
        let named = n.named_children(&mut walk).any(|c| {
            matches!(
                c.kind(),
                "pair" | "field" | "method_definition" | "shorthand_property_identifier"
            )
        });
        let Some(mut up) = shape.parent(n) else {
            continue;
        };
        // Lua는 값과 이름이 목록에 싸여 있다.
        if up.kind() == "expression_list" {
            up = shape.parent(up).unwrap_or(up);
        }
        // `var app = exports = module.exports = {}`는 app이다.
        while up.kind() == "assignment_expression"
            && let Some(p) = shape
                .parent(up)
                .filter(|p| matches!(p.kind(), "assignment_expression" | "variable_declarator"))
        {
            up = p;
        }
        let target = match up.kind() {
            "variable_declarator" => up.child_by_field_name("name"),
            "assignment_expression" => up.child_by_field_name("left"),
            "assignment_statement" => up.named_child(0).and_then(|l| l.named_child(0)),
            _ => None,
        };
        let name = target
            .map(text)
            .map(|t| t.trim_end_matches(".prototype"))
            .filter(|t| {
                !t.is_empty()
                    && t.chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
                    && !matches!(*t, "exports")
            });
        match name {
            Some(t) if i.func == NONE => out.push((n, t.to_owned())),
            _ if named => {
                let p = n.start_position();
                out.push((n, format!("{{{}:{}}}", p.row + 1, p.column)));
            }
            _ => {}
        }
    }
    out
}

/// C++의 `a::b::f`는 겹친 구문이다. `b`에서 `a::b`를 되찾는다.
pub(super) fn scope_path<'t>(shape: &Shape<'t>, n: Node<'t>, src: &[u8]) -> String {
    let text = |n: Node| n.utf8_text(src).unwrap_or_default().to_owned();
    let mut parts = vec![text(n)];
    let mut at = shape.parent(n);
    while let Some(p) = at
        .and_then(|p| shape.parent(p))
        .filter(|p| p.kind() == "qualified_identifier")
    {
        parts.extend(p.child_by_field_name("scope").map(text));
        at = Some(p);
    }
    parts.reverse();
    parts.join("::")
}

/// 정의 구문이 품은 함수 구문(`const f = () => …`의 화살표 함수).
fn function_in<'t>(shape: &Shape<'t>, n: Node<'t>) -> Option<Node<'t>> {
    // 값 자리에 바로 든 함수만 본다. 인자로 넘긴 함수는 이 정의의 몸통이 아니다.
    let mut at = n;
    for _ in 0..3 {
        if shape.is_func(shape.of(at)) {
            return Some(at);
        }
        let last = || at.named_child((at.named_child_count().max(1) - 1) as u32);
        at = ["value", "right", "rhs"]
            .iter()
            .find_map(|f| at.child_by_field_name(f))
            .or_else(last)?;
    }
    None
}

/// 부른 이름에서 그 호출 구문으로 올라간다.
fn call_node<'t>(shape: &Shape<'t>, name: Node<'t>) -> Option<Node<'t>> {
    let mut at = name;
    for _ in 0..5 {
        at = shape.parent(at)?;
        if CALLS.contains(&at.kind()) {
            return Some(at);
        }
    }
    None
}

/// 이름과 경로만 남긴다. 자기 자신은 `self`로, 이음표는 `.`으로 맞춘다(`::`와 `\`는 경로라 둔다). 그 밖의 식은 빈 글자다.
fn normalize(s: &str, lang: &Lang) -> String {
    let s: String = s
        .trim()
        .replace("->", ".")
        .replace("?.", ".")
        .replace("!!.", ".")
        .replace("!.", ".");
    let s = s.trim_start_matches(['&', '*']);
    let s = match s.strip_prefix('@') {
        Some(ivar) if lang.name == "ruby" => format!("self.{}", ivar.trim_start_matches('@')),
        _ => s.to_owned(),
    };
    let first = s.split(['.', ':']).next().unwrap_or("");
    let own = match first {
        "this" | "$this" | "Self" => true,
        "cls" => lang.name == "python",
        "static" => lang.name == "php",
        "self" => false,
        _ => false,
    };
    let above = match first {
        "base" => lang.name == "csharp",
        "parent" => lang.name == "php",
        _ => false,
    };
    let s = if own {
        format!("self{}", &s[first.len()..])
    } else if above {
        format!("super{}", &s[first.len()..])
    } else {
        s
    };
    let ok = s.len() <= 200
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ':' | '\\'))
        && !s.starts_with(|c: char| c.is_ascii_digit());
    if ok { s } else { String::new() }
}

/// Go의 `(s *T, err error)`는 첫 것의 타입이다.
fn go_result(s: &str) -> Option<String> {
    let s = s.trim();
    let Some(list) = s.strip_prefix('(').and_then(|s| s.strip_suffix(')')) else {
        return type_name(s);
    };
    let first = split_top(list, ',').first().copied().unwrap_or("");
    match first.split_once(' ') {
        Some((name, ty)) if !matches!(name, "func" | "chan" | "map" | "<-chan" | "struct") => {
            type_name(ty)
        }
        _ => type_name(first),
    }
}

/// 타입 글자를 `이름<인자,…>`와 `A|B`로 맞춘다. 목록은 `[]<원소>`, 함수처럼 언어의 타입이면 빈 글자,
/// 무엇이든 될 수 있으면 `None`.
pub(super) fn type_name(s: &str) -> Option<String> {
    let mut s = s.trim();
    loop {
        let before = s;
        s = s
            .trim_start_matches("->")
            .trim_start_matches(':')
            .trim()
            .trim_matches(['"', '\'']);
        s = s.trim_start_matches(['&', '*', '?']).trim_start();
        // Rust의 수명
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
            "inout ",
            "typename ",
            "unsigned ",
            "signed ",
            "constexpr ",
            "ref ",
            "out ",
            "in ",
            "params ",
            "@escaping ",
            "weak ",
            "for<'a> ",
        ] {
            s = s.strip_prefix(w).unwrap_or(s).trim_start();
        }
        if !s.ends_with("()") {
            s = s.trim_end_matches(['?', '!', '*', '&', ' ']);
        }
        // `(T)`
        if let Some(inside) = s.strip_prefix('(').and_then(|i| i.strip_suffix(')'))
            && split_top(inside, ',').len() == 1
            && !inside.is_empty()
            && split_top(inside, ')').len() == 1
        {
            s = inside;
        }
        if s == before {
            break;
        }
    }
    if s.is_empty()
        || matches!(
            s,
            "var"
                | "auto"
                | "let"
                | "val"
                | "any"
                | "unknown"
                | "Any"
                | "object"
                | "Object"
                | "dynamic"
                | "mixed"
                | "id"
                | "interface{}"
                | "AnyObject"
                | "_"
        )
    {
        return None;
    }
    let parts: Vec<&str> = split_top(s, '|')
        .into_iter()
        .filter(|p| !p.is_empty() && !matches!(*p, "null" | "undefined" | "None" | "nil" | "false"))
        .collect();
    if parts.len() != 1 {
        let all: Option<Vec<String>> = parts.iter().map(|p| type_name(p)).collect();
        return all.filter(|a| !a.is_empty()).map(|a| a.join("|"));
    }
    if parts[0].len() < s.len() {
        return type_name(parts[0]);
    }
    // Solidity의 `mapping(K => V)`
    if let Some(inside) = s.strip_prefix("mapping(").and_then(|m| m.strip_suffix(')')) {
        let to = inside.split_once("=>").map_or("", |(_, v)| v.trim());
        // `mapping(address user => uint amount)`처럼 이름을 붙이기도 한다.
        let to = if to.starts_with("mapping") {
            to
        } else {
            to.split_whitespace().next().unwrap_or("")
        };
        return Some(format!("[]<{}>", type_name(to).unwrap_or_default()));
    }
    // Kotlin의 `T.() -> Unit`: 그 안에서 `this`는 T다.
    if let Some((head, _)) = split_arrow(s)
        && let Some(i) = head.find(".(")
        && !head.starts_with('(')
    {
        return Some(format!("#f<{}>", type_name(&head[..i]).unwrap_or_default()));
    }
    let top = split_top(s, ',')[0];
    let arrow = !s.contains(['<', '[']) || top.starts_with('(');
    if arrow && (s.contains("->") || s.contains("=>"))
        || s.starts_with("func(")
        || s.starts_with("fn(")
    {
        return Some("#f".to_owned());
    }
    // 튜플
    if let Some(inside) = s.strip_prefix('(').and_then(|i| i.strip_suffix(')'))
        && split_top(inside, ',').len() > 1
        && !s.contains("->")
    {
        let all: Vec<String> = split_top(inside, ',')
            .into_iter()
            .map(|p| type_name(p).unwrap_or_default())
            .collect();
        return Some(format!("()<{}>", all.join(",")));
    }
    if s.contains("->") || s.contains("=>") || s.starts_with(['(', '{']) {
        return Some(String::new());
    }
    let list = |t: &str| Some(format!("[]<{}>", type_name(t).unwrap_or_default()));
    // `[]T`, `[N]T`, `[T]`, `[T; N]`, `[K: V]`, `T[]`, `map[K]V`
    if let Some(rest) = s.strip_prefix("map[") {
        return list(rest.split_once(']').map_or("", |(_, v)| v));
    }
    if let Some(rest) = s.strip_prefix('[') {
        return match rest.rfind(']') {
            Some(i) if i + 1 == rest.len() => {
                let t = split_top(&rest[..i], ';')[0];
                list(split_top(t, ':').last().unwrap_or(&t))
            }
            _ => list(rest.split_once(']').map_or("", |(_, t)| t)),
        };
    }
    if let Some(t) = s.strip_suffix("[]") {
        return list(t);
    }
    // Rust의 `Foo + Send`는 앞의 것이다.
    let s = split_top(s, '+')[0];
    let (name, inner) = match s.find(['<', '[']) {
        Some(i) => (
            &s[..i],
            Some(
                s[i + 1..].trim_end_matches(['>', ']']).to_owned()
                    + &">".repeat(unclosed(&s[i + 1..])),
            ),
        ),
        None => (s, None),
    };
    // 어디 것인지 적혀 있으면(`log.Log`) 그대로 둔다.
    let name: String = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("")
        .trim_end_matches([':', '.'])
        .to_owned();
    if !name
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ':' | '\\'))
    {
        return Some(String::new());
    }
    match inner {
        Some(i) => {
            let args: Vec<String> = split_top(&i, ',')
                .into_iter()
                .filter(|p| !p.starts_with('\''))
                .map(|p| type_name(p).unwrap_or_default())
                .collect();
            Some(format!("{name}<{}>", args.join(",")))
        }
        None => Some(name),
    }
}

/// 끝의 닫는 괄호를 모두 뗐을 때 다시 붙여야 할 수.
fn unclosed(s: &str) -> usize {
    let kept = s.trim_end_matches(['>', ']']);
    let open = kept.chars().filter(|c| matches!(c, '<' | '[')).count();
    let close = kept.chars().filter(|c| matches!(c, '>' | ']')).count();
    open.saturating_sub(close)
}

/// 괄호 밖의 `sep`으로만 나눈다.
pub(in crate::graph) fn split_top(s: &str, sep: char) -> Vec<&str> {
    let (mut depth, mut start, mut out) = (0i32, 0, Vec::new());
    let mut last = ' ';
    for (i, c) in s.char_indices() {
        match c {
            _ if c == sep && depth <= 0 => {
                out.push(s[start..i].trim());
                start = i + c.len_utf8();
            }
            '<' | '(' | '[' | '{' => depth += 1,
            '>' if matches!(last, '-' | '=') => {}
            '>' | ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        last = c;
    }
    out.push(s[start..].trim());
    out
}
