//! import 문을 `Import`로 읽는다. 파일로 푸는 것은 `resolve`다.

use tree_sitter::Node;

use super::{Import, Imports};

/// 이름으로 적은 Dart의 `part of`.
pub(in crate::graph) const PART_OF: &str = "part of";

pub(super) fn read(how: Imports, n: Node, src: &[u8], out: &mut Vec<Import>) {
    let r = Reader {
        src,
        line: n.start_position().row + 1,
    };
    match how {
        Imports::Js => r.js(n, out),
        Imports::Python => r.python(n, out),
        Imports::Rust => r.rust(n, out),
        Imports::Go => r.go(n, out),
        Imports::Package => r.package(n, out),
        Imports::Lua => {
            let local = r.assigned_name(n, "assignment_statement");
            // `require("m").f`에서 받은 것은 모듈이 아니라 f다.
            let call = n.parent().and_then(|a| a.parent());
            let item = call
                .and_then(|c| c.parent())
                .filter(|p| p.kind() == "dot_index_expression")
                .and_then(|p| r.field(p, "field"))
                .filter(|_| local.is_some());
            out.push(r.import(unquote(r.text(n)), local, item.map(str::to_owned)));
        }
        Imports::Swift => {
            let t = r.text(n);
            // `import struct Mod.Name`도 모듈 이름은 첫 마디다.
            let last = t.split_whitespace().last().unwrap_or("");
            let module = last.split('.').next().unwrap_or("");
            out.push(r.open(module.to_owned()));
        }
        Imports::Ruby => {
            let relative = r.text(n).starts_with("require_relative");
            if let Some(p) = quoted(r.text(n)) {
                let p = if relative { format!("./{p}") } else { p };
                out.push(r.open(p));
            }
        }
        Imports::Dart => r.dart(n, out),
        Imports::Include | Imports::Path => r.path(n, out),
    }
}

/// `import.meta.glob`의 첫 인자(문자열이나 문자열 배열)에 적은 무늬.
pub(super) fn globs(n: Node, src: &[u8]) -> Vec<String> {
    let all = match n.kind() {
        "string" => vec![n],
        "array" => children(n).filter(|c| c.kind() == "string").collect(),
        _ => Vec::new(),
    };
    all.iter()
        .map(|c| unquote(c.utf8_text(src).unwrap_or_default()))
        .collect()
}

struct Reader<'s> {
    src: &'s [u8],
    line: usize,
}

