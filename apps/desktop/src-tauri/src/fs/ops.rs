//! 파일 동작. 허용 판정(access.rs)을 마친 경로만 받는다.

use std::ffi::OsStr;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use ergane_platform::path::name_error;
use serde::Serialize;
use serde_json::json;

use crate::error::{AppError, AppResult, CONFLICT, INVALID, IO};
use crate::platform::fs::{
    can_write, copy_metadata, has_memory, open_here, rename_exclusive, same_entry,
};

use super::access::is_excluded_name;
use super::pieces::{Digest, Reading, Saving};

/// 이보다 큰 파일은 확인 없이는 내용을 싣지 않는다(편집기의 큰 파일 확인, spec/02 6.3절).
pub const MAX_READ_BYTES: u64 = 500 * 1024 * 1024;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    /// 링크면 따라간 결과가 폴더인지.
    pub is_dir: bool,
    pub is_symlink: bool,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadResult {
    /// `reading`이 있으면 첫 조각이다.
    pub content: Option<String>,
    /// 내용을 끝까지 읽지 않았으면 크기 · 고친 시각으로 지은 것이다(조각이 더 있으면 마지막 조각이 내용의 버전을 준다).
    pub version: String,
    pub binary: bool,
    pub too_large: bool,
    /// 파일 크기(바이트).
    pub size: u64,
    /// 화면이 아는 버전 그대로다. 내용을 싣지 않는다.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchanged: bool,
    /// 남은 조각을 읽을 파일.
    #[serde(skip)]
    pub reading: Option<Reading>,
}

/// 내용의 버전. 내용이 같으면 같다 — 자기 저장의 감시 메아리나 내용이 그대로인 변경은 바뀐 것으로 보지 않는다.
pub fn version_of(bytes: &[u8]) -> String {
    let mut digest = Digest::default();
    digest.add(bytes);
    digest.version()
}

/// 고친 시각(1970년부터).
fn modified(meta: &std::fs::Metadata) -> Duration {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default()
}

/// 내용을 다 읽지 않은 파일은 크기·고친 시각으로 버전을 짓는다.
fn large_version(meta: &std::fs::Metadata) -> String {
    let at = modified(meta);
    format!(
        "L{:x}-{:x}.{:x}",
        meta.len(),
        at.as_secs(),
        at.subsec_nanos()
    )
}

/// 폴더 목록(빼는 이름 제외). `dir`은 화면이 준 경로이고, 항목 경로도 그 아래로 짓는다.
pub fn list(dir: &Path) -> AppResult<Vec<Entry>> {
    let mut out = Vec::new();
    for item in std::fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name();
        if is_excluded_name(&name) {
            continue;
        }
        let path = crate::platform::fs::join(dir, &name);
        // 항목 종류는 폴더 읽기가 함께 준다(항목마다 stat하지 않는다). 링크만 따라가 폴더인지 본다(끊긴 링크는 파일로 보인다).
        let kind = item.file_type().ok();
        let is_symlink = kind.is_some_and(|t| t.is_symlink());
        let is_dir = if is_symlink {
            std::fs::metadata(&path).is_ok_and(|m| m.is_dir())
        } else {
            kind.is_some_and(|t| t.is_dir())
        };
        out.push(Entry {
            name: name.to_string_lossy().into_owned(),
            path,
            is_dir,
            is_symlink,
        });
    }
    Ok(out)
}

fn not_a_file(path: &Path) -> AppError {
    AppError::invalid(format!("파일이 아니다: {}", path.display()))
        .with_text("fs.not-file", [("path", path.display().to_string())])
}

/// 이진 파일인지 볼 앞부분의 크기. git과 같다.
const HEAD_BYTES: u64 = 8000;

/// `path`는 판정이 푼 실제 자리라 마지막 이름의 링크는 따라가지 않는다(설정 파일 자리의 링크). FIFO를 열어도 기다리지 않게 막지 않고
/// 연다(종류는 연 핸들에서 본다).
fn open_file(path: &Path) -> AppResult<(std::fs::File, std::fs::Metadata)> {
    let file = open_here(std::fs::OpenOptions::new().read(true), path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(not_a_file(path));
    }
    Ok((file, meta))
}

