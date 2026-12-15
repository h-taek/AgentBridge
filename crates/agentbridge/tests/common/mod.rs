//! 실행 파일 시험 도우미: 임시 HOME으로 `agentbridge`를 띄우고 신원·하니스 폴더 변수를 지운다(plan 2.1절).
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

pub const BIN: &str = env!("CARGO_BIN_EXE_agentbridge");

/// 지우는 환경 변수.
const CLEARED_ENV: &[&str] = &[
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "CODEX_THREAD_ID",
    "ANTIGRAVITY_CONVERSATION_ID",
    "AGENTBRIDGE_WS_DIR",
    "AGENTBRIDGE_WS_SESSION",
    "AGENTBRIDGE_CLI",
];

/// `HOME`만 임시 폴더로 둔 `agentbridge` 명령.
pub fn command(home: &Path) -> Command {
    command_at(Path::new(BIN), home)
}

/// `exe`를 실행하는 `command`.
pub fn command_at(exe: &Path, home: &Path) -> Command {
    let mut c = Command::new(exe);
    for (k, _) in std::env::vars() {
        if k.starts_with("AGENTBRIDGE_") {
            c.env_remove(k);
        }
    }
    for k in CLEARED_ENV {
        c.env_remove(k);
    }
    c.env("HOME", home);
    c
}

/// 빌드한 실행 파일을 임시 HOME의 설치본 자리(`~/agentbridge/bin/agentbridge`)에 복사하고 그 경로를 돌려준다.
pub fn install_into(home: &Path) -> std::path::PathBuf {
    let dst = home.join("agentbridge/bin/agentbridge");
    std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
    std::fs::copy(BIN, &dst).unwrap();
    dst
}

/// `/tmp` 아래 임시 HOME(소켓 경로 길이 한도 안).
pub fn temp_home() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("ab")
        .tempdir_in("/tmp")
        .unwrap()
}
