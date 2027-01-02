//! 노트북 커널의 자리와 중단.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};

use tokio::process::{Child, Command};
use windows::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation};
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcessId, OpenProcess, PROCESS_SYNCHRONIZE, SetEvent,
};

/// 가상 환경 폴더 안의 파이썬.
pub const VENV_PYTHON: &str = "Scripts/python.exe";
/// `PATH`에서 찾을 파이썬. Microsoft Store를 여는 가짜도 이 이름이지만 `ipykernel`을 부르지 못해 걸러진다.
pub const PYTHON: &str = "python.exe";

/// Jupyter가 커널 정의를 두는 기본 자리.
pub fn spec_dirs(_home: &Path, env: impl Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    ["APPDATA", "PROGRAMDATA"]
        .into_iter()
        .filter_map(env)
        .map(|base| Path::new(&base).join("jupyter/kernels"))
        .collect()
}

/// 도는 셀을 멈추는 손잡이: ipykernel이 기다리는 이벤트다.
pub struct Interrupt(OwnedHandle);

/// 커널을 띄운다. ipykernel은 물려받은 손잡이의 번호를 환경 변수로 읽는다. `JPY_INTERRUPT_EVENT`가 켜지면 도는 셀을 멈추고,
/// `JPY_PARENT_PID`의 프로세스(이 앱)가 죽으면 스스로 끝난다. 프로세스 번호를 주면 둘 다 동작하지 않는다.
pub fn spawn(command: &mut Command) -> io::Result<(Child, Interrupt)> {
    let inherit = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        bInheritHandle: true.into(),
        ..Default::default()
    };
    // SAFETY: 구조체는 호출 동안 살아 있고, 방금 연 손잡이는 여기서만 쥔다.
    let (event, parent) = unsafe {
        let event = CreateEventW(Some(&inherit), false, false, None)?;
        let event = OwnedHandle::from_raw_handle(event.0);
        let parent = OpenProcess(PROCESS_SYNCHRONIZE, true, GetCurrentProcessId())?;
        (event, OwnedHandle::from_raw_handle(parent.0))
    };
    let number = |handle: &OwnedHandle| (handle.as_raw_handle() as usize).to_string();
    let child = command
        .env("JPY_INTERRUPT_EVENT", number(&event))
        .env("JPY_PARENT_PID", number(&parent))
        .spawn();
    // 뒤에 띄우는 다른 자식은 물려받지 않게 한다. `parent`는 여기서 닫힌다.
    // SAFETY: 살아 있는 우리 손잡이다.
    let kept = unsafe {
        SetHandleInformation(
            HANDLE(event.as_raw_handle()),
            HANDLE_FLAG_INHERIT.0,
            HANDLE_FLAGS(0),
        )
    };
    if let Err(e) = kept {
        tracing::warn!("커널 중단 손잡이의 물려주기를 끄지 못했다: {e}");
    }
    Ok((child?, Interrupt(event)))
}

impl Interrupt {
    pub fn send(&self) {
        // SAFETY: 살아 있는 우리 이벤트다.
        if let Err(e) = unsafe { SetEvent(HANDLE(self.0.as_raw_handle())) } {
            tracing::warn!("커널을 중단하지 못했다: {e}");
        }
    }
}
