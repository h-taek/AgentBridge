//! 코드 색인 프로세스 `ergane graph-index`(spec/03 3.11절). 대상 파일을 모으고, 바뀐 파일만 뽑고, 모두 다시 이어 저장한다.
//!
//! 진행은 표준 출력에 한 줄 JSON(`Progress`)으로 낸다. 문법 라이브러리가 프로세스를 중단시킬 수 있어 파일마다
//! 읽기 시작과 끝을 알린다. core는 끝나지 않은 파일을 `--skip`으로 넘겨 다시 띄운다.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Instant, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::lang::resolve::{is_manifest, lang_of};
use super::lang::{Extracted, Source, extract, source_of};
use super::link::{FileFacts, link};

/// 저장 형식이나 뽑기·잇기 규칙이 바뀌면 올린다. 다르면 지우고 새로 만든다.
const FORMAT: i64 = 1;
/// 이보다 큰 파일은 점으로만 넣는다(spec/02 4.16절).
const MAX_BYTES: u64 = 1 << 20;
const BATCH: usize = 200;
/// 깊이 겹친 식에서도 넘치지 않게 넉넉히 잡는다.
const STACK: usize = 16 << 20;

const SCHEMA: &str = "
CREATE TABLE files (
  id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, lang TEXT NOT NULL, size INTEGER NOT NULL, mtime INTEGER NOT NULL,
  hash TEXT NOT NULL, state TEXT NOT NULL, facts TEXT
);
CREATE TABLE symbols (
  id INTEGER PRIMARY KEY, file INTEGER NOT NULL, kind TEXT NOT NULL, name TEXT NOT NULL, parent TEXT,
  line INTEGER NOT NULL, end_line INTEGER NOT NULL
);
CREATE TABLE edges (
  kind TEXT NOT NULL, from_file INTEGER NOT NULL, from_symbol INTEGER, to_file INTEGER NOT NULL, to_symbol INTEGER,
  certain INTEGER NOT NULL, line INTEGER NOT NULL
);
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE INDEX symbols_name ON symbols (name);
CREATE INDEX symbols_file ON symbols (file);
CREATE INDEX edges_from ON edges (from_symbol);
CREATE INDEX edges_to ON edges (to_symbol);
CREATE INDEX edges_from_file ON edges (from_file);
CREATE INDEX edges_to_file ON edges (to_file);
";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Progress {
    /// 읽은 파일 수와 전체 수.
    Count {
        done: usize,
        total: usize,
    },
    Begin(String),
    End(String),
    /// 끝남. `changed`면 관계가 새로 저장됐다.
    Finished {
        changed: bool,
    },
}

/// `ergane graph-index --root <폴더> --db <파일> [--skip <경로>]…`
pub fn main(args: &[String]) -> i32 {
    let (mut root, mut db, mut skip) = (None, None, HashSet::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match (a.as_str(), it.next()) {
            ("--root", Some(v)) => root = Some(PathBuf::from(v)),
            ("--db", Some(v)) => db = Some(PathBuf::from(v)),
            ("--skip", Some(v)) => {
                skip.insert(v.clone());
            }
            _ => {
                eprintln!("ergane: graph-index가 모르는 인자다: {a}");
                return 2;
            }
        }
    }
    let (Some(root), Some(db)) = (root, db) else {
        eprintln!("ergane: graph-index에는 --root와 --db가 있어야 한다");
        return 2;
    };
    // 세션과 다른 앱이 먼저 돌게 한다.
    unsafe { libc::nice(10) };
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 4).max(1));
    let report = |p: Progress| {
        let mut out = std::io::stdout().lock();
        // core가 먼저 내려갔으면 쓸 곳이 없다. 색인은 끝까지 한다.
        let _ = writeln!(
            out,
            "{}",
            serde_json::to_string(&p).expect("progress serializes")
        );
        let _ = out.flush();
    };
    match run(&root, &db, &skip, threads, &report) {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("ergane: 코드 색인 실패: {e:#}");
            1
        }
    }
}

