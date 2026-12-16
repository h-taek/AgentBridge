//! 기억 파일과 목차의 글 형식(spec/02 3.4절). 지금 TS(`globalMarkdown.ts`)가 쓰던 파일과 바이트가 같다.
//!
//! 값은 YAML 인용 없이 한 줄 그대로 쓰고, 읽을 때도 `키: ` 뒤를 통째로 값으로 본다(설명에 콜론이 들어가도 된다).
//! 공백·줄 끝 판정은 JS 규칙(`trim`, `\s`, `.`)을 따른다.

use crate::transcript::js;
use crate::types::{MemoryScope, MemoryType};

/// 유형 절 순서.
pub const MEMORY_TYPES: [MemoryType; 4] = [
    MemoryType::User,
    MemoryType::Feedback,
    MemoryType::Project,
    MemoryType::Reference,
];

pub fn type_str(t: MemoryType) -> &'static str {
    match t {
        MemoryType::User => "user",
        MemoryType::Feedback => "feedback",
        MemoryType::Project => "project",
        MemoryType::Reference => "reference",
    }
}

pub fn parse_type(s: &str) -> Option<MemoryType> {
    MEMORY_TYPES.into_iter().find(|t| type_str(*t) == s)
}

pub fn scope_str(s: MemoryScope) -> &'static str {
    match s {
        MemoryScope::Global => "global",
        MemoryScope::Project => "project",
    }
}

/// 기억 파일 하나의 칸.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryFields {
    pub name: String,
    pub description: String,
    pub memory_type: MemoryType,
    pub pinned: bool,
    pub body: String,
}

/// JS `\s`(= `trim`이 지우는 글자).
pub(crate) fn is_js_space(c: char) -> bool {
    let mut buf = [0u8; 4];
    js::trim(c.encode_utf8(&mut buf)).is_empty()
}

/// JS 정규식 `.`가 받지 않는 줄 끝 글자.
fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// JS `s.replace(/\s+/g, ' ')`.
pub(crate) fn collapse_space(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if is_js_space(c) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// JS `s.split(/\r?\n/)`.
pub(crate) fn split_crlf(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let b = s.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if c == b'\n' {
            let end = if i > start && b[i - 1] == b'\r' {
                i - 1
            } else {
                i
            };
            out.push(&s[start..end]);
            start = i + 1;
        }
    }
    out.push(&s[start..]);
    out
}

pub fn render_memory_file(f: &MemoryFields) -> String {
    let mut head = vec![
        "---".to_owned(),
        format!("name: {}", f.name),
        format!("description: {}", f.description),
        "metadata:".to_owned(),
        format!("  type: {}", type_str(f.memory_type)),
    ];
    if f.pinned {
        head.push("  pinned: true".to_owned());
    }
    head.push("---".to_owned());
    let body = js::trim(&f.body);
    let mut out = head.join("\n");
    out.push_str("\n\n");
    if !body.is_empty() {
        out.push_str(body);
        out.push('\n');
    }
    out
}

/// `^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)`: 머리말 안쪽과 머리말 전체 길이(바이트).
fn front_matter(text: &str) -> Option<(&str, usize)> {
    let start = if text.starts_with("---\r\n") {
        5
    } else if text.starts_with("---\n") {
        4
    } else {
        return None;
    };
    let b = text.as_bytes();
    for i in start..b.len() {
        let close = if b[i..].starts_with(b"\r\n---") {
            i + 5
        } else if b[i..].starts_with(b"\n---") {
            i + 4
        } else {
            continue;
        };
        let rest = &b[close..];
        let end = if rest.starts_with(b"\r\n") {
            close + 2
        } else if rest.starts_with(b"\n") {
            close + 1
        } else if rest.is_empty() {
            close
        } else {
            continue;
        };
        return Some((&text[start..i], end));
    }
    None
}

/// `^<lead>([A-Za-z_]+):\s?(.*)$`의 키와 값. `lead`면 앞에 JS 공백이 하나 이상 있어야 한다.
fn key_value(line: &str, lead: bool) -> Option<(&str, &str)> {
    let rest = if lead {
        let t = line.trim_start_matches(is_js_space);
        if t.len() == line.len() {
            return None;
        }
        t
    } else {
        line
    };
    let key_len = rest
        .bytes()
        .take_while(|c| c.is_ascii_alphabetic() || *c == b'_')
        .count();
    if key_len == 0 || rest.as_bytes().get(key_len) != Some(&b':') {
        return None;
    }
    let mut value = &rest[key_len + 1..];
    if let Some(c) = value.chars().next()
        && is_js_space(c)
    {
        value = &value[c.len_utf8()..];
    }
    if value.chars().any(is_line_terminator) {
        return None;
    }
    Some((&rest[..key_len], value))
}

/// 머리말이 없거나 이름·유형이 빠진 파일은 `None`(기억으로 읽지 않는다).
pub fn parse_memory_file(raw: &str) -> Option<MemoryFields> {
    let text = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let (inner, consumed) = front_matter(text)?;
    let mut name = "";
    let mut description = "";
    let mut ty = "";
    let mut pinned = false;
    let mut in_metadata = false;
    for line in split_crlf(inner) {
        if let Some((k, v)) = key_value(line, false) {
            in_metadata = k == "metadata";
            match k {
                "name" => name = js::trim(v),
                "description" => description = js::trim(v),
                _ => {}
            }
            continue;
        }
        if in_metadata && let Some((k, v)) = key_value(line, true) {
            match k {
                "type" => ty = js::trim(v),
                "pinned" => pinned = js::trim(v) == "true",
                _ => {}
            }
        }
    }
    let memory_type = parse_type(ty)?;
    if name.is_empty() {
        return None;
    }
    Some(MemoryFields {
        name: name.to_owned(),
        description: description.to_owned(),
        memory_type,
        pinned,
        body: js::trim(&text[consumed..]).to_owned(),
    })
}

