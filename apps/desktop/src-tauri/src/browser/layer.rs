//! 앱 화면과 그 아래 브라우저 탭 웹뷰의 자리(spec/03 15.6절). 하는 일은 `platform::browser::layer`에 있다.

use serde::Deserialize;

/// 화면이 알리는 흐림 판 자리(메인 CSS px). `corners`는 둥글릴 모서리: 1 왼쪽 위, 2 오른쪽 위, 4 왼쪽 아래, 8 오른쪽 아래.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
pub struct Glass {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub radius: f64,
    pub corners: u8,
}

/// 메인 CSS px 사각형 안에 점이 있는가.
pub fn contains(rects: &[[f64; 4]], x: f64, y: f64) -> bool {
    rects
        .iter()
        .any(|r| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3])
}

pub use crate::platform::browser::layer::{
    focus_main, give_back_keyboard, install, remove_host, set_overlays, sink,
};

#[cfg(test)]
mod tests {
    use super::contains;

    // 잡는 결함: 위에 뜬 면 자리 판정이 x · y를 바꿔 보거나 가장자리를 잘못 넣어, 면을 누른 클릭이 아래 탭 웹뷰로 새거나 면 밖
    // 클릭이 앱 화면에 막힌다. 사각형은 [x, y, 폭, 높이]이고 왼쪽 · 위 변은 안, 오른쪽 · 아래 변은 밖이다.
    #[test]
    fn a_point_is_on_an_overlay_only_inside_its_rect() {
        let rects = [[100.0, 50.0, 200.0, 30.0]];
        assert!(contains(&rects, 100.0, 50.0));
        assert!(contains(&rects, 299.0, 79.0));
        assert!(!contains(&rects, 300.0, 60.0));
        assert!(!contains(&rects, 150.0, 80.0));
        assert!(!contains(&rects, 60.0, 150.0));
    }
}
