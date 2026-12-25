//! C++의 템플릿에 붙은 조건(`enable_if<is_integral<T>::value>`)이 넘긴 타입에서 참인가.

use crate::graph::lang::split_top;

/// 표준 `<type_traits>`가 가르는 타입의 갈래.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Bool,
    Int,
    Float,
    Enum,
    Pointer,
    Array,
    Class,
}

/// 빈칸을 뺀 글자에 적은 조건들. `enable_if<조건, …>`, `enable_if_t<조건>`, `MY_ENABLE_IF(조건)`.
pub(super) fn needs(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = ["enable_if", "ENABLE_IF"]
        .iter()
        .filter_map(|w| text[at..].find(w))
        .min()
    {
        at += i + "enable_if".len();
        let rest = text[at..].strip_prefix("_t").unwrap_or(&text[at..]);
        if let Some(inner) = rest.strip_prefix(['<', '(']) {
            let mut depth = 1;
            let end = inner.char_indices().find(|(i, c)| {
                depth += match c {
                    '<' | '(' => 1,
                    '>' if inner[..*i].ends_with(['-', '=']) => 0,
                    '>' | ')' => -1,
                    _ => 0,
                };
                depth == 0
            });
            let inner = end.map_or(inner, |(i, _)| &inner[..i]);
            out.extend(split_top(inner, ',').into_iter().next());
        }
    }
    out
}

/// 조건이 참인가. 모르는 것이 들어 정해지지 않으면 `None`이다. `ty`는 형 매개변수가 된 타입의 갈래와 이름이다.
/// `own`은 표준에 없는 조건의 이름과 넘긴 타입의 갈래로 답한다.
pub(super) fn holds(
    cond: &str,
    ty: &dyn Fn(&str) -> Option<(Kind, String)>,
    own: &dyn Fn(&str, Kind) -> Option<bool>,
) -> Option<bool> {
    let c = cond.trim();
    for (op, stop) in [("||", true), ("&&", false)] {
        let all = parts(c, op);
        if all.len() > 1 {
            let all: Vec<_> = all.iter().map(|p| holds(p, ty, own)).collect();
            return if all.contains(&Some(stop)) {
                Some(stop)
            } else {
                all.iter().all(Option::is_some).then_some(!stop)
            };
        }
    }
    if let Some(rest) = c.strip_prefix('!') {
        return holds(rest, ty, own).map(|b| !b);
    }
    if let Some(inner) = c.strip_prefix('(').and_then(|c| c.strip_suffix(')')) {
        return holds(inner, ty, own);
    }
    if let "true" | "false" = c {
        return Some(c == "true");
    }
    let (head, rest) = c.split_once('<')?;
    let (args, tail) = rest.rsplit_once('>')?;
    let name = head.rsplit("::").next()?;
    let name = match tail {
        "::value" | "()" | "{}" => name,
        "" => name.strip_suffix("_v").unwrap_or(name),
        _ => return None,
    };
    let args = split_top(args, ',');
    let (kind, of) = ty(args.first()?)?;
    let whole = matches!(kind, Kind::Bool | Kind::Int);
    let unsigned =
        || of.starts_with("unsigned") || of.starts_with("uint") || of == "size_t" || of == "bool";
    Some(match name {
        "is_integral" | "integral" => whole,
        "is_floating_point" | "floating_point" => kind == Kind::Float,
        "is_arithmetic" => whole || kind == Kind::Float,
        "is_scalar" => !matches!(kind, Kind::Class | Kind::Array),
        "is_enum" => kind == Kind::Enum,
        "is_class" => kind == Kind::Class,
        "is_pointer" => kind == Kind::Pointer,
        "is_array" => kind == Kind::Array,
        // `char`는 기계마다 다르다.
        "is_signed" | "is_unsigned" if of == "char" => return None,
        "is_signed" => kind == Kind::Float || whole && !unsigned(),
        "is_unsigned" => whole && unsigned(),
        "is_same" | "same_as" => {
            let to = *args.get(1)?;
            let basic = |n: &str| crate::graph::builtins::prim(n).is_some();
            if !basic(to) || kind != Kind::Class && !basic(&of) {
                return None;
            }
            matches!(kind, Kind::Bool | Kind::Int | Kind::Float) && of == to
        }
        _ => {
            let head = head.trim_start_matches("::");
            return own(if tail.is_empty() { name } else { head }, kind);
        }
    })
}

/// 괄호 밖의 `op`에서 나눈 조각들.
fn parts<'a>(text: &'a str, op: &str) -> Vec<&'a str> {
    let (mut depth, mut from, mut out) = (0, 0, Vec::new());
    for (i, c) in text.char_indices() {
        match c {
            '<' | '(' => depth += 1,
            '>' | ')' => depth -= 1,
            _ if depth == 0 && i >= from && text[i..].starts_with(op) => {
                out.push(&text[from..i]);
                from = i + op.len();
            }
            _ => {}
        }
    }
    out.push(&text[from..]);
    out
}
