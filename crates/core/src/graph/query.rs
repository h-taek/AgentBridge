//! 색인을 읽어 `graph` 명령과 화면의 답을 만든다(spec/02 4.16절).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use super::lang::resolve::file_name;

/// 색인을 읽기 전용으로 연다.
pub fn open(db: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    c.busy_timeout(std::time::Duration::from_secs(2))?;
    Ok(c)
}

/// 잇기까지 한 번이라도 끝난 색인인가.
pub fn is_ready(db: &Path) -> bool {
    let linked = |c: Connection| {
        c.query_row("SELECT 1 FROM meta WHERE key = 'manifests'", [], |_| Ok(()))
            .optional()
    };
    db.exists() && matches!(open(db).and_then(linked), Ok(Some(())))
}

/// 답하지 못하는 까닭.
#[derive(Debug)]
pub enum Refusal {
    /// 부른 쪽이 고쳐 다시 부르면 된다.
    Reject(String),
    Db(rusqlite::Error),
}

impl From<rusqlite::Error> for Refusal {
    fn from(e: rusqlite::Error) -> Self {
        Refusal::Db(e)
    }
}

type Answer = Result<Vec<String>, Refusal>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Symbol {
    file: i64,
    kind: String,
    /// `<담은 타입>.<이름>`. 담은 것이 없으면 이름만이다.
    name: String,
    line: i64,
}

/// 관계를 따라갈 때의 자리. 함수 바깥에 적은 코드는 그 파일이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Spot {
    File(i64),
    Symbol(i64),
}

/// 대상을 푼 것.
enum Found {
    File(i64),
    /// 이름과 자리가 같은 정의들(오버로드, 조건마다 나눠 적은 것).
    Symbols(Vec<i64>),
}

struct Edge {
    from: Spot,
    to: Spot,
    import: bool,
    sure: bool,
    line: i64,
}

/// 색인 전체. 관계를 끝까지 따라가는 명령이 있어 한 번에 읽는다.
struct Graph {
    files: HashMap<i64, String>,
    symbols: BTreeMap<i64, Symbol>,
    edges: Vec<Edge>,
}

