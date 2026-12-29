//! 구문 트리에서 자리마다 담은 함수·블록·갈래를 미리 적어 둔다. 부모를 거슬러 오르는 일을 이름마다 되풀이하면
//! 길게 겹친 식에서 크기의 세제곱으로 느려진다.

use std::collections::HashMap;

use tree_sitter::Node;

pub(super) const NONE: usize = usize::MAX;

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
    "function_type",
    "arrow_function",
    "method_definition",
    "method_declaration",
    "getter_declaration",
    "setter_declaration",
    "method_signature",
    "abstract_method_signature",
    "method",
    "singleton_method",
    "constructor_declaration",
    "closure_expression",
    "lambda",
    "lambda_expression",
    "lambda_literal",
    "block_literal",
    "func_literal",
    "do_block",
    "block_argument",
    "anonymous_function",
    "anonymous_function_creation_expression",
    "local_function_statement",
    "local_function_declaration",
    "init_declaration",
    "protocol_function_declaration",
    "modifier_definition",
    "constructor_definition",
    "method_elem",
    "constructor_signature",
    "constant_constructor_signature",
    "factory_constructor_signature",
    "redirecting_factory_constructor_signature",
    "getter_signature",
    "subscript_declaration",
    "indexer_declaration",
    "operator_declaration",
];

/// 이보다 깊이 겹친 구문은 사람이 쓴 것이 아니다.
const ENDLESS: u32 = 3000;

const FUNC: u8 = 1;
/// 안에서 선언한 변수가 밖에서 보이지 않는 구문.
const SCOPE: u8 = 2;
/// 안의 갈래 가운데 하나만 도는 구문.
const EITHER: u8 = 4;
const LOOP: u8 = 8;
/// 도중에 그만둘 수 있는 구문.
const TRY: u8 = 16;

fn traits(kind: &str, ruby: bool) -> u8 {
    // Java의 `case Base x ->`에서 정한 이름은 뒤의 몸통에서 쓴다.
    if kind == "switch_label" {
        return 0;
    }
    if FUNCTIONS.contains(&kind) || ruby && kind == "block" {
        return FUNC | SCOPE;
    }
    // 머리 부분(`for_clause`, `match_pattern`)에서 선언한 것은 몸통에서도 보인다.
    if kind.starts_with("for_") && kind.ends_with("_clause")
        || ["_pattern", "_subject", "_condition", "_guard", "_header"]
            .iter()
            .any(|e| kind.ends_with(e))
    {
        return 0;
    }
    let starts = |all: &[&str]| all.iter().any(|p| kind.starts_with(p));
    let mut t = 0;
    // 갈래 하나다. 갈래를 가르는 것은 이것들을 품은 구문이고, 안의 문장들은 차례로 돈다.
    let branch = matches!(
        kind,
        "else"
            | "else_clause"
            | "when"
            | "when_entry"
            | "match_arm"
            | "match_conditional_expression"
            | "match_default_expression"
    ) || kind.starts_with("switch_")
        && [
            "case", "default", "entry", "section", "label", "arm", "rule", "group",
        ]
        .iter()
        .any(|w| kind.contains(w));
    if branch {
        return SCOPE;
    }
    if starts(&[
        "if_",
        "elif_",
        "else_",
        "elseif_",
        "unless",
        "when_",
        "switch_",
        "match_",
        "ternary",
        "conditional_expression",
        "expression_switch",
        "type_switch",
        "guard_",
    ]) || matches!(kind, "if" | "elsif" | "case" | "case_block" | "conditional")
    {
        t |= EITHER;
    }
    if starts(&[
        "for_",
        "foreach_",
        "enhanced_for",
        "while_",
        "do_statement",
        "do_while",
        "repeat_",
        "loop_",
    ]) || matches!(kind, "for" | "while" | "until")
    {
        t |= LOOP;
    }
    if starts(&["try_statement", "try_block", "try_with", "do_catch"])
        || matches!(kind, "begin" | "rescue" | "ensure")
    {
        t |= TRY;
    }
    let block = matches!(
        kind,
        "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression"
            | "block"
            | "statement_block"
            | "compound_statement"
            | "code_block"
            | "match_arm"
            | "catch_clause"
            | "extension_declaration"
            | "catch_block"
            | "using_statement"
            | "switch_section"
            | "expression_case"
            | "type_case"
            | "default_case"
            | "when_entry"
            | "case_clause"
    );
    if t != 0 && !kind.starts_with("guard_") || block {
        t |= SCOPE;
    }
    t
}

