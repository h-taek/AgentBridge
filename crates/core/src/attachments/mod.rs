//! 화면에 붙인 파일 저장(`attachment.save`), 디스크 파일 복사(`attachment.import`)와 1시간 지난 것 삭제(spec/03 3.3절).
//!
//! 자리는 `attachments/<경로 다이제스트 4자>-<이름>` 하나다. 같은 프로젝트에서 같은 이름을 다시 넣으면 같은 자리에 덮어쓴다.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use base64::Engine;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

use crate::core::Core;
use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::protocol::{AttachmentUpload, PathResult, methods};
use crate::registry::Registry;
use crate::workspace_id::{
    canonical_workspace_path, digest_hex, is_js_space, is_safe_segment, utf16_prefix,
};

/// 같은 첨부 폴더의 저장과 정리를 한 번에 하나씩 돌린다(정리가 방금 덮어쓴 새 파일을 지우지 않게).
static ATTACHMENT_FILES: std::sync::Mutex<()> = std::sync::Mutex::new(());

const TTL: Duration = Duration::from_secs(60 * 60);
/// 구버전이 사용자 프로젝트 안에 만들던 폴더 이름. 이제 만들지 않고 정리만 한다.
const LEGACY_DIR_NAME: &str = ".agentbridge";

pub fn register(r: &mut Registry) {
    r.handle::<methods::AttachmentSave, _, _>(|ctx, p| async move {
        let path = save_attachment(
            &ctx.core,
            &p.workspace_id,
            &p.name,
            &p.data_base64,
            p.upload.as_ref(),
        )
        .await?;
        Ok(PathResult {
            path: path.to_string_lossy().into_owned(),
        })
    });

    r.handle::<methods::AttachmentImport, _, _>(|ctx, p| async move {
        let path = import_attachment(&ctx.core, &p.workspace_id, Path::new(&p.path)).await?;
        Ok(PathResult {
            path: path.to_string_lossy().into_owned(),
        })
    });

    r.on_startup(|core: Core| async move {
        if core.readonly_reason().is_none() {
            cleanup_stale_logged(core.paths().attachments_dir()).await;
        }
        Ok(())
    });
}

/// 워크스페이스 폴더를 화면이 열 때마다(`host.workspaces.set`): 오래된 첨부를 지우고 구버전 흔적을 걷는다.
pub async fn on_workspace_opened(core: &Core, folder: &Path) {
    cleanup_stale_logged(core.paths().attachments_dir()).await;
    let folder = folder.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || cleanup_legacy_project_folder(&folder)).await;
}

async fn cleanup_stale_logged(dir: PathBuf) {
    if let Ok(n) =
        tokio::task::spawn_blocking(move || cleanup_stale_attachments(&dir, SystemTime::now()))
            .await
        && n > 0
    {
        tracing::info!("attachment cleanup: removed {n} stale files (>60min)");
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

/// 첨부가 놓일 절대 경로.
pub fn attachment_path_for(
    attachments_dir: &Path,
    workspace_path: &str,
    filename: &str,
) -> PathBuf {
    let digest = digest_hex(&canonical_workspace_path(Path::new(workspace_path)), 4);
    attachments_dir.join(format!("{digest}-{}", sanitize_attachment_name(filename)))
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

/// 워크스페이스 id → 그 폴더 경로(첨부 이름의 다이제스트에 쓴다).
fn workspace_folder(core: &Core, ws: &str) -> Result<String, CoreError> {
    if !is_safe_segment(ws) {
        return Err(CoreError::invalid(format!(
            "워크스페이스 id가 틀렸다: {ws:?}"
        )));
    }
    let doc = crate::workspace_store::read_workspace(core.paths(), ws, &crate::fsutil::now_iso())?;
    doc.workspace_path()
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| CoreError::not_found("워크스페이스 폴더 경로가 기록돼 있지 않다"))
}

/// 디스크의 파일을 첨부 자리로 복사한다. 같은 폴더의 임시 이름에 복사한 뒤 제자리로 옮겨, 정리나 읽는 쪽이 반쯤 쓴 파일을 보지 않게 한다.
async fn import_attachment(core: &Core, ws: &str, source: &Path) -> Result<PathBuf, CoreError> {
    if !source.is_absolute() {
        return Err(CoreError::invalid(format!(
            "절대 경로가 아니다: {}",
            source.display()
        )));
    }
    let folder = workspace_folder(core, ws)?;
    let name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let target = attachment_path_for(&core.paths().attachments_dir(), &folder, &name);
    let src = source.to_path_buf();
    let out = target.clone();
    tokio::task::spawn_blocking(move || -> Result<(), CoreError> {
        if !std::fs::metadata(&src)?.is_file() {
            return Err(CoreError::invalid(format!(
                "파일이 아니다: {}",
                src.display()
            )));
        }
        let _g = ATTACHMENT_FILES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = out.with_file_name(format!(
            ".import-{}",
            out.file_name().unwrap_or_default().to_string_lossy()
        ));
        std::fs::copy(&src, &tmp)?;
        std::fs::rename(&tmp, &out)?;
        Ok(())
    })
    .await
    .map_err(|e| CoreError::failed(e.to_string()))??;
    Ok(target)
}

async fn save_attachment(
    core: &Core,
    ws: &str,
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
    let folder = workspace_folder(core, ws)?;
    let target = attachment_path_for(&core.paths().attachments_dir(), &folder, name);
    let bytes = decode_base64_lenient(data_base64);
    let out = target.clone();
    let part = upload.map(|u| (upload_part(&core.paths().attachments_dir(), &u.id), u.last));
    tokio::task::spawn_blocking(move || {
        let _g = ATTACHMENT_FILES.lock().unwrap_or_else(|e| e.into_inner());
        match part {
            None => atomic_write(&out, &bytes),
            Some((part, last)) => append_part(&part, &bytes, last.then_some(out.as_path())),
        }
    })
    .await
    .map_err(|e| CoreError::failed(e.to_string()))??;
    Ok(target)
}

/// 조각 전송 중인 파일의 자리. 끝나지 않은 채 남으면 1시간 정리가 지운다.
fn upload_part(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!(".upload-{id}"))
}

/// 조각을 이어 붙이고, 마지막 조각이면(`finish`) 제자리로 옮긴다.
fn append_part(part: &Path, bytes: &[u8], finish: Option<&Path>) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = part.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(part)?
        .write_all(bytes)?;
    match finish {
        Some(target) => std::fs::rename(part, target),
        None => Ok(()),
    }
}

/// 수정 시각이 1시간 넘은 일반 파일을 지운다. 지운 수.
pub fn cleanup_stale_attachments(dir: &Path, now: SystemTime) -> usize {
    let _g = ATTACHMENT_FILES.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut deleted = 0;
    for e in rd.flatten() {
        let Ok(md) = std::fs::metadata(e.path()) else {
            continue;
        };
        if !md.is_file() {
            continue;
        }
        let stale = md
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age > TTL);
        if stale && std::fs::remove_file(e.path()).is_ok() {
            deleted += 1;
        }
    }
    deleted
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

    // 잡는 결함: 1시간 안의 첨부를 지우거나 하위 폴더를 건드린다.
    #[test]
    fn cleanup_only_old_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("old"), "x").unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        let now = SystemTime::now();
        assert_eq!(cleanup_stale_attachments(d.path(), now), 0);
        assert_eq!(
            cleanup_stale_attachments(d.path(), now + Duration::from_secs(3601)),
            1
        );
        assert!(d.path().join("sub").exists() && !d.path().join("old").exists());
        assert_eq!(cleanup_stale_attachments(&d.path().join("none"), now), 0);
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
