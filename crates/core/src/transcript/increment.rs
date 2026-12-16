//! transcript 증분 읽기(spec/03 8.1절): byte offset부터 끝까지 읽어 완전한 줄(개행으로 끝난 줄)만 JSON으로 읽는다.
//!
//! - 개행 없는 마지막 줄은 남겨 두고 offset을 마지막 개행 다음까지만 옮긴다.
//! - 깨진 줄은 그 줄만 건너뛴다.
//! - 파일이 offset보다 작으면 처음부터 읽고(`restarted`), 위치는 0부터 센다.
//! - 위치는 파일 바이트로 센다(잘못된 UTF-8이 있어도 줄 위치가 어긋나지 않는다).

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;

use super::js;

#[derive(Debug, Clone, PartialEq)]
pub struct Increment {
    pub records: Vec<Value>,
    /// `records[i]`가 나온 줄의 시작 바이트(절대).
    pub offsets: Vec<u64>,
    /// 마지막 완전한 줄 다음(절대). 완전한 줄이 없으면 읽기 시작 위치 그대로다.
    pub offset: u64,
    pub restarted: bool,
}

pub fn read_jsonl_increment(path: &Path, from: u64) -> std::io::Result<Increment> {
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        // 파일이 없으면(아직 생기지 않음, 지워짐) 읽을 것이 없다. 처음부터 다시 읽는 것이 아니다.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            tracing::debug!("transcript가 없어 읽지 않는다: {}", path.display());
            return Ok(Increment {
                records: vec![],
                offsets: vec![],
                offset: from,
                restarted: false,
            });
        }
        Err(e) => return Err(e),
    };
    let size = f.metadata()?.len();
    let start = if size < from { 0 } else { from };
    let restarted = start < from;
    let empty = Increment {
        records: vec![],
        offsets: vec![],
        offset: from,
        restarted,
    };
    if size <= start {
        return Ok(empty);
    }
    f.seek(SeekFrom::Start(start))?;
    let mut data = Vec::with_capacity((size - start) as usize);
    f.take(size - start).read_to_end(&mut data)?;
    let Some(last_nl) = data.iter().rposition(|&b| b == b'\n') else {
        return Ok(empty);
    };
    let mut records = vec![];
    let mut offsets = vec![];
    let mut pos = start;
    for line in data[..last_nl].split(|&b| b == b'\n') {
        let line_start = pos;
        pos += line.len() as u64 + 1;
        let text = String::from_utf8_lossy(line);
        let t = js::trim(&text);
        if t.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(t) {
            records.push(v);
            offsets.push(line_start);
        }
    }
    Ok(Increment {
        records,
        offsets,
        offset: start + last_nl as u64 + 1,
        restarted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 줄 위치를 글자로 세거나 0 기준으로 다시 세지 않아, 파일이 줄어든 뒤 cursor가 파일 크기 아래로 돌아오지
    // 못하고 매번 처음부터 다시 읽는다(TS watcher 시험 '파일이 cursor보다 작으면'). 정답 파일의 단계 읽기는 파일이
    // 줄어드는 길을 지나지 않는다. 기대값은 손으로 센 바이트 위치.
    #[test]
    fn shrunk_file_restarts_from_zero() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        std::fs::write(&p, "{\"a\":\"가\"}\n깨짐\n{\"b\":2}\n{\"c\"").unwrap();
        let inc = read_jsonl_increment(&p, 100).unwrap();
        assert!(inc.restarted);
        assert_eq!(inc.offsets, vec![0, 19]);
        assert_eq!(inc.offset, 27);
        assert_eq!(inc.records.len(), 2);
    }
}
