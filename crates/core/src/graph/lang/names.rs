//! 패턴으로 이름을 묶는 자리(`let (a, b) = f()`, `case .one(let x)`, `out var x`)에서 이름과 그 값을 읽는다.
//! 여기서 빠뜨린 이름은 바깥의 같은 이름으로 풀려 틀리게 이어진다. 값을 모르더라도 이름은 꼭 적는다.

use tree_sitter::Node;

use super::super::shape::Shape;
use super::Lang;

/// 묶는 값이 어디서 왔는가.
#[derive(Clone, Copy)]
pub(super) enum Root<'t> {
    Value(Node<'t>),
    /// 고리가 여기서 하나씩 꺼낸다.
    Each(Node<'t>),
    /// Go의 고리가 하나만 받았다. 통로면 꺼낸 것이고 목록이면 순번이다.
    Drawn(Node<'t>),
    /// 이 타입의 값이다.
    Type(Node<'t>),
    /// 이 타입의 값이다. 경로의 앞부분만 타입이다(`Shape::Circle`의 `Shape`).
    Owner(Node<'t>),
    /// 이 인자로 돌려준다(`F(out var x)`).
    Out(Node<'t>),
    /// 이 매개변수로 받은 것이다.
    Param(Node<'t>),
    Unknown,
}

/// 값에서 이름까지 풀어 가는 한 걸음.
#[derive(Clone)]
pub(super) enum Step {
    Part(usize),
    Item,
    Field(String),
    Inner,
}

#[derive(Clone)]
pub(super) struct Named<'t> {
    pub node: Node<'t>,
    /// 새 변수가 아니라 있던 변수에 넣는다.
    pub assign: bool,
    pub ty: Option<Node<'t>>,
    pub root: Root<'t>,
    pub steps: Vec<Step>,
    /// 적힌 구문 바깥에서도 보인다(C#의 `if (!f(out var x)) return; x.g();`).
    pub wide: bool,
}

struct Walk<'s, 't> {
    lang: &'static str,
    src: &'s [u8],
    out: Vec<Named<'t>>,
    assign: bool,
    wide: bool,
}

pub(super) fn collect<'t>(lang: &Lang, shape: &Shape<'t>, src: &[u8]) -> Vec<Named<'t>> {
    let mut w = Walk {
        lang: match lang.name {
            "javascript" | "typescript" | "tsx" => "js",
            "c" | "cpp" | "objc" => "c",
            "python" => "python",
            "swift" => "swift",
            "dart" => "dart",
            "csharp" => "csharp",
            "java" => "java",
            "kotlin" => "kotlin",
            "scala" => "scala",
            "rust" => "rust",
            "go" => "go",
            "lua" => "lua",
            "r" => "r",
            "solidity" => "solidity",
            "php" => "php",
            "ruby" => "ruby",
            _ => return Vec::new(),
        },
        src,
        out: Vec::new(),
        assign: false,
        wide: false,
    };
    for i in &shape.all {
        if i.node.is_named() {
            (w.assign, w.wide) = (false, false);
            w.site(i.node, shape);
        }
    }
    w.out
}

fn kids<'t>(n: Node<'t>) -> Vec<Node<'t>> {
    (0..n.named_child_count())
        .filter_map(|i| n.named_child(i as u32))
        .filter(|c| !c.kind().contains("comment"))
        .collect()
}

fn all<'t>(n: Node<'t>) -> Vec<(Node<'t>, Option<&'t str>)> {
    (0..n.child_count())
        .filter_map(|i| Some((n.child(i)?, n.field_name_for_child(i))))
        .collect()
}

/// 쉼표로 나눈 자리 가운데 몇째인가.
fn nth(p: Node, c: Node) -> usize {
    all(p)
        .iter()
        .take_while(|(x, _)| x.start_byte() < c.start_byte())
        .filter(|(x, _)| x.kind() == ",")
        .count()
}

fn with(steps: &[Step], s: Step) -> Vec<Step> {
    let mut v = steps.to_vec();
    v.push(s);
    v
}

