//! 탭 웹뷰의 상태와 이동 알림. 웹뷰에 직접 닿는 일은 `platform::browser::native`에 있다.

use serde::Serialize;

/// 웹뷰의 지금 상태(주소 칸·단추 상태·제목).
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PageState {
    pub url: Option<String>,
    pub title: String,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub loading: bool,
    /// 불러온 정도 0~1(WKWebView `estimatedProgress`). 주소 칸 아래 진행 막대가 따른다.
    pub progress: f64,
}

/// 탭 웹뷰의 메인 프레임 이동 알림(WKNavigationDelegate는 메인 프레임 이동만 알린다).
#[derive(Debug, Clone, PartialEq)]
pub enum NavSignal {
    /// 이동을 시작했다(`didStartProvisionalNavigation`).
    Started,
    /// 이동이 실패했다(`didFailProvisionalNavigation`·`didFailNavigation`). 실패로 볼지는 `policy::is_load_failure`가 가른다.
    Failed {
        domain: String,
        code: i64,
        message: String,
        url: Option<String>,
    },
}

/// 알림을 받는 곳: (WKWebView 포인터 값, 알림). 어느 탭 웹뷰인지는 받는 쪽이 포인터로 찾는다(메인 웹뷰도 같은 위임 클래스를 쓴다).
pub type NavSink = Box<dyn Fn(usize, NavSignal) + Send + Sync>;

/// 탭 웹뷰에 쓸 User-Agent. 없으면 엔진의 기본값을 쓴다.
pub struct Agents {
    pub desktop: Option<String>,
    /// 휴대폰 흉내에 쓸 것.
    pub mobile: Option<String>,
}
