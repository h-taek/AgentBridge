//! portable-pty로 `/bin/zsh -lc "exec <program> <args>"`를 띄운다.
//!
//! 입력은 portable-pty의 writer로 쓰지 않는다. 버릴 때 자식에게 줄바꿈과 EOF를 보내므로 fd에 직접 쓴다. 끝내기도 portable-pty의
//! `kill()`(SIGHUP)을 쓰지 않고 자식 pid에 신호를 보낸다. core가 비정상으로 죽으면 master fd가 닫혀 커널이 자식에게 SIGHUP을 보낸다.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Mutex;
use std::time::Duration;

use ergane_platform::env::Program;

use portable_pty::{CommandBuilder, MasterPty, PtySize};

use super::{Opened, Read, child_env, open_failed, spawn_failed};
use crate::contracts::SpawnPlan;
use crate::error::CoreError;

pub fn open(plan: &SpawnPlan) -> Result<Opened, CoreError> {
    let pty = portable_pty::native_pty_system()
        .openpty(size(plan.cols, plan.rows))
        .map_err(open_failed)?;
    let child = pty
        .slave
        .spawn_command(command(plan))
        .map_err(spawn_failed)?;
    drop(pty.slave);
    let Some(pid) = child
        .process_id()
        .and_then(|p| libc::pid_t::try_from(p).ok())
    else {
        return Err(CoreError::failed("띄운 프로세스의 pid가 없다"));
    };
    // std `Child`는 버려도 기다리거나 죽이지 않는다. 회수는 기다림 스레드가 한다.
    drop(child);
    let child = Child {
        pid,
        reaped: Mutex::new(false),
    };

    let fds = pty
        .master
        .as_raw_fd()
        .ok_or_else(|| io::Error::other("master fd가 없다"))
        .and_then(|fd| Ok((dup_fd(fd)?, dup_fd(fd)?)));
    match fds {
        Ok((read, write)) => Ok(Opened {
            child,
            terminal: Terminal(pty.master),
            output: Output::new(read),
            input: Input(write),
        }),
        Err(e) => {
            child.kill();
            child.reap();
            Err(CoreError::failed(format!("PTY fd를 복제하지 못했다: {e}")))
        }
    }
}

/// 한도가 1MB라 지시문과 첫 지시가 늘 들어간다.
pub fn fits(_program: &Program, _args: &[String]) -> bool {
    true
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// `/bin/zsh -lc "exec <program> <args>"`.
fn command(plan: &SpawnPlan) -> CommandBuilder {
    let mut parts = vec![plan.program.to_string_lossy().into_owned()];
    parts.extend(plan.args.iter().cloned());
    let mut cmd = CommandBuilder::new("/bin/zsh");
    cmd.arg("-lc");
    cmd.arg(format!("exec {}", crate::shell::quote_command_line(&parts)));
    cmd.env_clear();
    for (k, v) in child_env(plan) {
        cmd.env(k, v);
    }
    cmd.cwd(&plan.cwd);
    cmd
}

fn dup_fd(fd: RawFd) -> io::Result<OwnedFd> {
    // SAFETY: fd는 살아 있는 master fd다. 복제본은 close-on-exec로 연다(자식에 새지 않게).
    let new = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    if new < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: 방금 만든 fd라 다른 주인이 없다.
    Ok(unsafe { OwnedFd::from_raw_fd(new) })
}

pub struct Terminal(Box<dyn MasterPty + Send>);

impl Terminal {
    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        self.0.resize(size(cols, rows)).map_err(io::Error::other)
    }
}

pub struct Child {
    pid: libc::pid_t,
    /// 회수했으면 참. 신호는 이 잠금 안에서 회수 전에만 보내므로, 회수된 pid(다른 프로세스가 다시 받을 수 있는 번호)에 신호가 가지 않는다.
    reaped: Mutex<bool>,
}

impl Child {
    pub fn pid(&self) -> u32 {
        u32::try_from(self.pid).unwrap_or_default()
    }

