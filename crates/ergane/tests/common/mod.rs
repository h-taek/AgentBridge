//! 실행 파일 시험 도우미: 임시 HOME으로 `ergane`를 띄우고 신원·하니스 폴더 변수를 지운다(plan 2.1절).
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

pub const BIN: &str = env!("CARGO_BIN_EXE_ergane");

/// 지우는 환경 변수.
pub const CLEARED_ENV: &[&str] = &[
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "CODEX_THREAD_ID",
    "ANTIGRAVITY_CONVERSATION_ID",
    "CLAUDE_CODE_ENTRYPOINT",
    "ERGANE_WS_DIR",
    "ERGANE_WS_SESSION",
    "ERGANE_CLI",
];

/// `HOME`만 임시 폴더로 둔 `ergane` 명령.
pub fn command(home: &Path) -> Command {
    command_at(Path::new(BIN), home)
}

/// `exe`를 실행하는 `command`.
pub fn command_at(exe: &Path, home: &Path) -> Command {
    let mut c = Command::new(exe);
    for (k, _) in std::env::vars() {
        if k.starts_with("ERGANE_") {
            c.env_remove(k);
        }
    }
    for k in CLEARED_ENV {
        c.env_remove(k);
    }
    c.envs(ergane_platform::env::isolated(home));
    // 임시 HOME이어도 키체인은 사용자의 것이라, 사용량 조회를 켜 두면 실제 계정과 실제 하니스를 쓴다.
    c.env("ERGANE_USAGE_LOOKUP", "off");
    c
}

/// 빌드한 실행 파일을 임시 HOME의 설치본 자리에 복사하고 그 경로를 돌려준다.
pub fn install_into(home: &Path) -> std::path::PathBuf {
    let dst = ergane_core::paths::HomeEnv::isolated(home).installed_exe();
    std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
    std::fs::copy(BIN, &dst).unwrap();
    dst
}

/// core를 끝낸다. macOS는 정상 종료를 부탁하고, Windows는 부탁할 방법이 없어 자손까지 끝낸다.
pub fn end(core: &mut std::process::Child) {
    #[cfg(unix)]
    unsafe {
        libc::kill(core.id() as i32, libc::SIGTERM)
    };
    #[cfg(windows)]
    ergane_platform::process::kill(core.id());
    let _ = core.wait();
}

/// `/tmp` 아래 임시 HOME(소켓 경로 길이 한도 안).
pub fn temp_home() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("ab")
        .tempdir_in(ergane_platform::testing::short_tmp())
        .unwrap()
}
