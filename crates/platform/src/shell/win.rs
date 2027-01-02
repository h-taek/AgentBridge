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

pub fn split(line: &str) -> Option<Vec<String>> {
    // 작은따옴표 안의 `\`는 이미 글자다.
    let mut escaped = String::with_capacity(line.len());
    let mut quote = None;
    for c in line.chars() {
        match (c, quote) {
            ('"' | '\'', None) => quote = Some(c),
            (c, Some(q)) if c == q => quote = None,
            ('\\', q) if q != Some('\'') => escaped.push('\\'),
            _ => {}
        }
        escaped.push(c);
    }
    shell_words::split(&escaped).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 실행 인자에 적은 `C:\a\b`가 `C:ab`가 된다.
    // 기존 시험이 못 잡는 이유: 맥의 규칙만 본다.
    // 기대값 출처: spec/03 15.5절.
    // 경우: 따옴표 없음 · 큰따옴표 · 작은따옴표를 한 줄에.
    #[test]
    fn a_backslash_is_a_letter() {
        assert_eq!(
            split(r#"--add-dir C:\a\b "C:\새 폴더\" '\\서버\공유'"#),
            Some(vec![
                "--add-dir".to_owned(),
                r"C:\a\b".to_owned(),
                r"C:\새 폴더\".to_owned(),
                r"\\서버\공유".to_owned(),
            ])
        );
    }
}
