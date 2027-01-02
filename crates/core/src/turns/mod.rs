//! `turns.jsonl`·`archive/` 읽기·쓰기·회전·스냅샷 파일 형식(spec/03 3.5·6.3·8.1·8.4절).
//!
//! 여기 함수는 파일만 다룬다. 쓰는 함수는 부른 쪽이 그 워크스페이스 쓰기 줄(`Queues::workspace`)을 쥔 채 부른다.
//! 스냅샷 커밋 절차(`ir.json.next`·`.staging`·`compaction.json`)는 `compaction`(B3-3)이 이 형식 함수로 한다.
//!
//! - `turns.jsonl`: 한 줄이 `TurnRecord` 하나(NDJSON). 서브 세션은 `sessions/<sid>/turns.jsonl`이고 압축·회전하지 않는다.
//! - 회전: 5MB 이상 또는 빈 줄이 아닌 줄이 1000개 이상이면 `archive/turns_<TS>.jsonl.archive`로 옮기고 빈 파일을 둔다.
//!   회전본은 지우지 않는다.
//! - 스냅샷 `archive/compressed_<TS>.jsonl`: 첫 줄 `{"type":"ir_snapshot","archivedAt","ir"}`, 나머지는 흡수된 턴.
//!   `<TS>`는 ISO 시각의 `:`·`.`를 `-`로 바꾼 것이라 이름 정렬이 시간 순이다.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;
use serde_json::Value;

use crate::fsutil::{atomic_write, iso_from};
use crate::registry::Registry;
use crate::types::{TurnRecord, turns_rotate};

/// 한 줄을 읽는다. 빈 줄·깨진 줄·`id`가 문자열이 아닌 줄은 없다.
fn parse_line(line: &str) -> Option<Value> {
    let t = line.trim();
    if t.is_empty() {
        return None;
    }
    let v: Value = serde_json::from_str(t).ok()?;
    v.get("id")?.as_str()?;
    Some(v)
}

