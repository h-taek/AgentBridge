//! 읽기·기억·진단 명령(`context`·`turns`·`memory …`·`status`). 분배는 `crate::cli_dispatch`가 한다.
//!
//! 주인: B4-2. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
