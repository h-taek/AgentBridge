//! 셸 세션에서 고를 수 있는 셸과 명령줄 나누기(spec/03 15.4 · 15.5절).

use std::path::PathBuf;

use crate::env::Env;

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shell {
    /// 안쪽 모양(`/`)의 절대 경로.
    pub path: PathBuf,
    /// 화면에 보일 이름. macOS는 경로 그대로다.
    pub name: String,
}

/// 사용자가 고르지 않았을 때의 셸.
pub fn default_shell(env: &Env) -> PathBuf {
    imp::default_shell(env)
}

/// 이 기기에서 고를 수 있는 셸. 기본 셸이 목록에 없을 수 있다(macOS의 `$SHELL`).
pub fn shells(env: &Env) -> Vec<Shell> {
    imp::shells(env)
}

/// 한 줄로 적은 인자를 셸처럼 공백으로 나누고 따옴표를 푼다. Windows에서는 `\`가 이스케이프가 아니라 글자다. 따옴표가 닫히지
/// 않았으면 없다.
pub fn split(line: &str) -> Option<Vec<String>> {
    imp::split(line)
}