impl Graph {
    fn load(c: &Connection) -> rusqlite::Result<Graph> {
        let files = c
            .prepare("SELECT id, path FROM files")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let symbols = c
            .prepare("SELECT id, file, kind, name, parent, line FROM symbols")?
            .query_map([], |r| {
                let (name, parent): (String, Option<String>) = (r.get(3)?, r.get(4)?);
                let name = match parent.filter(|p| !p.is_empty()) {
                    Some(p) => format!("{p}.{name}"),
                    None => name,
                };
                let s = Symbol {
                    file: r.get(1)?,
                    kind: r.get(2)?,
                    name,
                    line: r.get(5)?,
                };
                Ok((r.get(0)?, s))
            })?
            .collect::<Result<_, _>>()?;
        let edges = c
            .prepare(
                "SELECT kind, from_file, from_symbol, to_file, to_symbol, certain, line FROM edges",
            )?
            .query_map([], |r| {
                let spot = |f: i64, s: Option<i64>| s.map_or(Spot::File(f), Spot::Symbol);
                Ok(Edge {
                    from: spot(r.get(1)?, r.get(2)?),
                    to: spot(r.get(3)?, r.get(4)?),
                    import: r.get_ref(0)?.as_str()? == "import",
                    sure: r.get(5)?,
                    line: r.get(6)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(Graph {
            files,
            symbols,
            edges,
        })
    }

    fn file_of(&self, s: Spot) -> i64 {
        match s {
            Spot::File(f) => f,
            Spot::Symbol(s) => self.symbols.get(&s).map_or(0, |s| s.file),
        }
    }

    fn path(&self, file: i64) -> &str {
        self.files.get(&file).map_or("", String::as_str)
    }

    /// `<경로>:<줄>  <종류> <이름>`. `line`이 없으면 정의한 줄이다.
    fn show(&self, s: Spot, line: Option<i64>, sure: bool) -> String {
        let guess = if sure { "" } else { " (추정)" };
        let path = self.path(self.file_of(s));
        match (s, line) {
            (Spot::Symbol(id), _) => {
                let Some(s) = self.symbols.get(&id) else {
                    return String::new();
                };
                let line = line.unwrap_or(s.line);
                format!("{path}:{line}  {} {}{guess}", s.kind, s.name)
            }
            (Spot::File(_), Some(line)) => {
                format!("{path}:{line}  file {}{guess}", file_name(path))
            }
            (Spot::File(_), None) => format!("{path}{guess}"),
        }
    }

    /// 대상과 그 안에 든 것들. 클래스를 바꾸는 것은 그 메서드를 바꾸는 것이기도 하다.
    fn within(&self, t: &Found) -> HashSet<Spot> {
        match t {
            Found::File(f) => (self.symbols.iter())
                .filter(|(_, s)| s.file == *f)
                .map(|(id, _)| Spot::Symbol(*id))
                .chain([Spot::File(*f)])
                .collect(),
            Found::Symbols(all) => {
                let of = |id: &i64| {
                    self.symbols
                        .get(id)
                        .map(|s| (s.file, format!("{}.", s.name)))
                };
                let owners: Vec<_> = all.iter().filter_map(of).collect();
                (self.symbols.iter())
                    .filter(|(id, s)| {
                        let mut o = owners.iter();
                        all.contains(id) || o.any(|(f, p)| s.file == *f && s.name.starts_with(p))
                    })
                    .map(|(id, _)| Spot::Symbol(*id))
                    .collect()
            }
        }
    }

    /// `start`를 부르는 쪽으로 한 단계씩 `depth`까지. 단계마다 (자리, 확인된 관계로만 닿는가).
    fn callers_by_step(&self, start: HashSet<Spot>, depth: usize) -> Vec<Vec<(Spot, bool)>> {
        let mut into: HashMap<Spot, Vec<(Spot, bool)>> = HashMap::new();
        for e in &self.edges {
            into.entry(e.to).or_default().push((e.from, e.sure));
        }
        let mut seen = start.clone();
        let mut now: Vec<(Spot, bool)> = start.into_iter().map(|s| (s, true)).collect();
        let mut out = Vec::new();
        while out.len() < depth {
            let mut next: BTreeMap<Spot, bool> = BTreeMap::new();
            for (s, sure) in &now {
                for (from, e) in into.get(s).into_iter().flatten() {
                    if !seen.contains(from) {
                        *next.entry(*from).or_default() |= *sure && *e;
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            seen.extend(next.keys());
            now = next.into_iter().collect();
            now.sort_by_key(|(s, _)| self.place(*s));
            out.push(now.clone());
        }
        out
    }

    /// 보이는 차례.
    fn place(&self, s: Spot) -> (&str, i64) {
        let line = match s {
            Spot::File(_) => 0,
            Spot::Symbol(id) => self.symbols.get(&id).map_or(0, |s| s.line),
        };
        (self.path(self.file_of(s)), line)
    }

    /// `from`의 것이 부르기를 이어 `to`의 것에 닿는 가장 짧은 길.
    fn path_between(&self, from: &HashSet<Spot>, to: &HashSet<Spot>) -> Option<Vec<(Spot, bool)>> {
        let mut out: HashMap<Spot, Vec<(Spot, bool)>> = HashMap::new();
        for e in self.edges.iter().filter(|e| !e.import) {
            out.entry(e.from).or_default().push((e.to, e.sure));
        }
        let mut before: HashMap<Spot, Option<(Spot, bool)>> =
            from.iter().map(|s| (*s, None)).collect();
        let mut queue: VecDeque<Spot> = from.iter().copied().collect();
        while let Some(s) = queue.pop_front() {
            if to.contains(&s) {
                let mut path = Vec::new();
                let mut at = s;
                while let Some((prev, sure)) = before[&at] {
                    path.push((at, sure));
                    at = prev;
                }
                path.push((at, true));
                path.reverse();
                return Some(path);
            }
            for (n, sure) in out.get(&s).into_iter().flatten() {
                if !before.contains_key(n) {
                    before.insert(*n, Some((s, *sure)));
                    queue.push_back(*n);
                }
            }
        }
        None
    }

    /// 대상을 푼다. 파일 경로, `<경로>:<이름>`, 이름 순으로 본다.
    fn find(&self, target: &str) -> Result<Found, Refusal> {
        let file = |p: &str| {
            let p = p.strip_prefix("./").unwrap_or(p);
            self.files.iter().find(|(_, x)| *x == p).map(|(id, _)| *id)
        };
        if let Some(f) = file(target) {
            return Ok(Found::File(f));
        }
        let within = target
            .split_once(':')
            .and_then(|(p, n)| Some((file(p)?, n.trim_start_matches(':'))));
        let (only, name) = match within {
            Some((f, n)) => (Some(f), n),
            None => (None, target),
        };
        let name = name.replace("::", ".");
        // `Type.run`이나 `run`. 이름공간까지 적지 않아도 된다.
        let fits = |s: &Symbol| {
            s.name == name
                || s.name
                    .strip_suffix(name.as_str())
                    .is_some_and(|head| head.ends_with('.'))
        };
        let mut found: BTreeMap<(&str, &str), Vec<i64>> = BTreeMap::new();
        for (id, s) in &self.symbols {
            if only.is_none_or(|f| f == s.file) && fits(s) {
                let key = (self.path(s.file), s.name.as_str());
                found.entry(key).or_default().push(*id);
            }
        }
        // 이름이 꼭 같은 것이 그 파일에 하나면 안쪽의 같은 이름보다 먼저다.
        if only.is_some() && found.len() > 1 {
            let same = found.iter().find(|((_, n), _)| *n == name);
            if let Some((_, ids)) = same {
                return Ok(Found::Symbols(ids.clone()));
            }
        }
        match found.len() {
            0 => Err(Refusal::Reject(format!(
                "\"{target}\"을 색인에서 찾지 못했다."
            ))),
            1 => Ok(Found::Symbols(
                found.into_values().next().unwrap_or_default(),
            )),
            n => {
                let mut text = format!("\"{target}\"이 여럿이다. 하나를 골라 다시 부른다.");
                for (path, name) in found.keys().take(LIMIT) {
                    text += &format!("\n  {path}:{name}");
                }
                if n > LIMIT {
                    text += &format!("\n  … {}개 더", n - LIMIT);
                }
                Err(Refusal::Reject(text))
            }
        }
    }
}

/// 한 번에 내는 줄 수.
pub const LIMIT: usize = 100;

/// `limit`줄까지만 남기고 남은 수를 붙인다.
pub fn cut(mut lines: Vec<String>, limit: usize) -> Vec<String> {
    if lines.len() > limit {
        let more = lines.len() - limit;
        lines.truncate(limit);
        lines.push(format!("… {more}개 더"));
    }
    lines
}

/// 이름에 낱말이 든 것. (경로, 줄, 종류, 이름). 파일이면 줄이 없다.
pub struct Hit {
    pub path: String,
    pub symbol: Option<(i64, String, String)>,
}

/// 이름이 똑같은 것, 낱말로 시작하는 것, 나머지 순. 큰 글자와 작은 글자를 가리지 않는다.
pub fn search(c: &Connection, word: &str) -> rusqlite::Result<Vec<Hit>> {
    let word = word.to_lowercase();
    let rank = |name: &str| {
        let name = name.to_lowercase();
        match name.find(&word) {
            Some(0) if name.len() == word.len() => Some(0),
            Some(0) => Some(1),
            Some(_) => Some(2),
            None => None,
        }
    };
    let mut out: Vec<(i32, Hit)> = Vec::new();
    let mut q = c.prepare("SELECT path FROM files")?;
    for path in q.query_map([], |r| r.get::<_, String>(0))? {
        let path = path?;
        let whole = path.to_lowercase().contains(&word).then_some(2);
        if let Some(r) = rank(file_name(&path)).or(whole) {
            out.push((r, Hit { path, symbol: None }));
        }
    }
    let mut q = c.prepare(
        "SELECT f.path, s.line, s.kind, s.name, s.parent FROM symbols s JOIN files f ON f.id = s.file",
    )?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let name = r.get_ref(3)?.as_str()?;
        let parent = r.get_ref(4)?.as_str_or_null()?.filter(|p| !p.is_empty());
        let whole = parent.map_or_else(|| name.to_owned(), |p| format!("{p}.{name}"));
        // `Type.run`으로도 찾는다.
        let part = || word.contains('.').then(|| rank(&whole)).flatten();
        if let Some(n) = rank(name).or_else(part) {
            let symbol = Some((r.get(1)?, r.get(2)?, whole));
            out.push((
                n,
                Hit {
                    path: r.get(0)?,
                    symbol,
                },
            ));
        }
    }
    out.sort_by(|(a, x), (b, y)| {
        let key = |h: &Hit| h.symbol.as_ref().map(|s| s.0);
        (a, &x.path, key(x)).cmp(&(b, &y.path, key(y)))
    });
    Ok(out.into_iter().map(|(_, h)| h).collect())
}

pub fn query(c: &Connection, word: &str) -> Answer {
    let all = search(c, word)?;
    if all.is_empty() {
        return Ok(vec![format!("\"{word}\"이 이름에 든 것이 없다.")]);
    }
    let show = |h: Hit| match h.symbol {
        Some((line, kind, name)) => format!("{}:{line}  {kind} {name}", h.path),
        None => h.path,
    };
    Ok(all.into_iter().map(show).collect())
}

/// 부르는 쪽(`up`)이나 불리는 쪽의 줄들. 같은 자리의 같은 관계는 한 번만 낸다.
fn tied(g: &Graph, of: &HashSet<Spot>, up: bool) -> Vec<String> {
    let mut out: BTreeMap<(String, i64, Spot), bool> = BTreeMap::new();
    for e in g.edges.iter().filter(|e| !e.import) {
        let (me, other) = if up { (e.to, e.from) } else { (e.from, e.to) };
        if !of.contains(&me) {
            continue;
        }
        // 부르는 곳은 부른 줄이, 부르는 것은 정의한 줄이 볼 자리다.
        let line = if up { e.line } else { g.place(other).1 };
        let key = (g.path(g.file_of(other)).to_owned(), line, other);
        *out.entry(key).or_default() |= e.sure;
    }
    out.into_iter()
        .map(|((_, line, s), sure)| g.show(s, Some(line).filter(|l| *l > 0), sure))
        .collect()
}

fn titled(out: &mut Vec<String>, title: &str, lines: Vec<String>) {
    if lines.is_empty() {
        out.push(format!("{title}: 없음"));
    } else {
        out.push(format!("{title}:"));
        out.extend(lines.into_iter().map(|l| format!("  {l}")));
    }
}

pub fn node(c: &Connection, target: &str) -> Answer {
    let g = Graph::load(c)?;
    let mut out = Vec::new();
    match g.find(target)? {
        Found::File(f) => {
            let (mut using, mut used) = (BTreeMap::new(), BTreeMap::new());
            for e in &g.edges {
                let (a, b) = (g.file_of(e.from), g.file_of(e.to));
                if a == f && b != f {
                    *using.entry(g.path(b)).or_insert(false) |= e.sure;
                } else if b == f && a != f {
                    *used.entry(g.path(a)).or_insert(false) |= e.sure;
                }
            }
            let list = |all: BTreeMap<&str, bool>| {
                let guess = |sure| if sure { "" } else { " (추정)" };
                all.iter()
                    .map(|(p, s)| format!("{p}{}", guess(*s)))
                    .collect()
            };
            out.push(g.path(f).to_owned());
            titled(&mut out, "이 파일을 쓰는 파일", list(used));
            titled(&mut out, "이 파일이 쓰는 파일", list(using));
            let mut own: Vec<i64> = (g.symbols.iter())
                .filter(|(_, s)| s.file == f)
                .map(|(id, _)| *id)
                .collect();
            own.sort_by_key(|id| g.symbols[id].line);
            let own = own.iter().map(|id| g.show(Spot::Symbol(*id), None, true));
            titled(&mut out, "담긴 심볼", own.collect());
        }
        Found::Symbols(ids) => {
            out.extend(ids.iter().map(|id| g.show(Spot::Symbol(*id), None, true)));
            let of: HashSet<Spot> = ids.into_iter().map(Spot::Symbol).collect();
            titled(&mut out, "부르는 곳", tied(&g, &of, true));
            titled(&mut out, "부르는 것", tied(&g, &of, false));
        }
    }
    Ok(out)
}

/// 파일이면 그 파일 밖에서 부르는 곳(`up`)이나 그 파일이 밖에서 부르는 것만 낸다.
pub fn calls(c: &Connection, target: &str, up: bool) -> Answer {
    let mut g = Graph::load(c)?;
    let t = g.find(target)?;
    let of: HashSet<Spot> = match &t {
        Found::Symbols(ids) => ids.iter().copied().map(Spot::Symbol).collect(),
        Found::File(_) => g.within(&t),
    };
    if let Found::File(f) = t {
        let edges = std::mem::take(&mut g.edges);
        let out = |e: &Edge| g.file_of(e.from) != f || g.file_of(e.to) != f;
        g.edges = edges.into_iter().filter(out).collect();
    }
    let lines = tied(&g, &of, up);
    if lines.is_empty() {
        let what = if up { "부르는 곳" } else { "부르는 것" };
        return Ok(vec![format!("{what}이 없다.")]);
    }
    Ok(lines)
}

pub fn impact(c: &Connection, target: &str, depth: usize) -> Answer {
    let g = Graph::load(c)?;
    let t = g.find(target)?;
    let steps = g.callers_by_step(g.within(&t), depth);
    if steps.is_empty() {
        return Ok(vec!["영향받는 곳이 없다.".to_owned()]);
    }
    let mut out = Vec::new();
    for (i, all) in steps.into_iter().enumerate() {
        let lines = all.into_iter().map(|(s, sure)| g.show(s, None, sure));
        titled(&mut out, &format!("{}단계", i + 1), lines.collect());
    }
    Ok(out)
}

pub fn explore(c: &Connection, targets: &[String]) -> Answer {
    let g = Graph::load(c)?;
    let mut all = Vec::new();
    let mut out = Vec::new();
    for t in targets {
        let found = g.find(t)?;
        match &found {
            Found::File(f) => out.push(g.path(*f).to_owned()),
            Found::Symbols(ids) => {
                out.extend(ids.iter().map(|id| g.show(Spot::Symbol(*id), None, true)));
            }
        }
        all.push(g.within(&found));
    }
    for i in 0..all.len() {
        for j in i + 1..all.len() {
            let (a, b) = (&targets[i], &targets[j]);
            let (title, path) = match g.path_between(&all[i], &all[j]) {
                Some(p) => (format!("{a} → {b}"), Some(p)),
                None => (format!("{b} → {a}"), g.path_between(&all[j], &all[i])),
            };
            match path {
                Some(p) => {
                    let lines = p.into_iter().map(|(s, sure)| g.show(s, None, sure));
                    titled(&mut out, &title, lines.collect());
                }
                None => out.push(format!("{a} · {b}: 잇는 호출이 없다")),
            }
        }
    }
    Ok(out)
}

pub fn files(c: &Connection, folder: Option<&str>) -> Answer {
    let g = Graph::load(c)?;
    let mut linked: HashMap<i64, HashSet<i64>> = HashMap::new();
    for e in &g.edges {
        let (a, b) = (g.file_of(e.from), g.file_of(e.to));
        if a != b {
            linked.entry(a).or_default().insert(b);
            linked.entry(b).or_default().insert(a);
        }
    }
    let mut count: HashMap<i64, usize> = HashMap::new();
    for s in g.symbols.values() {
        *count.entry(s.file).or_default() += 1;
    }
    let folder = folder.map(|f| f.trim_start_matches("./").trim_end_matches('/'));
    let folder = folder.filter(|f| !f.is_empty() && *f != ".");
    let inside = |p: &str| {
        folder.is_none_or(|f| p.strip_prefix(f).is_some_and(|rest| rest.starts_with('/')))
    };
    let mut out: Vec<String> = (g.files.iter())
        .filter(|(_, p)| inside(p))
        .map(|(id, p)| {
            let (n, m) = (
                count.get(id).unwrap_or(&0),
                linked.get(id).map_or(0, HashSet::len),
            );
            format!("{p}  심볼 {n} · 이어진 파일 {m}")
        })
        .collect();
    out.sort();
    if out.is_empty() {
        return Ok(vec!["색인된 파일이 없다.".to_owned()]);
    }
    Ok(out)
}

/// 시험 파일인가(spec/02 4.16절).
fn is_test(path: &str) -> bool {
    let name = file_name(path);
    let mut folders = path.split('/').rev().skip(1);
    folders.any(|d| matches!(d, "test" | "tests" | "__tests__"))
        || [".test.", ".spec.", "_test."]
            .iter()
            .any(|m| name.contains(m))
        || name.starts_with("test_")
        || name.starts_with("tests.")
}

pub fn affected(c: &Connection, targets: &[String]) -> Answer {
    let g = Graph::load(c)?;
    let mut start = HashSet::new();
    for t in targets {
        match g.find(t)? {
            f @ Found::File(_) => start.extend(g.within(&f)),
            Found::Symbols(_) => {
                return Err(Refusal::Reject(format!("파일 경로가 아니다: {t}")));
            }
        }
    }
    let mut tests: BTreeMap<&str, bool> = BTreeMap::new();
    let own = start.iter().map(|s| (*s, true)).collect();
    for (s, sure) in [own]
        .into_iter()
        .chain(g.callers_by_step(start, usize::MAX))
        .flatten()
    {
        let p = g.path(g.file_of(s));
        if is_test(p) {
            *tests.entry(p).or_default() |= sure;
        }
    }
    if tests.is_empty() {
        return Ok(vec!["걸리는 시험 파일이 없다.".to_owned()]);
    }
    let guess = |sure| if sure { "" } else { " (추정)" };
    Ok(tests
        .into_iter()
        .map(|(p, sure)| format!("{p}{}", guess(sure)))
        .collect())
}

/// 파일(경로, 심볼 수)과 이어진 파일 짝(순번).
type Overview = (Vec<(String, u32)>, Vec<(u32, u32)>);

/// 화면의 전체 그래프.
pub fn overview(c: &Connection) -> rusqlite::Result<Overview> {
    let mut at: HashMap<i64, u32> = HashMap::new();
    let mut files = Vec::new();
    let mut q = c.prepare(
        "SELECT f.id, f.path, (SELECT count(*) FROM symbols s WHERE s.file = f.id) FROM files f ORDER BY f.path",
    )?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        at.insert(r.get(0)?, files.len() as u32);
        files.push((r.get(1)?, r.get(2)?));
    }
    let mut q = c.prepare(
        "SELECT DISTINCT min(from_file, to_file), max(from_file, to_file) FROM edges WHERE from_file <> to_file",
    )?;
    let pairs = q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
    let mut links = Vec::new();
    for p in pairs {
        let (a, b) = p?;
        if let (Some(a), Some(b)) = (at.get(&a), at.get(&b)) {
            links.push((*a, *b));
        }
    }
    links.sort_unstable();
    Ok((files, links))
}

/// 화면의 로컬 그래프.
#[derive(Debug, Default, PartialEq)]
pub struct Local {
    /// (이름, 줄).
    pub functions: Vec<(String, u32)>,
    /// (부르는 함수의 순번, 불리는 함수의 순번, 확인된 관계인가).
    pub calls: Vec<(u32, u32, bool)>,
    pub links: Vec<LocalLink>,
}

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct LocalLink {
    pub path: String,
    /// 이 파일의 함수의 순번. 함수 밖의 것이면 없다.
    pub function: Option<u32>,
    /// 저쪽의 이름. 파일 자체(import)거나 함수 밖이면 없다.
    pub name: Option<String>,
    /// 저쪽이 이 파일을 쓴다.
    pub incoming: bool,
    pub certain: bool,
}

/// 색인에 없는 파일이면 `None`.
pub fn local(c: &Connection, path: &str) -> rusqlite::Result<Option<Local>> {
    let id: Option<i64> = c
        .query_row("SELECT id FROM files WHERE path = ?1", [path], |r| r.get(0))
        .optional()?;
    let Some(f) = id else { return Ok(None) };
    let mut out = Local::default();
    let mut at: HashMap<i64, u32> = HashMap::new();
    // 함수와, 부르는 관계가 있는 나머지 정의(만든 클래스 등).
    let mut q = c.prepare(
        "SELECT id, name, line FROM symbols s WHERE file = ?1 AND (kind IN ('function', 'method')
           OR EXISTS (SELECT 1 FROM edges e WHERE e.to_symbol = s.id) OR EXISTS (SELECT 1 FROM edges e WHERE e.from_symbol = s.id))
         ORDER BY line, id",
    )?;
    let mut rows = q.query([f])?;
    while let Some(r) = rows.next()? {
        at.insert(r.get(0)?, out.functions.len() as u32);
        out.functions.push((r.get(1)?, r.get(2)?));
    }
    let mut calls: BTreeMap<(u32, u32), bool> = BTreeMap::new();
    let mut links: BTreeMap<(String, Option<u32>, Option<String>, bool), bool> = BTreeMap::new();
    let mut q = c.prepare(
        "SELECT e.from_file, e.from_symbol, e.to_file, e.to_symbol, e.certain, p.path, s.name
         FROM edges e
         JOIN files p ON p.id = CASE WHEN e.from_file = ?1 THEN e.to_file ELSE e.from_file END
         LEFT JOIN symbols s ON s.id = CASE WHEN e.from_file = ?1 THEN e.to_symbol ELSE e.from_symbol END
         WHERE e.from_file = ?1 OR e.to_file = ?1",
    )?;
    let mut rows = q.query(params![f])?;
    while let Some(r) = rows.next()? {
        let (from_file, from): (i64, Option<i64>) = (r.get(0)?, r.get(1)?);
        let (to_file, to): (i64, Option<i64>) = (r.get(2)?, r.get(3)?);
        let sure: bool = r.get(4)?;
        let own = |s: Option<i64>| s.and_then(|s| at.get(&s).copied());
        if from_file == to_file {
            if let (Some(a), Some(b)) = (own(from), own(to)) {
                *calls.entry((a, b)).or_default() |= sure;
            }
            continue;
        }
        let incoming = to_file == f;
        let function = own(if incoming { to } else { from });
        let key = (r.get(5)?, function, r.get(6)?, incoming);
        *links.entry(key).or_default() |= sure;
    }
    out.calls = calls.into_iter().map(|((a, b), s)| (a, b, s)).collect();
    out.links = links
        .into_iter()
        .map(|((path, function, name, incoming), certain)| LocalLink {
            path,
            function,
            name,
            incoming,
            certain,
        })
        .collect();
    Ok(Some(out))
}

#[cfg(test)]
mod tests;
