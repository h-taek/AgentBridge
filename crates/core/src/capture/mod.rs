//! 훅 신호를 받아 세션 id 확정, 턴 시작·종료 표시, 훅 오류 기록, `hook.event`(spec/03 3.4·10.3절).
//!
//! 주인: B3-2. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
