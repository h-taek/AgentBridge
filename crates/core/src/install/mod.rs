//! 실행 파일 정식 위치 설치, 하니스 전역 훅·스킬·허용 규칙 설치와 제거, 옛 훅 정리, 설치 상태 조회,
//! 훅 상태와 `hooks.changed`, `install.*`, `hook-failed`·`codex-hooks-trust` 알림(spec/03 3.9·12절).
//!
//! 주인: B2-4. B1은 등록 자리와 실행 파일이 부르는 두 함수의 모양만 둔다.

use std::path::Path;

use crate::error::CoreError;
use crate::paths::HomeEnv;
use crate::registry::Registry;

/// `agentbridge uninstall`의 결과. 실행 파일이 `lines`를 한 줄씩 표준 출력에 낸다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UninstallReport {
    pub lines: Vec<String>,
}

/// `agentbridge self-install`의 결과(spec/03 12.1절). 실행 파일이 `as_str()`을 표준 출력에 낸다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfInstallOutcome {
    /// 설치본이 없거나 옛 버전이라 덮었다.
    Installed,
    /// 설치본이 같은 버전이라 아무것도 하지 않았다.
    Unchanged,
    /// `core.lock`을 못 잡았다(core가 떠 있거나 다른 설치가 진행 중).
    CoreRunning,
    /// 설치본이 더 새 버전이다.
    NewerInstalled,
}

impl SelfInstallOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            SelfInstallOutcome::Installed => "installed",
            SelfInstallOutcome::Unchanged => "unchanged",
            SelfInstallOutcome::CoreRunning => "core-running",
            SelfInstallOutcome::NewerInstalled => "newer-installed",
        }
    }

    /// 실행 파일의 종료 코드. 설치본이 이 실행 파일과 같은 버전이 된 경우만 0이다.
    pub fn exit_code(self) -> i32 {
        match self {
            SelfInstallOutcome::Installed | SelfInstallOutcome::Unchanged => 0,
            SelfInstallOutcome::CoreRunning | SelfInstallOutcome::NewerInstalled => 1,
        }
    }
}

/// core 없이 전역 훅·스킬·허용 규칙·codex 규칙 파일·`config.toml` 마커 블록을 걷는다(spec/03 12.2절).
pub fn uninstall(_home: &HomeEnv) -> Result<UninstallReport, CoreError> {
    Err(CoreError::failed("uninstall은 아직 구현되지 않았다"))
}

/// `exe`(화면이 싣고 온 실행 파일)를 `~/agentbridge/bin/agentbridge`에 둔다(spec/03 12.1절).
pub fn self_install(_home: &HomeEnv, _exe: &Path) -> Result<SelfInstallOutcome, CoreError> {
    Err(CoreError::failed("self-install은 아직 구현되지 않았다"))
}

pub fn register(_r: &mut Registry) {}