fn read_text(path: &Path) -> std::io::Result<String> {
    match std::fs::read(path) {
        Ok(b) => Ok(String::from_utf8_lossy(&b).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// 턴 전부. 파일이 없으면 빈 목록. `TurnRecord` 모양이 아닌 줄은 건너뛴다.
pub fn read_all(path: &Path) -> std::io::Result<Vec<TurnRecord>> {
    Ok(read_text(path)?
        .split('\n')
        .filter_map(parse_line)
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

/// 기록된 턴 id(중복 방지용). 모양이 덜 맞아도 `id`가 있으면 센다.
pub fn read_ids(path: &Path) -> std::io::Result<HashSet<String>> {
    Ok(read_text(path)?
        .split('\n')
        .filter_map(parse_line)
        .filter_map(|v| v.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect())
}

fn line(turn: &TurnRecord) -> String {
    let mut s = serde_json::to_string(turn).expect("TurnRecord serializes");
    s.push('\n');
    s
}

/// 덧붙인다. 부모 폴더가 없으면 만든다. 덧붙이기 전에 꼬리를 복구한다(`repair_tail`).
pub fn append(path: &Path, turns: &[TurnRecord]) -> std::io::Result<()> {
    if turns.is_empty() {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let body: String = turns.iter().map(line).collect();
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    repair_open(&mut f)?;
    f.write_all(body.as_bytes())?;
    f.sync_data()
}

/// 앞 덧붙이기가 끊겨 마지막 줄이 개행 없이 남았으면 고친다. 그 줄이 완전한 JSON이면(개행만 빠졌다) 개행을 보태고,
/// 아니면(줄 가운데서 끊겼다) 그 줄을 잘라 낸다. 잘라 낸 턴은 cursor가 아직 그 앞에 있어 다음 읽기가 다시 쓴다.
/// 중복 거르기(`read_ids`)는 이 복구 뒤의 파일로 한다. 파일이 없으면 아무것도 하지 않는다.
pub fn repair_tail(path: &Path) -> std::io::Result<()> {
    match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
    {
        Ok(mut f) => repair_open(&mut f),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// `repair_tail`의 본문. 끝나면 `f`의 자리는 파일의 끝이다. 덧붙이기로 연 파일은 Windows에서 줄일 수 없어 쓰지 않는다.
fn repair_open(f: &mut std::fs::File) -> std::io::Result<()> {
    let read_at = |f: &mut std::fs::File, buf: &mut [u8], at| {
        f.seek(SeekFrom::Start(at))?;
        f.read_exact(buf)
    };
    let len = f.metadata()?.len();
    let mut last = [0u8; 1];
    if len == 0 || (read_at(f, &mut last, len - 1).is_ok() && last[0] == b'\n') {
        return f.seek(SeekFrom::End(0)).map(|_| ());
    }
    // 마지막 개행 다음 자리.
    let mut end = len;
    let mut keep = 0;
    let mut buf = vec![0u8; 64 * 1024];
    while end > 0 {
        let start = end.saturating_sub(buf.len() as u64);
        let chunk = &mut buf[..(end - start) as usize];
        read_at(f, chunk, start)?;
        if let Some(i) = chunk.iter().rposition(|&b| b == b'\n') {
            keep = start + i as u64 + 1;
            break;
        }
        end = start;
    }
    let mut tail = vec![0u8; (len - keep) as usize];
    read_at(f, &mut tail, keep)?;
    if serde_json::from_slice::<Value>(&tail).is_ok() {
        tracing::warn!("turns.jsonl 마지막 줄에 빠진 개행을 보탠다");
        f.write_all(b"\n")
    } else {
        tracing::warn!(
            "turns.jsonl의 잘린 마지막 줄({}바이트)을 잘라 낸다",
            len - keep
        );
        f.set_len(keep)?;
        f.seek(SeekFrom::End(0)).map(|_| ())
    }
}

/// 통째로 다시 쓴다(원자 쓰기). 빈 목록이면 빈 파일(메모리 초기화).
pub fn rewrite(path: &Path, turns: &[TurnRecord]) -> std::io::Result<()> {
    let body: String = turns.iter().map(line).collect();
    atomic_write(path, body.as_bytes())
}

/// 지금 파일을 다시 읽어 `ids`만 빼고 다시 쓴다(압축 커밋, spec/03 6.4절: 정제 중 들어온 턴 보존).
/// 다른 줄은 바이트 그대로 둔다.
pub fn drop_ids(path: &Path, ids: &HashSet<String>) -> std::io::Result<()> {
    let body: String = read_text(path)?
        .split('\n')
        .filter_map(|l| {
            let v = parse_line(l)?;
            let id = v.get("id").and_then(Value::as_str)?;
            (!ids.contains(id)).then(|| format!("{}\n", l.trim()))
        })
        .collect();
    atomic_write(path, body.as_bytes())
}

/// 회전 기준(5MB 이상 또는 1000줄 이상)에 닿았는가.
pub fn needs_rotation(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() >= turns_rotate::MAX_BYTES {
        return true;
    }
    read_text(path).is_ok_and(|t| {
        t.split('\n').filter(|l| !l.trim().is_empty()).count() >= turns_rotate::MAX_RECORDS
    })
}

/// 파일 이름에 쓰는 시각: ISO 시각의 `:`·`.`를 `-`로.
pub fn stamp(t: SystemTime) -> String {
    iso_from(t).replace([':', '.'], "-")
}

/// 기준에 닿았으면 `archive/turns_<TS>.jsonl.archive`로 옮기고 빈 `turns.jsonl`을 둔다. 옮긴 자리.
pub fn rotate_if_needed(
    turns_path: &Path,
    archive_dir: &Path,
    now: SystemTime,
) -> std::io::Result<Option<PathBuf>> {
    if !needs_rotation(turns_path) {
        return Ok(None);
    }
    std::fs::create_dir_all(archive_dir)?;
    let to = archive_dir.join(format!("turns_{}.jsonl.archive", stamp(now)));
    ergane_platform::fs::replace(turns_path, &to)?;
    std::fs::write(turns_path, b"")?;
    Ok(Some(to))
}

// ─── 스냅샷 ───

/// 스냅샷 파일 이름 `compressed_<TS>.jsonl`.
pub fn snapshot_name(now: SystemTime) -> String {
    format!("compressed_{}.jsonl", stamp(now))
}

/// 스냅샷 파일 내용: 첫 줄 `ir_snapshot`, 나머지는 흡수된 턴, 줄마다 개행.
pub fn snapshot_bytes(archived_at: &str, ir: &impl Serialize, turns: &[TurnRecord]) -> Vec<u8> {
    let head = serde_json::json!({ "type": "ir_snapshot", "archivedAt": archived_at, "ir": ir });
    let mut out = serde_json::to_string(&head).expect("snapshot serializes");
    out.push('\n');
    for t in turns {
        out.push_str(&line(t));
    }
    out.into_bytes()
}

fn is_snapshot(name: &str) -> bool {
    name.starts_with("compressed_") && name.ends_with(".jsonl")
}

/// 스냅샷 파일, 새것부터.
pub fn list_snapshots(archive_dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(archive_dir) else {
        return vec![];
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| is_snapshot(n))
        .collect();
    names.sort();
    names.reverse();
    names.into_iter().map(|n| archive_dir.join(n)).collect()
}

/// 스냅샷을 새것부터 `keep`개만 남기고 지운다(spec/03 8.4절 5단계). 지운 수.
pub fn prune_snapshots(archive_dir: &Path, keep: usize) -> usize {
    let mut n = 0;
    for p in list_snapshots(archive_dir).into_iter().skip(keep) {
        match std::fs::remove_file(&p) {
            Ok(()) => n += 1,
            Err(e) => tracing::warn!("스냅샷을 지우지 못했다 {}: {e}", p.display()),
        }
    }
    n
}

/// 스냅샷 하나의 요약(컨텍스트 화면).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotMeta {
    pub path: PathBuf,
    pub archived_at: String,
    /// IR의 `meta.updatedAt`, 없으면 `archivedAt`.
    pub updated_at: String,
    pub intent_goal: String,
    /// decisions·files·commands·tests·pending 항목 수.
    pub counts: [usize; 5],
}

/// 새것부터 `max`개 스냅샷의 요약. 첫 줄이 `ir_snapshot`이 아니거나 깨진 파일은 건너뛴다. 지우지 않는다.
pub fn snapshot_metas(archive_dir: &Path, max: usize) -> Vec<SnapshotMeta> {
    let mut out = vec![];
    for path in list_snapshots(archive_dir).into_iter().take(max) {
        let Ok(text) = read_text(&path) else { continue };
        let Ok(head) = serde_json::from_str::<Value>(text.split('\n').next().unwrap_or_default())
        else {
            continue;
        };
        let Some(ir) = head.get("ir").filter(|v| v.is_object()) else {
            continue;
        };
        if head.get("type").and_then(Value::as_str) != Some("ir_snapshot") {
            continue;
        }
        let s = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
        let archived_at = s(head.get("archivedAt")).unwrap_or_default();
        let count = |k: &str| ir.get(k).and_then(Value::as_array).map_or(0, Vec::len);
        out.push(SnapshotMeta {
            updated_at: s(ir.pointer("/meta/updatedAt")).unwrap_or_else(|| archived_at.clone()),
            archived_at,
            intent_goal: s(ir.pointer("/intent/goal")).unwrap_or_default(),
            counts: ["decisions", "files", "commands", "tests", "pending"].map(count),
            path,
        });
    }
    out
}

/// 압축으로 스냅샷에 간 턴(옛것부터) + `turns.jsonl`의 턴. 같은 id는 먼저 나온 것만 둔다(압축 도중 양쪽에 있을 수 있다).
pub fn read_history(turns_path: &Path, archive_dir: &Path) -> std::io::Result<Vec<TurnRecord>> {
    let mut all = vec![];
    for snap in list_snapshots(archive_dir).into_iter().rev() {
        let Ok(text) = read_text(&snap) else { continue };
        for l in text.split('\n') {
            let Some(v) = parse_line(l) else { continue };
            if let Ok(t) = serde_json::from_value::<TurnRecord>(v) {
                all.push(t);
            }
        }
    }
    all.extend(read_all(turns_path)?);
    let mut seen = HashSet::new();
    all.retain(|t| seen.insert(t.id.clone()));
    Ok(all)
}

/// 사용자 글과 답변 본문 바이트 합(압축 트리거).
pub fn sum_bytes(turns: &[TurnRecord]) -> u64 {
    turns
        .iter()
        .map(|t| t.user_bytes + t.assistant_body_bytes)
        .sum()
}

pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;
    use crate::types::TurnToolCall;

    fn turn(id: &str) -> TurnRecord {
        TurnRecord {
            id: id.into(),
            workspace_id: "w1".into(),
            session_id: "s1".into(),
            model: Harness::Claude,
            started_at: "a".into(),
            completed_at: "b".into(),
            user: "질문".into(),
            user_bytes: 6,
            assistant_body: "답".into(),
            assistant_body_bytes: 3,
            tool_calls: vec![TurnToolCall {
                tool: "Read".into(),
                arg: "{}".into(),
                summary: None,
            }],
        }
    }

    // 잡는 결함: 회전 기준의 경계가 어긋난다(5MB·1000줄에서 '이상'이 아니라 '초과'로 세거나 빈 줄을 센다).
    // 회전은 턴 기록 시험의 단계 읽기가 지나지 않는 길이다. 기대값은 spec/03 8.1절 기준에서 손으로 구했다.
    #[test]
    fn rotation_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("turns.jsonl");
        let arch = dir.path().join("archive");
        let t0 = SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(1_700_000_000_123);

        std::fs::write(&p, "{\"id\":\"x\"}\n\n".repeat(999)).unwrap();
        assert_eq!(rotate_if_needed(&p, &arch, t0).unwrap(), None, "999줄");
        std::fs::write(&p, "{\"id\":\"x\"}\n".repeat(1000)).unwrap();
        let to = rotate_if_needed(&p, &arch, t0).unwrap().expect("1000줄");
        assert_eq!(
            to.file_name().unwrap(),
            "turns_2023-11-14T22-13-20-123Z.jsonl.archive"
        );
        assert_eq!(
            std::fs::read(&to).unwrap().len(),
            11 * 1000,
            "옮긴 쪽에 내용"
        );
        assert_eq!(std::fs::read(&p).unwrap(), b"", "빈 turns.jsonl");

        let max = turns_rotate::MAX_BYTES as usize;
        std::fs::write(&p, vec![b'x'; max - 1]).unwrap();
        assert!(!needs_rotation(&p), "5MB - 1바이트");
        std::fs::write(&p, vec![b'x'; max]).unwrap();
        assert!(needs_rotation(&p), "5MB");
    }

    // 잡는 결함: 스냅샷 파일 형식(첫 줄 칸 순서·줄 끝)이 바뀌어 지금 TS가 쓴 스냅샷·컨텍스트 화면과 어긋난다.
    // 형식이 계약이라 바이트로 본다. 기대값은 TS `stageCompactedTurns`의 JSON.stringify 모양을 손으로 옮겼다.
    #[test]
    fn snapshot_format() {
        let ir = serde_json::json!({"contextId":"c","meta":{"updatedAt":"u"},"intent":{"goal":"g"},"decisions":[1,2]});
        let bytes = snapshot_bytes("2026-01-02T03:04:05.000Z", &ir, &[turn("t1")]);
        let expected = concat!(
            r#"{"type":"ir_snapshot","archivedAt":"2026-01-02T03:04:05.000Z","ir":{"contextId":"c","meta":{"updatedAt":"u"},"intent":{"goal":"g"},"decisions":[1,2]}}"#,
            "\n",
            r#"{"id":"t1","workspaceId":"w1","sessionId":"s1","model":"claude","startedAt":"a","completedAt":"b","user":"질문","userBytes":6,"assistantBody":"답","assistantBodyBytes":3,"toolCalls":[{"tool":"Read","arg":"{}"}]}"#,
            "\n"
        );
        assert_eq!(String::from_utf8(bytes.clone()).unwrap(), expected);

        let dir = tempfile::tempdir().unwrap();
        let t0 = SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(1_700_000_000_123);
        let t1 = t0 + std::time::Duration::from_secs(1);
        std::fs::write(dir.path().join(snapshot_name(t0)), &bytes).unwrap();
        std::fs::write(dir.path().join(snapshot_name(t1)), &bytes).unwrap();
        let metas = snapshot_metas(dir.path(), 5);
        assert_eq!(metas.len(), 2);
        assert!(metas[0].path.ends_with(snapshot_name(t1)), "새것부터");
        assert_eq!(
            (
                metas[0].updated_at.as_str(),
                metas[0].intent_goal.as_str(),
                metas[0].counts
            ),
            ("u", "g", [2, 0, 0, 0, 0])
        );
        assert_eq!(prune_snapshots(dir.path(), 1), 1);
        assert_eq!(
            list_snapshots(dir.path()),
            vec![dir.path().join(snapshot_name(t1))]
        );
    }

    // 잡는 결함: 압축 커밋이 정제 중 들어온 턴을 지우거나, 기록 읽기가 스냅샷과 turns.jsonl 양쪽에 남은 턴을 두 번 낸다.
    #[test]
    fn drop_ids_and_history() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("turns.jsonl");
        let arch = dir.path().join("archive");
        append(&p, &[turn("t1"), turn("t2"), turn("t3")]).unwrap();
        std::fs::create_dir_all(&arch).unwrap();
        let t0 = SystemTime::UNIX_EPOCH;
        std::fs::write(
            arch.join(snapshot_name(t0)),
            snapshot_bytes("x", &serde_json::json!({}), &[turn("t0"), turn("t1")]),
        )
        .unwrap();
        drop_ids(&p, &HashSet::from(["t1".to_owned()])).unwrap();
        let ids: Vec<String> = read_all(&p).unwrap().into_iter().map(|t| t.id).collect();
        assert_eq!(ids, ["t2", "t3"]);
        append(&p, &[turn("t1")]).unwrap();
        let hist: Vec<String> = read_history(&p, &arch)
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(hist, ["t0", "t1", "t2", "t3"]);
    }
}
