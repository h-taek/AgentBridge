//! 대상(운영체제)이나 조건에 따라 골라 쓰는 정의의 조건. Rust의 `cfg(…)`와 Go의 `//go:build …`, 파일 이름의 꼬리를 읽는다.

use tree_sitter::Node;

use super::{Lang, shape::Shape};

const UNIX: &[&str] = &[
    "linux",
    "darwin",
    "freebsd",
    "netbsd",
    "openbsd",
    "dragonfly",
    "android",
    "ios",
    "solaris",
    "illumos",
    "aix",
];
const OTHER: &[&str] = &["windows", "js", "wasip1", "plan9"];
const ARCH: &[&str] = &[
    "amd64", "386", "arm", "arm64", "wasm", "riscv64", "ppc64", "ppc64le", "s390x", "mips",
    "mipsle", "mips64", "mips64le", "loong64", "x86", "x86_64", "aarch64", "wasm32", "wasm64",
];

#[derive(Debug, PartialEq)]
enum Cfg {
    Atom(String),
    Not(Box<Cfg>),
    All(Vec<Cfg>),
    Any(Vec<Cfg>),
}

impl Cfg {
    /// 이 운영체제(또는 CPU)에서 참인가. 그것으로 정해지지 않으면 `None`.
    fn on(&self, os: &str) -> Option<bool> {
        match self {
            Cfg::Atom(a) => {
                let a = match a
                    .strip_prefix("target_os=")
                    .or(a.strip_prefix("target_family="))
                    .or(a.strip_prefix("target_arch="))
                {
                    Some("macos") => "darwin",
                    Some(x) => x,
                    None => a.as_str(),
                };
                let cpu = ARCH.contains(&os);
                match a {
                    "unix" if !cpu => Some(UNIX.contains(&os)),
                    _ if !cpu && (UNIX.contains(&a) || OTHER.contains(&a)) => Some(a == os),
                    _ if cpu && ARCH.contains(&a) => Some(a == os),
                    _ => None,
                }
            }
            Cfg::Not(x) => x.on(os).map(|b| !b),
            Cfg::All(all) => {
                let v: Vec<_> = all.iter().map(|x| x.on(os)).collect();
                if v.contains(&Some(false)) {
                    Some(false)
                } else {
                    (!v.contains(&None)).then_some(true)
                }
            }
            Cfg::Any(all) => {
                let v: Vec<_> = all.iter().map(|x| x.on(os)).collect();
                if v.contains(&Some(true)) {
                    Some(true)
                } else {
                    (!v.contains(&None)).then_some(false)
                }
            }
        }
    }

    /// 꼭 참이어야 하는 것들.
    fn needs<'a>(&'a self, out: &mut Vec<&'a Cfg>) {
        match self {
            Cfg::All(all) => all.iter().for_each(|x| x.needs(out)),
            x => out.push(x),
        }
    }
}

/// 두 조건이 함께 참일 수 없는가.
pub(in crate::graph) fn apart(a: &str, b: &str) -> bool {
    let (Some(a), Some(b)) = (parse(a), parse(b)) else {
        return false;
    };
    let possible = |os: &&&str| a.on(os) != Some(false) && b.on(os) != Some(false);
    if !UNIX.iter().chain(OTHER).any(|os| possible(&os)) || !ARCH.iter().any(|a| possible(&a)) {
        return true;
    }
    let (mut x, mut y) = (Vec::new(), Vec::new());
    a.needs(&mut x);
    b.needs(&mut y);
    let negates = |p: &Cfg, q: &Cfg| matches!(p, Cfg::Not(n) if **n == *q);
    x.iter()
        .any(|p| y.iter().any(|q| negates(p, q) || negates(q, p)))
}

/// 두 조건이 모두 참이어야 한다.
pub(in crate::graph) fn both(a: Option<&str>, b: Option<&str>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("all({a},{b})")),
        (a, b) => a.or(b).map(str::to_owned),
    }
}

