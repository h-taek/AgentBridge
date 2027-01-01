//! 데스크톱 앱에서만 쓰는 운영체제 기능(spec/03 15.2절): 창, 웹뷰, 키 입력, 파일 저장, 모바일 도구, 업데이트 적용. core와 함께 쓰는 것은
//! `ergane_platform`에 있다.
//!
//! `mac`과 `win`은 이름과 모양이 같은 함수를 둔다. 부르는 쪽은 어느 운영체제인지 묻지 않는다.

#[cfg_attr(windows, path = "win/mod.rs")]
#[cfg_attr(not(windows), path = "mac/mod.rs")]
mod imp;

pub use imp::*;
