//! core 로그 `logs/core.log`. 1MB를 넘으면 `core.log.1`로 옮기고 새로 쓴다(spec/03 6.2절).

use std::io::Write;
use std::sync::{Arc, Mutex};

use ergane_shared::log::{MAX_BYTES, RotatingLog};

use crate::paths::Paths;
use crate::registry::Registry;

/// tracing이 쓰는 핸들.
#[derive(Clone)]
pub struct LogWriter(Arc<Mutex<RotatingLog>>);

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("log").write(buf)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 프로세스 전역 로그를 `core.log`로 건다. 이미 걸려 있으면 그대로 둔다.
pub fn init(paths: &Paths) -> std::io::Result<()> {
    let log = Arc::new(Mutex::new(RotatingLog::open(&paths.core_log(), MAX_BYTES)?));
    let writer = LogWriter(log);
    let _ = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_target(false)
        .with_writer(move || writer.clone())
        .try_init();
    Ok(())
}

pub fn register(_r: &mut Registry) {}