/// `all(unix, not(target_os = "macos"))`, `linux && !cgo`.
fn parse(s: &str) -> Option<Cfg> {
    let mut p = Parser {
        s: s.as_bytes(),
        at: 0,
    };
    let c = p.or()?;
    p.space();
    (p.at == p.s.len()).then_some(c)
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.s.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn eat(&mut self, w: &str) -> bool {
        self.space();
        let hit = self.s[self.at..].starts_with(w.as_bytes());
        self.at += if hit { w.len() } else { 0 };
        hit
    }

    fn or(&mut self) -> Option<Cfg> {
        let mut all = vec![self.and()?];
        while self.eat("||") {
            all.push(self.and()?);
        }
        Some(if all.len() == 1 {
            all.remove(0)
        } else {
            Cfg::Any(all)
        })
    }

    fn and(&mut self) -> Option<Cfg> {
        let mut all = vec![self.one()?];
        while self.eat("&&") {
            all.push(self.one()?);
        }
        Some(if all.len() == 1 {
            all.remove(0)
        } else {
            Cfg::All(all)
        })
    }

    fn one(&mut self) -> Option<Cfg> {
        if self.eat("!") {
            return Some(Cfg::Not(Box::new(self.one()?)));
        }
        if self.eat("(") {
            let c = self.or()?;
            return self.eat(")").then_some(c);
        }
        self.space();
        let start = self.at;
        while self
            .s
            .get(self.at)
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
        {
            self.at += 1;
        }
        let word = std::str::from_utf8(&self.s[start..self.at])
            .ok()
            .filter(|w| !w.is_empty())?
            .to_owned();
        if matches!(word.as_str(), "all" | "any" | "not") && self.eat("(") {
            let mut list = Vec::new();
            while !self.eat(")") {
                list.push(self.or()?);
                self.eat(",");
            }
            return Some(match word.as_str() {
                "all" => Cfg::All(list),
                "any" => Cfg::Any(list),
                _ => Cfg::Not(Box::new(list.pop()?)),
            });
        }
        if self.eat("=") {
            if !self.eat("\"") {
                return None;
            }
            let from = self.at;
            while self.s.get(self.at).is_some_and(|c| *c != b'"') {
                self.at += 1;
            }
            let value = std::str::from_utf8(&self.s[from..self.at]).ok()?.to_owned();
            self.eat("\"");
            return Some(Cfg::Atom(format!("{word}={value}")));
        }
        Some(Cfg::Atom(word))
    }
}

/// 파일 전체에 걸린 조건.
pub(super) fn of_file(lang: &Lang, path: &str, src: &str) -> Option<String> {
    match lang.name {
        "go" => {
            let build = src
                .lines()
                .take_while(|l| !l.starts_with("package "))
                .find_map(|l| l.strip_prefix("//go:build "))
                .map(str::trim);
            let name = path.rsplit('/').next()?.strip_suffix(".go")?;
            let name = name.strip_suffix("_test").unwrap_or(name);
            let mut tail: Vec<&str> = name.split('_').skip(1).collect();
            let known = |w: &str| UNIX.contains(&w) || OTHER.contains(&w);
            let cpu = tail.last().copied().filter(|w| ARCH.contains(w));
            if cpu.is_some() {
                tail.pop();
            }
            let os = tail.last().copied().filter(|w| known(w));
            both(build, both(os, cpu).as_deref())
        }
        "rust" => src
            .lines()
            .find_map(|l| l.trim().strip_prefix("#![cfg("))
            .and_then(|l| l.strip_suffix(")]"))
            .map(str::to_owned),
        _ => None,
    }
}

/// 정의와 그것을 감싼 것에 붙은 `#[cfg(…)]`.
pub(super) fn of_item(shape: &Shape, n: Node, src: &[u8]) -> Option<String> {
    let mut out: Option<String> = None;
    let mut at = Some(n);
    while let Some(x) = at {
        if x.kind().ends_with("_item") || x.kind() == "macro_definition" {
            let mut before = x.prev_named_sibling();
            while let Some(a) = before.filter(|b| {
                matches!(
                    b.kind(),
                    "attribute_item" | "line_comment" | "block_comment"
                )
            }) {
                let text: String = a
                    .utf8_text(src)
                    .unwrap_or_default()
                    .split_whitespace()
                    .collect();
                if let Some(c) = text
                    .strip_prefix("#[cfg(")
                    .and_then(|c| c.strip_suffix(")]"))
                {
                    out = both(out.as_deref(), Some(c));
                }
                before = a.prev_named_sibling();
            }
        }
        at = shape.parent(x);
    }
    out
}
