//! worktree 생성·정리, 임시 인덱스 diff, `apply --check` 뒤 얹기, 격리 안내문(spec/03 3.7절).
//!
//! 주인: B4-1. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
