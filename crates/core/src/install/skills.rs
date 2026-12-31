//! 전역 스킬 설치·조회·제거와 옛 `ergane` 스킬 정리(spec/04 1절, spec/02 4.5·4.6절).

use std::path::{Path, PathBuf};

use super::hooks::{is_real_dir, is_real_file};
use crate::error::CoreError;
use crate::fsutil::atomic_write_preserving;
use crate::harness::Harness;
use crate::legacy::names;
use crate::paths::HomeEnv;
use crate::protocol::InstallItem;
use crate::templates::{
    CLEANUP_SKILL_DIR_NAME, COORDINATOR_SKILL_DIR_NAME, LEGACY_SKILL_DIR_NAME,
    ORCHESTRATION_SKILL_DIR_NAME, SKILL_DIR_NAME, SKILL_INSTALL_ORDER, extract_skill_version,
    render_skill_files, render_skill_md,
};

/// 본문 끝에 버전 주석이 있거나 현재 설치 본문과 글자 단위로 같으면 우리 스킬이다.
fn is_our_skill_content(home: &HomeEnv, dir_name: &str, content: &str) -> bool {
    extract_skill_version(content).is_some()
        || render_skill_md(dir_name, &home.installed_exe(), true).as_deref() == Some(content)
}

/// 표지 줄이 없던 옛 판의 `ergane-orchestration`·`ergane-memory-cleanup`도 앞머리 `name:`이 그 폴더 이름과 같으면
/// 우리 것으로 본다(spec/03 12.2절). `ergane-cli`는 처음부터 표지가 있어 해당이 없다.
fn is_unmarked_old_skill(dir_name: &str, content: &str) -> bool {
    (matches!(
        dir_name,
        ORCHESTRATION_SKILL_DIR_NAME | CLEANUP_SKILL_DIR_NAME
    ) || names::UNMARKED_SKILL_DIRS.contains(&dir_name))
        && frontmatter_name(content) == Some(dir_name)
}

/// 맨 앞 `---` 앞머리 안의 `name:` 값.
fn frontmatter_name(content: &str) -> Option<&str> {
    let mut lines = content.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    for line in lines {
        let line = line.trim_end();
        if line == "---" {
            return None;
        }
        if let Some(v) = line.strip_prefix("name:") {
            return Some(v.trim().trim_matches(['"', '\'']));
        }
    }
    None
}

/// 하니스별 전역 스킬 루트 폴더(spec/04 1절).
/// - claude: `<claude_dir>/skills` (`~/.claude/skills`)
/// - codex: `~/.agents/skills`
/// - agy: `~/.gemini/config/skills`
/// - opencode: `~/.config/opencode/skills`
/// - hermes: `<Hermes 홈>/skills`
pub fn skill_root_dir(home: &HomeEnv, harness: Harness) -> PathBuf {
    match harness {
        Harness::Claude => home.claude_dir().join("skills"),
        Harness::Codex => home.agents_dir().join("skills"),
        Harness::Agy => home.gemini_dir().join("config").join("skills"),
        Harness::Opencode => home.opencode_dir().join("skills"),
        Harness::Hermes => home.hermes_dir().join("skills"),
    }
}

/// 특정 스킬 파일(`<스킬 루트>/<dir_name>/SKILL.md`) 경로.
pub fn skill_file_path(home: &HomeEnv, harness: Harness, dir_name: &str) -> PathBuf {
    skill_root_dir(home, harness)
        .join(dir_name)
        .join("SKILL.md")
}

fn write_if_changed(path: &Path, content: &str) -> Result<bool, CoreError> {
    match std::fs::read(path) {
        Ok(existing) if existing == content.as_bytes() => return Ok(false),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(CoreError::from(e)),
    }
    atomic_write_preserving(path, content.as_bytes())?;
    Ok(true)
}

/// 옛 `<skills_root>/ergane/SKILL.md`를 걷는다(spec/04 1절).
/// 심볼릭 링크는 따라가지 않는다: `ergane`가 실제 폴더이고 `SKILL.md`가 일반 파일이며
/// 본문 끝에 버전 주석이 있을 때만 지운다. 폴더는 비었을 때만 지운다.
pub fn remove_legacy_skill(skills_root: &Path) -> Option<PathBuf> {
    let dir = skills_root.join(LEGACY_SKILL_DIR_NAME);
    let file = dir.join("SKILL.md");

    let dir_meta = std::fs::symlink_metadata(&dir).ok()?;
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return None;
    }

    let file_meta = std::fs::symlink_metadata(&file).ok()?;
    if file_meta.file_type().is_symlink() || !file_meta.is_file() {
        return None;
    }

    let content = std::fs::read_to_string(&file).ok()?;
    extract_skill_version(&content)?;

    std::fs::remove_file(&file).ok()?;
    let _ = std::fs::remove_dir(&dir);
    Some(file)
}

