//! 서브 띄우기 순서, 이름 발급, 정리·고아 worktree 청소, `agent …`·`session new` 명령, `SubagentOps` 구현(spec/03 3.7절).
//!
//! 주인: B4-1. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
