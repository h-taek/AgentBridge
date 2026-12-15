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
            let raw = std::fs::read(&path)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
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
}

fn check(stop: &dyn Fn(Stop) -> bool, at: Stop) -> std::io::Result<()> {
    if stop(at) {
        Err(std::io::Error::other(format!("이전을 끊었다: {at:?}")))
    } else {
        Ok(())
    }
}

/// 이전 저널 파일 이름(백업 폴더 안). 백업을 마친 뒤 옮길 원본→대상 매핑을 쓰고, 빈 폴더 정리·목차 갱신까지 끝나면 지운다.
/// 남아 있으면 그 이전이 끝나지 않은 것이라 다음 기동이 이어 간다.
pub const JOURNAL: &str = "journal.json";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Journal {
    version: u32,
    entries: Vec<JournalEntry>,
}

/// 옮길 파일 하나: 자리, 원본(`docs/` 아래 상대 경로), 배정한 이름, 분류.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct JournalEntry {
    scope: MemoryScope,
    profile_id: String,
    source: String,
    name: String,
    category: String,
}

impl JournalEntry {
    fn side(&self) -> Side {
        Side {
            scope: self.scope,
            profile_id: self.profile_id.clone(),
        }
    }
}

/// `migrate_legacy`와 같고, `stop`이 참을 돌려주는 자리에서 오류로 끊는다(시험).
pub(crate) fn migrate_with(
    paths: &Paths,
    stamp: &str,
    stop: &dyn Fn(Stop) -> bool,
) -> std::io::Result<MigrateResult> {
    // 끊긴 이전부터 이어 간다.
    let mut migrated = 0;
    let mut backup_dir = None;
    for dir in unfinished_journals(paths) {
        let text = std::fs::read_to_string(dir.join(JOURNAL))?;
        let journal: Journal = serde_json::from_str(&text).map_err(std::io::Error::other)?;
        migrated += run_journal(paths, &dir, &journal, stop)?;
        backup_dir = Some(dir);
    }

    let sides = list_sides(paths);
    let legacy = find_legacy(paths, &sides);
    if legacy.is_empty() {
        return Ok(MigrateResult {
            migrated,
            backup_dir,
        });
    }

    let backup = paths.migrate_backup_dir(stamp);
    std::fs::create_dir_all(&backup)?;
    for (root, name) in [
        (paths.global_dir().join("profiles"), "profiles"),
        (paths.projects_dir(), "projects"),
    ] {
        if root.is_dir() {
            copy_tree(&root, &backup.join(name))?;
        }
    }
    let journal = Journal {
        version: 1,
        entries: plan(paths, &sides, &legacy),
    };
    atomic_write(
        &backup.join(JOURNAL),
        serde_json::to_string_pretty(&journal)
            .map_err(std::io::Error::other)?
            .as_bytes(),
    )?;
    migrated += run_journal(paths, &backup, &journal, stop)?;
    Ok(MigrateResult {
        migrated,
        backup_dir: Some(backup),
    })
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

/// 이름을 배정한다. 이름은 전역과 각 프로젝트를 통틀어 겹치지 않아야 한다. 전역 이름은 모든 프로젝트와 함께 서므로 전역을
/// 먼저 정하고, 프로젝트 이름은 전역과 그 프로젝트 안에서만 겹침을 본다.
fn plan(paths: &Paths, sides: &[Side], legacy: &[LegacyFile]) -> Vec<JournalEntry> {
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
        let docs = f.side.docs_dir(paths);
        entries.push(JournalEntry {
            scope: f.side.scope,
            profile_id: f.side.profile_id.clone(),
            source: f
                .path
                .strip_prefix(&docs)
                .expect("docs 아래 원본")
                .to_string_lossy()
                .into_owned(),
            name,
            category: f.category.clone(),
        });
    }
    entries
}

/// 저널대로 옮긴다. 대상이 이미 있으면 그 원본은 쓴 것으로 보고 다시 쓰지 않는다(이름도 다시 배정하지 않는다).
/// 끝나면 빈 분류 폴더·제안 폴더를 지우고 모든 자리의 목차를 다시 만든 뒤 저널을 지운다. 옮긴 수.
fn run_journal(
    paths: &Paths,
    backup: &Path,
    journal: &Journal,
    stop: &dyn Fn(Stop) -> bool,
) -> std::io::Result<usize> {
    let mut moved = 0;
    for (i, e) in journal.entries.iter().enumerate() {
        let docs = e.side().docs_dir(paths);
        let (source, target) = (docs.join(&e.source), docs.join(format!("{}.md", e.name)));
        let source_raw = std::fs::read(&source)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        if std::fs::symlink_metadata(&target).is_err() {
            let Some(raw) = &source_raw else { continue };
            let content = render_memory_file(&MemoryFields {
                name: e.name.clone(),
                description: js::trim(&collapse_space(&section_of(raw, "Summary"))).to_owned(),
                memory_type: type_of_category(&e.category),
                pinned: legacy_pinned(raw),
                body: section_of(raw, "Details"),
            });
            atomic_write(&target, content.as_bytes())?;
        }
        check(stop, Stop::AfterWrite(i))?;
        if source != target {
            match std::fs::remove_file(&source) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
        check(stop, Stop::AfterRemove(i))?;
        moved += 1;
    }
    check(stop, Stop::BeforeIndex)?;

    for side in list_sides(paths) {
        let docs = side.docs_dir(paths);
        if let Ok(rd) = std::fs::read_dir(&docs) {
            for e in rd.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir()) && list_md(&e.path()).is_empty() {
                    std::fs::remove_dir_all(e.path())?;
                }
            }
        }
        match std::fs::remove_dir_all(side.dir(paths).join("proposals")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        store::sync_index(paths, &side)?;
    }
    std::fs::remove_file(backup.join(JOURNAL))?;
    Ok(moved)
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
}
