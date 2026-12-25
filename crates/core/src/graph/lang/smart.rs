//! Dart의 타입 좁히기. 조건문과 패턴이 이 자리에서 이름이 어떤 타입임을 확인했는지 구문으로 본다.

use tree_sitter::Node;

use super::super::shape::NONE;
use super::{Resolver, live, type_name};

/// `name`이 `at`에서 어떤 타입인지 확인했으면 그 타입. `sets`는 그 변수에 넣은 대입들이고, `home`은 변수를 선언한 함수다.
pub(super) fn checked(
    r: &Resolver,
    name: &str,
    sets: &[usize],
    home: Option<usize>,
    at: Node,
) -> Option<String> {
    let shape = r.shape;
    let mut here = at;
    // 확인한 뒤에 다른 값을 넣지 않았는가. 나중에 도는 함수 안에서는 뒤에 넣은 것도 보인다.
    let mut inside = false;
    let kept = |from: usize, inside: bool| {
        let later = |s: &usize| {
            let end = r.sets[*s].end;
            end > from && (inside || end <= at.start_byte())
        };
        !sets.iter().any(later)
    };
    let found = |from: Node, t: Option<Node>, inside: bool| {
        let t = t.filter(|_| kept(from.end_byte(), inside))?;
        type_name(r.text(t)).filter(|t| !t.is_empty())
    };
    while let Some(p) = shape.parent(here) {
        let test = p.child_by_field_name("condition");
        // 조건 `test`가 `yes`일 때만 여기에 온다.
        let (test, yes) = match p.kind() {
            "logical_and_expression" | "logical_or_expression" => {
                let yes = p.kind() == "logical_and_expression";
                let left = children(p).take_while(|c| c.id() != here.id());
                let said = left.filter_map(|c| found(c, told(r, c, name, yes), inside));
                if let Some(t) = said.last() {
                    return Some(t);
                }
                (None, true)
            }
            "conditional_expression" => {
                let head = p.named_child(0).filter(|h| h.id() != here.id());
                let other = p.child_by_field_name("alternative");
                (head, other.is_none_or(|o| o.id() != here.id()))
            }
            "if_statement" | "if_element" => {
                let other = p.child_by_field_name("alternative");
                let then = other.is_none_or(|o| o.id() != here.id());
                let of = test.filter(|t| t.id() != here.id());
                match of.filter(|_| patterns(p).next().is_some()) {
                    Some(t) => {
                        let same = then && r.text(t) == name && !here.kind().ends_with("_pattern");
                        if let Some(t) = found(t, shaped(r, p).filter(|_| same), inside) {
                            return Some(t);
                        }
                        // `if (x case A() when y is B)`
                        let guard = p.child_by_field_name("guard");
                        (guard.filter(|g| then && g.id() != here.id()), true)
                    }
                    None => (of, then),
                }
            }
            "while_statement" => (test.filter(|t| t.id() != here.id()), true),
            "switch_statement_case" | "switch_expression_case" => {
                let of = std::iter::successors(shape.parent(p), |x| shape.parent(*x))
                    .take(2)
                    .find_map(|x| x.child_by_field_name("condition"));
                let of = of.map(bare);
                let same = !here.kind().ends_with("_pattern");
                if let Some(o) = of.filter(|o| same && r.text(*o) == name)
                    && let Some(t) = found(o, shaped(r, p), inside)
                {
                    return Some(t);
                }
                let guard = p.child_by_field_name("guard");
                (guard.filter(|g| g.id() != here.id()), true)
            }
            _ => (None, true),
        };
        if let Some(c) = test
            && let Some(t) = found(c, told(r, c, name, yes), inside)
        {
            return Some(t);
        }
        // 앞의 문장이 아니면 빠져나갔다(`if (x is! A) return;`).
        if matches!(
            p.kind(),
            "block" | "switch_statement_case" | "switch_statement_default"
        ) {
            let before = std::iter::successors(here.prev_named_sibling(), Node::prev_named_sibling);
            for s in before.take(40) {
                let said = match s.kind() {
                    "if_statement" => {
                        let test = s.child_by_field_name("condition");
                        let body = s.child_by_field_name("consequence");
                        let gone = body.is_some_and(|b| live::leaves(r, shape.of(b)));
                        let plain = gone
                            && s.child_by_field_name("alternative").is_none()
                            && patterns(s).next().is_none();
                        test.filter(|_| plain).and_then(|t| told(r, t, name, false))
                    }
                    "assert_statement" => (s.named_child(0).and_then(|a| a.named_child(0)))
                        .and_then(|t| told(r, t, name, true)),
                    _ => None,
                };
                if let Some(t) = found(s, said, inside) {
                    return Some(t);
                }
            }
        }
        if shape.is_func(shape.of(p)) {
            // 바깥 함수의 변수일 때만 그 함수의 조건을 본다.
            let func = shape.of(p);
            if home.is_none_or(|h| h == func || h == NONE) {
                return None;
            }
            inside = true;
        }
        here = p;
    }
    None
}

