//! 로그 파일 돌리기: 한도를 넘으면 `<이름>.1`로 옮기고 새로 쓴다(spec/03 6.2절).

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// 로그 파일의 한도.
pub const MAX_BYTES: u64 = 1024 * 1024;

pub struct RotatingLog {
    path: PathBuf,
    max: u64,
    file: Option<File>,
    size: u64,
}

impl RotatingLog {
    /// 부모 폴더가 없으면 만든다. 있던 기록 뒤에 잇는다.
    pub fn open(path: &Path, max: u64) -> io::Result<RotatingLog> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = append(path)?;
        let size = file.metadata()?.len();
        Ok(RotatingLog {
            path: path.to_path_buf(),
            max,
            file: Some(file),
            size,
        })
    }

    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.size > 0 && self.size + bytes.len() as u64 > self.max {
            // 열려 있는 파일을 옮기지 못하는 운영체제가 있어 먼저 닫는다.
            self.file = None;
            let mut old = self.path.clone().into_os_string();
            old.push(".1");
            // 옮기지 못하면(다른 프로그램이 앞 기록을 잡고 있다) 있던 파일에 이어 쓰고 다음에 다시 옮긴다.
            if std::fs::rename(&self.path, old).is_ok() {
                self.size = 0;
            }
        }
        let file = match &mut self.file {
            Some(file) => file,
            none => none.insert(append(&self.path)?),
        };
        file.write_all(bytes)?;
        self.size += bytes.len() as u64;
        Ok(())
    }
}

fn append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 로그가 끝없이 자라거나, 넘길 때 앞 기록을 잃는다. 다시 켜면 앞 기록을 지우고 새로 쓴다.
    #[test]
    fn the_log_rolls_over_and_continues_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs").join("x.log");
        RotatingLog::open(&path, 100)
            .unwrap()
            .write(&[b'a'; 60])
            .unwrap();
        let mut log = RotatingLog::open(&path, 100).unwrap();
        log.write(&[b'b'; 30]).unwrap();
        log.write(&[b'c'; 60]).unwrap();
        let old = std::fs::read(path.with_file_name("x.log.1")).unwrap();
        assert_eq!(old, [vec![b'a'; 60], vec![b'b'; 30]].concat());
        assert_eq!(std::fs::read(&path).unwrap(), vec![b'c'; 60]);
    }
}
