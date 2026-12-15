//! 홈 자체와 하니스 전역 폴더를 워크스페이스로 쓰지 못하게 막는다(spec/03 3.3절).
//!
//! 주인: B2-1. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
