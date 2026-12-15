//! 세션 삭제 때 하니스 쪽 대화 데이터 삭제와 뜰 때 복구(spec/03 3.4·7.6절).
//!
//! 주인: B4-1. B1은 등록 자리와 기동 순서 함수만 둔다.

use crate::core::Core;
use crate::error::CoreError;
use crate::registry::Registry;

/// 소켓을 열기 전에 `trash/` 아래 남은 삭제를 `delete.json`으로 판정해 마무리한다(spec/03 7.6절).
pub async fn recover(_core: &Core) -> Result<(), CoreError> {
    Ok(())
}

pub fn register(_r: &mut Registry) {}
