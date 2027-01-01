use std::path::{Path, PathBuf};

use super::Shell;
use crate::env::{self, Env};

pub fn default_shell(env: &Env) -> PathBuf {
    pwsh(env)
        .filter(|p| p.is_file())
        .map_or_else(|| inner(&powershell(env)), |p| inner(&p))
}

/// 깔린 것만. 이름은 제품의 공식 이름이다.
pub fn shells(env: &Env) -> Vec<Shell> {
    [
        ("PowerShell 7", pwsh(env)),
        ("Windows PowerShell", Some(powershell(env))),
        ("Command Prompt", Some(system(env).join("cmd.exe"))),
        ("Git Bash", git_bash(env)),
    ]
    .into_iter()
    .filter_map(|(name, path)| {
        let path = path.filter(|p| p.is_file())?;
        Some(Shell {
            path: inner(&path),
            name: name.into(),
        })
    })
    .collect()
}

/// 환경 변수의 대소문자가 디스크와 다를 수 있다(`C:\WINDOWS`).
fn inner(path: &Path) -> PathBuf {
    crate::path::real(path).unwrap_or_else(|_| crate::path::normal(path))
}

fn folder(env: &Env, var: &str, usual: &str) -> PathBuf {
    env.get(var)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(usual), PathBuf::from)
}

fn system(env: &Env) -> PathBuf {
    folder(env, "SYSTEMROOT", r"C:\Windows").join("System32")
}

fn powershell(env: &Env) -> PathBuf {
    system(env).join(r"WindowsPowerShell\v1.0\powershell.exe")
}

fn pwsh(env: &Env) -> Option<PathBuf> {
    let usual = folder(env, "PROGRAMFILES", r"C:\Program Files").join(r"PowerShell\7\pwsh.exe");
    if usual.is_file() {
        return Some(usual);
    }
    env::find("pwsh.exe", env).map(|p| p.exe)
}

/// Git for Windows의 `bin\bash.exe`. `PATH`에는 보통 그 옆의 `cmd\git.exe`만 있다. `System32\bash.exe`는 WSL의 것이라 `PATH`에서
/// bash를 찾지 않는다.
fn git_bash(env: &Env) -> Option<PathBuf> {
    let beside_git = env::find("git.exe", env)
        .and_then(|git| Some(git.exe.parent()?.parent()?.join(r"bin\bash.exe")));
    let usual = folder(env, "PROGRAMFILES", r"C:\Program Files").join(r"Git\bin\bash.exe");
    [beside_git, Some(usual)]
        .into_iter()
        .flatten()
        .find(|bash| bash.is_file())
}
