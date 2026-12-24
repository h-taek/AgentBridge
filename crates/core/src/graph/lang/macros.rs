//! Rust의 `macro_rules!`가 넘겨받은 코드를 그대로 쓰는지 읽는다.

use std::collections::HashSet;

use tree_sitter::Node;

use crate::graph::builtins::macro_keeps;

/// 규칙마다 받은 코드를 모두 쓰면 참, 하나도 쓰지 않으면 거짓이다. 섞였거나 다른 매크로에 넘기면 모른다.
pub(super) fn keeps(def: Node, src: &[u8]) -> Option<bool> {
    let text = |n: Node| n.utf8_text(src).unwrap_or_default().to_owned();
    let mut out: Option<bool> = None;
    let mut walk = def.walk();
    for rule in def
        .named_children(&mut walk)
        .filter(|c| c.kind() == "macro_rule")
    {
        let (Some(left), Some(right)) = (
            rule.child_by_field_name("left"),
            rule.child_by_field_name("right"),
        ) else {
            return None;
        };
        let mut taken = HashSet::new();
        bound(left, &text, &mut taken);
        // 코드를 받지 않는 규칙이다.
        if taken.is_empty() {
            continue;
        }
        let (mut used, mut vague) = (HashSet::new(), false);
        written(right, &text, Some(true), &mut used, &mut vague);
        if vague {
            return None;
        }
        let kept = taken.iter().filter(|n| used.contains(*n)).count();
        let one = match kept {
            0 => false,
            n if n == taken.len() => true,
            _ => return None,
        };
        if out.is_some_and(|o| o != one) {
            return None;
        }
        out = Some(one);
    }
    out
}

/// 코드가 올 수 있는 이름들.
fn bound(n: Node, text: &impl Fn(Node) -> String, out: &mut HashSet<String>) {
    if n.kind() == "token_binding_pattern" {
        let kind = n.child_by_field_name("type").map(text).unwrap_or_default();
        if matches!(
            kind.as_str(),
            "tt" | "expr" | "expr_2021" | "block" | "stmt" | "item"
        ) {
            out.extend(n.child_by_field_name("name").map(text));
        }
        return;
    }
    for i in 0..n.child_count() {
        if let Some(c) = n.child(i) {
            bound(c, text, out);
        }
    }
}

/// 펼친 코드에 적은 이름들. `how`는 감싼 매크로가 받은 코드를 쓰는가다.
fn written(
    n: Node,
    text: &impl Fn(Node) -> String,
    how: Option<bool>,
    used: &mut HashSet<String>,
    vague: &mut bool,
) {
    for i in 0..n.child_count() {
        let Some(c) = n.child(i) else { continue };
        if c.kind() == "metavariable" {
            match how {
                Some(true) => {
                    used.insert(text(c));
                }
                Some(false) => {}
                None => *vague = true,
            }
            continue;
        }
        let bang =
            i >= 2 && c.kind() == "token_tree" && n.child(i - 1).is_some_and(|b| b.kind() == "!");
        let inner = if bang {
            let name = n.child(i - 2).map(text).unwrap_or_default();
            match (how, macro_keeps(&name)) {
                (Some(true), x) => x,
                (how, _) => how,
            }
        } else {
            how
        };
        written(c, text, inner, used, vague);
    }
}