struct Found {
    path: String,
    size: u64,
    mtime: i64,
}

struct Row {
    size: u64,
    mtime: i64,
    hash: String,
}

/// 한 파일을 읽은 결과.
struct Read {
    found: Found,
    hash: String,
    state: &'static str,
    /// 내용이 그대로면 `None`이고, 크기와 시각만 고친다.
    facts: Option<Option<Extracted>>,
}

/// 색인을 지금 파일에 맞춘다. 관계가 새로 저장됐으면 `true`.
pub fn run(
    root: &Path,
    db: &Path,
    skip: &HashSet<String>,
    threads: usize,
    report: &(dyn Fn(Progress) + Sync),
) -> anyhow::Result<bool> {
    let mut c = open(db)?;
    let (found, manifests) = scan(root);
    let old: HashMap<String, Row> = c
        .prepare("SELECT path, size, mtime, hash FROM files")?
        .query_map([], |r| {
            let row = Row {
                size: r.get::<_, i64>(1)? as u64,
                mtime: r.get(2)?,
                hash: r.get(3)?,
            };
            Ok((r.get(0)?, row))
        })?
        .collect::<Result<_, _>>()?;
    let total = found.len();
    let present: HashSet<&str> = found.iter().map(|f| f.path.as_str()).collect();
    let gone: Vec<&String> = old
        .keys()
        .filter(|p| !present.contains(p.as_str()))
        .collect();
    let manifest_hash = hash(serde_json::to_string(&manifests)?.as_bytes());
    let mut dirty = !gone.is_empty()
        || meta(&c, "linked")?.as_deref() != Some("1")
        || meta(&c, "manifests")?.as_deref() != Some(&manifest_hash);
    if !gone.is_empty() {
        let tx = c.transaction()?;
        set_meta(&tx, "linked", "0")?;
        for p in gone {
            tx.execute("DELETE FROM files WHERE path = ?1", [p])?;
        }
        tx.commit()?;
    }

    let work: Vec<Found> = found
        .into_iter()
        .filter(|f| {
            old.get(&f.path)
                .is_none_or(|r| (r.size, r.mtime) != (f.size, f.mtime))
                || skip.contains(&f.path)
        })
        .collect();
    let mut done = total - work.len();
    report(Progress::Count { done, total });

    let next = AtomicUsize::new(0);
    std::thread::scope(|s| -> anyhow::Result<()> {
        let (tx, rx) = mpsc::channel::<Read>();
        for _ in 0..threads.min(work.len()) {
            let tx = tx.clone();
            let (next, work, old) = (&next, &work, &old);
            std::thread::Builder::new()
                .stack_size(STACK)
                .spawn_scoped(s, move || {
                    while let Some(f) = work.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let read = read(root, f, old.get(&f.path), skip.contains(&f.path), report);
                        if tx.send(read).is_err() {
                            break;
                        }
                    }
                })?;
        }
        drop(tx);
        let mut batch = Vec::new();
        let mut told = Instant::now();
        loop {
            let one = rx.recv().ok();
            let last = one.is_none();
            batch.extend(one);
            if batch.len() >= BATCH || last {
                done += batch.len();
                dirty |= store(&mut c, std::mem::take(&mut batch))?;
            }
            if last || told.elapsed().as_millis() >= 100 {
                report(Progress::Count {
                    done: done + batch.len(),
                    total,
                });
                told = Instant::now();
            }
            if last {
                return Ok(());
            }
        }
    })?;

    if dirty {
        relink(&mut c, &manifests, &manifest_hash)?;
    }
    report(Progress::Finished { changed: dirty });
    Ok(dirty)
}

