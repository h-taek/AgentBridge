//! 세션의 첨부(spec/02 6.5절, spec/03 `attachments`): 화면에 붙인 파일 저장(`attachment.save`), 디스크 파일 복사
//! (`attachment.import`), 목록(`attachment.list`) · 휴지통으로 삭제(`attachment.delete`)와 30일 지난 것 삭제.
//!
//! 자리는 `attachments/<세션 id>/<이름>`이다. 그 폴더에 같은 이름이 있으면 확장자 앞에 `-1`, `-2` …를 붙인 처음 비는 이름이다.
//! 조각 전송 중인 파일만 `attachments/.upload-<id>`에 둔다.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use base64::Engine;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

use crate::core::Core;
use crate::error::CoreError;
use crate::fsutil::{atomic_write, iso_from, now_iso};
use crate::protocol::{
    AttachmentFile, AttachmentListResult, AttachmentUpload, Empty, Event, PathResult, methods,
};
use crate::registry::Registry;
use crate::workspace_id::{is_js_space, is_safe_segment, utf16_prefix};

/// 첨부 폴더의 이름 정하기 · 옮기기 · 정리를 한 번에 하나씩 돌린다(같은 이름을 둘이 잡거나, 정리가 막 놓은 파일을 지우지 않게).
static ATTACHMENT_FILES: std::sync::Mutex<()> = std::sync::Mutex::new(());

const TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// 구버전이 사용자 프로젝트 안에 만들던 폴더 이름. 이제 만들지 않고 정리만 한다.
const LEGACY_DIR_NAME: &str = crate::legacy::names::DOT_ROOT;

pub fn register(r: &mut Registry) {
    r.handle::<methods::AttachmentSave, _, _>(|ctx, p| async move {
        let dir = session_folder(&ctx.core, &p.workspace_id, &p.session_id)?;
        let done = p.upload.as_ref().is_none_or(|u| u.last);
        let path =
            save_attachment(&ctx.core, &dir, &p.name, &p.data_base64, p.upload.as_ref()).await?;
        if done {
            changed(&ctx.core);
        }
        Ok(PathResult {
            path: path.to_string_lossy().into_owned(),
        })
    });

    r.handle::<methods::AttachmentImport, _, _>(|ctx, p| async move {
        let dir = session_folder(&ctx.core, &p.workspace_id, &p.session_id)?;
        let path = import_attachment(&dir, Path::new(&p.path)).await?;
        changed(&ctx.core);
        Ok(PathResult {
            path: path.to_string_lossy().into_owned(),
        })
    });

    r.handle::<methods::AttachmentList, _, _>(|ctx, _p| async move {
        list_attachments(&ctx.core).await
    });

    r.handle::<methods::AttachmentDelete, _, _>(|ctx, p| async move {
        delete_attachment(&ctx.core, Path::new(&p.path)).await?;
        changed(&ctx.core);
        Ok(Empty {})
    });

    r.on_startup(|core: Core| async move {
        if core.readonly_reason().is_none() {
            cleanup_stale_logged(&core).await;
        }
        Ok(())
    });
}

/// 워크스페이스 폴더를 화면이 열 때마다(`host.workspaces.set`): 오래된 첨부를 지우고 구버전 흔적을 걷는다.
pub async fn on_workspace_opened(core: &Core, folder: &Path) {
    cleanup_stale_logged(core).await;
    let folder = folder.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || cleanup_legacy_project_folder(&folder)).await;
}

/// 붙은 화면 모두에 `attachments.changed`를 보낸다(라이브러리 화면은 모든 워크스페이스의 첨부를 보인다).
pub fn changed(core: &Core) {
    core.emit_all(Event::AttachmentsChanged);
}

