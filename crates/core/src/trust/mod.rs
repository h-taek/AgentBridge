//! 우리가 만든 격리 worktree에 한해 claude·agy 폴더 신뢰를 미리 기록한다(spec/03 3.7절, spec/02 4.9절).
//!
//! - agy: `~/.gemini/antigravity-cli/settings.json`의 `trustedWorkspaces` 배열에 대소문자 그대로 추가.
//! - claude: `~/.claude.json`(또는 `$CLAUDE_CONFIG_DIR/.claude.json`)의 `projects[<경로>].hasTrustDialogAccepted = true`.
//! - 두 파일 모두 사용자의 기존 설정 파일이므로 깨진 JSON이거나 객체가 아니면 덮어쓰지 않고 오류를 돌려준다.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::error::CoreError;
use crate::fsutil::atomic_write_preserving;
use crate::paths::HomeEnv;
use crate::registry::Registry;

/// agy 신뢰 설정 파일 경로(`~/.gemini/antigravity-cli/settings.json`).
pub fn agy_trust_file(home: &HomeEnv) -> PathBuf {
    home.gemini_dir()
        .join("antigravity-cli")
        .join("settings.json")
}

/// claude 전역 설정 파일 경로(`~/.claude.json`, `CLAUDE_CONFIG_DIR`이 있으면 그 아래 `.claude.json`).
pub fn claude_config_file(home: &HomeEnv) -> PathBuf {
    home.claude_config_dir
        .as_ref()
        .unwrap_or(&home.home)
        .join(".claude.json")
}

/// 기록에 적는 글. claude는 Windows에서도 `/`로 쓴 것만 알아본다.
fn path_to_utf8(path: &Path) -> Result<String, CoreError> {
    path.to_str()
        .map(|_| ergane_platform::path::stored(path))
        .ok_or_else(|| CoreError::invalid("UTF-8로 표현할 수 없는 경로다"))
}

fn read_json_object_strict(path: &Path, label: &str) -> Result<Map<String, Value>, CoreError> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(CoreError::from(e)),
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(CoreError::failed(format!(
            "{label} 설정이 객체가 아니다: {}",
            path.display()
        ))
        .with_text(
            "hook.settings-damaged",
            [("path", ergane_platform::path::stored(path))],
        )),
        Err(e) => Err(CoreError::failed(format!(
            "{label} 설정 JSON이 깨져 있다: {} ({e})",
            path.display()
        ))
        .with_text(
            "hook.settings-damaged",
            [("path", ergane_platform::path::stored(path))],
        )),
    }
}

/// agy가 묻지 않고 열도록 `trustedWorkspaces`에 `workspace_path`를 미리 넣는다.
/// 우리가 만든 worktree에만 부른다.
pub fn trust_agy_workspace(home: &HomeEnv, workspace_path: &Path) -> Result<(), CoreError> {
    let path_str = path_to_utf8(workspace_path)?;
    let file_path = agy_trust_file(home);
    let mut settings = read_json_object_strict(&file_path, "agy")?;

    let mut trusted: Vec<String> = match settings.get("trustedWorkspaces") {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };

    if trusted.contains(&path_str) {
        return Ok(());
    }

    trusted.push(path_str);
    settings.insert(
        "trustedWorkspaces".into(),
        Value::Array(trusted.into_iter().map(Value::String).collect()),
    );

    let encoded = serde_json::to_string_pretty(&Value::Object(settings))?;
    atomic_write_preserving(&file_path, encoded.as_bytes())?;
    Ok(())
}

/// claude가 묻지 않고 열도록 `projects[<folder_path>].hasTrustDialogAccepted = true`를 미리 기록한다.
/// 우리가 만든 worktree에만 부른다.
pub fn trust_claude_folder(home: &HomeEnv, folder_path: &Path) -> Result<(), CoreError> {
    let path_str = path_to_utf8(folder_path)?;
    let file_path = claude_config_file(home);
    let mut config = read_json_object_strict(&file_path, "claude")?;

    let mut projects = match config.get("projects") {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    };

    let mut entry = match projects.get(&path_str) {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    };

    if entry.get("hasTrustDialogAccepted") == Some(&Value::Bool(true)) {
        return Ok(());
    }

    entry.insert("hasTrustDialogAccepted".into(), Value::Bool(true));
    projects.insert(path_str, Value::Object(entry));
    config.insert("projects".into(), Value::Object(projects));

    let encoded = serde_json::to_string_pretty(&Value::Object(config))?;
    atomic_write_preserving(&file_path, encoded.as_bytes())?;
    Ok(())
}