impl<'s> Reader<'s> {
    fn text(&self, n: Node) -> &'s str {
        n.utf8_text(self.src).unwrap_or_default()
    }

    fn field(&self, n: Node, name: &str) -> Option<&'s str> {
        n.child_by_field_name(name).map(|c| self.text(c))
    }

    fn import(&self, path: String, local: Option<String>, item: Option<String>) -> Import {
        Import {
            path,
            local,
            item,
            line: self.line,
            ..Import::default()
        }
    }

    /// 이름을 적지 않고 전부 들여오는 것.
    fn open(&self, path: String) -> Import {
        Import {
            open: true,
            ..self.import(path, None, None)
        }
    }

    /// `const u = require('x')`에서 `u`.
    /// `require("m")`을 담은 이름. `require("m")(x)`나 `f(require("m"))`에서 받은 것은 모듈이 아니다.
    /// `require("m").a.b`와 `x ? require("a") : require("b")`도 아니다. 이런 것은 값의 흐름으로 따라간다.
    fn assigned_name(&self, n: Node, statement: &str) -> Option<String> {
        let mut at = n;
        let (mut calls, mut fields) = (0, 0);
        while let Some(p) = at.parent() {
            fields += usize::from(matches!(
                p.kind(),
                "member_expression" | "dot_index_expression"
            ));
            if fields > 1 || matches!(p.kind(), "ternary_expression" | "binary_expression") {
                return None;
            }
            if matches!(p.kind(), "call_expression" | "function_call") {
                calls += 1;
                if calls > 1 {
                    return None;
                }
            }
            if p.kind() == statement {
                let first = p.named_child(0)?;
                let t = self.text(first);
                return is_name(t).then(|| t.to_owned());
            }
            at = p;
        }
        None
    }

    fn dart(&self, n: Node, out: &mut Vec<Import>) {
        // 길면 `show` 앞뒤에서 줄을 나눈다.
        let t = self
            .text(n)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let t = t.as_str();
        let Some(path) = quoted(t) else {
            // `part of demo;`는 이 파일을 `part`로 적은 파일을 가리킨다. 이을 때 찾는다.
            if t.starts_with("part of") {
                out.push(Import {
                    public: true,
                    ..self.open(PART_OF.to_owned())
                });
            }
            return;
        };
        // 나눠 적은 파일(`part`)은 서로의 것이 다 보인다.
        let public = !t.starts_with("import");
        let after = |word: &str| -> Vec<String> {
            let names = t.split_once(&format!(" {word} ")).map_or("", |(_, r)| r);
            let names = names.split([';']).next().unwrap_or("");
            let end = [" show ", " hide "]
                .iter()
                .filter_map(|w| names.find(w))
                .min()
                .unwrap_or(names.len());
            names[..end]
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        };
        let shown = after("show");
        if let Some(local) = self.field(n, "alias") {
            out.push(Import {
                only: shown,
                hidden: after("hide"),
                ..self.import(path, Some(local.to_owned()), None)
            });
            return;
        }
        if shown.is_empty() {
            out.push(Import {
                public,
                hidden: after("hide"),
                ..self.open(path.clone())
            });
        }
        for name in shown {
            out.push(Import {
                public,
                ..self.import(path.clone(), Some(name.clone()), Some(name))
            });
        }
    }

    /// `const { a, b: c } = require('x')`의 이름들.
    fn js_pattern(&self, n: Node) -> Vec<(String, String)> {
        let mut at = n;
        while let Some(p) = at.parent() {
            if p.kind() == "variable_declarator" {
                let Some(pattern) = p
                    .child_by_field_name("name")
                    .filter(|p| p.kind() == "object_pattern")
                else {
                    return Vec::new();
                };
                // `require('x').y`를 풀어 받은 것은 모듈의 이름이 아니다.
                let whole = p
                    .child_by_field_name("value")
                    .is_some_and(|v| matches!(v.kind(), "call_expression" | "await_expression"));
                return children(pattern)
                    .filter(|_| whole)
                    .filter_map(|c| match c.kind() {
                        "shorthand_property_identifier_pattern" => {
                            Some((self.text(c).to_owned(), self.text(c).to_owned()))
                        }
                        "pair_pattern" => {
                            let local = self.field(c, "value").filter(|v| is_name(v))?;
                            Some((self.field(c, "key")?.to_owned(), local.to_owned()))
                        }
                        _ => None,
                    })
                    .collect();
            }
            at = p;
        }
        Vec::new()
    }

    fn js(&self, n: Node, out: &mut Vec<Import>) {
        if n.kind() == "string" {
            for (name, local) in self.js_pattern(n) {
                out.push(self.import(unquote(self.text(n)), Some(local), Some(name)));
            }
            let local = self.assigned_name(n, "variable_declarator");
            // `require('x').y`에서 받은 것은 모듈이 아니라 y다.
            let call = n.parent().and_then(|a| a.parent());
            let item = call
                .and_then(|c| c.parent())
                .filter(|p| p.kind() == "member_expression")
                .and_then(|p| self.field(p, "property"))
                .filter(|_| local.is_some());
            out.push(self.import(unquote(self.text(n)), local, item.map(str::to_owned)));
            return;
        }
        let Some(path) = self.field(n, "source").map(unquote) else {
            return;
        };
        let public = n.kind() == "export_statement";
        let before = out.len();
        for c in descendants(n) {
            match c.kind() {
                "import_specifier" | "export_specifier" => {
                    let Some(name) = self.field(c, "name") else {
                        continue;
                    };
                    let local = self.field(c, "alias").unwrap_or(name);
                    out.push(self.import(path.clone(), Some(local.into()), Some(name.into())));
                }
                "import_clause" => {
                    for d in children(c).filter(|d| d.kind() == "identifier") {
                        let t = self.text(d);
                        out.push(self.import(path.clone(), Some(t.into()), Some("default".into())));
                    }
                }
                "namespace_import" | "namespace_export" => {
                    if let Some(id) = c.named_child(0) {
                        out.push(self.import(path.clone(), Some(self.text(id).into()), None));
                    }
                }
                _ => {}
            }
        }
        if out.len() == before {
            // `import './x'`는 돌리기만 하고 이름을 들여오지 않는다.
            out.push(Import {
                open: public,
                ..self.import(path, None, None)
            });
        }
        out[before..].iter_mut().for_each(|i| i.public = public);
    }

    fn python(&self, n: Node, out: &mut Vec<Import>) {
        let module = self.field(n, "module_name").unwrap_or("");
        let join = |name: &str| match module {
            "" => name.to_owned(),
            m if m.ends_with('.') => format!("{m}{name}"),
            m => format!("{m}.{name}"),
        };
        let mut walk = n.walk();
        for c in n.children_by_field_name("name", &mut walk) {
            let (name, alias) = match c.kind() {
                "aliased_import" => (self.field(c, "name").unwrap_or(""), self.field(c, "alias")),
                _ => (self.text(c), None),
            };
            out.push(self.import(join(name), Some(alias.unwrap_or(name).into()), None));
        }
        if children(n).any(|c| c.kind() == "wildcard_import") {
            out.push(Import {
                public: true,
                ..self.open(module.to_owned())
            });
        }
    }

    fn rust(&self, n: Node, out: &mut Vec<Import>) {
        // 파일 안에 적은 `mod m { … }`의 `super`는 이 파일을 가리킨다. 담은 모듈 이름을 경로에 남긴다.
        let mut inline: Vec<&str> = Vec::new();
        let mut at = n.parent();
        while let Some(p) = at {
            if p.kind() == "mod_item" {
                inline.insert(0, self.field(p, "name").unwrap_or(""));
            }
            at = p.parent();
        }
        let public = children(n).any(|c| c.kind() == "visibility_modifier");
        // `pub extern crate a_b as c;`
        if n.kind() == "extern_crate_declaration" {
            if let Some(name) = self.field(n, "name").filter(|n| *n != "self") {
                let local = self.field(n, "alias").unwrap_or(name);
                out.push(Import {
                    public,
                    ..self.import(name.into(), Some(local.into()), None)
                });
            }
            return;
        }
        if n.kind() == "mod_item" {
            if let Some(name) = self.field(n, "name") {
                // `#[path = "x.rs"] mod m;`
                let mut before = n.prev_named_sibling();
                let mut file = Vec::new();
                while let Some(a) = before.filter(|a| a.kind() == "attribute_item") {
                    let t: String = self.text(a).split_whitespace().collect();
                    // `#[cfg_attr(unix, path = "u.rs")]`는 조건이 맞을 때 그 파일이다.
                    let at = t.strip_prefix("#[path=\"").map(|p| (p, None)).or_else(|| {
                        let t = t.strip_prefix("#[cfg_attr(")?;
                        let (cond, p) = t.rsplit_once(",path=\"")?;
                        Some((p, Some(cond.to_owned())))
                    });
                    file.extend(at.and_then(|(p, c)| Some((p.split_once('"')?.0.to_owned(), c))));
                    before = a.prev_named_sibling();
                }
                out.push(Import {
                    file,
                    module: true,
                    cond: super::target::of_mod(n, self.src),
                    public,
                    ..self.import(format!("self::{name}"), Some(name.into()), None)
                });
            }
            return;
        }
        let Some(arg) = n.child_by_field_name("argument") else {
            return;
        };
        let mut push = |path: String, local: Option<String>| {
            let mut segs: Vec<&str> = path.split("::").collect();
            if !inline.is_empty() && matches!(segs.first(), Some(&("super" | "self"))) {
                let supers = segs.iter().take_while(|s| **s == "super").count();
                segs.drain(..supers.max(1));
                let kept = inline.len().saturating_sub(supers);
                let above = supers.saturating_sub(inline.len());
                let start = if above > 0 {
                    vec!["super"; above]
                } else {
                    vec!["self"]
                };
                segs = [&start[..], &inline[..kept], &segs[..]].concat();
            }
            let open = local.is_none();
            out.push(Import {
                open,
                public,
                ..self.import(segs.join("::"), local, None)
            });
        };
        self.rust_tree(arg, "", &mut push);
    }

    fn rust_tree(&self, n: Node, prefix: &str, push: &mut impl FnMut(String, Option<String>)) {
        let join = |s: &str| {
            let s: String = s.split_whitespace().collect();
            if prefix.is_empty() {
                s
            } else {
                format!("{prefix}::{s}")
            }
        };
        match n.kind() {
            "scoped_use_list" => {
                let p = self.field(n, "path").map(join).unwrap_or(prefix.to_owned());
                if let Some(l) = n.child_by_field_name("list") {
                    self.rust_tree(l, &p, push);
                }
            }
            "use_list" => children(n).for_each(|c| self.rust_tree(c, prefix, push)),
            "use_wildcard" => {
                let p = n.named_child(0).map(|c| join(self.text(c)));
                push(p.unwrap_or(prefix.to_owned()), None);
            }
            "use_as_clause" => {
                if let (Some(p), Some(a)) = (self.field(n, "path"), self.field(n, "alias")) {
                    // `use a::{self as b}`
                    let p = match p {
                        "self" if !prefix.is_empty() => prefix.to_owned(),
                        p => join(p),
                    };
                    // `as _`로 들여온 것은 이름이 없다. 서로 덮지 않게 경로를 붙인다.
                    let local = if a == "_" {
                        format!("_ {p}")
                    } else {
                        a.to_owned()
                    };
                    push(p, Some(local));
                }
            }
            // `use a::b::{self}`
            "self" if !prefix.is_empty() => {
                push(
                    prefix.to_owned(),
                    prefix.rsplit("::").next().map(str::to_owned),
                );
            }
            "line_comment" | "block_comment" => {}
            _ => {
                let p = join(self.text(n));
                let local = p.rsplit("::").next().map(str::to_owned);
                push(p, local);
            }
        }
    }

    fn go(&self, n: Node, out: &mut Vec<Import>) {
        let Some(path) = self.field(n, "path").map(unquote) else {
            return;
        };
        let local = match self.field(n, "name") {
            Some(".") => None,
            Some(a) => Some(a.to_owned()),
            // 부르는 이름은 그 폴더의 패키지 이름이다. 잇기에서 파일을 찾은 뒤에 바로잡는다.
            None => {
                out.push(Import {
                    hidden: vec!["package".into()],
                    ..self.import(
                        path.clone(),
                        path.rsplit('/').next().map(str::to_owned),
                        None,
                    )
                });
                return;
            }
        };
        out.push(Import {
            open: local.is_none(),
            ..self.import(path, local, None)
        });
    }

    /// Java·Kotlin·Scala·C#·PHP. 문장의 글자를 읽어 이름마다 하나로 편다.
    fn package(&self, n: Node, out: &mut Vec<Import>) {
        let t = self.text(n);
        // PHP의 `require 'x.php'`는 파일 경로다.
        if t.contains(['\'', '"']) {
            if let Some(p) = quoted(t) {
                out.push(self.open(format!("./{}", p.trim_start_matches('/'))));
            }
            return;
        }
        let t = t.trim().trim_end_matches(';').replace('\\', ".");
        // Kotlin의 `import p.A.`when``
        let t = t.replace('`', "");
        let mut body = t.as_str();
        while let Some((word, rest)) = body.split_once(char::is_whitespace) {
            if !matches!(
                word,
                "import" | "static" | "using" | "global" | "use" | "function" | "const"
            ) {
                break;
            }
            body = rest.trim_start();
        }
        let csharp = n.kind() == "using_directive";
        let global = csharp && t.starts_with("global ");
        let first = out.len();
        let (prefix, list) = match body.split_once('{') {
            Some((p, l)) => (
                p.trim().trim_end_matches('.'),
                l.trim_end().trim_end_matches('}'),
            ),
            None => ("", body),
        };
        // Scala의 `import p.{A => _, _}`는 A만 뺀다.
        let mut hidden = Vec::new();
        for one in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some((name, "_")) = split_alias(one) {
                hidden.push(name.to_owned());
                continue;
            }
            let (path, alias) = match (one.split_once('='), split_alias(one)) {
                // C#: `using X = A.B`
                (Some((a, p)), _) if csharp => (p.trim(), Some(a.trim())),
                (_, Some((p, a))) => (p, Some(a)),
                _ => (one, None),
            };
            let full = if prefix.is_empty() {
                path.to_owned()
            } else {
                format!("{prefix}.{path}")
            };
            let full = full.trim_start_matches('.');
            let whole = [".*", "._"].iter().find_map(|w| full.strip_suffix(w));
            // C#의 `using A.B`는 이름공간 전체다.
            if let Some(p) = whole.or((csharp && alias.is_none()).then_some(full)) {
                out.push(self.open(p.to_owned()));
            } else {
                let local = alias.or(full.rsplit('.').next()).map(str::to_owned);
                out.push(self.import(full.to_owned(), local, None));
            }
        }
        for i in &mut out[first..] {
            i.global = global;
            if i.open {
                i.hidden.clone_from(&hidden);
            }
        }
    }

    fn path(&self, n: Node, out: &mut Vec<Import>) {
        let t = self.text(n);
        let Some(path) = quoted(t) else { return };
        if n.kind() != "import_directive" {
            out.push(Import {
                public: true,
                ..self.open(path)
            });
            return;
        }
        // Solidity: `import {A as B, C} from "x"`, `import * as z from "x"`
        if let Some((_, l)) = t.split_once('{') {
            for one in l.split('}').next().unwrap_or("").split(',') {
                let (name, local) = split_alias(one.trim()).unwrap_or((one.trim(), one.trim()));
                out.push(self.import(path.clone(), Some(local.into()), Some(name.into())));
            }
        } else {
            let local = self.field(n, "alias").map(str::to_owned);
            out.push(Import {
                open: local.is_none(),
                public: true,
                ..self.import(path, local, None)
            });
        }
    }
}

