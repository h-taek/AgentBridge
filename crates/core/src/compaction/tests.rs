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
    workspace_store::write_workspace(&paths, WS, &workspace_store::new_doc(WS, &project(), T))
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

/// 워크스페이스의 폴더. 두 운영체제에서 모두 절대 경로인 글이다.
fn project() -> String {
    ergane_platform::path::stored(&std::env::temp_dir().join("golden-project"))
}

pub(super) fn make_ir(goal: &str) -> Ir {
    let json = serde_json::json!({"intent":{"goal":goal}});
    ir::parse_output(&json.to_string())
        .unwrap()
        .assemble(WS, &project(), Harness::Claude, None, T)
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
        _source: Option<&'a SourceChat>,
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

    // The job's end does the deferred rotation, after its commit.
    let rotated: Vec<_> = fs::read_dir(&files.archive)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(".jsonl.archive"))
        .collect();
    assert_eq!(rotated.len(), 1, "커밋 이후 회전");
    let archived = turns::read_all(&rotated[0]).unwrap();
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

async fn wait_idle(core: &Core) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while in_progress(core.paths(), WS) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

fn set_settings(core: &Core, values: crate::settings::SettingsValues) {
    core.replace_settings(crate::settings::Loaded {
        values,
        ..Default::default()
    });
}

#[tokio::test]
async fn background_refine_neither_delays_shutdown_nor_touches_turns_after_it() {
    let (_tmp, core) = core();
    let files = Files::new(core.paths(), WS);
    // Over the rotation threshold too: the job end must not rotate them away either.
    let records: Vec<_> = (0..1000).map(record).collect();
    turns::rewrite(&files.turns, &records).unwrap();
    let runner = Arc::new(WaitingRunner::default());
    Scheduler {
        runner: runner.clone(),
    }
    .check(core.clone(), WS.into());
    wait_started(&runner).await;

    let began = std::time::Instant::now();
    core.shutdown(crate::protocol::CloseReason::Idle).await;
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "정제가 도는 동안에도 내려가기를 붙잡지 않는다: {:?}",
        began.elapsed()
    );

    runner.finish.notify_one();
    settle(&core).await;
    assert_eq!(
        turns::read_all(&files.turns).unwrap(),
        records,
        "턴은 남는다(회전도 하지 않는다)"
    );
    assert!(
        ir::read(&files.current).unwrap().is_none(),
        "커밋하지 않는다"
    );
}

#[tokio::test]
async fn ir_last_model_is_the_conversation_harness_not_the_refiner() {
    let (_tmp, core) = core();
    set_settings(
        &core,
        crate::settings::SettingsValues {
            refine_policy: RefinePolicy::Fixed,
            refine_fixed_cli: Harness::Agy,
            ..Default::default()
        },
    );
    let files = Files::new(core.paths(), WS);
    let runner = Arc::new(WaitingRunner::default());
    let scheduler = Scheduler {
        runner: runner.clone(),
    };
    let finish_next = || runner.finish.notify_one();

    // 자동: 대화를 일으킨 하니스는 마지막 턴의 모델(codex)이다.
    turns::rewrite(&files.turns, &(0..6).map(record).collect::<Vec<_>>()).unwrap();
    finish_next();
    let job = Job::claim(core.paths(), WS).unwrap();
    scheduler
        .run(&core, WS, Mode::Automatic, job)
        .await
        .unwrap();
    assert_eq!(
        ir::read(&files.current).unwrap().unwrap().meta.last_model,
        Harness::Codex
    );

    // 수동: 직전 IR의 마지막 모델을 잇는다.
    ir::write(&files.current, &make_ir("previous")).unwrap();
    finish_next();
    let job = Job::claim(core.paths(), WS).unwrap();
    scheduler.run(&core, WS, Mode::Manual, job).await.unwrap();
    assert_eq!(
        ir::read(&files.current).unwrap().unwrap().meta.last_model,
        Harness::Claude
    );
}

#[tokio::test]
async fn manual_refine_starts_automatic_compaction_for_turns_that_arrived_meanwhile() {
    let (_tmp, core) = core();
    let files = Files::new(core.paths(), WS);
    turns::rewrite(&files.turns, &(0..6).map(record).collect::<Vec<_>>()).unwrap();
    let runner = Arc::new(WaitingRunner::default());
    let task = scheduled(&core, runner.clone());
    wait_started(&runner).await;
    let arrivals: Vec<_> = (6..9).map(record).collect();
    core.queues()
        .workspace(WS)
        .run(|| async {
            turns::append(&files.turns, &arrivals).unwrap();
        })
        .await
        .unwrap();
    runner.finish.notify_one();
    assert_eq!(task.await.unwrap().outcome, RefineOutcome::Success);

    wait_started(&runner).await;
    runner.finish.notify_one();
    wait_idle(&core).await;
    assert_eq!(turns::read_all(&files.turns).unwrap(), arrivals);
}

