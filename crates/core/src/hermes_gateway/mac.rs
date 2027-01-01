use std::path::{Path, PathBuf};

/// 제어 소켓 경로. 홈 경로가 길면 Hermes가 다른 곳에 만들고 그 경로를 `gateway.sock.path`에 적는다.
pub fn control_socket(home: &Path) -> Option<PathBuf> {
    let direct = home.join("gateway.sock");
    if direct.exists() {
        return Some(direct);
    }
    let pointer = std::fs::read_to_string(home.join("gateway.sock.path")).ok()?;
    Some(PathBuf::from(pointer.trim())).filter(|p| p.is_absolute())
}
