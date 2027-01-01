use std::path::{Path, PathBuf};

use ergane_platform::path;

/// 제어 pipe의 이름. Hermes가 링크를 푼 홈 경로를 소문자로 바꿔 계산한다. 떠 있지 않으면 붙지 못한다.
pub fn control_socket(home: &Path) -> Option<PathBuf> {
    let real = path::real(home).unwrap_or_else(|_| path::normal(home));
    let text = path::native(&real).to_string_lossy().to_lowercase();
    let hash = crate::workspace_id::digest_hex(&text, 16);
    Some(format!(r"\\.\pipe\hermes-gateway-{hash}").into())
}