/// 격리 worktree를 띄우기 전에 agy·claude 양쪽에 신뢰를 기록한다. 실패해도 경고만 남기고 기동은 막지 않는다.
pub fn trust_isolated_worktree(home: &HomeEnv, tree_path: &Path) {
    if let Err(e) = trust_agy_workspace(home, tree_path) {
        tracing::warn!(path = %tree_path.display(), "agy 신뢰 선점 실패: {e}");
    }
    if let Err(e) = trust_claude_folder(home, tree_path) {
        tracing::warn!(path = %tree_path.display(), "claude 신뢰 선점 실패: {e}");
    }
}

pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_trust_preserves_existing_keys_case_and_rejects_broken_json() {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        let file = agy_trust_file(&home);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            r#"{"someOtherSetting":true,"nested":{"a":1},"trustedWorkspaces":["/already/trusted"]}"#,
        )
        .unwrap();

        let target = tmp.path().join("Ws").join("MixedCase-Worktree");
        trust_agy_workspace(&home, &target).unwrap();

        let written = std::fs::read_to_string(&file).unwrap();
        let mtime1 = std::fs::metadata(&file).unwrap().modified().unwrap();
        let parsed: Value = serde_json::from_str(&written).unwrap();
        assert_eq!(parsed["someOtherSetting"], Value::Bool(true));
        assert_eq!(parsed["nested"]["a"], Value::from(1));
        assert_eq!(
            parsed["trustedWorkspaces"],
            serde_json::json!(["/already/trusted", ergane_platform::path::stored(&target)])
        );

        // 같은 경로를 다시 넣어도 중복이 생기지 않고 파일도 다시 쓰지 않는다.
        std::thread::sleep(std::time::Duration::from_millis(20));
        trust_agy_workspace(&home, &target).unwrap();
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            mtime1
        );

        // 깨진 JSON이면 오류를 내고 원본 바이트를 건드리지 않는다.
        let broken = "{ not valid json";
        std::fs::write(&file, broken).unwrap();
        assert!(trust_agy_workspace(&home, Path::new("/other")).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
    }

    #[test]
    fn claude_trust_preserves_project_fields_and_rejects_invalid_json() {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        let file = claude_config_file(&home);
        let target = tmp.path().join("trees").join("golden-gate");
        let target_str = ergane_platform::path::stored(&target);

        std::fs::write(
            &file,
            serde_json::json!({
                "numStartups": 7,
                "projects": {
                    "/keep/other": { "hasTrustDialogAccepted": false, "allowedTools": ["Read"] },
                    &target_str: { "lastSessionId": "s1" }
                }
            })
            .to_string(),
        )
        .unwrap();

        trust_claude_folder(&home, &target).unwrap();
        let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(parsed["numStartups"], Value::from(7));
        assert_eq!(
            parsed["projects"]["/keep/other"]["hasTrustDialogAccepted"],
            Value::Bool(false)
        );
        assert_eq!(parsed["projects"][&target_str]["lastSessionId"], "s1");
        assert_eq!(
            parsed["projects"][&target_str]["hasTrustDialogAccepted"],
            Value::Bool(true)
        );

        // 이미 신뢰된 폴더는 파일을 다시 쓰지 않는다.
        let mtime1 = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        trust_claude_folder(&home, &target).unwrap();
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            mtime1
        );

        // 배열 등 JSON 객체가 아니거나 깨진 파일은 덮어쓰지 않는다.
        std::fs::write(&file, "[1, 2, 3]").unwrap();
        assert!(trust_claude_folder(&home, Path::new("/new")).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[1, 2, 3]");
    }
}
