//! 탭 자리와 뷰포트 흉내의 프레임 계산 및 네이티브 설정.
use super::policy::Bounds;
use crate::error::{AppError, AppResult};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emulation {
    pub size: Option<(u32, u32)>,
    pub mobile: bool,
    pub scheme: Scheme,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scheme {
    System,
    Light,
    Dark,
}
impl Scheme {
    pub fn parse(s: &str) -> AppResult<Self> {
        match s {
            "system" => Ok(Self::System),
            "light" => Ok(Self::Light),
            "dark" => Ok(Self::Dark),
            _ => Err(AppError::invalid("알 수 없는 화면 색상이다")),
        }
    }
}
impl Emulation {
    pub fn new(
        width: Option<u32>,
        height: Option<u32>,
        mobile: bool,
        scheme: &str,
    ) -> AppResult<Self> {
        let size = match (width, height) {
            (None, None) => None,
            (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
            _ => return Err(AppError::invalid("뷰포트 크기가 올바르지 않다")),
        };
        Ok(Self {
            size,
            mobile,
            scheme: Scheme::parse(scheme)?,
        })
    }
    /// 웹뷰 자리와 페이지 배율. `site`는 사이트별 배율이다. 크기를 정했으면 페이지가 보는 크기(CSS 픽셀)는 늘 그 크기이고, 탭보다
    /// 크면 비율을 지켜 줄여 보인다. 사이트별 배율도 보이는 크기만 바꾼다. 자리의 폭은 점에, 높이는 레티나 픽셀에 맞춘다.
    pub fn place(self, bounds: Bounds, site: f64) -> (Bounds, f64) {
        let Some((w, h)) = self.size.map(|(w, h)| (w as f64, h as f64)) else {
            return (bounds, site);
        };
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return (bounds, site);
        }
        let fit = site.min(bounds.width / w).min(bounds.height / h);
        let width = (w * fit + 1e-6).floor().max(1.0);
        let zoom = width / w;
        let height = (h * zoom * 2.0).ceil() / 2.0;
        let frame = Bounds {
            x: bounds.x + (bounds.width - width) / 2.0,
            y: bounds.y + (bounds.height - height) / 2.0,
            width,
            height,
        };
        (frame, zoom)
    }
}

pub use crate::platform::browser::emulation::apply;

#[cfg(test)]
mod tests {
    use super::*;
    fn bounds() -> Bounds {
        Bounds {
            x: 10.0,
            y: 20.0,
            width: 800.0,
            height: 600.0,
        }
    }
    // 잡는 결함: 작은 기기 화면이 탭 자리 가운데 놓이지 않는다.
    #[test]
    fn centers_smaller_viewport() {
        assert_eq!(
            Emulation::new(Some(300), Some(400), false, "system")
                .unwrap()
                .place(bounds(), 1.0),
            (
                Bounds {
                    x: 260.0,
                    y: 120.0,
                    width: 300.0,
                    height: 400.0
                },
                1.0
            )
        );
    }
    // 잡는 결함: 탭보다 큰 화면이 탭 밖을 가리거나, 페이지가 정한 폭 대신 탭 폭으로 배치된다. 사이트별 배율이 정한 폭을 바꾼다.
    // 반응형에서 탭 크기와 사이트별 배율이 복구되지 않는다.
    #[test]
    fn shrinks_large_viewport_and_restores_responsive() {
        let large = Emulation::new(Some(1600), Some(900), false, "system").unwrap();
        let shrunk = Bounds {
            x: 10.0,
            y: 95.0,
            width: 800.0,
            height: 450.0,
        };
        for site in [1.0, 1.25] {
            let (frame, zoom) = large.place(bounds(), site);
            assert_eq!(frame, shrunk);
            assert_eq!((frame.width / zoom).floor(), 1600.0);
        }
        assert_eq!(
            Emulation::new(None, None, false, "system")
                .unwrap()
                .place(bounds(), 1.25),
            (bounds(), 1.25)
        );
    }
}