fn open(db: &Path) -> anyhow::Result<Connection> {
    if let Some(dir) = db.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let try_open = || -> rusqlite::Result<Option<Connection>> {
        let c = Connection::open(db)?;
        c.busy_timeout(std::time::Duration::from_secs(10))?;
        c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v == FORMAT {
            return Ok(Some(c));
        }
        let empty: i64 = c.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))?;
        if v == 0 && empty == 0 {
            c.execute_batch(&format!(
                "BEGIN; {SCHEMA} PRAGMA user_version = {FORMAT}; COMMIT;"
            ))?;
            return Ok(Some(c));
        }
        Ok(None)
    };
    match try_open() {
        Ok(Some(c)) => return Ok(c),
        // 다시 만들 수 있는 것이라 깨졌거나 형식이 다르면 새로 만든다.
        Ok(None) => {}
        Err(rusqlite::Error::SqliteFailure(e, _))
            if matches!(
                e.code,
                rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt
            ) => {}
        Err(e) => return Err(e.into()),
    }
    for ext in ["", "-wal", "-shm"] {
        let mut p = db.as_os_str().to_owned();
        p.push(ext);
        let _ = std::fs::remove_file(p);
    }
    try_open()?.ok_or_else(|| anyhow::anyhow!("색인 파일을 새로 만들지 못했다"))
}

