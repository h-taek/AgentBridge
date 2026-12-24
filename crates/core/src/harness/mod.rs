//! `Harness`(claude·codex·agy·opencode), 표시 이름, 하니스 전역 폴더 위치(spec/03 3.1절).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::paths::HomeEnv;
use crate::registry::Registry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    Claude,
    Codex,
    Agy,
    Opencode,
}

impl Harness {
    /// 화면과 폴링이 도는 순서.
    pub const ALL: [Harness; 4] = [
        Harness::Claude,
        Harness::Codex,
        Harness::Agy,
        Harness::Opencode,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
            Harness::Agy => "agy",
            Harness::Opencode => "opencode",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Harness::Claude => "Claude",
            Harness::Codex => "Codex",
            Harness::Agy => "Antigravity",
            Harness::Opencode => "OpenCode",
        }
    }

    pub fn parse(s: &str) -> Option<Harness> {
        match s {
            "claude" => Some(Harness::Claude),
            "codex" => Some(Harness::Codex),
            "agy" => Some(Harness::Agy),
            "opencode" => Some(Harness::Opencode),
            _ => None,
        }
    }

    /// 하니스의 사용자 전역 폴더: claude `$CLAUDE_CONFIG_DIR` 또는 `~/.claude`,
    /// codex `$CODEX_HOME` 또는 `~/.codex`, agy `~/.gemini`, opencode `~/.config/opencode`.
    pub fn global_dir(self, home: &HomeEnv) -> PathBuf {
        match self {
            Harness::Claude => home.claude_dir(),
            Harness::Codex => home.codex_dir(),
            Harness::Agy => home.gemini_dir(),
            Harness::Opencode => home.opencode_dir(),
        }
    }
}

impl std::fmt::Display for Harness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

pub fn register(_r: &mut Registry) {}
