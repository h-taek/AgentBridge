//! 브라우저 탭 웹뷰의 순수 판정: 라벨·좌표·주소 검증과 탐색 가로채기. 웹뷰에 닿는 일은 `mod.rs`·`native.rs`가 한다.

use serde_json::Value;
use tauri::Url;

use crate::error::{AppError, AppResult};

/// 짚은 요소를 넘기는 탐색의 스킴(계획 4.4절). 짚기 스크립트가 `abpick://p?d=<JSON>`으로 이동을 시도한다.
pub const PICK_SCHEME: &str = "abpick";
/// 짚은 요소 JSON의 상한. 요소 텍스트는 화면에서 200자로 줄지만 원격 페이지가 보내는 값이라 백엔드도 막는다.
pub const MAX_PICK_BYTES: usize = 64 * 1024;
/// 탭 웹뷰 라벨의 앞부분. `lib.rs`의 `caller_allowed`가 메인이 아닌 웹뷰를 이 라벨로 알아본다.
pub const LABEL_PREFIX: &str = "browser-";
/// 앞 문서의 짚기 스크립트 크기 상한(번들된 picker.js는 수 KB다).
pub const MAX_SCRIPT_BYTES: usize = 1024 * 1024;

/// 탭 id → 웹뷰 라벨. 탭 id는 영문·숫자·`-`·`_`만 쓴다(Tauri 라벨 규칙).
pub fn label_of(id: &str) -> AppResult<String> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(format!("{LABEL_PREFIX}{id}"))
    } else {
        Err(AppError::invalid("탭 id는 영문·숫자·-·_ 64자까지다"))
    }
}

/// 라벨 → 탭 id. 브라우저 탭 웹뷰의 라벨이 아니면 `None`이다.
pub fn id_of(label: &str) -> Option<&str> {
    label.strip_prefix(LABEL_PREFIX).filter(|id| !id.is_empty())
}

/// 탭 자리의 사각형(메인 DOM의 논리 픽셀).
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Bounds {
    pub fn validate(&self) -> AppResult<()> {
        let finite = [self.x, self.y, self.width, self.height]
            .iter()
            .all(|v| v.is_finite());
        if finite
            && self.width >= 0.0
            && self.height >= 0.0
            && self.x.abs() < 1e6
            && self.y.abs() < 1e6
        {
            Ok(())
        } else {
            Err(AppError::invalid("웹뷰 사각형이 올바르지 않다"))
        }
    }
}

/// 주소 칸에서 온 주소. 웹 페이지(`http`·`https`)만 연다.
pub fn parse_web_url(text: &str) -> AppResult<Url> {
    let url =
        Url::parse(text).map_err(|e| AppError::invalid(format!("주소를 읽지 못했다: {e}")))?;
    match url.scheme() {
        "http" | "https" => Ok(url),
        other => Err(AppError::invalid(format!("{other}: 주소는 열 수 없다"))),
    }
}

/// 탭 웹뷰의 탐색 하나에 대한 판정.
#[derive(Debug, PartialEq)]
pub enum Navigation {
    /// 그대로 이동한다.
    Allow,
    /// 짚은 요소를 넘기는 가로채기. 이동은 취소하고 JSON을 받는다.
    Pick(Value),
    /// 짚은 요소 JSON이 상한을 넘었다. 이동은 취소하고 화면에 알린다.
    PickTooLarge,
    /// 이동을 취소한다.
    Deny,
}

/// 웹 페이지(`http`·`https`)와 빈 문서(`about:`)만 이동한다. `file:`·`tauri:`·`javascript:`·`blob:` 등은 취소해
/// 원격 페이지가 로컬 파일이나 앱 문서로 넘어가지 못하게 한다.
pub fn judge(url: &Url) -> Navigation {
    match url.scheme() {
        "http" | "https" | "about" => Navigation::Allow,
        PICK_SCHEME => pick_payload(url),
        _ => Navigation::Deny,
    }
}

