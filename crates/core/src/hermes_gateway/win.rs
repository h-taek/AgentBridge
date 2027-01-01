use std::path::{Path, PathBuf};

use ergane_platform::path;

/// 제어 pipe의 이름. Hermes가 링크를 푼 홈 경로를 소문자로 바꿔 계산한다. 떠 있지 않으면 붙지 못한다.
pub fn control_socket(home: &Path) -> Option<PathBuf> {
    let real = path::real(home).unwrap_or_else(|_| path::normal(home));
    let text = path::native(&real).to_string_lossy().to_lowercase();
    let hash = crate::workspace_id::digest_hex(&text, 16);
    Some(format!(r"\\.\pipe\hermes-gateway-{hash}").into())
}

/// 가짜 gateway가 받을 통로.
#[cfg(test)]
pub fn listen_at(home: &Path) -> PathBuf {
    control_socket(home).unwrap()
}

/// 이름이 홈의 길이와 관계없어 `listen_at`과 같다.
#[cfg(test)]
pub fn listen_elsewhere(home: &Path, _dir: &Path) -> PathBuf {
    listen_at(home)
}
