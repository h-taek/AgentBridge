//! 사용자 환경의 `PATH`에서 하니스를 찾는다.

use ergane_platform::env::{self, Program};

use crate::harness::Harness;

pub async fn find(harness: Harness) -> Option<Program> {
    env::find(&harness.to_string(), &*env::user_env().await)
}
