//! 옛 형식 기억을 새 형식으로 옮긴다(spec/02 3.7절). 지금 TS(`memoryMigrate.ts`)와 같은 결과를 낸다.
//!
//! 옛 형식은 `docs/<분류>/<슬러그>.md`에 있던 `# 제목 / ## Summary / [## Tags] / [## Index Entries] / ## Details`다.
//! 형식만 바꾸고 내용은 고치지 않는다. 기억 줄을 쥔 채 부른다.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::format::{
    MemoryFields, collapse_space, is_js_space, parse_memory_file, render_memory_file, split_crlf,
};
use super::store::{self, Side};
use crate::fsutil::atomic_write;
use crate::paths::Paths;
use crate::transcript::js;
use crate::types::{MemoryScope, MemoryType, memory_cap};

/// 분류 → 유형 기본 대응. 그 밖은 `project`.
fn type_of_category(category: &str) -> MemoryType {
    match category {
        "role" => MemoryType::User,
        "workflows" | "conventions" | "verification" => MemoryType::Feedback,
        "infra" => MemoryType::Reference,
        _ => MemoryType::Project,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrateResult {
    pub migrated: usize,
    /// 백업 폴더. 옮길 것이 없었으면 `None`.
    pub backup_dir: Option<PathBuf>,
}

struct LegacyFile {
    side: Side,
    path: PathBuf,
    category: String,
    slug: String,
    /// 원본 바이트의 sha256(16진).
    sha256: String,
}

/// JS 정규식 `^`(m 플래그)가 서는 자리: 글 처음과 줄 끝 글자 바로 뒤.
fn line_starts(s: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(
        s.char_indices()
            .filter(|(_, c)| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
            .map(|(i, c)| i + c.len_utf8()),
    )
}

/// `/^## <heading>\s*$/m`이 맞는 첫 자리(바이트).
fn heading_at(s: &str, heading: &str) -> Option<usize> {
    let pat = format!("## {heading}");
    line_starts(s).find(|&p| {
        let Some(rest) = s[p..].strip_prefix(pat.as_str()) else {
            return false;
        };
        for c in rest.chars() {
            if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                return true;
            }
            if !is_js_space(c) {
                return false;
            }
        }
        true
    })
}

fn is_legacy_memory_file(raw: &str) -> bool {
    parse_memory_file(raw).is_none() && heading_at(raw, "Summary").is_some()
}

/// `## <heading>` 줄 다음부터 다음 `## ` 줄 앞까지(본문 `Details`는 끝까지), 앞뒤 공백을 뗀 것.
fn section_of(raw: &str, heading: &str) -> String {
    let lines = split_crlf(raw);
    let want = format!("## {heading}");
    let Some(start) = lines.iter().position(|l| js::trim(l) == want) else {
        return String::new();
    };
    let mut out: Vec<&str> = vec![];
    for l in &lines[start + 1..] {
        if heading != "Details" && l.starts_with("## ") {
            break;
        }
        out.push(l);
    }
    js::trim(&out.join("\n")).to_owned()
}

fn legacy_pinned(raw: &str) -> bool {
    let head = match heading_at(raw, "Details") {
        Some(i) => &raw[..i],
        None => raw,
    };
    split_crlf(&section_of(head, "Tags"))
        .iter()
        .any(|l| js::trim(l) == "- pinned")
}

/// 자리 목록: `profiles/`·`projects/` 아래 `.`으로 시작하지 않는 폴더. 이름순.
fn list_sides(paths: &Paths) -> Vec<Side> {
    let mut sides = vec![];
    for (scope, root) in [
        (MemoryScope::Global, paths.global_dir().join("profiles")),
        (MemoryScope::Project, paths.projects_dir()),
    ] {
        let mut names: Vec<String> = std::fs::read_dir(&root)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| !n.starts_with('.'))
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        sides.extend(
            names
                .into_iter()
                .map(|profile_id| Side { scope, profile_id }),
        );
    }
    sides
}

/// `dir` 아래(하위 폴더 포함)의 `.md` 상대 경로. JS 기본 정렬(UTF-16 단위 순).
fn list_md(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                walk(&e.path(), &rel, out);
            } else if t.is_file() && name.ends_with(".md") {
                out.push(rel);
            }
        }
    }
    let mut out = vec![];
    walk(dir, "", &mut out);
    out.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    out
}

