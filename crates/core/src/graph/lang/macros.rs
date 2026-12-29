//! Rust의 `macro_rules!`가 넘겨받은 코드를 그대로 쓰는지 읽는다.

use std::collections::HashSet;

use tree_sitter::Node;

use super::flow::split_top;
use crate::graph::builtins::macro_keeps;

/// 규칙마다 받은 코드를 모두 쓰면 참, 하나도 쓰지 않으면 거짓이다. 섞였거나 다른 매크로에 넘기면 모른다.
pub(super) fn keeps(def: Node, src: &[u8]) -> (Option<bool>, Arms) {
    let mut arms = Vec::new();
    let all = whole(def, src, &mut arms);
    (all, arms)
}

/// 규칙 전체가 받은 코드를 쓰는가. `arms`에는 인자를 쉼표로만 나눈 규칙을 적는다. 다른 규칙이 있으면 비운다.
fn whole(def: Node, src: &[u8], arms: &mut Arms) -> Option<bool> {
    let text = |n: Node| n.utf8_text(src).unwrap_or_default().to_owned();
    let mut out: Option<bool> = None;
    let (mut plain, mut mixed) = (true, false);
    let mut walk = def.walk();
    for rule in def
        .named_children(&mut walk)
        .filter(|c| c.kind() == "macro_rule")
    {
        let (Some(left), Some(right)) = (
            rule.child_by_field_name("left"),
            rule.child_by_field_name("right"),
        ) else {
            arms.clear();
            return None;
        };
        let mut taken = HashSet::new();
        bound(left, &text, &mut taken);
        // 코드를 받지 않는 규칙이다.
        if taken.is_empty() {
            continue;
        }
        let (mut used, mut vague) = (HashSet::new(), HashSet::new());
        written(right, &text, Some(true), &mut used, &mut vague);
        let list = text(left);
        let list = list.trim();
        let list = list
            .get(1..list.len().max(2) - 1)
            .unwrap_or("")
            .trim()
            .trim_end_matches("$(,)?")
            .trim();
        let each: Option<Vec<Option<bool>>> = split_top(list, ',')
            .into_iter()
            .map(|p| {
                let (name, kind) = p.split_once(':')?;
                let word = |s: &str| s.chars().all(|c| c.is_alphanumeric() || c == '_');
                let one = name.strip_prefix('$').is_some_and(word) && word(kind.trim());
                one.then(|| match (used.contains(name), vague.contains(name)) {
                    (true, _) => Some(true),
                    (_, true) => None,
                    _ => Some(false),
                })
            })
            .collect();
        match each {
            Some(each) => arms.push((each.len(), each)),
            None => plain = false,
        }
        if !vague.is_empty() {
            mixed = true;
            continue;
        }
        let kept = taken.iter().filter(|n| used.contains(*n)).count();
        let one = match kept {
            0 => false,
            n if n == taken.len() => true,
            _ => {
                mixed = true;
                continue;
            }
        };
        mixed |= out.is_some_and(|o| o != one);
        out = Some(one);
    }
    if !plain {
        arms.clear();
    }
    out.filter(|_| !mixed)
}

/// 안을 펼쳐 읽은 매크로.
pub(super) struct Opened {
    pub name: String,
    pub line: usize,
    pub inside: std::ops::Range<usize>,
}