impl<'t> Walk<'_, 't> {
    fn text(&self, n: Node) -> &str {
        n.utf8_text(self.src).unwrap_or_default().trim()
    }

    fn bind(&mut self, node: Node<'t>, ty: Option<Node<'t>>, root: Root<'t>, steps: &[Step]) {
        // C#의 `var`는 타입이 아니다.
        let ty = ty.filter(|t| {
            !matches!(t.kind(), "implicit_type" | "inferred_type" | "auto")
                && !matches!(self.text(*t), "var" | "final" | "auto" | "late")
        });
        if self.text(node) != "_" {
            self.out.push(Named {
                node,
                assign: self.assign,
                ty,
                root,
                steps: steps.to_vec(),
                wide: self.wide,
            });
        }
    }

    /// 이름을 묶기 시작하는 구문이면 그 안을 읽는다.
    fn site(&mut self, n: Node<'t>, shape: &Shape<'t>) {
        let f = |name: &str| n.child_by_field_name(name);
        let kind = n.kind();
        match (self.lang, kind) {
            ("js", "variable_declarator") => {
                if let Some(p) = f("name").filter(|p| p.kind().ends_with("_pattern")) {
                    self.js(p, f("value").map_or(Root::Unknown, Root::Value), &[]);
                }
            }
            ("js", "for_in_statement") => {
                let Some(p) = f("left") else { return };
                self.assign = f("kind").is_none();
                let of = f("operator").is_some_and(|o| o.kind() == "of");
                let root = f("right").filter(|_| of).map_or(Root::Unknown, Root::Each);
                if !self.assign || p.kind().ends_with("_pattern") || p.kind() == "identifier" {
                    self.js(p, root, &[]);
                }
            }
            ("js", "catch_clause") => {
                if let Some(p) = f("parameter") {
                    self.js(p, Root::Unknown, &[]);
                }
            }
            ("ruby", "assignment") => {
                if let Some(p) = f("left").filter(|p| p.kind() == "left_assignment_list") {
                    self.assign = true;
                    self.ruby(p, f("right").map_or(Root::Unknown, Root::Value), &[]);
                }
            }
            ("ruby", "for") => {
                if let Some(p) = f("pattern") {
                    self.assign = true;
                    let of = f("value").and_then(|v| v.named_child(0));
                    self.ruby(p, of.map_or(Root::Unknown, Root::Each), &[]);
                }
            }
            ("ruby", "in_clause" | "match_pattern" | "test_pattern") => {
                if let Some(p) = f("pattern") {
                    self.assign = true;
                    self.ruby(p, Root::Unknown, &[]);
                }
            }
            // `|a; b|`의 b
            ("ruby", "block_parameters" | "lambda_parameters") => {
                let list = all(n);
                for (c, _) in list.iter().filter(|(_, x)| *x == Some("locals")) {
                    if c.kind() == "identifier" {
                        self.bind(*c, None, Root::Unknown, &[]);
                    }
                }
            }
            ("php", "assignment_expression") => {
                if let Some(p) = f("left").filter(|p| p.kind() == "list_literal") {
                    self.assign = true;
                    self.php(p, f("right").map_or(Root::Unknown, Root::Value), &[]);
                }
            }
            ("php", "foreach_statement") => {
                self.assign = true;
                let list = kids(n);
                let to = list.get(1).copied();
                let to = to.map(|p| {
                    if p.kind() == "pair" {
                        kids(p).pop().unwrap_or(p)
                    } else {
                        p
                    }
                });
                if let Some(p) = to.filter(|p| p.kind() == "list_literal") {
                    self.php(p, Root::Each(list[0]), &[]);
                }
            }
            ("js", "assignment_expression") => {
                if let Some(p) = f("left").filter(|p| p.kind().ends_with("_pattern")) {
                    self.assign = true;
                    self.js(p, f("right").map_or(Root::Unknown, Root::Value), &[]);
                }
            }
            ("js", "required_parameter" | "optional_parameter") => {
                if let Some(p) = f("pattern").filter(|p| p.kind().ends_with("_pattern")) {
                    let ty = f("type").and_then(|t| t.named_child(0));
                    let root = match ty {
                        _ if p.kind() == "rest_pattern" => Root::Unknown,
                        Some(t) => Root::Type(t),
                        None => Root::Param(n),
                    };
                    self.js(p, root, &[]);
                }
            }
            ("js", "formal_parameters") => {
                for p in kids(n)
                    .into_iter()
                    .filter(|p| p.kind().ends_with("_pattern"))
                {
                    let rest = matches!(p.kind(), "rest_pattern" | "assignment_pattern");
                    self.js(p, if rest { Root::Unknown } else { Root::Param(p) }, &[]);
                }
            }
            ("python", "assignment") => {
                if let Some(p) = f("left").filter(|p| p.kind() != "identifier") {
                    self.assign = true;
                    self.python(p, f("right").map_or(Root::Unknown, Root::Value), &[]);
                }
            }
            ("python", "for_statement" | "for_in_clause") => {
                if let Some(p) = f("left") {
                    self.assign = kind == "for_statement";
                    self.python(p, f("right").map_or(Root::Unknown, Root::Each), &[]);
                }
            }
            ("python", "as_pattern") => {
                for (c, name) in all(n) {
                    if name == Some("alias") || c.kind() == "as_pattern_target" {
                        self.assign = true;
                        self.python(c, Root::Unknown, &[]);
                    }
                }
            }
            ("python", "lambda_parameters") => {
                for p in kids(n) {
                    let name = p.child_by_field_name("name");
                    if p.kind().ends_with("splat_pattern") {
                        self.python(p, Root::Unknown, &[]);
                    } else if let Some(x) = name.filter(|_| p.kind() == "default_parameter") {
                        self.python(x, Root::Unknown, &[]);
                    }
                }
            }
            ("python", "case_clause") => {
                let subject = shape
                    .parent(n)
                    .and_then(|b| shape.parent(b))
                    .and_then(|m| m.child_by_field_name("subject"));
                let one = kids(n)
                    .iter()
                    .filter(|c| c.kind() == "case_pattern")
                    .count()
                    == 1;
                for p in kids(n).into_iter().filter(|c| c.kind() == "case_pattern") {
                    self.assign = true;
                    let root = subject.filter(|_| one).map_or(Root::Unknown, Root::Value);
                    self.case(p, root, &[]);
                }
            }
            (
                "swift",
                "if_statement" | "guard_statement" | "while_statement" | "repeat_while_statement",
            ) => self.conditions(n),
            ("swift", "for_statement") => {
                if let Some(p) = f("item") {
                    self.swift(
                        p,
                        f("collection").map_or(Root::Unknown, Root::Each),
                        &[],
                        true,
                    );
                }
            }
            ("swift", "property_declaration") => {
                if let Some(p) =
                    f("name").filter(|p| p.child_by_field_name("bound_identifier").is_none())
                {
                    self.swift(p, f("value").map_or(Root::Unknown, Root::Value), &[], true);
                }
            }
            ("swift", "switch_statement") => {
                let root = f("expr").map_or(Root::Unknown, Root::Value);
                for e in kids(n).into_iter().filter(|e| e.kind() == "switch_entry") {
                    for p in kids(e).into_iter().filter(|p| p.kind() == "switch_pattern") {
                        for p in kids(p) {
                            self.swift(p, root, &[], false);
                        }
                    }
                }
            }
            ("swift", "catch_block") => {
                if let Some(p) = f("error") {
                    self.swift(p, Root::Unknown, &[], false);
                }
            }
            ("dart", "initialized_variable_declaration") => {
                let ty = kids(n).into_iter().find(|c| c.kind() == "type");
                for c in kids(n)
                    .into_iter()
                    .filter(|c| c.kind() == "initialized_identifier")
                {
                    if let Some(name) = c.child_by_field_name("name") {
                        let v = c.child_by_field_name("value");
                        self.bind(name, ty, v.map_or(Root::Unknown, Root::Value), &[]);
                    }
                }
            }
            ("dart", "pattern_variable_declaration") => {
                if let [p, .., v] = kids(n)[..] {
                    self.dart(p, Root::Value(v), &[]);
                }
            }
            ("dart", "switch_statement" | "switch_expression") => {
                let root = f("condition").map_or(Root::Unknown, Root::Value);
                let block = f("body")
                    .filter(|b| b.kind() == "switch_block")
                    .unwrap_or(n);
                let cases = kids(block).into_iter().filter(|c| {
                    matches!(c.kind(), "switch_statement_case" | "switch_expression_case")
                });
                for p in cases.filter_map(|c| kids(c).first().copied()) {
                    self.dart(p, root, &[]);
                }
            }
            ("dart", "if_statement" | "if_element") => {
                let root = f("condition").map_or(Root::Unknown, Root::Value);
                for (p, _) in all(n)
                    .into_iter()
                    .filter(|(c, x)| x.is_none() && c.kind().ends_with("_pattern"))
                {
                    self.dart(p, root, &[]);
                }
            }
            ("dart", "for_statement" | "for_element") => {
                let root = f("value").map_or(Root::Unknown, Root::Each);
                for p in kids(n)
                    .into_iter()
                    .filter(|c| c.kind().ends_with("_pattern"))
                {
                    self.dart(p, root, &[]);
                }
            }
            ("dart", "catch_clause") => {
                self.wide = true;
                if let Some(x) = f("exception") {
                    let on = n.prev_named_sibling().filter(|c| c.kind() == "type");
                    self.bind(x, on, Root::Unknown, &[]);
                }
                if let Some(x) = f("stack_trace") {
                    self.bind(x, None, Root::Unknown, &[]);
                }
            }
            ("csharp", "declaration_expression") => self.declared(n, shape),
            ("csharp", "is_pattern_expression") => {
                self.wide = in_condition(shape, n);
                if let Some(p) = f("pattern") {
                    self.csharp(p, f("expression").map_or(Root::Unknown, Root::Value), &[]);
                }
            }
            ("csharp", "switch_statement") => {
                let root = f("value").map_or(Root::Unknown, Root::Value);
                for s in f("body").into_iter().flat_map(kids) {
                    for p in kids(s)
                        .into_iter()
                        .filter(|p| p.kind().ends_with("_pattern"))
                    {
                        self.csharp(p, root, &[]);
                    }
                }
            }
            ("csharp", "switch_expression") => {
                let all = kids(n);
                let root = all.first().copied().map_or(Root::Unknown, Root::Value);
                for a in all.iter().filter(|a| a.kind() == "switch_expression_arm") {
                    if let Some(p) = kids(*a).first() {
                        self.csharp(*p, root, &[]);
                    }
                }
            }
            ("csharp", "from_clause" | "join_clause") => {
                let Some(name) = f("name") else { return };
                let from = kids(n)
                    .into_iter()
                    .find(|c| c.start_byte() > name.start_byte() && c.kind() != "join_into_clause");
                self.bind(name, f("type"), from.map_or(Root::Unknown, Root::Each), &[]);
            }
            ("csharp", "let_clause") => {
                if let (Some(name), Some(v)) = (f("name"), kids(n).last().copied()) {
                    self.bind(name, None, Root::Value(v), &[]);
                }
            }
            ("csharp", "join_into_clause" | "query_expression") => {
                for (x, _) in all(n).into_iter().filter(|(_, x)| *x == Some("name")) {
                    self.bind(x, None, Root::Unknown, &[]);
                }
            }
            ("java", "instanceof_expression") => {
                self.wide = refused(shape, n);
                if let Some(name) = f("name") {
                    self.bind(name, f("right"), Root::Unknown, &[]);
                }
                if let Some(p) = f("pattern") {
                    self.java(p, f("left").map_or(Root::Unknown, Root::Value), &[]);
                }
            }
            ("java", "switch_label") => {
                for p in kids(n).into_iter().filter(|p| p.kind() == "pattern") {
                    self.java(p, Root::Unknown, &[]);
                }
            }
            ("scala", "val_definition" | "var_definition") => {
                if let Some(p) = f("pattern").filter(|p| p.kind() != "identifier") {
                    self.scala(p, f("value").map_or(Root::Unknown, Root::Value), &[]);
                }
            }
            ("scala", "enumerator") => {
                if let [p, .., v] = kids(n)[..] {
                    let each = all(n).iter().any(|(c, _)| self.text(*c) == "<-");
                    self.scala(p, if each { Root::Each(v) } else { Root::Value(v) }, &[]);
                }
            }
            ("scala", "match_expression") => {
                let root = f("value").map_or(Root::Unknown, Root::Value);
                for c in f("body").into_iter().flat_map(kids) {
                    if let Some(p) = c.child_by_field_name("pattern") {
                        self.scala(p, root, &[]);
                    }
                }
            }
            ("scala", "case_clause") => {
                // `match`의 것은 위에서 값까지 읽었다.
                let up = shape.parent(n).and_then(|b| shape.parent(b));
                if let Some(p) =
                    f("pattern").filter(|_| up.is_none_or(|u| u.kind() != "match_expression"))
                {
                    self.scala(p, Root::Unknown, &[]);
                }
            }
            ("rust", "let_declaration" | "let_condition") => {
                let Some(p) =
                    f("pattern").filter(|p| p.kind() != "identifier" || kind == "let_condition")
                else {
                    return;
                };
                let root = f("type").map(Root::Type).or(f("value").map(Root::Value));
                self.rust(p, root.unwrap_or(Root::Unknown), &[]);
            }
            ("rust", "match_expression") => {
                let root = f("value").map_or(Root::Unknown, Root::Value);
                for a in f("body").into_iter().flat_map(kids) {
                    if let Some(p) = a
                        .child_by_field_name("pattern")
                        .and_then(|p| p.named_child(0))
                    {
                        self.rust(p, root, &[]);
                    }
                }
            }
            ("rust", "for_expression") => {
                if let Some(p) = f("pattern") {
                    self.rust(p, f("value").map_or(Root::Unknown, Root::Each), &[]);
                }
            }
            ("rust", "parameter") => {
                if let Some(p) = f("pattern").filter(|p| p.kind() != "identifier") {
                    self.rust(p, f("type").map_or(Root::Unknown, Root::Type), &[]);
                }
            }
            ("rust", "closure_parameters") => {
                for p in kids(n)
                    .into_iter()
                    .filter(|p| p.kind().ends_with("_pattern"))
                {
                    self.rust(p, Root::Unknown, &[]);
                }
            }
            ("go", "receive_statement" | "range_clause") => {
                self.assign = !all(n).iter().any(|(c, _)| c.kind() == ":=");
                let list = f("left").map(kids).unwrap_or_default();
                let from = f("right");
                for (i, x) in list
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| x.kind() == "identifier")
                {
                    // `for v := range ch`, `case v := <-ch`
                    let root = match (kind, from) {
                        ("range_clause", Some(r)) if list.len() == 1 => Root::Drawn(r),
                        ("receive_statement", Some(r)) if i == 0 => Root::Value(r),
                        _ => Root::Unknown,
                    };
                    self.bind(*x, None, root, &[]);
                }
            }
            ("go", "const_spec") => {
                for (x, _) in all(n)
                    .into_iter()
                    .filter(|(c, x)| *x == Some("name") && c.is_named())
                {
                    self.bind(x, f("type"), Root::Unknown, &[]);
                }
            }
            ("go", "function_declaration" | "method_declaration" | "func_literal") => {
                // 이름을 붙인 결과.
                for p in f("result").into_iter().flat_map(kids) {
                    for (x, _) in all(p)
                        .into_iter()
                        .filter(|(c, x)| *x == Some("name") && c.is_named())
                    {
                        self.bind(x, p.child_by_field_name("type"), Root::Unknown, &[]);
                    }
                }
            }
            ("c", "structured_binding_declarator") => {
                let mut at = n;
                let mut root = Root::Unknown;
                while let Some(p) = shape.parent(at) {
                    let of = |name: &str| p.child_by_field_name(name);
                    match p.kind() {
                        "init_declarator" => root = of("value").map_or(root, Root::Value),
                        "for_range_loop" => root = of("right").map_or(root, Root::Each),
                        "reference_declarator" | "pointer_declarator" => {
                            at = p;
                            continue;
                        }
                        _ => {}
                    }
                    break;
                }
                for (i, x) in kids(n).into_iter().enumerate() {
                    self.bind(x, None, root, &[Step::Part(i)]);
                }
            }
            ("c", "lambda_capture_initializer") => {
                if let Some(x) = f("left").filter(|x| x.kind() == "identifier") {
                    self.bind(x, None, f("right").map_or(Root::Unknown, Root::Value), &[]);
                }
            }
            ("c", "for_statement") => {
                // Objective-C의 `for (T *x in xs)`
                if all(n).iter().any(|(c, _)| c.kind() == "in") {
                    let ty = f("type");
                    let name = all(n)
                        .into_iter()
                        .take_while(|(c, _)| c.kind() != "in")
                        .filter(|(c, x)| c.is_named() && *x != Some("type"))
                        .filter_map(|(c, _)| declared_name(c))
                        .last();
                    if let Some(x) = name {
                        self.assign = ty.is_none();
                        self.bind(x, ty, Root::Unknown, &[]);
                    }
                }
            }
            ("c", "catch_clause") => {
                for x in kids(n)
                    .into_iter()
                    .filter(|c| c.kind() == "type_name")
                    .flat_map(kids)
                {
                    if let Some(x) = declared_name(x).filter(|x| x.kind() == "identifier") {
                        self.bind(x, None, Root::Unknown, &[]);
                    }
                }
            }
            (
                "c",
                "declaration"
                | "parameter_declaration"
                | "optional_parameter_declaration"
                | "variadic_parameter_declaration"
                | "for_range_loop"
                | "condition_clause",
            ) => {
                // 감싼 것이 겹겹이라 규칙이 잡지 못한 이름(`A *(*x[2])(void)`).
                for (d, _) in all(n).into_iter().filter(|(_, x)| *x == Some("declarator")) {
                    if let Some(x) = declared_name(d) {
                        self.bind(x, None, Root::Unknown, &[]);
                    }
                }
            }
            ("lua", "for_numeric_clause") => {
                if let Some(x) = f("name") {
                    self.bind(x, None, Root::Unknown, &[]);
                }
            }
            ("lua", "for_generic_clause") => {
                let names = kids(n).into_iter().find(|c| c.kind() == "variable_list");
                for x in names.into_iter().flat_map(kids) {
                    self.bind(x, None, Root::Unknown, &[]);
                }
            }
            ("r", "for_statement") => {
                if let Some(x) = f("variable") {
                    self.assign = true;
                    self.bind(x, None, Root::Unknown, &[]);
                }
            }
            ("r", "binary_operator") => {
                let right = f("operator").is_some_and(|o| matches!(o.kind(), "->" | "->>"));
                if let Some(x) = f("rhs").filter(|x| right && x.kind() == "identifier") {
                    self.assign = true;
                    self.bind(x, None, f("lhs").map_or(Root::Unknown, Root::Value), &[]);
                }
            }
            ("solidity", "variable_declaration_tuple") => {
                let v = shape.parent(n).and_then(|p| p.child_by_field_name("value"));
                for d in kids(n) {
                    if let Some(x) = d.child_by_field_name("name") {
                        let root = v.map_or(Root::Unknown, Root::Value);
                        let i = nth(n, d);
                        self.bind(x, d.child_by_field_name("type"), root, &[Step::Part(i)]);
                    }
                }
            }
            ("solidity", "return_type_definition" | "try_statement" | "catch_clause") => {
                for p in kids(n).into_iter().filter(|p| p.kind() == "parameter") {
                    if let Some(x) = p.child_by_field_name("name") {
                        self.bind(x, p.child_by_field_name("type"), Root::Unknown, &[]);
                    }
                }
            }
            ("kotlin", "when_subject") => {
                if let [d, .., v] = kids(n)[..]
                    && let Some(x) = kids(d)
                        .first()
                        .filter(|_| d.kind() == "variable_declaration")
                {
                    self.bind(*x, None, Root::Value(v), &[]);
                }
            }
            ("kotlin", "catch_block") => {
                if let Some(x) = kids(n).into_iter().find(|c| c.kind() == "identifier") {
                    self.bind(x, None, Root::Unknown, &[]);
                }
            }
            _ => {}
        }
    }

    fn js(&mut self, p: Node<'t>, root: Root<'t>, steps: &[Step]) {
        let left = p.child_by_field_name("left");
        match p.kind() {
            "identifier" => self.bind(p, None, root, steps),
            "shorthand_property_identifier_pattern" => {
                let s = with(steps, Step::Field(self.text(p).to_owned()));
                self.bind(p, None, root, &s);
            }
            "pair_pattern" => {
                let key = p.child_by_field_name("key");
                let plain = key.filter(|k| k.kind() == "property_identifier");
                let (root, s) = match plain {
                    Some(k) => (root, with(steps, Step::Field(self.text(k).to_owned()))),
                    None => (Root::Unknown, Vec::new()),
                };
                if let Some(v) = p.child_by_field_name("value") {
                    self.js(v, root, &s);
                }
            }
            "assignment_pattern" | "object_assignment_pattern" => {
                // 기본값도 올 수 있다. 무엇인지 하나로 정하지 못한다.
                if let Some(l) = left {
                    self.js(l, Root::Unknown, &[]);
                }
            }
            "rest_pattern" => {
                for c in kids(p) {
                    self.js(c, Root::Unknown, &[]);
                }
            }
            "array_pattern" => {
                for c in kids(p) {
                    self.js(c, root, &with(steps, Step::Part(nth(p, c))));
                }
            }
            "object_pattern" => {
                for c in kids(p) {
                    self.js(c, root, steps);
                }
            }
            _ => {}
        }
    }

    fn ruby(&mut self, p: Node<'t>, root: Root<'t>, steps: &[Step]) {
        match p.kind() {
            "identifier" => self.bind(p, None, root, steps),
            // `a, (b, c) = xs`
            "left_assignment_list" | "destructured_left_assignment" => {
                for c in kids(p) {
                    self.ruby(c, root, &with(steps, Step::Part(nth(p, c))));
                }
            }
            "as_pattern" => {
                let (value, name) = (
                    p.child_by_field_name("value"),
                    p.child_by_field_name("name"),
                );
                if let Some(v) = value {
                    self.ruby(v, Root::Unknown, &[]);
                }
                if let Some(x) = name {
                    let class =
                        value.filter(|v| matches!(v.kind(), "constant" | "scope_resolution"));
                    self.bind(x, None, class.map_or(Root::Unknown, Root::Type), &[]);
                }
            }
            // 받을 이름을 따로 적었다(`{k: c}`).
            "keyword_pattern" => {
                if let Some(v) = p.child_by_field_name("value") {
                    self.ruby(v, Root::Unknown, &[]);
                }
            }
            "rest_assignment" | "splat_parameter" | "hash_splat_parameter" => {
                for c in kids(p) {
                    self.ruby(c, Root::Unknown, &[]);
                }
            }
            k if k.ends_with("_pattern") || k == "parenthesized_pattern" => {
                for c in kids(p) {
                    self.ruby(c, Root::Unknown, &[]);
                }
            }
            _ => {}
        }
    }

    fn php(&mut self, p: Node<'t>, root: Root<'t>, steps: &[Step]) {
        let keyed = all(p).iter().any(|(c, _)| c.kind() == "=>");
        let mut key = true;
        for c in kids(p) {
            // `'열쇠' => $x`의 열쇠.
            if keyed && std::mem::replace(&mut key, false) {
                continue;
            }
            key = true;
            let to = with(
                steps,
                if keyed {
                    Step::Item
                } else {
                    Step::Part(nth(p, c))
                },
            );
            match c.kind() {
                "variable_name" => self.bind(c, None, root, &to),
                "list_literal" => self.php(c, root, &to),
                _ => {}
            }
        }
    }

    fn python(&mut self, p: Node<'t>, root: Root<'t>, steps: &[Step]) {
        match p.kind() {
            "identifier" => self.bind(p, None, root, steps),
            "tuple_pattern" | "list_pattern" | "pattern_list" | "tuple" | "list" => {
                let all = kids(p);
                let star = all.iter().position(|c| c.kind() == "list_splat_pattern");
                for (i, c) in all.into_iter().enumerate() {
                    // `*rest` 뒤의 것은 몇째인지 모른다.
                    if star.is_some_and(|s| i >= s) {
                        self.python(c, Root::Unknown, &[]);
                    } else {
                        self.python(c, root, &with(steps, Step::Part(i)));
                    }
                }
            }
            "list_splat_pattern" | "dictionary_splat_pattern" => {
                for c in kids(p) {
                    self.python(c, Root::Unknown, &[]);
                }
            }
            "as_pattern_target" | "parenthesized_expression" => {
                for c in kids(p) {
                    self.python(c, root, steps);
                }
            }
            _ => {}
        }
    }

    /// Python의 `case` 뒤에 적은 것.
    fn case(&mut self, p: Node<'t>, root: Root<'t>, steps: &[Step]) {
        match p.kind() {
            "case_pattern" => {
                for c in kids(p) {
                    self.case(c, root, steps);
                }
            }
            // 점 없는 이름 하나는 묶는 것이고 `Kind.A`는 견주는 것이다.
            "dotted_name" => {
                if let [x] = kids(p)[..] {
                    self.bind(x, None, root, steps);
                }
            }
            "as_pattern" => {
                let all = kids(p);
                let Some((name, before)) = all.split_last() else {
                    return;
                };
                let class = before
                    .first()
                    .and_then(|c| c.named_child(0))
                    .filter(|c| c.kind() == "class_pattern")
                    .and_then(|c| c.named_child(0));
                match class {
                    Some(c) => self.bind(*name, None, Root::Type(c), &[]),
                    None => self.bind(*name, None, root, steps),
                }
                for c in before {
                    self.case(*c, root, steps);
                }
            }
            "class_pattern" => {
                let all = kids(p);
                let Some((class, rest)) = all.split_first() else {
                    return;
                };
                for c in rest {
                    let k = c.named_child(0).filter(|k| k.kind() == "keyword_pattern");
                    match k.map(kids).as_deref() {
                        Some([name, v, ..]) => {
                            let s = [Step::Field(self.text(*name).to_owned())];
                            self.case(*v, Root::Type(*class), &s);
                        }
                        _ => self.case(*c, Root::Unknown, &[]),
                    }
                }
            }
            "keyword_pattern" => {
                for c in kids(p).into_iter().skip(1) {
                    self.case(c, Root::Unknown, &[]);
                }
            }
            "splat_pattern" => {
                for c in kids(p) {
                    self.bind(c, None, Root::Unknown, &[]);
                }
            }
            "tuple_pattern" | "list_pattern" => {
                let all = kids(p);
                let star = all.iter().any(|c| {
                    c.kind() == "splat_pattern"
                        || c.named_child(0)
                            .is_some_and(|c| c.kind() == "splat_pattern")
                });
                for (i, c) in all.into_iter().enumerate() {
                    let root = if star { Root::Unknown } else { root };
                    self.case(c, root, &with(steps, Step::Part(i)));
                }
            }
            "union_pattern" => {
                for c in kids(p) {
                    self.case(c, root, steps);
                }
            }
            "dict_pattern" => {
                for (c, name) in all(p) {
                    if name != Some("key") {
                        self.case(c, Root::Unknown, &[]);
                    }
                }
            }
            _ => {}
        }
    }

    /// Swift의 `if let x = a, case .one(let y) = b`
    fn conditions(&mut self, n: Node<'t>) {
        let all = all(n);
        let (mut let_case, mut case) = (false, None::<String>);
        for (i, (c, name)) in all.iter().enumerate() {
            let value = || {
                let rest = &all[i + 1..];
                let eq = rest.iter().position(|(c, _)| c.kind() == "=").filter(|e| {
                    !rest[..*e]
                        .iter()
                        .any(|(c, _)| matches!(c.kind(), "," | "{" | "else"))
                });
                eq.and_then(|e| rest[e + 1..].iter().find(|(c, _)| c.is_named()))
                    .map(|(c, _)| *c)
            };
            if *name == Some("bound_identifier") {
                let ty = all[i + 1..]
                    .iter()
                    .take_while(|(c, _)| !matches!(c.kind(), "=" | "," | "{"))
                    .find(|(c, _)| c.kind() == "type_annotation")
                    .map(|(c, _)| *c);
                // `if let x { … }`의 x는 바깥의 x다.
                let v = value().unwrap_or(*c);
                self.bind(*c, ty, Root::Value(v), &[Step::Inner]);
            } else if c.kind() == "value_binding_pattern"
                && all.get(i + 1).is_some_and(|(c, _)| c.kind() == ".")
            {
                // `if case let .one(x) = v`는 감싼 구문 없이 펼쳐 놓인다.
                let_case = true;
            } else if c.kind() == "simple_identifier"
                && i > 0
                && all[i - 1].0.kind() == "."
                && *name == Some("condition")
            {
                case = Some(self.text(*c).to_owned());
            } else if c.kind() == "=" {
                (let_case, case) = (false, None);
            } else if let (Some(name), "pattern") = (&case, c.kind()) {
                // 여는 괄호부터 센다.
                let open = all[..i]
                    .iter()
                    .rposition(|(c, _)| c.kind() == "(")
                    .unwrap_or(0);
                let at = all[open..i].iter().filter(|(c, _)| c.kind() == ",").count();
                let root = value().map_or(Root::Unknown, Root::Value);
                self.swift(*c, root, &[Step::Field(format!("{name}.{at}"))], let_case);
            } else if c.kind() == "pattern" {
                // `if case let x as A = v`
                let cast = all[i + 1..]
                    .iter()
                    .take_while(|(c, _)| c.kind() != "=")
                    .find(|(_, x)| *x == Some("name"))
                    .map(|(c, _)| *c);
                let root = cast
                    .map(Root::Type)
                    .or_else(|| value().map(Root::Value))
                    .unwrap_or(Root::Unknown);
                self.swift(*c, root, &[], false);
            }
        }
    }

    /// `plain`은 `let` 뒤에 있어 이름마다 새로 묶는 것이다.
    fn swift(&mut self, p: Node<'t>, root: Root<'t>, steps: &[Step], plain: bool) {
        if p.kind() != "pattern" {
            return;
        }
        let all = all(p);
        let named: Vec<Node> = all.iter().map(|(c, _)| *c).filter(Node::is_named).collect();
        let cast = all
            .iter()
            .find(|(c, x)| *x == Some("name") && c.kind() != "simple_identifier")
            .map(|(c, _)| *c);
        let (root, steps) = match cast {
            Some(c) => (Root::Type(c), Vec::new()),
            None => (root, steps.to_vec()),
        };
        let maybe = all.iter().any(|(c, _)| c.kind() == "?");
        let steps = if maybe {
            with(&steps, Step::Inner)
        } else {
            steps
        };
        if let Some(x) = p.child_by_field_name("bound_identifier") {
            return self.bind(x, None, root, &steps);
        }
        let plain = plain || named.iter().any(|c| c.kind() == "value_binding_pattern");
        let dot = all.iter().any(|(c, _)| c.kind() == ".");
        let subs: Vec<Node> = named
            .iter()
            .copied()
            .filter(|c| c.kind() == "pattern")
            .collect();
        let first = all
            .iter()
            .take_while(|(c, _)| c.kind() != "(")
            .map(|(c, _)| *c)
            .find(|c| c.kind() == "simple_identifier");
        match first {
            // 열거형의 값(`.one(…)`)
            Some(x) if dot || !subs.is_empty() => {
                let name = self.text(x).to_owned();
                for (i, s) in subs.into_iter().enumerate() {
                    let at = nth(p, s).max(i);
                    let to = with(&steps, Step::Field(format!("{name}.{at}")));
                    self.swift(s, root, &to, plain);
                }
            }
            Some(x) => {
                if plain {
                    self.bind(x, None, root, &steps);
                }
            }
            None => {
                let many = all.iter().any(|(c, _)| c.kind() == ",");
                for s in subs {
                    let to = if many {
                        with(&steps, Step::Part(nth(p, s)))
                    } else {
                        steps.clone()
                    };
                    self.swift(s, root, &to, plain);
                }
            }
        }
    }

    fn dart(&mut self, p: Node<'t>, root: Root<'t>, steps: &[Step]) {
        let ty = kids(p).into_iter().find(|c| c.kind() == "type");
        match p.kind() {
            "variable_pattern" => {
                if let Some(x) = p.child_by_field_name("name") {
                    self.bind(x, ty, root, steps);
                }
            }
            "record_pattern" | "object_pattern" => {
                let object = p.kind() == "object_pattern";
                // `MapEntry(:key, :value)`는 사전에서 꺼낸 것을 그대로 푼 것이라 값이 타입을 더 잘 안다.
                let class = kids(p).first().copied().filter(|_| object);
                let class = class.filter(|c| self.text(*c) != "MapEntry");
                let (root, steps) = match class {
                    Some(c) => (Root::Type(c), &[][..]),
                    None => (root, steps),
                };
                let mut label: Option<String> = None;
                let mut named = false;
                for (c, _) in all(p) {
                    match c.kind() {
                        "," | "(" => (label, named) = (None, false),
                        "label" => {
                            label = kids(c).first().map(|x| self.text(*x).to_owned());
                            named = true;
                        }
                        ":" => named = true,
                        k if k.ends_with("_pattern") => {
                            // `:var x`는 `x: var x`다.
                            let mut var = c;
                            // `:var x?`
                            while matches!(var.kind(), "null_check_pattern" | "null_assert_pattern")
                                && let Some(x) = var.named_child(0)
                            {
                                var = x;
                            }
                            let own = var
                                .child_by_field_name("name")
                                .map(|x| self.text(x).to_owned());
                            let to = match label.take().or(own.filter(|_| named || object)) {
                                Some(l) => with(steps, Step::Field(l)),
                                None => with(steps, Step::Part(nth(p, c))),
                            };
                            self.dart(c, root, &to);
                        }
                        _ => {}
                    }
                }
            }
            "list_pattern" => {
                for c in kids(p) {
                    self.dart(c, root, &with(steps, Step::Item));
                }
            }
            "null_check_pattern" | "null_assert_pattern" | "parenthesized_pattern" => {
                for c in kids(p) {
                    self.dart(c, root, steps);
                }
            }
            "cast_pattern" => {
                for c in kids(p) {
                    self.dart(c, ty.map_or(Root::Unknown, Root::Type), &[]);
                }
            }
            k if k.ends_with("_pattern") => {
                for c in kids(p) {
                    self.dart(c, Root::Unknown, &[]);
                }
            }
            _ => {}
        }
    }

    /// C#의 `out var x`, `var (a, b) = …`, `foreach (var (a, b) in …)`
    fn declared(&mut self, n: Node<'t>, shape: &Shape<'t>) {
        let Some(up) = shape.parent(n) else { return };
        let ty = n.child_by_field_name("type");
        let of = |p: Node<'t>, name: &str| p.child_by_field_name(name);
        let mut steps = Vec::new();
        let root = match up.kind() {
            "assignment_expression" => of(up, "right").map_or(Root::Unknown, Root::Value),
            "foreach_statement" => of(up, "right").map_or(Root::Unknown, Root::Each),
            "argument" => {
                let tuple = shape.parent(up).filter(|t| t.kind() == "tuple_expression");
                match tuple {
                    Some(t) => {
                        steps.push(Step::Part(nth(t, up)));
                        let over = shape.parent(t);
                        let over =
                            over.filter(|o| of(*o, "left").is_some_and(|l| l.id() == t.id()));
                        match over {
                            Some(o) if o.kind() == "foreach_statement" => {
                                of(o, "right").map_or(Root::Unknown, Root::Each)
                            }
                            Some(o) => of(o, "right").map_or(Root::Unknown, Root::Value),
                            None => Root::Unknown,
                        }
                    }
                    None => {
                        self.wide = in_condition(shape, n);
                        Root::Out(up)
                    }
                }
            }
            _ => Root::Unknown,
        };
        if let Some(x) = of(n, "name").filter(|x| x.kind() == "identifier") {
            self.bind(x, ty, root, &steps);
        }
        for c in kids(n) {
            self.csharp(c, root, &steps);
        }
    }

    fn csharp(&mut self, p: Node<'t>, root: Root<'t>, steps: &[Step]) {
        let ty = p.child_by_field_name("type");
        let name = p.child_by_field_name("name");
        match p.kind() {
            "parenthesized_variable_designation" => {
                for c in kids(p) {
                    let to = with(steps, Step::Part(nth(p, c)));
                    if c.kind() == "identifier" {
                        self.bind(c, None, root, &to);
                    } else {
                        self.csharp(c, root, &to);
                    }
                }
            }
            "declaration_pattern" | "var_pattern" => {
                if let Some(x) = name.filter(|x| x.kind() == "identifier") {
                    self.bind(x, ty, root, steps);
                }
                for c in kids(p) {
                    if c.kind() == "parenthesized_variable_designation" {
                        self.csharp(c, root, steps);
                    }
                }
            }
            "recursive_pattern" => {
                let (root, steps) = match ty {
                    Some(t) => (Root::Type(t), &[][..]),
                    None => (root, steps),
                };
                if let Some(x) = name.filter(|x| x.kind() == "identifier") {
                    self.bind(x, ty, root, steps);
                }
                for c in kids(p) {
                    let fields = c.kind() == "property_pattern_clause";
                    if !fields && c.kind() != "positional_pattern_clause" {
                        continue;
                    }
                    for s in kids(c) {
                        let all = kids(s);
                        let label = all
                            .first()
                            .filter(|x| fields && all.len() > 1 && x.kind() == "identifier");
                        let to = match label {
                            Some(l) => with(steps, Step::Field(self.text(*l).to_owned())),
                            None if fields => Vec::new(),
                            None if ty.is_some() => {
                                with(steps, Step::Field(format!("#{}", nth(c, s))))
                            }
                            None => with(steps, Step::Part(nth(c, s))),
                        };
                        let root = if fields && label.is_none() {
                            Root::Unknown
                        } else {
                            root
                        };
                        for x in all {
                            self.csharp(x, root, &to);
                        }
                    }
                }
            }
            "list_pattern" => {
                for c in kids(p) {
                    if c.kind() == "slice_pattern" {
                        self.csharp(c, Root::Unknown, &[]);
                    } else {
                        self.csharp(c, root, &with(steps, Step::Item));
                    }
                }
            }
            k if k.ends_with("_pattern") => {
                for c in kids(p) {
                    self.csharp(c, root, steps);
                }
            }
            _ => {}
        }
    }

    fn java(&mut self, p: Node<'t>, root: Root<'t>, steps: &[Step]) {
        match p.kind() {
            "type_pattern" | "record_pattern_component" => {
                if let [.., ty, x] = kids(p)[..]
                    && x.kind() == "identifier"
                {
                    self.bind(x, Some(ty), root, steps);
                } else {
                    for c in kids(p) {
                        self.java(c, root, steps);
                    }
                }
            }
            "record_pattern" => {
                let all = kids(p);
                let class = all.first().copied().map_or(Root::Unknown, Root::Type);
                for b in all
                    .into_iter()
                    .filter(|c| c.kind() == "record_pattern_body")
                {
                    for c in kids(b) {
                        self.java(c, class, &[Step::Field(format!("#{}", nth(b, c)))]);
                    }
                }
            }
            "pattern" => {
                for c in kids(p) {
                    self.java(c, root, steps);
                }
            }
            _ => {}
        }
    }

    fn scala(&mut self, p: Node<'t>, root: Root<'t>, steps: &[Step]) {
        let f = |name: &str| p.child_by_field_name(name);
        match p.kind() {
            // 대문자로 시작하면 묶는 이름이 아니라 견주는 값이다.
            "identifier" => {
                if self
                    .text(p)
                    .starts_with(|c: char| c.is_lowercase() || c == '_')
                {
                    self.bind(p, None, root, steps);
                }
            }
            "typed_pattern" => {
                let ty = f("type");
                if let Some(x) = f("pattern") {
                    if x.kind() == "identifier" {
                        self.bind(x, ty, root, steps);
                    } else {
                        self.scala(x, ty.map_or(Root::Unknown, Root::Type), &[]);
                    }
                }
            }
            "capture_pattern" => {
                let inner = f("pattern");
                let class = inner
                    .filter(|i| matches!(i.kind(), "case_class_pattern" | "typed_pattern"))
                    .and_then(|i| i.child_by_field_name("type"));
                if let Some(x) = f("name") {
                    match class {
                        Some(c) => self.bind(x, None, Root::Type(c), &[]),
                        None => self.bind(x, None, root, steps),
                    }
                }
                if let Some(i) = inner {
                    self.scala(i, root, steps);
                }
            }
            "case_class_pattern" => {
                let class = f("type");
                let name = class.map(|c| self.text(c).to_owned()).unwrap_or_default();
                let subs = all(p)
                    .into_iter()
                    .filter(|(c, x)| *x == Some("pattern") && c.is_named());
                for (i, (c, _)) in subs.enumerate() {
                    if name == "Some" {
                        self.scala(c, root, &with(steps, Step::Inner));
                    } else if c.kind() == "repeat_pattern" {
                        self.scala(c, Root::Unknown, &[]);
                    } else {
                        let of = class.map_or(Root::Unknown, Root::Type);
                        self.scala(c, of, &[Step::Field(format!("#{i}"))]);
                    }
                }
            }
            "tuple_pattern" => {
                for (i, c) in kids(p).into_iter().enumerate() {
                    self.scala(c, root, &with(steps, Step::Part(i)));
                }
            }
            "infix_pattern" => {
                let cons = f("operator").is_some_and(|o| self.text(o) == "::");
                let (l, r) = if cons {
                    (root, root)
                } else {
                    (Root::Unknown, Root::Unknown)
                };
                if let Some(c) = f("left") {
                    self.scala(c, l, &with(steps, Step::Item));
                }
                if let Some(c) = f("right") {
                    self.scala(c, r, steps);
                }
            }
            "alternative_pattern" => {
                for c in kids(p) {
                    self.scala(c, root, steps);
                }
            }
            k if k.ends_with("_pattern") => {
                for (c, x) in all(p) {
                    if x != Some("type") {
                        self.scala(c, Root::Unknown, &[]);
                    }
                }
            }
            _ => {}
        }
    }

    fn rust(&mut self, p: Node<'t>, root: Root<'t>, steps: &[Step]) {
        // `Shape::Circle`은 값의 이름이고 `shapes::Circle`은 타입이다.
        let variant = |w: &Self, t: Node| -> Option<String> {
            let s = w.text(t);
            let (before, last) = s.rsplit_once("::")?;
            let owner = before.rsplit("::").next().unwrap_or(before);
            owner.starts_with(char::is_uppercase).then(|| {
                last.split('<')
                    .next()
                    .unwrap_or(last)
                    .trim_end_matches(':')
                    .to_owned()
            })
        };
        match p.kind() {
            "identifier" => {
                if !self.text(p).starts_with(char::is_uppercase) {
                    self.bind(p, None, root, steps);
                }
            }
            "mut_pattern"
            | "ref_pattern"
            | "reference_pattern"
            | "or_pattern"
            | "parenthesized_pattern" => {
                for c in kids(p) {
                    self.rust(c, root, steps);
                }
            }
            "captured_pattern" => {
                let rest = kids(p)
                    .into_iter()
                    .any(|c| c.kind() == "remaining_field_pattern");
                for c in kids(p) {
                    self.rust(c, if rest { Root::Unknown } else { root }, steps);
                }
            }
            "tuple_pattern" => {
                let all = kids(p);
                let gap = all
                    .iter()
                    .position(|c| c.kind() == "remaining_field_pattern");
                for (i, c) in all.into_iter().enumerate() {
                    let root = if gap.is_some_and(|g| i > g) {
                        Root::Unknown
                    } else {
                        root
                    };
                    self.rust(c, root, &with(steps, Step::Part(i)));
                }
            }
            "slice_pattern" => {
                for c in kids(p) {
                    self.rust(c, root, &with(steps, Step::Item));
                }
            }
            "tuple_struct_pattern" => {
                let Some(t) = p.child_by_field_name("type") else {
                    return;
                };
                let name = self.text(t).rsplit("::").next().unwrap_or("").to_owned();
                let of = variant(self, t);
                let subs: Vec<Node> = kids(p).into_iter().filter(|c| c.id() != t.id()).collect();
                let gap = subs
                    .iter()
                    .position(|c| c.kind() == "remaining_field_pattern");
                for (i, c) in subs.into_iter().enumerate() {
                    let (root, to) = match (&of, name.as_str()) {
                        _ if gap.is_some_and(|g| i > g) => (Root::Unknown, Vec::new()),
                        (_, "Some" | "Ok") => (root, with(steps, Step::Inner)),
                        (_, "Err") => (Root::Unknown, Vec::new()),
                        (Some(v), _) => (Root::Owner(t), vec![Step::Field(format!("{v}.{i}"))]),
                        (None, _) => (Root::Type(t), vec![Step::Field(i.to_string())]),
                    };
                    self.rust(c, root, &to);
                }
            }
            "struct_pattern" => {
                let Some(t) = p.child_by_field_name("type") else {
                    return;
                };
                let of = variant(self, t);
                for c in kids(p).into_iter().filter(|c| c.kind() == "field_pattern") {
                    let Some(x) = c.child_by_field_name("name") else {
                        continue;
                    };
                    let name = self.text(x).to_owned();
                    let (root, step) = match &of {
                        Some(v) => (Root::Owner(t), format!("{v}.{name}")),
                        None => (Root::Type(t), name),
                    };
                    let to = [Step::Field(step)];
                    match c.child_by_field_name("pattern") {
                        Some(q) => self.rust(q, root, &to),
                        None => self.bind(x, None, root, &to),
                    }
                }
            }
            k if k.ends_with("_pattern") && k != "remaining_field_pattern" => {
                for c in kids(p) {
                    self.rust(c, Root::Unknown, &[]);
                }
            }
            _ => {}
        }
    }
}