/// 세션을 지울 때(spec/03 7.6절 7단계) 그 세션의 첨부 폴더를 지운다. 없으면 그대로 끝.
pub fn remove_session_folder(attachments_dir: &Path, sid: &str) -> std::io::Result<()> {
    if !is_safe_segment(sid) {
        return Ok(());
    }
    match std::fs::remove_dir_all(attachments_dir.join(sid)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

async fn cleanup_stale_logged(core: &Core) {
    let dir = core.paths().attachments_dir();
    let Ok(touched) =
        tokio::task::spawn_blocking(move || cleanup_stale_attachments(&dir, SystemTime::now()))
            .await
    else {
        return;
    };
    if !touched.is_empty() {
        tracing::info!(
            "attachment cleanup: removed stale files (>30d) in {} sessions",
            touched.len()
        );
        changed(core);
    }
}

/// 파일 이름을 한 조각으로 못박는다: 경로 구분자·제어문자를 걷고, 앞뒤 점·하이픈·공백을 떼며, 확장자는 따로 보존한다.
pub fn sanitize_attachment_name(raw: &str) -> String {
    // Node `basename`: 끝 슬래시를 무시하고 마지막 조각.
    let base_raw = raw.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let name: String = base_raw
        .chars()
        .filter(|c| !matches!(*c as u32, 0..=0x1F | 0x7F))
        .collect();
    let dot = name.rfind('.');
    let ext_split = dot.filter(|&d| d > 0 && d < name.len() - 1);
    let ext: String = match ext_split {
        Some(d) => utf16_prefix(&name[d + 1..], 16),
        None => String::new(),
    };
    let stem = match ext_split {
        Some(d) => &name[..d],
        None => &name[..],
    };
    // 공백 덩어리 → 한 칸.
    let mut spaced = String::new();
    let mut prev = false;
    for c in stem.chars() {
        if is_js_space(c) {
            if !prev {
                spaced.push(' ');
            }
            prev = true;
        } else {
            spaced.push(c);
            prev = false;
        }
    }
    let is_edge = |c: char| c == '.' || c == '-' || is_js_space(c);
    let trimmed = spaced.trim_start_matches(is_edge).trim_end_matches(is_edge);
    let cut = utf16_prefix(trimmed, 80);
    let base = cut.trim_matches(is_js_space);
    let safe = if base.is_empty() { "file" } else { base };
    if ext.is_empty() {
        safe.to_owned()
    } else {
        format!("{safe}.{ext}")
    }
}

/// `dir`에서 처음 비는 첨부 이름의 자리: 정제한 이름, 있으면 확장자 앞에 `-1`, `-2` …. 첨부 폴더 잠금 안에서 부른다.
pub fn free_path(dir: &Path, filename: &str) -> PathBuf {
    let name = sanitize_attachment_name(filename);
    let taken = |p: &Path| std::fs::symlink_metadata(p).is_ok();
    let first = dir.join(&name);
    if !taken(&first) {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(d) if d > 0 => name.split_at(d),
        _ => (name.as_str(), ""),
    };
    (1..)
        .map(|n| dir.join(format!("{stem}-{n}{ext}")))
        .find(|p| !taken(p))
        .expect("끝없는 수 가운데 빈 이름이 있다")
}

/// Node `Buffer.from(s, 'base64')`처럼 느슨하게 푼다(표준·URL 안전 알파벳, 모르는 글자·공백 무시, 패딩 없어도 됨, 첫 `=`에서 끝).
pub fn decode_base64_lenient(s: &str) -> Vec<u8> {
    let mut clean = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '+' | '/' => clean.push(c),
            '-' => clean.push('+'),
            '_' => clean.push('/'),
            '=' => break,
            _ => {}
        }
    }
    // 남는 글자 1개는 바이트를 만들지 못한다.
    if clean.len() % 4 == 1 {
        clean.pop();
    }
    let engine = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    engine.decode(clean).unwrap_or_default()
}

/// 그 워크스페이스의 세션인지 보고 그 세션의 첨부 폴더를 돌려준다(아직 없을 수 있다).
fn session_folder(core: &Core, ws: &str, sid: &str) -> Result<PathBuf, CoreError> {
    if !is_safe_segment(ws) {
        return Err(CoreError::invalid(format!(
            "워크스페이스 id가 틀렸다: {ws:?}"
        )));
    }
    let doc = crate::workspace_store::read_workspace(core.paths(), ws, &now_iso())?;
    if !(is_safe_segment(sid) && doc.sessions().iter().any(|m| m.session_id == sid)) {
        return Err(CoreError::invalid(format!(
            "그 워크스페이스의 세션이 아니다: {sid:?}"
        )));
    }
    Ok(core.paths().attachments_dir().join(sid))
}

