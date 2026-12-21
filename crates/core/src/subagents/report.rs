//! 서브 보고 읽음 표시(spec/02 4.10절 '안 읽은 보고'). 켜는 쪽은 종료 훅이 남기는 `turn-signal.json`의 `complete`·`at`이고,
//! 끄는 쪽은 `agent read`가 쓰는 `report-read.json`의 `at`이다. 둘의 시각을 견줘 판정하므로 장부를 따로 두지 않는다.

use std::path::Path;

use serde_json::Value;

use crate::fsutil::atomic_write;

/// `turn-signal.json`에서 읽은 종료 신호.
pub(crate) struct Signal {
    pub complete: bool,
    /// 실패 종료(`failed`)면 하니스가 준 오류 항목(`failure`)의 한 줄 JSON(spec/03 10.3절).
    pub failure: Option<String>,
    pub at: u64,
}

/// `turn-signal.json`의 `{ complete, failed, failure, at }`. 없거나 깨졌으면 `None`.
pub(crate) fn read_signal(path: &Path) -> Option<Signal> {
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let at = v
        .get("at")?
        .as_f64()
        .filter(|f| f.is_finite() && *f >= 0.0)? as u64;
    let failure = (v.get("failed").and_then(Value::as_bool) == Some(true)).then(|| {
        v.get("failure")
            .cloned()
            .unwrap_or_else(|| Value::Object(Default::default()))
            .to_string()
    });
    Some(Signal {
        complete: v.get("complete").and_then(Value::as_bool) == Some(true),
        failure,
        at,
    })
}

/// 읽음 표시 시각. 없거나 깨졌으면 0(아직 안 읽음).
pub(crate) fn read_mark(path: &Path) -> u64 {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.get("at").and_then(Value::as_f64))
        .filter(|f| f.is_finite() && *f >= 0.0)
        .map_or(0, |f| f as u64)
}

/// 안 읽은 보고: 완료 신호나 실패 종료 신호(미완이 아닌 종료 신호)가 마지막 읽음 표시보다 뒤.
pub(crate) fn is_unread(signal: &Path, mark: &Path) -> bool {
    read_signal(signal)
        .is_some_and(|s| (s.complete || s.failure.is_some()) && s.at > read_mark(mark))
}

/// 읽음 표시를 쓴다(`agent read`만 부른다).
pub(crate) fn mark_read(mark: &Path, at: u64) -> std::io::Result<()> {
    if let Some(dir) = mark.parent() {
        std::fs::create_dir_all(dir)?;
    }
    atomic_write(mark, serde_json::json!({ "at": at }).to_string().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 미완 신호(서브를 기다리며 멈춘 지점)를 안 읽은 보고로 치거나, 읽은 뒤에도 같은 신호로 다시 깨운다.
    // 기대값 출처: spec/02 4.10절 '안 읽은 보고'.
    #[test]
    fn unread_needs_complete_signal_after_mark() {
        let d = tempfile::tempdir().unwrap();
        let (sig, mark) = (d.path().join("turn-signal.json"), d.path().join("r.json"));
        assert!(!is_unread(&sig, &mark), "신호가 없으면 안 읽은 것이 아니다");
        std::fs::write(&sig, r#"{"complete":false,"at":100}"#).unwrap();
        assert!(!is_unread(&sig, &mark), "미완 신호");
        std::fs::write(&sig, r#"{"complete":true,"at":100}"#).unwrap();
        assert!(is_unread(&sig, &mark));
        mark_read(&mark, 100).unwrap();
        assert!(!is_unread(&sig, &mark), "같은 시각은 읽은 것");
        std::fs::write(&sig, r#"{"complete":true,"at":101}"#).unwrap();
        assert!(is_unread(&sig, &mark));
    }
}