/// 색인할 파일들과 import를 풀 때 볼 파일들의 내용.
fn scan(root: &Path) -> (Vec<Found>, Vec<(String, String)>) {
    let (mut found, mut manifests) = (Vec::new(), Vec::new());
    // 깃 저장소가 아니어도 `.gitignore`를 따른다.
    for e in ignore::WalkBuilder::new(root)
        .require_git(false)
        .build()
        .flatten()
    {
        if !e.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let Some(path) = e.path().strip_prefix(root).ok().and_then(|p| p.to_str()) else {
            continue;
        };
        if is_manifest(path)
            && let Ok(text) = std::fs::read_to_string(e.path())
        {
            manifests.push((path.to_owned(), text));
        }
        if source_of(path).is_some()
            && let Ok(m) = e.metadata()
        {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            found.push(Found {
                path: path.to_owned(),
                size: m.len(),
                mtime: mtime.map_or(0, |d| d.as_nanos() as i64),
            });
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    manifests.sort();
    (found, manifests)
}

fn read(
    root: &Path,
    f: &Found,
    old: Option<&Row>,
    skip: bool,
    report: &(dyn Fn(Progress) + Sync),
) -> Read {
    let found = Found {
        path: f.path.clone(),
        ..*f
    };
    let done = |hash, state, facts| Read {
        found,
        hash,
        state,
        facts,
    };
    // 그사이 지워졌거나 읽을 수 없으면 빈 파일로 둔다. 다음 색인에서 바로잡힌다.
    let bytes = std::fs::read(root.join(&f.path)).unwrap_or_default();
    let h = hash(&bytes);
    if skip {
        return done(h, "skipped", Some(None));
    }
    if old.is_some_and(|o| o.hash == h) {
        return done(h, "", None);
    }
    let Some(Source::Parsed(lang)) =
        source_of(&f.path).filter(|_| bytes.len() as u64 <= MAX_BYTES && !is_minified(&bytes))
    else {
        return done(h, "plain", Some(None));
    };
    report(Progress::Begin(f.path.clone()));
    let facts = extract(lang, &f.path, &String::from_utf8_lossy(&bytes));
    report(Progress::End(f.path.clone()));
    done(h, "parsed", Some(Some(facts)))
}

/// 배포하려고 줄인 파일. 이름이 한두 글자로 바뀌어 있어 관계에 뜻이 없다.
fn is_minified(bytes: &[u8]) -> bool {
    let lines = bytes.iter().filter(|b| **b == b'\n').count() + 1;
    bytes.len() > 5000 && bytes.len() / lines > 500
}

/// 읽은 묶음을 저장한다. 내용이 바뀐 것이 있으면 `true`.
fn store(c: &mut Connection, batch: Vec<Read>) -> anyhow::Result<bool> {
    let changed = batch.iter().any(|r| r.facts.is_some());
    let tx = c.transaction()?;
    if changed {
        set_meta(&tx, "linked", "0")?;
    }
    for r in batch {
        let f = &r.found;
        let Some(facts) = r.facts else {
            tx.prepare_cached("UPDATE files SET size = ?2, mtime = ?3 WHERE path = ?1")?
                .execute(params![f.path, f.size as i64, f.mtime])?;
            continue;
        };
        let lang = match source_of(&f.path) {
            Some(Source::Parsed(l)) => l.name,
            Some(Source::Plain(n)) => n,
            None => "",
        };
        let facts = facts.map(|x| serde_json::to_string(&x)).transpose()?;
        tx.prepare_cached(
            "INSERT INTO files (path, lang, size, mtime, hash, state, facts) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (path) DO UPDATE SET size = ?3, mtime = ?4, hash = ?5, state = ?6, facts = ?7",
        )?
        .execute(params![f.path, lang, f.size as i64, f.mtime, r.hash, r.state, facts])?;
    }
    tx.commit()?;
    Ok(changed)
}

/// 저장된 것 전부로 관계를 다시 만든다. 파일 하나가 바뀌어도 다른 파일의 관계가 바뀔 수 있다.
fn relink(
    c: &mut Connection,
    manifests: &[(String, String)],
    manifest_hash: &str,
) -> anyhow::Result<()> {
    let mut ids = Vec::new();
    let mut files = Vec::new();
    {
        let mut q =
            c.prepare("SELECT id, path, facts FROM files WHERE facts IS NOT NULL ORDER BY path")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let path: String = r.get(1)?;
            let Some(lang) = lang_of(&path) else { continue };
            let facts = serde_json::from_str(r.get_ref(2)?.as_str()?)?;
            ids.push(r.get::<_, i64>(0)?);
            files.push(FileFacts { path, lang, facts });
        }
    }
    let edges = std::thread::scope(|s| {
        let t = std::thread::Builder::new()
            .stack_size(STACK * 4)
            .spawn_scoped(s, || link(&files, manifests))?;
        t.join().map_err(|_| anyhow::anyhow!("잇기가 중단됐다"))
    })?;
    let tx = c.transaction()?;
    tx.execute_batch("DELETE FROM symbols; DELETE FROM edges;")?;
    // 파일마다 첫 심볼의 id. 파일 안의 순번을 더하면 심볼 id다.
    let mut first = Vec::with_capacity(files.len());
    let mut id = 1i64;
    {
        let mut q = tx.prepare(
            "INSERT INTO symbols (id, file, kind, name, parent, line, end_line) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for (f, file) in files.iter().enumerate() {
            first.push(id);
            for d in &file.facts.defs {
                q.execute(params![
                    id,
                    ids[f],
                    d.kind.as_str(),
                    d.name,
                    d.parent,
                    d.line as i64,
                    d.end_line as i64
                ])?;
                id += 1;
            }
        }
        let symbol = |(f, d): (usize, Option<usize>)| d.map(|d| first[f] + d as i64);
        let mut q = tx.prepare(
            "INSERT INTO edges (kind, from_file, from_symbol, to_file, to_symbol, certain, line) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for e in edges {
            q.execute(params![
                e.kind.as_str(),
                ids[e.from.0],
                symbol(e.from),
                ids[e.to.0],
                symbol(e.to),
                e.certain,
                e.line as i64
            ])?;
        }
    }
    set_meta(&tx, "manifests", manifest_hash)?;
    set_meta(&tx, "linked", "1")?;
    tx.commit()?;
    Ok(())
}

fn meta(c: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    c.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()
}

fn set_meta(c: &Connection, key: &str, value: &str) -> rusqlite::Result<usize> {
    c.execute(
        "INSERT INTO meta VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2",
        [key, value],
    )
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests;
