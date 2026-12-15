//! 하니스별 transcript 리더, 증분 읽기, 턴 마감 공통 규칙, 결정적 턴 id, `TurnEvents` 구현(spec/03 3.5·8.1절).
//!
//! 주인: B2-2. B1은 등록 자리와 기동 순서 함수만 둔다.

use crate::core::Core;
use crate::registry::Registry;

/// 소켓을 연 뒤 비동기로 돈다: `sessions::recover`가 닫은 세션들의 transcript를 한 번 읽어 완료된 턴을 따라잡는다
/// (spec/03 2.3절).
pub async fn catch_up(_core: Core) {}

pub fn register(_r: &mut Registry) {}
