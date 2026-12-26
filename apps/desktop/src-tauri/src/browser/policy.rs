//! 브라우저 탭 웹뷰의 순수 판정: 라벨·좌표·주소 검증과 탐색 가로채기. 웹뷰에 닿는 일은 `mod.rs`·`native.rs`가 한다.

use tauri::Url;

use crate::error::{AppError, AppResult};

/// 탭 웹뷰 라벨의 앞부분. `lib.rs`의 `caller_allowed`가 메인이 아닌 웹뷰를 이 라벨로 알아본다.
pub const LABEL_PREFIX: &str = "browser-";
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
    let url = Url::parse(text).map_err(|e| {
        AppError::invalid(format!("주소를 읽지 못했다: {e}")).with_text("browser.bad-address", [])
    })?;
    match url.scheme() {
        "http" | "https" => Ok(url),
        other => Err(AppError::invalid(format!("{other}: 주소는 열 수 없다"))
            .with_text("browser.bad-address", [])),
    }
}

/// 문서 안 링크에서 온 주소 중 시스템이 열 것: 웹 페이지(`http`·`https`)와 메일(`mailto`)만이다. `file:`·`javascript:` 등은 거절한다.
pub fn parse_external_url(text: &str) -> AppResult<Url> {
    let url = Url::parse(text).map_err(|e| {
        AppError::invalid(format!("주소를 읽지 못했다: {e}")).with_text("browser.bad-address", [])
    })?;
    match url.scheme() {
        "http" | "https" | "mailto" => Ok(url),
        other => Err(AppError::invalid(format!("{other}: 주소는 열 수 없다"))
            .with_text("browser.bad-address", [])),
    }
}

/// 탭 웹뷰의 탐색 하나에 대한 판정.
#[derive(Debug, PartialEq)]
pub enum Navigation {
    /// 그대로 이동한다.
    Allow,
    /// 이동을 취소한다.
    Deny,
}

/// 웹 페이지(`http`·`https`)와 빈 문서(`about:`)만 이동한다. `file:`·`tauri:`·`javascript:`·`blob:` 등은 취소해
/// 원격 페이지가 로컬 파일이나 앱 문서로 넘어가지 못하게 한다.
pub fn judge(url: &Url) -> Navigation {
    match url.scheme() {
        "http" | "https" | "about" => Navigation::Allow,
        _ => Navigation::Deny,
    }
}

/// 탭 웹뷰의 User-Agent: 엔진의 기본 문자열(`default`) 뒤에 Safari가 붙이는 꼬리 `Version/<Safari 버전> Safari/<AppleWebKit 번호>`를 더한다.
/// macOS 웹뷰(WKWebView)는 앱이 정하지 않으면 이 꼬리 없이 보내서, 브라우저를 가려 보내는 사이트(구글 검색 등)가 옛 페이지를 준다.
/// 기본 문자열에 이미 `Safari/`가 있거나 AppleWebKit 번호가 없으면 바꾸지 않는다(`None`, 엔진 기본값을 그대로 쓴다).
pub fn with_safari_tail(default: &str, safari_version: &str) -> Option<String> {
    if default.contains(" Safari/") || safari_version.is_empty() {
        return None;
    }
    let webkit = default
        .split_whitespace()
        .find_map(|t| t.strip_prefix("AppleWebKit/"))?;
    Some(format!(
        "{default} Version/{safari_version} Safari/{webkit}"
    ))
}

/// 이동 실패 알림 중 '페이지를 열 수 없음' 화면으로 보일 것(spec/02 6.3절). 사용자가 멈추거나 다른 이동에 밀려 취소된 것
/// (`NSURLErrorCancelled` −999), 탐색 정책이 막은 것(`WebKitErrorFrameLoadInterruptedByPolicyChange` 102 — `file:`
/// 막기·내려받기), 플러그인이 맡은 것(203·204)은 실패가 아니다.
pub fn is_load_failure(domain: &str, code: i64) -> bool {
    !matches!(
        (domain, code),
        ("NSURLErrorDomain", -999) | ("WebKitErrorDomain", 102 | 203 | 204)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    // 잡는 결함: 사용자가 멈추거나 다른 링크를 눌러 취소된 이동, `file:` 막기 같은 정책 차단이 '페이지를 열 수 없음'
    // 화면을 띄우거나, 진짜 연결 실패가 화면 없이 버려진다(spec/02 6.3절). 코드 값은 Apple NSURLError·WebKitErrorDomain 문서.
    #[test]
    fn cancelled_and_policy_blocked_loads_are_not_failures() {
        assert!(!is_load_failure("NSURLErrorDomain", -999));
        assert!(!is_load_failure("WebKitErrorDomain", 102));
        assert!(is_load_failure("NSURLErrorDomain", -1009));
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
            "abpick://p?d=%7B%7D",
            "abfocus://f",
        ] {
            assert_eq!(judge(&url(denied)), Navigation::Deny, "{denied}");
        }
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

    // 잡는 결함: 문서 안 링크가 `file:`·`javascript:`·앱 스킴을 시스템에 열게 해 로컬 파일이나 다른 앱이 실행된다.
    #[test]
    fn only_web_and_mail_links_are_opened_by_the_system() {
        for ok in [
            "https://example.com/a?b=1#c",
            "http://127.0.0.1:8080/",
            "mailto:a@b.c",
        ] {
            assert!(parse_external_url(ok).is_ok(), "{ok}");
        }
        for bad in [
            "file:///etc/hosts",
            "javascript:alert(1)",
            "tauri://localhost/",
            "x-apple.systempreferences:",
            "docs/a.md",
            "",
        ] {
            assert!(parse_external_url(bad).is_err(), "{bad}");
        }
    }

    // 잡는 결함: macOS 웹뷰 기본 문자열에 Safari 꼬리를 붙이지 않거나 AppleWebKit 번호를 잘못 옮겨 구글 등이 옛 페이지를 주거나,
    // 이미 꼬리가 있는 엔진(앞으로의 OS)에 한 번 더 붙인다. 기대값은 Safari 26의 실제 User-Agent 형식이다.
    #[test]
    fn appends_the_safari_tail_once() {
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";
        assert_eq!(
            with_safari_tail(mac, "26.2").as_deref(),
            Some(
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.2 Safari/605.1.15"
            )
        );
        assert_eq!(
            with_safari_tail(&format!("{mac} Version/26.2 Safari/605.1.15"), "26.2"),
            None
        );
    }
}