/// `force`면 큰 파일 확인 기준을 넘어도 내용을 싣는다(사용자가 큰 파일 열기를 확인했다). 앞부분에 NUL이 있으면 크기와 상관없이
/// 나머지를 읽지 않고 이진 파일로 답한다. 파일이 `known` 버전 그대로면 내용을 싣지 않는다.
pub fn read(path: &Path, force: bool, known: Option<&str>) -> AppResult<ReadResult> {
    if let Some(known) = known
        && disk_version(path, Some(known))?.as_deref() == Some(known)
    {
        return Ok(ReadResult {
            version: known.to_owned(),
            unchanged: true,
            ..ReadResult::default()
        });
    }
    let (mut file, meta) = open_file(path)?;
    let mut head = Vec::new();
    (&mut file).take(HEAD_BYTES).read_to_end(&mut head)?;
    let result = ReadResult {
        size: meta.len(),
        ..ReadResult::default()
    };
    if head.contains(&0) {
        return Ok(ReadResult {
            version: large_version(&meta),
            binary: true,
            ..result
        });
    }
    if meta.len() > MAX_READ_BYTES && !force {
        return Ok(ReadResult {
            version: large_version(&meta),
            too_large: true,
            ..result
        });
    }
    let mut reading = Reading::new(file, head, meta.len());
    let piece = reading.next()?;
    let binary = piece.text.is_none();
    Ok(ReadResult {
        reading: (piece.version.is_none() && !binary).then_some(reading),
        version: piece.version.unwrap_or_else(|| large_version(&meta)),
        content: piece.text,
        binary,
        ..result
    })
}

/// 디스크에 있는 지금 버전. 파일이 없으면 `None`. `like`가 내용을 읽지 않고 지은 버전이면 그 방식으로 짓는다.
fn disk_version(path: &Path, like: Option<&str>) -> AppResult<Option<String>> {
    let version = open_file(path).and_then(|(mut file, meta)| match like {
        Some(v) if v.starts_with('L') => Ok(large_version(&meta)),
        _ => Ok(Digest::of_file(&mut file)?),
    });
    match version {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind == crate::error::NOT_FOUND => Ok(None),
        Err(e) => Err(e),
    }
}

/// 이 기기가 `size` 바이트의 글을 화면에 올릴 수 있는가. 여는 동안 글 크기의 `COST`배까지 메모리를 쓴다(research 15).
pub fn fits(size: u64) -> bool {
    const COST: u64 = 5;
    has_memory(size.saturating_mul(COST))
}

fn conflict(path: &Path, disk: Option<String>) -> AppError {
    AppError::new(
        CONFLICT,
        format!("마지막으로 읽은 뒤 파일이 바뀌었다: {}", path.display()),
    )
    .with_text("fs.changed", [("path", path.display().to_string())])
    .with_data(json!({ "diskVersion": disk }))
}

/// 저장 임시 파일 이름: 이 앞붙이 + 16자리 16진수. 원본 이름을 붙이지 않아 길이가 일정하다. 이 저장이 만든 임시 파일만
/// (실패했을 때) 지운다 — 이름이 비슷한 다른 파일은 남의 것일 수 있으므로 건드리지 않는다.
const TEMP_PREFIX: &str = ".abtmp-";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_name(dir: &Path) -> PathBuf {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(TEMP_SEQ.fetch_add(1, Ordering::Relaxed));
    h.write_u32(std::process::id());
    dir.join(format!("{TEMP_PREFIX}{:016x}", h.finish()))
}

