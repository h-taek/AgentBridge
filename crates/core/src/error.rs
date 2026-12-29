//! 오류 `CoreError { kind, message }`. 메시지 규약의 `error.data.kind`(spec/03 5.1절)와 1:1이다.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::protocol::{CloseReason, Text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
pub enum ErrorKind {
    VersionMismatch,
    ProtocolMismatch,
    NotAllowed,
    NotFound,
    Busy,
    Closing,
    Invalid,
    Failed,
    /// `core.replace`의 `expectedSessions`가 지금 도는 세션 수와 다르다(spec/03 2.2절).
    SessionsChanged,
}

impl ErrorKind {
    /// JSON-RPC `error.code`. 인자 오류는 표준 `-32602`, 나머지 도메인 오류는 `-32000`이다.
    pub fn rpc_code(self) -> i32 {
        match self {
            ErrorKind::Invalid => -32602,
            _ => -32000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct CoreError {
    pub kind: ErrorKind,
    pub message: String,
    /// `version-mismatch`의 core 버전.
    pub core_version: Option<String>,
    /// `version-mismatch`·`sessions-changed`의 도는 세션 수.
    pub running_sessions: Option<u32>,
    /// `hello`가 받은 `closing`의 이유(`replace`·`idle`). 다른 오류에는 없다.
    pub close_reason: Option<CloseReason>,
    /// 화면이 보일 문구(spec/03 5.1절). 없으면 화면은 종류에 맞는 공통 문장을 보인다.
    pub text: Option<Text>,
}

impl CoreError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            core_version: None,
            running_sessions: None,
            close_reason: None,
            text: None,
        }
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Invalid, message)
    }
    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Failed, message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::NotFound, message)
    }
    pub fn busy(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Busy, message)
    }
    pub fn not_allowed(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::NotAllowed, message)
    }
    pub fn closing() -> Self {
        Self::new(ErrorKind::Closing, "core가 내려가는 중이다").with_text("kind.closing", [])
    }
    pub fn with_text<const N: usize>(mut self, code: &str, args: [(&str, String); N]) -> Self {
        self.text = Some(Text::new(code, args));
        self
    }
    /// 내려가는 이유를 싣는다(`hello`의 `closing`).
    pub fn with_close_reason(mut self, r: CloseReason) -> Self {
        self.close_reason = Some(r);
        self
    }
    pub fn with_running_sessions(mut self, n: u32) -> Self {
        self.running_sessions = Some(n);
        self
    }
    pub fn with_core_version(mut self, v: impl Into<String>) -> Self {
        self.core_version = Some(v.into());
        self
    }
}

impl From<std::io::Error> for CoreError {
    fn from(e: std::io::Error) -> Self {
        CoreError::failed(e.to_string()).with_text("detail", [("detail", e.to_string())])
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(e: serde_json::Error) -> Self {
        CoreError::failed(e.to_string())
    }
}
