//! import 문을 `Import`로 읽는다. 파일로 푸는 것은 `resolve`다.

use tree_sitter::Node;

use super::{Import, Imports};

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
            out.push(r.import(unquote(r.text(n)), local, None));
        }
        Imports::Swift => {
            let t = r.text(n);
            // `import struct Mod.Name`도 모듈 이름은 첫 마디다.
            let last = t.split_whitespace().last().unwrap_or("");
            let module = last.split('.').next().unwrap_or("");
            out.push(r.import(module.to_owned(), None, None));
        }
        Imports::Ruby => {
            let relative = r.text(n).starts_with("require_relative");
            if let Some(p) = quoted(r.text(n)) {
                let p = if relative { format!("./{p}") } else { p };
                out.push(r.import(p, None, None));
            }
        }
        Imports::Dart => {
            let local = r.field(n, "alias").map(str::to_owned);
            if let Some(p) = quoted(r.text(n)) {
                out.push(r.import(p, local, None));
            }
        }
        Imports::Include | Imports::Path => r.path(n, out),
    }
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
        }
    }

    /// `const u = require('x')`에서 `u`.
    fn assigned_name(&self, n: Node, statement: &str) -> Option<String> {
        let mut at = n;
        while let Some(p) = at.parent() {
            if p.kind() == statement {
                let first = p.named_child(0)?;
                let t = self.text(first);
                return is_name(t).then(|| t.to_owned());
            }
            at = p;
        }
        None
    }

    fn js(&self, n: Node, out: &mut Vec<Import>) {
        if n.kind() == "string" {
            let local = self.assigned_name(n, "variable_declarator");
            out.push(self.import(unquote(self.text(n)), local, None));
            return;
        }
        let Some(path) = self.field(n, "source").map(unquote) else {
            return;
        };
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
                    // 기본 내보내기는 가져온 쪽 이름을 알 수 없어 같은 이름으로 본다.
                    for d in children(c).filter(|d| d.kind() == "identifier") {
                        let t = self.text(d);
                        out.push(self.import(path.clone(), Some(t.into()), Some(t.into())));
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
            out.push(self.import(path, None, None));
        }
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
            out.push(self.import(module.to_owned(), None, None));
        }
    }

    fn rust(&self, n: Node, out: &mut Vec<Import>) {
        // 파일 안에 적은 `mod m { … }`의 `super`는 이 파일을 가리킨다.
        let mut inline = 0;
        let mut at = n.parent();
        while let Some(p) = at {
            inline += usize::from(p.kind() == "mod_item");
            at = p.parent();
        }
        if n.kind() == "mod_item" {
            if let Some(name) = self.field(n, "name") {
                out.push(self.import(format!("self::{name}"), Some(name.into()), None));
            }
            return;
        }
        let Some(arg) = n.child_by_field_name("argument") else {
            return;
        };
        let mut push = |path: String, local: Option<String>| {
            let mut segs: Vec<&str> = path.split("::").collect();
            let supers = segs
                .iter()
                .take_while(|s| **s == "super")
                .count()
                .min(inline);
            if supers > 0 {
                segs.drain(..supers);
                if segs.first() != Some(&"super") {
                    segs.insert(0, "self");
                }
            }
            out.push(self.import(segs.join("::"), local, None));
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
                    push(join(p), Some(a.to_owned()));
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
            None => path.rsplit('/').next().map(str::to_owned),
        };
        out.push(self.import(path, local, None));
    }

    /// Java·Kotlin·Scala·C#·PHP. 문장의 글자를 읽어 이름마다 하나로 편다.
    fn package(&self, n: Node, out: &mut Vec<Import>) {
        let t = self.text(n);
        // PHP의 `require 'x.php'`는 파일 경로다.
        if t.contains(['\'', '"']) {
            if let Some(p) = quoted(t) {
                out.push(self.import(format!("./{}", p.trim_start_matches('/')), None, None));
            }
            return;
        }
        let t = t.trim().trim_end_matches(';').replace('\\', ".");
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
        let (prefix, list) = match body.split_once('{') {
            Some((p, l)) => (
                p.trim().trim_end_matches('.'),
                l.trim_end().trim_end_matches('}'),
            ),
            None => ("", body),
        };
        for one in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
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
                out.push(self.import(p.to_owned(), None, None));
            } else {
                let local = alias.or(full.rsplit('.').next()).map(str::to_owned);
                out.push(self.import(full.to_owned(), local, None));
            }
        }
    }

    fn path(&self, n: Node, out: &mut Vec<Import>) {
        let t = self.text(n);
        let Some(path) = quoted(t) else { return };
        if n.kind() != "import_directive" {
            out.push(self.import(path, None, None));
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
            out.push(self.import(path, local, None));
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

/// 글 안의 첫 따옴표 문자열.
fn quoted(s: &str) -> Option<String> {
    let start = s.find(['"', '\''])?;
    let q = s[start..].chars().next()?;
    let rest = &s[start + 1..];
    Some(rest[..rest.find(q)?].to_owned())
}

fn unquote(s: &str) -> String {
    s.trim().trim_matches(['"', '\'', '`', '[', ']']).to_owned()
}