/// 같은 폴더에 임시 파일을 새로 만든다. 이름이 겹치면 다른 이름으로 다시 한다(남의 파일은 열지도 지우지도 않는다).
fn create_temp(dir: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    let mut last = None;
    for _ in 0..8 {
        let temp = temp_name(dir);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
        {
            Ok(file) => return Ok((temp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::ErrorKind::AlreadyExists.into()))
}

/// 내용을 읽지 못하는 항목(폴더 등)의 버전.
fn stat_version(path: &Path, meta: &std::fs::Metadata) -> String {
    let at = modified(meta);
    format!(
        "S{:x}-{:x}.{:x}-{:x}",
        meta.len(),
        at.as_secs(),
        at.subsec_nanos(),
        ergane_platform::fs::stat(path).map_or(0, |s| s.id.file)
    )
}

/// 원래 파일(같은 inode)에 덮어쓴다. 소유자·ACL·확장 속성·하드 링크가 그대로 남지만 쓰다 멈추면 반쯤 쓴 내용이 남는다.
fn write_in_place(path: &Path, content: &Content) -> AppResult<()> {
    let mut file = open_here(std::fs::OpenOptions::new().write(true), path)?;
    if !file.metadata()?.is_file() {
        return Err(not_a_file(path));
    }
    file.set_len(0)?;
    content.write_to(&mut file)?;
    file.sync_all()?;
    Ok(())
}

/// 저장할 내용.
pub enum Content<'a> {
    Text(&'a str),
    /// 조각으로 받아 임시 폴더에 쌓은 것.
    Received(&'a Saving),
}

impl Content<'_> {
    fn write_to(&self, file: &mut std::fs::File) -> std::io::Result<()> {
        match self {
            Self::Text(text) => file.write_all(text.as_bytes()),
            Self::Received(saving) => saving.copy_to(file),
        }
    }

    fn version(&self) -> String {
        match self {
            Self::Text(text) => version_of(text.as_bytes()),
            Self::Received(saving) => saving.version(),
        }
    }
}

/// 저장. `path`는 링크를 푼 실제 자리다. `expected`가 있으면 디스크 버전이 같을 때만, 없으면 그 자리에 아무것도 없을 때만
/// 쓴다(어긋나면 `conflict { diskVersion }`, 덮어쓰지 않는다 — 내용을 못 읽는 항목은 stat으로 지은 버전). 쓰기 권한이 없는
/// 파일은 거절한다. 같은 폴더의 임시 파일에 원본의 소유자·권한·ACL·확장 속성을 옮기고 전부 쓴 뒤 fsync하고 바꿔 넣는다 — 쓰다
/// 멈춰도 반쯤 쓴 파일이 남지 않는다. 하드 링크는 끊어진다(VS Code 원자 저장과 같다). 소유자·ACL·확장 속성을 옮길 수 없으면
/// 원래 파일에 제자리로 쓴다. 저장 대상 자체는 어떤 경우에도 지우지 않는다.
pub fn write(path: &Path, content: &Content, expected: Option<&str>) -> AppResult<String> {
    let existing = match std::fs::symlink_metadata(path) {
        Ok(m) => Some(m),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    match (expected, &existing) {
        (None, Some(meta)) => {
            let disk = disk_version(path, None).ok().flatten();
            return Err(conflict(
                path,
                Some(disk.unwrap_or_else(|| stat_version(path, meta))),
            ));
        }
        (None, None) => {}
        (Some(expected), _) => {
            let disk = disk_version(path, Some(expected))?;
            if disk.as_deref() != Some(expected) {
                return Err(conflict(path, disk));
            }
        }
    }
    let Some(dir) = path.parent() else {
        return Err(not_a_file(path));
    };
    if let Some(meta) = &existing {
        if !meta.is_file() {
            return Err(not_a_file(path));
        }
        if !can_write(path, meta) {
            return Err(AppError::new(
                IO,
                format!("쓰기 권한이 없는 파일이다: {}", path.display()),
            )
            .with_text("fs.no-permission", [("path", path.display().to_string())]));
        }
    }
    // 새 파일이면 폴더의 기본 권한으로 만들어야 하므로 복제하지 않는다.
    let cloned = match content {
        Content::Received(saving) if existing.is_some() => {
            let temp = temp_name(dir);
            saving.clone_to(&temp).map(|file| (temp, file))
        }
        _ => None,
    };
    let filled = cloned.is_some();
    let (temp, file) = match cloned {
        Some(pair) => pair,
        None => create_temp(dir)?,
    };
    let mut in_place = false;
    let mut put = |mut file: std::fs::File| -> AppResult<()> {
        if let Some(meta) = &existing
            && !copy_metadata(path, meta, &file)?
        {
            in_place = true;
            return Ok(());
        }
        if !filled {
            content.write_to(&mut file)?;
        }
        file.sync_all()?;
        // 우리가 연 손잡이가 바꾸기를 막지 않게 먼저 닫는다.
        drop(file);
        if expected.is_some() {
            ergane_platform::fs::replace(&temp, path)?;
            return Ok(());
        }
        match rename_exclusive(&temp, path) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let disk = disk_version(path, None).ok().flatten();
                let meta = std::fs::symlink_metadata(path)?;
                Err(conflict(
                    path,
                    Some(disk.unwrap_or_else(|| stat_version(path, &meta))),
                ))
            }
            r => Ok(r?),
        }
    };
    let result = put(file);
    if result.is_err() || in_place {
        // 이 저장이 만든 임시 파일만 지운다.
        let _ = std::fs::remove_file(&temp);
    }
    result?;
    if in_place {
        write_in_place(path, content)?;
    }
    Ok(content.version())
}

fn exists_error(path: &Path) -> AppError {
    AppError::new(INVALID, format!("이미 있다: {}", path.display()))
        .with_text("fs.exists", [("path", path.display().to_string())])
        .with_data(json!({ "reason": "exists" }))
}

/// 이 운영체제가 받지 않는 이름이 들어 있으면 거절한다. Windows는 끝의 점이나 공백을 말없이 떼고 다른 이름으로 만든다.
fn check_names(path: &Path) -> AppResult<()> {
    for part in path.components() {
        if let Component::Normal(name) = part
            && let name = name.to_string_lossy().into_owned()
            && let Some(why) = name_error(&name)
        {
            let message = format!("쓸 수 없는 이름이다({why:?}): {name}");
            return Err(AppError::invalid(message).with_text("fs.bad-name", [("name", name)]));
        }
    }
    Ok(())
}

/// 만든다. 이미 있으면 거절한다. 이름에 든 중간 폴더는 함께 만든다(VS Code 새 파일의 `a/b.txt`).
pub fn create(path: &Path, is_dir: bool) -> AppResult<()> {
    check_names(path)?;
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(exists_error(path));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if is_dir {
        std::fs::create_dir(path)?;
    } else {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    exists_error(path)
                } else {
                    e.into()
                }
            })?;
    }
    Ok(())
}