/// 디스크의 파일을 세션의 첨부 폴더로 복사한다. 같은 폴더의 임시 이름에 복사한 뒤 비는 이름으로 옮겨, 정리나 읽는 쪽이 반쯤 쓴
/// 파일을 보지 않게 한다.
async fn import_attachment(dir: &Path, source: &Path) -> Result<PathBuf, CoreError> {
    if !source.is_absolute() {
        return Err(CoreError::invalid(format!(
            "절대 경로가 아니다: {}",
            source.display()
        )));
    }
    let name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (src, dir) = (source.to_path_buf(), dir.to_path_buf());
    tokio::task::spawn_blocking(move || -> Result<PathBuf, CoreError> {
        if !std::fs::metadata(&src)?.is_file() {
            return Err(
                CoreError::invalid(format!("파일이 아니다: {}", src.display()))
                    .with_text("attachment.not-file", [("path", src.display().to_string())]),
            );
        }
        std::fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!(".import-{}", uuid::Uuid::new_v4().simple()));
        std::fs::copy(&src, &tmp)?;
        // 복사는 원본의 수정 시각을 옮긴다. 첨부의 수정 시각은 붙인 시각이다(목록 순서 · 30일 정리가 이 값을 쓴다).
        std::fs::File::options()
            .write(true)
            .open(&tmp)?
            .set_modified(SystemTime::now())?;
        let _g = ATTACHMENT_FILES.lock().unwrap_or_else(|e| e.into_inner());
        let out = free_path(&dir, &name);
        std::fs::rename(&tmp, &out)?;
        Ok(out)
    })
    .await
    .map_err(|e| CoreError::failed(e.to_string()))?
}

async fn save_attachment(
    core: &Core,
    dir: &Path,
    name: &str,
    data_base64: &str,
    upload: Option<&AttachmentUpload>,
) -> Result<PathBuf, CoreError> {
    if let Some(u) = upload
        && !(is_safe_segment(&u.id) && u.id.len() <= 64)
    {
        return Err(CoreError::invalid(format!(
            "조각 전송 id가 틀렸다: {:?}",
            u.id
        )));
    }
    let bytes = decode_base64_lenient(data_base64);
    let part = upload.map(|u| (upload_part(&core.paths().attachments_dir(), &u.id), u.last));
    let (dir, name) = (dir.to_path_buf(), name.to_owned());
    tokio::task::spawn_blocking(move || -> std::io::Result<PathBuf> {
        let _g = ATTACHMENT_FILES.lock().unwrap_or_else(|e| e.into_inner());
        match part {
            None => {
                std::fs::create_dir_all(&dir)?;
                let out = free_path(&dir, &name);
                atomic_write(&out, &bytes)?;
                Ok(out)
            }
            Some((part, false)) => {
                append_part(&part, &bytes)?;
                Ok(part)
            }
            Some((part, true)) => {
                append_part(&part, &bytes)?;
                std::fs::create_dir_all(&dir)?;
                let out = free_path(&dir, &name);
                std::fs::rename(&part, &out)?;
                Ok(out)
            }
        }
    })
    .await
    .map_err(|e| CoreError::failed(e.to_string()))?
    .map_err(CoreError::from)
}

/// 조각 전송 중인 파일의 자리. 끝나지 않은 채 남으면 30일 정리가 지운다.
fn upload_part(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!(".upload-{id}"))
}

fn append_part(part: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = part.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(part)?
        .write_all(bytes)
}

/// 세션 첨부 폴더 안의 첨부 파일(쓰는 중인 임시 파일 · 심링크 · 폴더는 뺀다)과 그 메타데이터.
fn session_files(dir: &Path) -> Vec<(PathBuf, std::fs::Metadata)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    rd.flatten()
        .filter(|e| {
            let n = e.file_name();
            !(n.to_string_lossy().starts_with('.') || crate::fsutil::is_tmp_name(&n))
        })
        .filter_map(|e| {
            let md = std::fs::symlink_metadata(e.path()).ok()?;
            md.is_file().then(|| (e.path(), md))
        })
        .collect()
}