/// Fails the first `fail` runs, then returns a valid IR.
struct FailingRunner {
    fail: usize,
    calls: std::sync::atomic::AtomicUsize,
    started: Notify,
    /// Holds the first run until `release` is notified.
    hold_first: bool,
    release: Notify,
}

impl FailingRunner {
    fn new(fail: usize) -> Arc<Self> {
        Self::build(fail, false)
    }

    fn build(fail: usize, hold_first: bool) -> Arc<Self> {
        Arc::new(Self {
            fail,
            calls: Default::default(),
            started: Notify::new(),
            hold_first,
            release: Notify::new(),
        })
    }
}

impl Runner for FailingRunner {
    fn run<'a>(
        &'a self,
        _core: &'a Core,
        _harness: Harness,
        _cwd: &'a Path,
        _prompt: &'a str,
        _source: Option<&'a SourceChat>,
    ) -> BoxFuture<'a, Result<String, RefineOutcome>> {
        Box::pin(async move {
            let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.started.notify_one();
            if call == 0 && self.hold_first {
                self.release.notified().await;
            }
            if call < self.fail {
                return Err(RefineOutcome::SpawnError);
            }
            Ok(r#"{"intent":{"goal":"refined"}}"#.into())
        })
    }
}

async fn settle(core: &Core) {
    wait_idle(core).await;
    // The job is released inside the workspace lane; queue behind that run.
    core.queues().workspace(WS).run(|| async {}).await.unwrap();
}

#[tokio::test]
async fn failed_refine_still_rotates_turns_it_deferred() {
    let (_tmp, core) = core();
    let files = Files::new(core.paths(), WS);
    let records: Vec<_> = (0..1000).map(record).collect();
    turns::rewrite(&files.turns, &records).unwrap();
    let runner = FailingRunner::new(usize::MAX);
    Scheduler {
        runner: runner.clone(),
    }
    .check(core.clone(), WS.into());
    settle(&core).await;

    assert_eq!(runner.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(
        turns::read_all(&files.turns).unwrap().is_empty(),
        "회전됐다"
    );
    let archived: Vec<_> = fs::read_dir(&files.archive)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(".jsonl.archive"))
        .collect();
    assert_eq!(archived.len(), 1);
    assert_eq!(turns::read_all(&archived[0]).unwrap(), records);
}

#[tokio::test]
async fn failed_manual_refine_reruns_an_automatic_check_refused_meanwhile() {
    let (_tmp, core) = core();
    let files = Files::new(core.paths(), WS);
    let records: Vec<_> = (0..6).map(record).collect();
    turns::rewrite(&files.turns, &records).unwrap();
    let runner = FailingRunner::build(1, true);
    let scheduler = Arc::new(Scheduler {
        runner: runner.clone(),
    });
    let job = Job::claim(core.paths(), WS).unwrap();
    let manual = tokio::spawn({
        let (scheduler, core) = (scheduler.clone(), core.clone());
        async move { scheduler.run(&core, WS, Mode::Manual, job).await.unwrap() }
    });
    runner.started.notified().await;
    // A turn arrives meanwhile; its automatic check is refused as busy.
    scheduler.check(core.clone(), WS.into());
    runner.release.notify_one();
    assert_eq!(manual.await.unwrap().outcome, RefineOutcome::SpawnError);

    tokio::time::timeout(Duration::from_secs(2), async {
        while runner.calls.load(std::sync::atomic::Ordering::SeqCst) < 2 {
            runner.started.notified().await;
        }
    })
    .await
    .expect("거절됐던 자동 확인을 다시 본다");
    settle(&core).await;
    assert_eq!(turns::read_all(&files.turns).unwrap(), records[3..]);
}

