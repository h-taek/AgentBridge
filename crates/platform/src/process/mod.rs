//! 자식 프로세스: 띄우는 방식과 끝내기(spec/03 15.4절).
//!
//! 언제 끝낼지와 얼마나 기다릴지는 부르는 쪽이 정한다.

use std::time::Duration;

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;

/// git을 부를 때마다 하위 명령 앞에 붙일 인자. Windows에서는 260자를 넘는 경로를 다루게 한다(spec/03 15.7절).
pub const GIT_ARGS: &[&str] = imp::GIT_ARGS;

/// 자식을 띄우는 방식. Windows에서는 어느 쪽이든 콘솔 창이 뜨지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    /// 이 프로세스와 같은 묶음.
    Child,
    /// 새 묶음. `Group`으로 자손까지 끝낼 자식과, 이 프로세스가 끝난 뒤에도 남을 자식에 쓴다.
    Group,
}

/// std와 tokio의 `Command`에 띄우는 방식을 건다.
pub trait Prepare {
    fn prepare(&mut self, launch: Launch) -> &mut Self;
}

impl Prepare for std::process::Command {
    fn prepare(&mut self, launch: Launch) -> &mut Self {
        imp::prepare(self, launch);
        self
    }
}

impl Prepare for tokio::process::Command {
    fn prepare(&mut self, launch: Launch) -> &mut Self {
        imp::prepare(self.as_std_mut(), launch);
        self
    }
}

/// 자식을 끝내고 거둔다. macOS는 SIGTERM을 보내 `grace`까지 기다린 뒤 SIGKILL이고, `grace`가 0이면 바로 SIGKILL이다. Windows는
/// 끝내 달라고 알릴 방법이 없어 자손까지 바로 끝낸다.
pub async fn stop(child: &mut tokio::process::Child, grace: Duration) {
    imp::stop(child, grace).await;
}

/// `Launch::Group`으로 띄운 자식과 그 자손. 자식을 거두기 전에 만든다.
///
/// macOS는 프로세스 묶음이다. Windows에는 그런 묶음이 없어 부모 번호를 따라 자손을 찾는다. 찾은 프로세스는 이 값을 버릴 때까지
/// 쥐고 있으므로 그 번호가 다른 프로세스에 다시 쓰이지 않는다.
#[derive(Clone)]
pub struct Group(imp::Group);

impl Group {
    pub fn of(pid: u32) -> Group {
        Group(imp::Group::of(pid))
    }

    /// 지금 도는 자손을 기억한다. Windows는 가운데 프로세스가 먼저 끝나면 그 아래를 찾을 수 없으므로, 곧 스스로 끝날 것을
    /// 기다렸다가 `kill`하려면 기다리기 전에 부른다. macOS에서는 할 일이 없다.
    pub fn hold(&self) {
        self.0.hold();
    }

    /// 아직 도는 것이 있는가.
    pub fn running(&self) -> bool {
        self.0.running()
    }

    /// 끝내 달라고 알린다(SIGTERM). Windows에는 알릴 방법이 없어 `kill`과 같다.
    pub fn terminate(&self) {
        self.0.terminate();
    }

    /// 모두 강제로 끝낸다. 띄운 자식이 먼저 끝났어도 남은 자손을 끝낸다.
    pub fn kill(&self) {
        self.0.kill();
    }
}

/// 이 프로세스 하나가 시작한 시각(1970년부터의 ms). 이미 끝났으면 없다. 번호가 다른 프로세스에 다시 쓰였는지 가릴 때 쓴다.
pub fn started_ms(pid: u32) -> Option<u64> {
    imp::started_ms(pid)
}

/// 우리가 거두지 않는 프로세스를 강제로 끝낸다(앞 core가 남긴 것). Windows는 자손까지 끝낸다.
pub fn kill(pid: u32) {
    imp::kill(pid);
}

/// 현재 사용자의 이 프로세스가 아직 있는가.
pub fn alive(pid: u32) -> bool {
    imp::alive(pid)
}
