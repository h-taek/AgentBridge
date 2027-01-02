//! 탭 웹뷰의 User-Agent와 화면 색상.

use serde_json::json;

use super::super::View;
use super::cdp;
use crate::browser::emulation::Scheme;

/// 휴대폰 흉내에 쓰는 Safari의 것. Windows에는 읽어 올 Safari가 없다.
pub const IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1";

/// `user_agent`가 없으면 엔진의 기본값으로 돌아간다.
pub fn apply(view: View, user_agent: Option<String>, scheme: Scheme) {
    let scheme = match scheme {
        Scheme::System => "",
        Scheme::Light => "light",
        Scheme::Dark => "dark",
    };
    let media = json!({ "features": [{ "name": "prefers-color-scheme", "value": scheme }] });
    cdp::tell(&view, "Emulation.setEmulatedMedia", media);
    let agent = json!({ "userAgent": user_agent.unwrap_or_default() });
    cdp::tell(&view, "Emulation.setUserAgentOverride", agent);
}