/// C 계열의 선언에서 이름을 적은 자리. 함수 선언의 이름은 변수가 아니다.
fn declared_name<'t>(d: Node<'t>) -> Option<Node<'t>> {
    let mut at = d;
    loop {
        match at.kind() {
            "identifier" => return Some(at),
            "function_declarator" => {
                let inner = at.child_by_field_name("declarator")?;
                if inner.kind() != "parenthesized_declarator" {
                    return None;
                }
                at = inner;
            }
            k if k.ends_with("declarator") && k != "structured_binding_declarator" => {
                at = at.child_by_field_name("declarator").or_else(|| {
                    kids(at)
                        .into_iter()
                        .find(|c| c.kind() == "identifier" || c.kind().ends_with("declarator"))
                })?;
            }
            _ => return None,
        }
    }
}

/// C#의 `if` 조건 안인가. 거기서 묶은 이름은 `if` 뒤에서도 보인다.
fn in_condition<'t>(shape: &Shape<'t>, n: Node<'t>) -> bool {
    let mut at = n;
    while let Some(p) = shape.parent(at) {
        if p.kind() == "if_statement" {
            return p
                .child_by_field_name("condition")
                .is_some_and(|c| c.id() == at.id());
        }
        if p.kind().ends_with("_statement") || p.kind() == "block" || p.kind().contains("lambda") {
            return false;
        }
        at = p;
    }
    false
}

/// Java의 `if (!(o instanceof T x)) return;`. x는 `if` 뒤에서 쓴다.
fn refused<'t>(shape: &Shape<'t>, n: Node<'t>) -> bool {
    let mut at = n;
    let mut not = false;
    while let Some(p) = shape.parent(at) {
        match p.kind() {
            "unary_expression" => not = !not,
            "if_statement" => return not,
            "parenthesized_expression" | "binary_expression" => {}
            _ => return false,
        }
        at = p;
    }
    false
}