#[tokio::test]
async fn failed_manual_refine_without_refused_checks_does_not_rerun() {
    let (_tmp, core) = core();
    let files = Files::new(core.paths(), WS);
    turns::rewrite(&files.turns, &(0..6).map(record).collect::<Vec<_>>()).unwrap();
    let runner = FailingRunner::new(usize::MAX);
    let scheduler = Scheduler {
        runner: runner.clone(),
    };
    let job = Job::claim(core.paths(), WS).unwrap();
    let manual = scheduler.run(&core, WS, Mode::Manual, job).await.unwrap();
    assert_eq!(manual.outcome, RefineOutcome::SpawnError);
    // An automatic run would have claimed the job synchronously inside `check`.
    assert!(
        !in_progress(core.paths(), WS),
        "같은 턴으로 바로 다시 돌리지 않는다"
    );
    assert_eq!(runner.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

// 잡는 결함: 커밋이 저널을 쓴 뒤 적용에 실패해 `compaction.json`이 남으면 도는 작업이 없는데도 초기화·자동 요약이 다시
// 뜰 때까지 늘 busy다(8.4절 3). 저널이 있고 도는 작업이 없으면 줄 안에서 적용을 먼저 마친 뒤 처리한다.
// 기존 시험은 저널이 남은 채 이어지는 요청을 보지 않아 못 잡는다. 기대값은 8.4절 3(IR 교체·처리한 턴 제거·저널 삭제).
fn leave_committed_journal(core: &Core, records: &[TurnRecord]) -> Files {
    let files = Files::new(core.paths(), WS);
    turns::rewrite(&files.turns, records).unwrap();
    ir::write(
        &files.current.with_file_name("ir.json.next"),
        &make_ir("committed"),
    )
    .unwrap();
    crate::fsutil::atomic_write(
        &files.journal,
        br#"{"processedTurnIds":["0","1","2"],"snapshot":null}"#,
    )
    .unwrap();
    files
}

#[tokio::test]
async fn stale_journal_does_not_block_reset() {
    let (_tmp, core) = core();
    let records: Vec<_> = (0..6).map(record).collect();
    let files = leave_committed_journal(&core, &records);

    reset(&core, WS).await.unwrap();
    assert!(!files.journal.exists());
}

#[tokio::test]
async fn stale_journal_is_finished_and_automatic_check_then_runs() {
    let (_tmp, core) = core();
    let records: Vec<_> = (0..9).map(record).collect();
    let files = leave_committed_journal(&core, &records);
    let runner = FailingRunner::new(usize::MAX);
    Scheduler {
        runner: runner.clone(),
    }
    .check(core.clone(), WS.into());
    settle(&core).await;

    assert!(!files.journal.exists(), "저널을 마쳤다");
    assert_eq!(
        get_context(&core, WS)
            .await
            .unwrap()
            .ir
            .unwrap()
            .intent
            .goal,
        "committed",
        "저널의 IR이 적용됐다"
    );
    assert_eq!(
        runner.calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "마친 뒤 남은 턴(6개)으로 자동 요약이 돈다"
    );
}

// 잡는 결함(F2-2): 자동 정제가 꺼져 있으면 남은 저널을 아무도 마치지 않아, 도는 작업이 없는데도 회전이 다음 시작까지 막힌다.
// 기존 시험은 자동 정제가 켜진 경우만 본다. 기대값: 꺼져 있어도 턴 덧붙임 직후의 확인이 저널을 마치고(IR 교체·턴 제거) 회전이 풀린다.
#[tokio::test]
async fn stale_journal_is_finished_when_automatic_refine_is_off() {
    let (_tmp, core) = core();
    let records: Vec<_> = (0..1010).map(record).collect();
    let files = leave_committed_journal(&core, &records);
    set_settings(
        &core,
        crate::settings::SettingsValues {
            refine_policy: RefinePolicy::Off,
            ..Default::default()
        },
    );
    let runner = FailingRunner::new(0);
    Scheduler {
        runner: runner.clone(),
    }
    .check(core.clone(), WS.into());
    tokio::time::timeout(Duration::from_secs(2), async {
        while journal_exists(&files.journal) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("꺼진 상태에서도 남은 저널을 마쳐야 한다");
    settle(&core).await;

    assert_eq!(runner.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(turns::read_all(&files.turns).unwrap().len(), 1007);
    assert!(
        rotate(&core, &files, SystemTime::now()).await.is_some(),
        "회전이 풀렸다"
    );
}

// 잡는 결함: 커밋이 설정 `memory.maxArchiveSnapshots`를 쓰지 않고(고정값·무시) 스냅샷이 설정 상한을 넘어 쌓인다(spec/02 3.4절).
// 기존 시험은 기본값 15 아래에서만 돌아 상한을 보지 않는다. 기대값은 설정 5(하한)에 오래된 것부터 지워 5개가 남는 것.
// 경우: 이전 IR이 있고 낡은 스냅샷 7개가 있는 워크스페이스의 수동 정제 한 번(새 스냅샷 1개가 더해진다).
#[tokio::test]
async fn commit_prunes_snapshots_to_the_configured_limit() {
    let (_tmp, core) = core();
    set_settings(
        &core,
        crate::settings::SettingsValues {
            refine_policy: RefinePolicy::Fixed,
            refine_fixed_cli: Harness::Agy,
            memory_max_archive_snapshots: 5,
            ..Default::default()
        },
    );
    let files = Files::new(core.paths(), WS);
    fs::create_dir_all(&files.archive).unwrap();
    for i in 1..=7u64 {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(86_400 * i);
        fs::write(files.archive.join(turns::snapshot_name(at)), "{}\n").unwrap();
    }
    ir::write(&files.current, &make_ir("previous")).unwrap();
    turns::rewrite(&files.turns, &(0..6).map(record).collect::<Vec<_>>()).unwrap();
    let runner = Arc::new(WaitingRunner::default());
    runner.finish.notify_one();
    let job = Job::claim(core.paths(), WS).unwrap();
    Scheduler { runner }
        .run(&core, WS, Mode::Manual, job)
        .await
        .unwrap();

    let kept: Vec<String> = turns::list_snapshots(&files.archive)
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(kept.len(), 5, "{kept:?}");
    assert!(
        !kept.contains(&turns::snapshot_name(
            SystemTime::UNIX_EPOCH + Duration::from_secs(86_400)
        )),
        "가장 오래된 것부터 지운다"
    );
}

fn limit_five(core: &Core) {
    set_settings(
        core,
        crate::settings::SettingsValues {
            memory_max_archive_snapshots: 5,
            ..Default::default()
        },
    );
}

fn seed_snapshots(files: &Files, count: u64) {
    fs::create_dir_all(&files.archive).unwrap();
    for i in 1..=count {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(86_400 * i);
        fs::write(files.archive.join(turns::snapshot_name(at)), "{}\n").unwrap();
    }
}

// 잡는 결함: 기동 복구가 스냅샷을 설정 상한으로 잘라, 옛 설정(상한 100)에서 쌓인 스냅샷이 새 core 첫 기동 때
// 기본 15로 지워진다(실데이터 사본 9개 워크스페이스에서 441개 삭제, spec/03 8.4절 4단계: 뜰 때는 상한을 적용하지 않는다).
// 경우: 저널 없는 워크스페이스에 상한(5)보다 많은 스냅샷 8개.
#[tokio::test]
async fn startup_recovery_without_journal_keeps_every_snapshot() {
    let (_tmp, core) = core();
    limit_five(&core);
    let files = Files::new(core.paths(), WS);
    seed_snapshots(&files, 8);

    recover(&core).await.unwrap();

    assert_eq!(turns::list_snapshots(&files.archive).len(), 8);
}

// 잡는 결함: 저널이 남은 채 죽은 커밋을 기동 때 마저 하면서 상한까지 적용해 스냅샷을 지운다(상한은 다음 새 커밋 몫).
// 경우: 상한보다 많은 스냅샷 8개 + 스냅샷 1개를 더하는 커밋 저널. 마저 한 뒤 9개가 모두 남는다.
#[tokio::test]
async fn startup_recovery_finishing_a_journal_keeps_every_snapshot() {
    let (_tmp, core) = core();
    limit_five(&core);
    let files = Files::new(core.paths(), WS);
    seed_snapshots(&files, 8);
    let records = [record(0), record(1)];
    let staging = "compressed_2026-01-02T03-04-05-000Z.jsonl.staging";
    ir::write(&files.current, &make_ir("before")).unwrap();
    ir::write(
        &files.current.with_file_name("ir.json.next"),
        &make_ir("after"),
    )
    .unwrap();
    turns::rewrite(&files.turns, &records).unwrap();
    crate::fsutil::atomic_write(
        &files.archive.join(staging),
        &turns::snapshot_bytes(T, &make_ir("before"), &records[..1]),
    )
    .unwrap();
    crate::fsutil::atomic_write(
        &files.journal,
        format!(r#"{{"processedTurnIds":["0"],"snapshot":"{staging}"}}"#).as_bytes(),
    )
    .unwrap();

    recover(&core).await.unwrap();

    assert!(!journal_exists(&files.journal), "저널은 마쳐야 한다");
    assert_eq!(ir::read(&files.current).unwrap().unwrap(), make_ir("after"));
    assert_eq!(turns::list_snapshots(&files.archive).len(), 9);
}

// 잡는 결함: 일하는 중 낡은 저널을 마치는 경로(heal_stale_journal)도 커밋이 아닌데 스냅샷을 지운다.
#[tokio::test]
async fn healing_a_stale_journal_keeps_every_snapshot() {
    let (_tmp, core) = core();
    limit_five(&core);
    let files = Files::new(core.paths(), WS);
    seed_snapshots(&files, 8);
    ir::write(&files.current, &make_ir("before")).unwrap();
    ir::write(
        &files.current.with_file_name("ir.json.next"),
        &make_ir("after"),
    )
    .unwrap();
    crate::fsutil::atomic_write(
        &files.journal,
        br#"{"processedTurnIds":[],"snapshot":null}"#,
    )
    .unwrap();

    assert!(heal_stale_journal(&core, WS));

    assert_eq!(turns::list_snapshots(&files.archive).len(), 8);
}