async fn list_attachments(core: &Core) -> Result<AttachmentListResult, CoreError> {
    let paths = core.paths().clone();
    let mut rows = tokio::task::spawn_blocking(move || {
        let now = now_iso();
        let root = paths.attachments_dir();
        let mut rows: Vec<(SystemTime, AttachmentFile)> = vec![];
        for w in crate::workspace_store::list_workspaces(&paths) {
            let Ok(doc) = crate::workspace_store::read_workspace(&paths, &w.dir_id, &now) else {
                continue;
            };
            for m in doc.sessions() {
                if !is_safe_segment(&m.session_id) {
                    continue;
                }
                for (path, md) in session_files(&root.join(&m.session_id)) {
                    let mtime = md.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    rows.push((
                        mtime,
                        AttachmentFile {
                            path: path.to_string_lossy().into_owned(),
                            size: md.len(),
                            added_at: iso_from(mtime),
                            session_id: m.session_id.clone(),
                            workspace_id: w.dir_id.clone(),
                        },
                    ));
                }
            }
        }
        rows
    })
    .await
    .map_err(|e| CoreError::failed(e.to_string()))?;
    rows.sort_by_key(|r| std::cmp::Reverse(r.0));
    Ok(AttachmentListResult {
        files: rows.into_iter().map(|(_, f)| f).collect(),
    })
}

/// 첨부 하나를 휴지통으로 옮긴다. `attachments/<세션 id>/<이름>` 꼴의 일반 파일만 받는다(심링크를 따라가지 않는다).
async fn delete_attachment(core: &Core, path: &Path) -> Result<(), CoreError> {
    let refuse = || CoreError::invalid(format!("첨부 파일이 아니다: {}", path.display()));
    let root = core.paths().attachments_dir();
    let rest = path.strip_prefix(&root).map_err(|_| refuse())?;
    let parts: Vec<&str> = rest
        .components()
        .map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect::<Option<_>>()
        .ok_or_else(refuse)?;
    let [sid, name] = parts[..] else {
        return Err(refuse());
    };
    if !is_safe_segment(sid) || name.starts_with('.') {
        return Err(refuse());
    }
    let dir_ok = std::fs::symlink_metadata(root.join(sid)).is_ok_and(|m| m.is_dir());
    match std::fs::symlink_metadata(path) {
        Ok(m) if dir_ok && m.is_file() => {}
        Ok(_) => return Err(refuse()),
        Err(_) => {
            return Err(
                CoreError::not_found(format!("첨부가 없다: {}", path.display()))
                    .with_text("attachment.missing", [("path", path.display().to_string())]),
            );
        }
    }
    let target = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut ctx = trash::TrashContext::default();
        #[cfg(target_os = "macos")]
        {
            use trash::macos::{DeleteMethod, TrashContextExtMacos};
            ctx.set_delete_method(DeleteMethod::NsFileManager);
        }
        ctx.delete(&target)
    })
    .await
    .map_err(|e| CoreError::failed(e.to_string()))?
    .map_err(|e| {
        CoreError::failed(format!("휴지통으로 옮기지 못했다: {e}"))
            .with_text("trash.failed", [("detail", e.to_string())])
    })?;
    Ok(())
}

/// 붙인 지 30일 넘은 첨부를 지운다: 맨 위의 파일(옛 자리 파일 · 끝나지 않은 조각)과 세션 폴더 안의 파일. 세션 폴더 안에서 지운
/// 것이 있는 세션 id들을 돌려준다.
pub fn cleanup_stale_attachments(dir: &Path, now: SystemTime) -> BTreeSet<String> {
    let _g = ATTACHMENT_FILES.lock().unwrap_or_else(|e| e.into_inner());
    let stale = |md: &std::fs::Metadata| {
        md.modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age > TTL)
    };
    let mut touched = BTreeSet::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return touched;
    };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if md.is_file() {
            if stale(&md) {
                let _ = std::fs::remove_file(&p);
            }
            continue;
        }
        if !md.is_dir() {
            continue;
        }
        let Ok(inner) = std::fs::read_dir(&p) else {
            continue;
        };
        for f in inner.flatten() {
            let fp = f.path();
            if std::fs::symlink_metadata(&fp).is_ok_and(|m| m.is_file() && stale(&m))
                && std::fs::remove_file(&fp).is_ok()
            {
                touched.insert(e.file_name().to_string_lossy().into_owned());
            }
        }
    }
    touched
}

