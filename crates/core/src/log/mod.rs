//! core 로그 `logs/core.log`. 1MB를 넘으면 `core.log.1`로 옮기고 새로 쓴다(spec/03 6.2절).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::paths::Paths;
use crate::registry::Registry;

pub const MAX_LOG_BYTES: u64 = 1024 * 1024;

struct State {
    file: Option<File>,
    size: u64,
}

/// 회전하는 로그 파일.
pub struct RotatingLog {
    path: PathBuf,
    max: u64,
    state: Mutex<State>,
}

impl RotatingLog {
    pub fn open(path: &Path, max: u64) -> std::io::Result<RotatingLog> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let size = file.metadata()?.len();
        Ok(RotatingLog {
            path: path.to_path_buf(),
            max,
            state: Mutex::new(State {
                file: Some(file),
                size,
            }),
        })
    }

    fn rotated_path(&self) -> PathBuf {
        let mut name = self
            .path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        name.push(".1");
        self.path.with_file_name(name)
    }

    pub fn write_bytes(&self, buf: &[u8]) -> std::io::Result<()> {
        let mut s = self.state.lock().expect("log");
        if s.size > 0 && s.size + buf.len() as u64 > self.max {
            s.file = None;
            std::fs::rename(&self.path, self.rotated_path())?;
            s.file = Some(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.path)?,
            );
            s.size = 0;
        }
        if let Some(f) = s.file.as_mut() {
            f.write_all(buf)?;
        }
        s.size += buf.len() as u64;
        Ok(())
    }
}

/// tracing이 쓰는 핸들.
#[derive(Clone)]
pub struct LogWriter(Arc<RotatingLog>);

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write_bytes(buf)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 프로세스 전역 로그를 `core.log`로 건다. 이미 걸려 있으면 그대로 둔다.
pub fn init(paths: &Paths) -> std::io::Result<()> {
    let log = Arc::new(RotatingLog::open(&paths.core_log(), MAX_LOG_BYTES)?);
    let writer = LogWriter(log);
    let _ = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_target(false)
        .with_writer(move || writer.clone())
        .try_init();
    Ok(())
}

pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 회전이 걸리지 않으면 core.log가 끝없이 자란다.
    #[test]
    fn rotates_past_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("core.log");
        let log = RotatingLog::open(&path, 100).unwrap();
        log.write_bytes(&[b'a'; 60]).unwrap();
        log.write_bytes(&[b'b'; 60]).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("core.log.1")).unwrap(),
            vec![b'a'; 60]
        );
        assert_eq!(std::fs::read(&path).unwrap(), vec![b'b'; 60]);
    }
}