/// 괄호를 벗긴 것.
fn bare(mut n: Node) -> Node {
    while n.kind() == "parenthesized_expression"
        && let Some(c) = n.named_child(0)
    {
        n = c;
    }
    n
}

/// 조건 `n`의 답이 `yes`이면 `name`은 이 타입이다.
fn told<'t>(r: &Resolver, n: Node<'t>, name: &str, yes: bool) -> Option<Node<'t>> {
    let n = bare(n);
    match n.kind() {
        "unary_expression" if r.text(n).starts_with('!') => {
            let last = n.named_child(n.named_child_count().max(1) as u32 - 1)?;
            told(r, last, name, !yes)
        }
        "logical_and_expression" | "logical_or_expression" => {
            // `a && b`가 참이면 둘 다 참이고, `a || b`가 거짓이면 둘 다 거짓이다.
            let both = yes == (n.kind() == "logical_and_expression");
            let said = children(n).find_map(|c| told(r, c, name, yes));
            said.filter(|_| both)
        }
        "type_test_expression" => {
            let (x, test) = (n.named_child(0)?, n.named_child(1)?);
            let not = test
                .named_child(0)
                .is_some_and(|o| r.text(o).ends_with('!'));
            let same = r.text(x).trim_end_matches('!') == name && not != yes;
            let ty = test.named_child(test.named_child_count().max(1) as u32 - 1);
            ty.filter(|_| same)
        }
        _ => None,
    }
}

fn children<'t>(n: Node<'t>) -> impl Iterator<Item = Node<'t>> {
    (0..n.named_child_count()).filter_map(move |i| n.named_child(i as u32))
}

/// `case`에 적은 패턴들. `||`나 `&&`로 이으면 나란히 놓인다.
fn patterns<'t>(n: Node<'t>) -> impl Iterator<Item = Node<'t>> {
    children(n).filter(|c| c.kind().ends_with("_pattern"))
}

/// 이 `case`에 맞는 값의 타입.
fn shaped<'t>(r: &Resolver, n: Node<'t>) -> Option<Node<'t>> {
    let either = (0..n.child_count()).any(|i| n.child(i).is_some_and(|c| c.kind() == "||"));
    let one = |mut p: Node<'t>| {
        while matches!(p.kind(), "parenthesized_pattern" | "null_check_pattern") {
            p = p.named_child(0)?;
        }
        match p.kind() {
            "object_pattern" => p.named_child(0),
            "variable_pattern" => p.named_child(0).filter(|t| t.kind() == "type"),
            _ => None,
        }
    };
    let mut all = patterns(n).map(one);
    if either {
        // 갈래마다 다른 타입이면 무엇인지 모른다.
        let first = all.next()??;
        let same = |t: Option<Node>| t.is_some_and(|t| r.text(t) == r.text(first));
        return all.all(same).then_some(first);
    }
    all.flatten().next()
}