fn find_legacy(paths: &Paths, sides: &[Side]) -> Vec<LegacyFile> {
    let mut found = vec![];
    for side in sides {
        let docs = side.docs_dir(paths);
        for rel in list_md(&docs) {
            let path = docs.join(&rel);
            let bytes = std::fs::read(&path).unwrap_or_default();
            let raw = String::from_utf8_lossy(&bytes);
            if !is_legacy_memory_file(&raw) {
                continue;
            }
            let stem = rel.strip_suffix(".md").unwrap_or(&rel);
            let parts: Vec<&str> = stem.split('/').collect();
            let category = if parts.len() > 1 { parts[0] } else { "general" };
            found.push(LegacyFile {
                side: side.clone(),
                path,
                category: category.to_owned(),
                slug: parts[parts.len() - 1].to_owned(),
                sha256: sha256_hex(&bytes),
            });
        }
    }
    found
}

static NOT_NAME_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\p{Ll}\p{Lo}\p{N}]+").expect("regex"));
static HASH_TAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-([01][0-9a-z]{6})$").expect("regex"));

fn sanitize_name(s: &str) -> String {
    let lower = s.to_lowercase();
    let v = NOT_NAME_CHARS.replace_all(&lower, "-");
    let v = v.trim_matches('-');
    // `-+` → `-`는 위 치환이 이미 한 덩어리로 바꿨으므로 남는 연속 하이픈이 없다.
    if v.is_empty() {
        "memory".to_owned()
    } else {
        v.to_owned()
    }
}

/// JS `s.length > max ? s.slice(0, max).replace(/-+$/, '') : s`.
fn clip(s: &str, max: usize) -> String {
    if js::len16(s) > max {
        js::head16(s, max).trim_end_matches('-').to_owned()
    } else {
        s.to_owned()
    }
}

/// 끝의 `-<해시 7자>`를 뗀 것이 이름이다. 겹치면 해시(없으면 `dup`)를 달고, 그래도 겹치면 `-2`, `-3`….
fn pick_name(slug: &str, taken: &dyn Fn(&str) -> bool) -> String {
    let hash = HASH_TAIL
        .captures(slug)
        .map(|c| c[1].to_owned())
        .unwrap_or_default();
    let stem = if hash.is_empty() {
        slug
    } else {
        &slug[..slug.len() - 8]
    };
    let base = clip(&sanitize_name(stem), memory_cap::NAME);
    if !taken(&base) {
        return base;
    }
    let suffix = if hash.is_empty() {
        "dup"
    } else {
        hash.as_str()
    };
    let with_hash = format!(
        "{}-{suffix}",
        clip(&base, memory_cap::NAME - suffix.len() - 1)
    );
    if !taken(&with_hash) {
        return with_hash;
    }
    (2..)
        .map(|n: usize| {
            format!(
                "{}-{n}",
                clip(&base, memory_cap::NAME - n.to_string().len() - 1)
            )
        })
        .find(|v| !taken(v))
        .expect("끝없는 번호")
}

/// `<root>`를 `<to>`로 그대로 복사한다(심링크는 심링크로).
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let t = e.file_type()?;
        if t.is_dir() {
            copy_tree(&src, &dst)?;
        } else if t.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&src)?, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// 지역 시각 `YYYYMMDD-HHMMSS`(백업 폴더 이름).
pub fn local_stamp(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: localtime_r는 성공하면 넘긴 tm을 채우고 공유 버퍼를 쓰지 않는다.
    let ptr = unsafe { libc::localtime_r(&secs, tm.as_mut_ptr()) };
    if ptr.is_null() {
        let d = time::OffsetDateTime::from(t);
        return stamp_from_parts(
            d.year(),
            d.month() as u8 as i32,
            d.day().into(),
            d.hour().into(),
            d.minute().into(),
            d.second().into(),
        );
    }
    // SAFETY: localtime_r가 null이 아닌 값을 돌려주면 tm이 채워졌다.
    let tm = unsafe { tm.assume_init() };
    stamp_from_parts(
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
    )
}

