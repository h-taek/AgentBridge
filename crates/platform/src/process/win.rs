use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::Launch;
use crate::win::Process;

pub const GIT_ARGS: &[&str] = &["-c", "core.longpaths=true"];

/// 보이지 않는 콘솔을 새로 준다. 콘솔 없이 띄우면(`DETACHED_PROCESS`) 그 자식이 콘솔 프로그램을 부를 때마다 창이 뜬다.
/// 부모와 콘솔을 나눠 쓰지 않으므로 부모가 끝나도 남는다.
pub fn prepare(command: &mut std::process::Command, _launch: Launch) {
    command.creation_flags(CREATE_NO_WINDOW);
}

pub async fn stop(child: &mut tokio::process::Child, _grace: Duration) {
    if let Some(pid) = child.id() {
        Group::of(pid).kill();
    }
    let _ = child.kill().await;
}

struct Member {
    pid: u32,
    /// 시작 시각. 모르면 0이다.
    started: u64,
    process: Option<Process>,
}

/// 첫째가 띄운 자식이고 나머지는 찾은 자손이다.
#[derive(Clone)]
pub struct Group(Arc<Mutex<Vec<Member>>>);

/// 끝내는 사이에 새로 뜬 자손을 다시 찾는 한도.
const ROUNDS: usize = 20;

impl Group {
    pub fn of(pid: u32) -> Group {
        let process = Process::open_to_kill(pid).ok();
        Group(Arc::new(Mutex::new(vec![Member {
            pid,
            started: process.as_ref().map_or(0, |p| p.started().unwrap_or(0)),
            process,
        }])))
    }

    pub fn hold(&self) {
        let mut members = self.0.lock().expect("members");
        let _ = grow(&mut members);
    }

    pub fn running(&self) -> bool {
        let mut members = self.0.lock().expect("members");
        let _ = grow(&mut members);
        members
            .iter()
            .any(|m| m.process.as_ref().is_some_and(Process::running))
    }

    pub fn terminate(&self) {
        self.kill();
    }

    pub fn kill(&self) {
        let mut members = self.0.lock().expect("members");
        let mut ended = 0;
        for _ in 0..ROUNDS {
            let _ = grow(&mut members);
            if ended == members.len() {
                return;
            }
            for member in &members[ended..] {
                if let Some(process) = &member.process {
                    process.kill();
                }
            }
            ended = members.len();
        }
    }
}

/// 아는 프로세스의 자식을 더는 나오지 않을 때까지 더한다. 부모 번호는 부모가 끝난 뒤에도 남아 있어, 그 번호를 다시 쓴 다른
/// 프로세스보다 먼저 뜬 것은 자식이 아니다.
fn grow(members: &mut Vec<Member>) -> io::Result<()> {
    let all = processes()?;
    let mut next = 0;
    while let Some(parent) = members.get(next) {
        let (parent, started) = (parent.pid, parent.started);
        next += 1;
        for &(pid, _) in all.iter().filter(|&&(_, of)| of == parent) {
            if members.iter().any(|m| m.pid == pid) {
                continue;
            }
            let Ok(process) = Process::open_to_kill(pid) else {
                continue;
            };
            if let Ok(born) = process.started()
                && born >= started
            {
                members.push(Member {
                    pid,
                    started: born,
                    process: Some(process),
                });
            }
        }
    }
    Ok(())
}

/// 모든 프로세스의 (번호, 부모 번호). 0번(유휴)은 뺀다 — 자기가 자기 부모다.
fn processes() -> io::Result<Vec<(u32, u32)>> {
    // SAFETY: 포인터 인자가 없다.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: 방금 연 손잡이이고 여기서만 닫는다.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut all = Vec::new();
    // SAFETY: 크기를 적은 자리를 넘긴다.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while more != 0 {
        if entry.th32ProcessID != 0 {
            all.push((entry.th32ProcessID, entry.th32ParentProcessID));
        }
        // SAFETY: 위와 같다.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    Ok(all)
}

pub fn alive(pid: u32) -> bool {
    Process::open(pid).is_ok_and(|p| p.running())
}

pub fn started_ms(pid: u32) -> Option<u64> {
    let process = Process::open(pid).ok().filter(Process::running)?;
    // 1601년부터의 100ns 단위다.
    let ticks = process.started().ok()?;
    Some(ticks.checked_sub(116_444_736_000_000_000)? / 10_000)
}

pub fn kill(pid: u32) {
    Group::of(pid).kill();
}
