use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::hooks::HookShell;
use crate::harness::Harness;

pub use crate::legacy::rename::{finish_move, move_root as move_old_root};

pub fn mark_executable(file: &Path) -> std::io::Result<()> {
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))
}

/// 다 쓴 실행 파일 `new`를 `installed`에 놓는다.
pub fn place(new: &Path, installed: &Path) -> std::io::Result<()> {
    std::fs::rename(new, installed)
}

/// 앞 설치가 비켜 놓은 실행 파일이 없다.
pub fn remove_replaced(_installed: &Path) {}

/// 에이전트가 명령을 돌리는 claude의 도구.
pub const CLAUDE_SHELL_TOOLS: &[&str] = &["Bash"];

/// opencode 플러그인이 승인하지 않을 명령의 글자(정규식). 셸이 다른 명령으로 바꿔 읽는다.
pub const OPENCODE_UNSAFE: &str = "[`$<>]";

pub fn hook_shell(_harness: Harness) -> HookShell {
    HookShell::Posix
}