pub fn stamp_from_parts(y: i32, mo: i32, d: i32, h: i32, mi: i32, s: i32) -> String {
    format!("{y}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

/// 옛 형식 파일이 하나라도 있으면 백업 뒤 모두 옮기고 각 자리의 목차를 다시 만든다. `stamp`는 백업 폴더 이름의 시각.
/// 백업이 끝나지 않으면 아무것도 바꾸지 않는다. 도중에 실패하면 거기서 멈추고 백업과 저널(`JOURNAL`)을 남긴다.
/// 다음 호출은 남은 저널부터 같은 매핑으로 이어 가고(새 백업을 만들지 않는다), 그 뒤 남은 옛 형식 파일을 본다.
pub fn migrate_legacy(paths: &Paths, stamp: &str) -> std::io::Result<MigrateResult> {
    migrate_with(paths, stamp, &|_| false)
}

/// 이전을 끊어 볼 자리(시험). `i`는 옮기는 순서의 번호다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    /// 새 파일을 쓴 직후(옛 파일을 지우기 전).
    AfterWrite(usize),
    /// 옛 파일을 지운 직후.
    AfterRemove(usize),
    /// 빈 폴더 정리·목차 갱신 전.
    BeforeIndex,
    /// 빈 폴더 정리를 마친 뒤(저널을 지우기 전).
    AfterCleanup,
}

fn check(stop: &dyn Fn(Stop) -> bool, at: Stop) -> std::io::Result<()> {
    if stop(at) {
        Err(std::io::Error::other(format!("이전을 끊었다: {at:?}")))
    } else {
        Ok(())
    }
}

/// 이전 저널 파일 이름(백업 폴더 안). 백업을 마친 뒤 옮길 원본→대상 매핑과 정리할 경로를 쓰고, 단계마다 완료를 적는다.
/// 목차 갱신까지 끝나면 지운다. 남아 있으면 그 이전이 끝나지 않은 것이라 다음 기동이 이어 간다.
pub const JOURNAL: &str = "journal.json";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Journal {
    version: u32,
    entries: Vec<JournalEntry>,
    /// 정리할 분류 폴더(`docs/` 바로 아래). 계획 때 옮길 원본 말고는 `.md`가 없던 것만.
    cleanup_dirs: Vec<JournalDir>,
    /// 계획 때 제안 대기열 폴더(`proposals/`)가 있던 자리.
    proposals: Vec<Side>,
    /// 목차를 다시 만들 자리(계획 때의 모든 자리).
    sides: Vec<Side>,
    /// 빈 폴더·제안 폴더 정리를 마쳤다.
    cleanup_done: bool,
}

/// 옮길 파일 하나.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct JournalEntry {
    side: Side,
    /// 원본(`docs/` 아래 상대 경로).
    source: String,
    /// 배정한 이름(대상은 `docs/<name>.md`).
    name: String,
    category: String,
    /// 계획 때 원본 바이트의 sha256. 이것과 같은 원본만 옮기고 지운다.
    source_sha256: String,
    /// 대상을 게시했다.
    published: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct JournalDir {
    side: Side,
    dir: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn save_journal(backup: &Path, journal: &Journal) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(journal).map_err(std::io::Error::other)?;
    atomic_write(&backup.join(JOURNAL), text.as_bytes())
}

fn load_journal(backup: &Path) -> std::io::Result<Journal> {
    let text = std::fs::read_to_string(backup.join(JOURNAL))?;
    serde_json::from_str(&text).map_err(std::io::Error::other)
}

/// `migrate_legacy`와 같고, `stop`이 참을 돌려주는 자리에서 오류로 끊는다(시험).
pub(crate) fn migrate_with(
    paths: &Paths,
    stamp: &str,
    stop: &dyn Fn(Stop) -> bool,
) -> std::io::Result<MigrateResult> {
    // 끊긴 이전부터 이어 간다. 끝나지 못한 저널의 원본은 새 이전에 다시 배정하지 않는다.
    let mut migrated = 0;
    let mut backup_dir = None;
    let mut held: Vec<PathBuf> = vec![];
    for dir in unfinished_journals(paths) {
        let mut journal = load_journal(&dir)?;
        let (moved, done) = run_journal(paths, &dir, &mut journal, stop)?;
        migrated += moved;
        if !done {
            held.extend(
                journal
                    .entries
                    .iter()
                    .map(|e| e.side.docs_dir(paths).join(&e.source)),
            );
        }
        backup_dir = Some(dir);
    }

    let sides = list_sides(paths);
    let legacy: Vec<LegacyFile> = find_legacy(paths, &sides)
        .into_iter()
        .filter(|f| !held.contains(&f.path))
        .collect();
    if legacy.is_empty() {
        return Ok(MigrateResult {
            migrated,
            backup_dir,
        });
    }

    let backup = new_backup_dir(paths, stamp)?;
    for (root, name) in [
        (paths.global_dir().join("profiles"), "profiles"),
        (paths.projects_dir(), "projects"),
    ] {
        if root.is_dir() {
            copy_tree(&root, &backup.join(name))?;
        }
    }
    let mut journal = plan(paths, &sides, &legacy);
    save_journal(&backup, &journal)?;
    migrated += run_journal(paths, &backup, &mut journal, stop)?.0;
    Ok(MigrateResult {
        migrated,
        backup_dir: Some(backup),
    })
}

/// 백업 세대 폴더를 배타 생성한다. 같은 시각의 폴더가 있으면 `-2`, `-3`…을 붙인다.
fn new_backup_dir(paths: &Paths, stamp: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(paths.backups_dir())?;
    for n in 1.. {
        let dir = if n == 1 {
            paths.migrate_backup_dir(stamp)
        } else {
            paths.backups_dir().join(format!("migrate-{stamp}-{n}"))
        };
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!("끝없는 번호")
}

/// 저널이 남은 백업 폴더(`backups/migrate-*/journal.json`). 이름순.
fn unfinished_journals(paths: &Paths) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(paths.backups_dir())
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("migrate-"))
                .map(|e| e.path())
                .filter(|d| d.join(JOURNAL).is_file())
                .collect()
        })
        .unwrap_or_default();
    dirs.sort();
    dirs
}

