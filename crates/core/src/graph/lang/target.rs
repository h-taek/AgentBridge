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
    "tvos",
    "watchos",
    "visionos",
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
                .map(|l| l.trim().to_owned())
                .or_else(|| old_go(src));
            let build = build.as_deref();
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
        _ if lang.family == "c" || lang.name == "scala" => {
            // 대상마다 폴더를 나눠 같은 이름의 것을 적는다(`src/unix`, `src/win`, `src/main/scala-2.13`).
            let mut dirs = path.rsplit('/').skip(1);
            dirs.find_map(|d| match (lang.name, d.to_lowercase().as_str()) {
                ("scala", d) => d
                    .strip_prefix("scala-")
                    .and_then(|v| v.split('.').next())
                    .filter(|v| matches!(*v, "2" | "3"))
                    .map(|v| if v == "2" { "scala2" } else { "!scala2" }),
                (_, "unix" | "posix") => Some("unix"),
                (_, "win" | "win32" | "windows" | "win64") => Some("windows"),
                (_, "linux") => Some("linux"),
                (_, "darwin" | "macos" | "osx" | "mac") => Some("darwin"),
                (_, "ios") => Some("ios"),
                (_, "android") => Some("android"),
                _ => None,
            })
            .map(str::to_owned)
        }
        _ => None,
    }
}

/// `//go:build` 전의 방식. 줄끼리는 모두, 빈칸은 하나라도, 쉼표는 모두 참이어야 한다.
fn old_go(src: &str) -> Option<String> {
    let head = src.lines().take_while(|l| !l.starts_with("package "));
    let all: Vec<String> = head
        .filter_map(|l| {
            l.trim()
                .strip_prefix("//")?
                .trim_start()
                .strip_prefix("+build ")
        })
        .map(|l| {
            let any: Vec<String> = l
                .split_whitespace()
                .map(|w| format!("({})", w.replace(',', "&&")))
                .collect();
            format!("({})", any.join("||"))
        })
        .collect();
    (!all.is_empty()).then(|| all.join("&&"))
}

/// Swift의 `#if … #elseif … #else … #endif`가 감싼 자리들과 그 조건.
pub(super) fn swift_areas(shape: &Shape, src: &[u8]) -> Vec<(usize, usize, String)> {
    // `os(iOS)`는 `ios`로, 나머지 물음(`canImport(UIKit)`)은 이름 하나로 적는다.
    static ASK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(\w+)\(([^()]*)\)").expect("정규식이 맞다")
    });
    let plain = |s: &str| {
        ASK.replace_all(s, |c: &regex::Captures| match (&c[1], &c[2]) {
            ("os", "macOS" | "OSX") => "darwin".to_owned(),
            ("os" | "arch", x) => x.trim().to_lowercase(),
            (f, x) => {
                let x = x.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
                format!("{f}_{x}")
            }
        })
        .into_owned()
    };
    let mut out = Vec::new();
    // 열려 있는 것마다 (시작, 이 갈래에 적은 조건, 앞 갈래들이 아니라는 조건).
    let mut open: Vec<(usize, String, Vec<String>)> = Vec::new();
    for i in shape.all.iter().filter(|i| i.node.kind() == "directive") {
        let (from, to) = (i.node.start_byte(), i.node.end_byte());
        let text = i.node.utf8_text(src).unwrap_or_default().trim();
        if let Some(c) = text.strip_prefix("#if") {
            open.push((to, plain(c.trim()), Vec::new()));
            continue;
        }
        let next = text.strip_prefix("#elseif").map(|c| plain(c.trim()));
        let last = text.starts_with("#else") && next.is_none();
        if !(next.is_some() || last || text.starts_with("#endif")) {
            continue;
        }
        let Some((start, now, mut before)) = open.pop() else {
            continue;
        };
        let own = (!now.is_empty()).then(|| format!("({now})"));
        let all: Vec<String> = before.iter().cloned().chain(own).collect();
        out.push((start, from, all.join("&&")));
        if next.is_some() || last {
            before.push(format!("!({now})"));
            open.push((to, next.unwrap_or_default(), before));
        }
    }
    out
}

/// 정의와 그것을 감싼 것에 붙은 `#[cfg(…)]`.
pub(super) fn of_item(shape: &Shape, n: Node, src: &[u8]) -> Option<String> {
    let mut out: Option<String> = None;
    let mut at = Some(n);
    while let Some(x) = at {
        if x.kind().ends_with("_item") || x.kind() == "macro_definition" {
            out = both(out.as_deref(), attributes(x, src).as_deref());
        }
        at = shape.parent(x);
    }
    out
}

/// `mod m;`과 그것을 감싼 것에 붙은 `#[cfg(…)]`.
pub(super) fn of_mod(n: Node, src: &[u8]) -> Option<String> {
    let mut out: Option<String> = None;
    let mut at = Some(n);
    while let Some(x) = at {
        out = both(out.as_deref(), attributes(x, src).as_deref());
        at = x.parent();
    }
    out
}

/// 바로 앞에 붙은 `#[cfg(…)]`들.
fn attributes(x: Node, src: &[u8]) -> Option<String> {
    let mut out: Option<String> = None;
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
    out
}
