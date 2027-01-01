use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::Duration;

use windows_sys::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::{Env, Program, shim};
use crate::win::{check, wide_str};

pub const HOME_VAR: &str = "USERPROFILE";

/// 홈과 그 아래의 앱 데이터 폴더. 개발 HOME으로 띄운 프로세스의 것을 레지스트리의 값으로 되돌리지 않는다.
const HOME_VARS: [&str; 4] = [HOME_VAR, "APPDATA", "LOCALAPPDATA", "HOME"];

/// 이름만으로 찾을 때 붙여 볼 확장자(`PATHEXT`가 없을 때).
const PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

pub fn key(name: &str) -> String {
    name.to_uppercase()
}

/// 이 프로세스의 환경에 레지스트리의 지금 값을 얹는다. 로그인 셸이 물려받은 환경 위에 셸 설정을 얹는 것과 같다.
pub async fn read(_limit: Duration) -> Option<Env> {
    let mut env = super::process_env(std::env::vars_os());
    let stored = stored().ok()?;
    stored.get("PATH")?;
    for (name, value) in stored {
        if !HOME_VARS.contains(&name.as_str()) || !env.contains_key(&name) {
            env.insert(name, value);
        }
    }
    Some(env)
}

/// 레지스트리의 시스템 · 사용자 환경. 새로 로그인한 프로세스가 받을 값이다.
fn stored() -> std::io::Result<Env> {
    let mut token = null_mut();
    // SAFETY: 이 함수의 자리를 넘긴다.
    check(unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_DUPLICATE,
            &mut token,
        )
    })?;
    // SAFETY: 방금 연 손잡이이고 여기서만 닫는다.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut block: *mut c_void = null_mut();
    // SAFETY: 살아 있는 손잡이와 이 함수의 자리를 넘긴다.
    check(unsafe { CreateEnvironmentBlock(&mut block, token.as_raw_handle(), 0) })?;
    let mut env = Env::new();
    let mut at = block.cast::<u16>().cast_const();
    // SAFETY: 블록은 0으로 끝나는 `이름=값`이 이어지고 빈 글로 끝난다. 다 읽은 뒤 한 번 놓는다.
    unsafe {
        while *at != 0 {
            let entry = wide_str(at);
            at = at.add(entry.len() + 1);
            // `=C:=C:\…`처럼 `=`로 시작하는 것은 cmd가 쓰는 값이다.
            if let Some((name, value)) = String::from_utf16_lossy(entry).split_once('=')
                && !name.is_empty()
            {
                env.insert(key(name), value.to_owned());
            }
        }
        DestroyEnvironmentBlock(block);
    }
    Ok(env)
}

fn extension(path: &Path) -> String {
    let ext = path.extension().unwrap_or_default();
    ext.to_string_lossy().to_ascii_lowercase()
}

/// 운영체제가 프로세스로 띄울 수 있는 것. `PATHEXT`에는 `.JS` · `.VBS`도 있다.
fn runnable(ext: &str) -> bool {
    ["com", "exe", "bat", "cmd"].contains(&ext)
}

pub fn find(name: &str, path: &str, env: &Env) -> Option<PathBuf> {
    let names: Vec<String> = if runnable(&extension(Path::new(name))) {
        vec![name.to_owned()]
    } else {
        env.get("PATHEXT")
            .map_or(PATHEXT, String::as_str)
            .split(';')
            .filter(|ext| runnable(&ext.trim_start_matches('.').to_ascii_lowercase()))
            .map(|ext| format!("{name}{}", ext.to_ascii_lowercase()))
            .collect()
    };
    path.split(';')
        .map(|dir| dir.trim_matches('"'))
        .filter(|dir| !dir.is_empty())
        .flat_map(|dir| names.iter().map(move |name| Path::new(dir).join(name)))
        // 스토어 앱의 실행 별칭은 따라가 열 수 없어 그 자리의 항목을 본다.
        .find(|file| file.symlink_metadata().is_ok_and(|m| !m.is_dir()))
}

pub fn resolve(file: &Path, env: &Env) -> Program {
    let as_is = || Program {
        exe: file.to_path_buf(),
        lead: Vec::new(),
    };
    if !["cmd", "bat"].contains(&extension(file).as_str()) {
        return as_is();
    }
    let Some(dir) = file.parent() else {
        return as_is();
    };
    let call = std::fs::read(file)
        .ok()
        .and_then(|text| shim::read(&String::from_utf8_lossy(&text), &dir.to_string_lossy()));
    let Some(call) = call else {
        return as_is();
    };
    let exe = match call.exe {
        Some(exe) => std::path::absolute(exe).ok(),
        // 껍데기와 같이 옆의 node를 먼저 쓴다.
        None => Some(dir.join("node.exe"))
            .filter(|node| node.is_file())
            .or_else(|| find("node.exe", env.get("PATH")?, env)),
    };
    exe.filter(|exe| exe.is_file())
        .map_or_else(as_is, |exe| Program {
            exe,
            lead: call.lead,
        })
}

pub fn isolated(home: &Path) -> Vec<(&'static str, PathBuf)> {
    vec![
        (HOME_VAR, home.to_path_buf()),
        ("APPDATA", home.join(r"AppData\Roaming")),
        ("LOCALAPPDATA", home.join(r"AppData\Local")),
        // Git Bash와 유닉스에서 온 도구가 본다.
        ("HOME", home.to_path_buf()),
        // codex는 홈 변수가 아니라 계정의 실제 홈을 본다.
        ("CODEX_HOME", home.join(".codex")),
    ]
}