/// 끝나지 않은 저널이 가리키는 자리를 옮긴다(경로 키 프로젝트 폴더를 origin 키로 옮긴 뒤). 기억 줄 안에서 부른다.
pub(crate) fn retarget_journals(paths: &Paths, from: &Side, to: &Side) -> std::io::Result<()> {
    for dir in unfinished_journals(paths) {
        let mut j = load_journal(&dir)?;
        let before = j.clone();
        let fix = |s: &mut Side| {
            if s == from {
                *s = to.clone();
            }
        };
        j.entries.iter_mut().for_each(|e| fix(&mut e.side));
        j.cleanup_dirs.iter_mut().for_each(|d| fix(&mut d.side));
        j.proposals.iter_mut().for_each(fix);
        j.sides.iter_mut().for_each(fix);
        if j != before {
            save_journal(&dir, &j)?;
        }
    }
    Ok(())
}

/// 이름을 배정하고 정리할 경로를 정한다. 이름은 전역과 각 프로젝트를 통틀어 겹치지 않아야 한다. 전역 이름은 모든 프로젝트와
/// 함께 서므로 전역을 먼저 정하고, 프로젝트 이름은 전역과 그 프로젝트 안에서만 겹침을 본다.
fn plan(paths: &Paths, sides: &[Side], legacy: &[LegacyFile]) -> Journal {
    let mut names: Vec<Vec<String>> = sides
        .iter()
        .map(|side| {
            std::fs::read_dir(side.docs_dir(paths))
                .map(|rd| {
                    rd.flatten()
                        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                        .filter_map(|e| {
                            e.file_name()
                                .to_string_lossy()
                                .strip_suffix(".md")
                                .map(str::to_owned)
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();
    let side_index = |s: &Side| sides.iter().position(|x| x == s).expect("자리");

    let mut ordered: Vec<&LegacyFile> = legacy.iter().collect();
    ordered.sort_by_key(|f| f.side.scope != MemoryScope::Global);
    let mut entries = vec![];
    for f in ordered {
        let own = side_index(&f.side);
        let name = {
            let names = &names;
            let taken = |n: &str| -> bool {
                names.iter().enumerate().any(|(i, set)| {
                    let counts = f.side.scope == MemoryScope::Global
                        || i == own
                        || sides[i].scope == MemoryScope::Global;
                    counts && set.iter().any(|x| x == n)
                })
            };
            pick_name(&f.slug, &taken)
        };
        names[own].push(name.clone());
        entries.push(JournalEntry {
            side: f.side.clone(),
            source: f
                .path
                .strip_prefix(f.side.docs_dir(paths))
                .expect("docs 아래 원본")
                .to_string_lossy()
                .into_owned(),
            name,
            category: f.category.clone(),
            source_sha256: f.sha256.clone(),
            published: false,
        });
    }

    // 정리할 분류 폴더: 옮길 원본 말고는 `.md`가 없는 `docs/` 바로 아래 폴더.
    let mut cleanup_dirs = vec![];
    let mut proposals = vec![];
    for side in sides {
        let docs = side.docs_dir(paths);
        let moving: Vec<&str> = entries
            .iter()
            .filter(|e| &e.side == side)
            .map(|e| e.source.as_str())
            .collect();
        if let Ok(rd) = std::fs::read_dir(&docs) {
            let mut dirs: Vec<String> = rd
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            dirs.sort();
            for dir in dirs {
                let all_moving = list_md(&docs.join(&dir))
                    .iter()
                    .all(|rel| moving.contains(&format!("{dir}/{rel}").as_str()));
                if all_moving {
                    cleanup_dirs.push(JournalDir {
                        side: side.clone(),
                        dir,
                    });
                }
            }
        }
        if std::fs::symlink_metadata(side.dir(paths).join("proposals")).is_ok() {
            proposals.push(side.clone());
        }
    }
    Journal {
        version: 2,
        entries,
        cleanup_dirs,
        proposals,
        sides: sides.to_vec(),
        cleanup_done: false,
    }
}

/// 저널대로 옮긴다. (이번에 끝낸 항목 수, 저널을 다 마쳤는가).
///
/// 항목마다: 원본이 계획 때 지문과 같을 때만 대상을 배타 게시한다. 대상 자리에 이미 파일이 있으면 그것이 같은 원본에서 만든
/// 내용일 때만(앞 실행이 게시하고 기록 전에 끊김) 게시로 본다. 게시한 뒤에는 지문이 같은 원본만 지운다. 원본을 못 읽거나,
/// 원본이 바뀌었거나, 대상 자리를 남이 차지했거나, 게시한 대상이 사라졌으면 그 항목을 건너뛰고 저널을 남긴다(다음 기동에 다시).
/// 모든 항목이 끝나면 저널에 적힌 폴더만 정리하고(한 번만), 목차를 다시 만든 뒤 저널을 지운다.
fn run_journal(
    paths: &Paths,
    backup: &Path,
    journal: &mut Journal,
    stop: &dyn Fn(Stop) -> bool,
) -> std::io::Result<(usize, bool)> {
    let mut moved = 0;
    let mut pending = false;
    for i in 0..journal.entries.len() {
        let e = journal.entries[i].clone();
        let docs = e.side.docs_dir(paths);
        let (source, target) = (docs.join(&e.source), docs.join(format!("{}.md", e.name)));
        if !e.published {
            let Ok(bytes) = std::fs::read(&source) else {
                pending = true;
                continue;
            };
            if sha256_hex(&bytes) != e.source_sha256 {
                pending = true;
                continue;
            }
            let raw = String::from_utf8_lossy(&bytes);
            let content = render_memory_file(&MemoryFields {
                name: e.name.clone(),
                description: js::trim(&collapse_space(&section_of(&raw, "Summary"))).to_owned(),
                memory_type: type_of_category(&e.category),
                pinned: legacy_pinned(&raw),
                body: section_of(&raw, "Details"),
            });
            if !crate::fsutil::exclusive_write(&target, content.as_bytes())?
                && std::fs::read(&target).ok().as_deref() != Some(content.as_bytes())
            {
                pending = true;
                continue;
            }
            check(stop, Stop::AfterWrite(i))?;
            journal.entries[i].published = true;
            save_journal(backup, journal)?;
        }
        match std::fs::read(&source) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                pending = true;
                continue;
            }
            Ok(bytes) => {
                if sha256_hex(&bytes) != e.source_sha256
                    || std::fs::symlink_metadata(&target).is_err()
                {
                    pending = true;
                    continue;
                }
                if source != target {
                    match std::fs::remove_file(&source) {
                        Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
                        _ => {}
                    }
                }
            }
        }
        check(stop, Stop::AfterRemove(i))?;
        moved += 1;
    }
    if pending {
        tracing::warn!(
            "memory: 이전 저널 {}에 옮기지 못한 항목이 있어 남긴다",
            backup.display()
        );
        return Ok((moved, false));
    }
    check(stop, Stop::BeforeIndex)?;

    if !journal.cleanup_done {
        for d in &journal.cleanup_dirs {
            let dir = d.side.docs_dir(paths).join(&d.dir);
            if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) && list_md(&dir).is_empty()
            {
                std::fs::remove_dir_all(&dir)?;
            }
        }
        for side in &journal.proposals {
            match std::fs::remove_dir_all(side.dir(paths).join("proposals")) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        journal.cleanup_done = true;
        save_journal(backup, journal)?;
    }
    check(stop, Stop::AfterCleanup)?;
    for side in &journal.sides {
        store::sync_index(paths, side)?;
    }
    std::fs::remove_file(backup.join(JOURNAL))?;
    Ok((moved, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 해시가 아닌 7자 낱말(`-capture`)을 해시로 보고 잘라 이름이 바뀐다. 겹칠 때 해시·dup·번호 순서가 어긋난다.
    #[test]
    fn pick_name_rules() {
        let none = |_: &str| false;
        assert_eq!(pick_name("session-capture", &none), "session-capture");
        assert_eq!(pick_name("git-flow-1x4akpb", &none), "git-flow");
        let taken = |n: &str| n == "release" || n == "release-0aaaaaa";
        assert_eq!(pick_name("release-0aaaaaa", &taken), "release-2");
        let taken = |n: &str| n == "notes";
        assert_eq!(pick_name("Notes", &taken), "notes-dup");
        assert_eq!(pick_name("!!!", &none), "memory");
        let long = "가".repeat(70);
        assert_eq!(js::len16(&pick_name(&long, &none)), memory_cap::NAME);
    }

    // 잡는 결함: 백업을 만들지 못했는데 옛 파일을 지우거나 바꿔 기억을 잃는다.
    #[test]
    fn no_backup_means_no_change() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(&crate::paths::HomeEnv::isolated(tmp.path()), false);
        let file = Side::global()
            .docs_dir(&paths)
            .join("workflows/keep-0aaaaaa.md");
        let raw = "# t\n\n## Summary\n\na\n\n## Details\n\nb\n";
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, raw).unwrap();
        std::fs::write(paths.backups_dir(), "not a folder").unwrap();
        assert!(migrate_legacy(&paths, "20260102-030405").is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), raw);
        assert!(!Side::global().docs_dir(&paths).join("keep.md").exists());
    }

    const S: &str = "20260102-030405";

    fn legacy(summary: &str) -> String {
        format!("# t\n\n## Summary\n\n{summary}\n\n## Details\n\n{summary} 본문\n")
    }

    /// 전역 자리에 옛 형식 둘(`a`, `b` 순서로 옮긴다)과 제안 폴더를 둔다.
    fn scene() -> (tempfile::TempDir, Paths, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(&crate::paths::HomeEnv::isolated(tmp.path()), false);
        let docs = Side::global().docs_dir(&paths);
        std::fs::create_dir_all(docs.join("workflows")).unwrap();
        std::fs::write(docs.join("workflows/a-0aaaaaa.md"), legacy("a")).unwrap();
        std::fs::write(docs.join("workflows/b-0bbbbbb.md"), legacy("b")).unwrap();
        std::fs::create_dir_all(Side::global().dir(&paths).join("proposals")).unwrap();
        (tmp, paths, docs)
    }

    fn journal_left(paths: &Paths) -> bool {
        !unfinished_journals(paths).is_empty()
    }

    // 잡는 결함(재검토 2-3 첫째): 새 파일을 쓴 직후 끊긴 뒤 사용자가 옛 원본을 고치면, 재개가 대상이 있다는 이유로 고친 원본을 지운다.
    #[test]
    fn resume_keeps_source_edited_after_publish() {
        let (_t, paths, docs) = scene();
        assert!(migrate_with(&paths, S, &|s| s == Stop::AfterWrite(0)).is_err());
        let a = docs.join("workflows/a-0aaaaaa.md");
        let edited = format!("{}사용자가 고친 줄\n", legacy("a"));
        std::fs::write(&a, &edited).unwrap();
        migrate_legacy(&paths, "20990101-000000").unwrap();
        assert_eq!(std::fs::read_to_string(&a).unwrap(), edited);
        assert!(journal_left(&paths), "충돌 항목이 남으면 저널도 남는다");
        assert!(docs.join("b.md").exists(), "다른 항목은 마저 옮긴다");
        assert!(
            !paths.migrate_backup_dir("20990101-000000").exists(),
            "남은 항목을 새 이전으로 다시 배정하지 않는다"
        );
    }

    // 잡는 결함(재검토 2-3 첫째): 게시 전에 끊긴 뒤 사용자가 대상 이름에 파일을 만들면, 재개가 그 파일을 기억으로 보고 원본을 지운다.
    #[test]
    fn resume_does_not_take_over_file_created_at_target() {
        let (_t, paths, docs) = scene();
        assert!(migrate_with(&paths, S, &|s| s == Stop::AfterRemove(0)).is_err());
        std::fs::write(docs.join("b.md"), "사용자 파일\n").unwrap();
        migrate_legacy(&paths, "20990101-000000").unwrap();
        assert_eq!(
            std::fs::read_to_string(docs.join("b.md")).unwrap(),
            "사용자 파일\n"
        );
        assert!(docs.join("workflows/b-0bbbbbb.md").exists());
        assert!(journal_left(&paths));
    }

    // 잡는 결함(재검토 2-3 첫째): 재개 중 원본을 읽지 못하면 그 항목을 건너뛰고 저널을 지워, 다시 이어 갈 길이 없어진다.
    #[test]
    fn unreadable_source_keeps_journal_until_readable() {
        use std::os::unix::fs::PermissionsExt;
        let (_t, paths, docs) = scene();
        assert!(migrate_with(&paths, S, &|s| s == Stop::AfterRemove(0)).is_err());
        let b = docs.join("workflows/b-0bbbbbb.md");
        std::fs::set_permissions(&b, std::fs::Permissions::from_mode(0o000)).unwrap();
        let r = migrate_legacy(&paths, "20990101-000000");
        std::fs::set_permissions(&b, std::fs::Permissions::from_mode(0o644)).unwrap();
        r.unwrap();
        assert!(journal_left(&paths));
        assert!(b.exists());
        migrate_legacy(&paths, "20990101-000001").unwrap();
        assert!(!journal_left(&paths));
        assert!(!b.exists() && docs.join("b.md").exists());
    }

    // 잡는 결함(재검토 2-3 둘째): 같은 시각으로 다시 돌리면 기존 백업 폴더를 다시 써서 옛 백업 파일을 덮는다.
    #[test]
    fn same_stamp_makes_new_backup_generation() {
        let (_t, paths, _docs) = scene();
        let old = paths
            .migrate_backup_dir(S)
            .join("profiles/default/docs/workflows/a-0aaaaaa.md");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "예전 백업\n").unwrap();
        let r = migrate_legacy(&paths, S).unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "예전 백업\n");
        assert_eq!(
            r.backup_dir,
            Some(paths.backups_dir().join(format!("migrate-{S}-2")))
        );
    }

    // 잡는 결함(재검토 2-3 둘째): 정리를 마친 뒤 저널을 지우기 전에 끊기면, 재개가 정리를 다시 해 사용자가 그사이 되살린 폴더를 지운다.
    #[test]
    fn resume_does_not_repeat_finished_cleanup() {
        let (_t, paths, docs) = scene();
        assert!(migrate_with(&paths, S, &|s| s == Stop::AfterCleanup).is_err());
        let proposals = Side::global().dir(&paths).join("proposals/keep.json");
        std::fs::create_dir_all(proposals.parent().unwrap()).unwrap();
        std::fs::write(&proposals, "{}").unwrap();
        std::fs::create_dir_all(docs.join("restored")).unwrap();
        std::fs::write(docs.join("restored/note.txt"), "x").unwrap();
        migrate_legacy(&paths, "20990101-000000").unwrap();
        assert!(proposals.exists());
        assert!(docs.join("restored/note.txt").exists());
        assert!(!journal_left(&paths));
    }
}