/// 스킬 폴더의 `references/` 바로 아래에서 버전 표지가 있고 `keep`(스킬 폴더 기준 상대 경로)에 없는 `.md`를 지운다.
/// 표지 없는 파일과 심링크는 두고, 비게 된 `references/`는 지운다. 지운 경로를 돌려준다.
fn remove_our_references(skill_dir: &Path, keep: &[&str]) -> Vec<PathBuf> {
    let refs = skill_dir.join("references");
    if !is_real_dir(skill_dir) || !is_real_dir(&refs) {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(&refs) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        let kept = path
            .strip_prefix(skill_dir)
            .is_ok_and(|rel| keep.iter().any(|k| Path::new(k) == rel));
        if !kept
            && path.extension().is_some_and(|x| x == "md")
            && is_real_file(&path)
            && std::fs::read_to_string(&path).is_ok_and(|c| extract_skill_version(&c).is_some())
            && std::fs::remove_file(&path).is_ok()
        {
            removed.push(path);
        }
    }
    let _ = std::fs::remove_dir(&refs);
    removed.sort();
    removed
}

/// 해당 하니스에 전역 스킬을 `SKILL_INSTALL_ORDER` 순서로 설치하고, 새 버전에 없는 우리 세부 파일과
/// 옛 `ergane` 스킬을 정리한다. 정리 스킬에 박히는 기억 폴더는 늘 설치본의 것이다(spec/04 1절).
/// `coordinator`(설정 `experimental.coordinator`)가 꺼져 있으면 코디네이터 스킬을 두지 않는다. 돌려주는 경로는
/// `ergane-cli/SKILL.md`다.
pub fn install_skills(
    home: &HomeEnv,
    harness: Harness,
    coordinator: bool,
) -> Result<PathBuf, CoreError> {
    install_skills_in(home, &skill_root_dir(home, harness), coordinator)?;
    Ok(skill_file_path(home, harness, SKILL_DIR_NAME))
}

/// `install_skills`를 스킬 루트 `root`에 한다. Hermes는 프로필마다 루트가 다르다.
pub(super) fn install_skills_in(
    home: &HomeEnv,
    root: &Path,
    coordinator: bool,
) -> Result<(), CoreError> {
    let cli_path = home.installed_exe();

    for dir_name in SKILL_INSTALL_ORDER {
        let dir = root.join(dir_name);
        if dir_name == COORDINATOR_SKILL_DIR_NAME && !coordinator {
            remove_our_skill(home, &dir, dir_name);
            continue;
        }
        let files = render_skill_files(dir_name, &cli_path, coordinator)
            .expect("SKILL_INSTALL_ORDER names known skills");
        for file in &files {
            write_if_changed(&dir.join(file.path), &file.content)?;
        }
        let keep: Vec<&str> = files.iter().map(|f| f.path).collect();
        remove_our_references(&dir, &keep);
    }

    let _ = remove_legacy_skill(root);
    Ok(())
}

/// 하니스마다 `ergane-cli` 스킬 설치 상태를 읽는다(`install.status`·`status`용).
pub fn inspect_skills(home: &HomeEnv) -> Vec<InstallItem> {
    Harness::ALL
        .into_iter()
        .map(|harness| {
            let path = skill_file_path(home, harness, SKILL_DIR_NAME);
            let (installed, version) = match std::fs::read_to_string(&path) {
                Ok(raw) => (true, extract_skill_version(&raw)),
                Err(_) => (false, None),
            };
            InstallItem {
                harness,
                path: path.to_string_lossy().into_owned(),
                installed,
                version,
            }
        })
        .collect()
}

fn has_our_skill(home: &HomeEnv, dir: &Path, dir_name: &str) -> bool {
    let file = dir.join("SKILL.md");
    is_real_dir(dir)
        && is_real_file(&file)
        && std::fs::read_to_string(&file).is_ok_and(|c| {
            is_our_skill_content(home, dir_name, &c) || is_unmarked_old_skill(dir_name, &c)
        })
}

/// 옛 이름의 스킬만 걷는다. 지우지 못한 `SKILL.md`를 돌려준다.
pub(super) fn remove_old_skills(home: &HomeEnv) -> Vec<PathBuf> {
    let mut left = Vec::new();
    for root in Harness::ALL.map(|h| skill_root_dir(home, h)) {
        for dir_name in names::SKILL_DIRS {
            let dir = root.join(dir_name);
            remove_our_skill(home, &dir, dir_name);
            if has_our_skill(home, &dir, dir_name) {
                left.push(dir.join("SKILL.md"));
            }
        }
    }
    left
}

