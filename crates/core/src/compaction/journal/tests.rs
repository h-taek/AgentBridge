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
