//! 옛 루트 `~/.agentbridge/global/`을 새 루트의 `global/`로 한 번 복사한다(spec/03 3.3절, 6.1절).
//!
//! 새 루트의 `global/`이 비어 있을 때만 복사하고 옛 루트는 지우지 않는다. 옛 형식 기억 이전(`memoryMigrate`)은
//! `memory`(2-3)의 몫이다.

pub mod names;
pub mod rename;

use std::path::Path;

use crate::core::Core;
use crate::error::CoreError;
use crate::registry::Registry;

/// 복사 중인 임시 폴더 이름(`<루트>/` 아래). 다 복사한 뒤 `global`로 rename해 게시한다.
pub(crate) const TEMP_NAME: &str = "global.legacy-copy.tmp";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyMigrationResult {
    Copied,
    SkippedAlreadyPresent,
    SkippedNoLegacy,
}

pub fn register(r: &mut Registry) {
    r.on_startup(|core: Core| async move {
        if core.readonly_reason().is_some() {
            return Ok(());
        }
        let root = core.paths().root().to_path_buf();
        let legacy_root = core.home().legacy_root();
        match tokio::task::spawn_blocking(move || {
            migrate_legacy_global_if_needed(&root, &legacy_root)
        })
        .await
        {
            Ok(Ok(LegacyMigrationResult::Copied)) => {
                tracing::info!("legacy: 옛 저장소의 장기 메모리를 새 저장소로 복사했다");
            }
            Ok(Ok(_)) => {}
            // 치명적이지 않다. 옛 기억이 안 보일 뿐 core는 뜬다.
            Ok(Err(e)) => tracing::warn!("legacy: 장기 메모리 이전 실패: {e}"),
            Err(e) => tracing::warn!("legacy: 장기 메모리 이전 작업 오류: {e}"),
        }
        Ok::<(), CoreError>(())
    });
}

fn has_entries(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some())
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        let ft = entry.file_type()?;
        if ft.is_dir() {
            copy_tree(&src, &dst)?;
        } else if ft.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&src)?, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// `<root>/global`이 비어 있고 `<legacy_root>/global`에 내용이 있으면 복사한다.