/// 스킬 폴더 하나에서 우리 파일을 걷는다. 비게 된 폴더도 지운다. 스킬 폴더와 SKILL.md를 symlink_metadata로 확인해, 심링크면
/// 따라가지 않고 링크 자체도 지우지 않는다(바깥 위치의 스킬을 건드리지 않는다).
fn remove_our_skill(home: &HomeEnv, dir: &Path, dir_name: &str) -> Vec<PathBuf> {
    let file = dir.join("SKILL.md");
    let mut removed = remove_our_references(dir, &[]);
    // 우리 소유로 확인된 파일만 지운다. 같은 이름의 사용자 스킬은 둔다.
    if has_our_skill(home, dir, dir_name) && std::fs::remove_file(&file).is_ok() {
        let _ = std::fs::remove_dir(dir);
        removed.push(file);
    }
    removed
}

/// 모든 하니스에서 우리 스킬(세부 파일까지)과 표지 있는 옛 `ergane` 스킬을 모두 걷는다.
/// 비게 된 스킬 폴더만 지우고, 남의 파일이 든 폴더는 보존한다.
pub fn uninstall_skills(home: &HomeEnv) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let old = [
        names::CLI_SKILL_DIR,
        names::UNMARKED_SKILL_DIRS[0],
        names::UNMARKED_SKILL_DIRS[1],
    ];
    let dirs: Vec<&str> = SKILL_INSTALL_ORDER.into_iter().chain(old).collect();

    let mut roots: Vec<PathBuf> = Harness::ALL.map(|h| skill_root_dir(home, h)).to_vec();
    // Hermes는 프로필마다 홈이 달라 설치한 홈을 모두 본다.
    for hermes in home.hermes_homes() {
        let root = hermes.join("skills");
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    for root in roots {
        for &dir_name in &dirs {
            removed.extend(remove_our_skill(home, &root.join(dir_name), dir_name));
        }
        if let Some(legacy) = remove_legacy_skill(&root) {
            removed.push(legacy);
        }
    }

    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstall_removes_older_marked_skills_and_preserves_user_quotes() {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        let skill = |name| skill_file_path(&home, Harness::Claude, name);
        let old = skill(ORCHESTRATION_SKILL_DIR_NAME);
        let cli = skill(SKILL_DIR_NAME);
        let cleanup = skill(CLEANUP_SKILL_DIR_NAME);
        let legacy = skill(LEGACY_SKILL_DIR_NAME);
        for (path, content) in [
            (
                &old,
                "# Old orchestration\n\n<!-- @ergane-skill-version 0.9.0 -->\n",
            ),
            (&cli, "The installer uses `@ergane-skill-version 0.9.0`.\n"),
            (
                &cleanup,
                "<!-- @ergane-skill-version 0.9.0 -->\n\n# My skill\n",
            ),
            (
                &legacy,
                "A marker looks like `<!-- @ergane-skill-version 0.9.0 -->`.\n",
            ),
        ] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }

        assert_eq!(uninstall_skills(&home), vec![old]);
        assert!(cli.is_file() && cleanup.is_file() && legacy.is_file());
    }

    // 잡는 결함: 표지 줄이 없는 옛 오케스트레이션·정리 스킬이 uninstall 뒤에도 남는다. 같은 이름 폴더의 남의 스킬은 지키고,
    // 이름이 맞아도 `ergane-cli`는 표지 없이 우리 것으로 보지 않는다.
    #[test]
    fn uninstall_removes_unmarked_old_skills_by_frontmatter_name() {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        let skill = |name| skill_file_path(&home, Harness::Claude, name);
        let orchestration = skill(ORCHESTRATION_SKILL_DIR_NAME);
        let cleanup = skill(CLEANUP_SKILL_DIR_NAME);
        let cli = skill(SKILL_DIR_NAME);
        for (path, content) in [
            (
                &orchestration,
                "---\nname: ergane-orchestration\ndescription: old\n---\n\n# Old\n",
            ),
            (
                &cleanup,
                "---\nname: my-own-cleanup\ndescription: mine\n---\n\n# Mine\n",
            ),
            (
                &cli,
                "---\nname: ergane-cli\ndescription: x\n---\n\n# No marker\n",
            ),
        ] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }

        assert_eq!(uninstall_skills(&home), vec![orchestration.clone()]);
        assert!(!orchestration.exists());
        assert!(cleanup.is_file() && cli.is_file());
    }
}
