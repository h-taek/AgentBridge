use std::sync::OnceLock;
use std::time::Duration;

use windows_sys::Win32::System::Console::{
    CONSOLE_SCREEN_BUFFER_INFO, CTRL_CLOSE_EVENT, ENABLE_PROCESSED_OUTPUT,
    ENABLE_VIRTUAL_TERMINAL_PROCESSING, ENABLE_WRAP_AT_EOL_OUTPUT, GetConsoleScreenBufferInfo,
    GetStdHandle, STD_OUTPUT_HANDLE, SetConsoleCtrlHandler, SetConsoleMode,
};

/// 출력의 제어 문자열을 콘솔이 풀게 한다. 콘솔이 아니면 아무 일도 없다.
pub fn prepare_console() {
    let mode =
        ENABLE_PROCESSED_OUTPUT | ENABLE_WRAP_AT_EOL_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
    // SAFETY: 이 프로세스의 표준 출력에 모드를 건다.
    unsafe { SetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), mode) };
}

/// 콘솔 창의 (줄, 칸).
pub fn size() -> (u16, u16) {
    // SAFETY: 0으로 채운 구조체가 올바르고, 커널이 이 자리에 크기를 쓴다.
    unsafe {
        let mut info: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
        assert_ne!(
            GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info),
            0
        );
        let w = info.srWindow;
        ((w.Bottom - w.Top + 1) as u16, (w.Right - w.Left + 1) as u16)
    }
}

static ON_CLOSE: OnceLock<(Option<String>, Option<i32>)> = OnceLock::new();

/// 콘솔이 닫히면 불린다. 돌아가거나 5초가 지나면 Windows가 이 프로세스를 끝낸다.
unsafe extern "system" fn closed(event: u32) -> i32 {
    if event != CTRL_CLOSE_EVENT {
        return 0;
    }
    let (log, exit) = ON_CLOSE.get().expect("할 일");
    if let Some(log) = log {
        super::append(log, "STOP");
    }
    if let Some(code) = exit {
        std::process::exit(*code);
    }
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

pub fn on_stop(log: Option<&str>, exit: Option<i32>) {
    let _ = ON_CLOSE.set((log.map(str::to_owned), exit));
    // SAFETY: 처리기는 프로그램이 끝날 때까지 산다.
    assert_ne!(unsafe { SetConsoleCtrlHandler(Some(closed), 1) }, 0);
}

pub fn on_hangup(log: &str) {
    on_stop(Some(log), Some(129));
}

/// 메모리를 잘못 건드린 것처럼 끝난다(`STATUS_ACCESS_VIOLATION`).
pub fn crash() -> ! {
    std::process::exit(0xC000_0005_u32 as i32)
}
