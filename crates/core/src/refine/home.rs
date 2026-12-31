use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::paths::{HomeEnv, Paths};

/// 요약은 글만 정리한다. 코딩용 시스템 프롬프트·도구·프로젝트 지시를 빼 입력을 줄인다.
const CODEX_CONFIG: &str = r#"model_instructions_file = "instructions.md"
project_doc_max_bytes = 0
web_search = "disabled"
include_permissions_instructions = false
include_apps_instructions = false
include_environment_context = false

[agents]
enabled = false

[features]
apps = false
browser_use = false
computer_use = false
goals = false
image_generation = false
plugins = false
shell_tool = false
tool_suggest = false
unified_exec = false

[skills]
include_instructions = false
"#;
const AGY_ONBOARDING: &str = r#"{"consumerOnboardingComplete":true,"enterpriseOnboardingComplete":false,"onboardingComplete":true}"#;

pub(super) fn prepare(
    home: &HomeEnv,
    paths: &Paths,
    harness: Harness,
    executable: &Path,
) -> io::Result<Option<(&'static str, PathBuf)>> {
    if harness == Harness::Claude || harness.uses_server() {
        return Ok(None);
    }

    let dir = paths.cli_home(harness);
    let version = dir.join(".ab-version");
    let meta = fs::metadata(executable)?;
    let millis = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    let token = format!("{}:{millis}", meta.len());
    let stale = match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => fs::read_to_string(&version).ok().as_deref() != Some(&token),
        Ok(_) => true,
        Err(err) if err.kind() == io::ErrorKind::NotFound => true,
        Err(err) => return Err(err),
    };
    if stale {
        remove_box(&dir)?;
    }

    let key = match harness {
        Harness::Agy => {
            for rel in [
                "Library/Keychains",
                "Library/Caches",
                ".gemini/antigravity-cli/bin",
            ] {
                link_once(&home.home.join(rel), &dir.join(rel))?;
            }
            seed(
                &dir.join(".gemini/antigravity-cli/cache/onboarding.json"),
                AGY_ONBOARDING,
            )?;
            "HOME"
        }
        Harness::Codex => {
            let source = home.codex_dir();
            link_once(&source.join("auth.json"), &dir.join("auth.json"))?;
            for rel in [".tmp/plugins", ".tmp/plugins.sha"] {
                let target = source.join(rel);
                if present(&target)? {
                    link_once(&target, &dir.join(rel))?;
                }
            }
            // 이미 있는 박스에도 지금 설정이 들어가게 매번 쓴다.
            atomic_write(&dir.join("config.toml"), CODEX_CONFIG.as_bytes())?;
            atomic_write(
                &dir.join("instructions.md"),
                super::SYSTEM_PROMPT.as_bytes(),
            )?;
            "CODEX_HOME"
        }
        Harness::Claude | Harness::Opencode | Harness::Hermes => {
            unreachable!("격리 HOME을 쓰지 않는다")
        }
    };
    if stale {
        atomic_write(&version, token.as_bytes())?;
    }
    Ok(Some((key, dir)))
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn seed(path: &Path, text: &str) -> io::Result<()> {
    if !present(path)? {
        atomic_write(path, text.as_bytes())?;
    }
    Ok(())
}

fn link_once(target: &Path, path: &Path) -> io::Result<()> {
    if !present(path)? {
        fs::create_dir_all(path.parent().expect("box link parent"))?;
        symlink(target, path)?;
    }
    Ok(())
}

fn make_writable(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    let mode = meta.permissions().mode();
    if mode & 0o200 == 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o200))?;
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            make_writable(&entry.path(), &fs::symlink_metadata(entry.path())?)?;
        }
    }
    Ok(())
}

fn remove_box(path: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    if !meta.is_dir() {
        return fs::remove_file(path);
    }

    make_writable(path, &meta)?;
    for _ in 0..5 {
        match fs::remove_dir_all(path) {
            Err(err) if err.kind() == io::ErrorKind::DirectoryNotEmpty => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            result => return result,
        }
    }
    fs::remove_dir_all(path)
}