fn is_real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_dir())
}

/// 실제 디렉터리 안의 일반 파일·디렉터리만 지운다. 심링크는 따라가지 않고 그대로 둔다(링크가 남으면 그 디렉터리도 남는다).
fn remove_plain_tree(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        let ft = md.file_type();
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            remove_plain_tree(&p);
            let _ = std::fs::remove_dir(&p);
        } else {
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// 구버전이 사용자 프로젝트에 만든 `.agentbridge/` 폴더를 걷는다. `.agentbridge`와 그 아래 `attachments`가 둘 다
/// 심링크가 아닌 실제 디렉터리일 때만, `attachments` 안의 일반 파일·디렉터리를 지운다. 그 뒤 `attachments`와 `.agentbridge`가
/// 비면 그 폴더도 지운다. 모르는 내용이나 심링크가 있으면 손대지 않는다. 지웠으면 참.
pub fn cleanup_legacy_project_folder(cwd: &Path) -> bool {
    let legacy = cwd.join(LEGACY_DIR_NAME);
    if !is_real_dir(&legacy) {
        return false;
    }
    let att = legacy.join("attachments");
    if is_real_dir(&att) {
        remove_plain_tree(&att);
        let _ = std::fs::remove_dir(&att);
    }
    let empty = std::fs::read_dir(&legacy).is_ok_and(|mut d| d.next().is_none());
    empty && std::fs::remove_dir(&legacy).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 첨부 이름의 경로 탈출·숨김 파일·확장자 소실.
    #[test]
    fn sanitize_names() {
        let s = sanitize_attachment_name;
        assert_eq!(s("a/b/screenshot.png"), "screenshot.png");
        assert_eq!(s("../../etc/passwd"), "passwd");
        assert_eq!(s(".gitignore"), "gitignore");
        assert_eq!(s(""), "file");
        assert_eq!(s("  --a  b--.txt"), "a b.txt");
        assert_eq!(s("a\u{1}b\u{7f}c.PNG"), "abc.PNG");
        assert_eq!(s("x.averyveryverylongextension"), "x.averyveryverylon");
        assert_eq!(s("한글 이름.png"), "한글 이름.png");
        assert_eq!(s("name."), "name");
    }

    // 잡는 결함: 80자 자르기가 UTF-16 단위가 아니라 이모지 이름에서 TS와 달라진다.
    #[test]
    fn base_is_cut_at_80_utf16_units() {
        let n = sanitize_attachment_name(&format!("{}.png", "😀".repeat(50)));
        assert_eq!(n, format!("{}.png", "😀".repeat(40)));
    }

    // 잡는 결함: base64를 엄격하게 풀어 Node가 받던 입력(패딩 없음·URL 안전·줄바꿈)이 실패한다.
    #[test]
    fn base64_is_lenient_like_node() {
        assert_eq!(decode_base64_lenient("aGVsbG8="), b"hello");
        assert_eq!(decode_base64_lenient("aGVsbG8"), b"hello");
        assert_eq!(decode_base64_lenient("aGVs\nbG8="), b"hello");
        assert_eq!(decode_base64_lenient("-_-_"), decode_base64_lenient("+/+/"));
        assert_eq!(decode_base64_lenient(""), b"");
    }

    // 잡는 결함: 30일 정리가 세션 폴더 안의 첨부를 못 지우거나(하위 폴더를 건너뜀), 30일이 안 된 첨부를 지운다.
    // 기대값 출처: spec/02 6.5절(붙인 지 30일이 지나면 지운다).
    #[test]
    fn cleanup_removes_files_older_than_30_days() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("s1")).unwrap();
        std::fs::write(d.path().join("s1/a.png"), "x").unwrap();
        std::fs::write(d.path().join("old-flat"), "x").unwrap();
        let now = SystemTime::now();
        assert!(cleanup_stale_attachments(d.path(), now + TTL - Duration::from_secs(1)).is_empty());
        assert!(d.path().join("s1/a.png").exists() && d.path().join("old-flat").exists());
        let touched = cleanup_stale_attachments(d.path(), now + TTL + Duration::from_secs(1));
        assert_eq!(touched, BTreeSet::from(["s1".to_owned()]));
        assert!(!d.path().join("s1/a.png").exists() && !d.path().join("old-flat").exists());
        assert!(cleanup_stale_attachments(&d.path().join("none"), now).is_empty());
    }

    // 잡는 결함: 구버전 폴더 정리가 모르는 내용이 든 폴더까지 지운다.
    #[test]
    fn legacy_project_folder_is_removed_only_when_empty_after() {
        let d = tempfile::tempdir().unwrap();
        let legacy = d.path().join(".agentbridge");
        std::fs::create_dir_all(legacy.join("attachments/s")).unwrap();
        assert!(cleanup_legacy_project_folder(d.path()));
        assert!(!legacy.exists());
        std::fs::create_dir_all(legacy.join("attachments")).unwrap();
        std::fs::write(legacy.join("keep.txt"), "1").unwrap();
        assert!(!cleanup_legacy_project_folder(d.path()));
        assert!(legacy.join("keep.txt").exists() && !legacy.join("attachments").exists());
        assert!(!cleanup_legacy_project_folder(&d.path().join("none")));
    }

    // 잡는 결함(검토 2-1, critical): `.agentbridge`나 그 아래 `attachments`가 심링크일 때 링크를 따라가 워크스페이스 밖 사용자 파일을 지운다.
    #[test]
    fn legacy_cleanup_never_follows_symlinks() {
        use std::os::unix::fs::symlink;
        let d = tempfile::tempdir().unwrap();
        let outside = d.path().join("outside");
        std::fs::create_dir_all(outside.join("attachments/sub")).unwrap();
        std::fs::write(outside.join("attachments/keep.txt"), "소중").unwrap();
        std::fs::write(outside.join("attachments/sub/keep2"), "소중").unwrap();

        // (1) `.agentbridge` 자체가 심링크.
        let p1 = d.path().join("p1");
        std::fs::create_dir_all(&p1).unwrap();
        symlink(&outside, p1.join(".agentbridge")).unwrap();
        assert!(!cleanup_legacy_project_folder(&p1));
        assert!(outside.join("attachments/keep.txt").exists());
        assert!(p1.join(".agentbridge").is_symlink());

        // (2) `.agentbridge/attachments`가 심링크.
        let p2 = d.path().join("p2");
        std::fs::create_dir_all(p2.join(".agentbridge")).unwrap();
        symlink(
            outside.join("attachments"),
            p2.join(".agentbridge/attachments"),
        )
        .unwrap();
        assert!(!cleanup_legacy_project_folder(&p2));
        assert!(outside.join("attachments/sub/keep2").exists());
        assert!(p2.join(".agentbridge/attachments").is_symlink());

        // (3) 안에 든 심링크는 따라가지 않고 링크만 둔다. 일반 파일·디렉터리는 지운다.
        let p3 = d.path().join("p3");
        let att = p3.join(".agentbridge/attachments");
        std::fs::create_dir_all(att.join("s")).unwrap();
        std::fs::write(att.join("s/old.png"), "x").unwrap();
        std::fs::write(att.join("top.png"), "x").unwrap();
        symlink(&outside, att.join("link-dir")).unwrap();
        symlink(outside.join("attachments/keep.txt"), att.join("link-file")).unwrap();
        assert!(
            !cleanup_legacy_project_folder(&p3),
            "링크가 남아 폴더는 남는다"
        );
        assert!(!att.join("s").exists() && !att.join("top.png").exists());
        assert!(att.join("link-dir").is_symlink() && att.join("link-file").is_symlink());
        assert!(outside.join("attachments/keep.txt").exists());
    }
}
