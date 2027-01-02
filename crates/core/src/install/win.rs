use std::io::ErrorKind;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::hooks::HookShell;
use crate::error::CoreError;
use crate::harness::Harness;
use crate::legacy::rename::MoveOutcome;
use crate::paths::HomeEnv;

/// 확장자가 실행 파일임을 정한다.
pub fn mark_executable(_file: &Path) -> std::io::Result<()> {
    Ok(())
}

/// AgentBridge는 Windows에 없었다(spec/03 15.7절).
pub fn move_old_root(_home: &HomeEnv) -> Result<MoveOutcome, CoreError> {
    Ok(MoveOutcome::Done)
}

pub fn finish_move(_home: &HomeEnv) -> Result<(), CoreError> {
    Ok(())
}

/// 비켜 놓은 실행 파일의 이름은 `ergane.exe.old-<시각>`이다.
const REPLACED: &str = ".old-";

/// 다 쓴 실행 파일 `new`를 `installed`에 놓는다. 훅과 CLI가 돌고 있으면 그 파일을 덮을 수 없지만 이름은 바꿀 수 있다.
pub fn place(new: &Path, installed: &Path) -> std::io::Result<()> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let mut aside = installed.as_os_str().to_owned();
    aside.push(format!("{REPLACED}{}", now.map_or(0, |d| d.as_millis())));
    let moved = match ergane_platform::fs::replace(installed, aside.as_ref()) {
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        done => done.map(|()| true)?,
    };
    let placed = ergane_platform::fs::replace(new, installed);
    if placed.is_err() && moved {
        let _ = std::fs::rename(&aside, installed);
    }
    placed
}

/// 앞 설치가 비켜 놓은 실행 파일을 지운다. 아직 도는 것은 지워지지 않고 남는다.
pub fn remove_replaced(installed: &Path) {
    let name = installed.file_name().unwrap_or_default().to_string_lossy();
    let ours = format!("{name}{REPLACED}");
    let entries = installed.parent().and_then(|dir| dir.read_dir().ok());
    for entry in entries.into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(&ours) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// 에이전트가 명령을 돌리는 claude의 도구. 규칙은 도구마다 따로 본다.
pub const CLAUDE_SHELL_TOOLS: &[&str] = &["Bash", "PowerShell"];

/// opencode 플러그인이 승인하지 않을 명령의 글자(정규식). PowerShell은 괄호 안도 명령으로 돌린다.
pub const OPENCODE_UNSAFE: &str = "[`$<>(){}]";

pub fn hook_shell(harness: Harness) -> HookShell {
    match harness {
        Harness::Codex => HookShell::PowerShell,
        Harness::Agy => HookShell::Cmd,
        Harness::Claude | Harness::Opencode | Harness::Hermes => HookShell::None,
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    use super::*;

    // 잡는 결함: 훅이나 CLI가 도는 동안 새 버전이 설치되지 않는다. 비켜 놓은 파일이 설치할 때마다 쌓인다.
    // 기존 시험이 못 잡는 이유: 맥은 도는 실행 파일을 덮을 수 있다.
    // 기대값 출처: spec/03 15.7절.
    // 경우: 도는 실행 파일 → 새 파일이 놓임, 도는 동안은 옛 파일이 남고 끝난 뒤의 설치가 지움.
    #[test]
    fn a_running_executable_is_replaced_and_later_removed() {
        let dir = tempfile::tempdir().unwrap();
        let installed = dir.path().join("ergane.exe");
        std::fs::copy(r"C:\Windows\System32\cmd.exe", &installed).unwrap();
        // 입력이 열려 있는 동안 끝나지 않는다.
        let mut running = Command::new(&installed)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let new = dir.path().join("new.tmp");
        std::fs::write(&new, "새 버전").unwrap();
        let count = || dir.path().read_dir().unwrap().count();

        place(&new, &installed).unwrap();
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "새 버전");
        remove_replaced(&installed);
        assert_eq!(count(), 2, "도는 것은 남는다");

        drop(running.stdin.take());
        running.wait().unwrap();
        remove_replaced(&installed);
        assert_eq!(count(), 1);
    }
}
