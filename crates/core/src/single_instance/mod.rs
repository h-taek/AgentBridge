//! 한 기기 하나 보장: `core.lock` 배타 잠금, `core.json`, 남은 소켓 지우기(spec/03 2.1절).
//! `self-install`(B2-4)도 같은 잠금을 잡는다(spec/03 12.1절).

use std::fs::{File, OpenOptions};
use std::path::Path;

use ergane_platform::ipc::Endpoint;

use crate::fsutil::{atomic_write, now_iso};
use crate::paths::Paths;
use crate::protocol::{CoreInfo, PROTOCOL};
use crate::registry::Registry;

/// 쥐고 있는 동안 잠금이 유지된다. 프로세스가 죽으면 OS가 놓는다.
pub struct InstanceLock {
    file: File,
}

impl InstanceLock {
    /// 기다리지 않고 잡아 본다. 다른 쪽이 쥐고 있으면 `Ok(None)`.
    pub fn try_acquire(path: &Path) -> std::io::Result<Option<InstanceLock>> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        match rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(InstanceLock { file })),
            Err(e) if e == rustix::io::Errno::WOULDBLOCK => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn release(self) {
        let _ = rustix::fs::flock(&self.file, rustix::fs::FlockOperation::Unlock);
    }
}

/// 잠금을 잡은 core가 소켓을 열기 전에 남은 소켓 파일을 지운다.
pub fn remove_stale_socket(paths: &Paths) -> std::io::Result<()> {
    match std::fs::remove_file(paths.core_sock()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub fn write_core_json(
    paths: &Paths,
    version: &str,
    endpoint: &Endpoint,
) -> std::io::Result<CoreInfo> {
    let info = CoreInfo {
        pid: std::process::id(),
        version: version.to_owned(),
        protocol: PROTOCOL,
        started_at: now_iso(),
        endpoint: endpoint.published(),
    };
    let mut bytes = serde_json::to_vec_pretty(&info).map_err(std::io::Error::other)?;
    bytes.push(b'\n');
    atomic_write(&paths.core_json(), &bytes)?;
    Ok(info)
}

pub fn read_core_json(paths: &Paths) -> Option<CoreInfo> {
    serde_json::from_slice(&std::fs::read(paths.core_json()).ok()?).ok()
}

pub fn register(_r: &mut Registry) {}
