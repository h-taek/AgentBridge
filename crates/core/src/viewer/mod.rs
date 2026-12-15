//! `127.0.0.1` 정적 서버, 경로 검사, 줄 번호 도장, 짚기 스크립트(`crate::assets::PICKER_JS`) 서빙, 내보낸 파일 감시, `viewer.*`(spec/03 3.10절).
//!
//! 주인: B2-6. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