/// 갈래가 아니라 늘 도는 부분.
const HEADERS: &[&str] = &[
    "condition",
    "initializer",
    "init",
    "value",
    "subject",
    "collection",
    "clause",
    "iterable",
    "right",
    "left",
    "resources",
    "operand",
    "item",
    "name",
    "bound_identifier",
    "type",
    "declarator",
    "update",
];

pub(super) struct Info<'t> {
    pub node: Node<'t>,
    pub parent: usize,
    /// 담은 함수·범위·갈래·고리. 자기 자신은 빼고 센다.
    pub func: usize,
    pub scope: usize,
    pub arm: usize,
    pub looped: usize,
    traits: u8,
    /// 담은 정의나 구역(`super::Region`의 순번). 자기 자신은 빼고 센다.
    pub region: usize,
}

pub(super) struct Shape<'t> {
    pub all: Vec<Info<'t>>,
    at: HashMap<usize, usize>,
}

impl<'t> Shape<'t> {
    /// `local`은 갈래로는 알 수 없는 함수 같은 범위다.
    pub fn new(root: Node<'t>, ruby: bool, local: impl Fn(Node) -> bool) -> Shape<'t> {
        let mut kinds: HashMap<u16, u8> = HashMap::new();
        let mut s = Shape {
            all: Vec::new(),
            at: HashMap::new(),
        };
        let mut cursor = root.walk();
        let mut parent = NONE;
        loop {
            let node = cursor.node();
            let i = s.all.len();
            let own = *kinds
                .entry(node.kind_id())
                .or_insert_with(|| traits(node.kind(), ruby));
            let own = if local(node) { FUNC | SCOPE } else { own };
            let info = if parent == NONE {
                Info {
                    node,
                    parent,
                    func: NONE,
                    scope: NONE,
                    arm: NONE,
                    looped: NONE,
                    traits: own,
                    region: NONE,
                }
            } else {
                let up = &s.all[parent];
                // Dart는 서명 구문이 함수 구문 안에 따로 있다. 바깥 것을 범위로 본다.
                let twice = matches!(
                    node.kind(),
                    "function_signature"
                        | "method_signature"
                        | "constructor_signature"
                        | "constant_constructor_signature"
                        | "factory_constructor_signature"
                        | "redirecting_factory_constructor_signature"
                        | "getter_signature"
                ) && (up.traits & FUNC != 0 || up.node.kind() == "method_signature");
                let own = if twice { 0 } else { own };
                let is = |t: u8, or: usize| if up.traits & t != 0 { parent } else { or };
                let arm = up.traits & (EITHER | LOOP | TRY) != 0
                    && node.is_named()
                    // Dart의 `if (x case var y?)`에서 정한 이름은 갈래 안에서 쓴다.
                    && !(up.node.kind() == "if_statement" || up.node.kind().ends_with("_element"))
                        .then(|| node.kind())
                        .is_some_and(|k| k.ends_with("_pattern") && k != "value_binding_pattern")
                    && cursor.field_name().is_none_or(|f| !HEADERS.contains(&f));
                Info {
                    node,
                    parent,
                    func: is(FUNC, up.func),
                    scope: is(SCOPE, up.scope),
                    // 갈래의 순번은 갈래를 이루는 구문 자신이다. 안의 것이 이어받는다.
                    arm: if arm {
                        i
                    } else if up.traits & FUNC != 0 {
                        NONE
                    } else {
                        up.arm
                    },
                    looped: is(
                        LOOP,
                        if up.traits & FUNC != 0 {
                            NONE
                        } else {
                            up.looped
                        },
                    ),
                    traits: own,
                    region: NONE,
                }
            };
            // C·PHP의 `case`와 Python의 `case`는 차례로 도는 블록 안에 놓인다. 그 블록이 갈래를 가른다.
            let info = if parent != NONE
                && matches!(
                    node.kind(),
                    "case_statement" | "default_statement" | "case_clause"
                ) {
                s.all[parent].traits |= EITHER;
                Info { arm: i, ..info }
            } else {
                info
            };
            s.at.insert(node.id(), i);
            s.all.push(info);
            if cursor.goto_first_child() {
                parent = i;
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return s;
                }
                parent = s.all[parent].parent;
            }
        }
    }

