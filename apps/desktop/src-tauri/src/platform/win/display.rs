//! 모니터와 스크롤 막대.

/// 웹뷰를 만들 때 정한다(`window::SCROLL_BARS`).
pub fn use_overlay_scrollbars() {}

/// WebView2는 창이 다른 모니터로 가면 스스로 다시 그린다.
pub fn on_change(_changed: impl Fn() + 'static) {}