/// 대소문자만 바꾸는 이름 바꾸기인지: 이름이 대소문자만 다르고, 같은 폴더의 같은 항목으로 보이며, 받을 이름이 폴더에 따로
/// 적힌 항목이 아니어야 한다(대소문자를 가리는 볼륨에서 a·A가 같은 파일의 하드 링크면 둘은 별개 항목이다).
pub(super) fn is_case_change(from: &OsStr, to: &OsStr, same_entry: bool, to_listed: bool) -> bool {
    from != to
        && from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase()
        && same_entry
        && !to_listed
}

fn case_change(from: &Path, to: &Path) -> bool {
    let (Some(a), Some(b)) = (from.file_name(), to.file_name()) else {
        return false;
    };
    let same_entry = from.parent() == to.parent() && same_entry(from, to);
    if !is_case_change(a, b, same_entry, false) {
        return false;
    }
    let listed = to.parent().is_some_and(|dir| {
        std::fs::read_dir(dir).is_ok_and(|items| items.flatten().any(|i| i.file_name() == b))
    });
    is_case_change(a, b, same_entry, listed)
}

/// 이름을 바꾼다. 받을 이름이 이미 있으면 거절한다(확인과 바꾸기를 한 번에 — 그 사이 생긴 파일도 덮지 않는다). 같은 폴더에서
/// 대소문자만 바꾸는 것은 된다.
pub fn rename(from: &Path, to: &Path) -> AppResult<()> {
    check_names(to)?;
    std::fs::symlink_metadata(from)?;
    if case_change(from, to) {
        std::fs::rename(from, to)?;
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    rename_exclusive(from, to).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            exists_error(to)
        } else {
            e.into()
        }
    })
}

