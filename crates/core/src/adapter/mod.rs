//! 하니스별 가용성 확인과 실행 계획(`SpawnPlan`), 띄울 때 훅·스킬·규칙 설치와 지시문 생성(spec/03 3.4·7.2절).
//!
//! 주인: B3-2. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
