use std::path::Path;

use crate::error::CoreError;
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
