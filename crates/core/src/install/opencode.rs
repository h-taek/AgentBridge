//! opencode 플러그인 두 개의 설치·조회·제거(spec/03 10.4·12.2절). opencode에는 훅 명령 설정이 없어 플러그인 파일이
//! 훅과 CLI 승인을 대신한다.

use std::path::{Path, PathBuf};

use super::hooks::{is_real_file, write_if_changed};
use crate::error::CoreError;
use crate::opencode_server::REFINE_ID_PREFIX;
use crate::paths::HomeEnv;
use crate::refine::SYSTEM_PROMPT;
use crate::templates;

const SERVER_JS: &str = include_str!("opencode/server.js");
const TUI_JS: &str = include_str!("opencode/tui.js");
const MARK: &str = "// @ergane-plugin";

/// 공유 서버에서 도는 플러그인 `plugins/ergane.js`.
pub fn server_plugin_path(home: &HomeEnv) -> PathBuf {
    home.opencode_dir().join("plugins").join("ergane.js")
}

/// 화면에서 도는 플러그인 `plugins/ergane/tui.js`.
pub fn tui_plugin_path(home: &HomeEnv) -> PathBuf {
    home.opencode_dir()
        .join("plugins")
        .join("ergane")
        .join("tui.js")
}

fn js(text: &str) -> String {
    serde_json::to_string(text).expect("string serializes")
}

fn bodies(home: &HomeEnv) -> [(PathBuf, String); 2] {
    let tabs = js(&ergane_platform::path::stored(&home.opencode_tabs_dir()));
    let exe = home.installed_exe();
    [
        (
            server_plugin_path(home),
            SERVER_JS
                .replace("__TABS__", &tabs)
                .replace("__RUN__", &js(&templates::render_run_command(&exe)))
                .replace("__UNSAFE__", &js(super::imp::OPENCODE_UNSAFE))
                .replace("__REFINE_PREFIX__", &js(REFINE_ID_PREFIX))
                .replace("__REFINE_SYSTEM__", &js(SYSTEM_PROMPT)),
        ),
        (
            tui_plugin_path(home),
            TUI_JS
                .replace("__TABS__", &tabs)
                .replace("__CLI__", &js(&ergane_platform::path::stored(&exe))),
        ),
    ]
}

pub(super) fn install(home: &HomeEnv) -> Result<bool, CoreError> {
    let bodies = bodies(home);
    // 같은 이름의 사용자 플러그인은 덮지 않는다.
    for (path, _) in &bodies {
        if std::fs::symlink_metadata(path).is_ok() && !is_ours(path) {
            return Err(CoreError::failed(format!(
                "Ergane가 만들지 않은 플러그인이 있다: {}",
                path.display()
            ))
            .with_text(
                "hook.plugin-exists",
                [("path", ergane_platform::path::stored(path))],
            ));
        }
    }
    let mut changed = false;
    for (path, body) in bodies {
        changed |= write_if_changed(&path, &body)?;
    }
    Ok(changed)
}

pub(super) fn is_installed(home: &HomeEnv) -> bool {
    bodies(home)
        .iter()
        .all(|(path, body)| std::fs::read_to_string(path).is_ok_and(|now| now == *body))
}

fn is_ours(path: &Path) -> bool {
    is_real_file(path) && std::fs::read_to_string(path).is_ok_and(|text| text.starts_with(MARK))
}

/// 우리 표지가 있는 파일만 지운다. 비게 된 `plugins/ergane/`도 지운다.
pub(super) fn uninstall(home: &HomeEnv) -> Result<Vec<PathBuf>, CoreError> {
    let mut removed = vec![];
    for path in [server_plugin_path(home), tui_plugin_path(home)] {
        if is_ours(&path) {
            std::fs::remove_file(&path)?;
            removed.push(path);
        }
    }
    if let Some(dir) = tui_plugin_path(home).parent() {
        let _ = std::fs::remove_dir(dir);
    }
    Ok(removed)
}
