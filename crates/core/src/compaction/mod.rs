//! 압축 트리거, 수동 요약, 메모리 초기화, `context.*`, `CompactionTrigger` 구현(spec/03 3.5·8.2·8.4절).
//!
//! 주인: B3-3. B1은 등록 자리와 기동 순서 함수만 둔다.

use crate::core::Core;
use crate::error::CoreError;
use crate::registry::Registry;

/// 소켓을 열기 전에 워크스페이스마다 `compaction.json`이 있으면 커밋을 끝까지 하고, 없으면 남은
/// `ir.json.next`·`.staging`을 지운다(spec/03 8.4절).
pub async fn recover(_core: &Core) -> Result<(), CoreError> {
    Ok(())
}

pub fn register(_r: &mut Registry) {}
