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

/// 항목 자리에 적은 매크로가 감싼 것이 그대로 Rust 항목이면, 감싼 글자만 같은 길이의 빈칸으로 지운다. 지울 것이 없으면 `None`이다. 둘째는 지운 매크로의 이름과 줄이다.
pub(super) fn open(
    root: Node,
    src: &str,
    parse: &dyn Fn(&str) -> Option<tree_sitter::Tree>,
) -> Option<(String, Vec<(String, usize)>)> {
    let mut out = src.as_bytes().to_vec();
    let mut found = Vec::new();
    let mut queue = vec![root];
    while let Some(n) = queue.pop() {
        for i in 0..n.named_child_count() {
            let Some(c) = n.named_child(i as u32) else {
                continue;
            };
            match c.kind() {
                "mod_item" => queue.extend(c.child_by_field_name("body")),
                "macro_invocation" | "expression_statement" => {
                    let m = if c.kind() == "macro_invocation" {
                        Some(c)
                    } else {
                        c.named_child(0)
                    };
                    let list = m.filter(|m| m.kind() == "macro_invocation").and_then(|m| {
                        let last = m.named_child(m.named_child_count().checked_sub(1)? as u32)?;
                        (last.kind() == "token_tree").then_some(last)
                    });
                    let Some(l) = list else { continue };
                    let inside = l.start_byte() + 1..l.end_byte().max(l.start_byte() + 2) - 1;
                    let Some(code) = src
                        .get(inside.clone())
                        .filter(|_| src[l.start_byte()..].starts_with('{'))
                    else {
                        continue;
                    };
                    let items = |t: &tree_sitter::Tree| {
                        let r = t.root_node();
                        !r.has_error()
                            && r.named_child_count() > 0
                            && (0..r.named_child_count())
                                .filter_map(|i| r.named_child(i as u32))
                                .all(|c| {
                                    c.kind().ends_with("_item")
                                        || c.kind().ends_with("_comment")
                                        || c.kind() == "use_declaration"
                                })
                    };
                    // 정의를 만드는 매크로(`macro_rules!`)의 규칙은 항목이 아니다.
                    if parse(code).is_some_and(|t| items(&t)) {
                        let blank = |b: &mut u8| {
                            if *b != b'\n' {
                                *b = b' ';
                            }
                        };
                        out[c.start_byte()..inside.start].iter_mut().for_each(blank);
                        out[inside.end..c.end_byte()].iter_mut().for_each(blank);
                        let name = m
                            .and_then(|m| m.child_by_field_name("macro"))
                            .and_then(|n| n.utf8_text(src.as_bytes()).ok())
                            .map(|n| n.rsplit(':').next().unwrap_or(n).to_owned());
                        found.push((name.unwrap_or_default(), c.start_position().row + 1));
                    }
                }
                _ => {}
            }
        }
    }
    if found.is_empty() {
        return None;
    }
    Some((String::from_utf8(out).ok()?, found))
}

/// C의 `#define F(x) …`가 받은 코드를 쓰는가. 하나도 쓰지 않으면 거짓이다.
pub(super) fn uses(def: Node, src: &[u8]) -> Option<bool> {
    let text = |n: Node| n.utf8_text(src).unwrap_or_default();
    let list = def.child_by_field_name("parameters")?;
    let body = def.child_by_field_name("value").map_or("", text);
    let mut walk = list.walk();
    let mut names: Vec<&str> = list.named_children(&mut walk).map(text).collect();
    if text(list).contains("...") {
        names.push("__VA_ARGS__");
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    // `#x`는 코드를 글자로 바꿀 뿐이다.
    let used = body.match_indices(word).any(|(i, _)| {
        let start = i == 0 || !body[..i].ends_with(word);
        let w = body[i..].split(|c| !word(c)).next().unwrap_or("");
        let before = body[..i].trim_end();
        let sharp = before.ends_with('#') && !before.ends_with("##");
        start && names.contains(&w) && !sharp
    });
    (!names.is_empty()).then_some(used)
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