    pub fn wait_end(&self) {
        loop {
            // SAFETY: 0으로 채운 siginfo_t는 올바른 값이다.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: info는 쓸 수 있는 자리다.
            let r = unsafe {
                libc::waitid(
                    libc::P_PID,
                    libc::id_t::try_from(self.pid).unwrap_or_default(),
                    &mut info,
                    libc::WEXITED | libc::WNOWAIT,
                )
            };
            if r == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                break;
            }
        }
    }

    pub fn reap(&self) -> i32 {
        let mut reaped = self.reaped.lock().expect("pty reap");
        let mut status: libc::c_int = 0;
        let r = loop {
            // SAFETY: status는 쓸 수 있는 자리다.
            let r = unsafe { libc::waitpid(self.pid, &mut status, 0) };
            if r >= 0 || io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                break r;
            }
        };
        *reaped = true;
        if r == self.pid {
            exit_code(status)
        } else {
            tracing::warn!(self.pid, "자식 종료 상태를 얻지 못했다");
            1
        }
    }

    pub fn terminate(&self) {
        self.signal(libc::SIGTERM);
    }

    /// 신호는 자식에게만 보낸다. 자식이 남긴 프로세스는 기다리지 않는다.
    pub async fn descendants_ended(&self) {}

    pub fn kill(&self) {
        self.signal(libc::SIGKILL);
    }

    /// 아직 회수하지 않았을 때만 신호를 보낸다.
    fn signal(&self, sig: libc::c_int) {
        let reaped = self.reaped.lock().expect("pty reap");
        if !*reaped {
            // SAFETY: 회수 전이라 pid는 아직 우리 자식(또는 좀비)이다.
            unsafe { libc::kill(self.pid, sig) };
        }
    }
}

/// 신호로 끝났으면 128 + 신호 번호.
fn exit_code(status: libc::c_int) -> i32 {
    if libc::WIFSIGNALED(status) {
        128 + libc::WTERMSIG(status)
    } else {
        libc::WEXITSTATUS(status)
    }
}

pub struct Output {
    fd: OwnedFd,
    buf: Vec<u8>,
}

impl Output {
    fn new(fd: OwnedFd) -> Output {
        Output {
            fd,
            buf: vec![0; 64 * 1024],
        }
    }

    #[cfg(test)]
    pub fn of_pipe(pipe: io::PipeReader) -> Output {
        Output::new(pipe.into())
    }

    pub fn read(&mut self, timeout: Duration) -> Read<'_> {
        loop {
            match poll_readable(self.fd.as_raw_fd(), timeout) {
                Ok(true) => {}
                Ok(false) => return Read::Quiet,
                Err(_) => return Read::End,
            }
            // SAFETY: buf는 쓸 수 있는 자리다.
            let n = unsafe {
                libc::read(
                    self.fd.as_raw_fd(),
                    self.buf.as_mut_ptr().cast(),
                    self.buf.len(),
                )
            };
            match usize::try_from(n) {
                Ok(0) => return Read::End,
                Ok(n) => return Read::Data(&self.buf[..n]),
                Err(_) => {
                    let err = io::Error::last_os_error();
                    if !matches!(err.raw_os_error(), Some(libc::EINTR | libc::EAGAIN)) {
                        // EIO: 자식 쪽이 모두 닫혔다.
                        return Read::End;
                    }
                }
            }
        }
    }

    /// 손주 프로세스가 PTY를 쥐고 있으면 끝(EOF)이 오지 않으므로 더 읽지 않는다.
    pub fn close(&mut self) -> bool {
        false
    }
}

/// 읽을 것이 있거나 끊겼으면 참, 시간이 다 되면 거짓.
fn poll_readable(fd: RawFd, timeout: Duration) -> io::Result<bool> {
    let ms = libc::c_int::try_from(timeout.as_micros().div_ceil(1000).min(60_000)).unwrap_or(0);
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: pfd는 살아 있는 구조체 하나다.
        let r = unsafe { libc::poll(&mut pfd, 1, ms) };
        if r > 0 {
            return Ok(true);
        }
        if r == 0 {
            return Ok(false);
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::EINTR) {
            return Err(err);
        }
    }
}

pub struct Input(OwnedFd);

impl Input {
    pub fn write(&mut self, mut data: &[u8]) -> io::Result<()> {
        let fd = self.0.as_raw_fd();
        while !data.is_empty() {
            // SAFETY: data는 읽을 수 있는 자리다.
            let n = unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
            if n >= 0 {
                data = &data[usize::try_from(n).unwrap_or_default()..];
                continue;
            }
            let err = io::Error::last_os_error();
            match err.raw_os_error() {
                Some(libc::EINTR) => {}
                Some(libc::EAGAIN) => {
                    let mut pfd = libc::pollfd {
                        fd,
                        events: libc::POLLOUT,
                        revents: 0,
                    };
                    // SAFETY: pfd는 살아 있는 구조체 하나다.
                    unsafe { libc::poll(&mut pfd, 1, 100) };
                }
                _ => return Err(err),
            }
        }
        Ok(())
    }
}
