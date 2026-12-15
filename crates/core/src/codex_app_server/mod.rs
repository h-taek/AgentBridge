//! `codex app-server` JSON-RPC 대화(`initialize` → `initialized` → 요청)(spec/03 3.1절).
//!
//! 주인: B2-5. B1은 등록 자리만 둔다.

use crate::registry::Registry;

pub fn register(_r: &mut Registry) {}
