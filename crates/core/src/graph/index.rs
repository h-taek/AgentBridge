//! 코드 색인 프로세스 `ergane graph-index`(spec/03 3.11절). 대상 파일을 모으고, 바뀐 파일만 뽑고, 모두 다시 이어 저장한다.
//!
//! 진행은 표준 출력에 한 줄 JSON(`Progress`)으로 낸다. 문법 라이브러리가 프로세스를 중단시킬 수 있어 파일마다
//! 읽기 시작과 끝을 알린다. core는 끝나지 않은 파일을 `--skip`으로 넘겨 다시 띄운다.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Instant, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::lang::resolve::{file_name, is_manifest, lang_of};
use super::lang::{Extracted, Source, extract, is_fragment, lang_named, needs_look, source_of};
use super::link::{FileFacts, link};

#[cfg_attr(windows, path = "index/win.rs")]
#[cfg_attr(not(windows), path = "index/mac.rs")]
mod imp;

/// 저장 형식이나 뽑기·잇기 규칙이 바뀌면 올린다. 다르면 지우고 새로 만든다.
const FORMAT: i64 = 2;
/// 이보다 큰 파일은 점으로만 넣는다(spec/02 4.16절).
const MAX_BYTES: u64 = 16 << 20;
const BATCH: usize = 200;
/// 깊이 겹친 식에서도 넘치지 않게 넉넉히 잡는다.
const STACK: usize = 16 << 20;

const SCHEMA: &str = "
CREATE TABLE files (
  id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, lang TEXT NOT NULL, size INTEGER NOT NULL, mtime INTEGER NOT NULL,
  ctime INTEGER NOT NULL, hash TEXT NOT NULL, state TEXT NOT NULL, facts TEXT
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

/// `ergane graph-index --root <폴더> --db <파일> [--from <파일>] [--skip <경로>]…`
pub fn main(args: &[String]) -> i32 {
    let (mut root, mut db, mut from, mut skip) = (None, None, None, HashSet::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match (a.as_str(), it.next()) {
            ("--root", Some(v)) => root = Some(PathBuf::from(v)),
            ("--db", Some(v)) => db = Some(PathBuf::from(v)),
            ("--from", Some(v)) => from = Some(PathBuf::from(v)),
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
    imp::yield_to_others();
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 4).max(1));
    let report = |p: Progress| {
        let mut out = std::io::stdout().lock();
        let line = serde_json::to_string(&p).expect("progress serializes");
        if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
            // core가 먼저 내려갔다. 새 core가 띄운 색인과 같은 파일에 쓰지 않게 바로 끝난다.
            std::process::exit(1);
        }
    };
    if let Some(from) = from {
        seed(&from, &db);
    }
    match run(&root, &db, &skip, threads, &report) {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("ergane: 코드 색인 실패: {e:#}");
            1
        }
    }
}

/// 색인이 아직 없으면 `from`을 복사해 시작한다. 복사하지 못하면 처음부터 만들면 된다.
fn seed(from: &Path, db: &Path) {
    if db.exists() || !from.exists() {
        return;
    }
    let copy = || -> anyhow::Result<()> {
        if let Some(dir) = db.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let to = db
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("경로가 UTF-8이 아니다"))?;
        Connection::open(from)?.execute("VACUUM INTO ?1", [to])?;
        Ok(())
    };
    if copy().is_err() {
        remove(db);
    }
}

struct Found {
    path: String,
    stamp: Stamp,
}

/// 내용이 바뀌었는지 읽지 않고 아는 값. 내용을 바꾼 뒤 수정 시각을 되돌려도 `ctime`은 바뀐다.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: i64,
    mtime: i64,
    ctime: i64,
}

struct Row {
    stamp: Stamp,
    hash: String,
    skipped: bool,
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
    match update(root, db, skip, threads, report) {
        // 다시 만들 수 있는 것이라 읽다가 깨진 것이 드러나면 지우고 처음부터 한다.
        Err(e) if is_damaged(&e) => {
            remove(db);
            update(root, db, skip, threads, report)
        }
        done => done,
    }
}

