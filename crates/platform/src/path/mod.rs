//! 경로의 모양(spec/03 15.3절). 코드 안과 저장 파일, 메시지는 모두 `/`로 쓴 모양 하나다: `C:/Users/…`(드라이브 글자는 대문자),
//! `//서버/공유/…`, macOS는 그대로. 운영체제에서 받은 경로는 들어오는 자리에서 `real`이나 `normal`로 바꾸고, 운영체제의 도구에 넘길
//! 때만 `native`로 되돌린다.

use std::io;
use std::path::{Path, PathBuf};

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;
#[cfg(any(windows, test))]
mod text;

/// 링크를 풀고 디스크에 적힌 대소문자로 맞춘 절대 경로. 없는 경로면 실패다. 이름의 글자(NFC · NFD)는 바꾸지 않는다.
pub fn real(path: &Path) -> io::Result<PathBuf> {
    imp::real(path)
}

/// 디스크를 보지 않고 글자로만 정리한 절대 경로(`.` · `..` · 겹친 구분자). 상대 경로는 지금 작업 폴더에서 잇는다.
pub fn normal(path: &Path) -> PathBuf {
    imp::normal(path)
}

/// 운영체제의 도구와 자식의 작업 폴더에 넘길 모양.
pub fn native(path: &Path) -> PathBuf {
    imp::native(path)
}

/// 저장하고 메시지에 싣는 글. `Path::join`이 Windows에서 넣는 `\`도 `/`로 맞춘다. macOS는 NFC로 맞추고, Windows는 풀어 쓴 한글과 합친
/// 한글이 다른 파일이라 이름의 글자를 있는 그대로 둔다.
pub fn stored(path: &Path) -> String {
    imp::stored(path)
}

/// 이 운영체제가 이름으로 받지 않는 까닭. `/`와 NUL, `.` · `..`은 어디서나 안 되므로 부르는 쪽이 본다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    /// 쓸 수 없는 글자.
    Character(char),
    /// 장치의 이름(`CON` · `NUL` 등). 확장자가 붙어도 같다.
    Reserved,
    /// 끝의 점이나 공백.
    End,
}

/// 파일이나 폴더의 이름(경로의 한 마디)으로 쓸 수 없으면 그 까닭.
pub fn name_error(name: &str) -> Option<NameError> {
    imp::name_error(name)
}

/// 쓸 수 없는 글자를 `-`로 바꾼 이름.
pub fn clean_name(name: &str) -> String {
    imp::clean_name(name)
}
