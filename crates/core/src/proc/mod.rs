//! 자식 프로세스 실행 공용 도우미(줄 단위 읽기, 시한, SIGTERM 뒤 1초 SIGKILL)(spec/03 3.1절).
//!
//! 주인: B2-5. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
