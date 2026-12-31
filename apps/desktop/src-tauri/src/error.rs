//! 백엔드 명령의 오류 하나. 프런트는 `{ kind, message, text?, data? }`를 받는다(계획 3.1절).
//!
//! `kind`는 core 오류 종류(spec/03 5.1절, `sessions-changed` 포함) + `timeout` · `disconnected` · `unavailable` +
//! 백엔드 오류 `io` · `conflict` · `not-found` · `invalid` · `tool-missing` · `outside-root`다.
//! core 오류는 종류 문자열을 그대로 싣기 때문에 `kind`는 문자열이다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const IO: &str = "io";
pub const CONFLICT: &str = "conflict";
pub const NOT_FOUND: &str = "not-found";
pub const INVALID: &str = "invalid";
pub const TOOL_MISSING: &str = "tool-missing";
pub const OUTSIDE_ROOT: &str = "outside-root";
pub const TIMEOUT: &str = "timeout";
pub const DISCONNECTED: &str = "disconnected";
pub const UNAVAILABLE: &str = "unavailable";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppError {
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Box<Text>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// 화면이 자기 표시 언어로 만들 문구(spec/03 5.1절). `code`의 문장은 `packages/ui/src/messages`에 있다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub code: String,
    pub args: BTreeMap<String, String>,
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn new(kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
            text: None,
            data: None,
        }
    }

    pub fn with_text<const N: usize>(mut self, code: &str, args: [(&str, String); N]) -> Self {
        self.text = Some(Box::new(Text {
            code: code.to_owned(),
            args: args.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        }));
        self
    }

    /// 외부 도구나 운영체제가 낸 글. 옮기지 않고 그대로 보인다.
    pub fn external(kind: impl Into<String>, message: impl Into<String>) -> Self {
        let message = message.into();
        Self::new(kind, message.clone()).with_text("detail", [("detail", message)])
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(INVALID, message)
    }

    pub fn tool_missing(tool: &str) -> Self {
        Self::new(TOOL_MISSING, format!("{tool}을(를) 찾을 수 없다"))
            .with_text("tool.missing", [("tool", tool.to_owned())])
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        let kind = if e.kind() == std::io::ErrorKind::NotFound {
            NOT_FOUND
        } else {
            IO
        };
        Self::external(kind, e.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        Self::invalid(e.to_string())
    }
}
