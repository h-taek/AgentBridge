//! `workspace.json`(워크스페이스 메타 + 세션 명부)의 유일한 읽기·쓰기. `SessionDirectory` 구현, `host.workspaces.set`·`workspace.rename`(spec/03 3.3절).
//!
//! 주인: B2-1. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
