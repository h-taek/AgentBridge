//! 브라우저 탭의 WebView2.
//!
//! 이 아래의 것은 모두 메인 스레드에서 부른다. `unsafe`는 `View`가 살아 있는 웹뷰라는 데 기댄다.
mod cdp;
pub mod dialog;
pub mod emulation;
pub mod files;
pub mod input;
pub mod layer;
pub mod native;
pub mod popup;
pub mod stage;
pub mod world;
