//! Windows 구현들이 함께 쓰는 것: 프로세스 손잡이와 계정.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{FILETIME, HANDLE, LocalFree, WAIT_TIMEOUT};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

pub fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// 연 프로세스. 쥐고 있는 동안 그 번호는 다시 쓰이지 않는다.
pub struct Process(OwnedHandle);

impl Process {
    /// 상태와 계정을 보려고 연다.
    pub fn open(pid: u32) -> io::Result<Process> {
        Process::open_with(pid, 0)
    }

    /// 끝내려고 연다.
    pub fn open_to_kill(pid: u32) -> io::Result<Process> {
        Process::open_with(pid, PROCESS_TERMINATE)
    }

    fn open_with(pid: u32, more: u32) -> io::Result<Process> {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | more;
        // SAFETY: 포인터 인자가 없다.
        let handle = unsafe { OpenProcess(access, 0, pid) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: 방금 연 손잡이이고 여기서만 닫는다.
        Ok(Process(unsafe { OwnedHandle::from_raw_handle(handle) }))
    }

    fn raw(&self) -> HANDLE {
        self.0.as_raw_handle()
    }

    /// 아직 도는가. 끝난 프로세스도 누가 손잡이를 쥐고 있으면 열린다.
    pub fn running(&self) -> bool {
        // SAFETY: 살아 있는 손잡이다.
        unsafe { WaitForSingleObject(self.raw(), 0) == WAIT_TIMEOUT }
    }

    /// 시작 시각(100ns 단위).
    pub fn started(&self) -> io::Result<u64> {
        let mut times = [FILETIME::default(); 4];
        let [made, ended, kernel, user] = &mut times;
        // SAFETY: 네 자리 모두 이 함수가 쥔 값이다.
        check(unsafe { GetProcessTimes(self.raw(), made, ended, kernel, user) })?;
        Ok(u64::from(made.dwHighDateTime) << 32 | u64::from(made.dwLowDateTime))
    }

    pub fn kill(&self) {
        // SAFETY: 살아 있는 손잡이다. 이미 끝났으면 실패하고 만다.
        unsafe { TerminateProcess(self.raw(), 1) };
    }

    /// 이 프로세스를 도는 계정의 SID(`S-1-5-…`).
    pub fn account(&self) -> io::Result<String> {
        let mut token: HANDLE = null_mut();
        // SAFETY: 살아 있는 손잡이와 이 함수의 자리를 넘긴다.
        check(unsafe { OpenProcessToken(self.raw(), TOKEN_QUERY, &mut token) })?;
        // SAFETY: 방금 연 손잡이이고 여기서만 닫는다.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        // TOKEN_USER 뒤에 SID가 이어 붙는다. SID는 68바이트를 넘지 않는다.
        let mut buf = [0u64; 32];
        let mut len = 0;
        // SAFETY: 버퍼 크기를 함께 넘긴다.
        check(unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                buf.as_mut_ptr().cast(),
                size_of_val(&buf) as u32,
                &mut len,
            )
        })?;
        let mut text = null_mut();
        // SAFETY: 위 호출이 성공했으므로 버퍼는 TOKEN_USER이고 정렬도 맞다.
        check(unsafe {
            ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)
        })?;
        // SAFETY: 성공하면 0으로 끝나는 글이고, 다 읽은 뒤 한 번 놓는다.
        unsafe {
            let account = String::from_utf16_lossy(wide_str(text));
            LocalFree(text.cast());
            Ok(account)
        }
    }
}

/// 이 프로세스를 도는 계정의 SID.
pub fn my_account() -> io::Result<&'static str> {
    static ME: OnceLock<String> = OnceLock::new();
    if let Some(me) = ME.get() {
        return Ok(me);
    }
    let me = Process::open(std::process::id())?.account()?;
    Ok(ME.get_or_init(|| me))
}

/// 이 번호의 프로세스가 내 계정의 것인가. 열 수 없는 프로세스는 내 것이 아니다.
pub fn is_mine(pid: u32) -> io::Result<bool> {
    let me = my_account()?;
    Ok(Process::open(pid)
        .and_then(|p| p.account())
        .is_ok_and(|account| account == me))
}

/// 0으로 끝나는 UTF-16 글.
///
/// # Safety
/// `ptr`은 0으로 끝나는 살아 있는 글이어야 한다.
pub unsafe fn wide_str<'a>(ptr: *const u16) -> &'a [u16] {
    // SAFETY: 부르는 쪽이 지킨다.
    unsafe {
        let len = (0..).take_while(|&i| *ptr.add(i) != 0).count();
        std::slice::from_raw_parts(ptr, len)
    }
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
