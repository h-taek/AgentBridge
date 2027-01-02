use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub fn prepare_console() {}

/// 터미널의 (줄, 칸).
pub fn size() -> (u16, u16) {
    // SAFETY: 0으로 채운 구조체가 올바르고, 커널이 이 자리에 크기를 쓴다.
    unsafe {
        let mut size: libc::winsize = std::mem::zeroed();
        assert_eq!(libc::ioctl(0, libc::TIOCGWINSZ, &mut size), 0);
        (size.ws_row, size.ws_col)
    }
}

static CAUGHT: AtomicBool = AtomicBool::new(false);

extern "C" fn caught(_signal: libc::c_int) {
    CAUGHT.store(true, Ordering::SeqCst);
}

fn on(signal: libc::c_int, name: &str, log: Option<&str>, exit: Option<i32>) {
    // SAFETY: 처리기는 원자 값 하나만 바꾼다.
    unsafe { libc::signal(signal, caught as *const () as libc::sighandler_t) };
    let (name, log) = (name.to_owned(), log.map(str::to_owned));
    std::thread::spawn(move || {
        loop {
            if CAUGHT.swap(false, Ordering::SeqCst) {
                if let Some(log) = &log {
                    super::append(log, &name);
                }
                if let Some(code) = exit {
                    std::process::exit(code);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
}

pub fn on_stop(log: Option<&str>, exit: Option<i32>) {
    on(libc::SIGTERM, "STOP", log, exit);
}

pub fn on_hangup(log: &str) {
    on(libc::SIGHUP, "STOP", Some(log), Some(129));
}

/// 메모리를 잘못 건드린 것처럼 끝난다.
pub fn crash() -> ! {
    // SAFETY: 이 프로세스에만 보낸다.
    unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
    unreachable!()
}
