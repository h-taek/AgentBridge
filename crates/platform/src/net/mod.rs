//! 이 기기의 TCP 연결과 그것을 쥔 프로세스.

use std::io;

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

/// 무엇을 볼지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// 이 프로세스의 것.
    Pid(u32),
    /// 이쪽이나 저쪽 포트가 이것인 것.
    Port(u16),
    /// 현재 사용자의 프로세스가 쥔 것.
    Mine,
}

/// 듣고 있거나 이어진 연결 하나. 여는 중이거나 닫히는 중인 것은 없다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tcp {
    pub pid: u32,
    pub local_port: u16,
    /// 듣는 것인가. 아니면 이어진 연결이다.
    pub listening: bool,
}

/// 시한이 없다. 부르는 쪽이 건다 — 기다리다 버리면 띄운 도구도 끝난다.
pub async fn tcp(scope: Scope) -> io::Result<Vec<Tcp>> {
    imp::tcp(scope).await
}