/// 저장된 것이 깨져서 난 오류인가. 디스크가 찼거나 다른 프로세스가 쓰는 중인 것은 아니다.
fn is_damaged(e: &anyhow::Error) -> bool {
    use rusqlite::{Error, ErrorCode};
    match e.downcast_ref::<Error>() {
        Some(Error::SqliteFailure(e, _)) => {
            matches!(e.code, ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
        }
        Some(
            Error::FromSqlConversionFailure(..)
            | Error::InvalidColumnType(..)
            | Error::IntegralValueOutOfRange(..),
        ) => true,
        Some(_) => false,
        None => e.is::<serde_json::Error>() || e.is::<rusqlite::types::FromSqlError>(),
    }
}

/// 색인 파일과 딸린 파일을 지운다.
pub(super) fn remove(db: &Path) {
    for ext in ["", "-wal", "-shm"] {
        let mut p = db.as_os_str().to_owned();
        p.push(ext);
        let _ = std::fs::remove_file(p);
    }
}

fn update(
    root: &Path,
    db: &Path,
    skip: &HashSet<String>,
    threads: usize,
    report: &(dyn Fn(Progress) + Sync),
) -> anyhow::Result<bool> {
    let mut c = open(db)?;
    let (found, manifests) = scan(root);
    let old: HashMap<String, Row> = c
        .prepare("SELECT path, size, mtime, ctime, hash, state = 'skipped' FROM files")?
        .query_map([], |r| {
            let row = Row {
                stamp: Stamp {
                    size: r.get(1)?,
                    mtime: r.get(2)?,
                    ctime: r.get(3)?,
                },
                hash: r.get(4)?,
                skipped: r.get(5)?,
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
                .is_none_or(|r| r.stamp != f.stamp || skip.contains(&f.path) && !r.skipped)
        })
        .collect();
    let mut done = total - work.len();
    report(Progress::Count { done, total });

    let next = AtomicUsize::new(0);
    std::thread::scope(|s| -> anyhow::Result<()> {
        let (tx, rx) = mpsc::channel::<Result<Read, String>>();
        for _ in 0..threads.min(work.len()) {
            let tx = tx.clone();
            let (next, work, old) = (&next, &work, &old);
            std::thread::Builder::new()
                .stack_size(STACK)
                .spawn_scoped(s, move || {
                    while let Some(f) = work.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let read = read(root, f, old.get(&f.path), skip.contains(&f.path), report);
                        if tx.send(read.ok_or_else(|| f.path.clone())).is_err() {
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
            done += usize::from(!last);
            match one {
                Some(Ok(r)) => batch.push(r),
                // 읽을 수 없게 된 파일의 옛 정의를 남기지 않는다.
                Some(Err(p)) if old.contains_key(&p) => {
                    let tx = c.transaction()?;
                    set_meta(&tx, "linked", "0")?;
                    tx.execute("DELETE FROM files WHERE path = ?1", [&p])?;
                    tx.commit()?;
                    dirty = true;
                }
                _ => {}
            }
            if batch.len() >= BATCH || last {
                dirty |= store(&mut c, std::mem::take(&mut batch))?;
            }
            if last || told.elapsed().as_millis() >= 100 {
                report(Progress::Count { done, total });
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
            return Ok(is_whole(&c)?.then_some(c));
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
    remove(db);
    try_open()?.ok_or_else(|| anyhow::anyhow!("색인 파일을 새로 만들지 못했다"))
}

/// 깨진 곳이 없고 표와 찾아보기가 `SCHEMA`대로 다 있는가.
fn is_whole(c: &Connection) -> rusqlite::Result<bool> {
    let shape = |c: &Connection| -> rusqlite::Result<Vec<Option<String>>> {
        c.prepare("SELECT sql FROM sqlite_master ORDER BY name")?
            .query_map([], |r| r.get(0))?
            .collect()
    };
    let new = Connection::open_in_memory()?;
    new.execute_batch(SCHEMA)?;
    // 쪽 하나만 깨져도 그 표를 읽을 때까지 모른다. 8MB에 10ms쯤 걸린다.
    let sound: String = c.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
    Ok(sound == "ok" && shape(c)? == shape(&new)?)
}

/// 색인할 파일들과 import를 풀 때 볼 파일들의 내용.
fn scan(root: &Path) -> (Vec<Found>, Vec<(String, String)>) {
    let (mut found, mut manifests) = (Vec::new(), Vec::new());
    // 깃 저장소가 아니어도 `.gitignore`를 따른다.
    let walked = ignore::WalkBuilder::new(root)
        .require_git(false)
        .build()
        .flatten()
        .filter_map(|e| Some(e.path().strip_prefix(root).ok()?.to_str()?.to_owned()));
    let paths: BTreeSet<String> = walked.chain(tracked(root)).collect();
    for path in &paths {
        let full = root.join(path);
        let Some(m) = full.symlink_metadata().ok().filter(|m| m.is_file()) else {
            continue;
        };
        if is_manifest(path)
            && let Ok(text) = std::fs::read_to_string(&full)
        {
            manifests.push((path.to_owned(), text));
        }
        let fragment = || {
            let mut head = Vec::new();
            let read = std::fs::File::open(&full).and_then(|f| {
                std::io::Read::read_to_end(&mut std::io::Read::take(f, 1 << 16), &mut head)
            });
            read.is_ok() && is_fragment(path, &String::from_utf8_lossy(&head))
        };
        if source_of(path).is_some() && (!needs_look(path) || fragment()) {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            let changed = ergane_platform::fs::stat(&full);
            found.push(Found {
                path: path.to_owned(),
                stamp: Stamp {
                    size: m.len() as i64,
                    mtime: mtime.map_or(0, |d| d.as_nanos() as i64),
                    ctime: changed.map_or(0, |s| s.changed_ns as i64),
                },
            });
        }
    }
    (found, manifests)
}

/// git에 이미 올린 파일. `.gitignore`에 걸려도 git은 무시하지 않는다. git이 없거나 저장소가 아니면 비어 있다.
fn tracked(root: &Path) -> Vec<String> {
    let out = std::process::Command::new("git")
        .args(["-c", "core.fsmonitor=false", "ls-files", "-z"])
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let hidden = |p: &str| p.split('/').any(|part| part.starts_with('.'));
    text.split('\0')
        .filter(|p| !p.is_empty() && !hidden(p))
        .map(str::to_owned)
        .collect()
}

/// 읽지 못하면 `None`이다. 저장하지 않으므로 다음 색인에서 다시 읽는다.
fn read(
    root: &Path,
    f: &Found,
    old: Option<&Row>,
    skip: bool,
    report: &(dyn Fn(Progress) + Sync),
) -> Option<Read> {
    let found = Found {
        path: f.path.clone(),
        ..*f
    };
    let done = |hash, state, facts| {
        Some(Read {
            found,
            hash,
            state,
            facts,
        })
    };
    let bytes = std::fs::read(root.join(&f.path)).ok()?;
    let h = hash(&bytes);
    // 내용이 그대로다. 넘기라고 한 것은 이미 넘긴 것일 때만 그대로다.
    if old.is_some_and(|o| o.hash == h && (o.skipped || !skip)) {
        return done(h, "", None);
    }
    if skip {
        return done(h, "skipped", Some(None));
    }
    let Some(Source::Parsed(lang)) = source_of(&f.path).filter(|_| {
        bytes.len() as u64 <= MAX_BYTES
            && ![".min.", "-min."]
                .iter()
                .any(|m| file_name(&f.path).contains(m))
            && !is_minified(&bytes)
    }) else {
        return done(h, "plain", Some(None));
    };
    report(Progress::Begin(f.path.clone()));
    let facts = extract(lang, &f.path, &String::from_utf8_lossy(&bytes));
    report(Progress::End(f.path.clone()));
    done(h, "parsed", Some(Some(facts)))
}

/// 배포하려고 줄인 파일. 이름이 한두 글자로 바뀌어 있어 관계에 뜻이 없다. 줄을 나눴든 아니든 빈칸이 거의 없이 코드가 빽빽하다.
fn is_minified(bytes: &[u8]) -> bool {
    let count = |all: &[u8]| bytes.iter().filter(|b| all.contains(b)).count();
    let plain = bytes.iter().filter(|b| b.is_ascii()).count();
    // 사람이 쓴 코드는 빈칸과 들여쓰기가 7%를 넘는다(공개 저장소 92곳의 소스). 괄호가 드문 것은 코드가 아니라 자료다.
    bytes.len() > 2000 && count(b" \t\r\n") * 100 < plain * 5 && count(b"(;{") * 50 > plain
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
            tx.prepare_cached(
                "UPDATE files SET size = ?2, mtime = ?3, ctime = ?4 WHERE path = ?1",
            )?
            .execute(params![f.path, f.stamp.size, f.stamp.mtime, f.stamp.ctime])?;
            continue;
        };
        let lang = match source_of(&f.path) {
            // `.h`는 내용을 봐야 C인지 C++인지 Objective-C인지 안다.
            Some(Source::Parsed(l)) => facts.as_ref().map_or(l.name, |x| &x.lang).to_owned(),
            Some(Source::Plain(n)) => n.to_owned(),
            None => String::new(),
        };
        let facts = facts.map(|x| serde_json::to_string(&x)).transpose()?;
        tx.prepare_cached(
            "INSERT INTO files (path, lang, size, mtime, ctime, hash, state, facts) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (path) DO UPDATE SET lang = ?2, size = ?3, mtime = ?4, ctime = ?5, hash = ?6, state = ?7, facts = ?8",
        )?
        .execute(params![f.path, lang, f.stamp.size, f.stamp.mtime, f.stamp.ctime, r.hash, r.state, facts])?;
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
            let facts: Extracted = serde_json::from_str(r.get_ref(2)?.as_str()?)?;
            // `.h`가 어느 언어인지는 뽑을 때 정했다.
            let Some(lang) = lang_named(&facts.lang).or_else(|| lang_of(&path)) else {
                continue;
            };
            ids.push(r.get::<_, i64>(0)?);
            files.push(FileFacts { path, lang, facts });
        }
    }
    let edges = std::thread::scope(|s| {
        let t = std::thread::Builder::new()
            .stack_size(STACK * 4)
            .spawn_scoped(s, || link(&mut files, manifests))?;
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
