use std::path::Path;

use super::hooks::HookShell;
use crate::error::CoreError;
use crate::harness::Harness;
use crate::legacy::rename::MoveOutcome;
use crate::paths::HomeEnv;

/// 확장자가 실행 파일임을 정한다.
pub fn mark_executable(_file: &Path) -> std::io::Result<()> {
    Ok(())
}

/// AgentBridge는 Windows에 없었다(spec/03 15.7절).
pub fn move_old_root(_home: &HomeEnv) -> Result<MoveOutcome, CoreError> {
    Ok(MoveOutcome::Done)
}

pub fn finish_move(_home: &HomeEnv) -> Result<(), CoreError> {
    Ok(())
}

/// 에이전트가 명령을 돌리는 claude의 도구. 규칙은 도구마다 따로 본다.
pub const CLAUDE_SHELL_TOOLS: &[&str] = &["Bash", "PowerShell"];

/// opencode 플러그인이 승인하지 않을 명령의 글자(정규식). PowerShell은 괄호 안도 명령으로 돌린다.
pub const OPENCODE_UNSAFE: &str = "[`$<>(){}]";

pub fn hook_shell(harness: Harness) -> HookShell {
    match harness {
        Harness::Codex => HookShell::PowerShell,
        Harness::Agy => HookShell::Cmd,
        Harness::Claude | Harness::Opencode | Harness::Hermes => HookShell::None,
    }
}
