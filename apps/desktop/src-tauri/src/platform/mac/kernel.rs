//! 노트북 커널의 자리와 중단.

use std::io;
use std::path::{Path, PathBuf};

use tokio::process::{Child, Command};

/// 가상 환경 폴더 안의 파이썬.
pub const VENV_PYTHON: &str = "bin/python";
/// `PATH`에서 찾을 파이썬.
pub const PYTHON: &str = "python3";

/// Jupyter가 커널 정의를 두는 기본 자리.
pub fn spec_dirs(home: &Path, _env: impl Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut dirs = vec![home.join("Library/Jupyter/kernels")];
    for base in ["/opt/homebrew/share", "/usr/local/share", "/usr/share"] {
        dirs.push(Path::new(base).join("jupyter/kernels"));
    }
    dirs
}

/// 도는 셀을 멈추는 손잡이.
pub struct Interrupt(Option<u32>);

/// 커널을 띄운다. ipykernel은 `JPY_PARENT_PID`가 있으면 이 앱이 죽었을 때 스스로 끝난다 — 끝내기 훅이 돌지 못한 경우(강제 종료)의
/// 대비다.
pub fn spawn(command: &mut Command) -> io::Result<(Child, Interrupt)> {
    let child = command
        .env("JPY_PARENT_PID", std::process::id().to_string())
        .spawn()?;
    let pid = child.id();
    Ok((child, Interrupt(pid)))
}

impl Interrupt {
    pub fn send(&self) {
        if let Some(pid) = self.0 {
            // SAFETY: 우리가 띄운 자식의 번호다.
            unsafe { libc::kill(pid as i32, libc::SIGINT) };
        }
    }
}
