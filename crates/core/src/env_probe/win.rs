//! 사용자 환경의 `PATH`에서 하니스를 찾는다.

use std::path::PathBuf;

use ergane_platform::env;

use crate::harness::Harness;

/// `node`로 띄워야 하는 껍데기는 아직 찾지 못한 것으로 본다.
pub async fn find(harness: Harness) -> Option<PathBuf> {
    let program = env::find(&harness.to_string(), &*env::user_env().await)?;
    program.lead.is_empty().then_some(program.exe)
}
