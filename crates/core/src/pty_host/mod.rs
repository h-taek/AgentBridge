//! `PtyHost`·`PtyHandle` 구현: PTY 띄우기, 출력 → `replay.log`·가상 터미널·seq, 입력, 크기, 종료 순서(spec/03 3.4·7.4절).
//!
//! 주인: B3-1. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
