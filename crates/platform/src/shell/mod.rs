//! 셸 세션에서 고를 수 있는 셸(spec/03 15.4절).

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
