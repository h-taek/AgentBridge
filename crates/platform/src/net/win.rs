use std::collections::HashMap;
use std::io;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_LISTEN, MIB_TCP6ROW_OWNER_PID,
    MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

use super::{Scope, Tcp};

pub async fn tcp(scope: Scope) -> io::Result<Vec<Tcp>> {
    let v4 = rows::<MIB_TCPROW_OWNER_PID>(AF_INET)?
        .into_iter()
        .map(|r| (r.dwOwningPid, r.dwState, r.dwLocalPort, r.dwRemotePort));
    let v6 = rows::<MIB_TCP6ROW_OWNER_PID>(AF_INET6)?
        .into_iter()
        .map(|r| (r.dwOwningPid, r.dwState, r.dwLocalPort, r.dwRemotePort));
    // 포트는 아래 두 바이트에 네트워크 순서로 들어 있다.
    let port = |raw: u32| u16::from_be(raw as u16);
    let mut mine = HashMap::new();
    let mut found = Vec::new();
    for (pid, state, local, remote) in v4.chain(v6) {
        let listening = state == MIB_TCP_STATE_LISTEN as u32;
        if !listening && state != MIB_TCP_STATE_ESTAB as u32 {
            continue;
        }
        let wanted = match scope {
            Scope::Pid(p) => p == pid,
            // 듣는 줄의 저쪽 포트에는 뜻 없는 값이 있다.
            Scope::Port(p) => p == port(local) || (!listening && p == port(remote)),
            Scope::Mine => match mine.get(&pid) {
                Some(&known) => known,
                None => *mine.entry(pid).or_insert(crate::win::is_mine(pid)?),
            },
        };
        if wanted {
            found.push(Tcp {
                pid,
                local_port: port(local),
                listening,
            });
        }
    }
    Ok(found)
}

/// 표는 줄 수(u32) 뒤에 줄이 이어진다. 두 줄 모두 u32로 정렬된다.
fn rows<T: Copy>(family: u16) -> io::Result<Vec<T>> {
    let mut size = 0;
    let mut buf: Vec<u32> = Vec::new();
    loop {
        // SAFETY: 버퍼와 그 바이트 크기를 함께 넘긴다.
        let code = unsafe {
            GetExtendedTcpTable(
                if buf.is_empty() {
                    null_mut()
                } else {
                    buf.as_mut_ptr().cast()
                },
                &mut size,
                0,
                u32::from(family),
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        match code {
            NO_ERROR => break,
            // 묻는 사이에 늘 수 있어 넉넉히 잡는다.
            ERROR_INSUFFICIENT_BUFFER => {
                size += 4096;
                buf = vec![0; size as usize / 4];
                size = (buf.len() * 4) as u32;
            }
            code => return Err(io::Error::from_raw_os_error(code as i32)),
        }
    }
    let Some(&count) = buf.first() else {
        return Ok(Vec::new());
    };
    // SAFETY: 성공했으므로 첫 칸이 줄 수이고 그만큼의 줄이 뒤에 있다. 줄은 정수만 든 구조체다.
    let rows = unsafe { std::slice::from_raw_parts(buf.as_ptr().add(1).cast(), count as usize) };
    Ok(rows.to_vec())
}
