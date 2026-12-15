//! 세션 생성·열기·이어 열기·닫기·이름, 목록 정렬과 트리, 활동 판정, `session.*`, `RunningSessions` 구현
//! (spec/03 3.4·7.1~7.5절).
//!
//! 주인: B3-2. B1은 등록 자리와 기동 순서 함수만 둔다.

use crate::core::Core;
use crate::error::CoreError;
use crate::registry::Registry;

/// 소켓을 열기 전에 `closedAt`이 없는 세션을 모두 닫힌 것으로 기록한다(`closedAt` = 뜬 시각, spec/03 2.3절).
pub async fn recover(_core: &Core) -> Result<(), CoreError> {
    Ok(())
}

pub fn register(_r: &mut Registry) {}