/// 임시 폴더(`<root>/global.legacy-copy.tmp`)에 다 복사한 뒤 한 번에 rename으로 게시하므로 `global/`에는 일부만 옮긴 상태가
/// 보이지 않는다. 게시 전에 끊겨 남은 임시 폴더는 다음 호출에서 지우고 처음부터 다시 복사한다.
pub fn migrate_legacy_global_if_needed(
    root: &Path,
    legacy_root: &Path,
) -> std::io::Result<LegacyMigrationResult> {
    let target = root.join("global");
    let source = legacy_root.join("global");
    let temp = root.join(TEMP_NAME);
    if has_entries(&target) {
        return Ok(LegacyMigrationResult::SkippedAlreadyPresent);
    }
    // 끊겨 남은 임시 폴더(게시되지 않은 것)는 버린다.
    if std::fs::symlink_metadata(&temp).is_ok() {
        std::fs::remove_dir_all(&temp)?;
    }
    if !has_entries(&source) {
        return Ok(LegacyMigrationResult::SkippedNoLegacy);
    }
    if let Err(e) = copy_tree(&source, &temp) {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(e);
    }
    // 비어 있는 `global/`이 이미 있으면 rename이 그것을 대신한다.
    if let Err(e) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(e);
    }
    Ok(LegacyMigrationResult::Copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMP_NAME: &str = super::TEMP_NAME;

    fn legacy_fixture(d: &Path) -> std::path::PathBuf {
        let legacy = d.join(".agentbridge");
        std::fs::create_dir_all(legacy.join("global/profiles/default/docs")).unwrap();
        std::fs::write(legacy.join("global/profiles/default/index.md"), "한글 목차").unwrap();
        std::fs::create_dir_all(legacy.join("workspaces/w")).unwrap();
        std::fs::write(legacy.join("workspaces/w/workspace.json"), "{}").unwrap();
        legacy
    }

    // 잡는 결함: global/ 밖(워크스페이스)까지 복사하거나, 옛 루트를 지우거나, 두 번째 호출이 덮어쓴다.
    #[test]
    fn copies_only_global_and_only_once() {
        let d = tempfile::tempdir().unwrap();
        let legacy = legacy_fixture(d.path());
        let root = d.path().join("agentbridge");
        assert_eq!(
            migrate_legacy_global_if_needed(&root, &legacy).unwrap(),
            LegacyMigrationResult::Copied
        );
        assert_eq!(
            std::fs::read_to_string(root.join("global/profiles/default/index.md")).unwrap(),
            "한글 목차"
        );
        assert!(!root.join("workspaces").exists());
        assert!(legacy.join("global/profiles/default/index.md").exists());
        std::fs::write(root.join("global/profiles/default/index.md"), "새것").unwrap();
        assert_eq!(
            migrate_legacy_global_if_needed(&root, &legacy).unwrap(),
            LegacyMigrationResult::SkippedAlreadyPresent
        );
        assert_eq!(
            std::fs::read_to_string(root.join("global/profiles/default/index.md")).unwrap(),
            "새것"
        );
    }

    // 잡는 결함: 옛 저장소가 없거나 비었을 때 빈 global/을 만들어 다음 기동의 복사를 막는다.
    #[test]
    fn no_legacy_does_nothing() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("agentbridge");
        assert_eq!(
            migrate_legacy_global_if_needed(&root, &d.path().join(".agentbridge")).unwrap(),
            LegacyMigrationResult::SkippedNoLegacy
        );
        assert!(!root.join("global").exists());
    }

    // 잡는 결함(검토 2-1): 복사 도중 끊기면 일부만 옮긴 `global/`이 완료로 굳어 다음 기동이 복사를 건너뛴다.
    #[test]
    fn interrupted_copy_is_not_published_and_next_run_completes() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let legacy = legacy_fixture(d.path());
        let bad = legacy.join("global/zz-unreadable.md");
        std::fs::write(&bad, "x").unwrap();
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o000)).unwrap();
        let root = d.path().join("agentbridge");
        assert!(migrate_legacy_global_if_needed(&root, &legacy).is_err());
        assert!(!root.join("global").exists(), "게시 전에는 global/이 없다");
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            migrate_legacy_global_if_needed(&root, &legacy).unwrap(),
            LegacyMigrationResult::Copied
        );
        assert!(root.join("global/zz-unreadable.md").exists());
        assert!(root.join("global/profiles/default/index.md").exists());
        assert!(!root.join(TEMP_NAME).exists(), "임시 폴더는 남지 않는다");
    }

    // 잡는 결함(검토 2-1): 게시 전에 프로세스가 죽어 임시 폴더만 남으면 그것을 완료로 보거나 다음 복사에 섞는다.
    #[test]
    fn leftover_temp_from_a_crash_is_discarded() {
        let d = tempfile::tempdir().unwrap();
        let legacy = legacy_fixture(d.path());
        let root = d.path().join("agentbridge");
        std::fs::create_dir_all(root.join(TEMP_NAME).join("profiles")).unwrap();
        std::fs::write(root.join(TEMP_NAME).join("stale-from-crash"), "찌꺼기").unwrap();
        assert!(!root.join("global").exists());
        assert_eq!(
            migrate_legacy_global_if_needed(&root, &legacy).unwrap(),
            LegacyMigrationResult::Copied
        );
        assert!(!root.join("global/stale-from-crash").exists());
        assert!(root.join("global/profiles/default/index.md").exists());
        assert!(!root.join(TEMP_NAME).exists());
        // 옛 루트가 없어도 남은 임시 폴더는 치운다.
        std::fs::create_dir_all(root.join(TEMP_NAME)).unwrap();
        let none = d.path().join("nolegacy");
        std::fs::remove_dir_all(root.join("global")).unwrap();
        assert_eq!(
            migrate_legacy_global_if_needed(&root, &none).unwrap(),
            LegacyMigrationResult::SkippedNoLegacy
        );
        assert!(!root.join(TEMP_NAME).exists());
    }
}