/// 항목 자리에 적은 매크로가 감싼 것이 그대로 Rust 항목이면, 감싼 글자만 같은 길이의 빈칸으로 지운다. 지울 것이 없으면 `None`이다.
pub(super) fn open(
    root: Node,
    src: &str,
    parse: &dyn Fn(&str) -> Option<tree_sitter::Tree>,
) -> Option<(String, Vec<Opened>)> {
    let mut out = src.as_bytes().to_vec();
    let mut found = Vec::new();
    statements(root, src, parse, &mut out, &mut found);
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
                        found.push(Opened {
                            name: name.unwrap_or_default(),
                            line: c.start_position().row + 1,
                            inside,
                        });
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

/// 값을 쓰지 않는 자리에 적은 매크로(`check!(a.b(), |x: T| { … });`)가 받은 것이 그대로 식이면, 이름과 `!`만 지워 식으로 읽히게 한다.
fn statements(
    root: Node,
    src: &str,
    parse: &dyn Fn(&str) -> Option<tree_sitter::Tree>,
    out: &mut [u8],
    found: &mut Vec<Opened>,
) {
    let mut queue = vec![root];
    while let Some(n) = queue.pop() {
        if matches!(n.kind(), "token_tree" | "macro_definition") {
            continue;
        }
        let m = (n.kind() == "expression_statement")
            .then(|| n.named_child(0))
            .flatten()
            .filter(|m| m.kind() == "macro_invocation");
        let Some(m) = m else {
            queue.extend((0..n.named_child_count()).filter_map(|i| n.named_child(i as u32)));
            continue;
        };
        let list = (m.named_child_count().checked_sub(1)).and_then(|i| m.named_child(i as u32));
        let (Some(l), Some(name)) = (
            list.filter(|l| l.kind() == "token_tree"),
            m.child_by_field_name("macro"),
        ) else {
            continue;
        };
        let code = &src[l.byte_range()];
        if !code.starts_with('(') {
            continue;
        }
        let whole = |t: &tree_sitter::Tree| {
            let body = t.root_node().named_child(0);
            let body = body.and_then(|f| f.child_by_field_name("body"));
            !t.root_node().has_error()
                && body.is_some_and(|b| {
                    b.named_child_count() == 1
                        && b.named_child(0)
                            .is_some_and(|s| s.kind() == "expression_statement")
                })
        };
        if !parse(&format!("fn f() {{ {code}; }}")).is_some_and(|t| whole(&t)) {
            continue;
        }
        for b in &mut out[m.start_byte()..l.start_byte()] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
        let name = name.utf8_text(src.as_bytes()).unwrap_or_default();
        found.push(Opened {
            name: name.to_owned(),
            line: m.start_position().row + 1,
            inside: l.start_byte() + 1..l.end_byte() - 1,
        });
    }
}

/// 받는 인자의 수와, 인자마다 그 코드를 쓰는가.
pub(super) type Arms = Vec<(usize, Vec<Option<bool>>)>;

/// C의 `#define F(x) …`가 받은 코드를 쓰는가. 하나도 쓰지 않으면 거짓이다.
pub(super) fn uses(def: Node, src: &[u8]) -> (Option<bool>, Arms) {
    let text = |n: Node| n.utf8_text(src).unwrap_or_default();
    let Some(list) = def.child_by_field_name("parameters") else {
        return (None, Vec::new());
    };
    let body = def.child_by_field_name("value").map_or("", text);
    let mut walk = list.walk();
    let mut names: Vec<&str> = list.named_children(&mut walk).map(text).collect();
    let open = text(list).contains("...");
    if open {
        names.push("__VA_ARGS__");
    }
    let mut used: HashSet<&str> = HashSet::new();
    let (mut at, mut sharp) = (0, false);
    while let Some(c) = body[at..].chars().next() {
        let rest = &body[at..];
        let size = if c.is_alphanumeric() || c == '_' {
            let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_'));
            let word = &rest[..end.unwrap_or(rest.len())];
            // `#x`는 코드를 글자로 바꿀 뿐이다.
            if !sharp {
                used.insert(word);
            }
            word.len()
        } else if matches!(c, '"' | '\'') {
            quoted(rest, c)
        } else if rest.starts_with("##") {
            2
        } else {
            c.len_utf8()
        };
        if !c.is_whitespace() {
            sharp = c == '#' && size == 1;
        }
        at += size;
    }
    let each: Vec<Option<bool>> = names.iter().map(|n| Some(used.contains(n))).collect();
    let any = (!names.is_empty()).then(|| each.contains(&Some(true)));
    let arms = if open {
        Vec::new()
    } else {
        vec![(each.len(), each)]
    };
    (any, arms)
}

/// 따옴표로 시작하는 글자의 길이.
fn quoted(s: &str, mark: char) -> usize {
    let mut skip = false;
    for (i, c) in s.char_indices().skip(1) {
        if skip {
            skip = false;
        } else if c == '\\' {
            skip = true;
        } else if c == mark {
            return i + 1;
        }
    }
    s.len()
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
    vague: &mut HashSet<String>,
) {
    for i in 0..n.child_count() {
        let Some(c) = n.child(i) else { continue };
        if c.kind() == "metavariable" {
            match how {
                Some(true) => {
                    used.insert(text(c));
                }
                Some(false) => {}
                None => {
                    vague.insert(text(c));
                }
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

/// 매크로가 펼쳐져 남기는 값.
pub(super) enum Made {
    /// 이 자리에 이름을 적은 호출이 돌려준 것.
    Call(usize),
    /// 이 타입의 값.
    Type(String),
}

/// 파일에 적은 `macro_rules!` 모두.
pub(super) fn definitions(root: Node) -> Vec<Node> {
    let (mut out, mut queue) = (Vec::new(), vec![root]);
    while let Some(n) = queue.pop() {
        match n.kind() {
            "macro_definition" => out.push(n),
            "token_tree" => {}
            _ => queue.extend((0..n.named_child_count()).filter_map(|i| n.named_child(i as u32))),
        }
    }
    out
}

/// `macro_rules!`의 규칙마다 마지막에 남는 값. 받은 것을 그대로 돌려주는 규칙처럼 알 수 없는 것은 뺀다.
pub(super) fn results(def: Node, src: &str) -> Vec<Made> {
    let own = def
        .child_by_field_name("name")
        .map(|n| &src[n.byte_range()]);
    let mut out = Vec::new();
    let mut walk = def.walk();
    for rule in def.named_children(&mut walk) {
        if rule.kind() == "macro_rule"
            && let Some(body) = rule.child_by_field_name("right")
        {
            last_value(&within(body), src, &mut out, 0);
        }
    }
    // 자기를 다시 부른 것은 다른 규칙이 남기는 값이다.
    let again = |m: &Made| match m {
        Made::Call(at) => own.is_some_and(|n| {
            src[*at..]
                .strip_prefix(n)
                .is_some_and(|r| r.trim_start().starts_with('!'))
        }),
        Made::Type(_) => false,
    };
    out.retain(|m| !again(m));
    out
}

/// 괄호를 뺀 안의 낱말들.
fn within(tree: Node) -> Vec<Node> {
    let n = tree.child_count().max(2);
    let all = (1..n - 1).filter_map(|i| tree.child(i));
    all.filter(|c| !c.kind().ends_with("_comment")).collect()
}

fn last_value(all: &[Node], src: &str, out: &mut Vec<Made>, depth: usize) {
    if depth > 8 {
        return;
    }
    let text = |n: &Node| &src[n.byte_range()];
    let opens = |n: &Node, c: char| n.kind() == "token_tree" && text(n).starts_with(c);
    let from = all
        .iter()
        .rposition(|n| n.kind() == ";")
        .map_or(0, |i| i + 1);
    let (before, value) = all.split_at(from);
    let [first, ..] = value else { return };
    match value {
        [one] if one.kind() == "token_tree" => {
            return last_value(&within(*one), src, out, depth + 1);
        }
        // `let s = make(); s`
        [one] if one.kind() == "identifier" => {
            let mut end = before.len();
            for i in (0..before.len()).rev() {
                let named = before[i].kind() == "=" && i > 0 && text(&before[i - 1]) == text(one);
                let mut head = before[..i.saturating_sub(1)].iter().rev();
                let told = head.find(|n| n.kind() != "mutable_specifier" && text(n) != "mut");
                if !named || told.is_none_or(|n| text(n) != "let") {
                    continue;
                }
                let set: &[Node] = &before[i + 1..end];
                let set = set.split(|n| n.kind() == ";").next().unwrap_or(set);
                last_value(set, src, out, depth + 1);
                // `let s = change!(s);`이면 앞에 담은 것도 본다.
                let passed = set.last().is_some_and(|t| {
                    t.kind() == "token_tree" && set.iter().any(|n| n.kind() == "!") && {
                        let word = |c: char| !(c.is_alphanumeric() || c == '_');
                        text(t).split(word).any(|w| w == text(one))
                    }
                });
                if !passed {
                    return;
                }
                end = i;
            }
            return;
        }
        _ => {}
    }
    match text(first) {
        "if" => {
            for t in value.iter().filter(|n| opens(n, '{')) {
                last_value(&within(*t), src, out, depth + 1);
            }
            return;
        }
        "unsafe" => {
            if let [_, block] = value {
                last_value(&within(*block), src, out, depth + 1);
            }
            return;
        }
        _ => {}
    }
    // 연산이나 `match`가 섞이면 무엇이 남는지 말할 수 없다.
    let plain = |n: &Node| {
        matches!(
            n.kind(),
            "identifier"
                | "default"
                | "metavariable"
                | "token_tree"
                | "::"
                | "."
                | "!"
                | "crate"
                | "self"
        ) && !matches!(
            text(n),
            "match" | "loop" | "while" | "for" | "return" | "move"
        )
    };
    if !value.iter().all(plain) {
        return;
    }
    let n = value.len();
    match value {
        [.., name, args] if opens(args, '(') && matches!(name.kind(), "identifier" | "default") => {
            // `Name(…)`은 값을 만드는 것이기도 하다.
            out.push(Made::Call(name.start_byte()));
        }
        [.., name, bang, args]
            if args.kind() == "token_tree" && bang.kind() == "!" && name.kind() == "identifier" =>
        {
            out.push(Made::Call(name.start_byte()));
        }
        [.., name, args] if opens(args, '{') && name.kind() == "identifier" => {
            let path: String = value[..n - 1].iter().map(text).collect();
            out.push(Made::Type(path.replace('$', "")));
        }
        _ => {}
    }
}

/// C의 매크로가 받은 것 하나를 그대로 내놓는가(`#define T(x) L ## x`, `#define S(x) T(x)`). 몇째 인자인지와 거치는 매크로의 이름.
pub fn same(def: Node, src: &[u8]) -> Option<(usize, String)> {
    if def.kind() != "preproc_function_def" {
        return None;
    }
    let text = |f: &str| std::str::from_utf8(&src[def.child_by_field_name(f)?.byte_range()]).ok();
    let params = text("parameters")?.trim_matches(['(', ')']);
    let mut body = text("value")?.trim();
    let mut by = "";
    if let Some((name, rest)) = body.split_once('(')
        && let Some(inside) = rest.strip_suffix(')')
    {
        (by, body) = (name.trim(), inside.trim());
    }
    let word = |s: &str| s.chars().all(|c| c.is_alphanumeric() || c == '_');
    // `L ## x`, `u8 ## x`
    let last = body.rsplit("##").next()?.trim();
    let k = params.split(',').position(|p| p.trim() == last)?;
    let before = body[..body.len() - last.len()]
        .trim_end()
        .trim_end_matches('#');
    (word(by) && word(before.trim())).then(|| (k, by.to_owned()))
}

/// C++의 매크로가 만드는 함수가 매크로의 몇째 인자를 이름으로 삼아 받는 타입
/// (`#define MODULE(name, m) … void init_##name(Module &m)`을 `MODULE(a, x) { … }`로 쓰면 x는 `Module`이다).
/// 다른 매크로에 넘겨 만들면 `@그 매크로:몇째`다.
pub(super) fn heads(def: Node, src: &[u8]) -> Vec<(usize, String)> {
    if def.kind() != "preproc_function_def" {
        return Vec::new();
    }
    let text = |f: &str| {
        def.child_by_field_name(f)
            .and_then(|n| std::str::from_utf8(&src[n.byte_range()]).ok())
            .unwrap_or("")
    };
    let params: Vec<&str> = (text("parameters").trim_matches(['(', ')']).split(','))
        .map(str::trim)
        .collect();
    let body = text("value").replace("\\\n", " ").replace("\\\r\n", " ");
    let body = body.split("//").next().unwrap_or("").trim_end();
    let Some(inner) = body.strip_suffix(')') else {
        return Vec::new();
    };
    // 마지막 괄호의 짝.
    let mut depth = 1;
    let open = inner.char_indices().rev().find(|(_, c)| {
        depth += match c {
            ')' => 1,
            '(' => -1,
            _ => 0,
        };
        depth == 0
    });
    let Some((open, _)) = open else {
        return Vec::new();
    };
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let before = inner[..open].trim_end();
    let by = before.rsplit(|c| !word(c)).next().unwrap_or("");
    let mut out = Vec::new();
    for (i, one) in split_top(&inner[open + 1..], ',').iter().enumerate() {
        let one = one.trim();
        if let Some(k) = params.iter().position(|p| *p == one) {
            if !by.is_empty() && !before.trim_end_matches(word).ends_with("##") {
                out.push((k, format!("@{by}:{i}")));
            }
            continue;
        }
        // `Module &(m)`
        let bare = one.trim_end_matches([')', ' ']);
        let head = bare.trim_end_matches(word);
        let Some(k) = params.iter().position(|p| *p == &bare[head.len()..]) else {
            continue;
        };
        let ty = head.trim_end_matches(['(', ' ', '&']);
        if !ty.is_empty()
            && ty
                .chars()
                .all(|c| word(c) || matches!(c, ':' | ' ' | '<' | '>'))
            && let Some(ty) = super::flow::type_name(ty)
        {
            out.push((k, ty));
        }
    }
    out
}
