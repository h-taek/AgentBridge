//! 운영체제에 묶인 기본 동작(spec/03 15절). 모듈마다 부르는 쪽이 보는 함수와 타입은 하나이고 구현은 `mac.rs`와 `win.rs`로 나뉜다.
//! 여기에는 방법만 둔다. 무엇을 언제 하고 얼마나 기다릴지는 부르는 쪽이 정한다.

pub mod env;
pub mod fs;
pub mod ipc;
pub mod net;
pub mod os;
pub mod path;
pub mod process;
pub mod random;
pub mod shell;
#[cfg(feature = "testing")]
pub mod testing;
#[cfg(windows)]
mod win;