    /// 끝없이 이어 적은 식(`a.b().c()…`, `"…" + "…" + …`)의 맨 바깥 구문들. 규칙을 맞대면 길이의 제곱으로 느려진다.
    pub fn endless(&self) -> Vec<Node<'t>> {
        let mut depth = vec![0_u32; self.all.len()];
        let mut out: Vec<Node> = Vec::new();
        for (i, x) in self.all.iter().enumerate().skip(1) {
            depth[i] = depth[x.parent] + 1;
            if depth[i] != ENDLESS || out.iter().any(|o| o.end_byte() >= x.node.end_byte()) {
                continue;
            }
            // 가장 자주 되풀이된 구문이 식을 잇는 것이다.
            let above = |p: &usize| Some(self.all[*p].parent).filter(|p| *p != NONE);
            let up: Vec<usize> = std::iter::successors(Some(x.parent), above).collect();
            let mut count: HashMap<&str, usize> = HashMap::new();
            for p in &up {
                *count.entry(self.all[*p].node.kind()).or_default() += 1;
            }
            // `a.b()`처럼 두 구문이 번갈아 겹치기도 한다.
            let most = count.values().max().copied().unwrap_or(0);
            let chain = |p: &&usize| count[self.all[**p].node.kind()] * 2 > most;
            let top = up.iter().rev().find(chain);
            out.extend(top.map(|p| self.all[*p].node));
        }
        out
    }

    pub fn of(&self, n: Node) -> usize {
        self.at.get(&n.id()).copied().unwrap_or(0)
    }

    pub fn info(&self, n: Node) -> &Info<'t> {
        &self.all[self.of(n)]
    }

    pub fn parent(&self, n: Node) -> Option<Node<'t>> {
        self.all.get(self.info(n).parent).map(|i| i.node)
    }

    pub fn is_func(&self, i: usize) -> bool {
        self.all[i].traits & FUNC != 0
    }

    /// 갈래 하나인가.
    pub fn is_arm(&self, i: usize) -> bool {
        self.all[i].arm == i
    }

    pub fn is_either(&self, i: usize) -> bool {
        self.all[i].traits & EITHER != 0
    }

    pub fn is_loop(&self, i: usize) -> bool {
        self.all[i].traits & LOOP != 0
    }

    /// 조건을 몸통 뒤에 보는 반복인가.
    pub fn runs_once(&self, i: usize) -> bool {
        matches!(
            self.all[i].node.kind(),
            "do_statement"
                | "do_while_statement"
                | "do_while_expression"
                | "repeat_statement"
                | "repeat_while_statement"
        ) && self.all[i]
            .node
            .child(0)
            .is_some_and(|c| c.kind() != "while")
    }

    pub fn is_try(&self, i: usize) -> bool {
        self.all[i].traits & TRY != 0
    }

    pub fn holds(&self, outer: usize, at: usize) -> bool {
        outer == NONE || {
            let (o, n) = (self.all[outer].node, at);
            o.start_byte() <= n && n < o.end_byte().max(o.start_byte() + 1)
        }
    }

    /// 정의와 구역을 자리마다 이어 준다. `regions`는 (구문, 순번).
    pub fn place(&mut self, regions: impl Iterator<Item = (Node<'t>, usize)>) {
        let own: HashMap<usize, usize> = regions.map(|(n, r)| (self.of(n), r)).collect();
        for i in 1..self.all.len() {
            let p = self.all[i].parent;
            self.all[i].region = own.get(&p).copied().unwrap_or(self.all[p].region);
        }
    }
}