/// 항목 하나를 `to`로 복사한다. 폴더는 안까지, 링크는 링크 그대로 복사한다.
fn copy_entry(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        ergane_platform::fs::copy_link(from, to)
    } else if meta.is_dir() {
        std::fs::create_dir(to)?;
        std::fs::set_permissions(to, meta.permissions())?;
        for item in std::fs::read_dir(from)? {
            let item = item?;
            copy_entry(&item.path(), &to.join(item.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// `dir`에 놓을 것과 받을 자리. 원래 자리(`dir`)에 다시 놓은 항목은 건너뛰고, 폴더를 자기 안으로는 놓지 않는다(`invalid`). 같은
/// 이름이 있으면 `replace`가 아닐 때 `invalid`(`data.reason: 'exists'`, `data.names`)로 거절한다. 놓을 것끼리 이름이 같으면
/// 하나가 다른 하나를 덮으므로 늘 거절한다.
fn plan_into(sources: &[PathBuf], dir: &Path, replace: bool) -> AppResult<Vec<(PathBuf, PathBuf)>> {
    if !std::fs::metadata(dir)?.is_dir() {
        return Err(
            AppError::new(INVALID, format!("폴더가 아니다: {}", dir.display()))
                .with_text("fs.not-folder", [("path", dir.display().to_string())]),
        );
    }
    let mut plan: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut taken = Vec::new();
    for from in sources {
        std::fs::symlink_metadata(from)?;
        let Some(name) = from.file_name() else {
            return Err(AppError::new(
                INVALID,
                format!("이름이 없다: {}", from.display()),
            ));
        };
        if from.parent() == Some(dir) {
            continue;
        }
        if dir.starts_with(from) {
            return Err(AppError::new(
                INVALID,
                format!("폴더를 자기 안에 넣을 수 없다: {}", from.display()),
            )
            .with_text("fs.inside-itself", [("path", from.display().to_string())])
            .with_data(json!({ "reason": "inside" })));
        }
        let to = dir.join(name);
        // 받을 자리의 폴더가 놓을 것을 품고 있으면(`a/x/x`를 `a`에) 바꾸면서 놓을 것까지 치운다.
        if from.starts_with(&to) {
            return Err(AppError::new(
                INVALID,
                format!("같은 이름의 폴더 안에 있는 항목이다: {}", from.display()),
            )
            .with_text("fs.inside-itself", [("path", from.display().to_string())])
            .with_data(json!({ "reason": "inside" })));
        }
        // macOS의 기본 볼륨은 대소문자를 가리지 않는다.
        let same =
            |p: &Path| p.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
        if plan.iter().any(|(_, p)| same(p)) {
            return Err(AppError::new(
                INVALID,
                format!("이름이 같은 항목이 둘 이상이다: {}", name.to_string_lossy()),
            )
            .with_text(
                "fs.duplicate",
                [("name", name.to_string_lossy().into_owned())],
            )
            .with_data(json!({ "reason": "duplicate" })));
        }
        if std::fs::symlink_metadata(&to).is_ok() {
            taken.push(name.to_string_lossy().into_owned());
        }
        plan.push((from.clone(), to));
    }
    if !taken.is_empty() && !replace {
        return Err(AppError::new(
            INVALID,
            format!("이미 같은 이름이 있다: {}", taken.join(", ")),
        )
        .with_text("fs.exists", [("path", taken.join(", "))])
        .with_data(json!({ "reason": "exists", "names": taken })));
    }
    Ok(plan)
}

/// 항목들을 폴더 `dir`로 복사한다(파일 트리에 놓기, spec/02 6.3절). `replace`면 있던 것을 휴지통으로 옮긴 뒤 복사한다. 거절할
/// 것이 있으면 아무것도 복사하지 않는다(plan_into). 복사한 경로를 돌려준다.
pub fn copy_into(sources: &[PathBuf], dir: &Path, replace: bool) -> AppResult<Vec<PathBuf>> {
    let mut done = Vec::new();
    for (from, to) in plan_into(sources, dir, replace)? {
        if std::fs::symlink_metadata(&to).is_ok() {
            trash(&to)?;
        }
        copy_entry(&from, &to)?;
        done.push(to);
    }
    Ok(done)
}

/// 항목 하나를 옮긴다. 받을 자리에 있던 것은 휴지통으로 간다. 볼륨이 다르면 복사를 마친 뒤 원본을 휴지통에 넣는다.
fn move_entry(from: &Path, to: &Path) -> AppResult<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        trash(to)?;
    }
    match rename_exclusive(from, to) {
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            copy_entry(from, to)?;
            trash(from)
        }
        r => Ok(r?),
    }
}

/// 항목들을 폴더 `dir`로 옮긴다(spec/02 6.3절). 거절할 것이 있으면 아무것도 옮기지 않는다(plan_into). 옮긴 원래 경로들과, 도중에
/// 멈췄으면 그 오류를 돌려준다.
pub fn move_into(
    sources: &[PathBuf],
    dir: &Path,
    replace: bool,
) -> AppResult<(Vec<PathBuf>, Option<AppError>)> {
    let mut done = Vec::new();
    for (from, to) in plan_into(sources, dir, replace)? {
        if let Err(e) = move_entry(&from, &to) {
            return Ok((done, Some(e)));
        }
        done.push(from);
    }
    Ok((done, None))
}

/// 휴지통으로 옮긴다. Finder 자동화(승인 창)가 아니라 NSFileManager로 옮기고, 실패하면 지우지 않고 오류로 돌려준다.
pub fn trash(path: &Path) -> AppResult<()> {
    std::fs::symlink_metadata(path)?;
    ergane_platform::fs::trash(path).map_err(|e| AppError::external(IO, e.to_string()))
}

/// 운영체제의 파일 탐색기에서 항목을 골라 보인다.
pub fn reveal(path: &Path) -> AppResult<()> {
    std::fs::symlink_metadata(path)?;
    crate::platform::open::reveal(path).map_err(|e| AppError::external(IO, e.to_string()))
}
