//! 값의 흐름: 변수·매개변수·필드·돌려준 값이 어디서 왔는지 이 파일 안에서 아는 데까지 적는다.
//! 다른 파일까지 이어 타입을 알아내는 것은 잇기(`graph::link`)다.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use tree_sitter::Node;

#[path = "live.rs"]
mod live;
#[path = "names.rs"]
mod names;
#[path = "smart.rs"]
mod smart;

use super::shape::{NONE, Shape};
use super::{Arg, Expr, Extracted, Field, Lang, Lit, Own, Recv, Region, Slot, last_segment};

#[derive(Clone, Copy)]
enum Value<'t> {
    Is(Node<'t>),
    Inner(Node<'t>),
    /// `Err(e)`를 벗긴 것.
    Failed(Node<'t>),
    Item(Node<'t>),
    /// 고리가 하나씩 꺼낸 것. 둘째는 튜플을 풀어 받은 것이면 그 가운데 몇째인가.
    Each(Node<'t>, Option<usize>),
    /// 람다가 받은 것(`Expr::Handed`).
    Handed((usize, usize, usize), Option<usize>),
    /// 여럿을 한 번에 돌려준 것의 몇째 것.
    Part(Node<'t>, usize),
    /// 패턴을 풀어 받은 것(`Captured::steps`의 순번).
    Steps(usize),
    /// Python의 `with x as y`에서 x.
    With(Node<'t>),
    /// 함수 타입(`Resolver::kept`의 순번)의 값이 몇째로 받는 것.
    Taken(usize, usize),
    /// 무엇이 드는지 모른다(여럿을 한 번에 풀어 받은 것).
    Unknown,
}

/// 이름 하나를 정하는 자리와 거기 적힌 타입·값.
#[derive(Clone)]
struct Bind<'t> {
    node: Node<'t>,
    /// `x.f = v`의 x. 타입이 아닌 객체에 붙인 필드다.
    of: Option<Node<'t>>,
    ty: Option<Node<'t>>,
    value: Option<Value<'t>>,
    /// 튜플을 풀어 받은 것이면 그 가운데 몇째인가.
    part: Option<usize>,
    /// 람다처럼 넘긴 `case`가 받은 것이면 그 구문.
    case: Option<Node<'t>>,
    /// 적힌 구문 바깥에서도 보인다.
    wide: bool,
    /// `a, b = b, a`는 오른쪽을 모두 셈한 뒤에 넣는다. 그 끝.
    until: usize,
}

/// 튜플을 풀어 받은 이름이 몇째 것인가. 쉼표를 센다(`[, b]`처럼 비운 자리가 있다).
fn part_of(n: Node) -> usize {
    let mut at = n;
    for _ in 0..3 {
        let Some(p) = at.parent() else { break };
        let commas = (0..p.child_count())
            .filter_map(|i| p.child(i))
            .take_while(|c| c.start_byte() < at.start_byte())
            .filter(|c| c.kind() == ",")
            .count();
        if commas > 0 || p.named_child_count() > 1 {
            return commas;
        }
        at = p;
    }
    0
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
    yields: BTreeMap<usize, (Node<'t>, Option<Node<'t>>)>,
    /// 하나씩 내놓는 값(`yield x`).
    gens: BTreeMap<usize, Node<'t>>,
    /// C++의 `using n::T`
    shorts: Vec<Node<'t>>,
    /// 열거형의 값 이름.
    cases: HashSet<usize>,
    /// Ruby의 `&block`.
    blocks: BTreeMap<usize, Node<'t>>,
    /// 호출의 인자가 아닌 자리에서 값으로 넘긴 것.
    hands: BTreeMap<usize, Node<'t>>,
    /// `x.f = go`처럼 필드에 넣은 함수: (x나 그 타입, 필드, 넣은 것).
    stores: Vec<(Node<'t>, Node<'t>, Node<'t>)>,
    labels: BTreeMap<usize, Node<'t>>,
    optional: BTreeMap<usize, Node<'t>>,
    variadic: BTreeMap<usize, Node<'t>>,
    exports: Vec<(Option<Node<'t>>, Node<'t>, bool)>,
    /// 패턴을 풀어 받은 이름의 값: (어디서 왔는가, 거기서 이름까지 가는 걸음).
    steps: Vec<(names::Root<'t>, Vec<names::Step>)>,
    /// 함수 안에 적은 import: (구문, `Extracted::imports`의 자리).
    /// 맨 바깥에서 `require`로 들여온 것: (구문, 순번).
    pub(super) brought: Vec<(Node<'t>, usize)>,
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
    "constructor_initializer",
    "explicit_constructor_invocation",
    "message_expression",
    "cascade_call_expression",
    "const_object_expression",
    "constructor_expression",
    "type_conversion_expression",
    "infix_expression",
    "constructor_invocation",
    "implicit_object_creation_expression",
    "revert_statement",
    "initializer_list_entry",
    "redirection",
    "explicit_constructor_invocation",
    "constructor_delegation_call",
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
    "clone_expression",
    "method_value",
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
        | "block_literal"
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
pub(super) fn block_scoped(lang: &Lang) -> bool {
    !matches!(lang.name, "python" | "php" | "ruby" | "r")
}

impl<'t> Captured<'t> {
    pub(super) fn take(&mut self, captures: impl Iterator<Item = (&'t str, Node<'t>)>) {
        let (mut names, mut ty, mut value) = (Vec::new(), None, None);
        let (mut lists, mut export, mut of) = (None, None, None);
        let (mut case, mut given) = (None, None);
        let mut stored = (None, None, None);
        for (cap, n) in captures {
            match cap {
                "field.of" => of = Some(n),
                "field.case" => {
                    self.cases.insert(n.start_byte());
                    names.push(("field", n, None));
                }
                "var" | "assign" | "param" | "field" => {
                    // `...xs`의 이름은 xs다.
                    let n = match n.kind() {
                        "rest_pattern" => n.named_child(0).unwrap_or(n),
                        _ => n,
                    };
                    names.push((cap, n, None));
                }
                "var.part" => names.push(("var", n, Some(part_of(n)))),
                "param.part" => names.push(("param", n, Some(part_of(n)))),
                "param.unnamed" => names.push(("param", n, None)),
                "yield.args" => given = Some(n),
                "yield" => {
                    self.yields.insert(n.start_byte(), (n, None));
                }
                "outer" => self.outer.push(n),
                "using.name" => self.shorts.push(n),
                "field.first" => {
                    names.push(("field", n, None));
                    ty = Some(n);
                }
                // Swift의 `x: inout A`
                "type" => {
                    ty = match n.kind() {
                        "parameter_modifiers" => n.next_named_sibling(),
                        _ => Some(n),
                    }
                }
                "block" => {
                    self.blocks.insert(n.start_byte(), n);
                }
                "value" => value = Some(Value::Is(n)),
                "value.inner" => value = Some(Value::Inner(n)),
                "value.err" => value = Some(Value::Failed(n)),
                "value.item" => value = Some(Value::Item(n)),
                "value.each" => value = Some(Value::Each(n, None)),
                "value.case" => case = Some(n),
                "value.unknown" => value = Some(Value::Unknown),
                "value.with" => value = Some(Value::With(n)),
                "gen" => {
                    self.gens.insert(n.start_byte(), n);
                }
                "hand" => {
                    self.hands.insert(n.start_byte(), n);
                }
                "store.of" => stored.0 = Some(n),
                "store" => stored.1 = Some(n),
                "store.value" => stored.2 = Some(n),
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
        if let (Some(of), Some(field), Some(v)) = stored {
            self.stores.push((of, field, v));
        }
        if let (Some(name), Some(Value::Is(v))) = (export, value) {
            self.exports.push((Some(name), v, false));
        }
        if let Some(y) = given.and_then(|g| self.yields.get_mut(&g.parent()?.start_byte())) {
            y.1 = given;
        }
        for (cap, n, part) in names {
            let value = match (value, part) {
                (Some(Value::Each(v, _)), p) => Some(Value::Each(v, p)),
                (Some(Value::Is(v)), Some(p)) => Some(Value::Part(v, p)),
                (v, _) => v,
            };
            self.add(cap, n, ty, value);
            let to = match cap {
                "param" => &mut self.params,
                _ => &mut self.vars,
            };
            if let Some(b) = to.get_mut(&n.start_byte()) {
                b.part = b.part.or(part);
                b.case = b.case.or(case);
            }
            if let Some(b) = self
                .fields
                .get_mut(&n.start_byte())
                .filter(|_| cap == "field")
            {
                b.of = b.of.or(of);
            }
        }
    }

    /// C 계열의 매개변수는 선언하는 꼴(`char **p`, `int (*f)(int)`, `T (&a)[3]`)이 겹쳐 규칙으로 다 적을 수 없다.
    /// 하나라도 빠지면 뒤의 것의 차례가 밀린다.
    fn c_params(&mut self, shape: &Shape<'t>, src: &[u8]) {
        let param = |n: &Node| n.kind().ends_with("parameter_declaration");
        let all = shape.all.iter().map(|i| i.node);
        for n in all.filter(|n| param(n) && !n.kind().starts_with("type_")) {
            // 이름과, 거기까지 거친 것 가운데 함수가 있는가.
            let (mut at, mut calls) = (n.child_by_field_name("declarator"), false);
            while let Some(d) = at.filter(|d| d.kind() != "identifier") {
                calls |= d.kind().ends_with("function_declarator");
                let inner = d.child_by_field_name("declarator");
                at = inner.or_else(|| {
                    d.named_child(0)
                        .filter(|c| c.kind() == "identifier" || c.kind().ends_with("_declarator"))
                });
            }
            // 함수 타입의 매개변수(`int (*f)(int x)`의 x)는 이 함수의 것이 아니다.
            let nested = std::iter::successors(shape.parent(n), |p| shape.parent(*p))
                .take_while(|p| !matches!(p.kind(), "compound_statement" | "lambda_expression"))
                .any(|p| param(&p));
            if nested {
                self.params.remove(&n.start_byte());
                self.variadic.remove(&n.start_byte());
                self.optional.remove(&n.start_byte());
                if let Some(d) = at {
                    self.params.remove(&d.start_byte());
                }
                continue;
            }
            if n.kind().starts_with("optional") {
                self.optional.insert(n.start_byte(), n);
            }
            if n.utf8_text(src).is_ok_and(|t| t.trim() == "void") {
                continue;
            }
            let name = at.unwrap_or(n);
            if self.params.contains_key(&name.start_byte()) {
                continue;
            }
            let ty = n.child_by_field_name("type").filter(|_| !calls);
            self.add("param", name, ty, None);
        }
    }

    /// 규칙이 잡지 못한 이름까지 패턴에서 읽는다.
    pub(super) fn patterns(&mut self, lang: &Lang, shape: &Shape<'t>, src: &[u8]) {
        if lang.family == "c" {
            self.c_params(shape, src);
        }
        for n in names::collect(lang, shape, src) {
            let at = n.node.start_byte();
            if self.params.contains_key(&at) {
                continue;
            }
            if lang.name == "dart" {
                self.fields.remove(&at);
            }
            let known = self.vars.contains_key(&at) || !self.assigns.contains_key(&at) && !n.assign;
            let to = if known {
                &mut self.vars
            } else {
                &mut self.assigns
            };
            let b = to.entry(at).or_insert(Bind {
                node: n.node,
                of: None,
                ty: None,
                value: None,
                part: None,
                case: None,
                wide: false,
                until: 0,
            });
            b.wide |= n.wide;
            let bare = matches!(b.value, None | Some(Value::Unknown));
            if bare && b.ty.is_none() && b.part.is_none() && b.case.is_none() {
                b.ty = n.ty;
                b.value = match (n.root, n.ty) {
                    // 적은 타입이 말해 준다.
                    (_, Some(_)) => None,
                    (names::Root::Unknown, _) => Some(Value::Unknown),
                    (root, _) => {
                        self.steps.push((root, n.steps));
                        Some(Value::Steps(self.steps.len() - 1))
                    }
                };
            }
        }
    }

    /// 함수 안에서 선언한 이름들: (함수의 자리, 이름).
    pub(super) fn locals(
        &self,
        lang: &Lang,
        shape: &Shape<'t>,
        src: &[u8],
    ) -> HashSet<(usize, String)> {
        let name = |n: Node| n.utf8_text(src).unwrap_or_default().trim().to_owned();
        // Lua의 `local x = …`는 대입으로 잡힌다.
        // Ruby에서 넣은 적이 있는 이름은 모두 지역 변수다.
        let ruby = lang.name == "ruby";
        let fresh = |b: &&Bind<'t>| {
            if ruby {
                return true;
            }
            let up = (0..3).try_fold(b.node, |n, _| shape.parent(n));
            up.is_some_and(|p| p.kind() == "variable_declaration")
        };
        self.vars
            .values()
            .chain(self.params.values())
            .chain(self.assigns.values().filter(fresh))
            .map(|b| (shape.info(b.node).func, name(b.node)))
            .filter(|(f, _)| *f != NONE)
            .collect()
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
            part: None,
            case: None,
            wide: false,
            until: 0,
        });
        b.ty = b.ty.or(ty);
        b.value = match (b.value.take(), value) {
            (None | Some(Value::Unknown), Some(v)) => Some(v),
            (old, _) => old,
        };
    }

    /// `a, b = x, y`. 오른쪽이 하나면(여럿을 돌려주는 호출) 첫 이름만 그 값으로 본다.
    fn pairs(&mut self, cap: &str, names: Node<'t>, values: Node<'t>) {
        let list = |n: Node<'t>| -> Vec<Node<'t>> {
            (0..n.named_child_count())
                .filter_map(|i| n.named_child(i as u32))
                .filter(|c| !c.kind().contains("comment"))
                .collect()
        };
        let parts = matches!(names.kind(), "tuple_pattern" | "pattern_list")
            || names.kind() == "expression_list"
                && values.named_child_count() == 1
                && values
                    .named_child(0)
                    .is_some_and(|v| v.kind().contains("call"));
        let many = matches!(
            values.kind(),
            "expression_list"
                | "tuple"
                | "tuple_expression"
                | "right_assignment_list"
                | "array"
                | "list"
        );
        // `(a,)`는 하나를 묶은 것이다.
        let single = matches!(names.kind(), "tuple_pattern" | "pattern_list")
            && (0..names.child_count())
                .filter_map(|i| names.child(i))
                .any(|c| c.kind() == ",");
        // Go의 `var a, b = f(), g()`
        let names = if names.kind() == "var_spec" {
            let mut walk = names.walk();
            names
                .children_by_field_name("name", &mut walk)
                .filter(Node::is_named)
                .collect()
        } else {
            list(names)
        };
        let parts = parts
            || values.named_child_count() == 1
                && names.len() > 1
                && values
                    .named_child(0)
                    .is_some_and(|v| v.kind().contains("call"));
        let whole = values.end_byte();
        let values = if many { list(values) } else { vec![values] };
        for (i, n) in names.iter().enumerate() {
            if !n.kind().contains("identifier") {
                continue;
            }
            let v = match values.get(i) {
                _ if parts && values.len() == 1 && (names.len() > 1 || single && !many) => {
                    Value::Part(values[0], i)
                }
                // Go의 `x, ok := m[k]`, `x, ok := v.(T)`에서 첫 이름은 그 값이다.
                Some(v)
                    if values.len() == names.len()
                        || i == 0
                            && (v.kind().contains("call")
                                || matches!(
                                    v.kind(),
                                    "index_expression"
                                        | "type_assertion_expression"
                                        | "unary_expression"
                                )) =>
                {
                    Value::Is(*v)
                }
                _ => Value::Unknown,
            };
            self.add(cap, *n, None, Some(v));
            for binds in [&mut self.vars, &mut self.assigns] {
                if let Some(b) = binds.get_mut(&n.start_byte()) {
                    b.until = whole;
                }
            }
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
            blocks: Vec::new(),
            brought_in: Vec::new(),
            braces: shape
                .all
                .iter()
                .filter(|i| lang.name == "r" && i.node.kind() == "braced_expression")
                .filter(|i| shape.parent(i.node).is_some_and(|p| p.kind() == "argument"))
                .map(|i| i.node.byte_range())
                .collect(),
            nested_types: Vec::new(),
            made_of: (areas.iter())
                .filter(|a| lang.name == "cpp" && a.node.kind() == "struct_specifier")
                .filter_map(|a| Some((a.node.start_byte(), a.def?)))
                .collect(),
            vars: Vec::new(),
            sets: Vec::new(),
            versions: HashMap::new(),
            exits: RefCell::default(),
            nest: 0,
            outer: HashSet::new(),
            lambdas: HashMap::new(),
            steps: self.steps,
            kept: Vec::new(),
            field_vars: HashMap::new(),
            opened: Vec::new(),
            shorts: self
                .shorts
                .iter()
                .map(|n| {
                    let full = n.utf8_text(src).unwrap_or_default().trim_start_matches(':');
                    (shape.info(*n).func, last_segment(full), full.to_owned())
                })
                .filter(|(f, _, _)| *f != NONE)
                .collect(),
            returns_of: self
                .returns
                .values()
                .map(|n| {
                    let i = shape.of(*n);
                    (
                        if shape.is_func(i) {
                            i
                        } else {
                            shape.info(*n).func
                        },
                        *n,
                    )
                })
                .collect(),
            params_of: RefCell::default(),
            owned: out
                .defs
                .iter()
                .filter(|d| d.kind.holds_methods())
                .flat_map(|d| d.generics.iter().cloned())
                .collect(),
            rets: HashMap::new(),
        };
        for (i, (n, _)) in calls.iter().enumerate() {
            if let Some(c) = call_node(shape, *n) {
                r.by_node.entry(c.id()).or_insert(i);
            }
        }
        for (i, (n, _)) in calls.iter().enumerate() {
            let Some(c) = call_node(shape, *n).filter(|c| r.by_node.get(&c.id()) == Some(&i))
            else {
                continue;
            };
            for (at, (_, v, _)) in r.arg_nodes(c).into_iter().enumerate() {
                if let Some(l) = lambda_in(shape, v) {
                    r.lambdas.insert(l, (i, at));
                }
            }
            if let Some(b) = c.child_by_field_name("block") {
                r.lambdas.insert(shape.of(b), (i, BLOCK));
            }
        }
        for n in self.rets.values() {
            r.rets.entry(shape.info(*n).func).or_default().push(*n);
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
        let mut closed: Vec<usize> = Vec::new();
        for a in areas {
            if let Some(d) = a.def.filter(|_| !a.holds)
                && let Some(f) = function_in(shape, a.node)
            {
                r.defs.insert(shape.of(f), d);
            }
            // R의 `test_that("…", { f <- function() … })`에 적은 것은 그 안에서만 보인다.
            if let Some(d) = a.def.filter(|d| lang.name == "r" && !out.defs[*d].nested) {
                let mut at = Some(a.node);
                while let Some(x) = at {
                    let up = shape.parent(x);
                    if x.kind() == "braced_expression" && up.is_some_and(|p| p.kind() == "argument")
                    {
                        r.blocks.push(Block {
                            within: x.byte_range(),
                            name: out.defs[d].name.clone(),
                            at: a.node.start_byte(),
                            def: d,
                        });
                        // 이 함수들은 받은 것을 새 환경에서 돌린다.
                        let call = up
                            .and_then(|a| shape.parent(a))
                            .and_then(|a| shape.parent(a));
                        let by = call.and_then(|c| c.child_by_field_name("function"));
                        if by.is_some_and(|f| {
                            matches!(r.text(f), "test_that" | "it" | "describe" | "local")
                        }) {
                            closed.push(d);
                        }
                        break;
                    }
                    at = up;
                }
            }
            if let Some(d) = a.def.filter(|d| out.defs[*d].nested) {
                let def = &out.defs[d];
                if def.kind.holds_methods() {
                    r.nested_types.push(def.name.clone());
                }
                // 먼저 선언한 변수에 나중에 넣은 함수(`let f; f = function () {}`)는 그 변수의 값이다.
                let own = shape
                    .parent(a.node)
                    .is_some_and(|p| p.kind() == "variable_declaration");
                let filled =
                    !own && matches!(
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
                    let from = if matches!(lang.name, "lua" | "r" | "python") {
                        a.node.start_byte()
                    } else {
                        0
                    };
                    r.declare(scope, &def.name, from, Sym::Def(d));
                }
            }
        }
        for d in closed {
            out.defs[d].nested = true;
        }
        for (n, i) in &self.brought {
            if out.imports[*i].local.is_some()
                && let Some(c) = call_node(shape, *n)
            {
                let whole = match out.imports[*i].item {
                    Some(_) => shape.parent(c).unwrap_or(c),
                    None => c,
                };
                r.required.insert(whole.id(), *i);
            }
        }
        r.brought_in = (self.imported.iter())
            .map(|(n, range)| (range.clone(), shape.of(*n)))
            .collect();
        for (n, range) in &self.imported {
            let scope = r.scope_for(*n, block_scoped(lang));
            // `require('m').f()`
            if range.len() == 1
                && out.imports[range.start].local.is_none()
                && let Some(c) = call_node(shape, *n)
            {
                r.required.insert(c.id(), range.start);
            }
            for i in range.clone() {
                if lang.name == "scala" && out.imports[i].open {
                    r.opened.push((*n, i));
                }
                if let Some(local) = &out.imports[i].local {
                    // `let m; … m = require('m')`는 그 변수의 값이다.
                    if range.len() == 1
                        && let Some(c) = call_node(shape, *n)
                    {
                        // `require('m').f`를 받았으면 그 전체가 들여온 것이다.
                        let whole = match out.imports[i].item {
                            Some(_) => shape.parent(c).unwrap_or(c),
                            None => c,
                        };
                        r.required.insert(whole.id(), i);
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

        // Python에서 `def go(self: P)`처럼 다른 클래스를 적은 `self`는 보통 매개변수다.
        let known: HashSet<String> = (out.defs.iter())
            .filter(|d| lang.name == "python" && d.kind.holds_methods())
            .map(|d| d.name.clone())
            .chain(
                (out.imports.iter())
                    .filter(|i| lang.name == "python" && !i.path.starts_with("typing"))
                    .filter_map(|i| i.local.clone()),
            )
            .collect();
        let told = |ty: Option<Node>| {
            ty.is_some_and(|t| {
                let t = t
                    .utf8_text(src)
                    .unwrap_or_default()
                    .trim_matches(['"', '\'']);
                let head = t.split(['[', '.', '|', ' ']).next().unwrap_or(t);
                known.contains(head) && !matches!(head, "Self" | "Any")
            })
        };

        // 1. 변수 자리와 대입을 모두 적는다. 값은 다음에 채운다(값이 뒤에 나온 변수를 가리킬 수 있다).
        let mut fields: Vec<(usize, Bind)> = Vec::new();
        let mut tops: Vec<usize> = Vec::new();
        let mut binds: Vec<(char, Bind)> = Vec::new();
        binds.extend(self.params.into_values().map(|b| ('p', b)));
        binds.extend(
            self.vars
                .into_iter()
                .filter(|(at, _)| !binds.iter().any(|(_, p)| p.node.start_byte() == *at))
                .map(|(_, b)| ('v', b))
                .collect::<Vec<_>>(),
        );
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
                        part: None,
                        case: None,
                        wide: false,
                        until: 0,
                    },
                ));
            }
        }
        binds.sort_by_key(|(_, b)| b.node.start_byte());
        let mut bare_sets: Vec<Bind> = Vec::new();
        for (how, mut b) in binds {
            if let Some((i, at)) = b.case.and_then(|c| r.lambdas.get(&shape.of(c))) {
                b.value = Some(Value::Handed((*i, *at, 0), b.part));
            }
            let unnamed = b.node.kind() == "parameter_declaration";
            let name = if unnamed {
                String::new()
            } else {
                let t = r.text(b.node).trim();
                match lang.name {
                    "rust" => t
                        .trim_start_matches("ref ")
                        .trim_start_matches("mut ")
                        .to_owned(),
                    _ => t.to_owned(),
                }
            };
            // Lua의 `local x = …`는 대입이 아니라 새 변수다.
            let fresh = how == 'a'
                && lang.name == "lua"
                && shape
                    .parent(b.node)
                    .and_then(|p| shape.parent(p))
                    .and_then(|p| shape.parent(p))
                    .is_some_and(|p| p.kind() == "variable_declaration");
            let how = match how {
                _ if fresh => 'v',
                // 이 언어들의 이름은 함수마다 하나다. 고리나 패턴에서 정해도 새 변수가 아니다.
                'v' if !block_scoped(lang) && r.comprehension(b.node).is_none() => 'a',
                how => how,
            };
            // Objective-C의 `self = [super init]`은 자기 자신이다.
            if name == "self" && lang.name == "objc" {
                continue;
            }
            let info = shape.info(b.node);
            // 몸통 없는 선언(`Status(Code code);`)의 매개변수는 쓰이는 곳이 없다.
            if how == 'p' && info.func == NONE {
                continue;
            }
            let place = areas.get(info.region).map_or(0, |a| a.inside);
            let func = info.func;
            // C에서 타입으로만 적은 함수(`(id (*)(id, SEL))f`)의 매개변수는 이 함수의 것이 아니다.
            let cast = how == 'p' && lang.family == "c" && r.in_type(b.node);
            // 매개변수가 정의에 바로 딸린 것인가. 함수 타입이나 안쪽 함수의 것이면 아니다.
            let owner = r.defs.get(&func).copied().filter(|_| how == 'p' && !cast);
            if how == 'p'
                && owner.is_none()
                && b.value.is_none()
                && let Some((i, at)) = r.lambdas.get(&func)
            {
                b.value = Some(Value::Handed(
                    (*i, *at, position(shape, func, b.node)),
                    b.part,
                ));
            }
            // `Consumer<A> c = a -> …`의 a.
            if how == 'p'
                && owner.is_none()
                && b.value.is_none()
                && b.ty.is_none()
                && func != NONE
                && let Some(ty) = r.expected_type(shape.all[func].node)
            {
                b.value = Some(Value::Taken(r.keep(ty), position(shape, func, b.node)));
            }
            // 몸통 안에 적은 매개변수(`void (*g)(int x)`, 매크로에 넘겨 구문이 깨진 블록)는 이 함수의 것이 아니다.
            let inner = how == 'p' && lang.family == "c" && owner.is_some() && {
                let node = shape.all[func].node;
                let mut walk = node.walk();
                node.named_children(&mut walk)
                    .find(|c| c.kind() == "compound_statement")
                    .is_some_and(|c| c.start_byte() < b.node.start_byte())
            };
            let (how, owner) = if inner {
                if b.ty.is_none() {
                    b.value = b.value.or(Some(Value::Unknown));
                }
                ('v', None)
            } else {
                (how, owner)
            };
            // `function f([x], y)`의 x는 매개변수가 아니라 첫 매개변수를 푼 것이다.
            let (how, owner) = if owner.is_some() && b.part.is_some() {
                b.value = b.value.or(Some(Value::Unknown));
                ('v', None)
            } else {
                (how, owner)
            };
            let looped = (how != 'p').then(|| r.comprehension(b.node)).flatten();
            // Python은 `self`를 매개변수로 적는다. 변수가 아니라 자기 자신이다.
            if how == 'p'
                && matches!(lang.name, "python" | "lua")
                && matches!(name.as_str(), "self" | "cls")
                && !told(b.ty)
                && owner.is_none_or(|d| out.places[out.defs[d].place].own.is_some())
            {
                if let Some(d) = owner {
                    out.defs[d].takes_self = true;
                }
                continue;
            }
            if how == 'a' && lang.name == "solidity" && r.lookup(b.node, &name).is_none() {
                continue;
            }
            // Python의 `except ImportError: x = None`은 들여온 것이 없을 때의 값이다.
            if lang.name == "python"
                && matches!(&b.value, Some(Value::Is(v)) if r.text(*v) == "None")
                && out
                    .imports
                    .iter()
                    .any(|i| i.branch && i.local.as_ref() == Some(&name))
            {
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
            let ty = b.ty.and_then(|t| {
                // C의 `A xs[2]`
                if lang.family == "c"
                    && shape
                        .parent(b.node)
                        .is_some_and(|p| p.kind() == "array_declarator")
                {
                    return r.ty(t).map(|t| format!("[]<{t}>"));
                }
                let bound = (lang.name == "rust" && how == 'p' && owner.is_some())
                    .then(|| r.bound(func, r.text(t)))
                    .flatten();
                bound.or_else(|| r.ty(t))
            });
            let known = (how == 'a').then(|| r.lookup(b.node, &name)).flatten();
            if how == 'a' && known.is_none() && func != NONE {
                bare_sets.push(b.clone());
            }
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
                        whole: looped.is_some(),
                        outer: how == 'a'
                            && matches!(
                                lang.family,
                                "jvm" | "csharp" | "c" | "apple" | "dart" | "js" | "solidity"
                            ),
                    });
                    out.slots.push(Slot {
                        name: name.clone(),
                        ty: None,
                        values: Vec::new(),
                        gives: Vec::new(),
                        param: (how == 'p').then_some(out.slots.len()),
                        rest: how == 'p' && r.takes_rest(b.node),
                        // Dart의 `A(this.x)`
                        field: how == 'p'
                            && shape
                                .parent(b.node)
                                .is_some_and(|p| p.kind().ends_with("_formal_parameter")),
                        any: b.ty.is_some_and(|t| {
                            matches!(
                                r.text(t).trim_end_matches('?'),
                                "object" | "Object" | "Any" | "AnyRef"
                            )
                        }),
                        block: how == 'p'
                            && shape
                                .parent(b.node)
                                .is_some_and(|p| self.blocks.contains_key(&p.start_byte())),
                        place,
                        key: matches!(lang.family, "js" | "lua" | "r")
                            .then(|| super::object_key(shape, func, &name)),
                        fixed: lang.family == "c" && {
                            let mut at = b.node;
                            while let Some(p) = shape.parent(at)
                                && p.kind().ends_with("_declarator")
                            {
                                at = p;
                            }
                            shape.parent(at).is_some_and(|p| {
                                let mut walk = p.walk();
                                p.children(&mut walk)
                                    .any(|c| c.kind() == "type_qualifier" && r.text(c) == "const")
                            })
                        },
                        each: lang.family == "c" && {
                            let up = shape.parent(b.node);
                            let on = |p: &Node| {
                                matches!(p.kind(), "pointer_declarator" | "array_declarator")
                            };
                            let next = up.filter(on).and_then(|p| shape.parent(p));
                            next.is_some_and(|p| p.kind() == "pointer_declarator")
                        },
                        pointer: shape.parent(b.node).is_some_and(|p| {
                            // `A*& a`
                            let p = match p.kind() {
                                "reference_declarator" => shape.parent(p).unwrap_or(p),
                                _ => p,
                            };
                            matches!(p.kind(), "pointer_declarator" | "array_declarator")
                        }) || b.node.kind() == "parameter_declaration"
                            && r.text(b.node).contains(['*', '[']),
                    });
                    let scope = match how {
                        'p' => func,
                        'v' if looped.is_some() => looped.unwrap_or(NONE),
                        'v' if b.wide => r.around(b.node),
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
                        _ if looped.is_some() => 0,
                        Some(
                            Value::Is(n) | Value::Inner(n) | Value::Failed(n) | Value::Part(n, _),
                        ) if how == 'v' && block_scoped(lang) => n.end_byte(),
                        Some(Value::Steps(i)) if how == 'v' && block_scoped(lang) => r
                            .source(i)
                            .map_or(0, |n| n.end_byte())
                            .max(b.node.start_byte()),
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
                    Value::Is(n)
                    | Value::Inner(n)
                    | Value::Failed(n)
                    | Value::Item(n)
                    | Value::With(n)
                    | Value::Each(n, _)
                    | Value::Part(n, _) => n.end_byte().max(b.node.end_byte()),
                    Value::Steps(i) => r
                        .source(i)
                        .map_or(0, |n| n.end_byte())
                        .max(b.node.end_byte()),
                    Value::Unknown | Value::Handed(..) | Value::Taken(..) => b.node.end_byte(),
                });
                let end = end.max(b.until);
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
            }
        }
        for (_, n) in self.labels {
            // 이름표는 바로 뒤의 매개변수에 붙는다.
            if let Some(d) = r
                .defs
                .get(&shape.of(n))
                .or_else(|| r.defs.get(&shape.info(n).func))
            {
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
        // Scala의 `def f(x: Int)(implicit s: S)`는 첫 목록만 넘겨 부른다.
        for (f, d) in r.defs.iter().filter(|_| lang.name == "scala") {
            let node = shape.all[*f].node;
            let mut walk = node.walk();
            let lists: Vec<usize> = node
                .children_by_field_name("parameters", &mut walk)
                .filter(|l| l.kind() == "parameters")
                .map(|l| {
                    let mut walk = l.walk();
                    l.named_children(&mut walk)
                        .filter(|c| c.kind() == "parameter")
                        .count()
                })
                .collect();
            out.defs[*d].later = lists.iter().skip(1).sum::<usize>();
        }
        for n in self.optional.into_values() {
            if let Some(d) = r.defs.get(&shape.info(n).func) {
                out.defs[*d].optional += 1;
            }
        }

        // 함수 안에서 필드에 넣은 것도 그 함수 안에서는 변수처럼 본다.
        for b in self.fields.values().filter(|b| b.of.is_none()) {
            let func = shape.info(b.node).func;
            let Some(value) = b.value.filter(|_| func != NONE) else {
                continue;
            };
            // 객체 리터럴의 칸이 아니라 `this.x = …`이다.
            let assigned = (0..4)
                .try_fold(b.node, |n, _| {
                    let p = shape.parent(n).ok_or(false)?;
                    if p.kind().contains("assignment") {
                        Err(true)
                    } else {
                        Ok(p)
                    }
                })
                .is_err_and(|x| x);
            if !assigned {
                continue;
            }
            let name = last_segment(r.text(b.node))
                .trim_start_matches('$')
                .to_owned();
            let v = *r.field_vars.entry((func, name.clone())).or_insert_with(|| {
                r.vars.push(Var {
                    slot: out.slots.len(),
                    func,
                    name: format!("self.{name}"),
                    sets: Vec::new(),
                    param: true,
                    whole: false,
                    outer: false,
                });
                out.slots.push(Slot {
                    name,
                    ty: None,
                    values: Vec::new(),
                    gives: Vec::new(),
                    param: None,
                    place: areas.get(shape.info(b.node).region).map_or(0, |a| a.inside),
                    key: None,
                    pointer: false,
                    fixed: false,
                    each: false,
                    rest: false,
                    block: false,
                    field: true,
                    any: false,
                });
                r.vars.len() - 1
            });
            let end = match value {
                Value::Is(n) => n.end_byte(),
                _ => b.node.end_byte(),
            };
            r.vars[v].sets.push(r.sets.len());
            r.sets.push(Set {
                end,
                node: shape.of(b.node),
                value: Some(value),
                typed: false,
            });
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

        let gives: Vec<Vec<Expr>> = (values.iter().enumerate())
            .map(|(i, v)| match (v, r.sets[i].value) {
                (Some(Expr::Lit(super::Lit::Fn)), Some(Value::Is(n))) => r.gives(n, out),
                _ => Vec::new(),
            })
            .collect();
        let returned = |sets: &[usize]| match sets.iter().all(|i| !gives[*i].is_empty()) {
            true => sets.iter().flat_map(|i| gives[*i].clone()).collect(),
            false => Vec::new(),
        };

        // 필드에 `this` 없이 넣은 것(`handler = Hit;`).
        let implied = matches!(lang.family, "jvm" | "csharp" | "dart")
            || matches!(lang.name, "swift" | "cpp");
        let inside = |n: Node| {
            let area = areas.get(shape.info(n).region);
            area.map_or(0, |a| a.inside)
        };
        let declared: HashSet<(usize, &str)> = (fields.iter())
            .map(|(at, b)| (*at, r.text(b.node)))
            .chain(
                self.fields
                    .values()
                    .map(|b| (inside(b.node), r.text(b.node))),
            )
            .collect();
        bare_sets.retain(|b| {
            let at = inside(b.node);
            implied && at != 0 && declared.contains(&(at, r.text(b.node)))
        });
        for b in bare_sets {
            let value = b.value.and_then(|v| r.value(v, out));
            if let Some(v) = value.filter(|v| !matches!(v, Expr::Lit(l) if *l != super::Lit::Fn)) {
                let me = Expr::Path("self".into());
                out.stores
                    .push((inside(b.node), me, r.text(b.node).to_owned(), v));
            }
        }
        fields.extend(self.fields.into_values().filter_map(|b| {
            if let Some(of) = b.of {
                let name = r.text(of);
                let key = match r.lookup(of, name) {
                    Some(Sym::Var(v)) => super::object_key(shape, r.vars[v].func, name),
                    _ => name.to_owned(),
                };
                let own = Some(Own::Object(key));
                let at = out
                    .places
                    .iter()
                    .position(|p| p.ns.is_empty() && p.own == own)
                    .unwrap_or_else(|| {
                        out.places.push(super::Place {
                            only: String::new(),
                            ns: String::new(),
                            own,
                            up: None,
                        });
                        out.places.len() - 1
                    });
                return Some((at, b));
            }
            // 옛 방식의 클래스: `function Foo() { this.x = …; }`
            if lang.family == "js"
                && shape
                    .parent(b.node)
                    .is_some_and(|p| p.kind() == "member_expression")
                && let Some(d) = r.defs.get(&shape.info(b.node).func)
                && out.defs[*d].kind == super::DefKind::Function
                && out.places[out.defs[*d].place].own.is_none()
                && !out.defs[*d].nested
            {
                let own = Some(Own::Object(out.defs[*d].name.clone()));
                let at = out
                    .places
                    .iter()
                    .position(|p| p.ns.is_empty() && p.own == own);
                let at = at.unwrap_or_else(|| {
                    out.places.push(super::Place {
                        only: String::new(),
                        ns: String::new(),
                        own,
                        up: None,
                    });
                    out.places.len() - 1
                });
                return Some((at, b));
            }
            // `R6Class("B", inherit = A, public = list(…))`
            if lang.name == "r" && r.text(b.node) == "inherit" {
                let list = shape.parent(b.node).and_then(|p| shape.parent(p))?;
                let within = |a: &&Region| {
                    let up = shape.parent(a.node).and_then(|p| shape.parent(p));
                    up.is_some_and(|p| p.id() == list.id())
                };
                return Some((areas.iter().find(within)?.inside, b));
            }
            let region = shape.info(b.node).region;
            let a = areas.get(region)?;
            // R의 이름 붙인 인자는 객체에 바로 든 것만 필드다.
            if lang.name == "r"
                && (!matches!(out.places[a.inside].own, Some(Own::Object(_)))
                    || shape
                        .parent(b.node)
                        .and_then(|p| shape.parent(p))
                        .and_then(|p| shape.parent(p))
                        .is_none_or(|c| c.id() != a.node.id()))
            {
                return None;
            }
            // 객체 리터럴의 칸은 그 객체에 바로 든 것만 센다. 이름 없는 타입은 칸이 목록에 싸여 있다.
            let object = matches!(out.places[a.inside].own, Some(Own::Object(_)))
                && lang.name != "r"
                && !matches!(
                    a.node.kind(),
                    "function_declaration" | "function_definition"
                )
                && !nameless_shape(shape, a.node);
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
            let mut ty = b.ty.and_then(|t| r.ty(t));
            if self.cases.contains(&b.node.start_byte())
                && let Some(Own::Def(d)) = out.places[place].own
            {
                ty = Some(format!("#{d}"));
            }
            let value = match b.value {
                Some(v) => r.value(v, out).unwrap_or(Expr::Unknown),
                // 타입도 값도 없이 적은 PHP의 선언은 다른 자리의 대입이 말해 준다.
                None if lang.name == "php" && ty.is_none() => Expr::Either(Vec::new()),
                None => Expr::Unknown,
            };
            // `local s = {}; s.super = self`의 self는 s가 아니라 이 함수의 자기 자신이다.
            let here = areas.get(shape.info(b.node).region).map_or(0, |a| a.inside);
            let value = match value {
                Expr::Path(p)
                    if here != place
                        && matches!(lang.family, "js" | "lua")
                        && (p == "self" || p.starts_with("self.")) =>
                {
                    out.slots.push(Slot {
                        values: vec![Expr::Path(p)],
                        gives: Vec::new(),
                        place: here,
                        ..Slot::default()
                    });
                    Expr::Slot(out.slots.len() - 1, String::new())
                }
                v => v,
            };
            // 튜플 구조체의 칸은 이름이 없고 타입이 그 자리에 있다.
            let first = b.ty.is_some_and(|t| t.id() == b.node.id());
            let embedded = first && lang.name == "go";
            let first = first && !embedded;
            let name = if first {
                "0".to_owned()
            } else if embedded {
                // Go에서 이름 없이 품은 것은 타입 이름이 칸 이름이다.
                let t = r.text(b.node).split('[').next().unwrap_or("");
                last_segment(t.trim_start_matches('*').trim())
            } else {
                last_segment(r.text(b.node))
                    .trim_start_matches('$')
                    .to_owned()
            };
            let written = match (lang.name, shape.of(b.node)) {
                ("cpp", i) if i != NONE => {
                    let mut at = b.node;
                    while let Some(p) = shape.parent(at)
                        && p.kind().ends_with("_declarator")
                    {
                        at = p;
                    }
                    let whole = shape.parent(at).unwrap_or(at);
                    written_type(whole, b.node, src)
                }
                _ => String::new(),
            };
            // C++의 `A xs[4];`
            let many = lang.name == "cpp"
                && shape
                    .parent(b.node)
                    .is_some_and(|p| p.kind() == "array_declarator");
            out.fields.push(Field {
                place,
                name,
                ty: ty.map(|t| if many { format!("[]<{t}>") } else { t }),
                value,
                written,
            });
        }
        if matches!(lang.name, "rust" | "swift") {
            for i in &shape.all {
                let place = areas.get(i.region).map(|a| a.inside);
                // Swift의 `case none, fit`의 none과 fit은 그 열거형의 값이다.
                if i.node.kind() == "enum_entry"
                    && let Some(place) = place
                    && i.node.child_by_field_name("data_contents").is_none()
                {
                    let mut walk = i.node.walk();
                    for c in i.node.children_by_field_name("name", &mut walk) {
                        out.fields.push(Field {
                            place,
                            name: r.text(c).to_owned(),
                            ty: Some("Self".into()),
                            value: Expr::Unknown,
                            written: String::new(),
                        });
                    }
                }
                for (name, ty) in place.into_iter().flat_map(|_| payload(i.node, &r)) {
                    out.fields.push(Field {
                        place: place.unwrap_or(0),
                        name,
                        ty: r.ty(ty),
                        value: Expr::Unknown,
                        written: String::new(),
                    });
                }
            }
        }
        // C++의 `enum kind { one };`에서 one은 kind를 감싼 곳에서 바로 보인다.
        for i in shape.all.iter().filter(|_| lang.name == "cpp") {
            if i.node.kind() != "enumerator" {
                continue;
            }
            let decl = shape.parent(i.node).and_then(|l| shape.parent(l));
            let Some(decl) = decl else {
                continue;
            };
            // `enum class`의 값은 이름을 앞에 붙여야 보인다.
            let mut walk = decl.walk();
            let closed = decl
                .children(&mut walk)
                .any(|c| matches!(c.kind(), "class" | "struct"));
            // `typedef enum { one } kind;`
            let named = decl.child_by_field_name("name").or_else(|| {
                let up = shape
                    .parent(decl)
                    .filter(|p| p.kind() == "type_definition")?;
                up.child_by_field_name("declarator")
            });
            if let (false, Some(name), Some(ty)) =
                (closed, i.node.child_by_field_name("name"), named)
            {
                let base = decl.child_by_field_name("base");
                let region = shape.info(decl).region;
                out.fields.push(Field {
                    place: areas.get(region).map_or(0, |a| a.inside),
                    name: r.text(name).to_owned(),
                    ty: r.ty(ty),
                    value: Expr::Unknown,
                    written: base.map_or("enum".to_owned(), |b| format!("enum {}", r.text(b))),
                });
            }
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
                written: String::new(),
            });
        }
        if lang.name == "cpp" {
            for i in &shape.all {
                if i.node.kind() == "function_declarator"
                    && let Some(d) = r.defaults(i.node)
                {
                    out.defaults.push(d);
                }
            }
            for a in areas {
                let Some(d) = a.def else { continue };
                let sign = a.node.child_by_field_name("declarator").and_then(|d| {
                    let mut d = d;
                    while d.kind() != "function_declarator" {
                        // `A& f() const`의 `&`에는 안쪽 이름이 없다.
                        d = d.child_by_field_name("declarator").or_else(|| {
                            (d.kind() == "reference_declarator").then(|| d.named_child(0))?
                        })?;
                    }
                    Some(d)
                });
                let fixed = sign.is_some_and(|s| {
                    let mut walk = s.walk();
                    s.named_children(&mut walk)
                        .any(|c| c.kind() == "type_qualifier" && r.text(c) == "const")
                });
                let mut walk = a.node.walk();
                let explicit = a
                    .node
                    .named_children(&mut walk)
                    .any(|c| c.kind() == "explicit_function_specifier" && r.text(c) == "explicit");
                if fixed {
                    out.defs[d].sign.insert(0, "const".to_owned());
                } else if explicit {
                    out.defs[d].sign.insert(0, "explicit".to_owned());
                }
                if let Some(s) = sign {
                    out.defs[d].written = written_type(a.node, s, src);
                }
            }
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
                } else if lang.name == "python" && returns_self(n, src) {
                    Some("Self".to_owned())
                } else if out.defs[d].generics.iter().any(|g| g == r.text(n).trim()) {
                    // 부른 쪽에서 무엇인지 정해진다.
                    type_name(r.text(n)).map(|t| format!("'{t}"))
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
        for (y, list) in self.yields.into_values() {
            let mut at = shape.info(y).region;
            while let Some(a) = areas.get(at).filter(|a| a.def.is_none()) {
                at = shape.info(a.node).region;
            }
            if let Some(d) = areas.get(at).and_then(|a| a.def) {
                let all = list.map_or(Vec::new(), |l| {
                    (0..l.named_child_count())
                        .filter_map(|i| l.named_child(i as u32))
                        .map(|c| r.expr(c, out).unwrap_or(Expr::Unknown))
                        .collect()
                });
                if !out.defs[d].yields.contains(&all) {
                    out.defs[d].yields.push(all);
                }
            }
        }
        let mut given: BTreeMap<usize, Vec<Expr>> = BTreeMap::new();
        for n in self.gens.into_values() {
            if let Some(d) = r.defs.get(&shape.info(n).func).copied() {
                let v = r.expr(n, out).unwrap_or(Expr::Unknown);
                given.entry(d).or_default().push(v);
            }
        }
        for (d, all) in given {
            // 돌려준 값이 아니라 내놓은 값들의 목록이다.
            out.defs[d].ret = vec![Expr::List(all)];
        }
        for n in self.hands.into_values() {
            if let Some(v) = r.expr(n, out)
                && !matches!(v, Expr::Unknown | Expr::Lit(_) | Expr::Type(_))
            {
                let (from, place) = super::inside(areas, shape, n);
                out.hands.push((from, place, v, n.start_position().row + 1));
            }
        }
        for i in &shape.all {
            if let Some(op) = r.op(i.node, out) {
                let (from, place) = super::inside(areas, shape, i.node);
                out.ops.push(super::Op { from, place, ..op });
            }
        }
        for (of, field, v) in self.stores {
            let base = if of.kind().contains("type") || of.kind().ends_with("_specifier") {
                r.ty(of).map(Expr::Type)
            } else {
                r.expr(of, out)
            };
            let v = match r.expr(v, out) {
                Some(Expr::Lit(super::Lit::Fn)) => Expr::Unknown,
                // 수나 글자는 부를 수 없다.
                Some(Expr::Lit(_)) => continue,
                Some(v) => v,
                None if matches!(
                    r.text(v),
                    "null" | "nil" | "None" | "undefined" | "NULL" | "nullptr"
                ) =>
                {
                    continue;
                }
                None => Expr::Unknown,
            };
            if let Some(base) = base {
                let (_, place) = super::inside(areas, shape, field);
                let name = r.text(field).to_owned();
                out.stores.push((place, base, name, v));
            }
        }
        if lang.family == "c" {
            // `struct S s = {f, g};`, `struct S all[] = {{f}, {g}};`는 적은 차례대로 필드에 넣는다.
            for i in shape
                .all
                .iter()
                .filter(|i| i.node.kind() == "initializer_list")
            {
                let Some(up) = shape.parent(i.node) else {
                    continue;
                };
                let list = up.kind() == "initializer_list";
                let Some(whole) = (if list { shape.parent(up) } else { Some(up) }) else {
                    continue;
                };
                let array = whole
                    .child_by_field_name("declarator")
                    .is_some_and(|d| d.kind() == "array_declarator");
                let ty = shape
                    .parent(whole)
                    .filter(|_| whole.kind() == "init_declarator" && array == list)
                    .and_then(|d| d.child_by_field_name("type"));
                let Some(base) = ty.and_then(|t| r.ty(t)) else {
                    continue;
                };
                let mut walk = i.node.walk();
                let each: Vec<Node> = i
                    .node
                    .named_children(&mut walk)
                    .filter(|c| !c.kind().contains("comment"))
                    .collect();
                for (n, c) in each.into_iter().enumerate() {
                    let c = match c.kind() {
                        "cast_expression" => c.child_by_field_name("value").unwrap_or(c),
                        _ => c,
                    };
                    let c = match c.kind() {
                        "pointer_expression" => c.named_child(0).unwrap_or(c),
                        _ => c,
                    };
                    let v = match c.kind() {
                        "identifier" => r.expr(c, out).unwrap_or(Expr::Unknown),
                        "null" | "number_literal" | "string_literal" | "initializer_list"
                        | "initializer_pair" => {
                            continue;
                        }
                        _ => Expr::Unknown,
                    };
                    let (_, place) = super::inside(areas, shape, c);
                    out.stores
                        .push((place, Expr::Type(base.clone()), format!("#{n}"), v));
                }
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
            if lang.name == "rust" {
                if let Some((m, list)) = within_macro(shape, *n) {
                    out.refs[i].via = r.by_name.get(&m.id()).copied();
                    out.refs[i].via_arg = r.nth(list, *n);
                }
                out.refs[i].by = recv
                    .as_ref()
                    .and_then(|v| match v {
                        Recv::Node(v) => v.named_child(0),
                        _ => None,
                    })
                    .filter(|q| q.kind() == "qualified_type")
                    .and_then(|q| q.child_by_field_name("alias"))
                    .and_then(|t| r.ty(t));
            }
            if name.is_empty() {
                // `f()()`는 f가 돌려준 것을 부른다.
                let call = shape.parent(*n);
                let call = match call {
                    Some(c) if c.kind() == "call_suffix" => shape.parent(c),
                    c => c,
                };
                let f = call.and_then(|c| {
                    c.child_by_field_name("function")
                        .or_else(|| c.child_by_field_name("name"))
                        .or_else(|| {
                            let bare = matches!(lang.name, "swift" | "kotlin");
                            c.named_child(0).filter(|_| bare)
                        })
                });
                out.refs[i].local = Some(f.and_then(|f| r.expr(f, out)).unwrap_or(Expr::Unknown));
            } else if recv.is_none() {
                out.refs[i].local = r.called(*n, &name, out);
                out.refs[i].implicit = r.implicit(*n, out);
            }
            out.refs[i].recv = recv.map(|v| match v {
                Recv::SelfRef => Expr::Path("self".into()),
                Recv::Super => Expr::Path("super".into()),
                Recv::Global => Expr::Path("::".into()),
                Recv::Shorthand(n) => r
                    .expected(n, out)
                    .map_or(Expr::Unknown, |e| Expr::TypeOf(Box::new(e))),
                Recv::Node(v)
                    if shape
                        .parent(v)
                        .is_some_and(|p| p.kind() == "qualified_identifier") =>
                {
                    Expr::Path(format!("{}::", scope_path(shape, v, src)))
                }
                // Rust의 `Default::default()`는 그 자리에 와야 하는 타입의 것을 부른다.
                Recv::Node(v)
                    if lang.name == "rust" && name == "default" && r.text(v) == "Default" =>
                {
                    match r.expected(*n, out) {
                        Some(e) => Expr::TypeOf(Box::new(e)),
                        None => Expr::Path("Default::".into()),
                    }
                }
                // Dart의 `List<A>.of(xs)`
                Recv::Node(v)
                    if lang.name == "dart"
                        && v.next_named_sibling()
                            .is_some_and(|a| a.kind() == "type_arguments") =>
                {
                    let args = v.next_named_sibling().map_or("", |a| r.text(a));
                    type_name(&format!("{}{args}", r.text(v)))
                        .map_or(Expr::Unknown, |t| Expr::TypeOf(Box::new(Expr::Type(t))))
                }
                // `!x.f()`를 `(!x).f()`로 읽는 문법이 있다. 부정은 식 전체의 것이다.
                Recv::Node(v) => match r
                    .expr(negated(v).unwrap_or(v), out)
                    .unwrap_or(Expr::Unknown)
                {
                    Expr::Slot(..)
                        if v.kind() == "identifier"
                            && shape
                                .parent(v)
                                .is_some_and(|x| x.kind() == "scoped_identifier") =>
                    {
                        Expr::Path(format!("{}::", r.text(v)))
                    }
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
            let call = call_node(shape, *n).filter(|c| r.by_node.get(&c.id()) == Some(&i));
            if let Some(c) = call.or_else(|| maker(shape, *n)) {
                out.refs[i].args = r.args(c, out);
                out.refs[i].given = r.given_types(c);
                if lang.name == "ruby"
                    && let Some(b) = c.child_by_field_name("block")
                {
                    out.refs[i].gives = r.gives(b, out);
                }
                // C의 매크로에 넘긴 코드.
                if lang.family == "c"
                    && let Some((m, at)) = r.passed_to(c)
                {
                    (out.refs[i].via, out.refs[i].via_arg) = (Some(m), Some(at));
                }
            }
        }
        // 3. 자리마다 살아 있는 값을 적어 넣는다.
        for ((_, sets, _), slot) in &r.versions {
            out.slots[*slot].values = sets.iter().filter_map(|i| values[*i].clone()).collect();
            out.slots[*slot].gives = returned(sets);
        }
        for v in &r.vars {
            out.slots[v.slot].values = v.sets.iter().filter_map(|i| values[*i].clone()).collect();
            out.slots[v.slot].gives = returned(&v.sets);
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
    // Swift의 `@autoclosure`에는 값을 적는다. 어떤 람다도 받지 않는다.
    if written.contains("@autoclosure") {
        return Some(usize::MAX);
    }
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

/// Java의 `switch` 식이 내놓는 값들.
fn yielded<'t>(n: Node<'t>, out: &mut Vec<Node<'t>>, depth: usize) {
    for i in 0..n.named_child_count() {
        let Some(c) = n.named_child(i as u32) else {
            continue;
        };
        match c.kind() {
            "yield_statement" => out.extend(c.named_child(0)),
            "expression_statement" if n.kind() == "switch_rule" => out.extend(c.named_child(0)),
            k if k.contains("lambda") || k.ends_with("_expression") || depth > 6 => {}
            _ => yielded(c, out, depth + 1),
        }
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
        "switch_expression" if matches!(lang.name, "csharp" | "dart") => named()
            .filter(|c| matches!(c.kind(), "switch_expression_arm" | "switch_expression_case"))
            .filter_map(|c| c.named_child(c.named_child_count().checked_sub(1)? as u32))
            .collect(),
        "switch_expression" if lang.name == "java" => {
            let mut all = Vec::new();
            yielded(field("body")?, &mut all, 0);
            all
        }
        "match_expression" if lang.name == "php" => {
            let body = field("body")?;
            (0..body.named_child_count())
                .filter_map(|i| {
                    let arm = body.named_child(i as u32)?;
                    arm.child_by_field_name("return_expression")
                })
                .collect()
        }
        "match_expression" if lang.name == "scala" => {
            let body = field("body")?;
            (0..body.named_child_count())
                .filter_map(|i| body.named_child(i as u32)?.child_by_field_name("body"))
                .collect()
        }
        "if" | "unless" if lang.name == "ruby" => ["consequence", "alternative"]
            .iter()
            .filter_map(|f| field(f))
            .collect(),
        "case" if lang.name == "ruby" => named()
            .filter_map(|c| match c.kind() {
                "when" => c.child_by_field_name("body"),
                "else" => Some(c),
                _ => None,
            })
            .collect(),
        "rescue_modifier" => vec![field("body")?, field("handler")?],
        "begin" | "parenthesized_statements" if lang.name == "ruby" => vec![n],
        "block" if matches!(lang.name, "rust" | "scala") => vec![n],
        "unsafe_block" => vec![named().next()?],
        "operator_assignment" | "augmented_assignment_expression" => {
            // `a ||= b`는 둘 가운데 하나고 `a += b`는 a와 같은 타입이다.
            let op = field("operator").map_or("", |o| o.kind());
            match op {
                "||=" | "??=" | "&&=" => vec![field("left")?, field("right")?],
                _ => vec![field("left")?],
            }
        }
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
                | "then"
                | "else"
                | "elsif"
                | "begin"
                | "parenthesized_statements"
        ) {
            let last = (0..n.named_child_count())
                .rev()
                .filter_map(|i| n.named_child(i as u32))
                .find(|c| {
                    !matches!(c.kind(), "rescue" | "ensure") && !c.kind().contains("comment")
                })?;
            // Rust에서 `;`로 끝낸 문장은 블록의 값이 아니다.
            if lang.name == "rust"
                && (last.kind() == "let_declaration"
                    || last.kind() == "expression_statement"
                        && last
                            .child(last.child_count().max(1) - 1)
                            .is_some_and(|c| c.kind() == ";"))
            {
                return None;
            }
            n = last;
        }
        (!leaves(n.kind())).then_some(n)
    };
    Some(all.into_iter().filter_map(tail).collect())
}

/// 식을 겹쳐 담는 한도. 이보다 깊은 것은 자동으로 만든 코드이고 저장한 것을 다시 읽지 못한다.
const MOST: usize = 40;

fn deep(e: &Expr) -> bool {
    let (mut e, mut n) = (e, 0);
    while let Expr::Field(x, _)
    | Expr::Inner(x)
    | Expr::Failed(x)
    | Expr::Item(x)
    | Expr::Each(x)
    | Expr::Part(x, _) = e
    {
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
            // Ruby의 `x.is_a?(A)`
            if let Some(t) = [".is_a?(", ".kind_of?(", ".instance_of?("]
                .iter()
                .find_map(|w| r.strip_prefix(w))
            {
                return t.split(ends).next().filter(|t| !t.is_empty());
            }
            let r = r
                .strip_prefix("instanceof ")
                .or_else(|| r.strip_prefix("is "))?
                .trim_start();
            r.split(ends).next().filter(|t| !t.is_empty())
        })
}

/// C++의 `unsigned int`, `long long`처럼 여러 낱말로 적은 수 타입을 한 이름으로.
pub(super) fn sized(text: &str) -> String {
    let count = |w: &str| text.split_whitespace().filter(|x| *x == w).count();
    let mut t = match count("unsigned") {
        0 => String::new(),
        _ => "unsigned".to_owned(),
    };
    t.push_str(&"long".repeat(count("long")));
    for w in ["short", "char", "double"] {
        t.push_str(&w.repeat(count(w)));
    }
    if t.is_empty() { "int".to_owned() } else { t }
}

/// 글자로 적은 수의 타입. 문맥에 따라 정해지는 언어면 `None`.
fn number(lang: &Lang, s: &str) -> Option<&'static str> {
    let upper = matches!(lang.name, "kotlin" | "scala");
    if !upper && !matches!(lang.name, "java" | "csharp" | "cpp" | "dart") {
        return None;
    }
    let hex = s.starts_with("0x") || s.starts_with("0X");
    let low = s.to_ascii_lowercase();
    let end = &low[low.trim_end_matches(['u', 'l', 'z']).len()..];
    if lang.name == "cpp" && !end.is_empty() {
        let real = !hex && low.contains(['.', 'e']);
        return Some(match end {
            _ if real => "longdouble",
            "u" => "unsigned",
            "l" => "long",
            "ll" => "longlong",
            "ul" | "lu" => "unsignedlong",
            "ull" | "llu" => "unsignedlonglong",
            _ => "size_t",
        });
    }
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
    /// 범위 안 어디서나 같은 값이다(Python의 `[x.f() for x in y]`).
    whole: bool,
    /// 선언 없이 대입만 한 이름. 변수를 선언하는 언어에서는 필드나 바깥의 변수다.
    outer: bool,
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

/// 형 매개변수의 이름과 조건.
type Params = std::rc::Rc<Vec<(String, String)>>;

struct Resolver<'s, 't> {
    lang: &'s Lang,
    src: &'s [u8],
    shape: &'s Shape<'t>,
    areas: &'s [Region<'t>],
    /// 범위 → 이름 → (선언 자리, 뜻하는 것). 자리 순서다.
    scopes: HashMap<usize, HashMap<String, Vec<(usize, Sym)>>>,
    /// 호출 구문의 id → 호출 순번.
    by_node: HashMap<usize, usize>,
    /// 함수 안에서 들여온 import의 순번들과 그 구문.
    brought_in: Vec<(Range<usize>, usize)>,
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
    /// R에서 인자로 넘긴 `{ … }` 안에 적은 함수.
    blocks: Vec<Block>,
    /// R에서 인자로 넘긴 `{ … }`들.
    braces: Vec<Range<usize>>,
    nested_types: Vec<String>,
    /// C++에서 구조체를 적은 자리마다 그 정의의 순번.
    made_of: HashMap<usize, usize>,
    /// 인자로 넘긴 람다의 자리 → (호출 순번, 몇째 인자).
    lambdas: HashMap<usize, (usize, usize)>,
    /// 함수의 자리 → 그 안에서 돌려준 값.
    rets: HashMap<usize, Vec<Node<'t>>>,
    vars: Vec<Var>,
    /// (함수, 구역) → 거기서 보이는 형 매개변수와 조건.
    params_of: RefCell<HashMap<(usize, usize), Params>>,
    /// 이 파일의 타입들이 정한 형 매개변수의 이름.
    owned: HashSet<String>,
    /// `Captured::steps`
    steps: Vec<(names::Root<'t>, Vec<names::Step>)>,
    /// 함수의 자리 → 적힌 반환 타입.
    returns_of: HashMap<usize, Node<'t>>,
    /// `Value::Taken`이 가리키는 타입들.
    kept: Vec<String>,
    /// (함수, 필드) → 그 함수 안에서 필드에 넣은 것들을 담은 변수.
    field_vars: HashMap<(usize, String), usize>,
    /// 통째로 들여온 값(Scala의 `import a._`): (구문, 순번).
    opened: Vec<(Node<'t>, usize)>,
    /// 함수 안에 적은 C++의 `using n::T`: (함수, 이름, 온전한 이름).
    shorts: Vec<(usize, String, String)>,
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

    /// 타입을 적은 자리(형 변환, 형 인자)에 든 것인가.
    fn in_type(&self, n: Node<'t>) -> bool {
        let func = self.shape.info(n).func;
        let mut at = self.shape.parent(n);
        while let Some(x) = at.filter(|x| func == NONE || x.id() != self.shape.all[func].node.id())
        {
            if matches!(x.kind(), "type_descriptor" | "type_name") {
                return true;
            }
            at = self.shape.parent(x);
        }
        false
    }

    /// R에서 이 자리를 돌 때 아직 담기지 않은 것인가. `x <- x()`의 x도, 다른 `test_that("…", { … })`에 적은 것도 그렇다.
    fn unset(&self, at: Node, set: usize) -> bool {
        let func = self.shape.info(at).func;
        let mut up = self.shape.parent(at);
        while let Some(x) = up.filter(|x| func == NONE || x.id() != self.shape.all[func].node.id())
        {
            if x.kind() == "binary_operator" && x.start_byte() == set {
                return true;
            }
            up = self.shape.parent(x);
        }
        self.blocks_of(set)
            .is_some_and(|b| !b.contains(&at.start_byte()))
    }

    /// R에서 인자로 넘긴 `{ … }` 가운데 이 자리를 감싼 가장 안쪽 것.
    fn blocks_of(&self, at: usize) -> Option<&Range<usize>> {
        let all = self.braces.iter().filter(|b| b.contains(&at));
        all.min_by_key(|b| b.len())
    }

    /// 이 자리에서 이름이 뜻하는 것. 안쪽 범위부터 본다. 아직 선언하지 않은 것은 나중에 도는 안쪽 함수에서만 보인다.
    fn lookup(&self, at: Node, name: &str) -> Option<Sym> {
        let here = self.shape.info(at);
        let mut scope = here.scope;
        loop {
            // 컴프리헨션의 첫 목록은 바깥에서 셈한다.
            let outside = self.lang.name == "python" && scope != NONE && {
                let kind = self.shape.all[scope].node.kind();
                kind.ends_with(COMPREHENSION.0) || kind == COMPREHENSION.1
            };
            let outside = outside && {
                let mut walk = self.shape.all[scope].node.walk();
                let first = self.shape.all[scope]
                    .node
                    .named_children(&mut walk)
                    .find(|c| c.kind() == "for_in_clause")
                    .and_then(|c| c.child_by_field_name("right"));
                first.is_some_and(|r| r.byte_range().contains(&at.start_byte()))
            };
            if !outside && let Some(all) = self.scopes.get(&scope).and_then(|s| s.get(name)) {
                // R은 그 줄이 돌기 전에는 바깥 것을 부른다.
                let unset = self.lang.name == "r"
                    && scope == here.func
                    && scope != NONE
                    && here.looped == NONE;
                let later = !block_scoped(self.lang) && !unset
                    || scope == NONE && here.func != NONE
                    || scope != NONE
                        && !self.shape.is_func(scope)
                        && self.shape.all[scope].func != here.func
                    || scope != NONE && self.shape.is_func(scope) && scope != here.func;
                let r = self.lang.name == "r";
                let later_py = scope != here.func;
                let live = |(p, _): &&(usize, Sym)| !r || !self.unset(at, *p);
                let before = all
                    .iter()
                    .rev()
                    .filter(live)
                    .find(|(p, _)| *p <= at.start_byte())
                    // Python의 안쪽 함수가 돌 때는 뒤에 다시 적은 것까지 정해져 있다.
                    .filter(|(_, s)| {
                        !(self.lang.name == "python"
                            && scope != here.func
                            && matches!(s, Sym::Def(_)))
                    })
                    .or_else(|| {
                        all.last()
                            .filter(|_| self.lang.name == "python" && later_py)
                    });
                let later = later && !(r && scope == NONE && here.func == NONE);
                // 이 언어들은 안쪽 함수에서도 나중에 선언한 지역 변수를 쓰지 못한다(`val x = run { x() }`의 안쪽 x).
                let ahead = |(_, s): &&(usize, Sym)| {
                    scope == NONE
                        || !matches!(s, Sym::Var(_))
                        || !matches!(
                            self.lang.family,
                            "jvm" | "rust" | "go" | "csharp" | "c" | "dart" | "apple"
                        )
                        || self.lang.name == "scala"
                };
                let after = || all.iter().find(live).filter(|_| later).filter(ahead);
                if let Some((_, s)) = before.or_else(after) {
                    if matches!(s, Sym::Var(v) if self.walled(here.func, self.vars[*v].func, name))
                    {
                        return None;
                    }
                    return Some(*s);
                }
            }
            if scope == NONE {
                // 가장 안쪽 자리에서, 부르기 전에 적은 마지막 것. 없으면 처음 것.
                let here = at.start_byte();
                let within = self
                    .blocks
                    .iter()
                    .filter(|b| b.within.contains(&here) && b.name == name);
                let best = within.min_by_key(|b| {
                    let late = b.at > here;
                    let far = if late { b.at - here } else { here - b.at };
                    (b.within.len(), late, far)
                });
                return best.map(|b| Sym::Def(b.def));
            }
            scope = self.shape.all[scope].scope;
        }
    }

    /// Ruby의 `def`와 PHP의 함수 안에서는 바깥의 지역 변수가 보이지 않는다.
    fn walled(&self, mut func: usize, of: usize, name: &str) -> bool {
        if !matches!(self.lang.name, "ruby" | "php") {
            return false;
        }
        while func != of && func != NONE {
            let kind = self.shape.all[func].node.kind();
            if matches!(
                kind,
                "method" | "singleton_method" | "function_definition" | "method_declaration"
            ) || kind.starts_with("anonymous_function") && self.uses(func, name).is_none()
            {
                return true;
            }
            func = self.shape.all[func].func;
        }
        false
    }

    /// PHP 클로저의 `use ($x, &$y)`에 이 이름이 있는가. 참이면 바깥 변수 자체이고 거짓이면 베낀 것이다.
    fn uses(&self, func: usize, name: &str) -> Option<bool> {
        let n = self.shape.all[func].node;
        let mut walk = n.walk();
        let list = n
            .named_children(&mut walk)
            .find(|c| c.kind() == "anonymous_function_use_clause")?;
        let mut walk = list.walk();
        list.named_children(&mut walk).find_map(|c| {
            let said = self.text(c).trim_start_matches('&').trim();
            (said == name).then(|| c.kind() == "by_ref")
        })
    }

    /// 안쪽 함수 `func`에서 이 이름에 넣은 것이 바깥 변수에 닿지 않는가.
    fn copied(&self, mut func: usize, of: usize, name: &str) -> bool {
        while self.lang.name == "php" && func != of && func != NONE {
            let kind = self.shape.all[func].node.kind();
            if kind == "arrow_function"
                || kind.starts_with("anonymous_function") && self.uses(func, name) == Some(false)
            {
                return true;
            }
            func = self.shape.all[func].func;
        }
        false
    }

    /// 이 자리에서 살아 있는 대입들과, 받은 값도 살아 있는가.
    fn alive(&self, v: usize, at: Option<Node>) -> (Vec<usize>, bool) {
        // 대입이 너무 많으면 자리마다 가리는 데 드는 일이 대입 수의 제곱이다. 무엇이 들었는지 모르는 것으로 둔다.
        let (sets, param) = if self.vars[v].whole {
            (self.vars[v].sets.clone(), false)
        } else if self.vars[v].sets.len() > MOST_SETS {
            (Vec::new(), false)
        } else {
            live::reaching(self, v, at.map(|n| self.shape.of(n)))
        };
        // 살아 있는 값이 아주 많은 것도 같다. 자리 수와 값 수의 곱으로 커진다.
        if sets.len() > MANY {
            (Vec::new(), false)
        } else {
            (sets, param)
        }
    }

    /// 변수를 쓰는 자리에서 살아 있는 값만 담은 변수. `at`이 없으면 파일을 다 돈 뒤다.
    fn version(&mut self, v: usize, at: Option<Node>, out: &mut Extracted) -> usize {
        let (sets, param) = self.alive(v, at);
        let var = &self.vars[v];
        if sets.len() == var.sets.len() && param == var.param {
            return var.slot;
        }
        let (base, name) = (var.slot, var.name.clone());
        let (was_param, python) = (var.param, self.lang.name == "python");
        *self.versions.entry((v, sets, param)).or_insert_with(|| {
            let old = &out.slots[base];
            let new = Slot {
                name,
                ty: old.ty.clone(),
                values: Vec::new(),
                gives: Vec::new(),
                param: param.then_some(base),
                place: old.place,
                key: old.key.clone(),
                pointer: old.pointer,
                fixed: old.fixed,
                each: old.each,
                rest: old.rest,
                block: old.block,
                field: old.field,
                any: old.any,
            };
            let mut new = new;
            // Python은 매개변수에 타입을 적어도 다른 것을 넣을 수 있다.
            if !param && was_param && python {
                new.ty = None;
            }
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
        if let Some(t) = self.nameless_type(n) {
            return Some(t);
        }
        // C++의 `struct A { … } a;`, `struct { … } b;`
        if self.lang.name == "cpp"
            && matches!(n.kind(), "struct_specifier" | "class_specifier")
            && n.child_by_field_name("body").is_some()
        {
            return match n.child_by_field_name("name") {
                Some(name) => self.ty(name),
                None => self.made_of.get(&n.start_byte()).map(|d| format!("#{d}")),
            };
        }
        // Objective-C의 `typeof(self) x = self`는 값이 말해 준다.
        if matches!(n.kind(), "typeof_specifier" | "decltype") {
            return None;
        }
        // C#의 `(A x, B y)`
        if self.lang.name == "csharp" && n.kind() == "tuple_type" {
            let mut walk = n.walk();
            let all = n.named_children(&mut walk).map(|c| {
                let ty = c.child_by_field_name("type").and_then(|t| self.ty(t));
                ty.unwrap_or_default()
            });
            return Some(format!("()<{}>", all.collect::<Vec<_>>().join(",")));
        }
        if self.lang.name == "solidity" && self.text(n).starts_with("function") {
            return Some("#f".to_owned());
        }
        // C++의 `unsigned int`와 `int`는 다른 오버로드를 고른다.
        let of = n
            .child_by_field_name("type")
            .filter(|_| n.kind() == "type_descriptor")
            .unwrap_or(n);
        if self.lang.name == "cpp" && of.kind() == "sized_type_specifier" {
            return Some(sized(self.text(of)));
        }
        let t = type_name(self.text(n))?;
        // Objective-C의 `id<P> x`는 P만 잡힌다. 이름이 같은 클래스가 아니다.
        if self.lang.name == "objc"
            && self
                .shape
                .parent(n)
                .is_some_and(|p| p.kind() == "protocol_reference_list")
        {
            return Some(format!("id<{t}>"));
        }
        let scope = self.type_params(n);
        if let Some((_, b)) = scope.iter().find(|(name, _)| *name == t) {
            return Some(if b.is_empty() {
                format!("'{t}")
            } else {
                b.clone()
            });
        }
        if t.contains('<') && scope.iter().any(|(name, _)| t.contains(name.as_str())) {
            // `[Element]`의 Element도 이름이 같은 타입이 아니다.
            return Some(mark(&t, &scope));
        }
        if self.nested_types.contains(&t)
            && let Some(Sym::Def(d)) = self.lookup(n, &t)
        {
            return Some(format!("#{d}"));
        }
        if let Some((head, rest)) = t
            .split_once('.')
            .filter(|(h, r)| !h.contains('<') && !r.contains('<'))
            && self.nested_types.iter().any(|x| x == head)
            && let Some(Sym::Def(d)) = self.lookup(n, head)
        {
            return Some(format!("#{d}.{rest}"));
        }
        if let Some(full) = self.short(n, &t) {
            return Some(full);
        }
        // 함수 안에서 들여온 타입.
        if self.lang.family != "js"
            && let Some(Sym::Import(i)) = self.lookup(n, &t)
        {
            return Some(format!("@{i}"));
        }
        Some(t)
    }

    /// 이름 없이 그 자리에 적은 타입(Go의 `struct{ a *A }`, TypeScript의 `{ a: A }`)과 그것의 목록.
    fn nameless_type(&self, n: Node) -> Option<String> {
        match n.kind() {
            "struct_type" | "object_type" if nameless_shape(self.shape, n) => {
                let p = n.start_position();
                Some(format!("{{{}:{}}}", p.row + 1, p.column))
            }
            "slice_type" | "array_type" | "implicit_length_array_type" | "map_type" => {
                let of = ["element", "value"]
                    .iter()
                    .find_map(|f| n.child_by_field_name(f))
                    .or_else(|| n.named_child(0))?;
                Some(format!("[]<{}>", self.nameless_type(of)?))
            }
            // TypeScript의 `Obj['a']`
            "lookup_type" => {
                let of = self.ty(n.named_child(0)?)?;
                let key = self.text(n.named_child(1)?).trim_matches(['\'', '"']);
                let plain = key.chars().all(|c| c.is_alphanumeric() || c == '_');
                (plain && !of.contains(['<', '|'])).then(|| format!("{of}.#{key}"))
            }
            "type_annotation" | "pointer_type" | "readonly_type" => {
                self.nameless_type(n.named_child(0)?)
            }
            _ => None,
        }
    }

    /// 이 자리를 감싼 함수의 형 매개변수 `T: Shape`를 적은 것이면 `Shape`.
    fn type_params(&self, n: Node) -> std::rc::Rc<Vec<(String, String)>> {
        let info = self.shape.info(n);
        let key = (info.func, info.region);
        if let Some(all) = self.params_of.borrow().get(&key) {
            return all.clone();
        }
        let text = |n: Node| self.text(n);
        let mut out: Vec<(String, String)> = Vec::new();
        let mut add = |all: Vec<(String, String)>| {
            for (name, b) in all {
                if !name.is_empty() && !out.iter().any(|(n, _)| *n == name) {
                    out.push((name, b));
                }
            }
        };
        let mut f = info.func;
        while let Some(x) = self.shape.all.get(f) {
            add(super::bounds(x.node, &text));
            f = x.func;
        }
        // `impl<S> Machine<S>`의 S. Machine이 정한 이름과 같으면 이을 때 안다.
        let mut r = info.region;
        while let Some(a) = self.areas.get(r) {
            if a.node.kind() == "impl_item" {
                let all = super::bounds(a.node, &text).into_iter();
                add(all.filter(|(n, _)| !self.owned.contains(n)).collect());
            }
            r = self.shape.info(a.node).region;
        }
        let out = std::rc::Rc::new(out);
        self.params_of.borrow_mut().insert(key, out.clone());
        out
    }

    /// 함수 안에 적은 C++의 `using n::f`로 들여온 이름이면 온전한 이름.
    fn short(&self, n: Node, name: &str) -> Option<String> {
        let mut f = self.shape.info(n).func;
        while f != NONE && !self.shorts.is_empty() {
            if let Some(x) = self.shorts.iter().find(|x| x.0 == f && x.1 == name) {
                return Some(x.2.clone());
            }
            f = self.shape.all[f].func;
        }
        None
    }

    /// 이름만으로 부른 것이 이 함수 안의 무엇인가.
    fn called(&mut self, n: Node, name: &str, out: &mut Extracted) -> Option<Expr> {
        let Some(sym) = self.lookup(n, name) else {
            return self.short(n, name).map(Expr::Path);
        };
        if matches!(sym, Sym::Var(_)) {
            // 변수와 함수의 이름이 따로인 언어에서 괄호를 붙여 부르면 함수다.
            let apart = match self.lang.name {
                "java" => true,
                "php" => !name.starts_with('$'),
                "ruby" => self.shape.parent(n).is_some_and(|p| p.kind() == "call"),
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
                    let mut e = Expr::Type(t);
                    // Dart에서 좁힌 값은 적힌 타입이기도 하다.
                    if self.lang.name == "dart" {
                        let whole = Expr::Slot(self.version(v, Some(at), out), String::new());
                        e = Expr::Field(Box::new(Expr::Either(vec![e, whole])), "is()".into());
                    }
                    return if rest.is_empty() {
                        e
                    } else {
                        Expr::Field(Box::new(e), rest)
                    };
                }
                // `node = node.next()`의 뒤의 것은 아직 필드에 든 값이다.
                if self.vars[v].outer && self.alive(v, Some(at)).0.is_empty() {
                    let name = &self.vars[v].name;
                    return Expr::Path(match rest.as_str() {
                        "" => name.clone(),
                        rest => format!("{name}.{rest}"),
                    });
                }
                Expr::Slot(self.version(v, Some(at), out), rest)
            }
            Sym::Def(d) => {
                let all = self.arms_of(d, at);
                match all.len() {
                    0 | 1 => Expr::Def(d, rest),
                    _ => Expr::Either(
                        all.into_iter()
                            .map(|d| Expr::Def(d, rest.clone()))
                            .collect(),
                    ),
                }
            }
            Sym::Import(i) => {
                let all = self.arms_of_import(i, at);
                match all.len() {
                    0 | 1 => Expr::Import(i, rest),
                    _ => Expr::Either(
                        all.into_iter()
                            .map(|i| Expr::Import(i, rest.clone()))
                            .collect(),
                    ),
                }
            }
        }
    }

    /// Python에서 `if`와 `else`에 하나씩 적은 안쪽 함수는 그 뒤에서 어느 것이든 될 수 있다.
    fn arms_of(&self, d: usize, at: Node) -> Vec<usize> {
        let mut out = vec![d];
        let of = |d: usize| self.shape.all.get(self.func_of(d)?);
        if self.lang.name != "python" {
            return out;
        }
        let Some(me) = of(d) else {
            return out;
        };
        let arm = |i: &super::shape::Info| self.shape.all.get(i.arm).map(|a| a.node.byte_range());
        // 같은 갈래 안에서 부른 것이다.
        if arm(me).is_none_or(|a| a.contains(&at.start_byte())) {
            return out;
        }
        let name = me.node.child_by_field_name("name").map(|n| self.text(n));
        let same = self.scopes.get(&me.func).and_then(|s| s.get(name?));
        for (_, s) in same.into_iter().flatten().rev() {
            let Sym::Def(x) = s else { continue };
            let Some(i) = of(*x).filter(|i| i.node.start_byte() < me.node.start_byte()) else {
                continue;
            };
            out.push(*x);
            if arm(i).is_none() {
                break;
            }
        }
        out
    }

    /// Python의 함수 안에서 갈래마다 다르게 들여온 이름도 그 뒤에서는 어느 것이든 될 수 있다.
    fn arms_of_import(&self, i: usize, at: Node) -> Vec<usize> {
        let mut out = vec![i];
        let of = |i: usize| {
            let x = self.brought_in.iter().find(|(r, _)| r.contains(&i))?;
            self.shape.all.get(x.1)
        };
        let Some(me) = of(i).filter(|_| self.lang.name == "python") else {
            return out;
        };
        let arm = |i: &super::shape::Info| self.shape.all.get(i.arm).map(|a| a.node.byte_range());
        if arm(me).is_none_or(|a| a.contains(&at.start_byte())) {
            return out;
        }
        let same = self
            .scopes
            .get(&me.func)
            .into_iter()
            .flat_map(HashMap::values);
        let same = same
            .filter(|all| (all.iter()).any(|(_, s)| matches!(s, Sym::Import(x) if *x == i)))
            .flat_map(|all| all.iter().rev());
        for (_, s) in same {
            let Sym::Import(x) = s else { continue };
            let Some(info) = of(*x).filter(|_| *x < i) else {
                continue;
            };
            out.push(*x);
            if arm(info).is_none() {
                break;
            }
        }
        out
    }

    fn func_of(&self, d: usize) -> Option<usize> {
        self.defs.iter().find(|(_, x)| **x == d).map(|(f, _)| *f)
    }

    /// `if (x instanceof A) { … }`의 안에서 x는 A다.
    fn narrowed(&self, v: usize, at: Node) -> Option<String> {
        let v = &self.vars[v];
        if self.lang.name == "dart" {
            return smart::checked(self, &v.name, &v.sets, Some(v.func), at);
        }
        self.checked(v.name.as_str(), &v.sets, at)
    }

    /// 이름이나 필드 `name`이 이 자리에서 어떤 타입인지 조건문이 확인했으면 그 타입.
    fn checked(&self, name: &str, sets: &[usize], at: Node) -> Option<String> {
        if !matches!(
            self.lang.family,
            "js" | "php" | "python" | "dart" | "go" | "ruby"
        ) && self.lang.name != "kotlin"
        {
            return None;
        }
        if self.lang.name == "dart" {
            return smart::checked(self, name, sets, None, at);
        }
        let shape = self.shape;
        let kept = |from: usize| {
            !sets
                .iter()
                .any(|s| (from..at.start_byte()).contains(&self.sets[*s].end))
        };
        let mut c = shape.of(at);
        while shape.all[c].parent != NONE && !shape.is_func(c) {
            let p = shape.all[c].parent;
            let n = shape.all[p].node;
            let here = shape.all[c].node;
            // Python의 `case A():`, Ruby의 `case x when A`
            let class = match (here.kind(), n.child_by_field_name("subject")) {
                ("case_clause", _) => {
                    let m = shape
                        .parent(n)
                        .and_then(|m| m.child_by_field_name("subject"));
                    m.filter(|m| self.text(*m) == name)
                        .and_then(|_| here.named_child(0))
                        .filter(|p| p.kind() == "case_pattern")
                        .and_then(|p| p.named_child(0))
                        .filter(|p| p.kind() == "class_pattern")
                        .and_then(|p| p.named_child(0))
                }
                _ if here.kind() == "when" && self.lang.name == "ruby" => n
                    .child_by_field_name("value")
                    .filter(|m| self.text(*m) == name)
                    .and_then(|_| here.child_by_field_name("pattern"))
                    .and_then(|p| p.named_child(0))
                    .filter(|p| matches!(p.kind(), "constant" | "scope_resolution")),
                _ => None,
            };
            if let Some(t) = class.filter(|_| kept(here.start_byte())) {
                return type_name(self.text(t));
            }
            // `x.run if x.is_a?(A)`
            if n.kind() == "if_modifier"
                && let Some(test) = n
                    .child_by_field_name("condition")
                    .filter(|t| t.id() != here.id())
                && let Some(t) = tested(self.text(test), name)
            {
                return type_name(t).filter(|t| !t.is_empty());
            }
            // 앞에서 아니면 빠져나갔다(`if (!(x instanceof A)) return;`).
            // 앞 문장을 찾는 데는 깊이만큼 걸린다. 문장이 놓이는 곳에서만 찾는다.
            let k = n.kind();
            let listed = [
                "block",
                "body",
                "program",
                "suite",
                "statements",
                "statement_list",
                "compound_statement",
                "source_file",
            ]
            .iter()
            .any(|w| k.ends_with(w));
            if listed && let Some(t) = self.refused(here, name, &kept) {
                return Some(t);
            }
            // Go의 `switch v := x.(type) { case *A: … }`, Kotlin의 `when (x) { is A -> … }`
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
            if (n.kind().starts_with("if_") || n.kind() == "if") && shape.is_arm(c) {
                let first = (0..n.named_child_count())
                    .filter_map(|i| n.named_child(i as u32))
                    .find(|x| shape.is_arm(shape.of(*x)));
                if first.is_some_and(|f| shape.of(f) == c) {
                    let start = shape.all[c].node.start_byte();
                    let head = std::str::from_utf8(&self.src[n.start_byte()..start]).unwrap_or("");
                    if let Some(t) = tested(head, name).filter(|_| kept(start)) {
                        return type_name(t).filter(|t| !t.is_empty());
                    }
                }
            }
            c = p;
        }
        None
    }

    /// 문장 `here`의 앞에, `name`이 어떤 타입이 아니면 빠져나가는 조건문이 있으면 그 타입.
    fn refused(&self, here: Node, name: &str, kept: &dyn Fn(usize) -> bool) -> Option<String> {
        let mut before = here.prev_named_sibling();
        for _ in 0..40 {
            let s = before?;
            before = s.prev_named_sibling();
            let s = if s.kind() == "expression_statement" {
                s.named_child(0)?
            } else {
                s
            };
            if !matches!(s.kind(), "if_statement" | "if_expression" | "if") {
                continue;
            }
            let body = s
                .child_by_field_name("consequence")
                .or_else(|| s.child_by_field_name("body"))
                .or_else(|| s.named_child(1))?;
            let out = live::leaves(self, self.shape.of(body));
            let more = s.child_by_field_name("alternative").is_some();
            if !out || more {
                continue;
            }
            let head =
                std::str::from_utf8(&self.src[s.start_byte()..body.start_byte()]).unwrap_or("");
            let head = head
                .trim_start_matches("if")
                .trim()
                .trim_end_matches([':', '{'])
                .trim();
            let head = match head.strip_prefix('(').and_then(|h| h.strip_suffix(')')) {
                Some(h) if unclosed_at(h, ')').is_none() => h.trim(),
                _ => head,
            };
            let plain = head
                .strip_prefix('!')
                .or_else(|| head.strip_prefix("not "))
                .map(str::trim)
                .map(
                    |h| match h.strip_prefix('(').and_then(|h| h.strip_suffix(')')) {
                        Some(h) if unclosed_at(h, ')').is_none() => h.trim().to_owned(),
                        _ => h.to_owned(),
                    },
                )
                // Kotlin의 `x !is A`, Dart의 `x is! A`
                .or_else(|| {
                    head.contains(" !is ")
                        .then(|| head.replace(" !is ", " is "))
                })
                .or_else(|| {
                    head.contains(" is! ")
                        .then(|| head.replace(" is! ", " is "))
                });
            let Some(plain) = plain.filter(|p| !p.contains("&&") && !p.contains(" and ")) else {
                continue;
            };
            if let Some(t) = tested(&plain, name).filter(|_| kept(s.end_byte())) {
                return type_name(t).filter(|t| !t.is_empty());
            }
        }
        None
    }

    /// Kotlin의 `with(x) { f() }`와 `x.apply { f() }`. 가장 안쪽 것이다.
    fn implicit(&mut self, n: Node<'t>, out: &mut Extracted) -> Option<Expr> {
        // Scala의 `import a._` 뒤에 앞을 빼고 부른 것.
        if self.lang.name == "scala" {
            let hit = self.opened.iter().rev().find(|(i, _)| {
                let scope = self.shape.info(*i).scope;
                i.end_byte() <= n.start_byte() && self.shape.holds(scope, n.start_byte())
            });
            let (node, i) = hit.copied()?;
            let path = out.imports[i].path.clone();
            let first = path.split('.').next()?;
            return match self.lookup(node, first)? {
                sym @ Sym::Var(_) => {
                    let rest = path[first.len()..].trim_start_matches('.').to_owned();
                    Some(self.symbol(sym, node, &rest, out))
                }
                _ => None,
            };
        }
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

    /// 패턴이 푼 값을 적은 자리.
    fn source(&self, i: usize) -> Option<Node<'t>> {
        match self.steps[i].0 {
            names::Root::Value(n) | names::Root::Each(n) | names::Root::Drawn(n) => Some(n),
            _ => None,
        }
    }

    /// 이 자리를 품은 `if`의 바깥 범위.
    fn around(&self, n: Node<'t>) -> usize {
        if self.lang.name == "dart" {
            // `catch (e)`의 몸통은 형제로 놓인다.
            let body = self.shape.parent(n).and_then(|c| c.next_named_sibling());
            return body.map_or(NONE, |b| self.shape.of(b));
        }
        let mut at = n;
        while let Some(p) = self.shape.parent(at) {
            if p.kind() == "if_statement" {
                return self.shape.info(p).scope;
            }
            at = p;
        }
        NONE
    }

    fn value(&mut self, v: Value<'t>, out: &mut Extracted) -> Option<Expr> {
        match v {
            Value::Is(n) => self.expr(n, out),
            Value::Inner(n) => self.expr(n, out).map(|e| Expr::Inner(Box::new(e))),
            Value::Failed(n) => self.expr(n, out).map(|e| Expr::Failed(Box::new(e))),
            Value::Item(n) => self.expr(n, out).map(|e| Expr::Item(Box::new(e))),
            Value::With(n) => self
                .expr(n, out)
                .map(|e| Expr::Field(Box::new(e), "with()".into())),
            Value::Part(n, i) => Some(match self.expr(n, out)? {
                // `[a, b] = [x, y]`
                Expr::List(all) if n.named_child_count() == all.len() && i < all.len() => {
                    all[i].clone()
                }
                e => Expr::Part(Box::new(e), i),
            }),
            Value::Each(n, part) => {
                let e = Expr::Each(Box::new(self.expr(n, out)?));
                Some(part.map_or(e.clone(), |i| Expr::Part(Box::new(e), i)))
            }
            Value::Handed((c, a, i), part) => {
                let e = Expr::Handed(c, a, i);
                Some(part.map_or(e.clone(), |i| Expr::Part(Box::new(e), i)))
            }
            Value::Steps(i) => {
                let (root, steps) = self.steps[i].clone();
                let mut e = match root {
                    names::Root::Value(n) => self.expr(n, out)?,
                    names::Root::Each(n) => Expr::Each(Box::new(self.expr(n, out)?)),
                    names::Root::Drawn(n) => {
                        Expr::Field(Box::new(self.expr(n, out)?), "<-()".to_owned())
                    }
                    names::Root::Type(n) => Expr::Type(self.ty(n)?),
                    names::Root::Owner(n) => {
                        let (owner, _) = self.text(n).rsplit_once("::")?;
                        Expr::Type(type_name(owner)?)
                    }
                    names::Root::Out(arg) => {
                        let call = call_node(self.shape, arg)?;
                        let at = self
                            .arg_nodes(call)
                            .iter()
                            .position(|(_, n, _)| arg.byte_range().contains(&n.start_byte()))?;
                        Expr::Handed(*self.by_node.get(&call.id())?, at, OUT)
                    }
                    names::Root::Param(p) => {
                        let func = self.shape.info(p).func;
                        match self.lambdas.get(&func) {
                            Some((c, a)) => Expr::Handed(*c, *a, position(self.shape, func, p)),
                            None => return Some(Expr::Unknown),
                        }
                    }
                    names::Root::Unknown => return Some(Expr::Unknown),
                };
                for s in steps {
                    let of = Box::new(e);
                    e = match s {
                        names::Step::Part(i) => match *of {
                            // 그 자리에 적은 목록이면 바로 그 원소다.
                            Expr::List(ref all) if at_place(root, all.len()) && i < all.len() => {
                                all[i].clone()
                            }
                            _ => Expr::Part(of, i),
                        },
                        names::Step::Item => Expr::Item(of),
                        names::Step::Field(name) => Expr::Field(of, name),
                        names::Step::Inner => Expr::Inner(of),
                    };
                }
                Some(e)
            }
            Value::Taken(ty, i) => Some(Expr::Taken(self.kept[ty].clone(), i)),
            Value::Unknown => Some(Expr::Unknown),
        }
    }

    /// C++에서 몸통 없이 선언만 한 함수와 거기에 적은 기본값의 수.
    fn defaults(&self, n: Node<'t>) -> Option<(Option<String>, String, Vec<String>, usize)> {
        let list = n.child_by_field_name("parameters")?;
        let mut walk = list.walk();
        let params: Vec<_> = list
            .named_children(&mut walk)
            .filter(|c| c.kind().contains("parameter"))
            .collect();
        let given = |c: &&Node| c.kind() == "optional_parameter_declaration";
        let count = params.iter().filter(given).count();
        let mut at = self.shape.parent(n)?;
        while at.kind().ends_with("_declarator") {
            at = self.shape.parent(at)?;
        }
        if !matches!(at.kind(), "declaration" | "field_declaration") {
            return None;
        }
        let up = self.shape.parent(at);
        let up = match up.filter(|p| p.kind() == "template_declaration") {
            Some(t) => self.shape.parent(t),
            None => up,
        };
        let class = up
            .filter(|p| p.kind() == "field_declaration_list")
            .and_then(|p| self.shape.parent(p))
            .and_then(|c| c.child_by_field_name("name"))
            .map(|c| last_segment(self.text(c).split('<').next().unwrap_or("")));
        // 기본값이 없으면 클래스 안의 것은 적어 둘 까닭이 없다. 함수 안의 `A a(b);`는 변수일 때가 많다.
        let inside = class.is_some() || self.shape.info(at).func != NONE;
        if count == 0 && inside {
            return None;
        }
        let params = params.iter().filter(|p| self.text(**p).trim() != "void");
        let sign = params.map(|p| {
            let mut name = *p;
            while let Some(d) = name.child_by_field_name("declarator").or_else(|| {
                // `void (*done)(int)`
                let held = matches!(
                    name.kind(),
                    "reference_declarator" | "parenthesized_declarator"
                );
                held.then(|| name.named_child(0))?
            }) {
                name = d;
            }
            match name.kind() {
                "identifier" => self.written(name),
                _ => self.written(*p),
            }
        });
        let name = last_segment(self.text(n.child_by_field_name("declarator")?));
        Some((class, name, sign.collect(), count))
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
    fn expr(&mut self, n: Node<'t>, out: &mut Extracted) -> Option<Expr> {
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
            // C++의 `"a" + b`는 글자가 아니라 문자열이다.
            if self.lang.name == "cpp" && kind == "binary_expression" {
                let mut at = n;
                while let Some(l) = at.child_by_field_name("left") {
                    let right = at.child_by_field_name("right");
                    let text = |n: Node| n.kind() == "string_literal";
                    if text(l) || right.is_some_and(text) {
                        let plus = at.child(1).is_some_and(|o| o.kind() == "+");
                        if plus {
                            return Some(Expr::Type("std::string".to_owned()));
                        }
                    }
                    at = l;
                }
            }
            if let Some(i) = self.required.get(&n.id()) {
                break Expr::Import(*i, String::new());
            }
            // PHP의 `f(...)`는 부르지 않고 함수를 값으로 만든다.
            if self.lang.name == "php" && super::first_class(n) {
                let name = self
                    .text(
                        n.child_by_field_name("function")
                            .or(n.child_by_field_name("name"))?,
                    )
                    .to_owned();
                let on = n
                    .child_by_field_name("object")
                    .or(n.child_by_field_name("scope"));
                break match on {
                    Some(o) => {
                        Expr::Field(Box::new(self.expr(o, out).unwrap_or(Expr::Unknown)), name)
                    }
                    None => Expr::Path(name),
                };
            }
            // C++의 `static_cast<A*>(p)`, `std::make_unique<A>()`
            if self.lang.name == "cpp"
                && kind == "call_expression"
                && let Some(t) = self.made(n)
            {
                break Expr::Type(t);
            }
            // Go의 `new(T)`, `make([]T, n)`, `[]T{…}`
            if self.lang.name == "go"
                && kind == "call_expression"
                && let Some(f) = n.child_by_field_name("function")
                && matches!(self.text(f), "new" | "make")
                && self.lookup(n, self.text(f)).is_none()
                && let Some(t) = n
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0))
            {
                break self.ty(t).map_or(Expr::Unknown, Expr::Type);
            }
            // Kotlin의 `val x get() = f()`, `val x by lazy { f() }`
            if kind == "getter"
                && let Some(b) = (0..n.named_child_count())
                    .filter_map(|i| n.named_child(i as u32))
                    .find(|c| c.kind() == "function_body")
                && let Some(c) = b.named_child(0).filter(|c| c.kind() != "block")
            {
                n = c;
                continue;
            }
            if kind == "property_delegate"
                && let Some(c) = n.named_child(0).filter(|c| c.kind() == "call_expression")
                && c.named_child(0).is_some_and(|l| self.text(l) == "lazy")
                && let Some(l) = c
                    .named_child(c.named_child_count().max(1) as u32 - 1)
                    .and_then(|l| l.named_child(0))
                    .filter(|l| l.kind() == "lambda_literal")
                && let Some(last) = l.named_child(l.named_child_count().max(1) as u32 - 1)
            {
                n = last;
                continue;
            }
            // R의 `list(run = f)`
            if self.lang.name == "r"
                && kind == "call"
                && let Some(Own::Object(k)) = self
                    .areas
                    .iter()
                    .find(|a| {
                        // `R6Class("A", public = list(…))`는 그 목록의 객체다.
                        let class = r6_class(self.shape, a.node, self.src);
                        a.node.id() == n.id() || class.is_some_and(|c| c.id() == n.id())
                    })
                    .and_then(|a| out.places[a.inside].own.as_ref())
            {
                break Expr::Object(k.clone());
            }
            if let Some(i) = self.by_node.get(&n.id()) {
                // TypeScript의 `await f<T>(x)`는 부른 것 안에 `await`가 든다.
                let waits = n
                    .child_by_field_name("function")
                    .is_some_and(|f| f.kind() == "await_expression");
                inner += usize::from(waits);
                break Expr::Call(*i);
            }
            // `new (class { … })()`
            if kind == "new_expression"
                && let Some(c) = n
                    .child_by_field_name("constructor")
                    .filter(|c| c.kind() == "parenthesized_expression")
                    .and_then(|c| c.named_child(0))
            {
                n = c;
                continue;
            }
            // `xs[1:]`은 xs와 같은 목록이다.
            if (kind == "slice_expression"
                || INDEXES.contains(&kind)
                    && (0..n.named_child_count())
                        .filter_map(|i| n.named_child(i as u32))
                        .skip(1)
                        .any(|c| matches!(c.kind(), "slice" | "range_expression" | "range")))
                && let Some(c) = n.named_child(0)
            {
                n = c;
                continue;
            }
            // PHP의 `A::class`
            if kind == "class_constant_access_expression" && self.text(n).ends_with("::class") {
                break n
                    .named_child(0)
                    .and_then(|t| self.ty(t))
                    .map_or(Expr::Unknown, Expr::Path);
            }
            // C#의 `Policy<int>`는 `Policy`와 다른 타입이다.
            if kind == "generic_name"
                && let Some(name) = n.named_child(0)
            {
                let args = n.named_child(1).map_or(1, |a| a.named_child_count());
                break Expr::Path(format!("{}`{args}", self.text(name)));
            }
            // 이름공간까지 적어 만든 것(`new System.Uri(x)`).
            if kind == "object_creation_expression"
                && let Some(t) = n.child_by_field_name("type").and_then(|t| self.ty(t))
                && !t.is_empty()
            {
                break Expr::Type(t);
            }
            if self.lang.name == "ruby" {
                if kind == "simple_symbol" {
                    break Expr::Path(self.text(n).to_owned());
                }
                if kind == "block_argument"
                    && let Some(s) = n.named_child(0).filter(|s| s.kind() == "simple_symbol")
                {
                    break Expr::Path(format!("&{}", self.text(s)));
                }
            }
            // Ruby에서 변수가 아닌 이름은 부르는 것이다.
            if kind == "identifier"
                && self.lang.name == "ruby"
                && let Some(i) = self.by_name.get(&n.id())
                && self.lookup(n, self.text(n)).is_none()
            {
                break Expr::Call(*i);
            }
            // `x.asInstanceOf[A]`, `(x: A)`
            if self.lang.name == "scala"
                && let Some(t) = match kind {
                    "generic_function" => n
                        .child_by_field_name("function")
                        .filter(|f| self.text(*f).ends_with(".asInstanceOf"))
                        .and_then(|_| n.child_by_field_name("type_arguments")?.named_child(0)),
                    "ascription_expression" => n.named_child(1),
                    _ => None,
                }
            {
                break self.ty(t).map_or(Expr::Unknown, Expr::Type);
            }
            // 괄호로 하나만 감싼 것.
            if kind == "tuple_expression" && self.lang.name == "swift" && n.named_child_count() == 1
            {
                n = n.named_child(0)?;
                continue;
            }
            // Swift의 `.shared`, Dart의 `.red`: 그 자리에 와야 하는 타입의 것이다.
            if let Some(name) = match kind {
                "prefix_expression" if n.child(0).is_some_and(|c| c.kind() == ".") => {
                    n.child_by_field_name("target")
                }
                "static_member_shorthand" => n.named_child(0),
                _ => None,
            } {
                let name = self.text(name).to_owned();
                break self.expected(n, out).map_or(Expr::Unknown, |e| {
                    Expr::Field(Box::new(Expr::TypeOf(Box::new(e))), name)
                });
            }
            // Dart의 `A.new`는 A를 만드는 함수다.
            if kind == "constructor_tearoff" {
                break n
                    .named_child(0)
                    .and_then(|t| self.ty(t))
                    .map_or(Expr::Unknown, Expr::Path);
            }
            if kind == "method_reference" && self.text(n).ends_with("::new") {
                break n
                    .named_child(0)
                    .and_then(|t| self.ty(t))
                    .map_or(Expr::Unknown, Expr::Path);
            }
            // `Vec::<A>::new()`, `<A as Tr>::f()`의 앞.
            if self.lang.name == "rust"
                && let Some(t) = match kind {
                    "generic_type" => Some(n),
                    "bracketed_type" => n
                        .named_child(0)
                        .map(|q| q.child_by_field_name("type").unwrap_or(q)),
                    _ => None,
                }
            {
                break self
                    .ty(t)
                    .map_or(Expr::Unknown, |t| Expr::TypeOf(Box::new(Expr::Type(t))));
            }
            // Go의 `<-ch`
            if kind == "unary_expression"
                && self.lang.name == "go"
                && n.child(0).is_some_and(|c| c.kind() == "<-")
                && self.nest < MOST
                && let Some(c) = n.child_by_field_name("operand")
            {
                self.nest += 1;
                let of = self.expr(c, out);
                self.nest -= 1;
                break of.map_or(Expr::Unknown, |e| Expr::Item(Box::new(e)));
            }
            // C++의 `*p`는 p가 껍질이면 그 안의 것이다.
            if self.lang.name == "cpp"
                && kind == "pointer_expression"
                && n.child(0).is_some_and(|c| c.kind() == "*")
                && self.nest < MOST
                && let Some(c) = n.child_by_field_name("argument")
                && match self.lookup(n, self.text(c)) {
                    // 포인터가 아닌 클래스의 값이면 그 클래스의 `operator*`가 내놓은 것이다.
                    Some(Sym::Var(v)) => {
                        let s = &out.slots[self.vars[v].slot];
                        (s.ty.as_ref()).is_some_and(|t| {
                            t.contains('<')
                                || !s.pointer && super::super::builtins::prim(t).is_none()
                        })
                    }
                    _ => c.kind() == "call_expression",
                }
            {
                self.nest += 1;
                let of = self.expr(c, out);
                self.nest -= 1;
                break of.map_or(Expr::Unknown, |e| Expr::Field(Box::new(e), "*".into()));
            }
            // 연산자를 다시 정할 수 있는 언어에서 `a + b`는 a의 연산자가 돌려준 것이다.
            if let Some(e) = self.operated(n, out) {
                break e;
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
            // Rust의 `**self`는 자기 자신이 가리키는 다른 타입의 값이다.
            if points
                && self.lang.name == "rust"
                && self
                    .text(n)
                    .split_whitespace()
                    .collect::<String>()
                    .starts_with("**")
            {
                break Expr::Unknown;
            }
            // Swift의 `x!`, Dart의 `x!`
            // Lua의 `return a, b`는 감싼 것이 아니라 여럿이다.
            let several =
                self.lang.name == "lua" && kind == "expression_list" && n.named_child_count() > 1;
            if WRAPPERS.contains(&kind) && !several || points || UNWRAPS.contains(&kind) {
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
            // Swift 문법은 `xs[0]`을 `xs(0)`처럼 읽는다.
            if self.lang.name == "swift" && super::swift_index(n) {
                match child() {
                    Some(c) if inner == 0 && items < 8 => {
                        items += 1;
                        n = c;
                        continue;
                    }
                    _ => break Expr::Unknown,
                }
            }
            if INDEXES.contains(&kind) {
                match child() {
                    // `x["이름"]`은 목록의 원소로 보지 않는다.
                    Some(c) if inner == 0 && items < 8 => {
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
                    .or_else(|| n.named_child(second as u32))
                    // Dart의 `x as A`
                    .map(|t| match t.kind() {
                        "type_cast" => t
                            .named_child(t.named_child_count().max(1) as u32 - 1)
                            .unwrap_or(t),
                        _ => t,
                    });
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
                    | "call"
                    | "class_declaration"
                    | "function_declaration"
                    | "function_definition"
            ) || kind == "object_creation_expression" && self.lang.name == "php"
            {
                let n = if kind == "object_creation_expression" {
                    n.named_child(0).and_then(nameless_body).unwrap_or(n)
                } else {
                    n
                };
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
            // Dart의 `<A>[]`, `<K, V>{}`
            if matches!(kind, "list_literal" | "set_or_map_literal")
                && let Some(given) = n.named_child(0)
                && given.kind() == "type_arguments"
            {
                let of = match (kind, given.named_child_count()) {
                    ("list_literal", _) => "List",
                    (_, 1) => "Set",
                    _ => "Map",
                };
                let ty = format!("{of}{}", self.text(given));
                break Expr::Type(type_name(&ty).filter(|t| !t.is_empty()).unwrap_or(ty));
            }
            if matches!(
                kind,
                "dictionary_literal" | "dictionary" | "hash" | "set_or_map_literal"
            ) && self.nest < MOST
            {
                let mut values: Vec<Node> = Vec::new();
                for i in 0..n.child_count().min(4 * MANY as u32) {
                    let Some(c) = n.child(i) else { continue };
                    if n.field_name_for_child(i) == Some("value") {
                        values.push(c);
                    } else if matches!(c.kind(), "pair" | "map_element") {
                        values.extend(c.child_by_field_name("value"));
                    }
                }
                self.nest += 1;
                let mut each: Vec<Expr> = Vec::new();
                for v in values.into_iter().take(MANY) {
                    let e = self.expr(v, out).unwrap_or(Expr::Unknown);
                    if !each.contains(&e) {
                        each.push(e);
                    }
                }
                self.nest -= 1;
                if !each.is_empty() {
                    break Expr::Map(each);
                }
            }
            if matches!(
                kind,
                "list"
                    | "array"
                    | "array_literal"
                    | "list_literal"
                    | "array_expression"
                    | "array_creation_expression"
                    | "implicit_array_creation_expression"
                    | "initializer_expression"
                    | "initializer_list"
                    | "collection_expression"
                    | "table_constructor"
            ) && (kind != "array_creation_expression" || self.lang.name == "php")
                && (1..=MANY).contains(&n.named_child_count())
                && self.nest < MOST
            {
                self.nest += 1;
                let mut each: Vec<Expr> = Vec::new();
                for i in 0..n.named_child_count() {
                    let c = n
                        .named_child(i as u32)
                        .filter(|c| !c.kind().contains("comment"));
                    // PHP의 `'a' => $x`
                    let c = c.and_then(|c| {
                        if c.kind() == "initializer_expression" {
                            return c.named_child(0);
                        }
                        if c.kind() == "array_element_initializer" {
                            c.named_child(c.named_child_count().checked_sub(1)? as u32)
                        } else {
                            Some(c)
                        }
                    });
                    // 목록을 풀어 넣은 것(`[...xs]`)은 그 원소들이다.
                    let spread = c.filter(|c| self.spreads(*c) && c.named_child_count() > 0);
                    if let Some(x) = spread.and_then(|c| c.named_child(0)) {
                        let e = self.expr(x, out).unwrap_or(Expr::Unknown);
                        each.push(Expr::Each(Box::new(e)));
                        continue;
                    }
                    // Lua의 `{ a, b }`, C의 `{ a, b }`
                    let c = c.and_then(|c| match c.kind() {
                        "field" => c
                            .child_by_field_name("value")
                            .filter(|_| c.child_by_field_name("name").is_none()),
                        "initializer_pair" => None,
                        _ => Some(c),
                    });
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
            if kind == "list_literal" && n.named_child_count() == 0 {
                break Expr::List(Vec::new());
            }
            if self.lang.name == "rust"
                && kind == "macro_invocation"
                && let Some(t) = match n.child_by_field_name("macro").map(|m| self.text(m)) {
                    Some("vec") => Some("Vec"),
                    Some("format") => Some("String"),
                    _ => None,
                }
            {
                // `vec![A::new(), …]`의 첫 원소.
                let list = n.named_child(n.named_child_count().max(1) as u32 - 1);
                if t == "Vec"
                    && let Some(l) = list.filter(|l| l.kind() == "token_tree")
                {
                    let first = (1..l.child_count())
                        .filter_map(|i| l.child(i))
                        .take_while(|c| !matches!(c.kind(), "," | ";" | "]"))
                        .collect::<Vec<_>>();
                    if let [.., name, args] = first[..]
                        && args.kind() == "token_tree"
                        && let Some(i) = self.by_name.get(&name.id())
                    {
                        break Expr::List(vec![Expr::Call(*i)]);
                    }
                }
                break Expr::Type(t.into());
            }
            // 우리 매크로가 남기는 값.
            if self.lang.name == "rust"
                && kind == "macro_invocation"
                && let Some(name) = n.child_by_field_name("macro")
                && let name = name.child_by_field_name("name").unwrap_or(name)
                && let Some(i) = self.by_name.get(&name.id())
            {
                break Expr::Call(*i);
            }
            if self.lang.name == "rust" && kind == "range_expression" {
                let name = if self.text(n).contains("..=") {
                    "RangeInclusive"
                } else {
                    "Range"
                };
                break Expr::Type(format!("std::ops::{name}"));
            }
            // Rust의 `b"…"`는 글자가 아니라 바이트 목록이다.
            if self.lang.name == "rust" && kind == "string_literal" && self.text(n).starts_with('b')
            {
                break Expr::Type("[]<u8>".into());
            }
            if matches!(kind, "char_literal" | "character_literal")
                && let Some(t) = match self.lang.name {
                    "cpp" | "java" | "csharp" => Some("char"),
                    "kotlin" | "scala" => Some("Char"),
                    _ => None,
                }
            {
                break Expr::Type(t.into());
            }
            // 여럿을 묶은 값.
            if (matches!(kind, "tuple" | "tuple_expression" | "record_literal")
                || kind == "expression_list" && matches!(self.lang.name, "python" | "lua"))
                && (2..=8).contains(&n.named_child_count())
                && self.nest < MOST
            {
                self.nest += 1;
                let each = (0..n.named_child_count())
                    .filter_map(|i| n.named_child(i as u32))
                    .map(|c| match c.kind() {
                        "record_field" => c
                            .named_child(c.named_child_count().max(1) as u32 - 1)
                            .unwrap_or(c),
                        _ => c,
                    })
                    .map(|c| self.expr(c, out).unwrap_or(Expr::Unknown))
                    .collect();
                self.nest -= 1;
                break Expr::Tuple(each);
            }
            if kind == "wildcard"
                && self.lang.name == "scala"
                && let Some(e) = self.underscore(n)
            {
                break e;
            }
            // `-2.0`은 `2.0`과 같은 수다.
            if matches!(
                kind,
                "unary_expression" | "prefix_expression" | "unary_operator"
            ) && self.text(n).starts_with(['-', '+'])
                && let Some(c) = child()
                && literal(c.kind()) == Some(Lit::Num)
            {
                n = c;
                continue;
            }
            // `new float[0]`
            if kind == "array_creation_expression"
                && self.lang.name == "java"
                && let Some(of) = n.child_by_field_name("type")
            {
                let mut walk = n.walk();
                let deep: usize = n
                    .named_children(&mut walk)
                    .map(|c| match c.kind() {
                        "dimensions_expr" => 1,
                        "dimensions" => self.text(c).matches('[').count(),
                        _ => 0,
                    })
                    .sum();
                let ty = format!("{}{}", self.text(of), "[]".repeat(deep));
                if let Some(t) = type_name(&ty) {
                    break Expr::Type(t);
                }
            }
            // `a == b`, `!a`는 그렇게 정한 연산자가 없으면 참거짓이다. `int(a)`는 `int`다.
            if self.lang.name == "cpp" {
                let sign = n
                    .child_by_field_name("operator")
                    .map_or("", |o| self.text(o));
                if matches!(sign, "&&" | "||" | "!" | "and" | "or" | "not") {
                    break Expr::Lit(Lit::Bool);
                }
                if matches!(sign, "==" | "!=" | "<" | ">" | "<=" | ">=")
                    && let Some(l) = n.child_by_field_name("left")
                    && self.nest < MOST
                {
                    self.nest += 1;
                    let of = self.expr(l, out);
                    self.nest -= 1;
                    break match of {
                        Some(e) if e != Expr::Unknown && !deep(&e) => {
                            Expr::Field(Box::new(e), format!("{sign}()"))
                        }
                        _ => Expr::Lit(Lit::Other),
                    };
                }
                let to = n.child_by_field_name("function");
                if let Some(to) = to.filter(|t| t.kind() == "primitive_type") {
                    break Expr::Type(self.text(to).to_owned());
                }
            }
            // C++의 `"a"sv`와 `"a"s`
            if kind == "user_defined_literal" && self.lang.name == "cpp" {
                let text = self.text(n);
                let ty = match text.rsplit('"').next() {
                    Some("sv") => "std::string_view",
                    Some("s") => "std::string",
                    _ => break Expr::Unknown,
                };
                break Expr::Type(ty.into());
            }
            if let Some(l) = literal(kind) {
                break number(self.lang, self.text(n))
                    .filter(|_| l == Lit::Num)
                    .map_or(Expr::Lit(l), |t| Expr::Type(t.into()));
            }
            let text = self.text(n);
            if FIELDS.contains(&kind)
                && text.len() < 80
                && let Some(t) = self.checked(text, &[], n)
            {
                break Expr::Type(t);
            }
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

    /// Scala에서 감싼 타입이 자기에게 붙인 이름이면 그 타입. 바로 감싼 것이면 `Some(None)`이다.
    fn alias(&self, at: Node, name: &str) -> Option<Option<String>> {
        let mut up = self.shape.parent(at);
        let mut nearest = true;
        while let Some(x) = up {
            if x.kind() == "template_body" {
                let mut walk = x.walk();
                let own = x
                    .named_children(&mut walk)
                    .find(|c| c.kind() == "self_type")
                    .and_then(|c| c.named_child(0))
                    .is_some_and(|c| self.text(c) == name);
                if own {
                    let t = self.shape.parent(x)?.child_by_field_name("name");
                    return if nearest {
                        Some(None)
                    } else {
                        t.map(|t| Some(self.text(t).to_owned()))
                    };
                }
                nearest = false;
            }
            up = self.shape.parent(x);
        }
        None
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
        // Scala의 `trait A { self => … }`에서 self는 안쪽에 만든 객체에서도 A다.
        let own;
        let (mut s, mut first) = (s, first);
        if self.lang.name == "scala"
            && self.text(at).starts_with(first)
            && let Some(outer) = self.alias(at, first)
        {
            let rest = s[first.len()..].trim_start_matches('.').to_owned();
            match outer {
                None => {
                    own = if rest.is_empty() {
                        "self".to_owned()
                    } else {
                        format!("self.{rest}")
                    };
                    (s, first) = (&own, "self");
                }
                Some(t) if rest.is_empty() => return Expr::Type(t),
                Some(t) => return Expr::Field(Box::new(Expr::Type(t)), rest),
            }
        }
        if first == "self"
            && let Some(rest) = s.strip_prefix("self.")
        {
            let (name, more) = rest.split_once('.').unwrap_or((rest, ""));
            let func = self.shape.info(at).func;
            if let Some(v) = self.field_vars.get(&(func, name.to_owned())).copied() {
                let (sets, before) = live::reaching(self, v, Some(self.shape.of(at)));
                // 이 자리에 오기 전에 꼭 넣었을 때만이다.
                if !before && !sets.is_empty() {
                    return Expr::Slot(self.version(v, Some(at), out), more.to_owned());
                }
            }
        }
        // `var self = this`를 두기도 한다. `this`라고 적은 것은 그 변수가 아니다.
        let this = first == "self" && self.text(at).trim_start_matches('$').starts_with("this");
        // JavaScript의 `function` 안의 `this`는 부르는 쪽이 정한다.
        if this && self.lang.family == "js" && self.loose_this(at, out) {
            return Expr::Unknown;
        }
        match self.lookup(at, first).filter(|_| !this) {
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
                let x = x.or_else(|| self.nameless_param(at, 0));
                let rest = s[first.len()..].split('.').filter(|p| !p.is_empty());
                x.map_or(Expr::Path(s.to_owned()), |x| {
                    rest.fold(x, |e, p| Expr::Field(Box::new(e), p.to_owned()))
                })
            }
            None if self.lang.name == "swift"
                && first.starts_with('$')
                && let Ok(i) = first[1..].parse()
                && let Some(x) = self.nameless_param(at, i) =>
            {
                let rest = s[first.len()..].split('.').filter(|p| !p.is_empty());
                rest.fold(x, |e, p| Expr::Field(Box::new(e), p.to_owned()))
            }
            None => {
                // `func f<A: I>(…) { A.run() }`의 A는 이름이 같은 타입이 아니라 형 매개변수다.
                let all = self.type_params(at);
                match all.iter().find(|(n, _)| n == first) {
                    Some((_, b)) if b.is_empty() => Expr::Unknown,
                    Some((_, b)) => {
                        let of = Expr::TypeOf(Box::new(Expr::Type(b.clone())));
                        let rest = s[first.len()..].split(['.', ':']).filter(|p| !p.is_empty());
                        rest.fold(of, |e, p| Expr::Field(Box::new(e), p.to_owned()))
                    }
                    None => Expr::Path(s.to_owned()),
                }
            }
        }
    }

    /// `this`가 무엇인지 부르는 쪽에서 정해지는 자리인가.
    fn loose_this(&self, at: Node, out: &Extracted) -> bool {
        let shape = self.shape;
        let mut f = shape.info(at).func;
        while f != NONE && shape.all[f].node.kind() == "arrow_function" {
            f = shape.all[f].func;
        }
        let Some(x) = shape.all.get(f) else {
            return false;
        };
        if !matches!(
            x.node.kind(),
            "function_expression"
                | "function_declaration"
                | "generator_function"
                | "generator_function_declaration"
        ) {
            return false;
        }
        // `function () { … }.bind(this)`
        let bound = shape.parent(x.node).is_some_and(|p| {
            let p = if p.kind() == "parenthesized_expression" {
                shape.parent(p).unwrap_or(p)
            } else {
                p
            };
            p.kind() == "member_expression" && self.text(p).trim_end().ends_with(".bind")
        });
        // `xs.forEach(function () { … }, this)`
        let told = shape.parent(x.node).is_some_and(|p| {
            p.kind() == "arguments"
                && p.named_child(p.named_child_count().max(1) as u32 - 1)
                    .is_some_and(|l| l.kind() == "this")
        });
        if bound || told {
            return false;
        }
        match self.defs.get(&f) {
            None => true,
            Some(d) => {
                let def = &out.defs[*d];
                def.kind != super::DefKind::Method && out.places[def.place].own.is_some()
            }
        }
    }

    /// 남은 인자를 모두 받는 매개변수인가. 목록 타입을 그대로 적는 언어(TypeScript, C#)는 뺀다.
    fn takes_rest(&self, name: Node<'t>) -> bool {
        let mut at = name;
        for _ in 0..4 {
            let Some(p) = self.shape.parent(at) else {
                return false;
            };
            match p.kind() {
                "spread_parameter"
                | "variadic_parameter"
                | "variadic_parameter_declaration"
                | "list_splat_pattern"
                | "splat_parameter" => return true,
                "rest_pattern" => {
                    return self
                        .shape
                        .parent(p)
                        .is_none_or(|q| q.child_by_field_name("type").is_none());
                }
                "parameter" if self.lang.name == "scala" => {
                    return p
                        .child_by_field_name("type")
                        .is_some_and(|t| t.kind() == "repeated_parameter_type");
                }
                "parameter" if self.lang.name == "kotlin" => {
                    return p.prev_named_sibling().is_some_and(|m| {
                        m.kind() == "parameter_modifiers" && self.text(m).contains("vararg")
                    });
                }
                "parameter" if self.lang.name == "swift" => {
                    return p.next_sibling().is_some_and(|d| d.kind() == "...")
                        || self.text(p).trim_end().ends_with("...");
                }
                _ => at = p,
            }
        }
        false
    }

    fn keep(&mut self, ty: String) -> usize {
        self.kept.push(ty);
        self.kept.len() - 1
    }

    /// 이 식이 놓인 자리에 적힌 타입.
    fn declared_type(&self, n: Node<'t>) -> Option<Node<'t>> {
        let shape = self.shape;
        let p = shape.parent(n)?;
        let real = |t: Node<'t>| -> Option<Node<'t>> {
            let t = if t.kind() == "type_annotation" {
                t.named_child(0)?
            } else {
                t
            };
            (!matches!(t.kind(), "implicit_type" | "inferred_type")
                && !matches!(self.text(t), "var" | "final" | "auto" | "let" | "val"))
            .then_some(t)
        };
        let noted = |x: Node<'t>| {
            let mut walk = x.walk();
            let kids: Vec<Node> = x.named_children(&mut walk).collect();
            x.child_by_field_name("type").or_else(|| {
                kids.into_iter()
                    .find(|c| matches!(c.kind(), "type_annotation" | "type"))
            })
        };
        match p.kind() {
            "property_declaration" if self.lang.name == "kotlin" => {
                let mut walk = p.walk();
                let d = p
                    .named_children(&mut walk)
                    .find(|c| c.kind() == "variable_declaration")?;
                real(d.named_child(1)?)
            }
            "property_declaration"
            | "initialized_variable_declaration"
            | "val_definition"
            | "var_definition"
            | "let_declaration"
            | "static_item"
            | "const_item"
            | "public_field_definition"
            | "var_spec" => real(noted(p)?),
            "variable_declarator" | "initialized_identifier" | "static_final_declaration" => {
                if let Some(t) = p.child_by_field_name("type") {
                    return real(t);
                }
                let up = shape.parent(p)?;
                let up = if up.kind().ends_with("_list") {
                    shape.parent(up)?
                } else {
                    up
                };
                real(noted(up)?)
            }
            _ => None,
        }
    }

    /// 그 자리에 적은 함수가 넣어지는 변수의 타입.
    fn expected_type(&self, func: Node<'t>) -> Option<String> {
        let mut at = func;
        while let Some(p) = self.shape.parent(at).filter(|p| {
            matches!(
                p.kind(),
                "parenthesized_expression" | "annotated_lambda" | "expression_list"
            )
        }) {
            at = p;
        }
        // Dart의 `void Function(A) make() => (a) => …`의 a.
        let given = || {
            let up = self.shape.parent(at)?;
            let gives = matches!(up.kind(), "function_body" | "return_statement");
            let func = self.shape.info(at).func;
            (gives && self.lang.name == "dart").then(|| self.returns_of.get(&func).copied())?
        };
        (self.declared_type(at).or_else(given)).and_then(|t| self.ty(t))
    }

    /// 이 자리에 와야 하는 타입의 값.
    fn expected(&mut self, n: Node<'t>, out: &mut Extracted) -> Option<Expr> {
        let shape = self.shape;
        let (mut at, mut items, mut inside) = (n, 0, false);
        let e = loop {
            if let Some(t) = self.declared_type(at) {
                break Expr::Type(self.ty(t)?);
            }
            let p = shape.parent(at)?;
            let i = shape.of(p);
            if let Some(call) = self.by_node.get(&p.id()).copied() {
                if inside {
                    let nth = self
                        .arg_nodes(p)
                        .iter()
                        .position(|(_, v, _)| v.byte_range().contains(&n.start_byte()))?;
                    break Expr::Wanted(call, nth);
                }
                at = p;
                continue;
            }
            if shape.is_func(i) {
                // 기본값은 돌려주는 값이 아니다.
                if !at.kind().ends_with("body")
                    && !at.kind().ends_with("block")
                    && at.kind() != "arrow_expression_clause"
                {
                    let before = at
                        .prev_named_sibling()
                        .filter(|b| b.kind() == "parameter")?;
                    let last = before.named_child(before.named_child_count().max(1) as u32 - 1)?;
                    break Expr::Type(self.ty(last)?);
                }
                let t = self.returns_of.get(&i).copied()?;
                break Expr::Type(self.ty(t)?);
            }
            // Rust의 `S { a: x, ..y }`
            if p.kind() == "field_initializer" {
                let name = self.text(p.child_by_field_name("field")?).to_owned();
                let whole = shape.parent(shape.parent(p)?)?;
                let ty = self.ty(whole.child_by_field_name("name")?)?;
                break Expr::Field(Box::new(Expr::Type(ty)), name);
            }
            if p.kind() == "base_field_initializer" {
                let whole = shape.parent(shape.parent(p)?)?;
                break Expr::Type(self.ty(whole.child_by_field_name("name")?)?);
            }
            match p.kind() {
                "value_arguments" | "value_argument" | "arguments" | "argument"
                | "argument_list" | "call_suffix" | "named_argument" => inside = true,
                "array_literal" | "list_literal" | "collection_expression" => {
                    items += 1;
                    inside = false;
                }
                "assignment" | "assignment_expression" => {
                    let left = ["left", "target"]
                        .iter()
                        .find_map(|f| p.child_by_field_name(f))?;
                    if left.id() == at.id() || self.nest >= MOST {
                        return None;
                    }
                    self.nest += 1;
                    let e = self.expr(left, out);
                    self.nest -= 1;
                    break e?;
                }
                "equality_expression" | "binary_expression" => {
                    let first = p
                        .named_child(0)
                        .filter(|f| f.id() != at.id() && self.nest < MOST)?;
                    self.nest += 1;
                    let e = self.expr(first, out);
                    self.nest -= 1;
                    break e?;
                }
                "statements"
                | "function_body"
                | "control_transfer_statement"
                | "return_statement"
                | "block"
                | "expression_statement"
                | "computed_property"
                | "computed_getter"
                | "arrow_expression_clause"
                | "if_statement"
                | "switch_statement"
                | "switch_entry"
                | "ternary_expression"
                | "conditional_expression"
                | "nil_coalescing_expression"
                | "parenthesized_expression"
                | "tuple_expression"
                | "navigation_expression"
                | "member_expression"
                | "await_expression"
                | "try_expression"
                | "prefix_expression"
                | "method_declaration"
                | "member_declaration"
                | "static_member_shorthand" => {}
                "scoped_identifier" | "return_expression" | "if_expression" | "else_clause"
                | "match_expression" | "match_block" | "match_arm"
                    if self.lang.name == "rust" => {}
                _ => return None,
            }
            at = p;
        };
        Some((0..items).fold(e, |e, _| Expr::Item(Box::new(e))))
    }

    /// C++에서 형 인자가 결과를 말해 주는 것.
    fn made(&self, call: Node<'t>) -> Option<String> {
        let mut f = call.child_by_field_name("function")?;
        while f.kind() == "qualified_identifier" {
            f = f.child_by_field_name("name")?;
        }
        if f.kind() != "template_function" {
            return None;
        }
        let name = self.text(f.child_by_field_name("name")?);
        let t = f.child_by_field_name("arguments")?.named_child(0)?;
        let t = self.ty(t)?;
        match name {
            "static_cast"
            | "dynamic_cast"
            | "reinterpret_cast"
            | "const_cast"
            | "bit_cast"
            | "any_cast"
            | "static_pointer_cast"
            | "dynamic_pointer_cast" => Some(t),
            "make_unique" | "make_shared" | "allocate_shared" => Some(format!("shared_ptr<{t}>")),
            _ => None,
        }
    }

    /// 기호로 부른 것(`a + b`, `a[i]`, `-a`). 이름과 값만 채운다.
    fn op(&mut self, n: Node<'t>, out: &mut Extracted) -> Option<super::Op> {
        let lang = self.lang.name;
        let kind = n.kind();
        let index = matches!(
            kind,
            "subscript_expression"
                | "subscript"
                | "index_expression"
                | "element_access_expression"
                | "element_reference"
                | "bracket_index_expression"
        ) || kind == "assignable_expression"
            && n.child_by_field_name("index").is_some()
            || lang == "swift" && super::swift_index(n);
        let one = matches!(
            kind,
            "unary_expression"
                | "unary_operator"
                | "unary"
                | "prefix_expression"
                | "prefix_unary_expression"
                | "postfix_unary_expression"
                | "postfix_expression"
                | "update_expression"
                | "pointer_expression"
        );
        let two = matches!(
            kind,
            "binary_expression"
                | "binary_operator"
                | "binary"
                | "comparison_operator"
                | "additive_expression"
                | "multiplicative_expression"
                | "equality_expression"
                | "relational_expression"
                | "comparison_expression"
                | "bitwise_operation"
                | "shift_expression"
                | "infix_expression"
                | "in_expression"
                | "range_expression"
        );
        let set = matches!(
            kind,
            "assignment_expression"
                | "assignment"
                | "augmented_assignment"
                | "compound_assignment_expr"
                | "operator_assignment"
        );
        if !(index || one || two || set)
            || !matches!(
                lang,
                "python"
                    | "kotlin"
                    | "cpp"
                    | "csharp"
                    | "dart"
                    | "swift"
                    | "ruby"
                    | "rust"
                    | "lua"
                    | "scala"
            )
        {
            return None;
        }
        // `a[i] = v`에 놓인 `a[i]`는 넣는 것이다.
        let written = index
            && self.shape.parent(n).is_some_and(|p| {
                let to = p
                    .child_by_field_name("left")
                    .or_else(|| p.child_by_field_name("target"))
                    .or_else(|| p.named_child(0));
                p.kind().contains("assignment")
                    && to.is_some_and(|t| t.byte_range() == n.byte_range())
            });
        let count = n.named_child_count();
        let parts: Vec<Node<'t>> = (0..count)
            .filter_map(|i| n.named_child(i as u32))
            .filter(|c| {
                !c.kind().ends_with("operator")
                    || c.kind() == "binary_operator"
                    || c.kind() == "unary_operator"
                    || c.kind() == "comparison_operator"
            })
            .filter(|c| !c.kind().contains("comment"))
            .flat_map(|c| {
                // Swift의 `a[i]`에서 i는 두 겹 안에 있다.
                if lang != "swift" || c.kind() != "call_suffix" {
                    return vec![c];
                }
                let mut walk = c.walk();
                let list = c.named_children(&mut walk).next();
                let mut out = Vec::new();
                for i in 0..list.map_or(0, |l| l.named_child_count()) {
                    let one = list.and_then(|l| l.named_child(i as u32));
                    out.extend(one.and_then(|a| a.child_by_field_name("value")));
                }
                out
            })
            .collect();
        let sign = if index {
            if written { "[]=" } else { "[]" }
        } else {
            let mut signs = (0..n.child_count())
                .filter_map(|i| n.child(i))
                .filter(|c| {
                    (!c.is_named() || c.kind().ends_with("operator"))
                        && !parts.iter().any(|p| p.id() == c.id())
                })
                .map(|c| self.text(c).trim());
            let sign = signs.next()?;
            // `a < b < c`, `not in`
            if signs.next().is_some() {
                return None;
            }
            sign
        };
        if set && (sign == "=" || sign == ":=")
            || !set && !index && parts.len() != 1 + usize::from(two)
            || parts.is_empty()
        {
            return None;
        }
        // Scala의 `a + b`는 이미 호출로 읽었다.
        if lang == "scala" && !one {
            return None;
        }
        let names = operators(lang, sign, one);
        if names.is_empty()
            || parts
                .iter()
                .any(|p| self.nest >= MOST || p.kind().contains("ERROR"))
        {
            return None;
        }
        // 이 언어들에서 `x == null`은 있는지만 본다.
        if matches!(lang, "dart" | "kotlin" | "swift")
            && parts
                .iter()
                .any(|p| matches!(self.text(*p), "null" | "nil"))
        {
            return None;
        }
        // `x in xs`는 xs에 묻는다.
        let (on, with) = if sign == "in" {
            (parts[1], vec![parts[0]])
        } else {
            (parts[0], parts[1..].to_vec())
        };
        if literal(on.kind()).is_some_and(|l| l != Lit::Other) {
            return None;
        }
        let of = self.expr(on, out)?;
        // C++의 포인터에 쓴 기호는 언어의 것이다. 포인터가 아님을 아는 변수만 본다.
        let plain = match &of {
            Expr::Unknown | Expr::Lit(_) => false,
            Expr::Slot(i, rest) if lang == "cpp" => {
                rest.is_empty() && out.slots[*i].ty.is_some() && !out.slots[*i].pointer
            }
            Expr::Type(_) => true,
            _ => lang != "cpp",
        };
        if !plain || deep(&of) {
            return None;
        }
        let with = with
            .into_iter()
            .map(|x| super::Arg {
                value: self.expr(x, out).unwrap_or(Expr::Unknown),
                ..super::Arg::default()
            })
            .collect();
        Some(super::Op {
            from: None,
            place: 0,
            line: n.start_position().row + 1,
            names,
            on: of,
            with,
        })
    }

    /// `a + b`에서 a의 연산자가 돌려준 것. 연산자를 정할 수 없는 언어나 글자·수면 `None`.
    fn operated(&mut self, n: Node<'t>, out: &mut Extracted) -> Option<Expr> {
        if !matches!(
            self.lang.name,
            "python"
                | "kotlin"
                | "cpp"
                | "csharp"
                | "dart"
                | "swift"
                | "ruby"
                | "rust"
                | "java"
                | "javascript"
                | "typescript"
                | "tsx"
                | "scala"
        ) || !matches!(
            n.kind(),
            "binary_expression"
                | "binary_operator"
                | "binary"
                | "additive_expression"
                | "multiplicative_expression"
        ) || self.nest >= MOST
        {
            return None;
        }
        let op = (0..n.child_count())
            .filter_map(|i| n.child(i))
            .find(|c| !c.is_named() || c.kind().ends_with("_operator"))?;
        let op = self.text(op);
        if !matches!(
            op,
            "+" | "-" | "*" | "/" | "~/" | "%" | "|" | "&" | "<<" | ">>" | "^" | "@"
        ) {
            return None;
        }
        let left = n.named_child(0)?;
        // `"a" + x`는 글자다.
        let end = n.named_child(n.named_child_count().max(1) as u32 - 1)?;
        if op == "+"
            && [left, end]
                .iter()
                .any(|c| literal(c.kind()) == Some(Lit::Str))
        {
            return Some(Expr::Lit(Lit::Str));
        }
        if literal(left.kind()).is_some_and(|l| l != Lit::Other) {
            return None;
        }
        self.nest += 1;
        let of = self.expr(left, out);
        self.nest -= 1;
        match of? {
            Expr::Unknown | Expr::Lit(_) => None,
            e if deep(&e) => None,
            e => Some(Expr::Field(Box::new(e), format!("{op}()"))),
        }
    }

    /// 이름 바로 뒤에 적은 형 인자들.
    fn given_types(&self, call: Node<'t>) -> Vec<String> {
        let list = |n: Node<'t>| -> Option<Node<'t>> {
            let mut walk = n.walk();
            n.named_children(&mut walk).find(|c| {
                matches!(
                    c.kind(),
                    "type_arguments" | "type_argument_list" | "template_argument_list"
                )
            })
        };
        let mut at = list(call);
        let mut n = [
            "function",
            "constructor",
            "type",
            "constructed_type",
            "name",
        ]
        .iter()
        .find_map(|f| call.child_by_field_name(f))
        .or_else(|| call.named_child(0));
        for _ in 0..4 {
            let Some(x) = n.filter(|_| at.is_none()) else {
                break;
            };
            if CALLS.contains(&x.kind()) {
                break;
            }
            at = list(x);
            n = ["name", "field", "function"]
                .iter()
                .find_map(|f| x.child_by_field_name(f))
                .or_else(|| {
                    matches!(x.kind(), "user_type" | "generic_type" | "expression")
                        .then(|| x.named_child(0))
                        .flatten()
                });
        }
        let Some(l) = at else { return Vec::new() };
        let mut walk = l.walk();
        l.named_children(&mut walk)
            .filter(|c| !c.kind().contains("comment"))
            .map(|c| {
                let points = self.lang.family == "c" && self.text(c).ends_with('*');
                let t = self.ty(c).filter(|t| !t.is_empty());
                t.map_or(String::new(), |t| if points { t + "*" } else { t })
            })
            .collect()
    }

    /// 매크로에 넘긴 코드 `list`에서 `at`이 든 인자의 순번과 인자의 수.
    fn nth(&self, list: Node, at: Node) -> Option<(usize, usize)> {
        let whole = self.text(list);
        let inside = whole.get(1..whole.len().max(2) - 1)?;
        // 클로저의 `|a, b|`는 쉼표로 나누면 틀린다.
        if inside.contains('|') {
            return None;
        }
        let all = split_top(inside.trim_end().trim_end_matches(','), ',');
        let before = inside.get(..at.start_byte().checked_sub(list.start_byte() + 1)?)?;
        Some((split_top(before, ',').len().checked_sub(1)?, all.len())).filter(|(i, n)| i < n)
    }

    /// 이 호출을 인자로 넘겨받은 호출과, 몇째 인자인지와 인자의 수.
    fn passed_to(&self, call: Node) -> Option<(usize, (usize, usize))> {
        let mut at = self.shape.all[self.shape.of(call)].node;
        loop {
            let p = self.shape.parent(at)?;
            if p.kind() == "argument_list"
                && let Some(i) = self.shape.parent(p).and_then(|c| self.by_node.get(&c.id()))
            {
                let mut walk = p.walk();
                let all: Vec<Node> = p
                    .named_children(&mut walk)
                    .filter(|c| !c.kind().contains("comment"))
                    .collect();
                let nth = all
                    .iter()
                    .position(|c| c.byte_range().contains(&at.start_byte()))?;
                return Some((*i, (nth, all.len())));
            }
            if p.kind() == "function_definition" {
                return None;
            }
            at = p;
        }
    }

    /// 이름을 적지 않은 람다의 매개변수(`it`, `$0`). 매개변수를 적은 람다는 건너뛴다.
    fn nameless_param(&self, at: Node, i: usize) -> Option<Expr> {
        let mut f = self.shape.info(at).func;
        while let Some(x) = self.shape.all.get(f) {
            if x.node.kind() != "lambda_literal" {
                return None;
            }
            let mut walk = x.node.walk();
            let named = x
                .node
                .named_children(&mut walk)
                .any(|c| matches!(c.kind(), "lambda_parameters" | "lambda_function_type"));
            if !named {
                return self.lambdas.get(&f).map(|(c, a)| Expr::Handed(*c, *a, i));
            }
            f = x.func;
        }
        None
    }

    /// Scala의 `xs.foreach(_.f())`에서 `_`.
    fn underscore(&self, n: Node) -> Option<Expr> {
        let mut at = n;
        for _ in 0..12 {
            let up = self.shape.parent(at)?;
            if matches!(up.kind(), "arguments" | "block" | "template_body") {
                break;
            }
            at = up;
        }
        let (c, a) = self.lambdas.get(&self.shape.of(at))?;
        // 같은 인자에 `_`가 또 있으면 차례대로 다음 매개변수다.
        let before = &self.src[at.start_byte()..n.start_byte()];
        let i = before.iter().filter(|b| **b == b'_').count();
        (at.id() != n.id()).then_some(Expr::Handed(*c, *a, i))
    }

    /// `f: F`에서 `F: Fn(A)`이면 그 함수 타입.
    fn bound(&self, func: usize, name: &str) -> Option<String> {
        let f = self.shape.all.get(func)?.node;
        let mut walk = f.walk();
        let lists: Vec<Node> = f
            .named_children(&mut walk)
            .filter(|c| matches!(c.kind(), "type_parameters" | "where_clause"))
            .collect();
        lists.into_iter().find_map(|l| {
            (0..l.named_child_count())
                .filter_map(|i| l.named_child(i as u32))
                .find_map(|p| {
                    let of = p
                        .child_by_field_name("name")
                        .or(p.child_by_field_name("left"))?;
                    let bounds = p.child_by_field_name("bounds")?;
                    (self.text(of) == name)
                        .then(|| function_type(self.text(bounds).trim_start_matches(':').trim()))
                        .flatten()
                })
        })
    }

    /// 이 이름을 정한 컴프리헨션.
    fn comprehension(&self, n: Node) -> Option<usize> {
        if self.lang.name != "python" {
            return None;
        }
        let mut at = n;
        for _ in 0..4 {
            at = self.shape.parent(at)?;
            if at.kind() == "for_in_clause" {
                return self.shape.parent(at).map(|p| self.shape.of(p));
            }
        }
        None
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
                Some(p)
                    if matches!(p.kind(), "identifier" | "self" | "crate" | "super")
                        || self.text(p) == "$crate" =>
                {
                    parts.push(self.text(p).trim_start_matches('$'));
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
            Expr::Slot(..) if link == "::" => Expr::Path(format!("{whole}::")),
            e => e,
        }
    }

    /// 적은 이름이 함수를 뜻할 수 있는 자리인가. 변수와 함수의 이름이 따로인 언어에서는 가리키는 문법을 써야 한다.
    fn refers(&self, n: Node) -> bool {
        let n = match n.kind() {
            "value_argument" | "argument" => n
                .named_child(n.named_child_count().max(1) as u32 - 1)
                .unwrap_or(n),
            _ => n,
        };
        let kind = n.kind();
        match self.lang.name {
            "java" => kind == "method_reference",
            "kotlin" => {
                kind == "callable_reference"
                    || kind == "navigation_expression"
                        && (0..n.child_count())
                            .filter_map(|i| n.child(i))
                            .any(|c| c.kind() == "::")
            }
            "php" | "ruby" => false,
            "rust" | "solidity" => {
                matches!(kind, "identifier" | "scoped_identifier" | "expression")
            }
            _ if self.lang.family == "c" => {
                matches!(
                    kind,
                    "identifier" | "qualified_identifier" | "pointer_expression"
                )
            }
            _ => true,
        }
    }

    /// 목록을 풀어 넘긴 인자인가.
    fn spreads(&self, n: Node) -> bool {
        let is = |k: &str| {
            matches!(
                k,
                "spread_element"
                    | "list_splat"
                    | "splat_argument"
                    | "variadic_unpacking"
                    | "spread_expression"
            )
        };
        is(n.kind())
            || self.shape.parent(n).is_some_and(|p| {
                is(p.kind())
                    || p.kind() == "argument" && p.child(0).is_some_and(|c| c.kind() == "...")
            })
    }

    /// `&x`는 1, `*x`는 -1. 포인터로 바꾼 `(A*)x`, `static_cast<A*>(x)`도 1을 더한다.
    fn points(&self, n: Node) -> i8 {
        if self.lang.name == "csharp" {
            return i8::from(self.shape.parent(n).is_some_and(|p| {
                let is = |a: Node| {
                    a.kind() == "argument"
                        && (0..a.child_count())
                            .filter_map(|i| a.child(i))
                            .any(|c| matches!(c.kind(), "ref" | "out"))
                };
                is(n) || is(p)
            }));
        }
        let (mut n, mut out) = (n, 0i8);
        while matches!(n.kind(), "pointer_expression" | "parenthesized_expression")
            && let Some(c) = n.named_child(0)
        {
            out += match n.child(0).map(|c| c.kind()) {
                Some("&") => 1,
                Some("*") => -1,
                _ => 0,
            };
            n = c;
        }
        if self.lang.name == "cpp" {
            let to = match n.kind() {
                "cast_expression" => n.child_by_field_name("type"),
                "call_expression" => n
                    .child_by_field_name("function")
                    .filter(|f| {
                        let name = f.child_by_field_name("name");
                        f.kind() == "template_function"
                            && name.is_some_and(|n| self.text(n).ends_with("_cast"))
                    })
                    .and_then(|f| f.child_by_field_name("arguments")?.named_child(0)),
                _ => None,
            };
            out += i8::from(to.is_some_and(|t| self.text(t).ends_with('*')));
        }
        out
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

    /// 람다가 돌려주는 값들.
    fn gives(&mut self, value: Node<'t>, out: &mut Extracted) -> Vec<Expr> {
        let Some(l) = lambda_in(self.shape, value) else {
            return Vec::new();
        };
        let n = self.shape.all[l].node;
        let last = |n: Node<'t>| {
            (0..n.named_child_count())
                .rev()
                .filter_map(|i| n.named_child(i as u32))
                .find(|c| !c.kind().contains("comment"))
        };
        let mut all: Vec<Node> = self.rets.get(&l).cloned().unwrap_or_default();
        // 마지막 문장이 곧 돌려주는 값인 언어와, 식 하나로 적은 람다.
        let implicit = matches!(
            self.lang.name,
            "kotlin" | "ruby" | "rust" | "scala" | "swift"
        );
        let mut tail = if self.shape.is_func(l) {
            n.child_by_field_name("body").or_else(|| last(n))
        } else {
            Some(n)
        };
        while let Some(t) = tail
            && matches!(
                t.kind(),
                "block"
                    | "statement_block"
                    | "compound_statement"
                    | "statements"
                    | "block_body"
                    | "body_statement"
                    | "function_expression_body"
                    | "case_block"
                    | "case_clause"
            )
        {
            tail = last(t).filter(|_| implicit || t.kind() == "function_expression_body");
        }
        let head = |k: &str| k.contains("parameter") || k == "lambda_function_type";
        all.extend(
            tail.filter(|t| !head(t.kind()) && !leaves(t.kind()) && !t.kind().ends_with("block")),
        );
        let mut seen = std::collections::HashSet::new();
        all.retain(|n| seen.insert(n.id()));
        if all.len() > MANY || self.nest >= MOST {
            return vec![Expr::Unknown];
        }
        self.nest += 1;
        let out = all.into_iter().filter_map(|n| self.expr(n, out)).collect();
        self.nest -= 1;
        out
    }

    fn args(&mut self, call: Node<'t>, out: &mut Extracted) -> Vec<Arg> {
        self.arg_nodes(call)
            .into_iter()
            .map(|(name, value, trailing)| Arg {
                name,
                arity: self.arity(value),
                points: self.points(value),
                spread: self.spreads(value),
                refers: self.refers(value),
                gives: self.gives(value, out),
                value: if trailing {
                    Expr::Lit(Lit::Fn)
                } else {
                    self.expr(value, out).unwrap_or(Expr::Unknown)
                },
            })
            .collect()
    }

    /// 인자마다 붙인 이름, 값, 괄호 뒤에 붙인 클로저인가.
    fn arg_nodes(&self, call: Node<'t>) -> Vec<(Option<String>, Node<'t>, bool)> {
        if matches!(call.kind(), "struct_expression" | "composite_literal") {
            return Vec::new();
        }
        if matches!(call.kind(), "declaration" | "compound_literal_expression") {
            let mut walk = call.walk();
            let inner = call.children_by_field_name("declarator", &mut walk).next();
            let list = inner.unwrap_or(call).child_by_field_name("value");
            return list.map_or(Vec::new(), |l| {
                (0..l.named_child_count())
                    .filter_map(|i| l.named_child(i as u32))
                    .filter(|c| !c.kind().contains("comment"))
                    .map(|c| (None, c, false))
                    .collect()
            });
        }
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
        let mut result = Vec::new();
        // Kotlin과 Scala의 `a f b`
        if call.kind() == "infix_expression" {
            return call
                .named_child(2)
                .map(|x| (None, x, false))
                .into_iter()
                .collect();
        }
        if self.lang.name == "scala" && matches!(list.kind(), "case_block" | "block") {
            let one = if list.kind() == "block" && list.named_child_count() == 1 {
                list.named_child(0).unwrap_or(list)
            } else {
                list
            };
            return vec![(None, one, false)];
        }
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
                    "type_conversion_expression" => field != Some("operand"),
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
            result.push((name, value, false));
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
                    result.push((Some(TRAILING.to_owned()), c, true));
                }
            }
        }
        // Scala의 `xs.foldLeft(0)((n, x) => …)`는 한 함수에 인자를 나눠 넘긴 것이다.
        if self.lang.name == "scala"
            && let Some(p) = self.shape.parent(call).filter(|p| {
                p.kind() == "call_expression"
                    && p.child_by_field_name("function")
                        .is_some_and(|f| f.id() == call.id())
            })
        {
            // `f(x)(using y)`의 뒤의 것은 언어가 채우기도 하는 것이다.
            let using = p.child_by_field_name("arguments").is_some_and(|a| {
                self.text(a)
                    .trim_start_matches('(')
                    .trim_start()
                    .starts_with("using ")
            });
            if !using {
                result.extend(self.arg_nodes(p));
            }
        }
        result
    }
}

/// 기호가 부르는 함수의 이름들. `one`은 값 하나에 쓴 것(`-a`)이다.
fn operators(lang: &str, sign: &str, one: bool) -> Vec<String> {
    let base = sign.strip_suffix('=').filter(|b| {
        !b.is_empty() && !matches!(sign, "==" | "!=" | "<=" | ">=" | "[]=" | "===" | "!==")
    });
    let all: &[&str] = match (lang, sign) {
        ("dart", "!=") => &["operator=="],
        ("dart", "[]=") => &["operator[]="],
        ("csharp", "[]" | "[]=") => &["this"],
        ("cpp", "[]" | "[]=") => &["operator[]"],
        ("cpp" | "csharp" | "dart", _) => {
            let own = format!("operator{sign}");
            return match base {
                // C++의 `a += b`는 `operator+`를 부르지 않는다.
                Some(_) if lang == "cpp" => vec![own],
                Some(b) => vec![own, format!("operator{b}")],
                None => vec![own],
            };
        }
        ("swift", "[]" | "[]=") => &["subscript"],
        ("swift" | "ruby", _) => {
            if lang == "ruby" && one {
                return match sign {
                    "-" | "+" => vec![format!("{sign}@")],
                    _ => vec![sign.to_owned()],
                };
            }
            // Ruby의 `a += b`는 언제나 `a = a + b`다.
            return match base {
                Some(b) if lang == "ruby" => vec![b.to_owned()],
                Some(b) => vec![sign.to_owned(), b.to_owned()],
                None if sign == "!=" => vec!["!=".to_owned(), "==".to_owned()],
                None => vec![sign.to_owned()],
            };
        }
        ("scala", _) => return vec![format!("unary_{sign}")],
        ("kotlin", _) => match (sign, one) {
            ("-", true) => &["unaryMinus"],
            ("+", true) => &["unaryPlus"],
            ("!", true) => &["not"],
            ("++", _) => &["inc"],
            ("--", _) => &["dec"],
            ("+", _) => &["plus"],
            ("-", _) => &["minus"],
            ("*", _) => &["times"],
            ("/", _) => &["div"],
            ("%", _) => &["rem"],
            ("+=", _) => &["plusAssign", "plus"],
            ("-=", _) => &["minusAssign", "minus"],
            ("*=", _) => &["timesAssign", "times"],
            ("/=", _) => &["divAssign", "div"],
            ("%=", _) => &["remAssign", "rem"],
            ("==" | "!=", _) => &["equals"],
            ("<" | ">" | "<=" | ">=", _) => &["compareTo"],
            ("in" | "!in", _) => &["contains"],
            ("..", _) => &["rangeTo"],
            ("..<", _) => &["rangeUntil"],
            ("[]", _) => &["get"],
            ("[]=", _) => &["set"],
            _ => &[],
        },
        ("rust", _) => match (sign, one) {
            ("-", true) => &["neg"],
            ("!", true) => &["not"],
            ("+", _) => &["add"],
            ("-", _) => &["sub"],
            ("*", _) => &["mul"],
            ("/", _) => &["div"],
            ("%", _) => &["rem"],
            ("|", _) => &["bitor"],
            ("&", _) => &["bitand"],
            ("^", _) => &["bitxor"],
            ("<<", _) => &["shl"],
            (">>", _) => &["shr"],
            ("+=", _) => &["add_assign"],
            ("-=", _) => &["sub_assign"],
            ("*=", _) => &["mul_assign"],
            ("/=", _) => &["div_assign"],
            ("%=", _) => &["rem_assign"],
            ("|=", _) => &["bitor_assign"],
            ("&=", _) => &["bitand_assign"],
            ("^=", _) => &["bitxor_assign"],
            ("==" | "!=", _) => &["eq"],
            ("<" | ">" | "<=" | ">=", _) => &["partial_cmp"],
            ("[]", _) => &["index"],
            ("[]=", _) => &["index_mut"],
            _ => &[],
        },
        ("python", _) => match (sign, one) {
            ("-", true) => &["__neg__"],
            ("+", true) => &["__pos__"],
            ("~", true) => &["__invert__"],
            ("+", _) => &["__add__"],
            ("-", _) => &["__sub__"],
            ("*", _) => &["__mul__"],
            ("/", _) => &["__truediv__"],
            ("//", _) => &["__floordiv__"],
            ("%", _) => &["__mod__"],
            ("**", _) => &["__pow__"],
            ("@", _) => &["__matmul__"],
            ("|", _) => &["__or__"],
            ("&", _) => &["__and__"],
            ("^", _) => &["__xor__"],
            ("<<", _) => &["__lshift__"],
            (">>", _) => &["__rshift__"],
            ("+=", _) => &["__iadd__", "__add__"],
            ("-=", _) => &["__isub__", "__sub__"],
            ("*=", _) => &["__imul__", "__mul__"],
            ("/=", _) => &["__itruediv__", "__truediv__"],
            ("|=", _) => &["__ior__", "__or__"],
            ("&=", _) => &["__iand__", "__and__"],
            ("==", _) => &["__eq__"],
            ("!=", _) => &["__ne__", "__eq__"],
            ("<", _) => &["__lt__"],
            (">", _) => &["__gt__"],
            ("<=", _) => &["__le__"],
            (">=", _) => &["__ge__"],
            ("in", _) => &["__contains__"],
            ("[]", _) => &["__getitem__"],
            ("[]=", _) => &["__setitem__"],
            _ => &[],
        },
        ("lua", _) => match (sign, one) {
            ("-", true) => &["__unm"],
            ("#", true) => &["__len"],
            ("+", _) => &["__add"],
            ("-", _) => &["__sub"],
            ("*", _) => &["__mul"],
            ("/", _) => &["__div"],
            ("%", _) => &["__mod"],
            ("^", _) => &["__pow"],
            ("..", _) => &["__concat"],
            ("==" | "~=", _) => &["__eq"],
            ("<" | ">", _) => &["__lt"],
            ("<=" | ">=", _) => &["__le"],
            _ => &[],
        },
        _ => &[],
    };
    all.iter().map(|n| (*n).to_owned()).collect()
}

struct Block {
    within: Range<usize>,
    name: String,
    at: usize,
    def: usize,
}

/// 열거형의 값마다 품은 것(`One(A)`의 `One.0`, `Two { a: A }`의 `Two.a`)과 튜플 구조체의 둘째부터의 칸.
fn payload<'t>(n: Node<'t>, r: &Resolver<'_, 't>) -> Vec<(String, Node<'t>)> {
    let types = |n: Node<'t>, field: &str| -> Vec<Node<'t>> {
        (0..n.child_count())
            .filter(|i| n.field_name_for_child(*i) == Some(field))
            .filter_map(|i| n.child(i))
            .filter(Node::is_named)
            .collect()
    };
    let body = n.child_by_field_name("body");
    match (n.kind(), body) {
        ("enum_variant", Some(b)) => {
            let name = n.child_by_field_name("name").map_or("", |x| r.text(x));
            if b.kind() == "ordered_field_declaration_list" {
                let all = types(b, "type").into_iter().enumerate();
                return all.map(|(i, t)| (format!("{name}.{i}"), t)).collect();
            }
            (0..b.named_child_count())
                .filter_map(|i| b.named_child(i as u32))
                .filter_map(|f| {
                    Some((
                        f.child_by_field_name("name")?,
                        f.child_by_field_name("type")?,
                    ))
                })
                .map(|(x, t)| (format!("{name}.{}", r.text(x)), t))
                .collect()
        }
        ("struct_item", Some(b)) if b.kind() == "ordered_field_declaration_list" => {
            let all = types(b, "type").into_iter().enumerate().skip(1);
            all.map(|(i, t)| (i.to_string(), t)).collect()
        }
        ("enum_entry", _) => {
            let mut name = "";
            let mut out = Vec::new();
            for i in 0..n.child_count() {
                let Some(c) = n.child(i) else { continue };
                match n.field_name_for_child(i) {
                    Some("name") if c.kind() == "simple_identifier" => name = r.text(c),
                    Some("data_contents") if c.kind() == "enum_type_parameters" => out.extend(
                        types(c, "name")
                            .into_iter()
                            .enumerate()
                            .map(|(i, t)| (format!("{name}.{i}"), t)),
                    ),
                    _ => {}
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

/// 목록 리터럴의 원소를 모두 다르게 적었는가. 같은 것은 하나로 합쳐 적으므로 자리가 밀린다.
fn at_place(root: names::Root, n: usize) -> bool {
    matches!(root, names::Root::Value(v) if v.named_child_count() == n)
}

/// 타입 글자 안의 형 매개변수 앞에 `'`를 붙인다.
fn mark(ty: &str, scope: &[(String, String)]) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::new();
    let mut rest = ty;
    while let Some(i) = rest.find(word) {
        let end = rest[i..].find(|c| !word(c)).map_or(rest.len(), |e| i + e);
        out.push_str(&rest[..i]);
        // `Element.Kind`의 앞부분은 그대로 둔다.
        let alone = !rest[..i].ends_with(['.', ':', '\'']) && !rest[end..].starts_with(['.', ':']);
        if alone && scope.iter().any(|(n, _)| n == &rest[i..end]) {
            out.push('\'');
        }
        out.push_str(&rest[i..end]);
        rest = &rest[end..];
    }
    out + rest
}

/// 매크로에 넘긴 코드 안이면 그 매크로의 이름을 적은 구문.
fn within_macro<'t>(shape: &Shape<'t>, n: Node<'t>) -> Option<(Node<'t>, Node<'t>)> {
    let mut at = n;
    let mut inside = false;
    while let Some(p) = shape.parent(at) {
        match p.kind() {
            "token_tree" => inside = true,
            "macro_invocation" if inside || at.kind() == "token_tree" => {
                let m = p.child_by_field_name("macro")?;
                return Some((m.child_by_field_name("name").unwrap_or(m), at));
            }
            _ if inside => return None,
            _ => {}
        }
        if at.kind() == "token_tree" && p.kind() == "token_tree" {
            // `outer!(inner!(f()))`의 안쪽 것.
            let bang = at.prev_sibling().filter(|b| b.kind() == "!");
            if let Some(name) = bang
                .and_then(|b| b.prev_sibling())
                .filter(|m| m.kind() == "identifier")
            {
                return Some((name, at));
            }
        }
        at = p;
    }
    None
}

/// 컴프리헨션 구문의 이름.
const COMPREHENSION: (&str, &str) = ("_comprehension", "generator_expression");

/// 괄호 없이 뒤에 붙인 Ruby의 블록을 넘긴 자리(`Expr::Handed`의 둘째).
pub(in crate::graph) const BLOCK: usize = 999;
/// `Expr::Handed`의 셋째 칸이 이것이면 람다가 받는 값이 아니라 인자로 돌려준 값이다(C#의 `out`).
pub(in crate::graph) const OUT: usize = 15;

/// 인자 하나가 람다면 그 자리. 람다처럼 넘긴 `{ case … }`와 `_`를 쓴 식도 그 자리다(Scala).
fn lambda_in(shape: &Shape, n: Node) -> Option<usize> {
    let mut n = n;
    loop {
        let i = shape.of(n);
        if shape.is_func(i) || n.kind() == "case_block" {
            return Some(i);
        }
        let wraps = matches!(
            n.kind(),
            "annotated_lambda"
                | "value_argument"
                | "argument"
                | "call_argument"
                | "parenthesized_expression"
        );
        if !wraps {
            return (shape.parent(n).is_some_and(|p| p.kind() == "arguments")
                && n.is_named()
                && matches!(n.kind(), "call_expression" | "field_expression"))
            .then_some(i);
        }
        n = n.named_child(n.named_child_count().checked_sub(1)? as u32)?;
    }
}

/// 함수 `func`의 몇째 매개변수에 든 이름인가.
fn position(shape: &Shape, func: usize, name: Node) -> usize {
    let mut at = name;
    while let Some(p) = shape.parent(at) {
        let up = shape.of(p);
        let list = matches!(
            p.kind(),
            "lambda_parameters"
                | "closure_parameters"
                | "formal_parameters"
                | "inferred_parameters"
                | "parameter_list"
                | "parameters"
                | "formal_parameter_list"
                | "block_parameters"
                | "bindings"
                | "lambda_function_type_parameters"
        );
        if list && shape.all[up].parent == func
            || list && shape.info(p).func == func && p.kind() == "lambda_function_type_parameters"
        {
            return (0..p.child_count())
                .filter_map(|i| p.child(i))
                .take_while(|c| c.start_byte() < at.start_byte())
                .filter(|c| c.kind() == ",")
                .count();
        }
        if up == func {
            break;
        }
        at = p;
    }
    0
}

/// 괄호 뒤에 붙인 클로저의 이름표 자리에 적는 것. 매개변수의 이름을 적지 않으므로 마지막 매개변수로 본다.
pub(in crate::graph) const TRAILING: &str = "{}";

/// 이름 없는 클래스를 만드는 구문의 몸통.
/// Python의 `def __enter__(self: T) -> T`. 형 변수로 적은 자기 자신이다.
fn returns_self(ret: Node, src: &[u8]) -> bool {
    let text = |n: Node| n.utf8_text(src).unwrap_or_default().trim().to_owned();
    let list = ret
        .parent()
        .and_then(|f| f.child_by_field_name("parameters"));
    list.and_then(|l| l.named_child(0))
        .filter(|p| p.kind() == "typed_parameter")
        .and_then(|p| p.child_by_field_name("type"))
        .is_some_and(|t| text(t) == text(ret))
}

fn nameless_shape(shape: &Shape, n: Node) -> bool {
    n.is_named()
        && n.named_child_count() > 0
        && matches!(n.kind(), "struct_type" | "object_type")
        && !shape.parent(n).is_some_and(|p| {
            matches!(
                p.kind(),
                "type_spec" | "type_alias" | "type_alias_declaration" | "interface_declaration"
            )
        })
}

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
    if lang.name == "r" {
        return r_objects(shape, src);
    }
    if !matches!(lang.family, "js" | "lua") {
        let bodies = shape.all.iter().filter_map(|i| {
            let plain = lang.name == "go" && nameless_shape(shape, i.node);
            nameless_body(i.node).or(plain.then_some(i.node))
        });
        return bodies
            .map(|b| {
                let p = b.start_position();
                (b, format!("{{{}:{}}}", p.row + 1, p.column))
            })
            .collect();
    }
    let text = |n: Node| n.utf8_text(src).unwrap_or_default();
    let mut out = Vec::new();
    // 이름에 담은, 함수가 든 객체.
    let mut held: Vec<usize> = Vec::new();
    for i in &shape.all {
        let n = i.node;
        if nameless_shape(shape, n) {
            let p = n.start_position();
            out.push((n, format!("{{{}:{}}}", p.row + 1, p.column)));
            continue;
        }
        // 이름 없는 클래스. 변수에 바로 넣거나 내보낸 것은 그 이름의 클래스다.
        if n.is_named()
            && n.kind() == "class"
            && n.child_by_field_name("name").is_none()
            && !shape
                .parent(n)
                .is_some_and(|p| matches!(p.kind(), "variable_declarator" | "export_statement"))
        {
            let p = n.start_position();
            out.push((n, format!("{{{}:{}}}", p.row + 1, p.column)));
            continue;
        }
        if !n.is_named() || !matches!(n.kind(), "object" | "table_constructor") {
            continue;
        }
        let mut walk = n.walk();
        let named = n.named_children(&mut walk).any(|c| {
            matches!(
                c.kind(),
                "pair" | "method_definition" | "shorthand_property_identifier"
            ) || c.kind() == "field" && c.child_by_field_name("name").is_some()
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
            Some(t) if i.func == NONE => {
                held.extend(named.then_some(out.len()));
                out.push((n, t.to_owned()));
            }
            _ if named => {
                let p = n.start_position();
                out.push((n, format!("{{{}:{}}}", p.row + 1, p.column)));
            }
            _ => {}
        }
    }
    apart(&mut out, held.into_iter().map(|i| (i, i)).collect());
    out
}

/// 한 이름에 서로 다른 객체를 담았으면 이름 대신 적은 자리로 나눈다. `held`는 (`all`의 순번, 자리를 정하는 것의 순번).
fn apart(all: &mut [(Node, String)], held: Vec<(usize, usize)>) {
    let mut of: HashMap<String, HashSet<usize>> = HashMap::new();
    for (i, at) in &held {
        of.entry(all[*i].1.clone()).or_default().insert(*at);
    }
    for (i, at) in held {
        if of.get(&all[i].1).is_some_and(|x| x.len() > 1) {
            let p = all[at].0.start_position();
            all[i].1 = format!("{{{}:{}}}", p.row + 1, p.column);
        }
    }
}

/// R의 `R6Class("A", public = list(…))`에서 그 목록 `list`를 받은 호출.
fn r6_class<'t>(shape: &Shape<'t>, list: Node<'t>, src: &[u8]) -> Option<Node<'t>> {
    let text = |n: Node| n.utf8_text(src).unwrap_or_default();
    let arg = shape.parent(list).filter(|p| p.kind() == "argument")?;
    let name = text(arg.child_by_field_name("name")?);
    let call = shape.parent(shape.parent(arg)?)?;
    let f = text(call.child_by_field_name("function")?);
    let class = f.rsplit(':').next() == Some("R6Class");
    (class && matches!(name, "public" | "private" | "active")).then_some(call)
}

/// R의 `list(run = f)`와 R6 클래스의 `public = list(…)`.
fn r_objects<'t>(shape: &Shape<'t>, src: &[u8]) -> Vec<(Node<'t>, String)> {
    let text = |n: Node| n.utf8_text(src).unwrap_or_default();
    let called = |n: Node<'t>| {
        n.child_by_field_name("function")
            .map(|f| text(f).rsplit(':').next().unwrap_or(""))
    };
    let mut out = Vec::new();
    let mut held: Vec<(usize, usize)> = Vec::new();
    let mut classes: HashMap<usize, usize> = HashMap::new();
    for i in &shape.all {
        let n = i.node;
        if n.kind() != "call" || called(n) != Some("list") {
            continue;
        }
        let Some(list) = n.child_by_field_name("arguments") else {
            continue;
        };
        let mut walk = list.walk();
        let named = list
            .named_children(&mut walk)
            .any(|a| a.kind() == "argument" && a.child_by_field_name("name").is_some());
        if !named {
            continue;
        }
        let up = shape.parent(n);
        let class = r6_class(shape, n, src);
        let holder = class.map_or(up, |c| shape.parent(c));
        let name = holder
            .filter(|p| p.kind() == "binary_operator" && i.func == NONE)
            .and_then(|p| p.child_by_field_name("lhs"))
            .filter(|l| l.kind() == "identifier")
            .map(|l| text(l).to_owned());
        // 한 클래스의 목록들(`public`, `private`)은 한 객체다.
        let first = class.map_or(out.len(), |c| *classes.entry(c.id()).or_insert(out.len()));
        if name.is_some() {
            held.push((out.len(), first));
        }
        let p = out
            .get(first)
            .map_or(n, |x: &(Node, String)| x.0)
            .start_position();
        out.push((
            n,
            name.unwrap_or_else(|| format!("{{{}:{}}}", p.row + 1, p.column)),
        ));
    }
    apart(&mut out, held);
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
/// `new` 없이 `name`의 값을 만드는 구문.
pub(super) fn maker<'t>(shape: &Shape<'t>, name: Node<'t>) -> Option<Node<'t>> {
    let base = name.kind() == "field_identifier";
    if !base && name.kind() != "type_identifier" {
        return None;
    }
    let mut at = shape.parent(name)?;
    if base {
        while matches!(at.kind(), "template_method" | "qualified_identifier") {
            at = shape.parent(at)?;
        }
        return Some(at).filter(|a| a.kind() == "field_initializer");
    }
    while matches!(
        at.kind(),
        "qualified_identifier"
            | "template_type"
            | "qualified_type"
            | "generic_type"
            | "scoped_type_identifier"
            | "generic_type_with_turbofish"
    ) {
        at = shape.parent(at)?;
    }
    let makes = matches!(
        at.kind(),
        "declaration" | "compound_literal_expression" | "struct_expression" | "composite_literal"
    );
    makes.then_some(at)
}

fn call_node<'t>(shape: &Shape<'t>, name: Node<'t>) -> Option<Node<'t>> {
    if maker(shape, name).is_some() {
        return None;
    }
    let mut at = name;
    for _ in 0..5 {
        let from = at;
        at = shape.parent(at)?;
        // Ruby의 `doc.run(1)`에서 doc은 이 인자들을 받지 않는다. `Doc.new(1)`의 Doc은 만드는 것이라 받는다.
        if at.kind() == "call"
            && from.kind() == "identifier"
            && at
                .child_by_field_name("receiver")
                .is_some_and(|r| r.id() == from.id())
        {
            return None;
        }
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
    let s = s.trim_start_matches("global::").to_owned();
    let first = s.split(['.', ':']).next().unwrap_or("");
    let own = match first {
        // 다른 언어에서 `this`는 보통 이름이다.
        "this" => matches!(
            lang.name,
            "javascript"
                | "typescript"
                | "tsx"
                | "java"
                | "kotlin"
                | "scala"
                | "csharp"
                | "cpp"
                | "dart"
                | "solidity"
        ),
        "$this" => lang.name == "php",
        "Self" => matches!(lang.name, "rust" | "swift"),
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

/// C 계열의 포인터에 붙인 다른 이름(`typedef const struct A* Ref;`, `using Ref = const A*;`)이 가리키는 타입의 글자.
pub(super) fn pointer_alias(whole: Node, name: Node, src: &[u8]) -> String {
    let text = match whole.kind() {
        "type_definition" => written_type(whole, name, src),
        "alias_declaration" => whole
            .child_by_field_name("type")
            .and_then(|t| t.utf8_text(src).ok())
            .map_or(String::new(), |t| {
                t.split_whitespace().collect::<Vec<_>>().join(" ")
            }),
        _ => String::new(),
    };
    let plain = text.ends_with('*') && !text.contains(['(', '{']);
    if plain { text } else { String::new() }
}

/// Go의 `(s *T, err error)`는 튜플이다.
/// C++의 선언 `whole`에서 이름 `name` 앞에 적힌 타입(`static const A* f()`의 `const A*`).
fn written_type(whole: Node, name: Node, src: &[u8]) -> String {
    let start = whole
        .child_by_field_name("type")
        .map_or(whole.start_byte(), |t| t.start_byte());
    // `const`는 타입 앞에 따로 적힌다.
    let mut walk = whole.walk();
    let fixed = whole
        .children(&mut walk)
        .take_while(|c| c.start_byte() < start)
        .any(|c| c.kind() == "type_qualifier" && &src[c.byte_range()] == b"const");
    // `A *a, b;`의 b는 `A`다. 앞에 적은 다른 변수를 뺀다.
    let all: Vec<Node> = whole
        .children_by_field_name("declarator", &mut walk)
        .collect();
    let own = (all.iter()).find(|c| c.byte_range().contains(&name.start_byte()));
    let part = |a: usize, b: usize| {
        let text = src.get(a..b).unwrap_or_default();
        std::str::from_utf8(text).unwrap_or("")
    };
    let text = match (all.first(), own) {
        (Some(first), Some(own)) if first.id() != own.id() => {
            let head = part(start, first.start_byte());
            head.to_owned() + part(own.start_byte(), name.start_byte())
        }
        _ => part(start, name.start_byte()).to_owned(),
    };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if fixed { format!("const {text}") } else { text }
}

fn go_result(s: &str) -> Option<String> {
    let s = s.trim();
    let Some(list) = s.strip_prefix('(').and_then(|s| s.strip_suffix(')')) else {
        return type_name(s);
    };
    let named = |p: &str| match p.trim().split_once(' ') {
        Some((name, ty)) if !matches!(name, "func" | "chan" | "map" | "<-chan" | "struct") => {
            Some(ty.to_owned())
        }
        _ => None,
    };
    let parts = split_top(list, ',');
    // `(a, b T)`의 a도 T다.
    let any = parts.iter().any(|p| named(p).is_some());
    let mut all: Vec<String> = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let ty = match named(p) {
            Some(t) => t,
            None if any => parts[i..].iter().find_map(|q| named(q)).unwrap_or_default(),
            None => (*p).to_owned(),
        };
        all.push(type_name(&ty).unwrap_or_default());
    }
    match all.len() {
        0 => None,
        1 => all.pop().filter(|t| !t.is_empty()),
        _ => Some(format!("()<{}>", all.join(","))),
    }
}

/// 타입 글자에서 `@이름`과 `@이름(…)`을 걷어 낸 것.
fn without_marks(s: &str) -> String {
    let mut parts = s.split('@');
    let mut out = parts.next().unwrap_or("").to_owned();
    for part in parts {
        let part = part.trim_start_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.'));
        let after = part.strip_prefix('(').and_then(|r| {
            let mut depth = 1;
            let end = r.find(|c| {
                depth += i32::from(c == '(') - i32::from(c == ')');
                depth == 0
            })?;
            Some(&r[end + 1..])
        });
        let rest = after.unwrap_or(part).trim_start();
        if rest.starts_with('[') {
            out.truncate(out.trim_end().len());
        }
        out.push_str(rest);
    }
    out
}

/// 타입 글자를 `이름<인자,…>`와 `A|B`로 맞춘다. 목록은 `[]<원소>`, 함수처럼 언어의 타입이면 빈 글자,
/// 무엇이든 될 수 있으면 `None`.
pub(in crate::graph) fn type_name(s: &str) -> Option<String> {
    let mut s = s.trim();
    // `float @Nullable []`, `java.util.@Nullable List`
    if s.contains('@') {
        return type_name(&without_marks(s));
    }
    // Rust의 `<T as Trait>::Item`은 트레이트에 적은 것이다.
    if let Some((head, name)) = s.strip_prefix('<').and_then(|r| r.rsplit_once(">::"))
        && let Some((_, by)) = head.rsplit_once(" as ")
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
    {
        let by = by.split('<').next().unwrap_or(by).trim();
        return Some(format!("{by}::{name}"));
    }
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
            "extends ",
            "super ",
            "=> ",
            "weak ",
            "for<'a> ",
            "suspend ",
        ] {
            s = s.strip_prefix(w).unwrap_or(s).trim_start();
        }
        // `@Composable () -> Unit`
        if s.starts_with('@')
            && let Some((_, r)) = s.split_once(' ')
        {
            s = r.trim_start();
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
    // TypeScript의 `typeof x`
    if let Some(x) = s.strip_prefix("typeof ") {
        let plain = x
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'));
        return Some(if plain {
            format!("typeof.{x}")
        } else {
            String::new()
        });
    }
    // Go의 `chan T`
    for w in ["<-chan ", "chan<- ", "chan "] {
        if let Some(t) = s.strip_prefix(w) {
            return Some(format!("chan<{}>", type_name(t).unwrap_or_default()));
        }
    }
    if s.is_empty()
        || matches!(
            s,
            "__auto_type"
                | "var"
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
    if let Some(f) = function_type(s).filter(|_| !s.starts_with('{')) {
        return Some(f);
    }
    let top = split_top(s, ',')[0];
    let arrow = !s.contains(['<', '[']) || top.starts_with('(');
    if arrow && (s.contains("->") || s.contains("=>")) && !s.starts_with('{')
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
    // `Builder<fn(i32) -> bool>`의 화살표는 형 인자의 것이다.
    let wraps = s.find('<').is_some_and(|i| {
        let head = &s[..i];
        let (mut depth, mut last) = (0, ' ');
        let shut = s[i..].char_indices().find(|(_, c)| {
            depth += i32::from(*c == '<');
            depth -= i32::from(*c == '>' && !matches!(last, '-' | '='));
            last = *c;
            depth == 0
        });
        !head.contains(['-', '=', '(', '{', '[']) && shut.is_some_and(|(j, _)| i + j + 1 == s.len())
    });
    if !wraps && (s.contains("->") || s.contains("=>")) || s.starts_with(['(', '{']) {
        return Some(String::new());
    }
    let list = |t: &str| Some(format!("[]<{}>", type_name(t).unwrap_or_default()));
    // `[]T`, `[N]T`, `[T]`, `[T; N]`, `[K: V]`, `T[]`, `map[K]V`
    if let Some(rest) = s.strip_prefix("map[") {
        // 열쇠가 배열이기도 하다(`map[[4]byte]T`).
        return list(unclosed_at(rest, ']').map_or("", |i| &rest[i + 1..]));
    }
    if let Some(rest) = s.strip_prefix('[') {
        return match rest.rfind(']') {
            Some(i) if i + 1 == rest.len() => {
                let t = split_top(&rest[..i], ';')[0];
                match split_top(t, ':').as_slice() {
                    [k, v] if !t.contains("::") => Some(format!(
                        "Dictionary<{},{}>",
                        type_name(k).unwrap_or_default(),
                        type_name(v).unwrap_or_default()
                    )),
                    all => list(all.last().unwrap_or(&t)),
                }
            }
            _ => list(rest.split_once(']').map_or("", |(_, t)| t)),
        };
    }
    if let Some(t) = s.strip_suffix("[]") {
        return list(t);
    }
    // Rust의 `Foo + Send`는 앞의 것이다.
    let s = split_top(s, '+')[0];
    // Swift와 Java의 `Router<Output>.Config`는 `Router.Config`다.
    if let Some(i) = s.find('<')
        && let Some(j) = unclosed_at(&s[i + 1..], '>')
        && let Some(rest) = s[i + j + 2..].strip_prefix('.')
    {
        return type_name(&format!("{}.{rest}", &s[..i]));
    }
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
        // Python의 `Union[A, B]`
        Some(i) if matches!(name.as_str(), "Union" | "typing.Union") => {
            let all: Vec<&str> = split_top(&i, ',');
            type_name(&all.join("|"))
        }
        Some(i) => {
            let args: Vec<String> = split_top(&i, ',')
                .into_iter()
                .filter(|p| !p.starts_with('\''))
                .map(|p| {
                    // Rust의 `Iterator<Item = &A>`
                    let set = p.split_once('=').filter(|(n, t)| {
                        let n = n.trim();
                        !n.is_empty()
                            && n.chars().all(|c| c.is_alphanumeric() || c == '_')
                            && !t.starts_with(['>', '='])
                    });
                    type_arg(set.map_or(p, |(_, t)| t))
                })
                .collect();
            Some(format!("{name}<{}>", args.join(",")))
        }
        None => Some(name),
    }
}

/// 형 인자로 적은 타입. C++의 `Traits<A>`와 `Traits<A*>`는 다른 특수화이므로 뒤의 `*`를 남긴다.
pub(in crate::graph) fn type_arg(s: &str) -> String {
    let points = s.trim_end().ends_with('*');
    let mut t = type_name(s).unwrap_or_default();
    if points && !t.is_empty() {
        t.push('*');
    }
    t
}

/// 함수 타입을 `#f<this의 타입,매개변수의 타입,…>`로. 이름을 알 수 있는 타입이 없으면 `#f`다.
fn function_type(s: &str) -> Option<String> {
    let gives = split_arrow(s)
        .map(|(_, r)| r)
        .or_else(|| {
            s.strip_prefix("func(")
                .and_then(|r| Some(&r[unclosed_at(r, ')')? + 1..]))
        })
        // Dart의 `A Function(int)`
        .or_else(|| {
            let (r, list) = s.split_once(" Function(")?;
            let rest = &list[unclosed_at(list, ')')? + 1..];
            rest.trim_matches(['?', ' ']).is_empty().then_some(r)
        })
        .map(str::trim)
        .filter(|r| !r.is_empty() && !matches!(*r, "Unit" | "Void" | "void" | "()"))
        .and_then(type_name)
        .filter(|t| !t.is_empty() && !t.contains('#'))
        .map(|t| format!("={t}"));
    if s.starts_with("func(") {
        let mut all = vec![String::new()];
        let list = s
            .strip_prefix("func(")
            .and_then(|r| Some(&r[..unclosed_at(r, ')')?]))?;
        for p in split_top(list, ',') {
            // `(a *A)`는 이름을 붙인 것이다.
            let ty = match p.rsplit_once(' ') {
                Some((name, ty)) if name.chars().all(|c| c.is_alphanumeric() || c == '_') => ty,
                _ => p,
            };
            all.push(type_name(ty).unwrap_or_default());
        }
        all.extend(gives);
        return Some(if all.iter().all(String::is_empty) {
            "#f".to_owned()
        } else {
            format!("#f<{}>", all.join(","))
        });
    }
    let (mut this, list) = if let Some((head, _)) = split_arrow(s).filter(|(h, _)| {
        !h.trim_start().starts_with(|c: char| c.is_alphanumeric())
            || h.contains(".(")
            || !h.contains(['(', '<'])
    }) {
        let head = head.trim();
        // Kotlin의 `T.(A) -> Unit`: 그 안에서 `this`는 T다.
        match head.find(".(").filter(|_| !head.starts_with('(')) {
            Some(i) => (
                type_name(&head[..i]).unwrap_or_default(),
                head[i + 2..].strip_suffix(')')?,
            ),
            None => {
                // Swift의 `(A) async throws(E) -> B`
                let inside = head.strip_prefix('(').and_then(|h| {
                    let end = unclosed_at(h, ')')?;
                    let after = h[end + 1..].trim();
                    let plain = ["", "async", "throws", "rethrows"]
                        .iter()
                        .any(|w| after == *w || !w.is_empty() && after.starts_with(w));
                    plain.then(|| &h[..end])
                });
                (String::new(), inside.unwrap_or(head))
            }
        }
    } else {
        // Rust의 `Fn(A) -> B`, Dart의 `void Function(A a)`, Python의 `Callable[[A], B]`
        let plain = |i: usize| {
            s[..i]
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '?' | '<' | '>' | ':'))
        };
        let at = ["Fn(", "FnMut(", "FnOnce(", "Function("]
            .iter()
            .find_map(|w| s.find(w).filter(|i| plain(*i)).map(|i| i + w.len()));
        let list = match at {
            Some(i) => &s[i..i + unclosed_at(&s[i..], ')')?],
            None => {
                let i = s
                    .find("Callable[[")
                    .filter(|i| s[..*i].chars().all(|c| c.is_alphanumeric() || c == '.'))?
                    + 10;
                &s[i..i + unclosed_at(&s[i..], ']')?]
            }
        };
        (String::new(), list)
    };
    let mut all = Vec::new();
    for p in split_top(list, ',') {
        let p = p.trim();
        // `(이름: 타입)`, `(_ 이름: 타입)`, Dart의 `타입 이름`
        let ty = match split_top(p, ':').as_slice() {
            [_, ty] if !p.contains("::") => ty,
            _ => match p.rsplit_once(' ') {
                Some((ty, name))
                    if s.contains("Function(")
                        && name.chars().all(|c| c.is_alphanumeric() || c == '_') =>
                {
                    ty
                }
                _ => p,
            },
        };
        all.push(type_name(ty).unwrap_or_default());
    }
    if this.starts_with('#') {
        this.clear();
    }
    if this.is_empty() && all.iter().all(String::is_empty) && gives.is_none() {
        return Some("#f".to_owned());
    }
    all.insert(0, this);
    all.extend(gives);
    Some(format!("#f<{}>", all.join(",")))
}

/// 여는 괄호 다음 글자부터 볼 때 그것을 닫는 자리.
fn unclosed_at(s: &str, close: char) -> Option<usize> {
    let mut depth = 0;
    s.char_indices().find_map(|(i, c)| {
        if c == close && depth == 0 {
            return Some(i);
        }
        depth += i32::from(matches!(c, '(' | '[')) - i32::from(matches!(c, ')' | ']'));
        None
    })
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