/// `abpick://p?d=<JSON>`의 JSON. 크기 상한을 넘으면 `PickTooLarge`, JSON 객체가 아니면 `Deny`다.
fn pick_payload(url: &Url) -> Navigation {
    let Some((_, data)) = url.query_pairs().find(|(key, _)| key == "d") else {
        return Navigation::Deny;
    };
    if data.len() > MAX_PICK_BYTES {
        return Navigation::PickTooLarge;
    }
    match serde_json::from_str::<Value>(&data) {
        Ok(value @ Value::Object(_)) => Navigation::Pick(value),
        _ => Navigation::Deny,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    // 잡는 결함: 원격 페이지가 `file:`·앱 문서(`tauri:`·`http://localhost`가 아닌 앱 스킴)·`javascript:`로 이동해 로컬 자원에 닿는다.
    #[test]
    fn only_web_pages_and_blank_navigate() {
        for allowed in [
            "https://example.com/a?b=1",
            "http://127.0.0.1:8080/",
            "about:blank",
        ] {
            assert_eq!(judge(&url(allowed)), Navigation::Allow, "{allowed}");
        }
        for denied in [
            "file:///etc/passwd",
            "tauri://localhost/index.html",
            "javascript:alert(1)",
            "blob:https://example.com/x",
            "data:text/html,<p>x</p>",
            "ipc://localhost/browser_open",
            "mailto:a@b.c",
        ] {
            assert_eq!(judge(&url(denied)), Navigation::Deny, "{denied}");
        }
    }

    // 잡는 결함: 짚은 요소 JSON이 퍼센트 인코딩을 못 풀어 깨지거나, 객체가 아닌 값·상한 넘는 값이 앱으로 넘어간다.
    #[test]
    fn pick_navigation_carries_a_json_object_within_the_limit() {
        let payload = json!({ "ab": "pick", "el": { "text": "한글 & <b> 100%" } });
        let encoded: String = tauri::Url::parse_with_params(
            "abpick://p",
            &[("d", serde_json::to_string(&payload).unwrap())],
        )
        .unwrap()
        .into();
        assert_eq!(judge(&url(&encoded)), Navigation::Pick(payload));

        assert_eq!(judge(&url("abpick://p")), Navigation::Deny);
        assert_eq!(judge(&url("abpick://p?d=not-json")), Navigation::Deny);
        assert_eq!(judge(&url("abpick://p?d=%5B1%5D")), Navigation::Deny);
        let huge = "a".repeat(MAX_PICK_BYTES);
        let huge_json = format!("{{\"a\":\"{huge}\"}}");
        let huge_url = tauri::Url::parse_with_params("abpick://p", &[("d", huge_json)]).unwrap();
        assert_eq!(judge(&huge_url), Navigation::PickTooLarge);
    }

    // 잡는 결함: 탭 id의 특수문자가 라벨로 새어 다른 웹뷰(`main`)를 가리키거나, 브라우저 라벨이 아닌 것을 탭 id로 읽는다.
    #[test]
    fn labels_round_trip_and_reject_unsafe_ids() {
        assert_eq!(label_of("t-ab12").unwrap(), "browser-t-ab12");
        assert_eq!(id_of("browser-t-ab12"), Some("t-ab12"));
        assert_eq!(id_of("main"), None);
        assert_eq!(id_of("browser-"), None);
        for bad in ["", "a b", "../main", "main/../x", "a:b", &"x".repeat(65)] {
            assert!(label_of(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn bounds_and_urls_are_validated() {
        let ok = Bounds {
            x: 10.0,
            y: 20.0,
            width: 300.0,
            height: 200.0,
        };
        assert!(ok.validate().is_ok());
        assert!(Bounds { width: -1.0, ..ok }.validate().is_err());
        assert!(Bounds { x: f64::NAN, ..ok }.validate().is_err());
        assert!(
            Bounds {
                height: f64::INFINITY,
                ..ok
            }
            .validate()
            .is_err()
        );

        assert!(parse_web_url("https://example.com").is_ok());
        assert!(parse_web_url("file:///etc/hosts").is_err());
        assert!(parse_web_url("example.com").is_err());
    }
}