/// `A as B`, `A => B`.
fn split_alias(s: &str) -> Option<(&str, &str)> {
    let (p, a) = s.split_once(" as ").or_else(|| s.split_once("=>"))?;
    Some((p.trim(), a.trim()))
}

fn children<'t>(n: Node<'t>) -> impl Iterator<Item = Node<'t>> {
    (0..n.named_child_count()).filter_map(move |i| n.named_child(i as u32))
}

fn descendants(n: Node<'_>) -> Vec<Node<'_>> {
    let mut all: Vec<Node> = children(n).collect();
    let mut i = 0;
    while i < all.len() {
        let c = all[i];
        all.extend(children(c));
        i += 1;
    }
    all
}

fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
}

/// 글 안의 첫 따옴표 문자열. C의 `<x.h>`도 같다.
fn quoted(s: &str) -> Option<String> {
    if let Some(p) = s.strip_prefix('<') {
        return Some(p.trim_end_matches('>').to_owned());
    }
    let start = s.find(['"', '\''])?;
    let q = s[start..].chars().next()?;
    let rest = &s[start + 1..];
    Some(rest[..rest.find(q)?].to_owned())
}

fn unquote(s: &str) -> String {
    s.trim().trim_matches(['"', '\'', '`', '[', ']']).to_owned()
}
