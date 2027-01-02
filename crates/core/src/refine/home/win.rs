use std::fs;
use std::io;
use std::path::Path;

/// agy의 로그인은 자격 증명 관리자에 있고, 그것은 홈과 무관하다.
pub fn share_credentials(_home: &Path, _dir: &Path) -> io::Result<()> {
    Ok(())
}

/// 폴더를 통째로 지울 때 읽기 전용 표시를 보지 않는다.
pub fn make_writable(_path: &Path, _meta: &fs::Metadata) -> io::Result<()> {
    Ok(())
}
