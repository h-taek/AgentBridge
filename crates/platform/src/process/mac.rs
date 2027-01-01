use std::os::unix::process::CommandExt;
use std::time::Duration;

use super::Launch;

pub const GIT_ARGS: &[&str] = &[];

pub fn prepare(command: &mut std::process::Command, launch: Launch) {
    if launch == Launch::Group {
        command.process_group(0);
    }
}

pub async fn stop(child: &mut tokio::process::Child, grace: Duration) {
    if !grace.is_zero()
        && let Some(pid) = child.id()
    {
        // SAFETY: 아직 거두지 않은 자식의 번호다.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
        if matches!(tokio::time::timeout(grace, child.wait()).await, Ok(Ok(_))) {
            return;
        }
    }
    let _ = child.kill().await;
}

#[derive(Clone)]
pub struct Group(libc::pid_t);

impl Group {
    pub fn of(pid: u32) -> Group {
        Group(pid as libc::pid_t)
    }

    pub fn hold(&self) {}

    pub fn running(&self) -> bool {
        // SAFETY: 신호 0은 보내지 않고 있는지만 본다.
        self.0 > 0 && unsafe { libc::killpg(self.0, 0) } == 0
    }

    pub fn terminate(&self) {
        self.signal(libc::SIGTERM);
    }

    pub fn kill(&self) {
        self.signal(libc::SIGKILL);
    }

    fn signal(&self, signal: i32) {
        // `killpg(0)`은 이 프로세스의 묶음이다.
        if self.0 > 0 {
            // SAFETY: 이미 끝난 묶음이면 ESRCH로 실패하고 만다.
            unsafe { libc::killpg(self.0, signal) };
        }
    }
}

pub fn alive(pid: u32) -> bool {
    // SAFETY: 신호 0은 보내지 않고 있는지만 본다.
    pid > 0 && unsafe { libc::kill(pid as libc::pid_t, 0) } == 0
}

pub fn started_ms(pid: u32) -> Option<u64> {
    let pid = i32::try_from(pid).ok()?;
    // SAFETY: zeroed는 이 C 구조체의 유효한 값이고, 크기를 넘겨 커널이 그 안에만 쓴다.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: info는 size 바이트의 쓰기 가능한 버퍼다.
    let n =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    if n != size || info.pbi_status == libc::SZOMB {
        return None;
    }
    Some(info.pbi_start_tvsec * 1000 + info.pbi_start_tvusec / 1000)
}

pub fn kill(pid: u32) {
    if pid > 0 {
        // SAFETY: 이미 끝났으면 ESRCH로 실패하고 만다.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
}
