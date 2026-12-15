use std::time::Duration;

use tokio::sync::Notify;

use crate::error::ErrorKind;
use crate::paths::HomeEnv;
use crate::registry::BoxFuture;

use super::*;

pub(super) const WS: &str = "golden";
pub(super) const T: &str = "2026-01-02T03:04:05.000Z";

pub(super) fn core() -> (tempfile::TempDir, Core) {
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    let paths = Paths::new(&home, false);
    workspace_store::write_workspace(
        &paths,
        WS,
        &workspace_store::new_doc(WS, "/golden/project", T),
    )
    .unwrap();
    let core = Core::new(
        home,
        paths,
        "test".into(),
        Default::default(),
        Duration::from_secs(5),
        Registry::new(),
    );
    (tmp, core)
}

pub(super) fn record(id: usize) -> TurnRecord {
    TurnRecord {
        id: id.to_string(),
        workspace_id: WS.into(),
        session_id: "session".into(),
        model: Harness::Codex,
        started_at: T.into(),
        completed_at: T.into(),
        user: format!("user #{id}"),
        user_bytes: 8,
        assistant_body: "answer".into(),
        assistant_body_bytes: 6,
        tool_calls: vec![],
    }
}

pub(super) fn make_ir(goal: &str) -> Ir {
    let json = serde_json::json!({"intent":{"goal":goal}});
    ir::parse_output(&json.to_string()).unwrap().assemble(
        WS,
        "/golden/project",
        Harness::Claude,
        None,
        T,
    )
}

#[derive(Default)]
struct WaitingRunner {
    started: Notify,
    finish: Notify,
}

impl Runner for WaitingRunner {
    fn run<'a>(
        &'a self,
        _core: &'a Core,
        _harness: Harness,
        _cwd: &'a Path,
        _prompt: &'a str,
    ) -> BoxFuture<'a, Result<String, RefineOutcome>> {
        Box::pin(async move {
            self.started.notify_one();
            self.finish.notified().await;
            Ok(r#"{"intent":{"goal":"refined"}}"#.into())
        })
    }
}

fn scheduled(
    core: &Core,
    runner: Arc<WaitingRunner>,
) -> tokio::task::JoinHandle<ContextRefineResult> {
    let scheduler = Scheduler { runner };
    let core = core.clone();
    let job = Job::claim(core.paths(), WS).unwrap();
    tokio::spawn(async move { scheduler.run(&core, WS, Mode::Manual, job).await.unwrap() })
}

async fn wait_started(runner: &WaitingRunner) {
    tokio::time::timeout(Duration::from_secs(2), runner.started.notified())
        .await
        .unwrap();
}

#[tokio::test]
async fn commits_only_selected_ids_and_reset_is_busy_during_refine() {
    let (_tmp, core) = core();
    let files = Files::new(core.paths(), WS);
    let records: Vec<_> = (0..6).map(record).collect();
    turns::rewrite(&files.turns, &records).unwrap();
    let runner = Arc::new(WaitingRunner::default());
    let task = scheduled(&core, runner.clone());
    wait_started(&runner).await;

    assert_eq!(reset(&core, WS).await.unwrap_err().kind, ErrorKind::Busy);
    let added = record(6);
    core.queues()
        .workspace(WS)
        .run(|| async {
            turns::append(&files.turns, std::slice::from_ref(&added)).unwrap();
        })
        .await
        .unwrap();

    runner.finish.notify_one();
    assert_eq!(task.await.unwrap().outcome, RefineOutcome::Success);
    assert_eq!(
        turns::read_all(&files.turns).unwrap(),
        records[3..]
            .iter()
            .cloned()
            .chain([added])
            .collect::<Vec<_>>()
    );
    let context = get_context(&core, WS).await.unwrap();
    assert_eq!(context.ir_source, IrSource::Current);
    assert_eq!(context.ir.unwrap().intent.goal, "refined");
    assert!(context.snapshots.is_empty(), "첫 압축에는 스냅샷이 없다");

    reset(&core, WS).await.unwrap();
    let cleared = get_context(&core, WS).await.unwrap();
    assert_eq!(cleared.ir_source, IrSource::None);
    assert!(cleared.turns.is_empty());
}

