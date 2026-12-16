use crate::compaction::{
    in_progress, recover,
    tests::{T, WS, core, make_ir, record},
};

use super::*;

#[tokio::test]
async fn startup_rolls_forward_only_after_journal_exists() {
    for step in 0..6 {
        let (_tmp, core) = core();
        let files = Files::new(core.paths(), WS);
        let previous = make_ir("before");
        let next = make_ir("after");
        let records = [record(0), record(1)];
        let final_path = files
            .archive
            .join("compressed_2026-01-02T03-04-05-000Z.jsonl");
        let staged = final_path.with_extension("jsonl.staging");
        let snapshot = turns::snapshot_bytes(T, &previous, &records[..1]);

        ir::write(&files.current, &previous).unwrap();
        turns::rewrite(&files.turns, &records).unwrap();
        ir::write(&files.next, &next).unwrap();
        if step >= 1 {
            atomic_write(&staged, &snapshot).unwrap();
        }
        if step >= 2 {
            atomic_write(&files.journal, br#"{"processedTurnIds":["0"],"snapshot":"compressed_2026-01-02T03-04-05-000Z.jsonl.staging"}"#).unwrap();
            assert!(in_progress(core.paths(), WS));
        }
        if step >= 3 {
            fs::rename(&files.next, &files.current).unwrap();
        }
        if step >= 4 {
            turns::rewrite(&files.turns, &records[1..]).unwrap();
        }
        if step >= 5 {
            fs::rename(&staged, &final_path).unwrap();
        }

        // startup can be repeated without changing the recovered content
        for _ in 0..2 {
            recover(&core).await.unwrap();
            assert!(!files.next.exists(), "step {step}");
            assert!(!staged.exists(), "step {step}");
            assert!(!in_progress(core.paths(), WS), "step {step}");
            let current = ir::read(&files.current).unwrap().unwrap();
            let live = turns::read_all(&files.turns).unwrap();
            if step < 2 {
                assert_eq!(current, previous, "step {step}");
                assert_eq!(live, records, "step {step}");
                assert!(!final_path.exists(), "step {step}");
            } else {
                assert_eq!(current, next, "step {step}");
                assert_eq!(live, records[1..], "step {step}");
                assert_eq!(fs::read(&final_path).unwrap(), snapshot, "step {step}");
            }
        }
    }
}

// 잡는 결함: 새 스냅숏이 없는 커밋(처리한 턴이 없어 IR만 바뀜)도 상한을 적용해 오래된 스냅숏을 지운다(spec/03 8.4절 5단계: 새 스냅숏을 커밋할 때만).
// 경우: 상한(5)보다 많은 스냅숏 8개가 있는 워크스페이스에 processed가 빈 커밋.
#[test]
fn commit_without_new_snapshot_keeps_every_snapshot() {
    let (_tmp, core) = core();
    let files = Files::new(core.paths(), WS);
    fs::create_dir_all(&files.archive).unwrap();
    for i in 1..=8u64 {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(86_400 * i);
        fs::write(files.archive.join(turns::snapshot_name(at)), "{}\n").unwrap();
    }
    let previous = make_ir("before");
    ir::write(&files.current, &previous).unwrap();

    files
        .commit(
            &make_ir("after"),
            Some(&previous),
            &[],
            SystemTime::now(),
            5,
        )
        .unwrap();

    assert_eq!(turns::list_snapshots(&files.archive).len(), 8);
    assert_eq!(ir::read(&files.current).unwrap().unwrap(), make_ir("after"));
}