/// 목차 한 줄에 쓰는 기억.
pub trait IndexDoc {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn memory_type(&self) -> MemoryType;
    fn pinned(&self) -> bool;
}

/// 목차와 화면 목록의 순서: 고정 먼저, 나머지는 유형 순, 묶음 안은 `name`의 코드 포인트 순(spec/02 3.4절).
pub fn order_for_index<T: IndexDoc>(docs: &mut [T]) {
    let rank = |d: &T| {
        if d.pinned() {
            0
        } else {
            1 + MEMORY_TYPES
                .iter()
                .position(|t| *t == d.memory_type())
                .unwrap_or(MEMORY_TYPES.len())
        }
    };
    docs.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.name().cmp(b.name())));
}

/// 목차(spec/02 3.4절). 고정 항목을 `Pinned` 절에 모으고 나머지는 유형 절로 묶는다.
pub fn render_index<T: IndexDoc>(docs: &[T]) -> String {
    if docs.is_empty() {
        return "(no entries yet)\n".to_owned();
    }
    let line = |d: &T| {
        let desc = collapse_space(d.description());
        let desc = js::trim(&desc);
        if desc.is_empty() {
            format!("- {}", d.name())
        } else {
            format!("- {} — {desc}", d.name())
        }
    };
    let mut sorted: Vec<&T> = docs.iter().collect();
    sorted.sort_by(|a, b| a.name().cmp(b.name()));
    let mut out: Vec<String> = vec![];
    let mut section = |title: &str, items: Vec<&&T>| {
        if items.is_empty() {
            return;
        }
        out.push(format!("#### {title}"));
        out.push(String::new());
        out.extend(items.into_iter().map(|d| line(d)));
        out.push(String::new());
    };
    section("Pinned", sorted.iter().filter(|d| d.pinned()).collect());
    for t in MEMORY_TYPES {
        section(
            type_str(t),
            sorted
                .iter()
                .filter(|d| !d.pinned() && d.memory_type() == t)
                .collect(),
        );
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: CRLF·BOM 파일, 콜론이 든 설명, 끝 줄바꿈 없는 머리말을 기억으로 읽지 못하거나 값이 잘린다.
    #[test]
    fn parses_variants_like_ts() {
        let f = parse_memory_file(
            "\u{FEFF}---\r\nname: a-b\r\ndescription: x: y\r\nmetadata:\r\n  type: user\r\n  pinned: true\r\n---",
        )
        .unwrap();
        assert_eq!(
            (
                f.name.as_str(),
                f.description.as_str(),
                f.pinned,
                f.body.as_str()
            ),
            ("a-b", "x: y", true, "")
        );
        // 머리말 밖의 `type:`이나 metadata 밖의 들여 쓴 `type:`은 유형이 아니다.
        assert!(parse_memory_file("---\nname: a\n  type: user\n---\n").is_none());
        assert!(parse_memory_file("---\nname: a\nmetadata:\n  type: other\n---\n").is_none());
        // 닫는 줄이 `----`면 머리말이 아니다.
        assert!(parse_memory_file("---\nname: a\nmetadata:\n  type: user\n----\n").is_none());
    }

    // 잡는 결함: 렌더한 파일을 다시 읽으면 칸이 바뀐다(고정 표시·본문 앞뒤 공백).
    #[test]
    fn render_then_parse_round_trips() {
        let f = MemoryFields {
            name: "한글-이름".into(),
            description: "설명".into(),
            memory_type: MemoryType::Feedback,
            pinned: true,
            body: "  본문\n\n둘째 줄  \n".into(),
        };
        let text = render_memory_file(&f);
        assert_eq!(
            text,
            "---\nname: 한글-이름\ndescription: 설명\nmetadata:\n  type: feedback\n  pinned: true\n---\n\n본문\n\n둘째 줄\n"
        );
        let back = parse_memory_file(&text).unwrap();
        assert_eq!(back.body, "본문\n\n둘째 줄");
        assert!(back.pinned);
    }

    struct Doc(&'static str);
    impl IndexDoc for Doc {
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            ""
        }
        fn memory_type(&self) -> MemoryType {
            MemoryType::User
        }
        fn pinned(&self) -> bool {
            false
        }
    }

    // 잡는 결함: 목차 절 안을 로케일 순(`localeCompare`)으로 정렬해 spec/02 3.4절의 코드 포인트 순과 다르게 쓴다. 정답에서 뺀
    // 이름(로케일 순과 갈리는 것)을 여기서 본다.
    #[test]
    fn index_sorts_names_by_code_point() {
        let docs = [
            Doc("日本語-メモ"),
            Doc("ñandu"),
            Doc("zeta"),
            Doc("émile"),
            Doc("사용자"),
            Doc("role"),
            Doc("αβγ"),
        ];
        assert_eq!(
            render_index(&docs),
            "#### user\n\n- role\n- zeta\n- émile\n- ñandu\n- αβγ\n- 日本語-メモ\n- 사용자\n"
        );
    }
}