// The transcript caller will make this decision while holding the workspace lane.
async fn rotate(core: &Core, files: &Files, now: SystemTime) -> Option<PathBuf> {
    core.queues()
        .workspace(WS)
        .run(|| async {
            if in_progress(core.paths(), WS) {
                return None;
            }
            turns::rotate_if_needed(&files.turns, &files.archive, now).unwrap()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn rotation_before_commit_defers_and_rotation_after_commit_excludes_absorbed_turns() {
    let (_tmp, core) = core();
    let files = Files::new(core.paths(), WS);
    ir::write(&files.current, &make_ir("old")).unwrap();
    let records: Vec<_> = (0..1000).map(record).collect();
    turns::rewrite(&files.turns, &records).unwrap();
    let runner = Arc::new(WaitingRunner::default());
    let task = scheduled(&core, runner.clone());

    let now = SystemTime::now();
    assert!(
        rotate(&core, &files, now).await.is_none(),
        "정제 입력을 읽기 전에도 회전을 미룬다"
    );
    wait_started(&runner).await;
    assert!(
        rotate(&core, &files, now).await.is_none(),
        "정제 중에도 회전을 미룬다"
    );
    assert_eq!(turns::read_all(&files.turns).unwrap(), records);

    let arrivals: Vec<_> = (1000..2000).map(record).collect();
    core.queues()
        .workspace(WS)
        .run(|| async {
            turns::append(&files.turns, &arrivals).unwrap();
        })
        .await
        .unwrap();
    runner.finish.notify_one();
    assert_eq!(task.await.unwrap().outcome, RefineOutcome::Success);

    let rotated = rotate(&core, &files, now).await.expect("커밋 이후 회전");
    let archived = turns::read_all(&rotated).unwrap();
    let snapshots = turns::list_snapshots(&files.archive);
    assert_eq!(snapshots.len(), 1);
    let absorbed = turns::read_all(&snapshots[0]).unwrap();
    assert!(!absorbed.is_empty());
    assert_eq!(
        absorbed.into_iter().chain(archived).collect::<Vec<_>>(),
        records.into_iter().chain(arrivals).collect::<Vec<_>>()
    );
    assert!(turns::read_all(&files.turns).unwrap().is_empty());
}

#[tokio::test]
async fn completed_rotation_stays_outside_the_next_compaction_range() {
    let (_tmp, core) = core();
    let files = Files::new(core.paths(), WS);
    ir::write(&files.current, &make_ir("old")).unwrap();
    let prior: Vec<_> = (0..1000).map(record).collect();
    turns::rewrite(&files.turns, &prior).unwrap();
    let rotated = rotate(&core, &files, SystemTime::now())
        .await
        .expect("rotation already finished");
    let current: Vec<_> = (1000..1006).map(record).collect();
    turns::append(&files.turns, &current).unwrap();

    let runner = Arc::new(WaitingRunner::default());
    let task = scheduled(&core, runner.clone());
    wait_started(&runner).await;
    runner.finish.notify_one();
    assert_eq!(task.await.unwrap().outcome, RefineOutcome::Success);

    assert_eq!(turns::read_all(&rotated).unwrap(), prior);
    let snapshot = turns::list_snapshots(&files.archive).pop().unwrap();
    assert_eq!(turns::read_all(&snapshot).unwrap(), current[..3]);
    assert_eq!(turns::read_all(&files.turns).unwrap(), current[3..]);
}

#[tokio::test]
async fn missing_current_ir_uses_latest_snapshot_in_context() {
    let (_tmp, core) = core();
    let files = Files::new(core.paths(), WS);
    let now = SystemTime::now();
    let older = files
        .archive
        .join(turns::snapshot_name(now - Duration::from_secs(1)));
    let latest = files.archive.join(turns::snapshot_name(now));
    crate::fsutil::atomic_write(&older, &turns::snapshot_bytes(T, &make_ir("older"), &[])).unwrap();
    crate::fsutil::atomic_write(
        &latest,
        &turns::snapshot_bytes(T, &make_ir("latest"), &[record(1)]),
    )
    .unwrap();
    let context = get_context(&core, WS).await.unwrap();
    assert_eq!(context.ir_source, IrSource::Snapshot);
    assert_eq!(context.ir.unwrap().intent.goal, "latest");
    assert_eq!(context.snapshots[0].turn_count, 1);
    assert_eq!(context.snapshots[1].ir.intent.goal, "older");
}

#[test]
fn trigger_uses_turn_count_or_body_size() {
    let mut records: Vec<_> = (0..6).map(record).collect();
    assert!(should_compact(&records));
    records.pop();
    assert!(!should_compact(&records));
    records[0].assistant_body = "한".repeat(64 * 1024);
    assert!(should_compact(&records));
    assert!(!should_compact(&records[..3]));
}
